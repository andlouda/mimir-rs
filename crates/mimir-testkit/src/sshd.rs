//! The throwaway SSH server of the tests: the system's `sshd`, run as this
//! user on 127.0.0.1, on a port that is held for it, and counted as
//! started only when it has shown its own host key.
//!
//! There were seven copies of this (finding TQ-6). Each took a port that
//! was bound and let go again, and each called the server started as soon
//! as anything accepted a connection on that port, within five seconds.
//! Under load the first let two tests meet on one port, the second made
//! the test talk to the server of the other, and the third made a slow
//! machine a failure.
//!
//! Here:
//! - the port is a [`crate::ports::Lease`], held as long as the server
//!   lives;
//! - the server is started when `ssh-keyscan` reads from that port the
//!   host key this server was given, and its process is still there. A
//!   foreign listener on the port shows another key, and this `sshd` then
//!   ends with "Address already in use": that is seen, and the next port
//!   is taken;
//! - the wait is bounded by [`PATIENCE`], which is long, because it is
//!   only ever reached by a server that does not come at all.
//!
//! The files of a server (keys, home, what the configuration says) stay
//! the business of the test: they differ between the test programs.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::ports::{self, Lease};

/// How long a server may take to show its key. Never waited out by a
/// server that starts: a loaded machine only needs more of it.
pub const PATIENCE: Duration = Duration::from_secs(120);

/// After this long the group of a server ends by itself, in case the test
/// run was cut off and nothing dropped it. Half an hour: a single slow
/// test on a loaded machine reached the ten minutes this once was.
const GROUP_ENDS_AFTER_SECONDS: u32 = 1800;

/// How often another port is tried when a program that is no test had
/// taken the one that was leased.
const PORTS_TRIED: usize = 20;

/// What a server is started with.
#[derive(Debug, Clone, Copy)]
pub struct Start<'a> {
    /// The lines of `sshd_config` without `Port` and `ListenAddress`:
    /// those two are written in front of them here.
    pub config: &'a str,
    /// Where the configuration is written.
    pub config_file: &'a Path,
    /// Where the server writes its log (`-e`).
    pub log: &'a Path,
    /// The public half of the `HostKey` the configuration names: what the
    /// server must show before it counts as started.
    pub host_key: &'a Path,
}

/// A running server. Dropped, it is ended with everything in its process
/// group, and its port is free again.
#[derive(Debug)]
pub struct Daemon {
    /// The server, which is also the first of a process group of its own.
    child: Child,
    lease: Lease,
    /// Where the tmux servers of its sessions have their sockets.
    tmux: PathBuf,
    ended: bool,
}

/// Whether this machine has what [`start`] needs; every missing program
/// is said as a skip (`crate::skip`), and the test returns.
///
/// # Panics
///
/// Where a skip is a failure (`MIMIR_REQUIRE_ALL=1`).
#[track_caller]
pub fn installed() -> bool {
    crate::programs::need_all(&["sshd", "ssh-keygen", "ssh-keyscan"])
}

/// Starts a server and returns when it has shown its host key.
///
/// # Panics
///
/// When `sshd` is not installed (ask [`installed`] first), when the
/// server ends for another reason than a taken port, or when it does not
/// show its key within [`PATIENCE`]; with the log of the server.
pub fn start(start: &Start<'_>) -> Daemon {
    let sshd = crate::programs::find("sshd").expect("sshd is installed: ask `installed` first");
    let (kind, key) = public_key(start.host_key);
    let tmux = tmux_directory(start.config);
    for _ in 0..PORTS_TRIED {
        let lease = ports::lease();
        let port = lease.port();
        std::fs::write(
            start.config_file,
            format!("Port {port}\nListenAddress 127.0.0.1\n{}", start.config),
        )
        .expect("the configuration of the server is written");
        let log = std::fs::File::create(start.log).expect("the log of the server is made");
        // A group of its own, with something in it that ends the group in
        // case the test run is cut off.
        let child = Command::new("/bin/sh")
            .arg("-c")
            .arg(format!(
                "(sleep {GROUP_ENDS_AFTER_SECONDS}; kill -TERM 0) >/dev/null 2>&1 & \
                 exec \"$1\" -D -e -f \"$0\""
            ))
            .arg(start.config_file)
            .arg(&sshd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .process_group(0)
            .spawn()
            .expect("sshd starts");
        let mut daemon = Daemon {
            child,
            lease,
            tmux: tmux.clone(),
            ended: false,
        };
        match daemon.shows(port, &kind, &key, start.log, PATIENCE) {
            Came::Shown => return daemon,
            // Dropped here: the next port is tried.
            Came::PortTaken => {}
            Came::Never => panic!(
                "sshd does not show its key on port {port} within {PATIENCE:?}: {}",
                std::fs::read_to_string(start.log).unwrap_or_default()
            ),
        }
    }
    panic!("{PORTS_TRIED} ports in a row were taken by a program that is no test");
}

impl Daemon {
    /// The port the server listens on, on 127.0.0.1.
    pub fn port(&self) -> u16 {
        self.lease.port()
    }

    /// The process of the server, which is also the number of its process
    /// group.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Ends the server and everything in its group, and waits for it; then
    /// what its sessions left running in tmux, which outlives them. In this
    /// order: a login still on its way would start tmux anew.
    /// The port stays this server's until it is dropped. A second call
    /// does nothing.
    pub fn end(&mut self) {
        if self.ended {
            return;
        }
        self.ended = true;
        let _ = Command::new("kill")
            .args(["-TERM", "--", &format!("-{}", self.child.id())])
            .stderr(Stdio::null())
            .status();
        let _ = self.child.wait();
        crate::tmux::end_all_in(&self.tmux);
    }

    /// Waits until the server shows this key on this port, for at most
    /// `patience`.
    fn shows(&mut self, port: u16, kind: &str, key: &str, log: &Path, patience: Duration) -> Came {
        let deadline = Instant::now() + patience;
        loop {
            if let Some(status) = self.child.try_wait().expect("the server can be asked") {
                let said = std::fs::read_to_string(log).unwrap_or_default();
                assert!(
                    said.contains("Address already in use"),
                    "sshd ended ({status}): {said}"
                );
                return Came::PortTaken;
            }
            // The key that is shown on the port is this server's, and this
            // server is still there: it is the one that listens. Another
            // key is another server; then this one could not take the port
            // and ends, which the next round sees.
            if shown_key(port, kind).as_deref() == Some(key)
                && self
                    .child
                    .try_wait()
                    .expect("the server can be asked")
                    .is_none()
            {
                return Came::Shown;
            }
            if Instant::now() >= deadline {
                return Came::Never;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// How the wait for a server ended.
#[derive(Debug, PartialEq, Eq)]
enum Came {
    /// It shows its key and runs.
    Shown,
    /// It ended because something else has the port.
    PortTaken,
    /// Neither, for as long as was waited.
    Never,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.end();
    }
}

/// The directory the configuration gives the sessions as `TMUX_TMPDIR`.
///
/// # Panics
///
/// When it gives none: tmux in a session would be that of the user who runs
/// the test.
fn tmux_directory(config: &str) -> PathBuf {
    config
        .split_whitespace()
        .find_map(|word| word.strip_prefix("TMUX_TMPDIR="))
        .map(PathBuf::from)
        .expect("the configuration of a test server sets TMUX_TMPDIR (`SetEnv`)")
}

/// The kind and the key of a public key file (`ssh-ed25519 AAAA… comment`).
fn public_key(file: &Path) -> (String, String) {
    let text = std::fs::read_to_string(file).expect("the public half of the host key");
    let mut words = text.split_whitespace();
    let kind = words.next().expect("the kind of the host key").to_owned();
    let key = words.next().expect("the host key").to_owned();
    (kind, key)
}

/// The host key of this kind that whatever listens on the port shows;
/// `None` when nothing answers as an SSH server (yet).
fn shown_key(port: u16, kind: &str) -> Option<String> {
    // What `ssh-keyscan -t` calls the kinds.
    let asked = match kind {
        "ssh-ed25519" => "ed25519",
        "ssh-rsa" => "rsa",
        kind if kind.starts_with("ecdsa-") => "ecdsa",
        other => panic!("a host key of a kind this helper does not ask for: {other}"),
    };
    // It reads no configuration, no known hosts and no agent: only the
    // port.
    let output = Command::new("ssh-keyscan")
        .args(["-T", "5", "-t", asked, "-p", &port.to_string(), "127.0.0.1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .expect("ssh-keyscan runs");
    let said = String::from_utf8_lossy(&output.stdout);
    said.lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| {
            let mut words = line.split_whitespace();
            let (_host, shown_kind, key) = (words.next()?, words.next()?, words.next()?);
            (shown_kind == kind).then(|| key.to_owned())
        })
}

/// The name of the user the tests run as, as `sshd` knows it.
pub fn user() -> String {
    let output = Command::new("id").arg("-un").output().expect("id runs");
    String::from_utf8(output.stdout)
        .expect("a name")
        .trim()
        .to_owned()
}

/// Makes an Ed25519 key without a passphrase at `file` (and `file.pub`).
pub fn make_key(file: &Path, comment: &str) {
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", comment, "-f"])
        .arg(file)
        .stdin(Stdio::null())
        .status()
        .expect("ssh-keygen runs");
    assert!(
        made.success(),
        "ssh-keygen made no key at {}",
        file.display()
    );
}

/// The line of a file of known hosts for a server on this port of
/// 127.0.0.1 with this public key file.
pub fn known_host_line(port: u16, host_key: &Path) -> String {
    let (kind, key) = public_key(host_key);
    format!("[127.0.0.1]:{port} {kind} {key}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that was started shows the key it was given, on a port of
    /// the leased range, and is gone with its `Daemon`.
    ///
    /// Fails if `start` returns before the server answers (`shows` giving
    /// `Came::Shown` at once), and if `end` does not end the server: the
    /// port then still shows a key afterwards. Fails as well if `end` leaves
    /// what the sessions started in tmux.
    #[test]
    fn a_started_server_shows_its_own_key_and_ends_with_its_handle() {
        if !installed() {
            return;
        }
        let place = tempfile::tempdir().expect("a temporary directory");
        let at = |name: &str| place.path().join(name);
        make_key(&at("host_key"), "test-host");
        let d = place.path().display();
        let config = format!(
            "HostKey {d}/host_key\nPidFile none\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\n\
             SetEnv TMUX_TMPDIR={d}/tmux\n"
        );
        let daemon = start(&Start {
            config: &config,
            config_file: &at("sshd_config"),
            log: &at("sshd.log"),
            host_key: &at("host_key.pub"),
        });
        let port = daemon.port();
        assert!((28_000..32_000).contains(&port), "{port}");
        let (kind, key) = public_key(&at("host_key.pub"));
        assert_eq!(shown_key(port, &kind), Some(key.clone()));
        assert_eq!(
            known_host_line(port, &at("host_key.pub")),
            format!("[127.0.0.1]:{port} {kind} {key}\n")
        );

        // Ended, with the port still held: no other test can start a
        // server there before the look (finding TH-14 of the review).
        let mut daemon = daemon;
        // What a session left running, as tmux does: in no group of the
        // server's, known by its environment alone.
        let mut left = Command::new("sleep")
            .arg("60")
            .env("TMUX_TMPDIR", at("tmux"))
            .process_group(0)
            .spawn()
            .expect("sleep starts");
        daemon.end();
        assert_eq!(shown_key(port, &kind), None);
        let status = left.wait().expect("it can be asked");
        assert!(
            !status.success(),
            "it was ended, and did not come to its end"
        );
        drop(daemon);
    }

    /// A server that answers on the port with another key is not this
    /// one: "something listens there" is not "started" (finding TQ-6, the
    /// test that met the server of another test).
    ///
    /// Fails if `shows` counts any answer (the comparison with `key` taken
    /// out, or replaced by `is_some()`): the stand-in below, which lives
    /// and never listens, is then taken for the server that shows the key
    /// of the other one. The last line is the control: with the key that
    /// is really shown the same wait says `Shown`.
    #[test]
    fn a_foreign_server_on_the_port_is_not_taken_for_this_one() {
        if !installed() {
            return;
        }
        let place = tempfile::tempdir().expect("a temporary directory");
        let at = |name: &str| place.path().join(name);
        make_key(&at("host_key"), "test-host");
        make_key(&at("other_key"), "another-host");
        let d = place.path().display();
        let config = format!(
            "HostKey {d}/host_key\nPidFile none\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\n\
             SetEnv TMUX_TMPDIR={d}/tmux\n"
        );
        let foreign = start(&Start {
            config: &config,
            config_file: &at("sshd_config"),
            log: &at("sshd.log"),
            host_key: &at("host_key.pub"),
        });
        let (kind, shown) = public_key(&at("host_key.pub"));
        let (_, expected) = public_key(&at("other_key.pub"));

        // "This" server: a process that lives and listens nowhere.
        let child = Command::new("sleep")
            .arg("300")
            .stdin(Stdio::null())
            .process_group(0)
            .spawn()
            .expect("sleep starts");
        let mut this = Daemon {
            child,
            lease: ports::lease(),
            tmux: at("tmux"),
            ended: false,
        };
        let waited = Duration::from_secs(1);
        let log = at("no.log");
        assert_eq!(
            this.shows(foreign.port(), &kind, &expected, &log, waited),
            Came::Never
        );
        assert_eq!(
            this.shows(foreign.port(), &kind, &shown, &log, waited),
            Came::Shown
        );
    }
}
