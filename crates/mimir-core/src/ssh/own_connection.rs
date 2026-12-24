//! The shared connections this run made, and the proof that it did
//! (`docs/SPEC.md`, "Eine geteilte Verbindung wird nur benutzt, wenn dieser
//! Lauf sie gemacht hat"; finding R11 of the seventh review).
//!
//! A shared connection (OpenSSH's ControlMaster) is used without a
//! question. All that leads to it is the path of a socket, which stands on
//! the command line of every `ssh` that uses it. Whoever reads it there can
//! put a master of their own in its place, to a host of their own.
//!
//! So a path is never enough here:
//!
//! - **Who made it.** While the `ssh` of a login runs ([`watched`]), the
//!   socket at the path of that login is opened as a file (`O_PATH`: the
//!   file itself, whatever happens to its name) and connected to. The kernel
//!   says which process began to listen on it (`SO_PEERCRED`): it has to be
//!   the `ssh` Mimir started. The master that goes into the background is a
//!   copy of that `ssh` and answers on the socket it opened.
//! - **Made for this login.** A number is not a process: the kernel goes on
//!   naming the number of whoever began to listen after that process is
//!   gone, and numbers come round again. A socket made long before, by a
//!   process that had the number the `ssh` of the login has now, can be
//!   linked to the path of the login (`link(2)`) once that path is known
//!   (review of the patch, S1). So the name the listener was *bound* with
//!   counts too ([`bound_for`]): OpenSSH binds at the path of the login, a
//!   dot and 16 random letters and digits, and links that to the path. A
//!   socket keeps the name it was bound with and cannot be bound again, and
//!   the path of a login has an end nobody knew before its `ssh` ran: what
//!   was made earlier cannot have that name.
//! - **The same one, every time.** No call is given the path of the socket.
//!   It gets a path that leads to the file that was opened then
//!   ([`OwnConnection::way`]): `/proc/<holder>/fd/1`, where the holder is a
//!   small process that does nothing but keep that file open. Another
//!   socket put at the old path is another file and is never reached, also
//!   not if it is exchanged between a check and the use of it. Mimir cannot
//!   be the holder itself: no process may look into it (`crate::harden`),
//!   and `ssh` closes every file it is started with but the first three.
//! - **Nothing else counts.** Without such a connection the way is
//!   [`NO_CONNECTION`], over which `ssh` reaches nothing.
//!
//! What it does not stop: a process of the same user that may attach to
//! others (`ptrace`) can take over the holder, or the master itself.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rustix::fs::{Mode, OFlags};
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

use crate::pty::{Exit, PtyEvent};

/// The `ControlPath` of a call for which there is no connection of this
/// run: `ssh` shares none then, and a request to a master fails at once.
pub(super) const NO_CONNECTION: &str = "none";

/// How often the path of a login is looked at while its `ssh` runs: often
/// enough to see the socket while the `ssh` that opened it is still there.
const LOOK_EVERY: Duration = Duration::from_millis(50);

/// How many random characters OpenSSH puts behind the path of a socket and
/// a dot for the name it binds its listener with, before it links that to
/// the path (`mux.c`, `muxserver_listen`: letters and digits). Seen with
/// OpenSSH 9.2; a version that names it otherwise proves nothing here, and
/// its logins end as not provable.
const BOUND_END: usize = 16;

/// Whether a listener bound with the name `bound` is one OpenSSH makes for a
/// login whose socket is to stand at `path`: exactly the path, a dot and
/// [`BOUND_END`] letters or digits.
fn bound_for(path: &Path, bound: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let (path, bound) = (path.as_os_str().as_bytes(), bound.as_os_str().as_bytes());
    bound
        .strip_prefix(path)
        .and_then(|rest| rest.strip_prefix(b"."))
        .is_some_and(|end| end.len() == BOUND_END && end.iter().all(u8::is_ascii_alphanumeric))
}

/// How a login ends whose connection is not Mimir's: as `ssh` ends when it
/// failed itself.
const NOT_OURS: Exit = Exit::Code(super::SSH_FAILED);

/// What the holder runs: it waits for the end of its input, which comes
/// with the end of Mimir at the latest. Its output is the socket file. A
/// signal meant for Mimir (Ctrl+C in the terminal it was started from) does
/// not end it before the connections were told to end.
const HOLD_SOCKET: &str = r#"trap "" HUP INT TERM; read -r rest"#;

/// The process that keeps the file of a socket open for the `ssh` of this
/// run. It ends when this is dropped.
struct Holder(Child);

impl Holder {
    fn start(socket: &File) -> io::Result<Self> {
        let mut command = std::process::Command::new("/bin/sh");
        command
            .args(["-c", HOLD_SOCKET, "mimir-connection"])
            .stdin(Stdio::piped())
            .stdout(Stdio::from(socket.try_clone()?))
            .stderr(Stdio::null())
            .env_clear()
            .current_dir("/")
            .process_group(0);
        crate::spawn::start_blocking(&mut command).map(Self)
    }

    /// Whether it still runs. Its number is given to nobody else before it
    /// was asked here: it is a child that nobody else waits for.
    fn runs(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A shared connection whose socket was opened by an `ssh` of this run.
pub(super) struct OwnConnection {
    /// Where the socket was when it was proved. Never handed to an `ssh`.
    path: PathBuf,
    /// The socket as a file, kept open: as long as it is, no other file has
    /// its number.
    socket: File,
    device: u64,
    inode: u64,
    holder: Mutex<Option<Holder>>,
}

impl OwnConnection {
    /// The value of `ControlPath` that leads to the master of this
    /// connection and to no other.
    pub(super) fn way(&self) -> String {
        let mut holder = lock(&self.holder);
        if holder.as_mut().is_some_and(|holder| !holder.runs()) {
            *holder = None;
        }
        if holder.is_none() {
            *holder = Holder::start(&self.socket).ok();
        }
        holder.as_ref().map_or_else(
            || NO_CONNECTION.to_owned(),
            |holder| format!("/proc/{}/fd/1", holder.0.id()),
        )
    }

    /// Whether the socket still stands where the master made it. The master
    /// takes it away when it ends, so this says without touching the
    /// connection whether it seems to stand.
    pub(super) fn at_its_path(&self) -> bool {
        std::fs::symlink_metadata(&self.path)
            .is_ok_and(|found| found.dev() == self.device && found.ino() == self.inode)
    }
}

/// The connections of this run: by the name of the way
/// (`SshHost::connection_name`) and the number of the connection. For the
/// whole process, because a profile that is changed and changed back finds
/// its connection again with another host value.
static OWN: LazyLock<Mutex<HashMap<(String, usize), Arc<OwnConnection>>>> =
    LazyLock::new(Mutex::default);

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The connection of this way with this number, if this run made one.
pub(super) fn of(name: &str, carrier: usize) -> Option<Arc<OwnConnection>> {
    lock(&OWN).get(&(name.to_owned(), carrier)).cloned()
}

/// Keeps a connection that was proved. One that stood there before has
/// ended, or nobody would have logged in: what it left behind goes.
fn keep(name: &str, carrier: usize, made: OwnConnection) {
    let before = lock(&OWN).insert((name.to_owned(), carrier), Arc::new(made));
    if let Some(before) = before.filter(|before| before.at_its_path()) {
        let _ = std::fs::remove_file(&before.path);
    }
}

/// This connection has ended: nobody finds it any more. Another one that
/// was made in its place meanwhile stays.
pub(super) fn forget(name: &str, carrier: usize, ended: &Arc<OwnConnection>) {
    let gone = {
        let mut own = lock(&OWN);
        let key = (name.to_owned(), carrier);
        if own.get(&key).is_some_and(|known| Arc::ptr_eq(known, ended)) {
            own.remove(&key)
        } else {
            None
        }
    };
    // Its holder ends outside the lock.
    drop(gone);
}

/// What stands at the path of a login.
enum Found {
    Nothing,
    Own(OwnConnection),
    /// Something this `ssh` did not make, or nothing that can be proved.
    Foreign,
}

/// Looks at the path of the login of `maker`.
async fn look(path: &Path, maker: Option<u32>) -> Found {
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let socket = match rustix::fs::open(path, flags, Mode::empty()) {
        Ok(socket) => File::from(socket),
        Err(failure) if failure == rustix::io::Errno::NOENT => return Found::Nothing,
        Err(_) => return Found::Foreign,
    };
    let Ok(seen) = socket.metadata() else {
        return Found::Foreign;
    };
    if !seen.file_type().is_socket() {
        return Found::Foreign;
    }
    // Connected through the file that was opened, not through its name.
    let opened = format!("/proc/self/fd/{}", socket.as_raw_fd());
    let Ok(master) = tokio::net::UnixStream::connect(opened).await else {
        return Found::Foreign;
    };
    let me = rustix::process::getuid().as_raw();
    let ours = master.peer_cred().is_ok_and(|peer| {
        peer.uid() == me
            && maker.is_some()
            && peer.pid().and_then(|pid| u32::try_from(pid).ok()) == maker
    });
    if !ours {
        return Found::Foreign;
    }
    // The name the listener was bound with, as the kernel says it for the
    // socket that was reached: not the name it was reached by.
    let made_for_this_login = master
        .peer_addr()
        .ok()
        .and_then(|bound| bound.as_pathname().map(|bound| bound_for(path, bound)))
        .unwrap_or(false);
    if !made_for_this_login {
        return Found::Foreign;
    }
    Found::Own(OwnConnection {
        path: path.to_owned(),
        device: seen.dev(),
        inode: seen.ino(),
        socket,
        holder: Mutex::new(None),
    })
}

/// A login that is to make a connection.
pub(super) struct Login {
    /// The name of the way and the number of the connection.
    pub(super) name: String,
    pub(super) carrier: usize,
    /// The path its `ssh` was given for the socket.
    pub(super) path: PathBuf,
    /// The number of its `ssh`; without one nothing can be proved.
    pub(super) ssh: Option<u32>,
    /// Set where something else than the socket of this `ssh` was found.
    pub(super) foreign: Arc<AtomicBool>,
}

/// What a look at a login found.
#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Nothing,
    Own,
    Foreign,
}

impl Login {
    /// Looks once, and keeps the connection if it is this login's.
    async fn look(&self) -> Seen {
        match look(&self.path, self.ssh).await {
            Found::Nothing => Seen::Nothing,
            Found::Own(made) => {
                keep(&self.name, self.carrier, made);
                Seen::Own
            }
            Found::Foreign => {
                self.foreign.store(true, Ordering::SeqCst);
                Seen::Foreign
            }
        }
    }
}

/// Hands on what the terminal of a login reports, and keeps its connection
/// as soon as its socket stands and is proved to be its own.
///
/// Something else at that path ends the login as failed. `ssh` would go on
/// without a socket and stay in the foreground for good, logged in for
/// nobody. Letting go of its events closes its terminal, and with that it
/// ends (`crate::pty::Pty`).
pub(super) fn watched(
    mut events: mpsc::Receiver<PtyEvent>,
    login: Login,
) -> mpsc::Receiver<PtyEvent> {
    let (forward, forwarded) = mpsc::channel(64);
    tokio::spawn(async move {
        let mut clock = tokio::time::interval(LOOK_EVERY);
        clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut proved = false;
        loop {
            let event = tokio::select! {
                event = events.recv() => event,
                _ = clock.tick(), if !proved => match login.look().await {
                    Seen::Nothing => continue,
                    Seen::Own => {
                        proved = true;
                        continue;
                    }
                    Seen::Foreign => Some(PtyEvent::Exited(NOT_OURS)),
                },
            };
            let Some(mut event) = event else {
                break;
            };
            // The connection stands, says the end of this `ssh`. If nobody
            // has seen its socket yet, now is the time.
            if !proved
                && event == PtyEvent::Exited(Exit::Code(0))
                && login.look().await == Seen::Foreign
            {
                event = PtyEvent::Exited(NOT_OURS);
            }
            let ended = matches!(event, PtyEvent::Exited(_));
            if forward.send(event).await.is_err() || ended {
                break;
            }
        }
    });
    forwarded
}

#[cfg(test)]
#[path = "own_connection_tests.rs"]
mod tests;
