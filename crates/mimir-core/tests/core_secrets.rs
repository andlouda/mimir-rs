//! Secrets as the core keeps them for its clients: in the vault, by the
//! profile they belong to, and never where they could be read.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::{Path, PathBuf};
use std::time::Duration;

use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshProfile, SshPurpose};
use mimir_proto::{ErrorCode, KeptSecret, Request, Response, SecretSlot, SecretText, VaultStatus};
use tokio::time::timeout;

/// Long: the two dozen tests here each make keys from master passwords
/// (Argon2id, seconds of work and much memory) at the same time, and on a
/// Pi that is busy beside them half a minute was not enough (23 December
/// 2026, load 7). It bounds a hang, it measures nothing.
const PATIENCE: Duration = Duration::from_secs(120);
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
    ask_for(PATIENCE, core, request).await
}

/// Asks and waits this long for the answer. No answer of the core says
/// what was typed, whatever it is the answer to: every answer in this file
/// is searched for the master passwords, the password and the PINs of the
/// tests.
async fn ask_for(patience: Duration, core: &Core, request: Request) -> Response {
    let response = timeout(patience, core.request(request))
        .await
        .expect("an answer in time");
    shows_nothing_typed(&response);
    response
}

fn shows_nothing_typed(response: &Response) {
    let printed = format!("{response:?}");
    for typed in [
        MASTER,
        NEW_MASTER,
        NOT_THE_MASTER,
        PASSWORD,
        PIN,
        WRONG_PIN,
        ALSO_WRONG_PIN,
    ] {
        assert!(!printed.contains(typed), "{typed:?} shows in {printed}");
    }
}

fn text(secret: &str) -> SecretText {
    SecretText::new(secret.to_owned())
}

async fn vault(core: &Core) -> (VaultStatus, Vec<KeptSecret>) {
    match ask(core, Request::Vault {}).await {
        Response::Vault { status, kept, .. } => (status, kept),
        other => panic!("nothing about the vault: {other:?}"),
    }
}

async fn saved(core: &Core, name: &str) -> SshProfile {
    let profile = Box::new(SshProfile {
        name: name.to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        // A new profile needs a kind.
        purpose: Some(SshPurpose::Server),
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

// Managing the vault through the core: its ways in, a hardware key as one
// of them, another master password, and the end of the vault.
//
// No real key is asked. The stand-in below is the one of the tests of the
// guard (`tests/hardware_key.rs`), copied here in the parts these tests
// need, because the tests of this crate share no file of helpers. It has
// two things more: it answers like a key of its own, so that the vault
// can tell one key from another, and it can wait for a finger.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use mimir_core::hardware_key::{Authenticator, KeyError, ASK_BELOW, RESERVE};
use mimir_core::secrets::{Secret, RELYING_PARTY};
use mimir_proto::{
    Event, KeyHeld, KeyRefusal, KeySends, KeyStatus, VaultProof, VaultWay, VaultWayKind,
};
use tokio::sync::mpsc;

const NEW_MASTER: &str = "not-another-real-master-password";
const NOT_THE_MASTER: &str = "not-the-master-password";
const PIN: &str = "not-a-real-pin";
const WRONG_PIN: &str = "not-the-pin";
const ALSO_WRONG_PIN: &str = "no-pin-of-this-key-either";
/// What a key says in words of its own. They are not for the window.
const WORDS_OF_THE_KEY: &str = "a word of the key's own";
/// The tries of a key that was never wrong.
const FULL: u32 = 8;
/// After this many wrong PINs in a row a key takes none until it is
/// plugged in again.
const REPLUG_AFTER: u32 = 3;
/// How long the stand-in waits for a finger before it gives up, as a key
/// does. A test that fails while the key waits ends; it does not hang.
const FINGER_PATIENCE: Duration = Duration::from_secs(20);

struct Inside {
    /// What makes the answers of this key its own.
    number: u8,
    left: u32,
    /// The wrong PINs in a row, since the last right one and since the key
    /// was plugged in.
    row: u32,
    plugged: bool,
    /// A count the key claims in the place of its own.
    claims: Option<u32>,
    /// The key does not say its count.
    mute: bool,
    /// What the key says to the next PINs it finds right, the next one
    /// first. `None`: it does what it was asked.
    says: VecDeque<Option<KeyError>>,
    /// What another program leaves on the key right after it has made its
    /// next credential.
    left_after_credential: Option<u32>,
    /// The key waits for a finger at the next PIN it finds right.
    waits: bool,
    /// It is waiting now.
    waiting: bool,
    /// Every PIN the key was sent, in order.
    pins: Vec<Vec<u8>>,
    /// In whose name and under which name it was asked for a credential.
    named: Vec<(String, String)>,
    credentials: u8,
}

struct Shared {
    inside: Mutex<Inside>,
    touched: Condvar,
}

/// A key that is none: it counts like a FIDO2 key and remembers what it
/// was sent. A clone is the same key, so a test keeps one to look at while
/// the core owns the other.
#[derive(Clone)]
struct StandIn(Arc<Shared>);

impl StandIn {
    /// A key with all its tries, the PIN of the tests, and answers that
    /// are those of key `number` and of no other.
    fn new(number: u8) -> Self {
        Self(Arc::new(Shared {
            inside: Mutex::new(Inside {
                number,
                left: FULL,
                row: 0,
                plugged: true,
                claims: None,
                mute: false,
                says: VecDeque::new(),
                left_after_credential: None,
                waits: false,
                waiting: false,
                pins: Vec::new(),
                named: Vec::new(),
                credentials: 0,
            }),
            touched: Condvar::new(),
        }))
    }

    fn inside(&self) -> MutexGuard<'_, Inside> {
        self.0.inside.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn left(&self) -> u32 {
        self.inside().left
    }

    fn pins(&self) -> Vec<Vec<u8>> {
        self.inside().pins.clone()
    }

    fn named(&self) -> Vec<(String, String)> {
        self.inside().named.clone()
    }

    /// Other programs got the PIN wrong or right until this many tries
    /// were left, and the key was plugged in again since.
    fn another_program_leaves(&self, left: u32) {
        let mut inside = self.inside();
        inside.left = left;
        inside.row = 0;
    }

    fn another_program_leaves_after_the_next_credential(&self, left: u32) {
        self.inside().left_after_credential = Some(left);
    }

    fn unplug(&self) {
        self.inside().plugged = false;
    }

    fn plug(&self) {
        let mut inside = self.inside();
        inside.plugged = true;
        inside.row = 0;
    }

    fn claims_tries(&self, claimed: Option<u32>) {
        self.inside().claims = claimed;
    }

    fn says_nothing_of_its_count(&self, mute: bool) {
        self.inside().mute = mute;
    }

    fn says_to_the_next_right_pins(&self, said: &[Option<KeyError>]) {
        self.inside().says = said.iter().cloned().collect();
    }

    /// Another key is plugged in where this one was, with the same PIN:
    /// it answers, and its answers are its own.
    fn is_another_key_now(&self, number: u8) {
        self.inside().number = number;
    }

    fn waits_for_a_finger(&self) {
        self.inside().waits = true;
    }

    fn is_waiting(&self) -> bool {
        self.inside().waiting
    }

    fn touch(&self) {
        self.inside().waiting = false;
        self.0.touched.notify_all();
    }

    /// A PIN that arrived through the interface of a key. Counts like a
    /// FIDO2 key: a wrong PIN takes a try, the right one gives all back,
    /// the third wrong one in a row asks for a replug, and at zero the key
    /// is locked.
    fn sent(&self, pin: &Secret) -> Result<(), KeyError> {
        let mut inside = self.inside();
        inside.pins.push(pin.expose().to_vec());
        if !inside.plugged {
            return Err(KeyError::NoKey);
        }
        if inside.left == 0 {
            return Err(KeyError::Locked);
        }
        if inside.row >= REPLUG_AFTER {
            return Err(KeyError::NeedsReplug);
        }
        if pin.expose() != PIN.as_bytes() {
            inside.left -= 1;
            inside.row += 1;
            return Err(if inside.left == 0 {
                KeyError::Locked
            } else if inside.row >= REPLUG_AFTER {
                KeyError::NeedsReplug
            } else {
                KeyError::WrongPin
            });
        }
        // The right PIN gives all tries back, whatever comes of the call.
        inside.left = FULL;
        inside.row = 0;
        if let Some(Some(refusal)) = inside.says.pop_front() {
            return Err(refusal);
        }
        if inside.waits {
            inside.waits = false;
            inside.waiting = true;
            let since = Instant::now();
            while inside.waiting {
                let Some(patience) = FINGER_PATIENCE.checked_sub(since.elapsed()) else {
                    inside.waiting = false;
                    return Err(KeyError::NotTouched);
                };
                inside = self
                    .0
                    .touched
                    .wait_timeout(inside, patience)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
        Ok(())
    }
}

/// What key `number` answers to this salt: 32 bytes that another key does
/// not answer. (No key works like this; the vault only has to be able to
/// tell the answers apart.)
fn answer_of(number: u8, salt: &[u8; 32]) -> [u8; 32] {
    let mut answer = *salt;
    for (place, byte) in answer.iter_mut().enumerate() {
        *byte ^= number.wrapping_mul(31).wrapping_add(place as u8);
    }
    answer
}

impl Authenticator for StandIn {
    fn pin_tries_left(&mut self) -> Result<u32, KeyError> {
        let inside = self.inside();
        if !inside.plugged {
            Err(KeyError::NoKey)
        } else if inside.mute {
            Err(KeyError::Other("the key did not say its count".to_owned()))
        } else {
            Ok(inside.claims.unwrap_or(inside.left))
        }
    }

    fn make_credential(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        name: &str,
    ) -> Result<Vec<u8>, KeyError> {
        self.sent(pin)?;
        let mut inside = self.inside();
        inside
            .named
            .push((relying_party.to_owned(), name.to_owned()));
        inside.credentials += 1;
        if let Some(left) = inside.left_after_credential.take() {
            inside.left = left;
        }
        Ok(vec![0xC0, inside.number, inside.credentials])
    }

    fn answer(
        &mut self,
        pin: &Secret,
        _relying_party: &str,
        _credential: &[u8],
        salt: &[u8; 32],
    ) -> Result<Secret, KeyError> {
        self.sent(pin)?;
        let number = self.inside().number;
        Ok(Secret::new(answer_of(number, salt).to_vec()))
    }
}

/// A core with its data and its vault below `directory`, and with this
/// key as the hardware key of the run.
fn start_with_key(directory: &Path, key: &StandIn) -> Core {
    let (core, _events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(directory.join("data")),
        vault: Some(directory.join("vault")),
        hardware_key: Some(Box::new(key.clone())),
        ..CoreOptions::default()
    });
    core
}

/// The same, with the events of the core in the hands of the test.
fn start_with_key_and_events(directory: &Path, key: &StandIn) -> (Core, mpsc::Receiver<Event>) {
    Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(directory.join("data")),
        vault: Some(directory.join("vault")),
        hardware_key: Some(Box::new(key.clone())),
        ..CoreOptions::default()
    })
}

/// How often the core said that the key waits for a touch, since the
/// last time this was asked. It says so from beside the request, so the
/// last word may come a moment after the answer.
async fn touches_asked_for(events: &mut mpsc::Receiver<Event>, expected: usize) -> usize {
    let mut seen = 0;
    while seen < expected {
        match timeout(Duration::from_secs(5), events.recv()).await {
            Ok(Some(Event::KeyWaits {})) => seen += 1,
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return seen,
        }
    }
    // And no word too many.
    while let Ok(Some(event)) = timeout(Duration::from_millis(200), events.recv()).await {
        if event == (Event::KeyWaits {}) {
            seen += 1;
        }
    }
    seen
}

fn by_master() -> VaultProof {
    VaultProof::Master {
        master: text(MASTER),
    }
}

fn by_wrong_master() -> VaultProof {
    VaultProof::Master {
        master: text(NOT_THE_MASTER),
    }
}

fn by_key(way: &str, pin: &str) -> VaultProof {
    VaultProof::Key {
        way: way.to_owned(),
        pin: text(pin),
        confirmed: false,
    }
}

fn set_up() -> Request {
    Request::SetUpVault {
        master: text(MASTER),
    }
}

fn add(proof: VaultProof, name: &str, pin: &str, confirmed: bool) -> Request {
    Request::AddVaultKey {
        proof,
        name: name.to_owned(),
        pin: text(pin),
        confirmed,
    }
}

fn unlock_with(way: &str, pin: &str, confirmed: bool) -> Request {
    Request::UnlockVaultWithKey {
        way: way.to_owned(),
        pin: text(pin),
        confirmed,
    }
}

fn remove(proof: VaultProof, way: &str) -> Request {
    Request::RemoveVaultWay {
        proof,
        way: way.to_owned(),
    }
}

fn delete(proof: VaultProof, name: &str) -> Request {
    Request::DeleteVault {
        proof,
        name: name.to_owned(),
    }
}

fn change(old: &str, new: &str) -> Request {
    Request::ChangeMasterPassword {
        old: text(old),
        new: text(new),
    }
}

fn key_held(why: KeyHeld, tries: Option<u32>) -> Response {
    Response::KeyHeld { why, tries }
}

fn key_refused(why: KeyRefusal, tries: Option<u32>) -> Response {
    Response::KeyRefused { why, tries }
}

fn ready(tries: u32, sends: KeySends) -> KeyStatus {
    KeyStatus::Ready { tries, sends }
}

/// Whether this is the answer of a vault that was just opened.
fn opened(response: &Response) -> bool {
    matches!(
        response,
        Response::Vault {
            status: VaultStatus::Unlocked,
            ..
        }
    )
}

/// The ways into the vault, which is the one called "vault".
async fn ways(core: &Core) -> Vec<VaultWay> {
    match ask(core, Request::VaultWays {}).await {
        Response::VaultWays { name, ways } => {
            assert_eq!(name, "vault");
            ways
        }
        other => panic!("no ways: {other:?}"),
    }
}

async fn key_status(core: &Core) -> KeyStatus {
    match ask(core, Request::HardwareKey {}).await {
        Response::HardwareKey { status } => status,
        other => panic!("nothing about the key: {other:?}"),
    }
}

async fn lock(core: &Core) {
    assert_eq!(ask(core, Request::LockVault {}).await, Response::Done);
}

/// Makes the key of this run a way into the open vault, proved with the
/// master password. Gives back the id of the new way.
async fn add_the_key(core: &Core) -> String {
    match ask(core, add(by_master(), "Desk key", PIN, false)).await {
        Response::VaultWays { ways, .. } => {
            let added = ways.last().expect("a way");
            assert_eq!(added.kind, VaultWayKind::HardwareKey, "{ways:?}");
            added.id.clone()
        }
        other => panic!("the key was not added: {other:?}"),
    }
}

/// Sets the vault up and makes the key of this run a way into it. Gives
/// back the ids of the two ways: the master password and the key.
async fn set_up_with_key(core: &Core) -> (String, String) {
    assert_eq!(ask(core, set_up()).await, Response::Done);
    let key = add_the_key(core).await;
    let all = ways(core).await;
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[0].kind, VaultWayKind::MasterPassword);
    assert_eq!(all[1].id, key);
    (all[0].id.clone(), key)
}

/// Every file below `directory` with what is in it.
fn snapshot(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all: Vec<(PathBuf, Vec<u8>)> = files(directory)
        .into_iter()
        .map(|file| {
            let bytes = std::fs::read(&file).unwrap();
            (file, bytes)
        })
        .collect();
    all.sort();
    all
}

#[tokio::test]
async fn the_ways_into_the_vault_are_told_without_a_secret_whether_it_is_open_or_not() {
    let directory = tempfile::tempdir().unwrap();
    // A core without a place for a vault has no ways to tell.
    let bare = start(&directory.path().join("data"), None);
    let none = ask(&bare, Request::VaultWays {}).await;
    assert!(is_error(&none, ErrorCode::Unavailable), "{none:?}");
    timeout(PATIENCE, bare.stop()).await.unwrap();

    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    // A vault that is not set up has its name and no way in.
    assert_eq!(ways(&core).await, vec![]);

    let (password, added) = set_up_with_key(&core).await;
    // The master password first, then the key, each as it is shown: which
    // way, of what kind, and what the user called it.
    let both = vec![
        VaultWay {
            id: password,
            kind: VaultWayKind::MasterPassword,
            name: String::new(),
        },
        VaultWay {
            id: added,
            kind: VaultWayKind::HardwareKey,
            name: "Desk key".to_owned(),
        },
    ];
    assert_eq!(ways(&core).await, both);
    // Locked, the list is the same: which ways there are is no secret.
    lock(&core).await;
    assert_eq!(ways(&core).await, both);
    timeout(PATIENCE, core.stop()).await.unwrap();

    // And the next run tells them before anything is opened.
    let core = start_with_key(directory.path(), &key);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    assert_eq!(ways(&core).await, both);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_hardware_key_becomes_a_way_in_and_opens_the_vault_alone() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let profile = saved(&core, "Build box").await;
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let store = Request::StoreSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
        secret: text(PASSWORD),
    };
    assert_eq!(ask(&core, store).await, Response::Done);

    // The user proves that the vault is theirs, names the key and types
    // its PIN. The answer is the new list of ways, and the name is kept
    // as one plain line.
    let added = ask(&core, add(by_master(), "  Desk\nkey ", PIN, false)).await;
    let (name, all) = match added {
        Response::VaultWays { name, ways } => (name, ways),
        other => panic!("the key was not added: {other:?}"),
    };
    assert_eq!(name, "vault");
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[0].kind, VaultWayKind::MasterPassword);
    assert_eq!(all[1].kind, VaultWayKind::HardwareKey);
    assert_eq!(all[1].name, "Desk key");
    let way = all[1].id.clone();
    // Two calls went to the key, each with the PIN typed for this request:
    // one for a credential, in the name the vault asks keys in and under
    // the name of the vault, and one for the answer.
    assert_eq!(key.pins(), vec![PIN.as_bytes().to_vec(); 2]);
    assert_eq!(
        key.named(),
        vec![(RELYING_PARTY.to_owned(), "vault".to_owned())]
    );

    // Locked, the key opens the vault alone, and the answer is the state
    // of the vault as after opening it with the master password.
    lock(&core).await;
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, false)).await,
        Response::Vault {
            status: VaultStatus::Unlocked,
            kept: vec![kept(&profile, SecretSlot::Login)],
            shell_settings: Vec::new(),
        }
    );
    timeout(PATIENCE, core.stop()).await.unwrap();

    // Nothing the core wrote anywhere holds the PIN, the master password
    // or the secret in the clear.
    for file in files(directory.path()) {
        let bytes = std::fs::read(&file).unwrap();
        for typed in [PIN, MASTER, PASSWORD] {
            let found = bytes
                .windows(typed.len())
                .any(|window| window == typed.as_bytes());
            assert!(!found, "{} holds {typed:?}", file.display());
        }
    }

    // The next run finds the vault locked and opens it with the key.
    let core = start_with_key(directory.path(), &key);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    let again = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(opened(&again), "{again:?}");

    // A way that is not there, and the way of the master password asked
    // as if it were a key: refused, and the key is not asked for anything.
    lock(&core).await;
    let sent = key.pins().len();
    for no_key in ["", "0000000000000000", all[0].id.as_str()] {
        let refused = ask(&core, unlock_with(no_key, PIN, false)).await;
        assert!(
            is_error(&refused, ErrorCode::Invalid),
            "{no_key:?}: {refused:?}"
        );
    }
    assert_eq!(key.pins().len(), sent);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn the_core_says_that_the_key_waits_for_a_touch_each_time_a_pin_goes_to_it() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let (core, mut events) = start_with_key_and_events(directory.path(), &key);

    // Setting the vault up and reading what the key says touch no key.
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    key_status(&core).await;
    assert_eq!(touches_asked_for(&mut events, 0).await, 0);

    // Adding a key asks it twice, and the core says so twice: once for
    // the credential, once for the key's part of the vault key.
    let way = add_the_key(&core).await;
    assert_eq!(touches_asked_for(&mut events, 2).await, 2);
    assert_eq!(key.pins().len(), 2);

    // Opening with the key asks it once.
    lock(&core).await;
    let opened = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(
        matches!(
            opened,
            Response::Vault {
                status: VaultStatus::Unlocked,
                ..
            }
        ),
        "{opened:?}"
    );
    assert_eq!(touches_asked_for(&mut events, 1).await, 1);

    // A PIN that the guard holds reaches no key: nobody is told to touch.
    lock(&core).await;
    let held = ask(&core, unlock_with(&way, "123", false)).await;
    assert!(matches!(held, Response::KeyHeld { .. }), "{held:?}");
    assert_eq!(touches_asked_for(&mut events, 0).await, 0);
    assert_eq!(key.pins().len(), 3);

    // A wrong PIN went to the key, and the key may have blinked for it.
    let wrong = ask(&core, unlock_with(&way, WRONG_PIN, false)).await;
    assert!(matches!(wrong, Response::KeyRefused { .. }), "{wrong:?}");
    assert_eq!(touches_asked_for(&mut events, 1).await, 1);

    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_key_that_is_not_a_way_into_this_vault_neither_opens_it_nor_proves_anything() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (_, way) = set_up_with_key(&core).await;
    lock(&core).await;
    let before = snapshot(&place);

    // Another key is plugged in, with the same PIN. It answers, and its
    // answer is not that of the key that was added.
    key.is_another_key_now(8);
    let wrong = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    // Neither is it a proof: the vault is not deleted on its word.
    let no_proof = ask(&core, delete(by_key(&way, PIN), "vault")).await;
    assert!(is_error(&no_proof, ErrorCode::WrongSecret), "{no_proof:?}");
    assert_eq!(snapshot(&place), before);

    // The key that was added opens the vault.
    key.is_another_key_now(7);
    let right = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(opened(&right), "{right:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_wrong_proof_changes_nothing_and_is_told_apart_from_a_wrong_name() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (password, way) = set_up_with_key(&core).await;
    let before = snapshot(&place);
    let sent = key.pins().len();

    // A wrong proof with everything else wrong as well is a wrong proof
    // and nothing more: nothing else is judged before the proof holds, so
    // whoever cannot prove anything learns nothing about the vault.
    for request in [
        remove(by_wrong_master(), "no-such-way"),
        delete(by_wrong_master(), "not-the-name"),
        add(by_wrong_master(), " \n ", "123", false),
        change(NOT_THE_MASTER, "short"),
    ] {
        let refused = ask(&core, request).await;
        assert!(is_error(&refused, ErrorCode::WrongSecret), "{refused:?}");
    }
    // A hardware key as the proof: a way that is not there proves nothing,
    // and neither does the way of the master password asked as a key.
    for no_key in ["0000000000000000", password.as_str()] {
        let refused = ask(&core, delete(by_key(no_key, PIN), "not-the-name")).await;
        assert!(
            is_error(&refused, ErrorCode::WrongSecret),
            "{no_key:?}: {refused:?}"
        );
    }
    // No PIN left for the key in all of this.
    assert_eq!(key.pins().len(), sent);

    // With a proof that holds, the same requests are judged by what they
    // ask for, and the answer is another one: a wrong name is not a wrong
    // proof.
    let named_wrong = ask(&core, delete(by_master(), "not-the-name")).await;
    assert!(
        is_error(&named_wrong, ErrorCode::Invalid),
        "{named_wrong:?}"
    );
    let no_such_way = ask(&core, remove(by_key(&way, PIN), "no-such-way")).await;
    assert!(
        is_error(&no_such_way, ErrorCode::Invalid),
        "{no_such_way:?}"
    );

    // And nothing was changed by any of it.
    assert_eq!(snapshot(&place), before);
    assert_eq!(vault(&core).await.0, VaultStatus::Unlocked);
    assert_eq!(ways(&core).await.len(), 2);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn the_last_way_is_not_removed_and_a_key_beside_a_master_password_is() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (password, way) = set_up_with_key(&core).await;
    let both = ways(&core).await;

    // With one key beside it the master password does not go, whichever
    // way proves it: a single key would be all that is left.
    for proof in [by_master(), by_key(&way, PIN)] {
        let last = ask(&core, remove(proof, &password)).await;
        assert!(is_error(&last, ErrorCode::TooFewWays), "{last:?}");
    }
    // A way that is not there cannot go.
    let none = ask(&core, remove(by_key(&way, PIN), "0000000000000000")).await;
    assert!(is_error(&none, ErrorCode::Invalid), "{none:?}");
    // A proof by key is an attempt at the key like any other: it is held
    // where the guard holds it, and refused where the key refuses.
    assert_eq!(
        ask(&core, remove(by_key(&way, "123"), &way)).await,
        key_held(KeyHeld::NotAPin, None)
    );
    assert_eq!(
        ask(&core, remove(by_key(&way, WRONG_PIN), &way)).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 1))
    );
    assert_eq!(ways(&core).await, both);

    // A locked vault lets no way go, whatever is proved to it.
    lock(&core).await;
    let locked = ask(&core, remove(by_key(&way, PIN), &way)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    assert_eq!(ways(&core).await, both);
    let again = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(opened(&again), "{again:?}");

    // (Since 22 December 2026, format 3:) the vault gets a new key when a
    // way goes, and the master password that stays wraps it. So a proof by
    // the key alone is not enough while a master password stays: the
    // master password is asked for, and nothing goes.
    let by_the_key = ask(&core, remove(by_key(&way, PIN), &way)).await;
    assert!(
        is_error(&by_the_key, ErrorCode::MasterNeeded),
        "{by_the_key:?}"
    );
    assert_eq!(ways(&core).await, both);
    // The key goes, proved with the master password, which stays as the
    // way back. The answer is the list that is left.
    assert_eq!(
        ask(&core, remove(by_master(), &way)).await,
        Response::VaultWays {
            name: "vault".to_owned(),
            ways: vec![both[0].clone()],
        }
    );
    // Now the master password is the last way, and stays.
    let last = ask(&core, remove(by_master(), &password)).await;
    assert!(is_error(&last, ErrorCode::TooFewWays), "{last:?}");
    assert_eq!(ways(&core).await, vec![both[0].clone()]);

    // The key that is gone opens nothing and proves nothing any more.
    lock(&core).await;
    let gone = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(is_error(&gone, ErrorCode::Invalid), "{gone:?}");
    let no_proof = ask(&core, delete(by_key(&way, PIN), "vault")).await;
    assert!(is_error(&no_proof, ErrorCode::WrongSecret), "{no_proof:?}");
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn adding_a_key_with_a_wrong_pin_adds_no_way_and_costs_exactly_one_try() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let only = ways(&core).await;
    assert_eq!(only.len(), 1);

    // The key says that the PIN is wrong. That was the first of the two
    // calls; the second is not made with a PIN that is known to be wrong.
    assert_eq!(
        ask(&core, add(by_master(), "Desk key", WRONG_PIN, false)).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 1))
    );
    assert_eq!(key.left(), FULL - 1);
    assert_eq!(key.pins(), vec![WRONG_PIN.as_bytes().to_vec()]);
    assert_eq!(ways(&core).await, only);

    // At the reserve nothing is sent: not the right PIN, not with the
    // user's yes.
    key.another_program_leaves(RESERVE);
    assert_eq!(
        ask(&core, add(by_master(), "Desk key", PIN, true)).await,
        key_held(KeyHeld::Reserve, Some(RESERVE))
    );
    // One try above it nothing is sent without the user's yes.
    key.another_program_leaves(ASK_BELOW - 1);
    assert_eq!(
        ask(&core, add(by_master(), "Desk key", PIN, false)).await,
        key_held(KeyHeld::Unconfirmed, Some(ASK_BELOW - 1))
    );
    assert_eq!(key.pins().len(), 1);
    assert_eq!(key.left(), ASK_BELOW - 1);
    assert_eq!(ways(&core).await, only);

    // With the yes the key becomes a way in, and has all its tries again.
    let added = ask(&core, add(by_master(), "Desk key", PIN, true)).await;
    assert!(
        matches!(&added, Response::VaultWays { ways, .. } if ways.len() == 2),
        "{added:?}"
    );
    assert_eq!(key.pins().len(), 3);
    assert_eq!(key.left(), FULL);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_key_that_fails_at_its_second_call_becomes_no_way_in() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let only = ways(&core).await;

    // The key makes its credential, and nobody touches it for its answer.
    // The answer says what the key said, and no way is added.
    key.says_to_the_next_right_pins(&[None, Some(KeyError::NotTouched)]);
    assert_eq!(
        ask(&core, add(by_master(), "Desk key", PIN, false)).await,
        key_refused(KeyRefusal::NotTouched, Some(FULL))
    );
    assert_eq!(key.pins().len(), 2);
    assert_eq!(ways(&core).await, only);

    // The key makes its credential, and before it is asked for its answer
    // another program uses its tries up, down to the reserve. The second
    // call is held like any other, and no way is added.
    key.another_program_leaves_after_the_next_credential(RESERVE);
    assert_eq!(
        ask(&core, add(by_master(), "Desk key", PIN, true)).await,
        key_held(KeyHeld::Reserve, Some(RESERVE))
    );
    assert_eq!(key.pins().len(), 3);
    assert_eq!(ways(&core).await, only);
    key.another_program_leaves(FULL);

    // A name that is none is judged once the proof holds and before the
    // key is asked for anything.
    let nameless = ask(&core, add(by_master(), " \n\t ", PIN, false)).await;
    assert!(is_error(&nameless, ErrorCode::Invalid), "{nameless:?}");
    // A locked vault takes no key, and no key is touched to find out.
    lock(&core).await;
    let locked = ask(&core, add(by_master(), "Desk key", PIN, false)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    assert_eq!(key.pins().len(), 3);
    assert_eq!(ways(&core).await, only);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_request_at_the_key_while_another_waits_for_a_touch_is_busy_at_once() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (password, way) = set_up_with_key(&core).await;
    lock(&core).await;
    let sent = key.pins().len();

    // The first request is at the key, and the key waits for a finger.
    key.waits_for_a_finger();
    let first = core.send(unlock_with(&way, PIN, false));
    timeout(PATIENCE, async {
        while !key.is_waiting() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the key is asked");

    // Whatever else would send a PIN now is turned away at once. Its PIN
    // is not kept for later: nothing is sent behind the user's back when
    // the key is free again.
    for request in [
        unlock_with(&way, PIN, false),
        add(by_master(), "Second key", PIN, false),
        remove(by_key(&way, PIN), &password),
        delete(by_key(&way, PIN), "vault"),
    ] {
        let busy = ask(&core, request).await;
        assert!(is_error(&busy, ErrorCode::Busy), "{busy:?}");
    }
    assert!(key.is_waiting(), "the first request is not at the key");
    assert_eq!(key.pins().len(), sent + 1);
    // What does not need the key is answered meanwhile: the core does not
    // wait with the key.
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    assert_eq!(ways(&core).await.len(), 2);
    // The question about the key carries no PIN. It waits its turn and is
    // answered when the key is free.
    let status = core.send(Request::HardwareKey {});

    key.touch();
    let answer = timeout(PATIENCE, first).await.expect("an answer in time");
    assert!(opened(&answer), "{answer:?}");
    assert_eq!(
        timeout(PATIENCE, status).await.expect("an answer in time"),
        Response::HardwareKey {
            status: ready(FULL, KeySends::Freely),
        }
    );
    // One PIN reached the key: that of the request that was there first.
    assert_eq!(key.pins().len(), sent + 1);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn unlocking_with_a_key_is_held_or_refused_as_the_guard_and_the_key_say() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (_, way) = set_up_with_key(&core).await;
    lock(&core).await;
    let sent = key.pins().len();

    // What cannot be a PIN, even with the user's yes.
    assert_eq!(
        ask(&core, unlock_with(&way, "123", true)).await,
        key_held(KeyHeld::NotAPin, None)
    );
    // Few tries and no yes.
    key.another_program_leaves(ASK_BELOW - 1);
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, false)).await,
        key_held(KeyHeld::Unconfirmed, Some(ASK_BELOW - 1))
    );
    // The reserve.
    key.another_program_leaves(RESERVE);
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, true)).await,
        key_held(KeyHeld::Reserve, Some(RESERVE))
    );
    // No key is plugged in: its count cannot be read, and nothing is
    // risked blind.
    key.another_program_leaves(FULL);
    key.unplug();
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, true)).await,
        key_held(KeyHeld::TriesUnknown, None)
    );
    key.plug();
    // Nothing was sent for any of these.
    assert_eq!(key.pins().len(), sent);

    // The key refuses: nobody touches it, and then in words of its own.
    // Those words are not passed to the window.
    key.says_to_the_next_right_pins(&[
        Some(KeyError::NotTouched),
        Some(KeyError::Other(WORDS_OF_THE_KEY.to_owned())),
    ]);
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, false)).await,
        key_refused(KeyRefusal::NotTouched, Some(FULL))
    );
    let other = ask(&core, unlock_with(&way, PIN, false)).await;
    assert_eq!(other, key_refused(KeyRefusal::Other, Some(FULL)));
    assert!(!format!("{other:?}").contains(WORDS_OF_THE_KEY));
    // The vault stayed locked through all of it.
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);

    // With few tries and the user's yes it opens, and the key has all its
    // tries again.
    key.another_program_leaves(ASK_BELOW - 1);
    let answer = ask(&core, unlock_with(&way, PIN, true)).await;
    assert!(opened(&answer), "{answer:?}");
    assert_eq!(key.left(), FULL);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn the_hardware_key_says_what_a_pin_would_meet_right_now() {
    let directory = tempfile::tempdir().unwrap();
    // A run that cannot talk to hardware keys says so, and that is a
    // state and no error. Whatever needs a key is refused in such a run.
    let bare = start(
        &directory.path().join("data"),
        Some(&directory.path().join("vault")),
    );
    assert_eq!(key_status(&bare).await, KeyStatus::Unavailable);
    assert_eq!(ask(&bare, set_up()).await, Response::Done);
    for request in [
        add(by_master(), "Desk key", PIN, false),
        delete(by_key("0000000000000000", PIN), "vault"),
    ] {
        let refused = ask(&bare, request).await;
        assert!(is_error(&refused, ErrorCode::Unavailable), "{refused:?}");
    }
    timeout(PATIENCE, bare.stop()).await.unwrap();

    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    assert_eq!(key_status(&core).await, ready(FULL, KeySends::Freely));
    // What a PIN would meet, by the tries other programs left.
    for (left, sends) in [
        (ASK_BELOW, KeySends::Freely),
        (ASK_BELOW - 1, KeySends::AfterYes),
        (RESERVE + 1, KeySends::AfterYes),
        (RESERVE, KeySends::NotReserve),
        (1, KeySends::NotReserve),
        (0, KeySends::NotReserve),
    ] {
        key.another_program_leaves(left);
        assert_eq!(key_status(&core).await, ready(left, sends), "{left}");
    }
    key.another_program_leaves(FULL);
    // No key is plugged in.
    key.unplug();
    assert_eq!(key_status(&core).await, KeyStatus::NoKey);
    key.plug();
    // A key that does not say its count, and one that claims a count no
    // key has.
    key.says_nothing_of_its_count(true);
    assert_eq!(key_status(&core).await, KeyStatus::NotSupported);
    key.says_nothing_of_its_count(false);
    key.claims_tries(Some(FULL + 1));
    assert_eq!(key_status(&core).await, KeyStatus::NotSupported);
    key.claims_tries(None);
    // Asking sent no PIN and cost no try.
    assert_eq!(key.pins(), Vec::<Vec<u8>>::new());
    assert_eq!(key.left(), FULL);

    // The key becomes a way in, and then the user gets its PIN wrong
    // twice in this run.
    let open = Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, open.clone()).await, Response::Done);
    let way = add_the_key(&core).await;
    lock(&core).await;
    assert_eq!(
        ask(&core, unlock_with(&way, WRONG_PIN, false)).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 1))
    );
    assert_eq!(key_status(&core).await, ready(FULL - 1, KeySends::Freely));
    assert_eq!(
        ask(&core, unlock_with(&way, ALSO_WRONG_PIN, false)).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 2))
    );
    // The key has six tries, and this run sends it no PIN any more.
    assert_eq!(
        key_status(&core).await,
        ready(FULL - 2, KeySends::NotThisRun)
    );
    // That is what a PIN meets: not even the right one is sent.
    let sent = key.pins().len();
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, true)).await,
        key_held(KeyHeld::RunLimit, None)
    );
    assert_eq!(key.pins().len(), sent);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    // The right PIN from another program gives the key its tries back,
    // and the run nothing.
    key.another_program_leaves(FULL);
    assert_eq!(key_status(&core).await, ready(FULL, KeySends::NotThisRun));
    // The vault never hangs on the key alone: the master password opens.
    assert_eq!(ask(&core, open).await, Response::Done);
    timeout(PATIENCE, core.stop()).await.unwrap();

    // The next run counts anew.
    let core = start_with_key(directory.path(), &key);
    assert_eq!(key_status(&core).await, ready(FULL, KeySends::Freely));
    let answer = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(opened(&answer), "{answer:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn the_master_password_is_changed_with_the_old_one_and_the_vault_stays_as_it_was() {
    let directory = tempfile::tempdir().unwrap();
    let (data, place) = (
        directory.path().join("data"),
        directory.path().join("vault"),
    );
    // Without a place for a vault there is none to change.
    let bare = start(&data, None);
    let none = ask(&bare, change(MASTER, NEW_MASTER)).await;
    assert!(is_error(&none, ErrorCode::Unavailable), "{none:?}");
    timeout(PATIENCE, bare.stop()).await.unwrap();

    let core = start(&data, Some(&place));
    // Nor without a vault that is set up.
    let early = ask(&core, change(MASTER, NEW_MASTER)).await;
    assert!(is_error(&early, ErrorCode::Locked), "{early:?}");
    let profile = saved(&core, "Build box").await;
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let store = Request::StoreSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
        secret: text(PASSWORD),
    };
    assert_eq!(ask(&core, store).await, Response::Done);
    let state = (
        VaultStatus::Unlocked,
        vec![kept(&profile, SecretSlot::Login)],
    );
    let all = ways(&core).await;

    // The old one is wrong: nothing changes. The new one is too short:
    // nothing changes either.
    let wrong = ask(&core, change(NOT_THE_MASTER, NEW_MASTER)).await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    let short = ask(&core, change(MASTER, "eleven-char")).await;
    assert!(is_error(&short, ErrorCode::Invalid), "{short:?}");
    assert_eq!(vault(&core).await, state);

    // The change makes two keys from master passwords, so it may take
    // twice as long as opening the vault.
    assert_eq!(
        ask_for(PATIENCE * 2, &core, change(MASTER, NEW_MASTER)).await,
        Response::Done
    );
    // The vault is as it was: open, with what it keeps and its ways.
    assert_eq!(vault(&core).await, state);
    assert_eq!(ways(&core).await, all);

    // From now on the new one opens it, and the old one does not.
    lock(&core).await;
    let old = Request::UnlockVault {
        master: text(MASTER),
    };
    assert!(is_error(&ask(&core, old).await, ErrorCode::WrongSecret));
    let new = Request::UnlockVault {
        master: text(NEW_MASTER),
    };
    assert_eq!(ask(&core, new).await, Response::Done);
    assert_eq!(vault(&core).await, state);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn the_vault_is_deleted_only_with_a_proof_and_its_name_typed_out() {
    let directory = tempfile::tempdir().unwrap();
    let (data, place) = (
        directory.path().join("data"),
        directory.path().join("vault"),
    );
    // Without a place for a vault there is none to delete.
    let bare = start(&data, None);
    let none = ask(&bare, delete(by_master(), "vault")).await;
    assert!(is_error(&none, ErrorCode::Unavailable), "{none:?}");
    timeout(PATIENCE, bare.stop()).await.unwrap();

    let core = start(&data, Some(&place));
    // Nor without a vault that is set up.
    let early = ask(&core, delete(by_master(), "vault")).await;
    assert!(is_error(&early, ErrorCode::Locked), "{early:?}");
    let profile = saved(&core, "Build box").await;
    assert_eq!(ask(&core, set_up()).await, Response::Done);
    let store = Request::StoreSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
        secret: text(PASSWORD),
    };
    assert_eq!(ask(&core, store.clone()).await, Response::Done);
    let before = snapshot(&place);

    // The proof holds and the name is another one, or none: this is not
    // the vault the user means.
    for name in ["Vault", ""] {
        let refused = ask(&core, delete(by_master(), name)).await;
        assert!(
            is_error(&refused, ErrorCode::Invalid),
            "{name:?}: {refused:?}"
        );
    }
    assert_eq!(snapshot(&place), before);
    assert_eq!(
        vault(&core).await,
        (
            VaultStatus::Unlocked,
            vec![kept(&profile, SecretSlot::Login)]
        )
    );

    // The proof and the name: the vault is gone with everything in it,
    // and the answer is the state of a vault that was never set up.
    assert_eq!(
        ask(&core, delete(by_master(), "vault")).await,
        Response::Vault {
            status: VaultStatus::NotSetUp,
            kept: vec![],
            shell_settings: Vec::new(),
        }
    );
    assert!(!place.exists(), "something of the vault is left");
    assert_eq!(ways(&core).await, vec![]);
    // What is gone is not deleted a second time, and keeps nothing.
    let again = ask(&core, delete(by_master(), "vault")).await;
    assert!(is_error(&again, ErrorCode::Locked), "{again:?}");
    assert!(is_error(&ask(&core, store).await, ErrorCode::Locked));

    // The place takes a new vault, which knows nothing of the old one.
    let anew = Request::SetUpVault {
        master: text(NEW_MASTER),
    };
    assert_eq!(ask(&core, anew).await, Response::Done);
    assert_eq!(vault(&core).await, (VaultStatus::Unlocked, vec![]));
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_locked_vault_is_deleted_with_a_hardware_key_as_the_proof() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (_, way) = set_up_with_key(&core).await;
    lock(&core).await;
    let before = snapshot(&place);

    // A proof by key is an attempt at the key like any other: what cannot
    // be a PIN is held, and a wrong PIN is refused by the key and costs a
    // try.
    assert_eq!(
        ask(&core, delete(by_key(&way, "123"), "vault")).await,
        key_held(KeyHeld::NotAPin, None)
    );
    assert_eq!(
        ask(&core, delete(by_key(&way, WRONG_PIN), "vault")).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 1))
    );
    // The key proves it, and the name is not that of the vault.
    let named_wrong = ask(&core, delete(by_key(&way, PIN), "not-the-name")).await;
    assert!(
        is_error(&named_wrong, ErrorCode::Invalid),
        "{named_wrong:?}"
    );
    assert_eq!(snapshot(&place), before);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);

    // The key proves it, and the name is typed out: the vault is gone. It
    // did not have to be open for that.
    assert_eq!(
        ask(&core, delete(by_key(&way, PIN), "vault")).await,
        Response::Vault {
            status: VaultStatus::NotSetUp,
            kept: vec![],
            shell_settings: Vec::new(),
        }
    );
    assert!(!place.exists(), "something of the vault is left");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_vault_takes_no_more_ways_than_it_has_room_for_and_gets_no_master_password_back() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (password, first) = set_up_with_key(&core).await;

    // Fourteen more ways for the key, each proved with the key: sixteen
    // ways are as many as a vault takes.
    for number in 2..=15 {
        let name = format!("Key {number}");
        let added = ask(&core, add(by_key(&first, PIN), &name, PIN, false)).await;
        assert!(matches!(added, Response::VaultWays { .. }), "{added:?}");
    }
    let all = ways(&core).await;
    assert_eq!(all.len(), 16);
    // The master password first, then the keys in the order they came.
    assert_eq!(all[0].kind, VaultWayKind::MasterPassword);
    let names: Vec<&str> = all[1..].iter().map(|way| way.name.as_str()).collect();
    let mut expected = vec!["Desk key".to_owned()];
    expected.extend((2..=15).map(|number| format!("Key {number}")));
    assert_eq!(names, expected);

    // One more is refused once the proof holds, and the key is asked for
    // the proof and for nothing after it.
    let sent = key.pins().len();
    let full = ask(&core, add(by_key(&first, PIN), "One too many", PIN, false)).await;
    assert!(is_error(&full, ErrorCode::Invalid), "{full:?}");
    assert_eq!(key.pins().len(), sent + 1);
    assert_eq!(ways(&core).await, all);

    // With two keys and more the master password may go. (Since 22
    // December 2026, format 3:) the vault gets a new key with it, wrapped
    // for every key that stays, so each answers for it first; until then
    // nothing goes.
    let early = ask(&core, remove(by_key(&first, PIN), &password)).await;
    assert!(is_error(&early, ErrorCode::KeysNeeded), "{early:?}");
    assert_eq!(ways(&core).await, all);
    for way in &all[1..] {
        let answered = ask(
            &core,
            Request::AnswerForNewVaultKey {
                way: way.id.clone(),
                pin: text(PIN),
                confirmed: false,
            },
        )
        .await;
        assert!(
            matches!(answered, Response::VaultHealth { .. }),
            "{answered:?}"
        );
    }
    let removed = ask(&core, remove(by_key(&first, PIN), &password)).await;
    assert_eq!(
        removed,
        Response::VaultWays {
            name: "vault".to_owned(),
            ways: all[1..].to_vec(),
        }
    );
    // It does not come back by "changing" it: the vault has none.
    let none = ask(&core, change(MASTER, NEW_MASTER)).await;
    assert!(is_error(&none, ErrorCode::Invalid), "{none:?}");
    // And what was the master password proves nothing any more.
    let no_proof = ask(&core, remove(by_master(), &first)).await;
    assert!(is_error(&no_proof, ErrorCode::WrongSecret), "{no_proof:?}");
    assert_eq!(ways(&core).await.len(), 15);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_new_master_password_waits_for_the_key_to_answer_and_the_key_opens_the_new_vault() {
    use mimir_proto::VaultLayout;
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (_password, way) = set_up_with_key(&core).await;

    // The vault gets a new key, wrapped for the key as well: without its
    // answer nothing changes.
    let early = ask(&core, change(MASTER, NEW_MASTER)).await;
    assert!(is_error(&early, ErrorCode::KeysNeeded), "{early:?}");
    match ask(&core, Request::VaultHealth {}).await {
        Response::VaultHealth { health } => {
            assert_eq!(health.layout, VaultLayout::Current);
            assert_eq!(health.keys_to_ask.len(), 1, "{health:?}");
            assert_eq!(health.keys_to_ask[0].id, way);
            assert!(health.keys_answered.is_empty(), "{health:?}");
        }
        other => panic!("no health: {other:?}"),
    }
    match ask(
        &core,
        Request::AnswerForNewVaultKey {
            way: way.clone(),
            pin: text(PIN),
            confirmed: false,
        },
    )
    .await
    {
        Response::VaultHealth { health } => {
            assert!(health.keys_to_ask.is_empty(), "{health:?}");
            assert_eq!(health.keys_answered, vec![way.clone()]);
        }
        other => panic!("the key did not answer: {other:?}"),
    }
    assert_eq!(ask(&core, change(MASTER, NEW_MASTER)).await, Response::Done);

    // The key opens the vault with its new salt.
    lock(&core).await;
    let again = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(opened(&again), "{again:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[test]
fn a_request_that_manages_the_vault_does_not_show_what_was_typed_when_it_is_printed() {
    let requests = [
        unlock_with("0123456789abcdef", PIN, false),
        add(by_master(), "Desk key", PIN, true),
        add(by_key("0123456789abcdef", WRONG_PIN), "Desk key", PIN, true),
        remove(by_key("0123456789abcdef", PIN), "fedcba9876543210"),
        remove(by_wrong_master(), "fedcba9876543210"),
        change(MASTER, NEW_MASTER),
        delete(by_master(), "vault"),
    ];
    for request in requests {
        for printed in [format!("{request:?}"), format!("{request:#?}")] {
            for typed in [MASTER, NEW_MASTER, NOT_THE_MASTER, PIN, WRONG_PIN] {
                assert!(!printed.contains(typed), "{typed:?} shows in {printed}");
            }
        }
    }
}

#[test]
fn the_settings_of_a_core_say_of_the_hardware_key_only_whether_there_is_one() {
    let with = CoreOptions {
        hardware_key: Some(Box::new(StandIn::new(7))),
        ..CoreOptions::default()
    };
    let printed = format!("{with:?}");
    assert!(printed.contains("hardware_key: true"), "{printed}");
    let without = format!("{:?}", CoreOptions::default());
    assert!(without.contains("hardware_key: false"), "{without}");
}

/// How many secrets the writing core stores, and how many new keys the
/// other core gives the vault meanwhile, in the test below.
const STORED: usize = 9;
const NEW_KEYS: usize = 3;

/// Finding M4 of the second review of the vault: two cores (two windows)
/// on one vault. One stores secrets, locking and opening the vault now and
/// then (an opening tidies what new keys left behind); the other gives the
/// vault a new key, again and again, by "changing" the master password to
/// itself. Before, nothing kept the two apart: one wrote its index over the
/// new head of the other, or tidied away the secrets of a new key it had
/// not seen, and the one with the old key in memory called every secret
/// damaged. Now each turn at the vault holds a lock on its directory, and
/// a core whose key was replaced is locked and opens again.
///
/// Afterwards, and after every new key, every secret that was stored reads
/// back as it was, and the index and the files agree: nothing is missing,
/// rolled back or foreign.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_cores_on_one_vault_lose_no_secret_while_one_gives_it_new_keys() {
    use mimir_core::askpass::secret_id;
    use mimir_core::secrets::{Secret, SecretSource, Vault};
    use std::sync::{Arc, Mutex};

    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let writer = start(&directory.path().join("writer"), Some(&place));
    let changer = start(&directory.path().join("changer"), Some(&place));
    assert_eq!(ask(&writer, set_up()).await, Response::Done);
    let unlock = || Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&changer, unlock()).await, Response::Done);
    let mut profiles = Vec::new();
    for number in 0..STORED {
        profiles.push(saved(&writer, &format!("Box {number}")).await);
    }

    // What was stored, as the writer heard it: the name and the value.
    let stored: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    // Every stored secret reads back, and index and files agree.
    let check = |stored: &[(String, String)]| {
        let vault = Vault::open(&place);
        let master = Secret::new(MASTER.as_bytes().to_vec());
        vault.unlock(&master).unwrap();
        let found = vault.findings().unwrap();
        assert!(found.is_clean(), "{found:?}");
        assert!(found.foreign.is_empty(), "{found:?}");
        for (profile, value) in stored {
            let id = secret_id(profile, SecretSlot::Login).unwrap();
            let back = vault.get(&id).unwrap().expect("a stored secret is there");
            assert_eq!(back.expose(), value.as_bytes(), "{profile}");
        }
    };

    let writes = async {
        for (number, profile) in profiles.iter().enumerate() {
            // gitleaks:allow (test dummy, not a key)
            let value = format!("not-a-real-password-{number}");
            let store = Request::StoreSecret {
                profile: profile.id.clone(),
                slot: SecretSlot::Login,
                secret: text(&value),
            };
            let mut tries = 0;
            loop {
                tries += 1;
                assert!(tries <= 2 * NEW_KEYS + 2, "secret {number} never stored");
                let answer = ask(&writer, store.clone()).await;
                if answer == Response::Done {
                    break;
                }
                // The other core gave the vault a new key: the old one in
                // memory opens nothing, and this core locked its vault.
                assert!(is_error(&answer, ErrorCode::Locked), "{answer:?}");
                assert_eq!(ask(&writer, unlock()).await, Response::Done);
            }
            stored.lock().unwrap().push((profile.id.clone(), value));
            if number % 3 == 2 {
                lock(&writer).await;
                assert_eq!(ask(&writer, unlock()).await, Response::Done);
            }
        }
    };
    let new_keys = async {
        for _ in 0..NEW_KEYS {
            let answer = ask(&changer, change(MASTER, MASTER)).await;
            assert_eq!(answer, Response::Done);
            let seen = stored.lock().unwrap().clone();
            tokio::task::block_in_place(|| check(&seen));
        }
    };
    tokio::join!(writes, new_keys);

    let all = stored.lock().unwrap().clone();
    assert_eq!(all.len(), STORED);
    tokio::task::block_in_place(|| check(&all));
    timeout(PATIENCE, writer.stop()).await.unwrap();
    timeout(PATIENCE, changer.stop()).await.unwrap();
}
