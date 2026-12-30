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

#[path = "core_secrets/by_key.rs"]
mod by_key;
#[path = "core_secrets/keep_only.rs"]
mod keep_only;
#[path = "core_secrets/key_at_work.rs"]
mod key_at_work;
#[path = "core_secrets/one_guard.rs"]
mod one_guard;
#[path = "core_secrets/profile_secrets.rs"]
mod profile_secrets;
#[path = "core_secrets/same_key.rs"]
mod same_key;
#[path = "core_secrets/vault_as_a_whole.rs"]
mod vault_as_a_whole;
#[path = "core_secrets/ways_in.rs"]
mod ways_in;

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

// Managing the vault through the core: its ways in, a hardware key as one
// of them, another master password, and the end of the vault.
//
// No real key is asked. The stand-in below is the one of the tests of the
// guard (`tests/hardware_key.rs`), copied here in the parts these tests
// need, because the tests of this crate share no file of helpers. It has
// two things more: it answers like a key of its own, so that the vault
// can tell one key from another, and it can wait for a finger.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use mimir_core::hardware_key::{Authenticator, KeyError, WithoutPin, ASK_BELOW, RESERVE};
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
    /// The tries of the keys that are not plugged in now, by their number.
    /// One that is not here was never wrong.
    others: BTreeMap<u8, u32>,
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
    without_pin: NoPin,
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
                others: BTreeMap::new(),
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
                without_pin: NoPin::NotTold,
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
    /// it answers, its answers are its own, and so is its count.
    fn is_another_key_now(&self, number: u8) {
        let mut inside = self.inside();
        let (gone, left) = (inside.number, inside.left);
        inside.others.insert(gone, left);
        inside.left = inside.others.remove(&number).unwrap_or(FULL);
        inside.row = 0;
        inside.number = number;
    }

    fn asked_without_a_pin(&self, does: NoPin) {
        self.inside().without_pin = does;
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
        credential: &[u8],
        salt: &[u8; 32],
    ) -> Result<Secret, KeyError> {
        self.sent(pin)?;
        let number = self.inside().number;
        // A device answers for the credentials it made and for no other.
        if credential.get(1) != Some(&number) {
            return Err(KeyError::NotThisKey);
        }
        Ok(Secret::new(answer_of(number, salt).to_vec()))
    }

    fn answer_without_pin(
        &mut self,
        _relying_party: &str,
        _credential: &[u8],
        salt: &[u8; 32],
    ) -> WithoutPin {
        let inside = self.inside();
        match inside.without_pin {
            NoPin::NotTold => WithoutPin::NotTold,
            NoPin::Refuses => WithoutPin::Refused,
            NoPin::AnswersTheSame => {
                WithoutPin::Answered(Secret::new(answer_of(inside.number, salt).to_vec()))
            }
        }
    }
}

/// What the stand-in does when it is asked without a PIN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoPin {
    /// It could not be told: nobody touched it.
    NotTold,
    Refuses,
    /// It gives the answer it gives with the PIN: a key that speaks only
    /// CTAP 2.0.
    AnswersTheSame,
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
