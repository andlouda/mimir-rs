//! The second witness that a vault existed (finding H5 of the review of 22
//! December 2026; `docs/SPEC.md`, "Zweiter Zeuge: die Tresor-Marke"). The
//! attack as it happens, on a real core with a real vault: whoever can
//! write the user's files, without the vault, moves the vault away while
//! Mimir is not running, plants a rule and the developer mode, and takes
//! away what the record leaves behind of the vault (its key and sealed
//! files). Before, the next start found no vault, believed "no vault", and
//! every planted entry counted as stored; the vault could be put back after
//! the run and nothing would show.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, Allows, Carried, Confirmation, DeveloperMode, Executor, Gate, Refusal, Reply,
    DEVELOPER_KIND, RULE_KIND,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditLog, AuditSink};
use mimir_core::hook_server::HookListener;
use mimir_core::seal::SealState;
use mimir_core::store::Store;
use mimir_core::vault_marker::{read_in, MARKER_FILE};
use mimir_core::{Core, CoreOptions};
use mimir_proto::control::{Levels, PaneInfo, Tool};
use mimir_proto::{ErrorCode, Request, Response, SecretText, VaultStatus};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(30);
const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "another-made-up-master-password";

struct Places {
    _dir: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    record: PathBuf,
    vault: PathBuf,
    socket: PathBuf,
    audit: PathBuf,
}

fn places() -> Places {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let run = root.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    Places {
        _dir: dir,
        data: root.join("data"),
        record: root.join("record"),
        vault: root.join("vault"),
        socket: run.join("hook.sock"),
        audit: root.join("audit"),
        root,
    }
}

/// A core with a place for its data, its record, its vault and the log of
/// hooks, as Mimir starts one.
fn start(places: &Places) -> Core {
    let _ = std::fs::remove_file(&places.socket);
    let hooks = HookListener::bind(&places.socket, &places.audit).expect("the socket is bound");
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(places.data.clone()),
        record: Some(places.record.clone()),
        vault: Some(places.vault.clone()),
        hooks: Some(hooks),
        ..CoreOptions::default()
    });
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    core
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

fn text(secret: &str) -> SecretText {
    SecretText::new(secret.to_owned())
}

async fn status(core: &Core) -> VaultStatus {
    match ask(core, Request::Vault {}).await {
        Response::Vault { status, .. } => status,
        other => panic!("nothing about the vault: {other:?}"),
    }
}

fn is_error(response: &Response, wanted: ErrorCode) -> bool {
    matches!(response, Response::Error { code, .. } if *code == wanted)
}

struct Log(Mutex<Vec<AuditEntry>>);

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// A window without panes that says no to every question.
struct Window;

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }
}

/// The gate of the control interface as the window makes it: the seals of
/// this core, the store of its data.
fn gate(core: &Core, places: &Places) -> Gate {
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    let gate = Gate::with_clock(Arc::new(Window), log, || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    gate.use_seals(core.seals());
    let store = Arc::new(Store::open(&places.data).unwrap());
    gate.use_store(store, places.data.clone());
    gate
}

const DEVELOPER_ON: DeveloperMode = DeveloperMode {
    on: true,
    ssh: true,
    off_at_start: false,
};

/// Whoever can write the user's files plants a rule that allows every
/// command and the developer mode, by hand, without a seal.
fn plant(places: &Places) {
    let store = Store::open(&places.data).unwrap();
    let rule = Store::new_id().unwrap();
    store
        .put(
            RULE_KIND,
            &rule,
            &serde_json::json!({ "tool": "close_pane" }),
        )
        .unwrap();
    let developer = Store::new_id().unwrap();
    store
        .put(DEVELOPER_KIND, &developer, &DEVELOPER_ON)
        .unwrap();
}

/// Everything the record keeps of the vault beside it, taken away too: the
/// key and the sealed files. What stays is the marker.
fn take_what_the_record_leaves(places: &Places) {
    let _ = std::fs::remove_file(places.record.join("record.pub"));
    let _ = std::fs::remove_dir_all(places.record.join("sealed"));
}

/// The whole attack. On the old code the start after it found no vault and
/// no key of the record, believed "no vault" (`VaultStatus::NotSetUp`,
/// `SealState::NoVault`), and the planted rule and developer mode counted
/// as stored: the first assertions after the second start fail there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_vault_moved_away_before_a_start_is_missing_and_nothing_planted_counts() {
    let places = places();
    let core = start(&places);
    let set_up = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    // Set up: the markers stand in the data directory and beside the
    // record, with the same id, and say nothing secret.
    let marker = read_in(&places.data).expect("a marker beside the data");
    assert_eq!(read_in(&places.record), Some(marker.clone()));
    for place in [&places.data, &places.record] {
        let text = std::fs::read_to_string(place.join(MARKER_FILE)).unwrap();
        assert!(!text.contains(MASTER));
    }
    let window = gate(&core, &places);
    assert!(window.add_rule(&Allows::Tool("focus_pane".to_owned())));
    assert_eq!(window.rules().len(), 1);
    timeout(PATIENCE, core.stop()).await.unwrap();

    // Mimir is not running: the vault goes elsewhere, the rule and the
    // developer mode are planted, the record's traces of the vault go.
    let moved = places.root.join("moved-away");
    std::fs::rename(&places.vault, &moved).unwrap();
    plant(&places);
    take_what_the_record_leaves(&places);

    let core = start(&places);
    assert_eq!(status(&core).await, VaultStatus::Missing);
    let window = gate(&core, &places);
    assert_eq!(window.seal_state(), SealState::Gone);
    assert!(window.rules().is_empty(), "no rule holds");
    assert!(!window.developer().on, "the developer mode is off");
    // No vault is set up over the missing one.
    let over = ask(
        &core,
        Request::SetUpVault {
            master: text(NEW_MASTER),
        },
    )
    .await;
    assert!(is_error(&over, ErrorCode::Invalid), "{over:?}");
    assert!(!places.vault.exists(), "nothing was set up");
    // The markers stay: a start does not wear them away.
    assert_eq!(read_in(&places.data), Some(marker.clone()));
    timeout(PATIENCE, core.stop()).await.unwrap();

    // The vault is put back: it opens as before, its seal holds, and what
    // was planted counts only once the user confirms it.
    std::fs::rename(&moved, &places.vault).unwrap();
    let core = start(&places);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    let unlock = Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, unlock).await, Response::Done);
    assert_eq!(status(&core).await, VaultStatus::Unlocked);
    let window = gate(&core, &places);
    assert!(matches!(window.seal_state(), SealState::Open { .. }));
    assert_eq!(window.rules().len(), 1, "only the sealed rule holds");
    assert!(
        !window.developer().on,
        "the planted developer mode does not"
    );
    assert_eq!(window.unconfirmed().len(), 2, "both planted are listed");
    assert_eq!(read_in(&places.data), Some(marker));
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// The user's word that the vault is gone: the markers go from both
/// places, the vault is "not set up", rights entries count as stored, the
/// word is in the log, and a new vault gets markers of its own. On the old
/// code there is neither the request nor a marker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_users_word_that_the_vault_is_gone_removes_the_markers_and_is_logged() {
    let places = places();
    let core = start(&places);
    let set_up = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    let old = read_in(&places.data).expect("a marker");
    // While the vault is there, nothing is missing: the word is refused.
    let early = ask(&core, Request::ConfirmVaultGone {}).await;
    assert!(is_error(&early, ErrorCode::Invalid), "{early:?}");
    assert!(read_in(&places.data).is_some());
    timeout(PATIENCE, core.stop()).await.unwrap();

    std::fs::remove_dir_all(&places.vault).unwrap();
    take_what_the_record_leaves(&places);
    plant(&places);

    let core = start(&places);
    assert_eq!(status(&core).await, VaultStatus::Missing);
    assert_eq!(
        ask(&core, Request::ConfirmVaultGone {}).await,
        Response::Done
    );
    for place in [&places.data, &places.record] {
        assert!(
            std::fs::symlink_metadata(place.join(MARKER_FILE)).is_err(),
            "a marker is left in {}",
            place.display()
        );
    }
    assert_eq!(status(&core).await, VaultStatus::NotSetUp);
    let window = gate(&core, &places);
    // Not "no vault" as on a machine that never had one: what gives a right
    // counts only for the run of the user's word (finding P9 of the fifth
    // review).
    assert_eq!(window.seal_state(), SealState::AfterVault);
    for place in [&places.data, &places.record] {
        assert!(place.join(mimir_core::vault_marker::ENDED_FILE).is_file());
    }
    // What lay there when the word was given counted for nothing without
    // its vault and may have been planted: it waits for a confirmation
    // (finding N6 of the fourth review; before, it all counted at once).
    assert_eq!(window.rules().len(), 0, "the planted rule does not count");
    assert!(!window.developer().on, "nor does the planted mode");
    let waiting = window.unconfirmed();
    assert_eq!(waiting.len(), 2, "{waiting:?}");
    let rule = waiting
        .iter()
        .find(|entry| entry.kind == mimir_core::access::SealedKind::Rule)
        .expect("the rule is listed");
    assert!(window.confirm(window.clicked(), rule));
    assert_eq!(window.rules().len(), 1, "confirmed, it counts as stored");
    // The entries about the vault stand in the log of hooks, beside the
    // one of the control interface.
    let log = AuditLog::open(&places.audit.join(mimir_core::hook_server::LOG_DIRECTORY)).unwrap();
    let words: Vec<String> = log
        .recent(50)
        .unwrap()
        .entries
        .into_iter()
        .map(|entry| entry.tool)
        .collect();
    assert!(
        words.iter().any(|word| word == "vault_gone_confirmed"),
        "{words:?}"
    );

    // A new vault now, with markers of its own.
    let anew = Request::SetUpVault {
        master: text(NEW_MASTER),
    };
    assert_eq!(ask(&core, anew).await, Response::Done);
    let new = read_in(&places.record).expect("a new marker");
    assert_ne!(new.vault, old.vault);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// A vault set up before the markers existed gets them at the next start,
/// and deleting the vault in the window takes them with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_vault_gets_its_markers_at_the_start_and_loses_them_when_deleted() {
    let places = places();
    let core = start(&places);
    let set_up = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    timeout(PATIENCE, core.stop()).await.unwrap();
    // As a vault of before: no marker anywhere.
    for place in [&places.data, &places.record] {
        std::fs::remove_file(place.join(MARKER_FILE)).unwrap();
    }
    let core = start(&places);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    assert!(read_in(&places.data).is_some());
    assert!(read_in(&places.record).is_some());

    // A wrong word ends nothing, and leaves nothing of an end behind: this run
    // never read what the vault restricts (`limits_beside.rs`).
    let beside = places.data.join(mimir_core::seal::BESIDE_KIND);
    let left = || -> Vec<String> {
        std::fs::read_dir(&beside)
            .into_iter()
            .flatten()
            .flatten()
            .map(|file| std::fs::read_to_string(file.path()).unwrap())
            .filter(|text| text.contains("rebuilt"))
            .collect()
    };
    let wrong = Request::DeleteVault {
        proof: mimir_proto::VaultProof::Master {
            master: text(NEW_MASTER),
        },
        name: vault_name(&places.vault),
    };
    assert!(matches!(ask(&core, wrong).await, Response::Error { .. }));
    assert_eq!(left(), Vec::<String>::new());

    let delete = Request::DeleteVault {
        proof: mimir_proto::VaultProof::Master {
            master: text(MASTER),
        },
        name: vault_name(&places.vault),
    };
    assert!(matches!(
        ask(&core, delete).await,
        Response::Vault {
            status: VaultStatus::NotSetUp,
            ..
        }
    ));
    assert!(std::fs::symlink_metadata(places.data.join(MARKER_FILE)).is_err());
    assert!(std::fs::symlink_metadata(places.record.join(MARKER_FILE)).is_err());
    // Deleted without ever having been open here: the strictest holds, and
    // the file says so.
    let left = left();
    assert_eq!(left.len(), 1);
    assert!(left[0].contains("\"rebuilt\": true"), "{left:?}");
    assert_eq!(status(&core).await, VaultStatus::NotSetUp);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Where the disk did not take what a deleted vault restricted, its marker stays
/// for the next start (`Seals::vault_ended_with`). A vault set up in the same run
/// is another one: it gets a marker of its own. Fails if the old one is kept
/// (`Request::SetUpVault` that only writes markers, which leaves one that lies
/// there as it is).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_marker_an_end_had_to_leave_is_not_the_one_of_the_next_vault() {
    /// The file of the register beside the vault (`mimir_core::seal::beside`).
    const FILE: &str = "11a1750be51de07e11a1750be51de07e.json";
    let places = places();
    let core = start(&places);
    let set_up = || Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let old = read_in(&places.data).unwrap();
    // No file can take the name of a directory with something in it.
    let in_the_way = places.data.join(mimir_core::seal::BESIDE_KIND).join(FILE);
    let _ = std::fs::remove_file(&in_the_way);
    std::fs::create_dir_all(in_the_way.join("something")).unwrap();
    let delete = Request::DeleteVault {
        proof: mimir_proto::VaultProof::Master {
            master: text(MASTER),
        },
        name: vault_name(&places.vault),
    };
    let answer = ask(&core, delete).await;
    assert!(matches!(answer, Response::Vault { .. }), "{answer:?}");
    assert_eq!(status(&core).await, VaultStatus::NotSetUp);
    let left = read_in(&places.data).expect("the marker stays for the next start");
    assert_eq!(left.vault, old.vault);

    std::fs::remove_dir_all(&in_the_way).unwrap();
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    for place in [&places.data, &places.record] {
        let new = read_in(place).expect("a marker of the new vault");
        assert_ne!(new.vault, old.vault);
    }
    timeout(PATIENCE, core.stop()).await.unwrap();
}

fn vault_name(vault: &Path) -> String {
    vault.file_name().unwrap().to_string_lossy().into_owned()
}
