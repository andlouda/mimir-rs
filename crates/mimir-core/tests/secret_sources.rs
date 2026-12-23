//! The source of secrets a profile names: the vault, or the system's
//! keyring (`docs/SPEC.md`, "Der System-Schlüsselbund als zweite Quelle").
//! A profile reads and writes in its own source only; a keyring that is
//! missing or locked is said, and no other source stands in for it.
//!
//! The keyring here is always a stand-in: no test touches the keyring of
//! the user. No secret in this file is anyone's.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::keyring::{Keyring, KeyringBackend, KeyringError};
use mimir_core::secrets::{Secret, SecretError, SecretId, SecretSource, Sources, Vault};
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshProfile, SshPurpose};
use mimir_proto::{ErrorCode, Request, Response, SecretSlot, SecretText};
use tokio::time::timeout;

const MASTER: &str = "not-a-real-master-password";
const IN_THE_VAULT: &str = "made-up-secret-of-the-vault";
const IN_THE_KEYRING: &str = "made-up-secret-of-the-keyring";
const PATIENCE: Duration = Duration::from_secs(30);

/// How the stand-in keyring is right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mood {
    Open,
    Locked,
    Gone,
}

/// A keyring in memory, whose mood the test sets.
#[derive(Clone)]
struct StandIn {
    kept: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    mood: Arc<Mutex<Mood>>,
}

impl StandIn {
    fn new() -> Self {
        Self {
            kept: Arc::new(Mutex::new(BTreeMap::new())),
            mood: Arc::new(Mutex::new(Mood::Open)),
        }
    }

    fn set(&self, mood: Mood) {
        *self.mood.lock().unwrap() = mood;
    }

    fn holds(&self, id: &str) -> Option<String> {
        let kept = self.kept.lock().unwrap();
        kept.get(id)
            .map(|bytes| String::from_utf8(bytes.clone()).unwrap())
    }

    fn ready(&self) -> Result<(), KeyringError> {
        match *self.mood.lock().unwrap() {
            Mood::Open => Ok(()),
            Mood::Locked => Err(KeyringError::Locked),
            Mood::Gone => Err(KeyringError::Missing),
        }
    }
}

impl KeyringBackend for StandIn {
    fn get(&self, id: &str) -> Result<Option<Secret>, KeyringError> {
        self.ready()?;
        let kept = self.kept.lock().unwrap();
        Ok(kept.get(id).map(|bytes| Secret::new(bytes.clone())))
    }

    fn put(&self, id: &str, secret: &Secret) -> Result<(), KeyringError> {
        self.ready()?;
        let mut kept = self.kept.lock().unwrap();
        kept.insert(id.to_owned(), secret.expose().to_vec());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<bool, KeyringError> {
        self.ready()?;
        Ok(self.kept.lock().unwrap().remove(id).is_some())
    }

    fn kept(&self) -> Result<Vec<String>, KeyringError> {
        self.ready()?;
        Ok(self.kept.lock().unwrap().keys().cloned().collect())
    }
}

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn read(source: &dyn SecretSource, id: &SecretId) -> Result<Option<String>, SecretError> {
    source
        .get(id)
        .map(|found| found.map(|secret| String::from_utf8(secret.expose().to_vec()).unwrap()))
}

fn profile(source: Option<&str>) -> SshProfile {
    SshProfile {
        name: "Build box".to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::Server),
        secret_source: source.map(str::to_owned),
        ..SshProfile::default()
    }
}

fn open_vault(directory: &Path) -> Arc<Vault> {
    let vault = Vault::open(directory);
    vault.set_up(&secret(MASTER)).expect("set up");
    Arc::new(vault)
}

#[test]
fn one_profile_reads_from_the_vault_and_another_from_the_keyring_under_the_same_name() {
    let directory = tempfile::tempdir().unwrap();
    let vault = open_vault(&directory.path().join("vault"));
    let stand_in = StandIn::new();
    let sources = Sources::new(
        Some(Arc::clone(&vault)),
        Some(Arc::new(Keyring::new(Box::new(stand_in.clone())))),
    );
    assert_eq!(sources.names(), ["vault", "keyring"]);

    // The same name in both sources, with another secret in each.
    let name = SecretId::new("ssh/0123456789abcdef0123456789abcdef/login").unwrap();
    vault.put(&name, &secret(IN_THE_VAULT)).unwrap();
    stand_in
        .put(name.as_str(), &secret(IN_THE_KEYRING))
        .unwrap();

    // A: names no source, so the local one. B: names the keyring.
    let a = profile(None);
    let b = profile(Some("keyring"));
    let of_a = sources.named(a.secret_source.as_deref()).unwrap();
    let of_b = sources.named(b.secret_source.as_deref()).unwrap();
    assert_eq!(of_a.name(), "vault");
    assert_eq!(of_b.name(), "keyring");
    assert_eq!(read(&*of_a, &name), Ok(Some(IN_THE_VAULT.to_owned())));
    assert_eq!(read(&*of_b, &name), Ok(Some(IN_THE_KEYRING.to_owned())));
    // The vault named by its name is the same as no name.
    let named_vault = sources.named(Some("vault")).unwrap();
    assert_eq!(
        read(&*named_vault, &name),
        Ok(Some(IN_THE_VAULT.to_owned()))
    );

    // What B keeps goes to the keyring and nowhere else.
    let other = SecretId::new("ssh/0123456789abcdef0123456789abcdef/jump").unwrap();
    of_b.put(&other, &secret(IN_THE_KEYRING)).unwrap();
    assert_eq!(
        stand_in.holds(other.as_str()).as_deref(),
        Some(IN_THE_KEYRING)
    );
    assert_eq!(vault.get(&other).map(|found| found.is_some()), Ok(false));
    assert_eq!(of_b.kept(), Ok(vec![other.clone(), name.clone()]));
}

#[test]
fn a_keyring_that_is_missing_or_locked_is_said_and_no_other_source_stands_in() {
    let directory = tempfile::tempdir().unwrap();
    let vault = open_vault(&directory.path().join("vault"));
    let name = SecretId::new("ssh/0123456789abcdef0123456789abcdef/login").unwrap();
    vault.put(&name, &secret(IN_THE_VAULT)).unwrap();

    // A run without a keyring: a profile that names it gets no source,
    // and certainly not the vault.
    let without = Sources::new(Some(Arc::clone(&vault)), None);
    assert_eq!(without.names(), ["vault"]);
    assert!(!without.has_keyring());
    assert_eq!(
        without.named(Some("keyring")).map(|source| source.name()),
        Err(SecretError::KeyringMissing)
    );
    // A name no source has is none either.
    assert_eq!(
        without.named(Some("openbao")).map(|source| source.name()),
        Err(SecretError::NoSuchSource)
    );

    // A keyring that is locked, or went away: said as such, every time.
    let stand_in = StandIn::new();
    let with = Sources::new(
        Some(Arc::clone(&vault)),
        Some(Arc::new(Keyring::new(Box::new(stand_in.clone())))),
    );
    let keyring = with.named(Some("keyring")).unwrap();
    stand_in.set(Mood::Locked);
    assert_eq!(read(&*keyring, &name), Err(SecretError::KeyringLocked));
    assert_eq!(
        keyring.put(&name, &secret(IN_THE_KEYRING)),
        Err(SecretError::KeyringLocked)
    );
    stand_in.set(Mood::Gone);
    assert_eq!(read(&*keyring, &name), Err(SecretError::KeyringMissing));
    assert_eq!(keyring.kept(), Err(SecretError::KeyringMissing));
    // The vault is as it was.
    assert_eq!(read(&*vault, &name), Ok(Some(IN_THE_VAULT.to_owned())));
}

// Through the core, as the profile form asks for it.

fn start(data: &Path, vault: &Path, keyring: Option<StandIn>) -> Core {
    let (core, _events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.to_owned()),
        vault: Some(vault.to_owned()),
        keyring: keyring.map(|stand_in| Box::new(stand_in) as Box<dyn KeyringBackend>),
        ..CoreOptions::default()
    });
    core
}

async fn ask(core: &Core, request: Request) -> Response {
    let response = timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time");
    let printed = format!("{response:?}");
    for typed in [MASTER, IN_THE_VAULT, IN_THE_KEYRING] {
        assert!(!printed.contains(typed), "{typed:?} shows in {printed}");
    }
    response
}

async fn saved(core: &Core, source: Option<&str>) -> SshProfile {
    let profile = Box::new(profile(source));
    match ask(core, Request::SaveProfile { profile }).await {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    }
}

fn store(profile: &SshProfile, typed: &str) -> Request {
    Request::StoreSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
        secret: SecretText::new(typed.to_owned()),
    }
}

fn login_of(profile: &SshProfile) -> String {
    format!("ssh/{}/login", profile.id)
}

fn in_vault(vault: &Path, profile: &SshProfile) -> bool {
    let vault = Vault::open(vault);
    vault
        .kept()
        .unwrap()
        .iter()
        .any(|name| name.as_str() == login_of(profile))
}

fn is_error(response: &Response, expected: ErrorCode) -> bool {
    matches!(response, Response::Error { code, .. } if *code == expected)
}

#[tokio::test]
async fn the_core_keeps_a_secret_of_a_profile_in_the_source_the_profile_names() {
    let directory = tempfile::tempdir().unwrap();
    let (data, place) = (
        directory.path().join("data"),
        directory.path().join("vault"),
    );
    let stand_in = StandIn::new();
    let core = start(&data, &place, Some(stand_in.clone()));
    assert_eq!(
        ask(&core, Request::SecretSources {}).await,
        Response::SecretSources {
            sources: vec!["vault".to_owned(), "keyring".to_owned()],
        }
    );
    let set_up = Request::SetUpVault {
        master: SecretText::new(MASTER.to_owned()),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    let a = saved(&core, None).await;
    let b = saved(&core, Some("keyring")).await;

    assert_eq!(ask(&core, store(&a, IN_THE_VAULT)).await, Response::Done);
    assert_eq!(ask(&core, store(&b, IN_THE_KEYRING)).await, Response::Done);
    assert!(in_vault(&place, &a));
    assert!(
        !in_vault(&place, &b),
        "the secret of the keyring's profile is in the vault"
    );
    assert_eq!(
        stand_in.holds(&login_of(&b)).as_deref(),
        Some(IN_THE_KEYRING)
    );
    assert_eq!(stand_in.holds(&login_of(&a)), None);

    // Forgetting goes to the same source.
    let forget = Request::ForgetSecret {
        profile: b.id.clone(),
        slot: SecretSlot::Login,
    };
    assert_eq!(ask(&core, forget).await, Response::Done);
    assert_eq!(stand_in.holds(&login_of(&b)), None);
    assert!(in_vault(&place, &a));

    // A locked keyring is said, and the vault does not take its place.
    stand_in.set(Mood::Locked);
    let locked = ask(&core, store(&b, IN_THE_KEYRING)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    assert!(!in_vault(&place, &b));
    // Nor when it is gone.
    stand_in.set(Mood::Gone);
    let gone = ask(&core, store(&b, IN_THE_KEYRING)).await;
    assert!(is_error(&gone, ErrorCode::Unavailable), "{gone:?}");
    assert!(!in_vault(&place, &b));
    core.stop().await;
}

#[tokio::test]
async fn a_core_without_a_keyring_says_so_and_keeps_nothing_of_a_profile_that_names_it() {
    let directory = tempfile::tempdir().unwrap();
    let (data, place) = (
        directory.path().join("data"),
        directory.path().join("vault"),
    );
    let core = start(&data, &place, None);
    assert_eq!(
        ask(&core, Request::SecretSources {}).await,
        Response::SecretSources {
            sources: vec!["vault".to_owned()],
        }
    );
    let set_up = Request::SetUpVault {
        master: SecretText::new(MASTER.to_owned()),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    let b = saved(&core, Some("keyring")).await;
    let refused = ask(&core, store(&b, IN_THE_KEYRING)).await;
    match &refused {
        Response::Error { code, message } => {
            assert_eq!(*code, ErrorCode::Unavailable);
            assert!(message.contains("keyring"), "{message}");
        }
        other => panic!("not refused: {other:?}"),
    }
    assert!(!in_vault(&place, &b));
    core.stop().await;
}

/// A profile whose seal cannot be checked is read restrictively, and names
/// no source for sure (finding N1 of the fourth review). Deleting it still
/// takes its secret along, wherever that is. Seen failing by mutation: with
/// only the source of the restricted reading, the keyring kept the secret.
#[tokio::test]
async fn a_profile_deleted_while_the_vault_is_locked_leaves_no_secret_in_the_keyring() {
    let directory = tempfile::tempdir().unwrap();
    let (data, place) = (
        directory.path().join("data"),
        directory.path().join("vault"),
    );
    let stand_in = StandIn::new();
    let core = start(&data, &place, Some(stand_in.clone()));
    let set_up = Request::SetUpVault {
        master: SecretText::new(MASTER.to_owned()),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    let kept = saved(&core, Some("keyring")).await;
    assert_eq!(
        ask(&core, store(&kept, IN_THE_KEYRING)).await,
        Response::Done
    );
    assert!(stand_in.holds(&login_of(&kept)).is_some());

    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    let delete = Request::DeleteProfile {
        id: kept.id.clone(),
    };
    assert_eq!(ask(&core, delete).await, Response::Done);
    assert_eq!(stand_in.holds(&login_of(&kept)), None);
    core.stop().await;
}
