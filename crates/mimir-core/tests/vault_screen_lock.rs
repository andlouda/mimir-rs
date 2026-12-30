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

#[path = "vault_screen_lock/believed.rs"]
mod believed;
#[path = "vault_screen_lock/heard.rs"]
mod heard;
#[path = "vault_screen_lock/not_heard.rs"]
mod not_heard;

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
    start_with(places, bus, None)
}

/// The same, listening to the screen saver of a desktop on `saver` as well.
fn start_with(
    places: &Places,
    bus: Option<ScreenLockBus>,
    saver: Option<ScreenLockBus>,
) -> (Core, mpsc::UnboundedReceiver<VaultLockReason>) {
    let hooks = HookListener::bind(&places.socket, &places.audit).expect("the socket is bound");
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(places.data.clone()),
        vault: Some(places.vault.clone()),
        hooks: Some(hooks),
        screen_lock_bus: bus,
        screen_saver_bus: saver,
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
