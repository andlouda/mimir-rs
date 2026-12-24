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
