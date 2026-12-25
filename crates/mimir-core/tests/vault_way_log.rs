//! A way into the vault that the user removes stands in the log of hooks
//! (`docs/SPEC.md`, "Den Tresor verwalten"), and a removal the core refuses
//! does not.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use mimir_core::audit::AuditLog;
use mimir_core::hook_server::HookListener;
use mimir_core::secrets::{Secret, Vault};
use mimir_core::{Core, CoreOptions};
use mimir_proto::{ErrorCode, Request, Response, SecretText, VaultProof};
use tokio::time::timeout;

const MASTER: &str = "not-a-real-master-password";
const PATIENCE: Duration = Duration::from_secs(60);

fn text(typed: &str) -> SecretText {
    SecretText::new(typed.to_owned())
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

fn remove(way: &str) -> Request {
    Request::RemoveVaultWay {
        proof: VaultProof::Master {
            master: text(MASTER),
        },
        way: way.to_owned(),
    }
}

/// The tools of the entries the user caused in the log of hooks.
fn logged_by_user(audit: &Path) -> Vec<String> {
    let log = AuditLog::open(&audit.join("hooks")).unwrap();
    log.recent(100)
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.role == "user")
        .map(|entry| entry.tool)
        .collect()
}

/// Fails if the core stops writing the entry, writes it before the way is
/// gone (the refused removal would be in the log), or writes it twice.
#[tokio::test]
async fn a_way_that_was_removed_is_in_the_log_and_one_that_was_kept_is_not() {
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let run = root.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let audit = root.join("audit");
    let place = root.join("vault");

    // A vault with its master password and one made-up hardware key.
    let vault = Vault::open(&place);
    vault
        .set_up(&Secret::new(MASTER.as_bytes().to_vec()))
        .unwrap();
    let key = vault
        .add_hardware_key("Desk key", &[1], [1; 32], &Secret::new(vec![2; 32]))
        .unwrap();
    let password = vault.ways().unwrap()[0].id.clone();
    vault.lock();

    let hooks = HookListener::bind(&run.join("hook.sock"), &audit).expect("the socket is bound");
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(root.join("data")),
        vault: Some(place),
        hooks: Some(hooks),
        ..CoreOptions::default()
    });
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let unlock = Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, unlock).await, Response::Done);
    let removals = || {
        logged_by_user(&audit)
            .into_iter()
            .filter(|tool| tool == "vault_way_removed")
            .count()
    };

    // One key alone would be left: the master password stays, and the log
    // does not say that it went.
    let kept = ask(&core, remove(&password)).await;
    assert!(
        matches!(
            kept,
            Response::Error {
                code: ErrorCode::TooFewWays,
                ..
            }
        ),
        "{kept:?}"
    );
    assert_eq!(removals(), 0);

    let gone = ask(&core, remove(&key.id)).await;
    assert!(matches!(gone, Response::VaultWays { .. }), "{gone:?}");
    assert_eq!(removals(), 1);
    core.stop().await;
}
