//! Secrets as the core keeps them for its clients: in the vault, by the
//! profile they belong to, and never where they could be read.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::{Path, PathBuf};
use std::time::Duration;

use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::SshProfile;
use mimir_proto::{ErrorCode, KeptSecret, Request, Response, SecretSlot, SecretText, VaultStatus};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(30);
const MASTER: &str = "not-a-real-master-password";
const PASSWORD: &str = "not-a-real-password";

/// A core that keeps its data in `data` and its vault in `vault`, if it
/// has a place for one.
fn start(data: &Path, vault: Option<&Path>) -> Core {
    let (core, _events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.to_owned()),
        vault: vault.map(Path::to_owned),
        ..CoreOptions::default()
    });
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

async fn vault(core: &Core) -> (VaultStatus, Vec<KeptSecret>) {
    match ask(core, Request::Vault {}).await {
        Response::Vault { status, kept } => (status, kept),
        other => panic!("nothing about the vault: {other:?}"),
    }
}

async fn saved(core: &Core, name: &str) -> SshProfile {
    let profile = Box::new(SshProfile {
        name: name.to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        ..SshProfile::default()
    });
    match ask(core, Request::SaveProfile { profile }).await {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    }
}

fn is_error(response: &Response, expected: ErrorCode) -> bool {
    matches!(response, Response::Error { code, .. } if *code == expected)
}

fn kept(profile: &SshProfile, slot: SecretSlot) -> KeptSecret {
    KeptSecret {
        profile: profile.id.clone(),
        slot,
    }
}

/// Every file below `directory`.
fn files(directory: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut left = vec![directory.to_owned()];
    while let Some(next) = left.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found
}

#[tokio::test]
async fn a_secret_of_a_profile_is_kept_in_the_vault_and_only_while_it_is_open() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let core = start(&directory.path().join("data"), Some(&place));
    let profile = saved(&core, "Build box").await;

    // Nobody chose a master password yet: nothing is kept, and nothing
    // can be.
    assert_eq!(vault(&core).await, (VaultStatus::NotSetUp, vec![]));
    let early = Request::StoreSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
        secret: text(PASSWORD),
    };
    assert!(is_error(
        &ask(&core, early.clone()).await,
        ErrorCode::Locked
    ));
    // A master password that is none is not taken.
    let weak = Request::SetUpVault {
        master: text("short"),
    };
    assert!(is_error(&ask(&core, weak).await, ErrorCode::Invalid));

    let set_up = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up.clone()).await, Response::Done);
    assert_eq!(vault(&core).await, (VaultStatus::Unlocked, vec![]));
    // Once: a second master password would lock the first secrets out.
    assert!(is_error(&ask(&core, set_up).await, ErrorCode::Invalid));

    assert_eq!(ask(&core, early.clone()).await, Response::Done);
    assert_eq!(
        vault(&core).await,
        (
            VaultStatus::Unlocked,
            vec![kept(&profile, SecretSlot::Login)]
        )
    );

    // Locked: what is kept is still named, and nothing more is taken.
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    assert_eq!(
        vault(&core).await,
        (VaultStatus::Locked, vec![kept(&profile, SecretSlot::Login)])
    );
    assert!(is_error(&ask(&core, early).await, ErrorCode::Locked));
    let wrong = Request::UnlockVault {
        master: text("not-the-master-password"),
    };
    assert!(is_error(&ask(&core, wrong).await, ErrorCode::WrongSecret));
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    let right = Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, right).await, Response::Done);
    assert_eq!(vault(&core).await.0, VaultStatus::Unlocked);

    // Forgetting a secret takes it out of the vault.
    let forget = Request::ForgetSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
    };
    assert_eq!(ask(&core, forget.clone()).await, Response::Done);
    assert_eq!(vault(&core).await, (VaultStatus::Unlocked, vec![]));
    // What is gone is gone already.
    assert_eq!(ask(&core, forget).await, Response::Done);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn the_next_run_finds_the_vault_locked_and_no_file_holds_a_secret() {
    let directory = tempfile::tempdir().unwrap();
    let (data, place) = (
        directory.path().join("data"),
        directory.path().join("vault"),
    );
    let core = start(&data, Some(&place));
    let profile = saved(&core, "Build box").await;
    let set_up = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    for (slot, secret) in [
        (SecretSlot::Login, PASSWORD),
        (SecretSlot::Jump, "not-a-real-jump-password"),
    ] {
        let store = Request::StoreSecret {
            profile: profile.id.clone(),
            slot,
            secret: text(secret),
        };
        assert_eq!(ask(&core, store).await, Response::Done);
    }
    timeout(PATIENCE, core.stop()).await.unwrap();

    // Nothing the core wrote anywhere has a secret in the clear.
    for file in files(directory.path()) {
        let bytes = std::fs::read(&file).unwrap();
        for secret in [MASTER, PASSWORD, "not-a-real-jump-password"] {
            let found = bytes
                .windows(secret.len())
                .any(|window| window == secret.as_bytes());
            assert!(!found, "{} holds {secret:?}", file.display());
        }
    }

    let core = start(&data, Some(&place));
    let mut both = vec![
        kept(&profile, SecretSlot::Login),
        kept(&profile, SecretSlot::Jump),
    ];
    both.sort_by_key(|secret| secret.slot != SecretSlot::Login);
    assert_eq!(vault(&core).await, (VaultStatus::Locked, both));
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_secret_belongs_to_a_profile_that_is_there_and_goes_with_it() {
    let directory = tempfile::tempdir().unwrap();
    let core = start(
        &directory.path().join("data"),
        Some(&directory.path().join("vault")),
    );
    let set_up = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    let profile = saved(&core, "Build box").await;
    let other = saved(&core, "Staging").await;

    // No profile, no secret: an id that names none is refused.
    for nobody in ["", "0123456789abcdef0123456789abcdef", "../x", "not an id"] {
        let store = Request::StoreSecret {
            profile: nobody.to_owned(),
            slot: SecretSlot::Login,
            secret: text(PASSWORD),
        };
        assert!(
            is_error(&ask(&core, store).await, ErrorCode::Invalid),
            "{nobody:?}"
        );
    }
    for of in [&profile, &other] {
        let store = Request::StoreSecret {
            profile: of.id.clone(),
            slot: SecretSlot::Login,
            secret: text(PASSWORD),
        };
        assert_eq!(ask(&core, store).await, Response::Done);
    }

    // A profile that is deleted takes its secrets along, and no other's.
    assert_eq!(
        ask(&core, Request::DeleteProfile { id: profile.id }).await,
        Response::Done
    );
    assert_eq!(
        vault(&core).await,
        (VaultStatus::Unlocked, vec![kept(&other, SecretSlot::Login)])
    );
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_core_without_a_place_for_a_vault_says_so_and_takes_no_secret() {
    let directory = tempfile::tempdir().unwrap();
    let core = start(directory.path(), None);
    let profile = saved(&core, "Build box").await;

    assert_eq!(vault(&core).await, (VaultStatus::Unavailable, vec![]));
    for request in [
        Request::SetUpVault {
            master: text(MASTER),
        },
        Request::UnlockVault {
            master: text(MASTER),
        },
        Request::StoreSecret {
            profile: profile.id.clone(),
            slot: SecretSlot::Login,
            secret: text(PASSWORD),
        },
    ] {
        let refused = ask(&core, request).await;
        assert!(is_error(&refused, ErrorCode::Unavailable), "{refused:?}");
    }
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[test]
fn a_message_with_a_secret_does_not_show_it_when_it_is_printed() {
    let requests = [
        Request::SetUpVault {
            master: text(MASTER),
        },
        Request::UnlockVault {
            master: text(MASTER),
        },
        Request::StoreSecret {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            slot: SecretSlot::Jump,
            secret: text(PASSWORD),
        },
    ];
    for request in requests {
        let printed = format!("{request:?}");
        assert!(!printed.contains(MASTER), "{printed}");
        assert!(!printed.contains(PASSWORD), "{printed}");
    }
}
