//! Removing what Mimir keeps: the data of the production instance, the
//! vault with it (`--uninstall --with-data`).
//!
//! It is removed only while no Mimir runs, and whatever cannot be told
//! counts as a Mimir that runs (finding R16 of the seventh review): a
//! running one would write entries back into directories that are gone, and
//! one that starts in the middle would find half a vault. So the lock of
//! Mimir's own run ([`crate::run_lock`]) is taken first and held until all
//! is removed. A second window runs without that lock
//! (`docs/SPEC.md`, "Zwei Mimir nebeneinander"), and an SSH connection may
//! outlive its Mimir: both have sockets in the runtime directory, and the
//! kernel lists those, also of a program that lets nobody look at it.
//!
//! Mimir's own tmux server is a Mimir that runs as well (finding SF-4 of
//! the audit of 25 December 2026). Keeping the programs of the panes in it
//! when the window closes is the default, so after "Mimir is closed" agents
//! go on working in a server that holds no run lock and whose socket is
//! not in the runtime directory. Deleting the data under it left them with
//! hooks that point at nothing and sessions no window shows any more. Its
//! socket is asked of the kernel like the others, by the path tmux gives
//! it ([`Instance::tmux_socket`]).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::message::{Code, Message, Said};
use super::way::Directory;
use super::{inside_home, is_plain};
use crate::installed::Layout;
use crate::instance::Instance;
use crate::run_lock::{RunLock, LOCK_FILE};

/// Where the kernel lists the sockets.
const SOCKETS: &str = "/proc/net/unix";

/// The directories of the production instance that are there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Data {
    layout: Layout,
    /// The directory of the state, with the lock of a run in it.
    state: PathBuf,
    /// Where the sockets of a running Mimir are.
    runtime: PathBuf,
    /// The socket of Mimir's own tmux server, while one runs.
    tmux_socket: PathBuf,
    /// What there is to remove. The state comes last: the lock is in it.
    pub directories: Vec<PathBuf>,
}

/// No Mimir runs, and none that starts takes the place of the first one,
/// until this is dropped.
#[derive(Debug)]
pub struct Quiet {
    _lock: RunLock,
    home: Directory,
    /// Directories that were made only to hold the lock.
    made: Vec<PathBuf>,
}

/// Whether a list of sockets as the kernel writes it names one below this
/// directory.
pub(super) fn names_a_socket_below(list: &[u8], directory: &Path) -> bool {
    let list = String::from_utf8_lossy(list);
    list.lines().any(|line| {
        // The path is the last of its columns and may hold blanks itself.
        line.split_once(" /")
            .is_some_and(|(_, path)| Path::new("/").join(path).starts_with(directory))
    })
}

/// Whether a list of sockets as the kernel writes it names exactly this
/// one, by the path it was asked for or by the one its directory really
/// has (tmux binds below the resolved directory).
pub(super) fn names_this_socket(list: &[u8], socket: &Path) -> bool {
    let real = socket
        .parent()
        .and_then(|directory| std::fs::canonicalize(directory).ok())
        .zip(socket.file_name())
        .map(|(directory, name)| directory.join(name));
    let list = String::from_utf8_lossy(list);
    list.lines().any(|line| {
        line.split_once(" /").is_some_and(|(_, path)| {
            let listed = Path::new("/").join(path);
            listed == socket || real.as_deref() == Some(listed.as_path())
        })
    })
}

impl Data {
    /// Finds the data in this environment. Every directory has to be inside
    /// the home, on a way without a link that nobody else may write into.
    /// Fails where the environment does not say where a running Mimir would
    /// have its sockets.
    pub fn find(
        layout: &Layout,
        variable: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, Message> {
        let mimir = Instance::PRODUCTION;
        let unknown = || Message::of(Code::CannotTellRunning);
        let runtime = mimir.runtime(&variable).ok_or_else(unknown)?;
        // The variable has to name the directory of this login. After `su`
        // it may still name the one of somebody else, and no socket of
        // this user's Mimir would be found there.
        let of_login = runtime.parent().filter(|_| is_plain(&runtime));
        Directory::home(of_login.ok_or_else(unknown)?).map_err(|_| unknown())?;
        let state = mimir.state(&variable).ok_or_else(unknown)?;
        let cache = variable("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|cache| cache.is_absolute())
            .unwrap_or_else(|| layout.home.join(".cache"))
            .join(mimir.directory());
        let places = [
            mimir.data(&variable),
            mimir.vault(&variable),
            mimir.record(&variable),
            mimir.configuration(&variable),
            Some(cache),
            Some(state.clone()),
        ];
        let home = Directory::home(&layout.home)?;
        let mut directories = Vec::new();
        for place in places.into_iter().flatten() {
            inside_home(layout, &place)?;
            if home.find(&place)?.is_some() {
                directories.push(place);
            }
        }
        let user = rustix::process::getuid().as_raw();
        Ok(Self {
            layout: layout.clone(),
            state,
            runtime,
            tmux_socket: mimir.tmux_socket(&variable, user),
            directories,
        })
    }

    /// Makes sure that no Mimir runs, and keeps it so.
    pub fn quiet(&self) -> Result<Quiet, Message> {
        let home = Directory::home(&self.layout.home)?;
        let mut made = Vec::new();
        // The way first: the lock itself is opened by its path.
        home.make_way(&self.state, &mut made)?;
        let lock = match RunLock::take(&self.state, Duration::ZERO) {
            Ok(Some(lock)) => lock,
            Ok(None) => return Err(Message::of(Code::StillRunning)),
            Err(_) => return Err(Message::about(Code::CannotTellRunning, &self.state)),
        };
        let quiet = Quiet {
            _lock: lock,
            home,
            made,
        };
        self.require_no_socket()?;
        Ok(quiet)
    }

    fn require_no_socket(&self) -> Said<()> {
        let list = std::fs::read(SOCKETS)
            .map_err(|_| Message::about(Code::CannotTellRunning, Path::new(SOCKETS)))?;
        if names_a_socket_below(&list, &self.runtime) {
            return Err(Message::of(Code::StillRunning));
        }
        if names_this_socket(&list, &self.tmux_socket) {
            return Err(Message::about(Code::TmuxServerRuns, &self.tmux_socket));
        }
        Ok(())
    }

    /// The socket of Mimir's own tmux server, where one would listen.
    pub fn tmux_socket(&self) -> &Path {
        &self.tmux_socket
    }

    /// Removes all of it. To be asked again whether a Mimir runs, because
    /// the user may have thought about the question for long. Gives back
    /// what was removed, also where something then failed.
    pub fn remove(&self, quiet: &Quiet) -> (Vec<PathBuf>, Result<(), Message>) {
        let mut removed = Vec::new();
        let result = self.require_no_socket().and_then(|()| {
            for directory in &self.directories {
                remove_directory(&quiet.home, directory)?;
                removed.push(directory.clone());
            }
            Ok(())
        });
        (removed, result)
    }
}

fn remove_directory(home: &Directory, directory: &Path) -> Said<()> {
    let (Some(above), Some(name)) = (directory.parent(), directory.file_name()) else {
        return Err(Message::about(Code::NotPlain, directory));
    };
    // Looked at once more: `find` refuses a link and a foreign directory.
    if home.find(directory)?.is_none() {
        return Ok(());
    }
    if let Some(above) = home.find(above)? {
        above.remove_tree(name)?;
        above.sync()?;
    }
    Ok(())
}

impl Drop for Quiet {
    /// Takes away what was made only for the lock.
    fn drop(&mut self) {
        for directory in self.made.iter().rev() {
            let (Some(above), Some(name)) = (directory.parent(), directory.file_name()) else {
                continue;
            };
            if let Ok(Some(above)) = self.home.find(above) {
                // The last one made is the one with the lock in it.
                if let Ok(Some(state)) = above.step(name) {
                    let _ = state.remove(OsStr::new(LOCK_FILE));
                }
                above.remove_if_empty(name);
            }
        }
    }
}
