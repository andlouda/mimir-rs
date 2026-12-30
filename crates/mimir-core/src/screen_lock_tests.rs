//! A session that is locked already when the watcher subscribes. What the watch
//! over the vault makes of it is in the tests of `crate::vault_watch`; what is
//! heard later is in `tests/vault_screen_lock.rs`.
//!
//! Never the real system bus: each test starts a private `dbus-daemon` with a
//! stand-in for logind, as there.

use std::process::Stdio;

use tokio::io::AsyncBufReadExt;

use super::*;

const SESSION_PATH: &str = "/org/freedesktop/login1/session/_31";

struct Manager {
    in_session: bool,
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Manager {
    #[zbus(name = "GetSessionByPID")]
    fn get_session_by_pid(&self, _pid: u32) -> zbus::fdo::Result<OwnedObjectPath> {
        let none = || zbus::fdo::Error::Failed("no session".to_owned());
        if !self.in_session {
            return Err(none());
        }
        OwnedObjectPath::try_from(SESSION_PATH).map_err(|_| none())
    }

    fn list_sessions(&self) -> Vec<(String, u32, String, String, OwnedObjectPath)> {
        let me = rustix::process::getuid().as_raw();
        let path = OwnedObjectPath::try_from(SESSION_PATH).unwrap();
        vec![(
            "31".to_owned(),
            me,
            "me".to_owned(),
            "seat0".to_owned(),
            path,
        )]
    }
}

struct Session {
    locked: bool,
}

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        self.locked
    }
}

/// What the watcher says next, within the time it has for a subscription.
async fn next_said(seen: &mut mpsc::Receiver<Seen>) -> Seen {
    tokio::time::timeout(PATIENCE * 2, seen.recv())
        .await
        .expect("the watcher says something in time")
        .expect("the watcher runs")
}

/// Fails if `LockedHint` is not read when the subscription begins
/// (`is_locked_now`), if one that is false counts, or if it is said as a lock
/// that was heard.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_that_is_locked_already_is_found_locked() {
    let Some(program) = mimir_testkit::programs::need("dbus-daemon") else {
        return;
    };
    let place = tempfile::tempdir().unwrap();
    let mut daemon = tokio::process::Command::new(program)
        .args(["--session", "--nofork", "--print-address=1"])
        .arg(format!("--address=unix:dir={}", place.path().display()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("dbus-daemon starts");
    let mut lines = tokio::io::BufReader::new(daemon.stdout.take().unwrap()).lines();
    let address = lines.next_line().await.unwrap().expect("its address");
    let address = address.trim().to_owned();

    for (in_session, locked) in [(true, true), (false, true), (true, false)] {
        let logind = zbus::connection::Builder::address(address.as_str())
            .name(LOGIND)
            .serve_at(MANAGER_PATH, Manager { in_session })
            .serve_at(SESSION_PATH, Session { locked })
            .build()
            .await
            .expect("the stand-in for logind is on the bus");
        let bus = ScreenLockBus::Address(address.clone());
        let mut seen = start(LockSource::Logind, bus);
        assert!(matches!(next_said(&mut seen).await, Seen::Watching(true)));
        if !locked {
            // Nothing stands between the subscription and the next signal.
            logind
                .emit_signal(None::<&str>, SESSION_PATH, SESSION, "Lock", &())
                .await
                .unwrap();
        }
        let said = next_said(&mut seen).await;
        let as_it_is = match said {
            Seen::FoundLocked => locked,
            Seen::ScreenLocked => !locked,
            _ => false,
        };
        assert!(as_it_is, "in a session {in_session}, {locked}: {said:?}");
        drop(seen);
        logind.release_name(LOGIND).await.unwrap();
    }
}
