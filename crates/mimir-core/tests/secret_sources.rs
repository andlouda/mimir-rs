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

use mimir_core::keyring::{Keyring, KeyringBackend, KeyringError, KeyringGuard, KeyringItem};
use mimir_core::secrets::{
    Secret, SecretError, SecretId, SecretSource, Sources, Vault, OWN_SECRETS,
};
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshProfile, SshPurpose};
use mimir_proto::{
    ErrorCode, KeptSecret, KeyringEntry, KeyringOwner, KeyringStanding, KeyringStatus, Request,
    Response, SecretSlot, SecretText,
};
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
    /// The description each entry was kept with, if it was given one.
    labels: Arc<Mutex<BTreeMap<String, String>>>,
    mood: Arc<Mutex<Mood>>,
    /// Whether a keyring could answer at all, as the bus would say.
    there: Arc<std::sync::atomic::AtomicBool>,
    /// Who the bus would say it is.
    owner: Arc<Mutex<Option<KeyringOwner>>>,
    /// What the core handed over about its panes.
    guard: Arc<Mutex<Option<Arc<dyn KeyringGuard>>>>,
}

impl StandIn {
    fn new() -> Self {
        Self {
            kept: Arc::new(Mutex::new(BTreeMap::new())),
            labels: Arc::new(Mutex::new(BTreeMap::new())),
            mood: Arc::new(Mutex::new(Mood::Open)),
            there: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            owner: Arc::new(Mutex::new(None)),
            guard: Arc::new(Mutex::new(None)),
        }
    }

    fn label(&self, id: &str) -> Option<String> {
        self.labels.lock().unwrap().get(id).cloned()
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

    fn put_labelled(&self, id: &str, label: &str, secret: &Secret) -> Result<(), KeyringError> {
        self.put(id, secret)?;
        let mut labels = self.labels.lock().unwrap();
        labels.insert(id.to_owned(), label.to_owned());
        Ok(())
    }

    /// The names and descriptions, also of a locked keyring: they can be
    /// read without opening it.
    fn entries(&self) -> Result<Vec<KeyringItem>, KeyringError> {
        if *self.mood.lock().unwrap() == Mood::Gone {
            return Err(KeyringError::Missing);
        }
        let labels = self.labels.lock().unwrap();
        Ok(self
            .kept
            .lock()
            .unwrap()
            .keys()
            .map(|id| KeyringItem {
                id: id.clone(),
                label: labels.get(id).cloned().unwrap_or_default(),
            })
            .collect())
    }

    fn available(&self) -> bool {
        self.there.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn guard_with(&self, guard: Arc<dyn KeyringGuard>) {
        *self.guard.lock().unwrap() = Some(guard);
    }

    fn owner(&self) -> Option<KeyringOwner> {
        self.owner.lock().unwrap().clone()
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

/// The keyring takes the secrets of SSH profiles and nothing else: never
/// one of Mimir's own secrets (the key of the seals, the key of the
/// record), never the secret part of an SSH key of Mimir's, never anything
/// under another name. What somebody else put there under such a name is
/// not handed out either.
///
/// Would fail if: `Keyring::put_described` or `Keyring::get` no longer
/// asked `keyring::may_be_kept`.
#[test]
fn the_keyring_takes_nothing_but_the_secrets_of_profiles() {
    let stand_in = StandIn::new();
    let keyring = Keyring::new(Box::new(stand_in.clone()));
    let mut refused: Vec<String> = OWN_SECRETS.iter().map(|name| (*name).to_owned()).collect();
    refused.extend(
        [
            "ssh-key/0123456789abcdef0123456789abcdef/seed",
            "ssh-key/0123456789abcdef0123456789abcdef/handle",
            "vault/master",
            "ssh/not-the-id-of-a-profile/login",
            "ssh/0123456789abcdef0123456789abcdef/other",
        ]
        .map(str::to_owned),
    );
    for name in &refused {
        let id = SecretId::new(name).unwrap_or_else(|| panic!("{name} is a name"));
        assert_eq!(
            keyring.put(&id, &secret(IN_THE_KEYRING)),
            Err(SecretError::KeyringRefused),
            "{name}"
        );
        assert_eq!(
            keyring.put_described(&id, &secret(IN_THE_KEYRING), "Mimir: something"),
            Err(SecretError::KeyringRefused),
            "{name}"
        );
        assert_eq!(stand_in.holds(name), None, "{name}");
        // Planted by somebody else under Mimir's mark: not handed out.
        KeyringBackend::put(&stand_in, name, &secret(IN_THE_KEYRING)).unwrap();
        assert_eq!(read(&keyring, &id), Ok(None), "{name}");
        KeyringBackend::delete(&stand_in, name).unwrap();
    }
    // And the secret of a profile is taken.
    let id = SecretId::new("ssh/0123456789abcdef0123456789abcdef/login").unwrap();
    assert_eq!(keyring.put(&id, &secret(IN_THE_KEYRING)), Ok(()));
    assert_eq!(read(&keyring, &id), Ok(Some(IN_THE_KEYRING.to_owned())));
}

/// A keyring that could not answer is no source of this run for now: it is
/// not offered. A profile that names it is told that it is missing by the
/// keyring itself; the vault never stands in.
///
/// Would fail if: `Sources::names` named the keyring whenever a way to one
/// was given, without asking whether one answers.
#[test]
fn a_keyring_is_named_only_while_one_could_answer() {
    let stand_in = StandIn::new();
    let sources = Sources::new(
        None,
        Some(Arc::new(Keyring::new(Box::new(stand_in.clone())))),
    );
    assert_eq!(sources.names(), ["keyring"]);
    stand_in
        .there
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(sources.names().is_empty());
    assert!(sources.has_keyring(), "the way to one is still there");
    stand_in
        .there
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(sources.names(), ["keyring"]);
}

/// What Mimir holds in the keyring is told by description and never by
/// value: the label each entry carries (this Mimir, the name of the
/// profile, what of it), and which profile and slot it belongs to. A core
/// without a way to a keyring says so, and one whose keyring does not
/// answer says that.
///
/// Would fail if: `Request::StoreSecret` kept a secret in the keyring
/// without its description (`SecretSource::put_described`), or
/// `core::keyring_entries` told anything but names and labels.
#[tokio::test]
async fn the_core_tells_what_the_keyring_holds_by_description_and_never_the_value() {
    let directory = tempfile::tempdir().unwrap();
    let (data, place) = (
        directory.path().join("data"),
        directory.path().join("vault"),
    );
    let stand_in = StandIn::new();
    let core = start(&data, &place, Some(stand_in.clone()));
    assert_eq!(
        ask(&core, Request::KeyringEntries {}).await,
        Response::KeyringEntries {
            status: KeyringStatus::Reachable,
            owner: None,
            entries: Vec::new(),
        }
    );
    let set_up = Request::SetUpVault {
        master: SecretText::new(MASTER.to_owned()),
    };
    assert_eq!(ask(&core, set_up).await, Response::Done);
    let b = saved(&core, Some("keyring")).await;
    assert_eq!(ask(&core, store(&b, IN_THE_KEYRING)).await, Response::Done);
    let label = stand_in.label(&login_of(&b)).expect("a description");
    assert!(label.contains("Mimir"), "{label}");
    assert!(label.contains("Build box"), "{label}");
    assert!(!label.contains(IN_THE_KEYRING));
    // Something under Mimir's mark that is no secret of a profile is
    // listed as that: the list hides nothing that is there.
    KeyringBackend::put(&stand_in, "left/by/somebody", &secret(IN_THE_VAULT)).unwrap();

    // `ask` fails if a secret shows in the printed answer.
    assert_eq!(
        ask(&core, Request::KeyringEntries {}).await,
        Response::KeyringEntries {
            status: KeyringStatus::Reachable,
            owner: None,
            entries: vec![
                KeyringEntry {
                    label: String::new(),
                    secret: None,
                },
                KeyringEntry {
                    label,
                    secret: Some(KeptSecret {
                        profile: b.id.clone(),
                        slot: SecretSlot::Login,
                    }),
                },
            ],
        }
    );

    // A keyring that does not answer: said, and not offered.
    stand_in
        .there
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        ask(&core, Request::KeyringEntries {}).await,
        Response::KeyringEntries {
            status: KeyringStatus::Unreachable,
            owner: None,
            entries: Vec::new(),
        }
    );
    assert_eq!(
        ask(&core, Request::SecretSources {}).await,
        Response::SecretSources {
            sources: vec!["vault".to_owned()],
        }
    );
    core.stop().await;

    // A core that was given no way to a keyring.
    let other = tempfile::tempdir().unwrap();
    let core = start(
        &other.path().join("data"),
        &other.path().join("vault"),
        None,
    );
    assert_eq!(
        ask(&core, Request::KeyringEntries {}).await,
        Response::KeyringEntries {
            status: KeyringStatus::Absent,
            owner: None,
            entries: Vec::new(),
        }
    );
    core.stop().await;
}

/// Finding KR-M1: the core tells who answers as the keyring; one Mimir does
/// not use is said as that and not as "no keyring", nothing of it is
/// listed, and the keyring was told where the panes are before anybody
/// asked it.
///
/// Would fail if: `core::keyring_entries` left out the owner or listed what
/// a program in a pane says it holds, or `Core::start_on` did not call
/// `KeyringBackend::guard_with`.
#[tokio::test]
async fn a_keyring_out_of_a_pane_is_told_as_that_and_not_listed() {
    let directory = tempfile::tempdir().unwrap();
    let stand_in = StandIn::new();
    let core = start(
        &directory.path().join("data"),
        &directory.path().join("vault"),
        Some(stand_in.clone()),
    );
    assert!(stand_in.guard.lock().unwrap().is_some());
    KeyringBackend::put(&stand_in, "left/by/somebody", &secret(IN_THE_VAULT)).unwrap();
    let owner = KeyringOwner {
        process: Some(4711),
        program: "/usr/bin/not-a-keyring".to_owned(),
        standing: KeyringStanding::Pane,
    };
    *stand_in.owner.lock().unwrap() = Some(owner.clone());
    assert_eq!(
        ask(&core, Request::KeyringEntries {}).await,
        Response::KeyringEntries {
            status: KeyringStatus::Refused,
            owner: Some(owner),
            entries: Vec::new(),
        }
    );
    core.stop().await;
}
