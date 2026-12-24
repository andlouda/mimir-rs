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
//! - **Not proved is not accused.** A login whose socket is not taken says
//!   which it is ([`NotOwn`]): something no `ssh` makes for it, or a socket
//!   that may be its own without proof. Both end the login; only the first
//!   says that somebody put it there.
//!
//! What it does not stop: this keeps Mimir from being led to a master of
//! somebody else's. It does not keep the master from other programs of the
//! same user: any of them can use it through its socket, whose path stood
//! on the command line of the login, or through the holder's open file. A
//! process of the same user that may attach to others (`ptrace`) can also
//! take over the holder, or the master itself.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::Ordering;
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

    /// Whether the socket has no name any more: the master unlinks it when
    /// it ends. Asked of the file that was opened, so a socket that was
    /// renamed is not taken for one that is gone.
    pub(super) fn taken_away(&self) -> bool {
        self.socket.metadata().is_ok_and(|held| held.nlink() == 0)
    }

    /// Takes the file of the socket away where a master that has ended left
    /// it: nothing else would, as no later login has this path.
    pub(super) fn take_away(&self) {
        if self.at_its_path() {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    /// Where the socket was made, for a test that asks which connection a
    /// call was about.
    #[cfg(test)]
    pub(in crate::ssh) fn made_at(&self) -> &Path {
        &self.path
    }
}

/// The connections of this run: by the name of the way
/// (`SshHost::connection_name`) and the number of the connection. For the
/// whole process, because a profile that is changed and changed back finds
/// its connection again with another host value.
static OWN: LazyLock<Mutex<Connections>> = LazyLock::new(Mutex::default);

type Connections = HashMap<(String, usize), Arc<OwnConnection>>;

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
    if let Some(before) = before {
        before.take_away();
    }
    // Whatever else has ended meanwhile goes now, and from here on by
    // itself.
    sweep();
    sweep_from_now_on();
}

/// How often the connections of this run are looked through for those whose
/// master has ended.
const SWEEP_EVERY: Duration = Duration::from_secs(30);

/// Forgets every connection whose master has taken its socket away: it has
/// ended (by itself, a while after its last user), and nothing leads to it
/// any more. Its holder ends with it, and the file of its socket is let go
/// of. Says how many went.
///
/// Not by what stands at the path: a socket that was only moved, or has
/// another in its place, still leads to its master through the file that
/// was opened, and what is asked over it still arrives
/// ([`OwnConnection::taken_away`]).
///
/// Without this a master that ended by itself left a sleeping `/bin/sh`, an
/// open file and an entry behind until the next question about exactly that
/// connection, and a profile that was edited many times one for each of its
/// names (review of the patch, S8).
pub(super) fn sweep() -> usize {
    let gone: Vec<Arc<OwnConnection>> = {
        let mut own = lock(&OWN);
        let ended: Vec<(String, usize)> = own
            .iter()
            .filter(|(_, connection)| connection.taken_away())
            .map(|(key, _)| key.clone())
            .collect();
        ended.iter().filter_map(|key| own.remove(key)).collect()
    };
    // Their holders end outside the lock.
    gone.len()
}

/// Starts the one thread of this process that sweeps now and then. A thread
/// and no task: the connections are the process's, whichever runtime made
/// them.
fn sweep_from_now_on() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let swept = std::thread::Builder::new()
            .name("mimir-ssh-sweep".to_owned())
            .spawn(|| loop {
                std::thread::sleep(SWEEP_EVERY);
                sweep();
            });
        // Without the thread the sweeps at each new connection remain.
        drop(swept);
    });
}

/// How old a socket nobody listens on has to be before it counts as left
/// behind: a login of another Mimir of this user may be between making its
/// socket and listening on it.
const LEFT_FOR: Duration = Duration::from_secs(120);

/// Takes away what masters that died left in the directory of the sockets,
/// once in this process for each directory: before its first login there.
/// Every login has a path of its own, so nothing else ever would (review of
/// the patch, S8). The directory was checked to be the user's alone
/// (`crate::ssh_keys::own_directory`).
pub(super) async fn clear_left_behind(directory: &Path) {
    static DONE: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
    if !lock(&DONE).insert(directory.to_owned()) {
        return;
    }
    clear_dead_sockets(directory, LEFT_FOR).await;
}

/// Removes the sockets of this user in the directory that are at least this
/// old, that no connection of this run has, and on which nobody listens: a
/// connection attempt is refused. A socket somebody answers on is another
/// Mimir's master, or not Mimir's business; nothing is sent to it. Says how
/// many went.
async fn clear_dead_sockets(directory: &Path, at_least: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return 0;
    };
    let me = rustix::process::getuid().as_raw();
    let known: HashSet<PathBuf> = lock(&OWN)
        .values()
        .map(|connection| connection.path.clone())
        .collect();
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(found) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let old_enough = found
            .modified()
            .ok()
            .and_then(|made| made.elapsed().ok())
            .is_some_and(|age| age >= at_least);
        let candidate = found.file_type().is_socket()
            && found.uid() == me
            && old_enough
            && !known.contains(&path);
        if !candidate {
            continue;
        }
        let refused = matches!(
            tokio::net::UnixStream::connect(&path).await,
            Err(failure) if failure.kind() == io::ErrorKind::ConnectionRefused
        );
        if refused && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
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

/// Why what stands at the path of a login is not taken for its connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NotOwn {
    /// Something no `ssh` makes for this login: no socket, a link, the
    /// socket of another user, one bound under a name that is not below
    /// the path of this login and linked there, or one a process listens on
    /// that the `ssh` of the login did not start. Somebody put it there.
    Foreign,
    /// A socket that may be this login's, without proof: another process
    /// listens than the one Mimir started, that process is not known,
    /// nothing answered, or its name is not the one OpenSSH is known to
    /// bind. Not a finding against anybody: an `ssh` on the search path that
    /// is a script and does not become the real one looks like this, and so
    /// would an OpenSSH that names its socket otherwise (review of the
    /// patch, S6).
    Unproved,
}

/// Whether the process that listens has nothing to do with the one Mimir
/// started for the login: it runs, the started one runs, and it does not
/// descend from that one. Then somebody else made the socket. `false` where
/// that is not known: a process that has ended, or one that descends from
/// the started one (the real `ssh` below a script of that name), which
/// proves nothing either way.
fn unrelated(listens: Option<u32>, maker: Option<u32>) -> bool {
    use crate::lineage::{ancestry, seen_in_proc, ProcessId};
    let known = |number: Option<u32>| number.and_then(ProcessId::of);
    let (Some(listens), Some(maker)) = (known(listens), known(maker)) else {
        return false;
    };
    ancestry(listens, seen_in_proc)
        .is_some_and(|above| !above.contains(&maker) && maker.still_runs())
}

/// What the last login of a host found at the path of its socket, for the
/// words of the pane ([`NotOwn`]); nothing where it found its own.
#[derive(Debug, Default)]
pub(super) struct Verdict(std::sync::atomic::AtomicU8);

impl Verdict {
    const FOREIGN: u8 = 1;
    const UNPROVED: u8 = 2;

    /// Before a login: nothing is found yet.
    pub(super) fn clear(&self) {
        self.0.store(0, Ordering::SeqCst);
    }

    fn set(&self, found: NotOwn) {
        let number = match found {
            NotOwn::Foreign => Self::FOREIGN,
            NotOwn::Unproved => Self::UNPROVED,
        };
        self.0.store(number, Ordering::SeqCst);
    }

    pub(super) fn get(&self) -> Option<NotOwn> {
        match self.0.load(Ordering::SeqCst) {
            Self::FOREIGN => Some(NotOwn::Foreign),
            Self::UNPROVED => Some(NotOwn::Unproved),
            _ => None,
        }
    }
}

/// What stands at the path of a login.
enum Found {
    Nothing,
    Own(OwnConnection),
    /// Not taken for the connection of the login, and why.
    Not(NotOwn),
}

/// Looks at the path of the login of `maker`.
///
/// The order of the questions is the order of what can be said for
/// certain: what it is, whose it is and under which name it was made say
/// that somebody put it there; only then come the questions whose answer
/// can be "not known".
async fn look(path: &Path, maker: Option<u32>) -> Found {
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let socket = match rustix::fs::open(path, flags, Mode::empty()) {
        Ok(socket) => File::from(socket),
        Err(failure) if failure == rustix::io::Errno::NOENT => return Found::Nothing,
        // A link (`ELOOP`) is no socket of `ssh`; anything else was not
        // looked at.
        Err(failure) if failure == rustix::io::Errno::LOOP => return Found::Not(NotOwn::Foreign),
        Err(_) => return Found::Not(NotOwn::Unproved),
    };
    let Ok(seen) = socket.metadata() else {
        return Found::Not(NotOwn::Unproved);
    };
    if !seen.file_type().is_socket() {
        return Found::Not(NotOwn::Foreign);
    }
    let me = rustix::process::getuid().as_raw();
    if seen.uid() != me {
        return Found::Not(NotOwn::Foreign);
    }
    // Connected through the file that was opened, not through its name.
    // Nobody listening, or no room in its queue: not known.
    let opened = format!("/proc/self/fd/{}", socket.as_raw_fd());
    let Ok(master) = tokio::net::UnixStream::connect(opened).await else {
        return Found::Not(NotOwn::Unproved);
    };
    let Ok(peer) = master.peer_cred() else {
        return Found::Not(NotOwn::Unproved);
    };
    if peer.uid() != me {
        return Found::Not(NotOwn::Foreign);
    }
    // The name the listener was bound with, as the kernel says it for the
    // socket that was reached: not the name it was reached by.
    let bound = master.peer_addr().ok();
    let bound = bound.as_ref().and_then(|bound| bound.as_pathname());
    match bound {
        Some(bound) if bound_for(path, bound) => {}
        // Made for this path, under a name OpenSSH is not known to bind.
        Some(bound)
            if bound
                .as_os_str()
                .as_encoded_bytes()
                .starts_with(path.as_os_str().as_encoded_bytes()) =>
        {
            return Found::Not(NotOwn::Unproved)
        }
        // Made somewhere else and linked here: `ssh` never does that.
        Some(_) => return Found::Not(NotOwn::Foreign),
        None => return Found::Not(NotOwn::Unproved),
    }
    let listens = peer.pid().and_then(|pid| u32::try_from(pid).ok());
    if maker.is_none() || listens != maker {
        // Whoever listens was not started by the `ssh` of this login at
        // all: nothing of the login made this socket.
        let unrelated = tokio::task::spawn_blocking(move || unrelated(listens, maker))
            .await
            .unwrap_or(false);
        return Found::Not(if unrelated {
            NotOwn::Foreign
        } else {
            NotOwn::Unproved
        });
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
    /// Told where something else than the socket of this `ssh` was found.
    pub(super) verdict: Arc<Verdict>,
}

impl Login {
    /// Looks once. What is not taken for the connection of this login is
    /// noted for the words of the pane.
    async fn look(&self) -> Found {
        let found = look(&self.path, self.ssh).await;
        if let Found::Not(why) = &found {
            self.verdict.set(*why);
        }
        found
    }
}

/// Hands on what the terminal of a login reports, and keeps its connection
/// once its socket is proved to be its own **and** its `ssh` has ended with
/// 0, which is how `ssh` says that the login went through and the master
/// stands in the background.
///
/// A socket that was proved while `ssh` ran is only held until then
/// (review of the patch, S7): a login that is refused, cut or ends with
/// another code leaves nothing that a later call could find and ride on.
///
/// Something else at that path, or a socket that cannot be proved to be this
/// login's, ends the login as failed. `ssh` would go on without a socket and
/// stay in the foreground for good, logged in for nobody. Letting go of its
/// events closes its terminal, and with that it ends (`crate::pty::Pty`).
pub(super) fn watched(
    mut events: mpsc::Receiver<PtyEvent>,
    login: Login,
) -> mpsc::Receiver<PtyEvent> {
    let (forward, forwarded) = mpsc::channel(64);
    tokio::spawn(async move {
        let mut clock = tokio::time::interval(LOOK_EVERY);
        clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
        // Proved, and not yet counted: dropped with this task unless the
        // login ends well.
        let mut pending: Option<OwnConnection> = None;
        loop {
            let event = tokio::select! {
                event = events.recv() => event,
                _ = clock.tick(), if pending.is_none() => match login.look().await {
                    Found::Nothing => continue,
                    Found::Own(made) => {
                        pending = Some(made);
                        continue;
                    }
                    Found::Not(_) => Some(PtyEvent::Exited(NOT_OURS)),
                },
            };
            let Some(mut event) = event else {
                break;
            };
            if event == PtyEvent::Exited(Exit::Code(0)) {
                // The connection stands, says the end of this `ssh`. If
                // nobody has seen its socket yet, now is the time.
                let made = match pending.take() {
                    Some(made) => Some(made),
                    None => match login.look().await {
                        Found::Own(made) => Some(made),
                        Found::Nothing => None,
                        Found::Not(_) => {
                            event = PtyEvent::Exited(NOT_OURS);
                            None
                        }
                    },
                };
                if let Some(made) = made {
                    keep(&login.name, login.carrier, made);
                }
            }
            let ended = matches!(event, PtyEvent::Exited(_));
            if forward.send(event).await.is_err() || ended {
                break;
            }
        }
    });
    forwarded
}

/// A connection for a test that starts no `ssh`: a socket this process
/// listens on, made as OpenSSH makes the one of a master, proved and kept
/// as the connection of this way. The listener has to be held for as long
/// as the connection is to stand.
#[cfg(test)]
pub(in crate::ssh) async fn stand_in(
    name: &str,
    carrier: usize,
    path: &Path,
) -> std::os::unix::net::UnixListener {
    let mut bound = path.as_os_str().to_owned();
    bound.push(".Ab3dEf6hIj9lMn2p");
    let listener = std::os::unix::net::UnixListener::bind(&bound).expect("bound");
    std::fs::hard_link(&bound, path).expect("linked");
    std::fs::remove_file(&bound).expect("the first name goes");
    match look(path, Some(std::process::id())).await {
        Found::Own(made) => keep(name, carrier, made),
        Found::Nothing => panic!("nothing at the path"),
        Found::Not(why) => panic!("not taken for its own: {why:?}"),
    }
    listener
}

#[cfg(test)]
#[path = "own_connection_tests.rs"]
mod tests;
