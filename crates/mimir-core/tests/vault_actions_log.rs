//! Every action on the vault is in the core's own log (`docs/SPEC.md`, "Jede
//! Handlung am Tresor steht im Protokoll"; decision 19 a of the owner), and
//! what cannot be written there is counted ("Das Protokoll des Kerns").
//!
//! No secret in this file is anyone's: the words are made up for the tests.
//! No real hardware key is asked.

use std::path::{Path, PathBuf};
use std::time::Duration;

use mimir_core::audit::{AuditLog, ReadEntry};
use mimir_core::hardware_key::{Authenticator, KeyError};
use mimir_core::secrets::Secret;
use mimir_core::security_log::{SecurityLog, LOG_DIRECTORY, UNWRITTEN_FILE};
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshProfile, SshPurpose};
use mimir_proto::{Request, Response, SecretSlot, SecretText, VaultProof, VaultWayKind};
use tokio::time::timeout;

const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "another-made-up-master-password";
const WRONG_MASTER: &str = "not-the-master-password";
const PIN: &str = "not-a-real-pin";
const WRONG_PIN: &str = "not-the-pin";
const PASSWORD: &str = "not-a-real-login-password";
const KEY_NAME: &str = "Desk key of nobody";
const PATIENCE: Duration = Duration::from_secs(120);

/// A key that is none: it knows one PIN, and answers a salt with its bytes
/// turned over.
struct StandIn;

impl StandIn {
    fn check(pin: &Secret) -> Result<(), KeyError> {
        if pin.expose() == PIN.as_bytes() {
            Ok(())
        } else {
            Err(KeyError::WrongPin)
        }
    }
}

impl Authenticator for StandIn {
    fn pin_tries_left(&mut self) -> Result<u32, KeyError> {
        Ok(8)
    }

    fn make_credential(
        &mut self,
        pin: &Secret,
        _relying_party: &str,
        _name: &str,
    ) -> Result<Vec<u8>, KeyError> {
        Self::check(pin)?;
        Ok(vec![0xC0, 1])
    }

    fn answer(
        &mut self,
        pin: &Secret,
        _relying_party: &str,
        _credential: &[u8],
        salt: &[u8; 32],
    ) -> Result<Secret, KeyError> {
        Self::check(pin)?;
        Ok(Secret::new(salt.iter().map(|byte| !byte).collect()))
    }
}

struct Places {
    _root: tempfile::TempDir,
    root: PathBuf,
    audit: PathBuf,
}

fn places() -> Places {
    let directory = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(directory.path()).unwrap();
    Places {
        _root: directory,
        audit: root.join("audit"),
        root,
    }
}

/// A core as the program starts it, without the socket of the hooks.
fn start(places: &Places) -> (Core, SecurityLog) {
    let log = SecurityLog::open(&places.audit);
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(places.root.join("data")),
        vault: Some(places.root.join("vault")),
        hardware_key: Some(Box::new(StandIn)),
        security_log: log.clone(),
        ..CoreOptions::default()
    });
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    (core, log)
}

fn text(typed: &str) -> SecretText {
    SecretText::new(typed.to_owned())
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

fn refused(answer: &Response) -> bool {
    matches!(
        answer,
        Response::Error { .. } | Response::KeyRefused { .. } | Response::KeyHeld { .. }
    )
}

fn by_master(master: &str) -> VaultProof {
    VaultProof::Master {
        master: text(master),
    }
}

fn set_up() -> Request {
    Request::SetUpVault {
        master: text(MASTER),
    }
}

fn unlock(master: &str) -> Request {
    Request::UnlockVault {
        master: text(master),
    }
}

fn unlock_with(way: &str, pin: &str) -> Request {
    Request::UnlockVaultWithKey {
        way: way.to_owned(),
        pin: text(pin),
        confirmed: true,
    }
}

fn entries(audit: &Path) -> Vec<ReadEntry> {
    let log = AuditLog::open(&audit.join(LOG_DIRECTORY)).unwrap();
    let read = log.recent(100).unwrap();
    assert_eq!(read.damaged, 0);
    read.entries
}

fn words(audit: &Path) -> Vec<String> {
    entries(audit).into_iter().map(|entry| entry.tool).collect()
}

/// Does each action once, the refused ones too, and looks after each what came
/// into the log. Fails for the action whose line is not written, is written
/// twice, has another word, or is written though nothing was done; and if any
/// file of the logs holds something typed, the name of the key, or the id of a
/// way in.
#[tokio::test]
async fn every_action_on_the_vault_is_one_entry_without_a_secret() {
    let places = places();
    let (core, log) = start(&places);
    let mut expected: Vec<&str> = Vec::new();
    // Does it, and says whether it was done and what the log has from it.
    macro_rules! done {
        ($request:expr, $was_done:expr, $words:expr) => {{
            let answer = ask(&core, $request).await;
            assert_eq!(!refused(&answer), $was_done, "{answer:?}");
            let added: &[&str] = &$words;
            expected.extend(added);
            assert_eq!(words(&places.audit), expected, "after {answer:?}");
            answer
        }};
    }

    done!(set_up(), true, ["vault_set_up"]);
    done!(Request::LockVault {}, true, ["vault_locked_asked"]);
    done!(Request::LockVault {}, true, []);
    done!(unlock(WRONG_MASTER), false, ["vault_master_wrong"]);
    done!(unlock(MASTER), true, ["vault_opened_master"]);
    done!(unlock(MASTER), true, []);
    let change = |old: &str| Request::ChangeMasterPassword {
        old: text(old),
        new: text(NEW_MASTER),
    };
    done!(change(WRONG_MASTER), false, ["vault_master_wrong"]);
    done!(change(MASTER), true, ["vault_master_changed"]);

    let add = |pin: &str| Request::AddVaultKey {
        proof: by_master(NEW_MASTER),
        name: KEY_NAME.to_owned(),
        pin: text(pin),
        confirmed: true,
    };
    done!(add(WRONG_PIN), false, ["vault_key_wrong"]);
    let added = done!(add(PIN), true, ["vault_key_added"]);
    let Response::VaultWays { ways, .. } = added else {
        panic!("no ways");
    };
    let key = ways
        .iter()
        .find(|way| way.kind == VaultWayKind::HardwareKey)
        .expect("the key is a way in")
        .id
        .clone();
    // The key as the proof for a new master password (here the same one).
    let answers = Request::AnswerForNewVaultKey {
        way: key.clone(),
        pin: text(PIN),
        confirmed: true,
    };
    done!(answers, true, []);
    let by_key = Request::SetMasterByKey {
        way: key.clone(),
        pin: text(PIN),
        confirmed: true,
        new: text(NEW_MASTER),
    };
    done!(by_key, true, ["vault_master_changed_by_key"]);
    // A key proved for the next one is no change of the vault, and an add
    // that is refused after it is none either.
    let prove = Request::ProveForVaultKey {
        way: key.clone(),
        pin: text(PIN),
        confirmed: true,
    };
    done!(prove, true, []);
    let not_swapped = Request::AddVaultKey {
        proof: VaultProof::Before {},
        name: KEY_NAME.to_owned(),
        pin: text(PIN),
        confirmed: true,
    };
    done!(not_swapped, false, []);
    done!(Request::LockVault {}, true, ["vault_locked_asked"]);
    done!(unlock_with(&key, PIN), true, ["vault_opened_key"]);
    done!(Request::LockVault {}, true, ["vault_locked_asked"]);
    // The second wrong PIN of the run: Mimir sends no more after it.
    done!(unlock_with(&key, WRONG_PIN), false, ["vault_key_wrong"]);
    done!(unlock(NEW_MASTER), true, ["vault_opened_master"]);

    // A secret of a profile: its entry names the profile.
    let profile = Box::new(SshProfile {
        name: "Build box".to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::Server),
        ..SshProfile::default()
    });
    let Response::ProfileSaved { profile } = ask(&core, Request::SaveProfile { profile }).await
    else {
        panic!("not saved");
    };
    let store = Request::StoreSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
        secret: text(PASSWORD),
    };
    let forget = || Request::ForgetSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
    };
    done!(store, true, ["vault_secret_stored"]);
    done!(forget(), true, ["vault_secret_forgotten"]);
    done!(forget(), true, []);

    let remove = |way: &str, master: &str| Request::RemoveVaultWay {
        proof: by_master(master),
        way: way.to_owned(),
    };
    done!(remove(&key, WRONG_MASTER), false, ["vault_master_wrong"]);
    done!(remove(&key, NEW_MASTER), true, ["vault_way_removed"]);

    let delete = |name: &str| Request::DeleteVault {
        proof: by_master(NEW_MASTER),
        name: name.to_owned(),
    };
    done!(delete("another name"), false, []);
    done!(delete("vault"), true, ["vault_deleted"]);
    timeout(PATIENCE, core.stop()).await.unwrap();

    // The end of the program writes nothing more, and nothing is missing.
    assert_eq!(words(&places.audit), expected);
    let state = log.state();
    assert_eq!((state.waiting, state.lost), (0, 0));
    for entry in entries(&places.audit) {
        assert_eq!(entry.role, "user");
        let of_a_secret = entry.tool.starts_with("vault_secret_");
        let named = of_a_secret.then(|| profile.id.clone());
        assert_eq!(entry.profile, named, "{}", entry.tool);
    }
    let file = places.audit.join(LOG_DIRECTORY).join("audit.log");
    let written = std::fs::read_to_string(file).unwrap();
    let ids = ways.iter().map(|way| way.id.as_str());
    let typed = [
        MASTER,
        NEW_MASTER,
        WRONG_MASTER,
        PIN,
        WRONG_PIN,
        PASSWORD,
        KEY_NAME,
        "Build box",
    ];
    for secret in typed.into_iter().chain(ids) {
        assert!(!written.contains(secret), "{secret:?} is in the log");
    }
}

/// Only the ways that are here: one line for the act, and one for each way
/// that went. Fails if one is missing, if a refused act has a line, or if the
/// name or the id of the way that went is in the log.
#[tokio::test]
async fn keeping_only_some_ways_is_a_line_for_the_act_and_one_for_each_that_went() {
    let places = places();
    let (core, _log) = start(&places);
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let add = Request::AddVaultKey {
        proof: by_master(MASTER),
        name: KEY_NAME.to_owned(),
        pin: text(PIN),
        confirmed: true,
    };
    let Response::VaultWays { ways, .. } = ask(&core, add).await else {
        panic!("no ways");
    };
    let lost = ways.last().expect("the key").id.clone();
    let keep_only = |master: &str| Request::KeepOnlyVaultWays {
        proof: by_master(master),
        drop: vec![lost.clone()],
        new: None,
    };
    assert!(refused(&ask(&core, keep_only(WRONG_MASTER)).await));
    assert!(!refused(&ask(&core, keep_only(MASTER)).await));
    assert_eq!(
        words(&places.audit),
        [
            "vault_set_up",
            "vault_key_added",
            "vault_master_wrong",
            "vault_ways_kept_only",
            "vault_way_removed"
        ]
    );
    let file = places.audit.join(LOG_DIRECTORY).join("audit.log");
    let written = std::fs::read_to_string(file).unwrap();
    assert!(!written.contains(KEY_NAME) && !written.contains(&lost));
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Fails if an action waits for a log that cannot be written, if its line is
/// dropped without being counted, or if it is not written, in its order, once
/// the log can be.
#[tokio::test]
async fn an_entry_that_cannot_be_written_is_counted_and_written_later() {
    let places = places();
    std::fs::create_dir(&places.audit).unwrap();
    // A file where the directory of the log should be.
    let blocked = places.audit.join(LOG_DIRECTORY);
    std::fs::write(&blocked, b"").unwrap();
    let (core, log) = start(&places);
    let unwritten = log.watch_unwritten();
    assert_eq!(*unwritten.borrow(), 0);

    assert_eq!(ask(&core, set_up()).await, Response::Done);
    assert_eq!(log.state().waiting, 1);
    assert_eq!(*unwritten.borrow(), 1, "the window hears of it");
    let wrong = ask(&core, unlock(WRONG_MASTER)).await;
    assert!(refused(&wrong), "{wrong:?}");
    assert_eq!((log.state().waiting, log.state().lost), (2, 0));

    std::fs::remove_file(&blocked).unwrap();
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    assert_eq!(
        words(&places.audit),
        ["vault_set_up", "vault_master_wrong", "vault_locked_asked"]
    );
    assert_eq!((log.state().waiting, *unwritten.borrow()), (0, 0));
    assert!(!places.audit.join(UNWRITTEN_FILE).exists());
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Fails if a run that ended with lines unwritten leaves no number behind, or
/// if the next one does not say it in its log, once.
#[tokio::test]
async fn the_next_run_says_how_many_entries_the_last_one_could_not_write() {
    let places = places();
    std::fs::create_dir(&places.audit).unwrap();
    let blocked = places.audit.join(LOG_DIRECTORY);
    std::fs::write(&blocked, b"").unwrap();
    {
        let (core, _log) = start(&places);
        assert_eq!(ask(&core, set_up()).await, Response::Done);
        assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
        timeout(PATIENCE, core.stop()).await.unwrap();
    }
    let note = places.audit.join(UNWRITTEN_FILE);
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "2\n");

    // One more run that cannot write either forgets nothing of it.
    drop(SecurityLog::open(&places.audit));
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "2\n");

    std::fs::remove_file(&blocked).unwrap();
    for _ in 0..2 {
        drop(SecurityLog::open(&places.audit));
        let read = entries(&places.audit);
        assert_eq!(read.len(), 1, "{read:?}");
        assert_eq!(read[0].tool, mimir_core::audit::CORE_LINES_LOST);
        assert_eq!((read[0].role.as_str(), read[0].count), ("core", Some(2)));
        assert!(!note.exists());
    }
}
