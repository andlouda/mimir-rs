//! The vault locks itself on a screen lock and a suspend as logind says
//! them on the system bus (`docs/SPEC.md`, "Selbstsperre des Tresors").
//!
//! Never the real system bus: each test starts a private `dbus-daemon` and
//! serves a stand-in for logind on it, which the core is pointed at. Without
//! `dbus-daemon` the tests say so through the one skip of the tests
//! (`mimir_testkit::skip`) and check nothing, like the tests of `sshd`.
//!
//! "This signal locks nothing" is never shown by waiting a while for a lock
//! that does not come (finding TQ-4 of the audit of the tests): on a loaded
//! machine the lock would simply come later. It is shown by order. The
//! watcher (`src/screen_lock.rs`) takes one signal at a time and hands the
//! core what it means before it takes the next, and the core tells its
//! locks in the order it was handed them. So the test waits until the
//! watcher is seen to have taken a signal that stands behind the one that
//! must not lock (it asks the stand-in for the sessions, or for a new delay
//! of the sleep, which the stand-in counts), and then has logind say
//! something that locks for another reason. The first lock the window is
//! told of must have that other reason.
//!
//! Where the watcher hears only its own session, a lock signal and a
//! locked hint make it ask logind nothing, so nothing shows that it has
//! taken them. Those two are proven where it hears every session of the
//! user, through the same rules and the same reading of the signal; see
//! the tests that say so.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::audit::AuditLog;
use mimir_core::hook_server::HookListener;
use mimir_core::screen_lock::ScreenLockBus;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{
    Event, Request, Response, SecretText, VaultLockReason, VaultLocking, VaultStatus,
};
use tokio::io::AsyncBufReadExt;
use tokio::sync::mpsc;
use tokio::time::timeout;
use zbus::{Connection, OwnedObjectPath, Variant};

const MASTER: &str = "not-a-real-master-password";
/// The longest wait for an answer, a daemon, or something to happen.
const PATIENCE: Duration = Duration::from_secs(20);
/// How long a core whose bus is not there is given to try it. No proof of
/// anything: behind that address is no bus that could be heard later.
const NOT_IN: Duration = Duration::from_millis(700);
const LOGIND: &str = "org.freedesktop.login1";
const MANAGER_PATH: &str = "/org/freedesktop/login1";
const SESSION_PATH: &str = "/org/freedesktop/login1/session/_31";
const SESSION: &str = "org.freedesktop.login1.Session";

/// A private bus, ended with the test.
struct Bus {
    _daemon: tokio::process::Child,
    address: String,
    _place: tempfile::TempDir,
}

/// Where `dbus-daemon` is, by the one list of the programs the tests need
/// (`ci/test-programs.txt`); `None`, said as a skip, where it is missing.
#[track_caller]
fn dbus_daemon() -> Option<PathBuf> {
    mimir_testkit::programs::need("dbus-daemon")
}

/// Starts a private bus; `None` where `dbus-daemon` is missing.
async fn private_bus() -> Option<Bus> {
    let program = dbus_daemon()?;
    let place = tempfile::tempdir().unwrap();
    let mut daemon = tokio::process::Command::new(program)
        .arg("--session")
        .arg("--nofork")
        .arg("--print-address=1")
        .arg(format!("--address=unix:dir={}", place.path().display()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("dbus-daemon starts");
    let stdout = daemon.stdout.take().unwrap();
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    let address = timeout(PATIENCE, lines.next_line())
        .await
        .expect("dbus-daemon says its address in time")
        .unwrap()
        .expect("dbus-daemon says its address");
    Some(Bus {
        _daemon: daemon,
        address: address.trim().to_owned(),
        _place: place,
    })
}

/// A session of another user, beside the one of this user.
const OTHER_PATH: &str = "/org/freedesktop/login1/session/_32";

/// The manager of the stand-in for logind: it names one session, and
/// keeps which processes asked for theirs. Without `in_session` this
/// process is in no session, and logind lists one of this user and one of
/// another. It grants every delay of the sleep and keeps the other end of
/// each, so that a test sees when Mimir lets go of it. It counts how often
/// it was asked for the sessions: a watcher that hears every session of the
/// user asks that for each lock it takes, which shows that it has taken it.
struct Manager {
    asked: Arc<Mutex<Vec<u32>>>,
    in_session: bool,
    delays: Arc<Mutex<Vec<std::os::unix::net::UnixStream>>>,
    listed: Arc<AtomicUsize>,
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Manager {
    #[zbus(name = "GetSessionByPID")]
    fn get_session_by_pid(&self, pid: u32) -> zbus::fdo::Result<OwnedObjectPath> {
        self.asked.lock().unwrap().push(pid);
        if !self.in_session {
            return Err(zbus::fdo::Error::Failed("no session".to_owned()));
        }
        OwnedObjectPath::try_from(SESSION_PATH)
            .map_err(|_| zbus::fdo::Error::Failed("no path".to_owned()))
    }

    fn list_sessions(&self) -> Vec<(String, u32, String, String, OwnedObjectPath)> {
        self.listed.fetch_add(1, Ordering::SeqCst);
        let me = rustix::process::getuid().as_raw();
        vec![
            (
                "31".to_owned(),
                me,
                "me".to_owned(),
                "seat0".to_owned(),
                OwnedObjectPath::try_from(SESSION_PATH).unwrap(),
            ),
            (
                "32".to_owned(),
                me.wrapping_add(1),
                "other".to_owned(),
                "seat1".to_owned(),
                OwnedObjectPath::try_from(OTHER_PATH).unwrap(),
            ),
        ]
    }

    fn inhibit(
        &self,
        what: &str,
        _who: &str,
        _why: &str,
        mode: &str,
    ) -> zbus::fdo::Result<zbus::OwnedFd> {
        if what != "sleep" || mode != "delay" {
            return Err(zbus::fdo::Error::Failed("not this".to_owned()));
        }
        let (given, kept) = std::os::unix::net::UnixStream::pair()
            .map_err(|_| zbus::fdo::Error::Failed("no pair".to_owned()))?;
        self.delays.lock().unwrap().push(kept);
        Ok(zbus::OwnedFd::from(std::os::fd::OwnedFd::from(given)))
    }
}

/// The stand-in for logind on the bus, under logind's name.
async fn logind(bus: &Bus) -> (Connection, Arc<Mutex<Vec<u32>>>) {
    let (connection, asked, _delays) = logind_with(bus, true).await;
    (connection, asked)
}

/// The same, with this process in a session or not, and the other ends of
/// the delays of the sleep it granted.
async fn logind_with(
    bus: &Bus,
    in_session: bool,
) -> (
    Connection,
    Arc<Mutex<Vec<u32>>>,
    Arc<Mutex<Vec<std::os::unix::net::UnixStream>>>,
) {
    let served = logind_serving(bus, in_session).await;
    (served.connection, served.asked, served.delays)
}

/// The stand-in for logind with everything it keeps.
struct Served {
    connection: Connection,
    asked: Arc<Mutex<Vec<u32>>>,
    delays: Arc<Mutex<Vec<std::os::unix::net::UnixStream>>>,
    /// How often it was asked for the sessions.
    listed: Arc<AtomicUsize>,
}

async fn logind_serving(bus: &Bus, in_session: bool) -> Served {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let delays = Arc::new(Mutex::new(Vec::new()));
    let listed = Arc::new(AtomicUsize::new(0));
    let connection = zbus::connection::Builder::address(bus.address.as_str())
        .name(LOGIND)
        .serve_at(
            MANAGER_PATH,
            Manager {
                asked: Arc::clone(&asked),
                in_session,
                delays: Arc::clone(&delays),
                listed: Arc::clone(&listed),
            },
        )
        .build()
        .await
        .expect("the stand-in for logind is on the bus");
    Served {
        connection,
        asked,
        delays,
        listed,
    }
}

/// Waits, bounded, until the stand-in was asked for the sessions at least
/// this often: the watcher has taken a lock signal and asks whose session
/// it is.
async fn until_listed(listed: &AtomicUsize, at_least: usize) {
    let waited = timeout(PATIENCE, async {
        while listed.load(Ordering::SeqCst) < at_least {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        waited.is_ok(),
        "the watcher never asked logind whose session a lock is of"
    );
}

/// Waits, bounded, until the stand-in has granted at least this many
/// delays of the sleep: the watcher has taken a waking and asks for the
/// delay of the next sleep.
async fn until_delays(delays: &Mutex<Vec<std::os::unix::net::UnixStream>>, at_least: usize) {
    let waited = timeout(PATIENCE, async {
        while delays.lock().unwrap().len() < at_least {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        waited.is_ok(),
        "the watcher never asked logind for a new delay of the sleep"
    );
}

/// Has the bus answer this connection: everything the connection sent
/// before is with the bus then, and passed on to whoever hears it, before
/// anything another connection sends afterwards.
async fn passed_on(connection: &Connection) {
    connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetId",
            &(),
        )
        .await
        .expect("the bus answers");
}

async fn emit_lock(connection: &Connection) {
    emit_lock_at(connection, SESSION_PATH).await;
}

async fn emit_lock_at(connection: &Connection, path: &str) {
    connection
        .emit_signal(None::<&str>, path, SESSION, "Lock", &())
        .await
        .unwrap();
}

/// Whether Mimir still holds the delay whose other end this is: nothing
/// comes and the end stays open, within a short while.
fn still_held(kept: &std::os::unix::net::UnixStream) -> bool {
    use std::io::Read;
    kept.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    let mut byte = [0_u8; 1];
    match (&*kept).read(&mut byte) {
        Ok(0) => false,
        Ok(_) => true,
        Err(error) => matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ),
    }
}

async fn emit_locked_hint(connection: &Connection, locked: bool) {
    emit_locked_hint_at(connection, SESSION_PATH, locked).await;
}

async fn emit_locked_hint_at(connection: &Connection, path: &str, locked: bool) {
    let changed = std::collections::HashMap::from([("LockedHint", Variant::from(locked))]);
    connection
        .emit_signal(
            None::<&str>,
            path,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(SESSION, changed, Vec::<&str>::new()),
        )
        .await
        .unwrap();
}

async fn emit_prepare_for_sleep(connection: &Connection, going: bool) {
    connection
        .emit_signal(
            None::<&str>,
            MANAGER_PATH,
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &going,
        )
        .await
        .unwrap();
}

struct Places {
    _root: tempfile::TempDir,
    data: PathBuf,
    vault: PathBuf,
    socket: PathBuf,
    audit: PathBuf,
}

fn places() -> Places {
    let root_dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(root_dir.path()).unwrap();
    let run = root.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    Places {
        _root: root_dir,
        data: root.join("data"),
        vault: root.join("vault"),
        socket: run.join("hook.sock"),
        audit: root.join("audit"),
    }
}

/// A core with a vault and the log of hooks, listening to logind on this
/// bus if there is one; with the reasons of the locks the window is told.
fn start(
    places: &Places,
    bus: Option<ScreenLockBus>,
) -> (Core, mpsc::UnboundedReceiver<VaultLockReason>) {
    let hooks = HookListener::bind(&places.socket, &places.audit).expect("the socket is bound");
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(places.data.clone()),
        vault: Some(places.vault.clone()),
        hooks: Some(hooks),
        screen_lock_bus: bus,
        ..CoreOptions::default()
    });
    let (locks, told) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if let Event::VaultLocked { why } = event {
                let _ = locks.send(why);
            }
        }
    });
    (core, told)
}

async fn ask(core: &Core, request: Request) -> Response {
    let response = timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time");
    assert!(!format!("{response:?}").contains(MASTER));
    response
}

async fn set_up(core: &Core) {
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(core, Request::SetUpVault { master }).await,
        Response::Done
    );
    assert_eq!(status(core).await, VaultStatus::Unlocked);
}

/// Opens the vault again with the master password.
async fn unlock(core: &Core) {
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(core, Request::UnlockVault { master }).await,
        Response::Done
    );
    assert_eq!(status(core).await, VaultStatus::Unlocked);
}

async fn status(core: &Core) -> VaultStatus {
    match ask(core, Request::Vault {}).await {
        Response::Vault { status, .. } => status,
        other => panic!("nothing about the vault: {other:?}"),
    }
}

async fn locking(core: &Core) -> VaultLocking {
    match ask(core, Request::VaultLocking {}).await {
        Response::VaultLocking { locking } => locking,
        other => panic!("nothing about the lock: {other:?}"),
    }
}

/// Waits, bounded, until the core says it hears logind (or not).
async fn until_watched(core: &Core, watched: bool) {
    let waited = timeout(PATIENCE, async {
        while locking(core).await.screen_lock_watched != watched {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        waited.is_ok(),
        "the core does not say screen_lock_watched: {watched}"
    );
}

/// The next lock the window is told of, within the patience.
async fn told(locks: &mut mpsc::UnboundedReceiver<VaultLockReason>) -> VaultLockReason {
    timeout(PATIENCE, locks.recv())
        .await
        .expect("the window is told of a lock in time")
        .expect("the core runs")
}

/// The tools of the entries the user's side caused in the log of hooks.
fn logged(places: &Places) -> Vec<String> {
    let log = AuditLog::open(&places.audit.join("hooks")).unwrap();
    log.recent(100)
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.role == "user")
        .map(|entry| entry.tool)
        .collect()
}

/// Waits, bounded, until the log of hooks holds this entry: it is written
/// beside the core.
async fn until_logged(places: &Places, tool: &str) {
    let waited = timeout(PATIENCE, async {
        while !logged(places).iter().any(|logged| logged == tool) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "{tool} is not in the log of hooks");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_screen_lock_that_logind_says_locks_the_open_vault() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, asked) = logind(&bus).await;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    // The session of this very process was asked for.
    assert_eq!(*asked.lock().unwrap(), vec![std::process::id()]);
    let watching = locking(&core).await;
    assert!(watching.screen_lock_watched && watching.suspend_watched);

    emit_lock(&logind).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    until_logged(&places, "vault_locked_screen").await;
    // Still listening after a lock.
    assert!(locking(&core).await.screen_lock_watched);
    drop(core);
}

/// Fails if the hint of the own session is not heard (`locked_hint` in
/// `src/screen_lock.rs` never true, or the subscription to
/// `PropertiesChanged` taken out of `subscribe`).
///
/// That the hint locks only when it becomes true is proven by order in
/// [`a_locked_hint_that_becomes_false_locks_nothing`]: here, where the
/// watcher hears its own session alone, nothing shows that it has taken
/// the first signal, and a lock from it could not be told from the lock of
/// the second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_locked_hint_of_the_session_locks_the_vault_and_only_when_it_becomes_true() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, _asked) = logind(&bus).await;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;

    // The screen was unlocked, then locked: both signals come to the
    // watcher in this order.
    emit_locked_hint(&logind, false).await;
    emit_locked_hint(&logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

/// The screen was unlocked: `LockedHint` became false, and nothing locks.
///
/// Fails if a hint that became false counts as a lock (`locked_hint` in
/// `src/screen_lock.rs`: `Some(Variant::Bool(true))` replaced by
/// `Some(Variant::Bool(_))`): the first lock the window is told of is then
/// the one of the screen, before the one of the sleep.
///
/// The order: the false hint of this user's session, then a true hint of
/// another user's session in the same stream of signals. For that one the
/// watcher asks logind for the sessions, which the stand-in counts; by
/// then the false hint is behind it. Only then logind announces a sleep.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_hint_that_becomes_false_locks_nothing() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let served = logind_serving(&bus, false).await;
    let logind = &served.connection;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    let before = served.listed.load(Ordering::SeqCst);

    emit_locked_hint_at(logind, SESSION_PATH, false).await;
    emit_locked_hint_at(logind, OTHER_PATH, true).await;
    until_listed(&served.listed, before + 1).await;
    emit_prepare_for_sleep(logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

/// Fails if the waking locks as well (`Heard::Sleep(false)` in `listen` of
/// `src/screen_lock.rs` handing the core `Seen::Sleeping`, or
/// `going_to_sleep` true for both): the first lock after the waking is
/// then a suspend and not the screen lock that logind says behind it, or
/// the watcher never asks for the delay of the next sleep.
///
/// The order: a sleep first (it locks, and Mimir gives its delay back),
/// the vault is opened again, then the waking. For a waking the watcher
/// asks logind for a new delay, which the stand-in counts: the waking is
/// taken. Only then logind locks the screen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logind_announcing_a_sleep_locks_the_vault_as_a_suspend_and_waking_does_not() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, _asked, delays) = logind_with(&bus, true).await;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    until_delays(&delays, 1).await;

    emit_prepare_for_sleep(&logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    until_logged(&places, "vault_locked_suspend").await;

    // `PrepareForSleep(false)` is the waking: nothing to lock.
    unlock(&core).await;
    emit_prepare_for_sleep(&logind, false).await;
    until_delays(&delays, 2).await;
    emit_lock(&logind).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

/// Fails if a sleep that somebody else announces is heard (`signal` in
/// `src/screen_lock.rs` without `.sender(LOGIND)`): the first lock after
/// it is then a suspend, and not the screen lock that logind says behind
/// it.
///
/// The order: one sleep of logind's own first, so that Mimir holds no
/// delay and asks for one at the next waking. Then the other program says
/// a lock and a sleep, and the bus has passed both on before logind says
/// anything more (`passed_on`). Then logind says the waking, behind the
/// other's sleep in the same stream; the stand-in sees the watcher ask for
/// the new delay, so the other's sleep is behind it. Only then logind
/// locks the screen.
///
/// The other's lock signal is said here too, but a lock from it could not
/// be told from the one of logind that follows it; that it is not heard is
/// proven in
/// [`a_lock_signal_from_anyone_but_logind_is_not_heard_among_all_sessions`].
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lock_signal_from_anyone_but_logind_is_not_heard() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, _asked, delays) = logind_with(&bus, true).await;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    until_delays(&delays, 1).await;
    emit_prepare_for_sleep(&logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);
    unlock(&core).await;

    // Another program on the bus says the same, under its own name.
    let other = zbus::connection::Builder::address(bus.address.as_str())
        .build()
        .await
        .unwrap();
    emit_lock(&other).await;
    emit_prepare_for_sleep(&other, true).await;
    passed_on(&other).await;
    emit_prepare_for_sleep(&logind, false).await;
    until_delays(&delays, 2).await;
    emit_lock(&logind).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

/// Fails if a lock signal that somebody else sends is heard (`signal` in
/// `src/screen_lock.rs` without `.sender(LOGIND)`): the watcher then takes
/// it for a session of this user, and the first lock the window is told of
/// is the one of the screen, before the one of the sleep.
///
/// The order: the other program says the lock of this user's session, and
/// the bus has passed it on (`passed_on`). Then logind says the lock of
/// another user's session, behind it in the same stream. For a lock the
/// watcher asks logind for the sessions, which the stand-in counts: by
/// then the other program's signal is behind it. Only then logind
/// announces a sleep.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lock_signal_from_anyone_but_logind_is_not_heard_among_all_sessions() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let served = logind_serving(&bus, false).await;
    let logind = &served.connection;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    let before = served.listed.load(Ordering::SeqCst);

    let other = zbus::connection::Builder::address(bus.address.as_str())
        .build()
        .await
        .unwrap();
    emit_lock(&other).await;
    passed_on(&other).await;
    emit_lock_at(logind, OTHER_PATH).await;
    until_listed(&served.listed, before + 1).await;
    emit_prepare_for_sleep(logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn when_the_bus_goes_the_core_says_it_no_longer_hears_a_screen_lock_and_works_on() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (_logind, _asked) = logind(&bus).await;
    let places = places();
    let (core, _locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;

    drop(bus);
    until_watched(&core, false).await;
    // The rest goes on: the vault is open, its time without use runs, and
    // it locks on request.
    let after = locking(&core).await;
    assert!(after.locks_in_seconds.is_some(), "{after:?}");
    assert_eq!(status(&core).await, VaultStatus::Unlocked);
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_bus_or_with_a_dead_one_nothing_is_heard_and_everything_else_works() {
    let dead = tempfile::tempdir().unwrap();
    let nowhere = format!("unix:path={}", dead.path().join("no-bus").display());
    for bus in [None, Some(ScreenLockBus::Address(nowhere))] {
        let places = places();
        let (core, mut locks) = start(&places, bus.clone());
        set_up(&core).await;
        // Given time to try, it still hears nothing and says so.
        tokio::time::sleep(NOT_IN).await;
        let open = locking(&core).await;
        assert!(!open.screen_lock_watched, "{bus:?}");
        // Why: a core started without a bus says that it does not listen
        // at all (a run a test drives); one whose bus is dead tried.
        assert_eq!(open.screen_lock_not_asked, bus.is_none(), "{bus:?}");
        // The suspend is still noticed by the clocks, and the time without
        // use runs.
        assert!(open.suspend_watched, "{bus:?}");
        assert!(open.locks_in_seconds.is_some(), "{bus:?}");
        assert_eq!(status(&core).await, VaultStatus::Unlocked);
        assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
        assert_eq!(told(&mut locks).await, VaultLockReason::Asked);
        assert_eq!(status(&core).await, VaultStatus::Locked);
        // Opened again with the master password.
        let master = SecretText::new(MASTER.to_owned());
        assert_eq!(
            ask(&core, Request::UnlockVault { master }).await,
            Response::Done
        );
        assert_eq!(status(&core).await, VaultStatus::Unlocked);
        drop(core);
    }
}

// Finding L5 of the third review.

/// A process in no session of its own hears the screen locks of every
/// session of its user, and of nobody else's. Before, it asked logind for
/// the session "auto", which may not be the one the user looks at; the
/// stand-in does not know "auto", and nothing was heard.
///
/// Fails if the lock of another user's session locks this user's vault
/// (`is_heard` in `src/screen_lock.rs` true for every path): the first
/// lock the window is told of is then the one of the screen, before the
/// one of the sleep.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_session_of_its_own_the_locks_of_every_session_of_the_user_are_heard() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let served = logind_serving(&bus, false).await;
    let logind = &served.connection;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    let before = served.listed.load(Ordering::SeqCst);

    // Another user locks their screen: not this user's. The watcher asks
    // logind whose session it is, which shows that it has taken the
    // signal; the sleep that logind announces then is the first thing
    // that locks.
    emit_lock_at(logind, OTHER_PATH).await;
    until_listed(&served.listed, before + 1).await;
    emit_prepare_for_sleep(logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);

    unlock(&core).await;
    emit_lock_at(logind, SESSION_PATH).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

/// logind waits for Mimir before a sleep: Mimir holds a delay and lets go
/// of it only once the vault is locked, and takes a new one when the
/// machine wakes. Before, it held none, and the machine could sleep with
/// the vault open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_machine_sleeps_only_after_the_vault_is_locked() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, _asked, delays) = logind_with(&bus, true).await;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    let first = timeout(PATIENCE, async {
        loop {
            if let Some(kept) = delays.lock().unwrap().first() {
                break kept.try_clone().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Mimir asks logind for a delay of the sleep");
    let held = tokio::task::spawn_blocking({
        let first = first.try_clone().unwrap();
        move || still_held(&first)
    })
    .await
    .unwrap();
    assert!(held, "the delay is let go before any sleep");

    emit_prepare_for_sleep(&logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);
    let let_go = timeout(PATIENCE, async {
        loop {
            let first = first.try_clone().unwrap();
            if !tokio::task::spawn_blocking(move || still_held(&first))
                .await
                .unwrap()
            {
                break;
            }
        }
    })
    .await;
    assert!(let_go.is_ok(), "the delay is held on after the lock");
    assert_eq!(status(&core).await, VaultStatus::Locked);

    // Woken: a new delay for the next sleep.
    emit_prepare_for_sleep(&logind, false).await;
    let again = timeout(PATIENCE, async {
        while delays.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(again.is_ok(), "no delay for the next sleep");
    drop(core);
}
