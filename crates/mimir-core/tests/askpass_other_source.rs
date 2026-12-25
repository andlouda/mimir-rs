//! Mimir as the password helper of `ssh` for a profile whose secrets are
//! in another source than the vault: the system's keyring (`docs/SPEC.md`,
//! "Der System-Schlüsselbund als zweite Quelle").
//!
//! The rules of a login are the same for every source, and there is one
//! path for them (`askpass::decide`): the token, the `ssh` it was given
//! to, the question that is recognised, the one try, what vouches for the
//! profile, the log. Only where the secret is read differs. These tests
//! hold that: the secret comes from the source the profile names and from
//! no other, and none of the rules is skipped on the way.
//!
//! No `ssh` runs here and no keyring is touched: the other source is a
//! stand-in in memory, and the test process plays the helper, as in
//! `tests/askpass.rs`. No secret in this file is anyone's.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::askpass::{self, AskpassListener, AskpassServer, Asks, Hop, Reply, Ticket};
use mimir_core::audit::{AuditLog, ReadOutcome};
use mimir_core::keyring::Asking;
use mimir_core::secrets::{Secret, SecretError, SecretId, SecretSource, Vault};
use mimir_proto::{Event, PaneId, SecretSlot};
use tokio::sync::mpsc;
use tokio::time::timeout;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
const PANE: PaneId = PaneId(4);
const MASTER: &[u8] = b"a master password of the test";
const IN_THE_VAULT: &[u8] = b"stored-Password in the vault 42";
const IN_THE_KEYRING: &[u8] = b"stored-Password in the keyring 7";
const PATIENCE: Duration = Duration::from_secs(20);
const PROGRAM: &str = "/opt/mimir/bin/mimir";
/// The program that answers as the keyring.
const ANSWERS: &str = "/usr/bin/not-a-real-keyring";
const DEV_ASKED: &str = "dev@build.example's password: ";

fn password_hop() -> Hop {
    Hop {
        slot: SecretSlot::Login,
        user: "dev".to_owned(),
        hosts: vec!["build.example".to_owned()],
        asks: Asks::Password,
        away: 0,
    }
}

/// The other source: one secret in memory, and how it answers.
struct Elsewhere {
    secret: Vec<u8>,
    answers: Mutex<Result<(), SecretError>>,
    /// How often it was read.
    read: Mutex<u32>,
    /// While set, a read does not come back: the keyring's own question is
    /// on the screen and nobody answers it.
    holds: AtomicBool,
    /// The question of the last login that asked.
    asking: Mutex<Option<Arc<Asking>>>,
}

impl SecretSource for Elsewhere {
    fn name(&self) -> &'static str {
        "keyring"
    }

    fn get(&self, _id: &SecretId) -> Result<Option<Secret>, SecretError> {
        *self.read.lock().unwrap() += 1;
        while self.holds.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.answers.lock().unwrap().clone()?;
        Ok(Some(Secret::new(self.secret.clone())))
    }

    fn get_for(&self, id: &SecretId, asking: &Arc<Asking>) -> Result<Option<Secret>, SecretError> {
        asking.answers(ANSWERS);
        *self.asking.lock().unwrap() = Some(Arc::clone(asking));
        self.get(id)
    }

    fn put(&self, _id: &SecretId, _secret: &Secret) -> Result<(), SecretError> {
        Err(SecretError::KeyringRefused)
    }

    fn delete(&self, _id: &SecretId) -> Result<bool, SecretError> {
        Ok(false)
    }

    fn kept(&self) -> Result<Vec<SecretId>, SecretError> {
        Ok(Vec::new())
    }
}

struct Setup {
    place: tempfile::TempDir,
    server: AskpassServer,
    elsewhere: Arc<Elsewhere>,
    vouches: Arc<AtomicBool>,
    _vault: Arc<Vault>,
    events: mpsc::Receiver<Event>,
}

impl Setup {
    fn socket(&self) -> PathBuf {
        self.place.path().join("run").join("askpass.sock")
    }

    /// A ticket for a login of the test profile whose secrets are in the
    /// other source, given to this process as if it were the `ssh`.
    fn ticket(&self) -> Ticket {
        let vouches = Arc::clone(&self.vouches);
        let elsewhere: Arc<dyn SecretSource> = self.elsewhere.clone();
        let ticket = self
            .server
            .issue_from(
                PROFILE,
                PANE,
                vec![password_hop()],
                Arc::new(move || vouches.load(Ordering::SeqCst)),
                Some(elsewhere),
            )
            .expect("a ticket");
        ticket.bind(std::process::id());
        ticket
    }

    /// The program each entry of the log says answered as the keyring.
    fn logged_keyrings(&self) -> Vec<Option<String>> {
        let directory = self.place.path().join("audit").join(askpass::LOG_DIRECTORY);
        AuditLog::open(&directory)
            .and_then(|log| log.recent(100))
            .expect("the log reads")
            .entries
            .into_iter()
            .map(|entry| entry.keyring)
            .collect()
    }

    /// The tool and the outcome of each entry of the log of the logins.
    fn logged(&self) -> Vec<(String, ReadOutcome)> {
        let directory = self.place.path().join("audit").join(askpass::LOG_DIRECTORY);
        if !directory.exists() {
            return Vec::new();
        }
        AuditLog::open(&directory)
            .and_then(|log| log.recent(100))
            .expect("the log reads")
            .entries
            .into_iter()
            .map(|entry| (entry.tool, entry.outcome))
            .collect()
    }
}

/// An open vault that holds a secret of the profile under the very name
/// the other source is asked for, and the server of the socket.
fn setup() -> Setup {
    let place = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(&place.path().join("vault")));
    vault.set_up(&Secret::new(MASTER.to_vec())).unwrap();
    let own = askpass::secret_id(PROFILE, SecretSlot::Login).unwrap();
    vault
        .put(&own, &Secret::new(IN_THE_VAULT.to_vec()))
        .unwrap();
    let run = place.path().join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let listener = AskpassListener::bind(
        &run.join("askpass.sock"),
        &place.path().join("audit"),
        Path::new(PROGRAM),
    )
    .expect("the socket is bound");
    let (events, receiver) = mpsc::channel(16);
    let server = askpass::start(listener, Some(Arc::clone(&vault)), events);
    Setup {
        place,
        server,
        elsewhere: Arc::new(Elsewhere {
            secret: IN_THE_KEYRING.to_vec(),
            answers: Mutex::new(Ok(())),
            read: Mutex::new(0),
            holds: AtomicBool::new(false),
            asking: Mutex::new(None),
        }),
        vouches: Arc::new(AtomicBool::new(true)),
        _vault: vault,
        events: receiver,
    }
}

async fn ask(setup: &Setup, token: &str) -> Option<Vec<u8>> {
    let (socket, token) = (setup.socket(), token.to_owned());
    let reply = timeout(
        PATIENCE,
        tokio::task::spawn_blocking(move || {
            askpass::ask_core(&socket, &token, DEV_ASKED, PATIENCE)
        }),
    )
    .await
    .expect("an answer in time")
    .unwrap();
    match reply {
        Reply::Secret(secret) => Some(secret.to_vec()),
        Reply::Pane => None,
    }
}

fn given() -> (String, ReadOutcome) {
    ("login_secret_given".to_owned(), ReadOutcome::Done)
}

fn withheld(code: &str) -> (String, ReadOutcome) {
    (
        "login_secret_withheld".to_owned(),
        ReadOutcome::Refused(code.to_owned()),
    )
}

/// The secret of a profile that names the keyring comes from the keyring,
/// although the vault is open and holds one under the same name; it is
/// given once, and it is in the log like any other.
///
/// Would fail if: `askpass::fetch` read the vault for a login that was
/// issued for another source (`Login::elsewhere`), or the one try or the
/// log entry were left out on that way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_secret_comes_from_the_source_the_profile_names_once_and_is_logged() {
    let mut setup = setup();
    let ticket = setup.ticket();
    assert_eq!(
        ask(&setup, ticket.token()).await.as_deref(),
        Some(IN_THE_KEYRING)
    );
    assert_eq!(ask(&setup, ticket.token()).await, None);
    assert_eq!(*setup.elsewhere.read.lock().unwrap(), 1);
    assert_eq!(setup.logged(), [given(), withheld("barred")]);
    // Finding KR-M1: beside the secret that was given stands which program
    // answered as the keyring; the second question never got that far.
    // (Would fail if `decide` left it out of the entry.)
    assert_eq!(setup.logged_keyrings(), [Some(ANSWERS.to_owned()), None]);
    // Finding VK-L6: the window was told that the keyring is asked for
    // this pane, and when that was over; once, for the one read.
    // (Would fail if `fetch_elsewhere` read the source without a word.)
    let mut told = Vec::new();
    while let Ok(event) = setup.events.try_recv() {
        told.push(event);
    }
    assert_eq!(
        told,
        [
            Event::LoginAsksKeyring {
                pane: PANE,
                asks: true
            },
            Event::LoginAsksKeyring {
                pane: PANE,
                asks: false
            },
        ]
    );
}

/// A secret from the keyring leaves only while the profile vouches for it
/// (its entry carries its valid seal and says what the pane was opened
/// with), exactly as one from the vault.
///
/// Would fail if: the way of the other source returned the secret before
/// `decide` asked what vouches for the profile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_from_the_keyring_leaves_only_while_its_profile_vouches_for_it() {
    let setup = setup();
    setup.vouches.store(false, Ordering::SeqCst);
    let ticket = setup.ticket();
    assert_eq!(ask(&setup, ticket.token()).await, None);
    assert_eq!(setup.logged(), [withheld("not_confirmed")]);
}

/// A keyring that is locked, did not answer in time, is missing or
/// refuses gives nothing, and the open vault does not stand in with the
/// secret it holds under the same name: `ssh` asks in the pane.
///
/// Would fail if: `askpass::fetch_elsewhere` fell back to the vault, or
/// handed out anything on a failure.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyring_that_gives_nothing_is_not_replaced_by_the_vault() {
    for (failure, code) in [
        (SecretError::KeyringLocked, "not_confirmed"),
        (SecretError::KeyringSlow, "not_confirmed"),
        (SecretError::KeyringMissing, "busy"),
        (SecretError::KeyringRefused, "busy"),
    ] {
        let setup = setup();
        *setup.elsewhere.answers.lock().unwrap() = Err(failure.clone());
        let ticket = setup.ticket();
        assert_eq!(ask(&setup, ticket.token()).await, None, "{failure:?}");
        assert_eq!(setup.logged(), [withheld(code)], "{failure:?}");
    }
}

/// Finding VK-M2: a login that ends while the keyring is still asked (the
/// pane was closed while the keyring's question was up) gets nothing, at
/// once, and is never written down as given. What the keyring hands out
/// afterwards goes nowhere.
///
/// Would fail if: `askpass::fetch_elsewhere` waited for the source without
/// watching `Login::over`, or `decide` wrote `login_secret_given` for a
/// login that is over.
///
/// Finding KR-M4: the source is told that nobody waits any more, and the
/// window hears "no longer asked" only when the source has really returned:
/// until then the keyring's question may be on the screen.
///
/// Would fail if: `fetch_elsewhere` did not call `Asking::call_off`, or
/// sent `asks: false` when it stopped waiting.
///
/// No pause stands for a proof here (finding TQ-4). The helper has its
/// answer only after `fetch_elsewhere` has returned, so a "no longer
/// asked" that is sent when the waiting stops is among the events by then,
/// and the look right after the answer finds it. After the last event
/// ("no longer asked", sent once the source has returned) nothing of this
/// login runs any more, and the log is written before the helper is
/// answered: both looks at the end are behind everything that could
/// change them. What order cannot show: a "no longer asked" sent from a
/// task of its own that does not wait for the source, if that task has not
/// run when the helper has its answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_that_ends_while_the_keyring_is_asked_gets_nothing_and_is_not_logged_as_given() {
    let mut setup = setup();
    setup.elsewhere.holds.store(true, Ordering::SeqCst);
    let ticket = setup.ticket();
    let (socket, token) = (setup.socket(), ticket.token().to_owned());
    let asking = tokio::task::spawn_blocking(move || {
        askpass::ask_core(&socket, &token, DEV_ASKED, PATIENCE)
    });
    // The source is being read, and does not come back.
    let began = std::time::Instant::now();
    while *setup.elsewhere.read.lock().unwrap() == 0 {
        assert!(began.elapsed() < PATIENCE, "the source was never asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The login is over: its ticket goes, as when the step of `ssh` ends.
    drop(ticket);
    let reply = timeout(PATIENCE, asking)
        .await
        .expect("the helper is answered although the source still holds")
        .unwrap();
    assert!(matches!(reply, Reply::Pane));
    let asking = setup.elsewhere.asking.lock().unwrap().clone();
    assert!(asking.is_some_and(|asking| asking.is_called_off()));
    // The keyring still asks: the window goes on saying so. The helper is
    // answered, so everything said up to that answer is here.
    let asks = |asks| Event::LoginAsksKeyring { pane: PANE, asks };
    assert_eq!(setup.events.try_recv(), Ok(asks(true)));
    assert!(setup.events.try_recv().is_err(), "it was said too early");
    // Nothing is written down as given: the log has its one entry before
    // the helper is answered.
    assert_eq!(setup.logged(), [withheld("not_confirmed")]);
    // The source comes back now, with the secret: too late for anybody.
    setup.elsewhere.holds.store(false, Ordering::SeqCst);
    let told = timeout(PATIENCE, setup.events.recv()).await.unwrap();
    assert_eq!(told, Some(asks(false)));
    // That word is the last thing done for this login, after the source
    // has returned with the secret: what the log holds now is all of it.
    assert_eq!(setup.logged(), [withheld("not_confirmed")]);
    assert_eq!(*setup.elsewhere.read.lock().unwrap(), 1);
}
