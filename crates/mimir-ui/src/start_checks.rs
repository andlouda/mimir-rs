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

use rust_i18n::t;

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

/// What is at a path, as far as the checks need it. Of the path itself,
/// never of what a link there points to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Looked {
    pub is_directory: bool,
    /// The path is a link to something else.
    pub is_link: bool,
    /// The number of the user who owns it.
    pub owner: u32,
    /// Its permission bits.
    pub mode: u32,
}

/// The path without slashes at its end. With one, the system would look at
/// what a link there points to, and a link would pass for the directory
/// (finding NT-M4 of the review of this branch).
fn without_trailing_slash(path: &Path) -> PathBuf {
    let text = path.as_os_str().as_encoded_bytes();
    let kept = text
        .iter()
        .rposition(|byte| *byte != b'/')
        .map_or(1, |last| last + 1)
        .min(text.len());
    // Cut at a slash only: the rest is the same path as before.
    match std::str::from_utf8(&text[..kept]) {
        Ok(cut) => PathBuf::from(cut),
        Err(_) => path.to_owned(),
    }
}

/// Looks at a path without following a link at its end, with or without a
/// slash there.
pub fn look(path: &Path) -> Option<Looked> {
    use std::os::unix::fs::MetadataExt as _;
    let found = std::fs::symlink_metadata(without_trailing_slash(path)).ok()?;
    Some(Looked {
        is_directory: found.file_type().is_dir(),
        is_link: found.file_type().is_symlink(),
        owner: found.uid(),
        mode: found.mode() & 0o7777,
    })
}

/// Why `XDG_RUNTIME_DIR` is not the private directory of this login
/// (`docs/SPEC.md`, "Start ohne Laufzeitverzeichnis"; finding P4 of the
/// audit of 25 December 2026).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoRuntime {
    /// `XDG_RUNTIME_DIR` is not set, is empty or is no absolute path.
    NotNamed,
    /// It names a link. What a link points to is somebody else's choice.
    Link(PathBuf),
    /// It names something that is not there or is no directory.
    NotADirectory(PathBuf),
    /// The directory belongs to another user.
    Foreign(PathBuf),
    /// Others may enter, read or write it.
    Open(PathBuf),
}

/// `XDG_RUNTIME_DIR`, if it is a directory of this user's alone.
/// Everything that goes with a login lives below it: the control socket,
/// the sockets of hooks and of the password helper, the shared SSH
/// connections and the files of SSH keys.
pub fn runtime_directory(
    variable: impl Fn(&str) -> Option<String>,
    look: impl Fn(&Path) -> Option<Looked>,
    user: u32,
) -> Result<PathBuf, NoRuntime> {
    let named = variable(RUNTIME)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| without_trailing_slash(&path))
        .ok_or(NoRuntime::NotNamed)?;
    match look(&named) {
        Some(found) if found.is_link => Err(NoRuntime::Link(named)),
        Some(found) if !found.is_directory => Err(NoRuntime::NotADirectory(named)),
        None => Err(NoRuntime::NotADirectory(named)),
        Some(found) if found.owner != user => Err(NoRuntime::Foreign(named)),
        Some(found) if found.mode & 0o077 != 0 => Err(NoRuntime::Open(named)),
        Some(_) => Ok(named),
    }
}

/// Where the fallback directories of all users are made.
pub const FALLBACK_BASE: &str = "/tmp";

/// The fallback for a login without a usable `XDG_RUNTIME_DIR`:
/// `/tmp/mimir-rs-<user>`, the way tmux, OpenSSH and gpg keep their
/// sockets where the system gives them no directory. The instances of
/// Mimir have their own directories below it, as below the real one.
pub fn fallback_path(base: &Path, user: u32) -> PathBuf {
    base.join(format!("mimir-rs-{user}"))
}

/// Why the fallback directory cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoFallback {
    /// It is not there and could not be made (the reason of the system).
    NotMade(PathBuf, String),
    /// Something else is at its path: a link, a file.
    NotADirectory(PathBuf),
    /// The directory there belongs to another user: somebody made it
    /// first.
    Foreign(PathBuf),
    /// Its mode is not 0700.
    WrongMode(PathBuf),
}

/// Checks the fallback directory as it stands: a real directory, this
/// user's, mode 0700 exactly. Nothing is changed about a directory that is
/// there already: one that is not right is refused, never repaired, since
/// whoever made it may hold something open in it.
pub fn checked_fallback(
    directory: &Path,
    look: impl Fn(&Path) -> Option<Looked>,
    user: u32,
) -> Result<PathBuf, NoFallback> {
    let directory = directory.to_owned();
    match look(&directory) {
        None => Err(NoFallback::NotADirectory(directory)),
        Some(found) if found.is_link || !found.is_directory => {
            Err(NoFallback::NotADirectory(directory))
        }
        Some(found) if found.owner != user => Err(NoFallback::Foreign(directory)),
        Some(found) if found.mode != 0o700 => Err(NoFallback::WrongMode(directory)),
        Some(_) => Ok(directory),
    }
}

/// Makes the fallback directory with mode 0700 if it is not there, and
/// then looks at what is there, whoever made it: `mkdir` does not follow a
/// link and fails on anything that exists, and the look afterwards decides.
pub fn made_fallback(base: &Path, user: u32) -> Result<PathBuf, NoFallback> {
    use std::os::unix::fs::DirBuilderExt as _;
    let directory = fallback_path(base, user);
    match std::fs::DirBuilder::new().mode(0o700).create(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(NoFallback::NotMade(directory, error.to_string())),
    }
    checked_fallback(&directory, look, user)
}

/// The private directory of this login for a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Runtime {
    /// `XDG_RUNTIME_DIR`, as the system set it.
    Own(PathBuf),
    /// The fallback directory, and why `XDG_RUNTIME_DIR` is not used. The
    /// window says so for as long as it runs: the directory does not go
    /// with the login (it is in `/tmp` until the machine starts anew), and
    /// what is in it is only as private as that one directory.
    Fallback {
        directory: PathBuf,
        instead_of: NoRuntime,
    },
}

impl Runtime {
    /// The directory.
    pub fn directory(&self) -> &Path {
        match self {
            Runtime::Own(directory) | Runtime::Fallback { directory, .. } => directory,
        }
    }
}

/// Decides the private directory of this login: `XDG_RUNTIME_DIR` where it
/// is usable, else the fallback (decision of the owner's session of
/// 25 December 2026 on finding NT-M4: Mimir starts in a login without the
/// variable, as it did before, and says what it uses). `fallback` makes or
/// checks the fallback directory; the window program makes it, `mimir mcp`
/// only looks.
pub fn runtime(
    variable: impl Fn(&str) -> Option<String>,
    look: impl Fn(&Path) -> Option<Looked>,
    user: u32,
    fallback: impl FnOnce() -> Result<PathBuf, NoFallback>,
) -> Result<Runtime, (NoRuntime, NoFallback)> {
    match runtime_directory(variable, look, user) {
        Ok(directory) => Ok(Runtime::Own(directory)),
        Err(instead_of) => match fallback() {
            Ok(directory) => Ok(Runtime::Fallback {
                directory,
                instead_of,
            }),
            Err(refused) => Err((instead_of, refused)),
        },
    }
}

/// What Mimir changes in its own environment where the fallback is used:
/// `XDG_RUNTIME_DIR` names it for Mimir, so that every part of the program
/// finds the same directory, and the programs in the panes get back what
/// the login had. A Wayland display named relative to the directory of
/// before keeps meaning the same socket: it becomes its whole path for the
/// window. Both lists in the form of `crate::started_with::Plan`.
pub fn changes_for_runtime(
    runtime: &Runtime,
    variable: impl Fn(&str) -> Option<String>,
) -> (Changes, Changes) {
    let Runtime::Fallback { directory, .. } = runtime else {
        return (Vec::new(), Vec::new());
    };
    let before = variable(RUNTIME);
    let mut own = vec![(
        RUNTIME.to_owned(),
        Some(directory.display().to_string()),
    )];
    let mut for_programs = vec![(RUNTIME.to_owned(), before.clone())];
    let wayland = variable(WAYLAND).filter(|name| !name.is_empty());
    let old = before.filter(|path| Path::new(path).is_absolute());
    if let (Some(name), Some(old)) = (wayland, old) {
        if !Path::new(&name).is_absolute() {
            let whole = Path::new(&old).join(&name).display().to_string();
            own.push((WAYLAND.to_owned(), Some(whole)));
            for_programs.push((WAYLAND.to_owned(), Some(name)));
        }
    }
    (own, for_programs)
}

/// The number of the user who runs this process.
pub fn own_user() -> u32 {
    mimir_core::own_user()
}

/// Why `XDG_RUNTIME_DIR` is not used, in the language of the user.
pub fn why_no_runtime(problem: &NoRuntime) -> String {
    let shown = |path: &Path| path.display().to_string();
    let said = match problem {
        NoRuntime::NotNamed => t!("runtime.not_named"),
        NoRuntime::Link(path) => t!("runtime.link", path = shown(path)),
        NoRuntime::NotADirectory(path) => t!("runtime.not_a_directory", path = shown(path)),
        NoRuntime::Foreign(path) => t!("runtime.foreign", path = shown(path)),
        NoRuntime::Open(path) => t!("runtime.open", path = shown(path)),
    };
    said.into_owned()
}

/// Why the fallback directory is not used, in the language of the user.
pub fn why_no_fallback(problem: &NoFallback) -> String {
    let shown = |path: &Path| path.display().to_string();
    let said = match problem {
        NoFallback::NotMade(path, reason) => {
            t!("fallback.not_made", path = shown(path), reason = reason)
        }
        NoFallback::NotADirectory(path) => t!("fallback.not_a_directory", path = shown(path)),
        NoFallback::Foreign(path) => t!("fallback.foreign", path = shown(path)),
        NoFallback::WrongMode(path) => t!("fallback.wrong_mode", path = shown(path)),
    };
    said.into_owned()
}

/// The sentence of a start that is refused because neither directory can
/// be used: why not, and what to do.
pub fn no_runtime_at_all(instead_of: &NoRuntime, refused: &NoFallback) -> String {
    t!(
        "cli.no_runtime",
        why = why_no_runtime(instead_of),
        fallback = why_no_fallback(refused)
    )
    .into_owned()
}

/// What the window says for the whole run where the fallback is used:
/// that it is, why, and what that means.
pub fn fallback_notice(runtime: &Runtime) -> Option<String> {
    match runtime {
        Runtime::Own(_) => None,
        Runtime::Fallback {
            directory,
            instead_of,
        } => Some(
            t!(
                "notice.runtime_fallback",
                why = why_no_runtime(instead_of),
                directory = directory.display().to_string()
            )
            .into_owned(),
        ),
    }
}

/// How long a refused start waits for the desktop to take its notice.
const DESKTOP_PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);

/// Says on the desktop why Mimir did not start, where a display is there:
/// started from a menu, nobody reads what the program prints. A desktop
/// notification, on a thread of its own and waited for briefly; where no
/// notification service answers, what was printed is all there is. The
/// sentence is Mimir's own words and paths of this machine, nothing else.
pub fn tell_desktop(sentence: &str) {
    let body = crate::desktop_notice::escaped(sentence);
    let summary = t!("cli.refused_summary").into_owned();
    let (done, waited) = std::sync::mpsc::channel();
    let started = std::thread::Builder::new()
        .name("refusal-notice".to_owned())
        .spawn(move || {
            let _ = notify_rust::Notification::new()
                .appname(&mimir_core::instance::current().window_title())
                .summary(&summary)
                .body(&body)
                .show();
            let _ = done.send(());
        });
    if started.is_ok() {
        let _ = waited.recv_timeout(DESKTOP_PATIENCE);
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
