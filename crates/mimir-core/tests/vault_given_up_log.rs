//! What a new key of the vault gave up stands in the log, once and only when
//! it was given up (`docs/SPEC.md`, "Format 4, und was nur bei offenem Tresor
//! endgültig wird"; review of the branch `p-vault-head`, M1 and L5).
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use mimir_core::audit::AuditLog;
use mimir_core::hook_server::HookListener;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{ErrorCode, Request, Response, SecretText};
use tokio::time::timeout;

const MASTER: &str = "not-a-real-master-password";
const NEW_MASTER: &str = "not-another-real-master-password";
const PATIENCE: Duration = Duration::from_secs(60);

fn text(typed: &str) -> SecretText {
    SecretText::new(typed.to_owned())
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

fn change(old: &str, new: &str) -> Request {
    Request::ChangeMasterPassword {
        old: text(old),
        new: text(new),
    }
}

fn is_error(answer: &Response, wanted: ErrorCode) -> bool {
    matches!(answer, Response::Error { code, .. } if *code == wanted)
}

fn given_up(audit: &Path) -> Vec<String> {
    let log = AuditLog::open(&audit.join("hooks")).unwrap();
    log.recent(100)
        .unwrap()
        .entries
        .into_iter()
        .map(|entry| entry.tool)
        .filter(|tool| tool.starts_with("vault_given_up_"))
        .collect()
}

/// Fails if a locked vault gets its new key although the key of the record is
/// gone, if an attempt that was refused is logged as a loss, or if the loss
/// itself is not logged.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_new_key_gave_up_is_logged_once_and_never_for_a_refused_attempt() {
    let root = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root.path()).unwrap();
    let run = root.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let audit = root.join("audit");
    let vault = root.join("vault");
    let hooks = HookListener::bind(&run.join("hook.sock"), &audit).expect("the socket is bound");
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(root.join("data")),
        vault: Some(vault.clone()),
        record: Some(root.join("record")),
        hooks: Some(hooks),
        ..CoreOptions::default()
    });
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let set_up = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    std::fs::remove_file(vault.join("secrets").join("record.x25519.json"))
        .expect("setting the vault up made the key of the record");

    let locked = ask(&core, change(MASTER, NEW_MASTER)).await;
    assert!(is_error(&locked, ErrorCode::Inconsistent), "{locked:?}");
    let unlock = Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, unlock).await, Response::Done);
    let wrong = ask(&core, change(NEW_MASTER, MASTER)).await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    assert_eq!(
        given_up(&audit),
        Vec::<String>::new(),
        "nothing is lost yet"
    );

    let changed = ask(&core, change(MASTER, NEW_MASTER)).await;
    assert_eq!(changed, Response::Done);
    assert_eq!(given_up(&audit), ["vault_given_up_record_key"]);
    // The next one gives up nothing more.
    let again = ask(&core, change(NEW_MASTER, MASTER)).await;
    assert_eq!(again, Response::Done);
    assert_eq!(given_up(&audit), ["vault_given_up_record_key"]);
    core.stop().await;
}
