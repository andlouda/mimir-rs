//! Export and import of the vault (`docs/SPEC.md`, "Export und Import"):
//! only sealed under a passphrase of the export's own, never over a file,
//! never in clear, and an import that replaces nothing the user did not
//! choose one by one.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mimir_core::audit::AuditLog;
use mimir_core::hook_server::HookListener;
use mimir_core::secrets::{
    read_export, ImportPlan, Imported, Secret, SecretError, SecretId, SecretSource, Vault,
};
use mimir_core::{Core, CoreOptions};
use mimir_proto::{ErrorCode, Request, Response, SecretText, VaultProof};
use tokio::time::timeout;

const MASTER: &str = "not-a-real-master-password";
const OTHER_MASTER: &str = "another-made-up-master-password";
const PASSPHRASE: &str = "a-made-up-export-passphrase";
const WRONG_PASSPHRASE: &str = "not-the-export-passphrase";
/// Values of secrets, each easy to find in a file in clear or as hex.
const FIRST: &str = "made-up-secret-one";
const SECOND: &str = "made-up-secret-two";
const THIRD: &str = "made-up-secret-three";
const CHANGED: &str = "made-up-secret-changed";
const FOURTH: &str = "made-up-secret-four";
const PATIENCE: Duration = Duration::from_secs(60);

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

fn set_up(directory: &Path, master: &str) -> Vault {
    let vault = Vault::open(directory);
    vault.set_up(&secret(master)).expect("set up");
    vault
}

fn value(vault: &Vault, name: &str) -> Option<String> {
    vault
        .get(&id(name))
        .unwrap()
        .map(|found| String::from_utf8(found.expose().to_vec()).unwrap())
}

fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// A vault with three secrets, open, and a directory for exports beside
/// it that only its owner may write to.
fn with_three(root: &Path) -> (Vault, PathBuf) {
    let vault = set_up(&root.join("vault"), MASTER);
    vault.put(&id("ssh/alpha/login"), &secret(FIRST)).unwrap();
    vault.put(&id("ssh/bravo/login"), &secret(SECOND)).unwrap();
    vault.put(&id("ssh/charlie/jump"), &secret(THIRD)).unwrap();
    let exports = root.join("exports");
    std::fs::create_dir(&exports).unwrap();
    std::fs::set_permissions(&exports, std::fs::Permissions::from_mode(0o700)).unwrap();
    (vault, exports)
}

#[test]
fn an_export_is_sealed_under_its_own_passphrase_and_nothing_of_a_secret_stands_in_clear() {
    let root = tempfile::tempdir().unwrap();
    let (vault, exports) = with_three(root.path());
    let file = exports.join("backup.mimir-export");

    assert_eq!(vault.export_to(&file, &secret(PASSPHRASE)), Ok(3));

    // One file, for its owner alone.
    assert_eq!(std::fs::read_dir(&exports).unwrap().count(), 1);
    assert_eq!(mode(&file), 0o600);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("mimir-vault-export"), "{text}");
    // No value, no name of a secret and no passphrase, in clear or as hex.
    for clear in [
        FIRST, SECOND, THIRD, PASSPHRASE, MASTER, "ssh/", "alpha", "login",
    ] {
        assert!(!text.contains(clear), "{clear:?} stands in the export");
        assert!(
            !text.contains(&hex(clear)),
            "{clear:?} stands in the export as hex"
        );
    }

    // The passphrase opens it, and nothing else: not the master password.
    assert_eq!(
        read_export(&file, &secret(WRONG_PASSPHRASE)).map(|opened| opened.ids()),
        Err(SecretError::Wrong)
    );
    assert_eq!(
        read_export(&file, &secret(MASTER)).map(|opened| opened.ids()),
        Err(SecretError::Wrong)
    );
    let opened = read_export(&file, &secret(PASSPHRASE)).unwrap();
    assert_eq!(
        opened.ids(),
        [
            id("ssh/alpha/login"),
            id("ssh/bravo/login"),
            id("ssh/charlie/jump")
        ]
    );
    // What is opened shows its names when it is printed, and no value.
    let printed = format!("{opened:?}");
    for value in [FIRST, SECOND, THIRD] {
        assert!(!printed.contains(value), "{printed}");
    }
}

#[test]
fn an_export_is_refused_where_it_could_be_lost_or_read_and_never_written_over_a_file() {
    let root = tempfile::tempdir().unwrap();
    let (vault, exports) = with_three(root.path());

    // Something at the path stays as it was.
    let there = exports.join("there");
    std::fs::write(&there, "the user's own file").unwrap();
    assert_eq!(
        vault.export_to(&there, &secret(PASSPHRASE)),
        Err(SecretError::FileThere)
    );
    assert_eq!(
        std::fs::read_to_string(&there).unwrap(),
        "the user's own file"
    );

    // No relative path, no place in a directory anybody may write to, none
    // inside the vault.
    let open_to_all = root.path().join("open-to-all");
    std::fs::create_dir(&open_to_all).unwrap();
    std::fs::set_permissions(&open_to_all, std::fs::Permissions::from_mode(0o777)).unwrap();
    for place in [
        PathBuf::from("backup.mimir-export"),
        open_to_all.join("backup.mimir-export"),
        root.path().join("vault").join("backup.mimir-export"),
        root.path().join("vault/secrets/backup.mimir-export"),
        root.path().join("nowhere/backup.mimir-export"),
    ] {
        assert_eq!(
            vault.export_to(&place, &secret(PASSPHRASE)),
            Err(SecretError::NoPlace),
            "{place:?}"
        );
        assert!(!place.exists(), "{place:?}");
    }

    // A passphrase shorter than a master password may be.
    let file = exports.join("backup.mimir-export");
    assert_eq!(
        vault.export_to(&file, &secret("short")),
        Err(SecretError::WeakPassphrase)
    );
    // A locked vault exports nothing.
    vault.lock();
    assert_eq!(
        vault.export_to(&file, &secret(PASSPHRASE)),
        Err(SecretError::Locked)
    );
    assert!(!file.exists());
    assert_eq!(std::fs::read_dir(&exports).unwrap().count(), 1);
}

#[test]
fn an_export_that_was_changed_or_asks_for_less_work_does_not_open() {
    let root = tempfile::tempdir().unwrap();
    let (vault, exports) = with_three(root.path());
    let file = exports.join("backup.mimir-export");
    vault.export_to(&file, &secret(PASSPHRASE)).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    let written: serde_json::Value = serde_json::from_str(&text).unwrap();

    let changed = |key: &str, to: serde_json::Value| {
        let mut copy = written.clone();
        copy[key] = to;
        let place = exports.join(format!("changed-{key}"));
        std::fs::write(&place, copy.to_string()).unwrap();
        read_export(&place, &secret(PASSPHRASE)).map(|opened| opened.ids())
    };
    // Less work than the vault asks for makes guessing cheap.
    assert_eq!(
        changed("memory_kib", serde_json::json!(8)),
        Err(SecretError::Damaged)
    );
    assert_eq!(
        changed("passes", serde_json::json!(1)),
        Err(SecretError::Damaged)
    );
    assert_eq!(
        changed("format", serde_json::json!(2)),
        Err(SecretError::Damaged)
    );
    assert_eq!(
        changed("magic", serde_json::json!("something-else")),
        Err(SecretError::Damaged)
    );
    // More work than it asks for is bound to the sealed part: the same
    // file with another number opens nothing.
    assert_eq!(
        changed("passes", serde_json::json!(4)),
        Err(SecretError::Wrong)
    );
    // A salt or a sealed byte changed: nothing opens.
    let salt = written["salt"].as_str().unwrap();
    let other_salt = format!(
        "{}{}",
        if salt.starts_with('0') { "1" } else { "0" },
        &salt[1..]
    );
    assert_eq!(
        changed("salt", serde_json::json!(other_salt)),
        Err(SecretError::Wrong)
    );
    let sealed = written["sealed"].as_str().unwrap();
    let last = sealed.len() - 1;
    let flipped = format!(
        "{}{}",
        &sealed[..last],
        if sealed.ends_with('0') { "1" } else { "0" }
    );
    assert_eq!(
        changed("sealed", serde_json::json!(flipped)),
        Err(SecretError::Wrong)
    );
    // A field nobody wrote.
    assert_eq!(
        changed("names", serde_json::json!(["ssh/alpha/login"])),
        Err(SecretError::Damaged)
    );
}

#[test]
fn an_import_adds_what_is_new_and_replaces_a_conflict_only_where_it_was_chosen() {
    let root = tempfile::tempdir().unwrap();
    let (vault, exports) = with_three(root.path());
    let file = exports.join("backup.mimir-export");
    vault.export_to(&file, &secret(PASSPHRASE)).unwrap();

    // Another vault: one secret the same, one of another value, one of
    // its own, and one missing.
    let other = set_up(&root.path().join("other"), OTHER_MASTER);
    other.put(&id("ssh/bravo/login"), &secret(SECOND)).unwrap();
    other
        .put(&id("ssh/charlie/jump"), &secret(CHANGED))
        .unwrap();
    other.put(&id("ssh/delta/login"), &secret(FOURTH)).unwrap();
    let opened = read_export(&file, &secret(PASSPHRASE)).unwrap();

    // Looking changes nothing.
    assert_eq!(
        other.plan_import(&opened),
        Ok(ImportPlan {
            new: vec![id("ssh/alpha/login")],
            same: vec![id("ssh/bravo/login")],
            conflicts: vec![id("ssh/charlie/jump")],
        })
    );
    assert_eq!(value(&other, "ssh/alpha/login"), None);

    // Nothing chosen: the conflict keeps the vault's value.
    assert_eq!(
        other.import(&opened, &[]),
        Ok(Imported {
            added: 1,
            replaced: 0,
            kept: 1,
            same: 1,
        })
    );
    assert_eq!(value(&other, "ssh/alpha/login").as_deref(), Some(FIRST));
    assert_eq!(value(&other, "ssh/charlie/jump").as_deref(), Some(CHANGED));
    assert_eq!(value(&other, "ssh/delta/login").as_deref(), Some(FOURTH));

    // A name that is no conflict replaces nothing; the chosen one does.
    assert_eq!(
        other.import(&opened, &[id("ssh/delta/login"), id("ssh/charlie/jump")]),
        Ok(Imported {
            added: 0,
            replaced: 1,
            kept: 0,
            same: 2,
        })
    );
    assert_eq!(value(&other, "ssh/charlie/jump").as_deref(), Some(THIRD));
    assert_eq!(value(&other, "ssh/delta/login").as_deref(), Some(FOURTH));

    // Into a locked vault nothing goes.
    other.lock();
    assert_eq!(other.plan_import(&opened), Err(SecretError::Locked));
    assert_eq!(other.import(&opened, &[]), Err(SecretError::Locked));
}

// The same through the core, as the page asks for it.

struct Places {
    _root: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    vault: PathBuf,
    exports: PathBuf,
    socket: PathBuf,
    audit: PathBuf,
}

fn places() -> Places {
    let root_dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root_dir.path()).unwrap();
    let run = root.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let exports = root.join("exports");
    std::fs::create_dir(&exports).unwrap();
    std::fs::set_permissions(&exports, std::fs::Permissions::from_mode(0o700)).unwrap();
    Places {
        _root: root_dir,
        data: root.join("data"),
        vault: root.join("vault"),
        socket: run.join("hook.sock"),
        audit: root.join("audit"),
        exports,
        root,
    }
}

/// A core with a vault, and with the log of hooks if `logged`.
fn start(places: &Places, logged: bool) -> Core {
    let hooks = logged
        .then(|| HookListener::bind(&places.socket, &places.audit).expect("the socket is bound"));
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(places.data.clone()),
        vault: Some(places.vault.clone()),
        hooks,
        ..CoreOptions::default()
    });
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    core
}

fn text(typed: &str) -> SecretText {
    SecretText::new(typed.to_owned())
}

/// Asks, and checks that the answer shows nothing that was typed or kept.
async fn ask(core: &Core, request: Request) -> Response {
    let response = timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time");
    let printed = format!("{response:?}");
    for typed in [
        MASTER,
        PASSPHRASE,
        WRONG_PASSPHRASE,
        FIRST,
        SECOND,
        THIRD,
        CHANGED,
    ] {
        assert!(!printed.contains(typed), "{typed:?} shows in {printed}");
    }
    response
}

fn is_error(response: &Response, expected: ErrorCode) -> bool {
    matches!(response, Response::Error { code, .. } if *code == expected)
}

fn by_master(master: &str) -> VaultProof {
    VaultProof::Master {
        master: text(master),
    }
}

fn export(proof: VaultProof, file: &Path, passphrase: &str) -> Request {
    Request::ExportVault {
        proof,
        file: file.to_str().unwrap().to_owned(),
        passphrase: text(passphrase),
    }
}

/// The tools of the entries the user caused in the log of hooks.
fn logged_by_user(places: &Places) -> Vec<String> {
    let log = AuditLog::open(&places.audit.join("hooks")).unwrap();
    log.recent(100)
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.role == "user")
        .inspect(|entry| {
            // An entry of the vault names nothing.
            assert_eq!(
                (entry.pane, &entry.profile, &entry.address),
                (None, &None, &None)
            );
        })
        .map(|entry| entry.tool)
        .collect()
}

/// The files that hold secrets of a vault in `directory`, as they are.
fn vault_files(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found: Vec<(PathBuf, Vec<u8>)> = std::fs::read_dir(directory.join("secrets"))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
    found.sort();
    found
}

#[tokio::test]
async fn the_core_exports_only_an_open_vault_with_a_proof_and_logs_it_first() {
    let places = places();
    let file = places.exports.join("backup.mimir-export");

    // Without the log of hooks nothing is exported: nothing happens that
    // the log does not know of.
    {
        let core = start(&places, false);
        let set_up = Request::SetUpVault {
            master: text(MASTER),
        };
        assert_eq!(ask(&core, set_up).await, Response::Done);
        let unlogged = ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await;
        assert!(is_error(&unlogged, ErrorCode::Unavailable), "{unlogged:?}");
        assert!(!file.exists());
        core.stop().await;
    }

    let core = start(&places, true);
    let vault = Vault::open(&places.vault);
    vault.unlock(&secret(MASTER)).unwrap();
    vault.put(&id("ssh/alpha/login"), &secret(FIRST)).unwrap();
    vault.lock();

    // A locked vault: nothing.
    let locked = ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    let unlock = Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, unlock).await, Response::Done);

    // A wrong proof: nothing, though the vault is open.
    let wrong = ask(&core, export(by_master(OTHER_MASTER), &file, PASSPHRASE)).await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    // No place for it, or a passphrase that is too short: nothing.
    let open_to_all = places.root.join("open-to-all");
    std::fs::create_dir(&open_to_all).unwrap();
    std::fs::set_permissions(&open_to_all, std::fs::Permissions::from_mode(0o777)).unwrap();
    let nowhere = open_to_all.join("backup.mimir-export");
    let refused = ask(&core, export(by_master(MASTER), &nowhere, PASSPHRASE)).await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    let short = ask(&core, export(by_master(MASTER), &file, "short")).await;
    assert!(is_error(&short, ErrorCode::Invalid), "{short:?}");
    assert!(!file.exists() && !nowhere.exists());
    assert!(logged_by_user(&places).is_empty());

    let done = ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await;
    assert_eq!(done, Response::VaultExported { secrets: 1 });
    assert_eq!(mode(&file), 0o600);
    assert_eq!(logged_by_user(&places), ["vault_exported"]);

    // Never over a file, its own export either.
    let before = std::fs::read(&file).unwrap();
    let again = ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await;
    assert!(is_error(&again, ErrorCode::Invalid), "{again:?}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(logged_by_user(&places), ["vault_exported"]);
    core.stop().await;
}

#[tokio::test]
async fn the_core_shows_what_an_import_would_do_and_replaces_only_what_was_chosen() {
    let places = places();
    let file = places.exports.join("backup.mimir-export");
    // An export of another vault.
    {
        let from = set_up(&places.root.join("from"), OTHER_MASTER);
        from.put(&id("ssh/alpha/login"), &secret(FIRST)).unwrap();
        from.put(&id("ssh/bravo/login"), &secret(SECOND)).unwrap();
        from.put(&id("ssh/charlie/jump"), &secret(THIRD)).unwrap();
        from.export_to(&file, &secret(PASSPHRASE)).unwrap();
    }
    let core = start(&places, true);
    let set_up_here = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up_here).await, Response::Done);
    let vault = Vault::open(&places.vault);
    vault.unlock(&secret(MASTER)).unwrap();
    vault.put(&id("ssh/bravo/login"), &secret(SECOND)).unwrap();
    vault
        .put(&id("ssh/charlie/jump"), &secret(CHANGED))
        .unwrap();
    let path = file.to_str().unwrap().to_owned();
    let read = |passphrase: &str| Request::ReadVaultExport {
        file: path.clone(),
        passphrase: text(passphrase),
    };
    let import = |replace: &[&str]| Request::ImportVault {
        file: path.clone(),
        passphrase: text(PASSPHRASE),
        replace: replace.iter().map(|name| (*name).to_owned()).collect(),
    };

    let wrong = ask(&core, read(WRONG_PASSPHRASE)).await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    let before = vault_files(&places.vault);
    assert_eq!(
        ask(&core, read(PASSPHRASE)).await,
        Response::VaultExportHolds {
            new: vec!["ssh/alpha/login".to_owned()],
            same: vec!["ssh/bravo/login".to_owned()],
            conflicts: vec!["ssh/charlie/jump".to_owned()],
        }
    );
    // Looking wrote nothing, and nothing into the log.
    assert_eq!(vault_files(&places.vault), before);
    assert!(logged_by_user(&places).is_empty());

    assert_eq!(
        ask(&core, import(&[])).await,
        Response::VaultImported {
            added: 1,
            replaced: 0,
            kept: 1,
            same: 1,
        }
    );
    assert_eq!(value(&vault, "ssh/charlie/jump").as_deref(), Some(CHANGED));
    assert_eq!(value(&vault, "ssh/alpha/login").as_deref(), Some(FIRST));
    assert_eq!(
        ask(&core, import(&["ssh/charlie/jump"])).await,
        Response::VaultImported {
            added: 0,
            replaced: 1,
            kept: 0,
            same: 2,
        }
    );
    assert_eq!(value(&vault, "ssh/charlie/jump").as_deref(), Some(THIRD));
    assert_eq!(
        logged_by_user(&places),
        ["vault_imported", "vault_imported"]
    );

    // Into a locked vault nothing is read or imported.
    let lock = Request::LockVault {};
    assert_eq!(ask(&core, lock).await, Response::Done);
    let locked = ask(&core, import(&[])).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    let locked = ask(&core, read(PASSPHRASE)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    assert_eq!(
        logged_by_user(&places),
        ["vault_imported", "vault_imported"]
    );
    core.stop().await;
}
