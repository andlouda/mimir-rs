//! The vault and the protection of Mimir's own memory (`docs/SPEC.md`,
//! "Tresor ohne Schutz des Speichers"), and making the seals anew with a
//! fresh proof ("Siegel neu anlegen").
//!
//! The protection of the process that runs these tests is not what is
//! tested: each core is told how its memory stands (`CoreOptions::memory`),
//! so that a test of "not protected" says so, wherever it runs.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mimir_core::askpass::AskpassListener;
use mimir_core::audit::AuditLog;
use mimir_core::harden::Hardened;
use mimir_core::hook_server::HookListener;
use mimir_core::secrets::{Secret, SecretId, SecretSource, Vault};
use mimir_core::{Core, CoreOptions};
use mimir_proto::{
    ErrorCode, Request, Response, SecretText, VaultLocking, VaultProof, VaultStatus,
};
use tokio::time::timeout;

const MASTER: &str = "not-a-real-master-password";
const OTHER_MASTER: &str = "another-made-up-master-password";
const PATIENCE: Duration = Duration::from_secs(60);
/// The names of the key and the index of the seals in the vault
/// (`mimir_core::seal::KEY_NAME`, `INDEX_NAME`).
const SEAL_KEY: &str = mimir_core::seal::KEY_NAME;
const SEAL_INDEX: &str = mimir_core::seal::INDEX_NAME;

/// What the protection did in a run where it did not hold: the program is
/// dumpable, its limit for core files is 0.
const NOT_HARDENED: Hardened = Hardened {
    not_dumpable: false,
    no_core_file: true,
    ..Hardened::WHOLE
};

struct Places {
    _root: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    vault: PathBuf,
    run: PathBuf,
    audit: PathBuf,
}

fn places() -> Places {
    let root_dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root_dir.path()).unwrap();
    let run = root.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    Places {
        _root: root_dir,
        data: root.join("data"),
        vault: root.join("vault"),
        audit: root.join("audit"),
        run,
        root,
    }
}

/// A core with the vault of `places`, its memory as `memory` says, and
/// with the log of hooks if `logged`.
fn start(places: &Places, memory: Hardened, logged: bool) -> Core {
    let hooks = logged.then(|| {
        HookListener::bind(&places.run.join("hook.sock"), &places.audit)
            .expect("the socket is bound")
    });
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(places.data.clone()),
        vault: Some(places.vault.clone()),
        hooks,
        memory,
        ..CoreOptions::default()
    });
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    core
}

/// A vault set up with [`MASTER`] and locked, as an earlier run left it.
fn vault_set_up(places: &Places) -> Vault {
    let vault = Vault::open(&places.vault);
    vault
        .set_up(&Secret::new(MASTER.as_bytes().to_vec()))
        .expect("set up");
    vault.lock();
    vault
}

fn text(typed: &str) -> SecretText {
    SecretText::new(typed.to_owned())
}

async fn ask(core: &Core, request: Request) -> Response {
    let response = timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time");
    let printed = format!("{response:?}");
    for typed in [MASTER, OTHER_MASTER] {
        assert!(!printed.contains(typed), "{typed:?} shows in {printed}");
    }
    response
}

fn is_error(response: &Response, expected: ErrorCode) -> bool {
    matches!(response, Response::Error { code, .. } if *code == expected)
}

fn unlock() -> Request {
    Request::UnlockVault {
        master: text(MASTER),
    }
}

async fn status(core: &Core) -> VaultStatus {
    match ask(core, Request::Vault {}).await {
        Response::Vault { status, .. } => status,
        other => panic!("{other:?}"),
    }
}

async fn locking(core: &Core) -> VaultLocking {
    match ask(core, Request::VaultLocking {}).await {
        Response::VaultLocking { locking } => locking,
        other => panic!("{other:?}"),
    }
}

/// The tools of the entries the user caused in the log of hooks. Each
/// names nothing.
fn logged_by_user(places: &Places) -> Vec<String> {
    let Ok(log) = AuditLog::open(&places.audit.join("hooks")) else {
        return Vec::new();
    };
    log.recent(100)
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.role == "user")
        .inspect(|entry| {
            assert_eq!(
                (entry.pane, &entry.profile, &entry.address),
                (None, &None, &None)
            );
        })
        .map(|entry| entry.tool)
        .collect()
}

/// Every file below `directory` whose bytes hold `word`, except the logs.
fn files_saying(directory: &Path, word: &str, logs: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(directory) else {
        return found;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.starts_with(logs) {
            continue;
        }
        if path.is_dir() {
            found.extend(files_saying(&path, word, logs));
        } else if std::fs::read(&path).is_ok_and(|bytes| {
            bytes
                .windows(word.len())
                .any(|part| part == word.as_bytes())
        }) {
            found.push(path);
        }
    }
    found
}

/// Where the protection did not hold the vault opens by no way in, is not
/// set up and gets no new master password, and the page is told why. Only
/// the user's choice for this run opens it, after its entry in the log;
/// the choice is in memory only, and the next start asks again.
///
/// Without `MemoryGuard::lets_open` in the core the first unlock below
/// opens the vault.
#[tokio::test]
async fn an_unprotected_memory_keeps_the_vault_shut_until_the_user_chooses_so_for_this_run() {
    let places = places();
    let _vault = vault_set_up(&places);
    let core = start(&places, NOT_HARDENED, true);

    let said = locking(&core).await.memory;
    assert!(!said.not_dumpable && said.no_core_file && !said.open_anyway);
    assert!(!said.may_open());
    let refused = ask(&core, unlock()).await;
    assert!(
        is_error(&refused, ErrorCode::MemoryUnprotected),
        "{refused:?}"
    );
    assert_eq!(status(&core).await, VaultStatus::Locked);
    let changed = ask(
        &core,
        Request::ChangeMasterPassword {
            old: text(MASTER),
            new: text(OTHER_MASTER),
        },
    )
    .await;
    assert!(
        is_error(&changed, ErrorCode::MemoryUnprotected),
        "{changed:?}"
    );
    assert!(logged_by_user(&places).is_empty(), "nothing was tried");

    // The user's choice for this run: logged first, then it holds.
    let chosen = ask(&core, Request::OpenVaultUnprotected {}).await;
    let Response::VaultLocking { locking: chosen } = chosen else {
        panic!("{chosen:?}");
    };
    assert!(chosen.memory.open_anyway && chosen.memory.may_open());
    assert!(!chosen.memory.is_protected(), "still said as it is");
    assert_eq!(logged_by_user(&places), ["vault_opened_unprotected"]);
    assert_eq!(ask(&core, unlock()).await, Response::Done);
    assert_eq!(status(&core).await, VaultStatus::Unlocked);
    core.stop().await;

    // Never written: nothing on disk outside the log says so.
    let logs = places.audit.clone();
    for word in ["open_anyway", "unprotected"] {
        assert!(
            files_saying(&places.root, word, &logs).is_empty(),
            "{word:?} is kept on disk"
        );
    }
    // The next start asks again.
    let core = start(&places, NOT_HARDENED, true);
    assert!(!locking(&core).await.memory.open_anyway);
    let again = ask(&core, unlock()).await;
    assert!(is_error(&again, ErrorCode::MemoryUnprotected), "{again:?}");
    assert_eq!(status(&core).await, VaultStatus::Locked);
    core.stop().await;
}

/// A vault is not set up in an unprotected memory either: a vault set up
/// is open.
#[tokio::test]
async fn an_unprotected_memory_sets_no_vault_up_until_the_user_chooses_so() {
    let places = places();
    let core = start(&places, NOT_HARDENED, true);
    let set_up = || Request::SetUpVault {
        master: text(MASTER),
    };
    let refused = ask(&core, set_up()).await;
    assert!(
        is_error(&refused, ErrorCode::MemoryUnprotected),
        "{refused:?}"
    );
    assert_eq!(status(&core).await, VaultStatus::NotSetUp);
    let _ = ask(&core, Request::OpenVaultUnprotected {}).await;
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    core.stop().await;
}

/// Without its entry in the log the choice does not hold; where the memory
/// is protected there is nothing to choose, and the vault opens as always.
#[tokio::test]
async fn the_choice_needs_its_entry_in_the_log_and_a_protected_memory_needs_none() {
    let places = places();
    let _vault = vault_set_up(&places);
    {
        let core = start(&places, NOT_HARDENED, false);
        let unlogged = ask(&core, Request::OpenVaultUnprotected {}).await;
        assert!(is_error(&unlogged, ErrorCode::Unavailable), "{unlogged:?}");
        assert!(!locking(&core).await.memory.open_anyway);
        let refused = ask(&core, unlock()).await;
        assert!(
            is_error(&refused, ErrorCode::MemoryUnprotected),
            "{refused:?}"
        );
        core.stop().await;
    }
    let core = start(&places, Hardened::WHOLE, true);
    let said = locking(&core).await.memory;
    assert!(said.is_protected() && !said.open_anyway);
    let nothing = ask(&core, Request::OpenVaultUnprotected {}).await;
    assert!(is_error(&nothing, ErrorCode::Invalid), "{nothing:?}");
    assert!(logged_by_user(&places).is_empty());
    assert_eq!(ask(&core, unlock()).await, Response::Done);
    core.stop().await;
}

/// The password helper stays shut where the memory is not protected,
/// whatever the user chose for the vault: the core serves no helper at
/// all, and its socket is gone at once. A protected core serves it.
#[tokio::test]
async fn an_unprotected_core_serves_no_password_helper() {
    let places = places();
    let socket = places.run.join("askpass.sock");
    let program = Path::new("/usr/bin/mimir");
    for (memory, served) in [(NOT_HARDENED, false), (Hardened::WHOLE, true)] {
        let listener =
            AskpassListener::bind(&socket, &places.audit, program).expect("the socket is bound");
        let (core, mut events) = Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            data: Some(places.data.clone()),
            vault: Some(places.vault.clone()),
            askpass: Some(listener),
            memory,
            ..CoreOptions::default()
        });
        tokio::spawn(async move { while events.recv().await.is_some() {} });
        if !served {
            let _ = ask(&core, Request::OpenVaultUnprotected {}).await;
        }
        assert_eq!(
            std::fs::symlink_metadata(&socket).is_ok(),
            served,
            "{memory:?}"
        );
        core.stop().await;
    }
}

/// The vault of a core whose seals are unreadable: set up, the key of the
/// seals made by a first opening, then the index taken away from outside
/// (its file deleted), and opened again.
async fn with_seals_unreadable(places: &Places) -> Core {
    let core = start(places, Hardened::WHOLE, true);
    assert_eq!(
        ask(
            &core,
            Request::SetUpVault {
                master: text(MASTER),
            }
        )
        .await,
        Response::Done
    );
    // The seals are made on first need.
    let _ = core.seals().state();
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    let index = places
        .vault
        .join("secrets")
        .join(format!("{SEAL_INDEX}.json"));
    std::fs::remove_file(&index).expect("the index of the seals was there");
    assert_eq!(ask(&core, unlock()).await, Response::Done);
    assert_eq!(
        core.seals().state(),
        mimir_core::seal::SealState::Unreadable
    );
    core
}

fn by_master(master: &str) -> VaultProof {
    VaultProof::Master {
        master: text(master),
    }
}

/// "Siegel neu anlegen": only with a fresh proof and the vault open, only
/// while the seals do not read, and only after its entry in the log. An
/// open vault alone is not enough.
///
/// Without the proof in `start_seals_anew` the first request below makes
/// the seals anew; without its entry in the log nothing would say so.
#[tokio::test]
async fn the_seals_are_made_anew_only_with_a_fresh_proof_and_logged_first() {
    let places = places();
    let core = with_seals_unreadable(&places).await;
    let logged_before = logged_by_user(&places);
    assert_eq!(
        logged_before.last().map(String::as_str),
        Some("vault_seals_unreadable")
    );

    // A wrong proof: nothing, though the vault is open.
    let wrong = ask(
        &core,
        Request::StartSealsAnew {
            proof: by_master(OTHER_MASTER),
        },
    )
    .await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    assert_eq!(
        core.seals().state(),
        mimir_core::seal::SealState::Unreadable
    );
    assert!(!logged_by_user(&places).contains(&"seals_started_anew".to_owned()));

    // Locked: nothing.
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    let locked = ask(
        &core,
        Request::StartSealsAnew {
            proof: by_master(MASTER),
        },
    )
    .await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    assert_eq!(ask(&core, unlock()).await, Response::Done);

    let done = ask(
        &core,
        Request::StartSealsAnew {
            proof: by_master(MASTER),
        },
    )
    .await;
    assert_eq!(done, Response::Done);
    assert!(matches!(
        core.seals().state(),
        mimir_core::seal::SealState::Open { .. }
    ));
    let logged = logged_by_user(&places);
    assert_eq!(
        logged.last().map(String::as_str),
        Some("seals_started_anew")
    );
    // Both are in the vault again, as the next opening reads them.
    let vault = Vault::open(&places.vault);
    vault
        .unlock(&Secret::new(MASTER.as_bytes().to_vec()))
        .unwrap();
    for name in [SEAL_KEY, SEAL_INDEX] {
        let id = SecretId::new(name).unwrap();
        assert!(vault.get(&id).unwrap().is_some(), "{name}");
    }
    vault.lock();

    // Seals that read are not made anew, and nothing is logged for it.
    let again = ask(
        &core,
        Request::StartSealsAnew {
            proof: by_master(MASTER),
        },
    )
    .await;
    assert!(is_error(&again, ErrorCode::Invalid), "{again:?}");
    assert_eq!(logged_by_user(&places), logged);
    core.stop().await;
}

/// Without the log of hooks the seals are not made anew: nothing happens
/// that the log does not know of.
#[tokio::test]
async fn the_seals_are_not_made_anew_without_the_log() {
    let places = places();
    let core = with_seals_unreadable(&places).await;
    core.stop().await;
    let core = start(&places, Hardened::WHOLE, false);
    assert_eq!(ask(&core, unlock()).await, Response::Done);
    assert_eq!(
        core.seals().state(),
        mimir_core::seal::SealState::Unreadable
    );
    let unlogged = ask(
        &core,
        Request::StartSealsAnew {
            proof: by_master(MASTER),
        },
    )
    .await;
    assert!(is_error(&unlogged, ErrorCode::Unavailable), "{unlogged:?}");
    assert_eq!(
        core.seals().state(),
        mimir_core::seal::SealState::Unreadable
    );
    core.stop().await;
}

// The key of an orphaned record, made anew through the request (review of
// 25 December 2026, "ways this could lock a user out", 2).

/// Copies a vault's directory as it is: for its owner alone.
fn copy_vault(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o700)).unwrap();
    for found in std::fs::read_dir(from).unwrap() {
        let found = found.unwrap();
        let target = to.join(found.file_name());
        if found.file_type().unwrap().is_dir() {
            copy_vault(&found.path(), &target);
        } else {
            std::fs::copy(found.path(), &target).unwrap();
        }
    }
}

async fn record_orphaned(core: &Core) -> bool {
    match ask(core, Request::VaultHealth {}).await {
        Response::VaultHealth { health } => health.record_orphaned,
        other => panic!("{other:?}"),
    }
}

/// A vault that is not the one of the record beside it (a vault directory
/// put back from elsewhere) leaves the record orphaned: the core says so,
/// and the key is made anew only by the user's request with a fresh proof,
/// after its entry in the log. The passwords of the vault are not touched,
/// and the vault is not deleted for it.
///
/// Fails if `make_record_key_anew` in the core makes the key without the
/// proof or without the entry `vault_record_key_anew`, or if it touches the
/// seals (second review, VH2-M4: two requests, each does its own).
#[tokio::test]
async fn the_key_of_an_orphaned_record_is_made_anew_by_its_request_with_a_proof_and_logged() {
    let places = places();
    let record = places.root.join("record");
    let hooks = HookListener::bind(&places.run.join("hook.sock"), &places.audit)
        .expect("the socket is bound");
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(places.data.clone()),
        vault: Some(places.vault.clone()),
        record: Some(record.clone()),
        hooks: Some(hooks),
        memory: Hardened::WHOLE,
        ..CoreOptions::default()
    });
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let set_up = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    let public = record.join("record.pub");
    let first_public = std::fs::read(&public).expect("the record got its key");
    assert!(!record_orphaned(&core).await);

    // Another vault with the same master password takes the place of this
    // one while it is locked: it has no key for this record.
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    let elsewhere = places.root.join("another-vault");
    let other = Vault::open(&elsewhere);
    other
        .set_up(&Secret::new(MASTER.as_bytes().to_vec()))
        .expect("set up");
    let login = SecretId::new("ssh/0123456789abcdef0123456789abcdef/login").unwrap();
    other
        .put(&login, &Secret::new(b"made-up-login".to_vec()))
        .unwrap();
    other.lock();
    std::fs::remove_dir_all(&places.vault).unwrap();
    copy_vault(&elsewhere, &places.vault);
    assert_eq!(ask(&core, unlock()).await, Response::Done);
    assert!(record_orphaned(&core).await);
    assert_eq!(
        std::fs::read(&public).unwrap(),
        first_public,
        "nothing made"
    );

    // A wrong proof: nothing, though the vault is open.
    let wrong = ask(
        &core,
        Request::MakeRecordKeyAnew {
            proof: by_master(OTHER_MASTER),
        },
    )
    .await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    assert!(record_orphaned(&core).await);
    assert!(!logged_by_user(&places).contains(&"vault_record_key_anew".to_owned()));
    assert_eq!(std::fs::read(&public).unwrap(), first_public);

    // The user's request with the proof: logged, then made.
    let done = ask(
        &core,
        Request::MakeRecordKeyAnew {
            proof: by_master(MASTER),
        },
    )
    .await;
    assert_eq!(done, Response::Done);
    assert!(logged_by_user(&places).contains(&"vault_record_key_anew".to_owned()));
    // Nothing was done to the seals by it.
    assert!(!logged_by_user(&places).contains(&"seals_started_anew".to_owned()));
    assert!(!record_orphaned(&core).await);
    assert_ne!(std::fs::read(&public).unwrap(), first_public);
    // The vault is the one it was, with what it kept.
    let vault = Vault::open(&places.vault);
    vault
        .unlock(&Secret::new(MASTER.as_bytes().to_vec()))
        .unwrap();
    assert_eq!(
        vault.get(&login).unwrap().unwrap().expose(),
        b"made-up-login"
    );
    // A second time there is nothing to make anew.
    let again = ask(
        &core,
        Request::MakeRecordKeyAnew {
            proof: by_master(MASTER),
        },
    )
    .await;
    assert!(is_error(&again, ErrorCode::Invalid), "{again:?}");
}
