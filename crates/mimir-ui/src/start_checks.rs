//! What is checked before a window run takes anything: a display to open
//! the window on (`docs/SPEC.md`, "Start ohne Anzeige"; finding P2 of the
//! audit of 25 December 2026).
//!
//! GPUI starts without a window ("headless") when the environment names no
//! display, and stays. Such a Mimir would be invisible and would hold the
//! lock of the "first" Mimir, the sockets and the tmux sessions; the Mimir
//! the user then starts from the menu would keep nothing. So the decision
//! is made here, from the environment alone, before the run lock and
//! before any socket: a run that cannot show a window does not start.

use std::path::{Path, PathBuf};

/// The variable GPUI takes as "start without a window". Mimir never does:
/// it is taken out of Mimir's own environment before GPUI starts
/// (`crate::started_with::plan`).
pub const HEADLESS: &str = "GPUI_HEADLESS";
const WAYLAND: &str = "WAYLAND_DISPLAY";
const X11: &str = "DISPLAY";
const RUNTIME: &str = "XDG_RUNTIME_DIR";

/// Where the window of this run can open, by the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    /// On the Wayland display the environment names.
    Wayland,
    /// On the X11 display the environment names.
    X11,
    /// On X11, although the environment names a Wayland display first: its
    /// socket (here) is not there. GPUI would end with a panic instead of
    /// trying X11, so `WAYLAND_DISPLAY` is taken out of Mimir's own
    /// environment and the user is told.
    X11Instead(PathBuf),
    /// Nowhere: neither variable is set. The run does not start.
    None,
    /// Nowhere: the Wayland socket the environment names (here) is not
    /// there, and no X11 display is named. The run does not start.
    WaylandGone(PathBuf),
}

impl Screen {
    /// Whether a window can open.
    pub fn is_there(&self) -> bool {
        matches!(self, Screen::Wayland | Screen::X11 | Screen::X11Instead(_))
    }
}

/// Variables with their new values, or `None` to take one away.
pub type Changes = Vec<(String, Option<String>)>;

/// Decides where the window opens, the way GPUI 0.3.0 reads the
/// environment (`gpui_platform_linux`, `select_backend` and
/// `wayland_socket_path`): Wayland if `WAYLAND_DISPLAY` is set and not
/// empty, else X11 if `DISPLAY` is. `variable` looks up a variable,
/// `is_there` says whether something is at a path.
pub fn screen(
    variable: impl Fn(&str) -> Option<String>,
    is_there: impl Fn(&Path) -> bool,
) -> Screen {
    let set = |name: &str| variable(name).filter(|value| !value.is_empty());
    let x11 = set(X11).is_some();
    let Some(wayland) = set(WAYLAND) else {
        return if x11 { Screen::X11 } else { Screen::None };
    };
    // As libwayland resolves it: an absolute path, or a name in the runtime
    // directory.
    let named = PathBuf::from(&wayland);
    let socket = if named.is_absolute() {
        Some(named.clone())
    } else {
        set(RUNTIME).map(|runtime| PathBuf::from(runtime).join(&named))
    };
    match socket {
        Some(socket) if is_there(&socket) => Screen::Wayland,
        gone if x11 => Screen::X11Instead(gone.unwrap_or(named)),
        gone => Screen::WaylandGone(gone.unwrap_or(named)),
    }
}

/// What Mimir changes in its own environment for a screen: for X11 in the
/// place of a Wayland display that is gone, `WAYLAND_DISPLAY` is taken
/// away for the window and given back to the programs in the panes. Both
/// lists in the form of `crate::started_with::Plan`.
pub fn changes_for(
    screen: &Screen,
    variable: impl Fn(&str) -> Option<String>,
) -> (Changes, Changes) {
    match screen {
        Screen::X11Instead(_) => (
            vec![(WAYLAND.to_owned(), None)],
            vec![(WAYLAND.to_owned(), variable(WAYLAND))],
        ),
        _ => (Vec::new(), Vec::new()),
    }
}

/// What is at the path of the runtime directory, as far as the check
/// needs it. Of the path itself, never of what a link there points to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Looked {
    pub is_directory: bool,
    /// The number of the user who owns it.
    pub owner: u32,
    /// Its permission bits.
    pub mode: u32,
}

/// Looks at a path without following a link at its end.
pub fn look(path: &Path) -> Option<Looked> {
    use std::os::unix::fs::MetadataExt as _;
    let found = std::fs::symlink_metadata(path).ok()?;
    Some(Looked {
        is_directory: found.file_type().is_dir(),
        owner: found.uid(),
        mode: found.mode() & 0o7777,
    })
}

/// Why this login has no private directory Mimir can use
/// (`docs/SPEC.md`, "Start ohne Laufzeitverzeichnis"; finding P4 of the
/// audit of 25 December 2026).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoRuntime {
    /// `XDG_RUNTIME_DIR` is not set, is empty or is no absolute path.
    NotNamed,
    /// It names something that is not there or is no directory (a link
    /// counts as none).
    NotADirectory(PathBuf),
    /// The directory belongs to another user.
    Foreign(PathBuf),
    /// Others may enter, read or write it.
    Open(PathBuf),
    /// Who runs this process could not be found out, so nothing could be
    /// compared. Not knowing is no reason to go on.
    UserUnknown,
}

/// The private directory of this login: `XDG_RUNTIME_DIR`, if it is a
/// directory of this user's alone. Everything that goes with a login
/// lives below it: the control socket, the sockets of hooks and of the
/// password helper, the shared SSH connections and the files of SSH keys.
///
/// There is no fallback on purpose. A directory below the data would lie
/// on a disk that may be shared between machines or synced, would outlive
/// the login (stale sockets of connections that are gone), and its path
/// may be too long for a socket; a directory in `/tmp` has to be made in a
/// place every user writes to. A run without the directory used to start
/// and fail later, pane by pane, in the core's English. It does not start.
pub fn runtime_directory(
    variable: impl Fn(&str) -> Option<String>,
    look: impl Fn(&Path) -> Option<Looked>,
    user: Option<u32>,
) -> Result<PathBuf, NoRuntime> {
    let named = variable(RUNTIME)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or(NoRuntime::NotNamed)?;
    let user = user.ok_or(NoRuntime::UserUnknown)?;
    match look(&named) {
        Some(found) if !found.is_directory => Err(NoRuntime::NotADirectory(named)),
        None => Err(NoRuntime::NotADirectory(named)),
        Some(found) if found.owner != user => Err(NoRuntime::Foreign(named)),
        Some(found) if found.mode & 0o077 != 0 => Err(NoRuntime::Open(named)),
        Some(_) => Ok(named),
    }
}

/// The variables that say where Mimir keeps things. Mimir reads them as
/// text; one whose value is no UTF-8 counts as not set.
pub const PLACE_VARIABLES: [&str; 6] = [
    "HOME",
    "XDG_DATA_HOME",
    "XDG_CONFIG_HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    "TMUX_TMPDIR",
];

/// Which of [`PLACE_VARIABLES`] are set to something that is no UTF-8
/// (finding P11 of the audit of 25 December 2026). Such a variable counted
/// as not set without a word: no data directory, and settings and sessions
/// that last for the run. It still counts as not set, and the start says
/// so. `is_text` says of a variable whether it is unset or text.
pub fn not_text(is_text: impl Fn(&str) -> bool) -> Vec<&'static str> {
    PLACE_VARIABLES
        .into_iter()
        .filter(|name| !is_text(name))
        .collect()
}
