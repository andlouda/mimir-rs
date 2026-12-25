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
    may_leave_in_export, read_export, ImportPlan, Imported, Secret, SecretError, SecretId,
    SecretSource, Vault, EXPORT_MAGIC,
};
use mimir_core::ssh_keys::{handle_secret_id, seed_secret_id, KeyStore};
use mimir_core::store::Store;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{ErrorCode, Request, Response, SecretText, VaultProof};
use tokio::time::timeout;

#[path = "vault_export/sealed_file.rs"]
mod sealed_file;
#[path = "vault_export/secrets_of_ssh_keys.rs"]
mod secrets_of_ssh_keys;
#[path = "vault_export/through_the_core.rs"]
mod through_the_core;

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
/// Names of secrets of profiles, as the core gives them: `ssh/`, the id of
/// a profile (32 characters of 0-9 and a-f), and the slot. Only such a
/// name leaves the vault in an export.
const ALPHA_PROFILE: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"; // gitleaks:allow (test dummy, not a key)
const ALPHA: &str = "ssh/a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1/login"; // gitleaks:allow (test dummy, not a key)
const BRAVO: &str = "ssh/b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2/login"; // gitleaks:allow (test dummy, not a key)
const CHARLIE: &str = "ssh/c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3/jump"; // gitleaks:allow (test dummy, not a key)
const DELTA: &str = "ssh/d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4/login"; // gitleaks:allow (test dummy, not a key)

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
    vault.put(&id(ALPHA), &secret(FIRST)).unwrap();
    vault.put(&id(BRAVO), &secret(SECOND)).unwrap();
    vault.put(&id(CHARLIE), &secret(THIRD)).unwrap();
    let exports = root.join("exports");
    std::fs::create_dir(&exports).unwrap();
    std::fs::set_permissions(&exports, std::fs::Permissions::from_mode(0o700)).unwrap();
    (vault, exports)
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
