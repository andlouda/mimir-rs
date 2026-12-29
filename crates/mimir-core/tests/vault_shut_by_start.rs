//! A run that was started with code loaded into it does not open the vault
//! (`docs/SPEC.md`, "Womit dieser Lauf gestartet wurde"; finding T5 of the
//! audit of 25 December 2026). The program finds out how it was started
//! (`mimir_ui::started_with`); the core is told the reason and keeps the
//! vault shut, with no "open anyway".

use std::path::PathBuf;
use std::time::Duration;

use mimir_core::harden::Hardened;
use mimir_core::hook_server::HookListener;
use mimir_core::secrets::{Secret, Vault};
use mimir_core::{Core, CoreOptions};
use mimir_proto::{ErrorCode, Request, Response, SecretText, VaultProof, VaultStatus};
use tokio::time::timeout;

const MASTER: &str = "not-a-real-master-password";
const OTHER_MASTER: &str = "another-made-up-master-password";
const PATIENCE: Duration = Duration::from_secs(60);
const REASON: &str = "this run was started with LD_PRELOAD (a made-up reason of the test)";

struct Places {
    _root: tempfile::TempDir,
    data: PathBuf,
    vault: PathBuf,
    run: PathBuf,
    audit: PathBuf,
}

fn places() -> Places {
    use std::os::unix::fs::PermissionsExt as _;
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
    }
}

/// A core as the program starts it, with the memory protected or not and
/// with the reason the start gives for a shut vault, if any.
fn start(places: &Places, memory: Hardened, shut: Option<&str>) -> Core {
    let hooks = HookListener::bind(&places.run.join("hook.sock"), &places.audit)
        .expect("the socket is bound");
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(places.data.clone()),
        vault: Some(places.vault.clone()),
        hooks: Some(hooks),
        memory,
        vault_shut_by_start: shut.map(str::to_owned),
        ..CoreOptions::default()
    });
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    core
}

fn vault_set_up(places: &Places) {
    let vault = Vault::open(&places.vault);
    vault
        .set_up(&Secret::new(MASTER.as_bytes().to_vec()))
        .expect("set up");
    vault.lock();
}

fn text(typed: &str) -> SecretText {
    SecretText::new(typed.to_owned())
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

async fn status(core: &Core) -> VaultStatus {
    match ask(core, Request::Vault {}).await {
        Response::Vault { status, .. } => status,
        other => panic!("{other:?}"),
    }
}

/// The refusal of the core with the reason the start gave.
fn is_shut(response: &Response) -> bool {
    matches!(
        response,
        Response::Error { code: ErrorCode::Unavailable, message } if message == REASON
    )
}

/// Fails without the first lines of `MemoryGuard::lets_open` and
/// `MemoryGuard::open_anyway` in `crates/mimir-core/src/core.rs` (the ones
/// that ask `shut_by_start`): the first unlock below then opens the vault.
#[tokio::test]
async fn a_run_started_with_loaded_code_opens_no_vault_and_offers_no_way_around() {
    let places = places();
    vault_set_up(&places);
    let core = start(&places, Hardened::WHOLE, Some(REASON));

    // Not with the right master password.
    let refused = ask(
        &core,
        Request::UnlockVault {
            master: text(MASTER),
        },
    )
    .await;
    assert!(is_shut(&refused), "{refused:?}");
    assert_eq!(status(&core).await, VaultStatus::Locked);

    // No new master password either: that reads every secret.
    let changed = ask(
        &core,
        Request::ChangeMasterPassword {
            old: text(MASTER),
            new: text(OTHER_MASTER),
        },
    )
    .await;
    assert!(is_shut(&changed), "{changed:?}");

    // And there is nothing to choose: "open anyway" is for a memory that
    // is not protected, not for code that may already be inside.
    let chosen = ask(&core, Request::OpenVaultUnprotected {}).await;
    assert!(is_shut(&chosen), "{chosen:?}");
    let again = ask(
        &core,
        Request::UnlockVault {
            master: text(MASTER),
        },
    )
    .await;
    assert!(is_shut(&again), "{again:?}");
    assert_eq!(status(&core).await, VaultStatus::Locked);
}

/// The same where the memory is not protected either: the choice "open
/// anyway" exists there, and it must not lift what the start shut.
///
/// Fails if `MemoryGuard::open_anyway` takes the choice before it asks
/// `shut_by_start`, or if `lets_open` asks the choice first.
#[tokio::test]
async fn open_anyway_does_not_lift_what_the_start_shut() {
    let places = places();
    vault_set_up(&places);
    let not_hardened = Hardened {
        not_dumpable: false,
        no_core_file: true,
        ..Hardened::WHOLE
    };
    let core = start(&places, not_hardened, Some(REASON));

    let chosen = ask(&core, Request::OpenVaultUnprotected {}).await;
    assert!(is_shut(&chosen), "{chosen:?}");
    let refused = ask(
        &core,
        Request::UnlockVault {
            master: text(MASTER),
        },
    )
    .await;
    assert!(is_shut(&refused), "{refused:?}");
    assert_eq!(status(&core).await, VaultStatus::Locked);
}

/// Without a reason from the start nothing changes: the vault opens as it
/// always did.
#[tokio::test]
async fn a_run_started_plainly_opens_the_vault() {
    let places = places();
    vault_set_up(&places);
    let core = start(&places, Hardened::WHOLE, None);

    let opened = ask(
        &core,
        Request::UnlockVault {
            master: text(MASTER),
        },
    )
    .await;
    assert!(
        !matches!(opened, Response::Error { .. }),
        "the vault opens: {opened:?}"
    );
    assert_eq!(status(&core).await, VaultStatus::Unlocked);
}

fn by_master() -> VaultProof {
    VaultProof::Master {
        master: text(MASTER),
    }
}

fn by_key() -> VaultProof {
    VaultProof::Key {
        way: "no-such-way".to_owned(),
        pin: text("0000"),
        confirmed: false,
    }
}

/// Every request that proves something with the master password or a
/// hardware key, in a run whose vault is shut.
fn proof_requests(proof: fn() -> VaultProof) -> Vec<(&'static str, Request)> {
    vec![
        (
            "DeleteVault",
            Request::DeleteVault {
                proof: proof(),
                name: "vault".to_owned(),
            },
        ),
        (
            "RemoveVaultWay",
            Request::RemoveVaultWay {
                proof: proof(),
                way: "no-such-way".to_owned(),
            },
        ),
        (
            "AddVaultKey",
            Request::AddVaultKey {
                proof: proof(),
                name: "a key".to_owned(),
                pin: text("0000"),
                confirmed: false,
            },
        ),
        (
            // It hands every secret out, and was missing in this list until the
            // review of 25 December 2026.
            "ExportVault",
            Request::ExportVault {
                proof: proof(),
                file: "/nonexistent/mimir-export".to_owned(),
                passphrase: text("a-made-up-passphrase-of-the-test"),
            },
        ),
        ("StartSealsAnew", Request::StartSealsAnew { proof: proof() }),
        (
            "MakeRecordKeyAnew",
            Request::MakeRecordKeyAnew { proof: proof() },
        ),
        ("TakeOverVault", Request::TakeOverVault { proof: proof() }),
        (
            "ProveForVaultKey",
            Request::ProveForVaultKey {
                way: "no-such-way".to_owned(),
                pin: text("0000"),
                confirmed: false,
            },
        ),
        (
            "KeepOnlyVaultWays",
            Request::KeepOnlyVaultWays {
                proof: proof(),
                drop: vec!["no-such-way".to_owned()],
                new: Some(text("another-made-up-master-password")),
            },
        ),
        (
            "SetMasterByKey",
            Request::SetMasterByKey {
                way: "no-such-way".to_owned(),
                pin: text("0000"),
                confirmed: false,
                new: text("another-made-up-master-password"),
            },
        ),
        (
            "AnswerForNewVaultKey",
            Request::AnswerForNewVaultKey {
                way: "no-such-way".to_owned(),
                pin: text("0000"),
                confirmed: false,
            },
        ),
    ]
}

/// Whether a wrong master password was counted: the vault keeps that
/// count in a file of its directory (`docs/SPEC.md`, "Falsche
/// Master-Passwörter kosten Zeit"), written by the very step that derives
/// a key from what was typed.
fn an_attempt_was_counted(places: &Places) -> bool {
    places.vault.join("attempts.json").exists()
}

/// Finding NT-M5 of the review of 25 December 2026: the requests that
/// take a proof were not asked whether the vault is shut. Checking a
/// master password derives the key of the vault from it, so in a run that
/// said "code of somebody else may be in here" the master password, a PIN
/// and for a moment the key were in that memory, and the vault could be
/// deleted.
///
/// Fails without `memory.lets_open()?` at the head of `prove`, `proved`,
/// `add_key` and `answer_for_new_key`, or without the early check of
/// `Request::DeleteVault`, in `crates/mimir-core/src/core.rs`: the
/// requests then answer something else (a wrong way, a missing key, a
/// deleted vault), each after the proof was looked at.
#[tokio::test]
async fn no_request_takes_a_proof_in_a_run_whose_vault_the_start_shut() {
    let places = places();
    vault_set_up(&places);
    let core = start(&places, Hardened::WHOLE, Some(REASON));

    for proof in [by_master as fn() -> VaultProof, by_key] {
        for (name, request) in proof_requests(proof) {
            let refused = ask(&core, request).await;
            assert!(is_shut(&refused), "{name}: {refused:?}");
        }
    }
    // Also with the wrong master password: nothing counted it.
    let wrong = ask(
        &core,
        Request::DeleteVault {
            proof: VaultProof::Master {
                master: text(OTHER_MASTER),
            },
            name: "vault".to_owned(),
        },
    )
    .await;
    assert!(is_shut(&wrong), "{wrong:?}");
    // The vault is there as it was, and no key was derived from the wrong
    // password: nothing counted it.
    assert_eq!(status(&core).await, VaultStatus::Locked);
    assert!(!an_attempt_was_counted(&places));
}

/// The same guard for a memory that is not protected, which had the same
/// gap before this branch: no proof is taken until the user chose to open
/// the vault in this run. After the choice the requests are looked at
/// again (here: refused for their own reasons, not for the memory).
///
/// Fails without the same lines as the test above.
#[tokio::test]
async fn no_request_takes_a_proof_in_an_unprotected_memory_before_the_user_chose() {
    let places = places();
    vault_set_up(&places);
    let not_hardened = Hardened {
        not_dumpable: false,
        no_core_file: true,
        ..Hardened::WHOLE
    };
    let core = start(&places, not_hardened, None);
    let unprotected = |response: &Response| {
        matches!(
            response,
            Response::Error {
                code: ErrorCode::MemoryUnprotected,
                ..
            }
        )
    };

    for (name, request) in proof_requests(by_master) {
        let refused = ask(&core, request).await;
        assert!(unprotected(&refused), "{name}: {refused:?}");
    }
    assert_eq!(status(&core).await, VaultStatus::Locked);

    // The user's choice for this run: the guard lets proofs through again.
    let chosen = ask(&core, Request::OpenVaultUnprotected {}).await;
    assert!(!matches!(chosen, Response::Error { .. }), "{chosen:?}");
    let after = ask(
        &core,
        Request::RemoveVaultWay {
            proof: by_master(),
            way: "no-such-way".to_owned(),
        },
    )
    .await;
    assert!(!unprotected(&after), "judged on its own now: {after:?}");
}
