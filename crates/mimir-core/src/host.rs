//! The one way the core reaches a machine.
//!
//! Everything Mimir wants to know about a host or do on it goes through
//! [`Host`]: open a session, take one up again, end it, list the sessions,
//! and later upload a file, read a file or a directory, run a command. The
//! interface, the detection of agents, the timeline and the approvals never
//! call `ssh`, `tmux` or a path on a host themselves.
//!
//! What a host can do is asked, not assumed ([`Capabilities`]): a host
//! says "can take sessions up again" only if it can, and what is not built
//! yet is refused with [`HostError::NotSupported`] instead of pretended.
//!
//! Today there is one host: this machine ([`LocalHost`]), with programs in
//! a terminal of their own or in a session of Mimir's own tmux server. SSH
//! without and with tmux become two more.
//!
//! For finding coding agents a host also says which process is the first
//! of a session, what runs on it, where a process works, and what is in
//! the files below the home directory of the user ([`HomePath`]). What a
//! host answers is data: it is limited in size, and nothing in it is taken
//! for more than it is.

use std::future::Future;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use mimir_proto::{ForwardProblem, HostHooksForward, InFront, PaneRuntime, PortForward, WhyNoBox};
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::core::{TmuxServer, TmuxSocket};
use crate::pane::{Backend, Closing};
use crate::pane_box::inside::{boxes_without_hand, program_of_pane};
use crate::pane_box::{all_in_boxes, boxed_among, Boxes, ASKED_OF_TMUX};
use crate::pane_mark::PaneMark;
use crate::pty::{ProcessNumber, Pty, PtyCommand, PtyError, PtyEvent, PtySize};
use crate::remote_hooks::{HookSender, HostSettings};
use crate::sessions_listed::Listed;
use crate::spawn;

use crate::shell_history::before_shell;
use crate::tmux::{check_session, ServerGate, Tmux, TmuxCommand, TmuxError};

mod front;
mod one_below;

pub(crate) use front::{front_in, runs_in};
pub use front::{Front, RunsFile};

#[cfg(test)]
use one_below::newest_first;
pub use one_below::FileBelow;
use one_below::{list_below, list_one_below};

/// How long tmux gets to answer a question about its sessions.
const TMUX_PATIENCE: Duration = Duration::from_secs(5);
/// The most bytes of a process listing that a host hands over.
pub const MAX_LISTING_BYTES: usize = 4 << 20;
/// The most files of a directory that a host lists.
pub const MAX_LISTED_FILES: usize = 10_000;
/// The most bytes of the end of a file that a host hands over at once.
pub const MAX_FILE_END_BYTES: u64 = 16 << 20;

/// An answer of a host that may take a moment.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a host can do. Every part is `false` until the host has said
/// otherwise; the interface hides what a host cannot do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// Sessions outlive their panes and can be taken up again.
    pub resume: bool,
    /// Hooks of agents can be installed and reach Mimir.
    pub hooks: bool,
    /// Files and directories can be read.
    pub read_files: bool,
    /// Files can be put on the host.
    pub upload: bool,
    /// A command can be run beside the sessions.
    pub run: bool,
    /// What runs in a session can be asked.
    pub processes: bool,
    /// A port of this machine can be forwarded to the host, over the
    /// connection that stands ([`Host::add_forward`]).
    pub forward_ports: bool,
}

/// What a host says of the sessions on Mimir's own tmux server there
/// ([`Host::session_details`]). Data from the host, read strictly (see
/// `sessions_on_host::parse_session_details`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionDetails {
    /// The clock of the host when it answered, in seconds since 1970.
    /// `None` where there is nothing to tell (no tmux server there).
    pub now: Option<u64>,
    /// The sessions in the order the host named them, each once.
    pub sessions: Vec<SessionDetail>,
}

/// One session in [`SessionDetails`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDetail {
    /// Its name, one tmux takes.
    pub name: String,
    /// When it was made, by the clock of the host, in seconds since 1970.
    pub created: Option<u64>,
    /// The first process of its first pane.
    pub first: Option<u32>,
    /// Whether a tmux client is attached to it (`#{session_attached}` is
    /// not 0). `None` where the host did not say it as a number.
    pub attached: Option<bool>,
}

/// What to start, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSpec {
    /// The session to open or to take up again. Without a name the program
    /// runs in a terminal of its own and ends with its pane.
    pub session: Option<String>,
    /// The program and its arguments; the user's shell if there is none. A
    /// session that exists already keeps the program it has.
    pub command: Option<Vec<String>>,
    pub directory: Option<PathBuf>,
    pub size: PtySize,
    /// Rows of history the host keeps for a session.
    pub scrollback: usize,
    /// The pane is isolated when this starts: the user's shell, where that
    /// is what starts, reads and writes no history file (`docs/SPEC.md`,
    /// "Kein gemeinsamer Verlauf der Shell"). Every host keeps to it the
    /// same way (`crate::shell_history`); a program that is named is
    /// started as it was named.
    pub isolated: bool,
}

/// What a pane on this machine carries in the environment of its program
/// for the hooks of the agents in it ([`crate::hooks`]): the mark of the
/// pane, and the socket of Mimir that the hooks reach, if there is one.
/// Neither is ever shown, logged or put into a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneHooks {
    pub mark: PaneMark,
    pub socket: Option<PathBuf>,
}

/// A file in a directory of a host, as a listing shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub name: String,
    /// When it was changed last, in milliseconds since the Unix epoch.
    pub modified_ms: u64,
    /// Its size in bytes.
    pub size: u64,
}

/// A place below the home directory of the user on a host: plain names,
/// one below the other. It cannot lead out of the home directory and means
/// nothing to a shell, whatever it was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomePath(Vec<String>);

impl HomePath {
    /// The most bytes of one name.
    pub const MAX_NAME_BYTES: usize = 255;
    /// The most names of a path.
    pub const MAX_NAMES: usize = 16;

    /// `None` if there is no name, there are more than [`Self::MAX_NAMES`],
    /// or one of them is not plain: empty, `.`, `..`, longer than
    /// [`Self::MAX_NAME_BYTES`], or with a character other than ASCII
    /// letters, digits, `-`, `_` and `.`.
    pub fn new<I, S>(names: I) -> Option<Self>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let names: Vec<String> = names.into_iter().map(Into::into).collect();
        let plain = |name: &String| {
            !name.is_empty()
                && name != "."
                && name != ".."
                && name.len() <= Self::MAX_NAME_BYTES
                && name
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || "-_.".contains(character))
        };
        let fits = !names.is_empty() && names.len() <= Self::MAX_NAMES;
        (fits && names.iter().all(plain)).then_some(Self(names))
    }

    /// The names, from the home directory downwards.
    pub fn names(&self) -> &[String] {
        &self.0
    }
}

/// Why a host did not do what it was asked.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    /// The request itself is wrong, such as a session name tmux would read
    /// as something else.
    #[error("{0}")]
    Invalid(String),
    /// The program or the session could not be started.
    #[error("{0}")]
    Spawn(String),
    /// The host cannot do this, or Mimir cannot do it on this kind of host
    /// yet.
    #[error("this host cannot {0}")]
    NotSupported(&'static str),
    /// There is no connection to the host. Only a session in a terminal
    /// makes one.
    #[error("the host is not connected")]
    NotConnected,
    /// A command on the host ended with this code.
    #[error("the command on the host ended with {0}")]
    Failed(i32),
    /// The settings file of Claude Code on the host was not written.
    #[error("{0}")]
    Settings(crate::settings_refused::SettingsRefused),
    /// The local file with the user's shell settings was not sent.
    #[error("{0}")]
    ShellSettings(crate::own_shell::Refused),
    /// Mimir did not start the login, for this reason in its own words.
    #[error("Mimir did not start the login; the pane says why")]
    Unreached(mimir_proto::ssh::ConnectFailure),
    /// A box was wanted for this pane and there is none here. Nothing was
    /// started.
    #[error("no box can be made here ({}); nothing was started", .0.word())]
    NoBox(WhyNoBox),
}

/// Which runtime somebody wants for a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// What the settings say. Where the machine itself makes no box the
    /// program runs without one, and the reason is told
    /// ([`RunsIn::why_no_box`]); any other reason starts nothing.
    AsSet(PaneRuntime),
    /// This one and no other.
    Exactly(PaneRuntime),
}

/// What a program was started in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunsIn {
    pub runtime: PaneRuntime,
    /// Why it is no box although the settings say so.
    pub why_no_box: Option<WhyNoBox>,
}

impl RunsIn {
    /// As it was wanted.
    fn plainly(runtime: PaneRuntime) -> Self {
        Self {
            runtime,
            why_no_box: None,
        }
    }
}

impl Wanted {
    /// What a program is started in on a host that says this about boxes. It
    /// is asked only where a box is wanted.
    fn with(self, can: impl FnOnce() -> Result<(), WhyNoBox>) -> Result<RunsIn, HostError> {
        match self {
            Self::AsSet(PaneRuntime::Plain) | Self::Exactly(PaneRuntime::Plain) => {
                Ok(RunsIn::plainly(PaneRuntime::Plain))
            }
            Self::AsSet(PaneRuntime::Box) => match can() {
                Ok(()) => Ok(RunsIn::plainly(PaneRuntime::Box)),
                // Only the machine's own no makes a pane plain that nobody
                // asked to be. Whatever else was in the way may be a
                // program's doing (finding A5).
                Err(why) if why.is_machines() => Ok(RunsIn {
                    runtime: PaneRuntime::Plain,
                    why_no_box: Some(why),
                }),
                Err(why) => Err(HostError::NoBox(why)),
            },
            Self::Exactly(PaneRuntime::Box) => can()
                .map(|()| RunsIn::plainly(PaneRuntime::Box))
                .map_err(HostError::NoBox),
        }
    }
}

/// A program that runs on a host, and what it writes.
pub struct Session {
    backend: Backend,
    runs_in: RunsIn,
    /// Output and the end of the program.
    pub events: mpsc::Receiver<PtyEvent>,
}

impl Session {
    pub(crate) fn new(backend: Backend, events: mpsc::Receiver<PtyEvent>) -> Self {
        Self {
            backend,
            runs_in: RunsIn::plainly(PaneRuntime::Plain),
            events,
        }
    }

    fn running_in(self, runs_in: RunsIn) -> Self {
        Self { runs_in, ..self }
    }

    /// What this start would have run its program in. A session that was
    /// there before keeps what it has: ask [`Host::runtime_of`].
    pub fn runs_in(&self) -> RunsIn {
        self.runs_in
    }

    /// See [`Backend::entered`].
    pub(crate) fn entered(
        &self,
    ) -> Option<tokio::sync::watch::Receiver<Option<crate::tmux::Entered>>> {
        self.backend.entered()
    }

    pub(crate) fn into_parts(self) -> (Backend, mpsc::Receiver<PtyEvent>) {
        (self.backend, self.events)
    }

    /// The number of the program, if the core started it itself in a
    /// terminal of its own. A program in a session (tmux) or on another
    /// machine has none here: ask the host ([`Host::first_process`]).
    pub fn process_id(&self) -> Option<u32> {
        self.backend.process_id()
    }

    /// A way to ask for that number later, when the session has been given
    /// to a pane. It says `None` once the program has ended, because the
    /// system may give the number to another process then.
    pub fn process(&self) -> Option<ProcessNumber> {
        self.backend.process()
    }

    /// Queues input for the program without waiting.
    pub fn try_write(&self, bytes: Vec<u8>) -> Result<(), PtyError> {
        self.backend.try_write(bytes)
    }

    pub fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        self.backend.resize(size)
    }

    /// Ends the program, and its session if it has one.
    pub fn end(self) {
        self.backend.close(Closing::End);
    }

    /// Lets go of the program. In a session it runs on; a program in a
    /// terminal of its own has nothing to run on in and ends.
    pub fn leave(self) {
        self.backend.close(Closing::Leave);
    }
}

/// A machine that programs run on.
pub trait Host: Send + Sync + 'static {
    /// What the machine calls itself.
    fn name(&self) -> String;

    /// What the host can do, found out now.
    fn capabilities(&self) -> Answer<'_, Capabilities>;

    /// The home directory of the user on this host, as the host reports
    /// it, for showing a directory below it as "~". `None` where it is not
    /// known: then nothing is shown as "~", rather than a wrong guess.
    fn home_directory(&self) -> Option<&Path> {
        None
    }

    /// Starts a program, or takes up the session of that name if it exists.
    fn open(&self, spec: SessionSpec) -> Result<Session, HostError>;

    /// Starts a program as [`Host::open`] does, with the mark of its pane
    /// and the socket for hooks in its environment (`MIMIR_PANE_MARK`,
    /// `MIMIR_HOOK_SOCKET`). A session that is taken up keeps the
    /// environment it has. A host whose programs cannot reach the socket
    /// of this Mimir (any host but this machine) opens as `open` does and
    /// puts neither there.
    fn open_with_hooks(&self, spec: SessionSpec, _hooks: &PaneHooks) -> Result<Session, HostError> {
        self.open(spec)
    }

    /// Whether the host runs a pane in a box of its own, and if not, why
    /// (`docs/SPEC.md`, "Laufzeit eines Panes"). Asked, never assumed; a
    /// host that finds it out once in a run may take a moment for it.
    fn can_box(&self) -> Answer<'_, Result<(), WhyNoBox>> {
        Box::pin(async { Err(WhyNoBox::Host) })
    }

    /// Starts a program as [`Host::open`] and [`Host::open_with_hooks`] do,
    /// in the runtime that is wanted. What it runs in then is
    /// [`Session::runs_in`]. Where a box is wanted for this pane and the
    /// host makes none, nothing is started ([`HostError::NoBox`]).
    fn open_in(
        &self,
        spec: SessionSpec,
        hooks: Option<&PaneHooks>,
        wanted: Wanted,
    ) -> Result<Session, HostError> {
        let runs_in = wanted.with(|| Err(WhyNoBox::Host))?;
        let opened = match hooks {
            Some(hooks) => self.open_with_hooks(spec, hooks),
            None => self.open(spec),
        }?;
        Ok(opened.running_in(runs_in))
    }

    /// What the first program of a session on this host was started in, by
    /// the word of the server that keeps the session: the answer for one
    /// that is taken up again. `None` if there is no such session.
    fn runtime_of<'a>(
        &'a self,
        _session: &'a str,
    ) -> Answer<'a, Result<Option<PaneRuntime>, HostError>> {
        Box::pin(async { Ok(Some(PaneRuntime::Plain)) })
    }

    /// The first processes of all panes in sessions of Mimir's own server
    /// here that were started in a box, by the word of that server: also of
    /// sessions an earlier run made. None where nothing is kept in boxes.
    fn boxed_processes(&self) -> Answer<'_, Result<Vec<u32>, HostError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Which of these first processes of panes are boxes that name no sender
    /// of a message any more (`docs/SPEC.md`, "Die Hand in der Box"). None
    /// where there are no boxes, or where it cannot be told.
    fn boxes_without_hand(&self, _first: Vec<u32>) -> Answer<'_, Vec<u32>> {
        Box::pin(async { Vec::new() })
    }

    /// The names of the sessions on the host, sorted; none where sessions
    /// cannot be kept.
    fn sessions(&self) -> Answer<'_, Vec<String>>;

    /// Ends a session by its name, whether a pane shows it or not. A
    /// session that is not there is gone already: that is no failure.
    fn end_session<'a>(&'a self, name: &'a str) -> Answer<'a, Result<(), HostError>>;

    /// Ends a session as [`Host::end_session`] does, and says whether tmux
    /// itself said that it ended one: `kill-session` ran and ended with
    /// status 0. `false` wherever that is not known: tmux said no (there
    /// was no session of that name, or no server), or the host has no way
    /// to tell. Only `true` lets the marks of a session a pane ran
    /// isolated in go (`core/closed.rs`; finding IK3-1 of the third
    /// review: a kill that failed was answered `Ok` and retired them).
    fn end_session_heard<'a>(&'a self, name: &'a str) -> Answer<'a, Result<bool, HostError>> {
        Box::pin(async move { self.end_session(name).await.map(|()| false) })
    }

    /// What tmux itself lists of the sessions on Mimir's own server there,
    /// for whoever has to know that the list is whole
    /// (`crate::sessions_listed`): whether a session a pane ran isolated in
    /// is still there, under whatever name. An error where nothing came of
    /// asking (no tmux, no answer in time, no connection): never "there is
    /// no such session". A host without a stricter way of its own answers
    /// from [`Host::session_details`].
    fn sessions_listed(&self) -> Answer<'_, Result<Listed, HostError>> {
        Box::pin(async move { self.session_details().await.map(Listed::of_details) })
    }

    /// The sessions on the host with when each was made and the first
    /// process of each, and the clock of the host. A host without a tmux
    /// server of Mimir's has none to tell of; that is no failure.
    fn session_details(&self) -> Answer<'_, Result<SessionDetails, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say more about its sessions")) })
    }

    /// Puts a file on the host.
    fn upload<'a>(&'a self, _from: &'a Path, _to: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Err(HostError::NotSupported("take files yet")) })
    }

    /// Reads a file on the host.
    fn read_file<'a>(&'a self, _path: &'a str) -> Answer<'a, Result<Vec<u8>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("give files yet")) })
    }

    /// Runs a command beside the sessions and gives back what it printed.
    fn run<'a>(&'a self, _command: &'a [String]) -> Answer<'a, Result<Vec<u8>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("run commands yet")) })
    }

    /// The number of the first process of a session: the one in its
    /// terminal. `None` if there is no such session.
    fn first_process<'a>(
        &'a self,
        _session: &'a str,
    ) -> Answer<'a, Result<Option<u32>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say what runs in a session")) })
    }

    /// The processes of the host, as `ps -eo pid=,ppid=,args=` prints them:
    /// number, parent and command line of each, one a line, no head line.
    /// At most [`MAX_LISTING_BYTES`]; a longer listing is cut at a line.
    fn processes(&self) -> Answer<'_, Result<String, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("list its processes")) })
    }

    /// The directory a process works in. `None` if the process is gone or
    /// the host does not tell.
    fn working_directory(&self, _process: u32) -> Answer<'_, Result<Option<String>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say where a process works")) })
    }

    /// The home of the user the panes of this host run as, and what it
    /// resolves to where that is another path: absolute paths. Empty where
    /// the host does not tell; then nobody may take a directory for one that
    /// is no home.
    fn login_homes(&self) -> Answer<'_, Result<Vec<String>, HostError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Whether `path` is a directory on the host that a program could start
    /// in right now. `None` if the host cannot tell; then the path is used
    /// as it is.
    fn is_directory<'a>(&'a self, _path: &'a str) -> Answer<'a, Option<bool>> {
        Box::pin(async { None })
    }

    /// The Git remote `origin` of a directory on the host, as
    /// `git -C <directory> remote get-url origin` prints it, without the
    /// line break. `None` if the host has no Git, the directory is no
    /// repository or has no such remote, or the directory is not an
    /// absolute path of plain text: none of that is a failure. The
    /// directory is data and never part of a script's text. At most
    /// [`crate::forge::MAX_REMOTE_BYTES`]; a longer answer is no remote.
    ///
    /// The text may hold a user and a password of the remote. It is handed
    /// to [`crate::forge::parse_remote`] and to nothing else: it is not
    /// logged, shown or sent on.
    fn remote_origin<'a>(
        &'a self,
        _directory: &'a str,
    ) -> Answer<'a, Result<Option<String>, HostError>> {
        Box::pin(async {
            Err(HostError::NotSupported(
                "say where a directory has its remote",
            ))
        })
    }

    /// Where in Git a directory on the host is: the branch, or the commit
    /// of a detached head, and the linked worktree it is in. `None` if the
    /// host has no Git, the directory is no repository or has no commit to
    /// stand on, the directory is not an absolute path of plain text, or
    /// Git says anything that does not read as [`crate::git_head`] says:
    /// none of that is a failure. The directory is data and never part of
    /// a script's text.
    fn git_head<'a>(
        &'a self,
        _directory: &'a str,
    ) -> Answer<'a, Result<Option<mimir_proto::GitHead>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say where in Git a directory is")) })
    }

    /// The top of the worktree a directory on the host is in, as an
    /// absolute path: what `git rev-parse --show-toplevel` prints there,
    /// read by [`crate::git_head::top_in`]. In a linked worktree its own
    /// directory, else that of the repository. `None` if the host has no
    /// Git, the directory is in no worktree, the directory is not an
    /// absolute path of plain text, or Git says anything else: none of that
    /// is a failure. The directory is data and never part of a script's
    /// text.
    fn git_top<'a>(&'a self, _directory: &'a str) -> Answer<'a, Result<Option<String>, HostError>> {
        Box::pin(async {
            Err(HostError::NotSupported(
                "say the top of the worktree of a directory",
            ))
        })
    }

    /// The regular files in a directory below the home of the user, in no
    /// order; none if there is no such directory. No link is followed and
    /// none is listed. At most [`MAX_LISTED_FILES`].
    fn list_files<'a>(
        &'a self,
        _directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileInfo>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("list files")) })
    }

    /// The regular files in the directories directly below a directory
    /// below the home of the user, in no order, each with the name of its
    /// directory; none if there is no such directory. As with
    /// [`Host::list_files`] only plain names are listed and no link is
    /// followed: a directory that is a link is not entered. At most
    /// [`MAX_LISTED_FILES`] in all. One answer for the sessions of all
    /// projects of an agent, which lie in one directory per project.
    fn list_files_one_below<'a>(
        &'a self,
        _directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileBelow>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("list files")) })
    }

    /// The last `most` bytes of a regular file below the home of the user,
    /// or all of it if it is shorter. `None` if there is no such file or
    /// it is no regular file; a link is not followed.
    fn read_file_end<'a>(
        &'a self,
        _file: &'a HomePath,
        _most: u64,
    ) -> Answer<'a, Result<Option<Vec<u8>>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("read files")) })
    }

    /// When the file system says a regular file below the home of the user
    /// was made, in milliseconds since the Unix epoch by the clock of the
    /// host: a time no program sets, unlike the one of the last change.
    /// `None` if there is no such file, or where the host or its file system
    /// does not say. A link is not followed.
    fn file_born_ms<'a>(
        &'a self,
        _file: &'a HomePath,
    ) -> Answer<'a, Result<Option<u64>, HostError>> {
        Box::pin(async { Ok(None) })
    }

    /// Whether a shell waits at its prompt in the terminal of the process:
    /// the process is a shell, its terminal has the group of the process in
    /// the foreground, no other process is in that group (a child or not),
    /// and the terminal is in the state a line editor sets while it waits
    /// for keys ([`shell_waits_in`]). `None` if the process is gone.
    /// `Some(false)` wherever the host cannot say it for certain: a host
    /// that cannot tell refuses, it never guesses yes.
    fn shell_waits(&self, _process: u32) -> Answer<'_, Result<Option<bool>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say whether a shell waits")) })
    }

    /// Which agent program sits at the terminal of the process, alone and
    /// reading keys ([`crate::agent_front`]). A proof and no guess:
    /// whatever cannot be seen is `InFront::Unknown`. Only this machine
    /// can say it; what a host over SSH says instead is [`Host::in_front`]
    /// (`docs/SPEC.md`, "Text und Enter an einen Agenten").
    fn agent_in_front(&self, _process: u32) -> Answer<'_, Result<InFront, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say which agent is in front")) })
    }

    /// Who leads the foreground of the terminal of the process, and whether
    /// that terminal reads keys, by the word of a host over SSH; `None`
    /// where it cannot say it for certain.
    fn in_front(&self, _process: u32) -> Answer<'_, Result<Option<Front>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say who is in front")) })
    }

    /// Which file a process of the host executes, by the word of a host over
    /// SSH; `None` where its system does not tell. On this machine that is
    /// part of the proof above.
    fn runs_file(&self, _process: u32) -> Answer<'_, Result<Option<RunsFile>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say which file a process executes")) })
    }

    /// How many bytes wait unread in the input of the terminal of the pane
    /// whose first process this is; `None` where nobody can say. Only this
    /// machine can say it. Asked before an Enter follows a text
    /// (`crate::core`, `talk_to`): none is sent while this is not zero.
    fn terminal_unread(&self, _process: u32) -> Answer<'_, Result<Option<u64>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say what its terminal holds")) })
    }

    /// How loaded the host is: the load average over one minute with the
    /// processors its system uses, and the share of its memory in use, as
    /// [`crate::host_load`] reads them. `None` if the host said nothing that
    /// reads. Asked again and again: nothing is written on the host, and on
    /// a host over SSH only the connection that stands is used.
    fn load(&self) -> Answer<'_, Result<Option<mimir_proto::HostLoad>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say how loaded it is")) })
    }

    /// The number of the shell that was started without a session with
    /// this mark in its environment ([`crate::pane_mark`]): of the
    /// processes of the login user whose environment holds exactly the
    /// mark, the one whose parent does not. `None` if there is no such
    /// process or more than one, or if the host cannot say it for certain.
    /// The mark is never shown, logged or put into a message.
    fn marked_shell<'a>(
        &'a self,
        _mark: &'a PaneMark,
    ) -> Answer<'a, Result<Option<u32>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("find a shell by its mark")) })
    }

    // The hooks of Claude Code on a host that is not this machine
    // ([`crate::remote_hooks`]). This machine has its own socket for hooks
    // (`crate::hook_server`) and none of these.

    /// The program on the host that can hand the line of a hook to a Unix
    /// socket: `perl` with `IO::Socket::UNIX`, else `python3`, by its
    /// absolute path. `None` if the host has neither.
    fn hook_sender(&self) -> Answer<'_, Result<Option<HookSender>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("send the events of hooks")) })
    }

    /// The program on the host that can run the checking hook: `perl` with
    /// `IO::Socket::UNIX` and `JSON::PP`, else `python3`, by its absolute
    /// path ("Hooks prüfen (PreToolUse)"). `None` if the host has neither.
    fn hook_checker(&self) -> Answer<'_, Result<Option<HookSender>, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("check the calls of agents")) })
    }

    /// `~/.claude/settings.json` of the login user on the host and its
    /// backup, as they are, with the home of that user. Read with a fixed
    /// script; nothing is followed but the file itself, and nothing larger
    /// than a settings file may be is read.
    fn read_claude_settings(&self) -> Answer<'_, Result<HostSettings, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("read the settings of Claude Code")) })
    }

    /// Writes `after` as `~/.claude/settings.json` of the host, or removes
    /// the file for `None`, if the file is still exactly `before` (`None`:
    /// not there). The old file goes to its backup beside it, for the user
    /// alone; a new file is the user's alone, a file that is there keeps
    /// its mode. The new one is written beside and then renamed. A link, a
    /// file of another user and a file that changed are never written.
    fn write_claude_settings<'a>(
        &'a self,
        _before: Option<&'a [u8]>,
        _after: Option<&'a [u8]>,
    ) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Err(HostError::NotSupported("write the settings of Claude Code")) })
    }

    /// Everything of Mimir's on the host beyond the settings file: its
    /// directory with every socket in it and whether somebody listens
    /// there, what stands beside the settings file, sessions on Mimir's
    /// tmux server, uploads. Asked with a script that changes nothing, over
    /// the connection that stands ([`crate::remote_hooks::inventory`]).
    fn hooks_inventory(
        &self,
    ) -> Answer<'_, Result<crate::remote_hooks::inventory::Found, HostError>> {
        Box::pin(async { Err(HostError::NotSupported("say what of Mimir stands there")) })
    }

    /// Takes away what a removal of Mimir's hooks leaves beside the
    /// settings file: sockets nobody listens on, the backup of the settings
    /// where it is the file again, a `~/.claude` that is empty then.
    fn clear_hooks_leftovers<'a>(
        &'a self,
        _clear: &'a crate::remote_hooks::inventory::Clear,
    ) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Err(HostError::NotSupported("take away what Mimir left there")) })
    }

    /// What Mimir noted beside the settings file about the rules of
    /// `permissions.deny` that stood there when it added its own
    /// ([`crate::remote_hooks::RulesMark`]). A host that cannot be asked
    /// leaves it not known: then no rule is taken.
    fn read_rules_mark(&self) -> Answer<'_, crate::remote_hooks::RulesMark> {
        Box::pin(async { crate::remote_hooks::RulesMark::NotKnown })
    }

    /// Writes that note, or takes it away.
    fn write_rules_mark(
        &self,
        _write: crate::remote_hooks::MarkWrite,
    ) -> Answer<'_, Result<(), HostError>> {
        Box::pin(async { Err(HostError::NotSupported("note whose rules stood there")) })
    }

    /// Forwards the socket of the hooks over the connection that stands,
    /// if the profile asks for it, and says how that went. On a connection
    /// where it was done or failed already, nothing is tried again: a
    /// failure is tried again only on the next connection.
    fn start_hooks(&self) -> Answer<'_, HostHooksForward> {
        Box::pin(async { HostHooksForward::Off })
    }

    /// Ends the forwarding of the socket of the hooks and removes the
    /// socket on the host; with `remove_directory` the directory of the
    /// sockets as well, if nothing else is in it.
    fn stop_hooks(&self, _remove_directory: bool) -> Answer<'_, ()> {
        Box::pin(async {})
    }

    /// What the host knows of its hooks right now, without asking it.
    fn hooks_state(&self) -> HooksState {
        HooksState::default()
    }

    /// Forwards a port of this machine, on 127.0.0.1 only, to a port the
    /// host reaches, over the connection that stands (`docs/SPEC.md`,
    /// "Port-Weiterleitung"). Never makes a connection for it: without one
    /// it is refused. The forward lives as long as that connection.
    fn add_forward<'a>(
        &'a self,
        _forward: &'a PortForward,
    ) -> Answer<'a, Result<(), ForwardProblem>> {
        Box::pin(async { Err(ForwardProblem::NotSupported) })
    }

    /// Ends the forward that listens on this port here.
    fn remove_forward(&self, _local_port: u16) -> Answer<'_, Result<(), ForwardProblem>> {
        Box::pin(async { Err(ForwardProblem::NotForwarded) })
    }

    /// The forwards that stand, by the port here. One whose connection is
    /// gone is not among them.
    fn forwards(&self) -> Answer<'_, Vec<PortForward>> {
        Box::pin(async { Vec::new() })
    }

    /// Ends every forward of the host.
    fn end_forwards(&self) -> Answer<'_, ()> {
        Box::pin(async {})
    }
}

/// What a host knows of the hooks of Claude Code on it right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HooksState {
    pub forward: HostHooksForward,
    /// The sender, once it was asked for.
    pub sender: Option<HookSender>,
    /// The path of the socket on the host while it is forwarded: what the
    /// panes of the host get as `MIMIR_HOOK_SOCKET`.
    pub socket: Option<String>,
    /// Lines dropped by the limits since the socket was forwarded.
    pub dropped: u64,
    /// Lines of events since the socket was forwarded, by whether they
    /// named a session.
    pub lines: mimir_proto::HostLines,
    /// The checker of the host, once it was asked for.
    pub checker: Option<HookSender>,
    /// The host's `timeout` fails as the shell around the checker runs it
    /// (an old busybox without `-k`): every checked call asks.
    pub deadline_refused: bool,
}

impl Default for HooksState {
    fn default() -> Self {
        Self {
            forward: HostHooksForward::Off,
            sender: None,
            socket: None,
            dropped: 0,
            lines: mimir_proto::HostLines::default(),
            checker: None,
            deadline_refused: false,
        }
    }
}

impl HooksState {
    /// Whether events reach Mimir: forwarded, with a sender on the host.
    pub fn active(&self) -> bool {
        self.forward == HostHooksForward::Up && self.sender.is_some() && self.socket.is_some()
    }
}

/// This machine: programs in a terminal of their own, or in a session of
/// Mimir's own tmux server, which never is the one the user works with.
pub struct LocalHost {
    shell: PathBuf,
    tmux: TmuxServer,
    /// The gate of that tmux server: every client of it and every end of a
    /// session there keeps to it.
    gate: Arc<ServerGate>,
    environment: Vec<(String, Option<String>)>,
    /// The home directory of the user. Files are listed and read below it
    /// and nowhere else; without it none are.
    home: Option<PathBuf>,
    /// What makes the boxes of the panes; without it there are none.
    boxes: Option<Arc<Boxes>>,
}

impl LocalHost {
    /// `shell` is the program of a pane opened without a command;
    /// `environment` says where the environment of the programs differs
    /// from the one of this process (a value, or `None` to take a variable
    /// away).
    pub fn new(
        shell: PathBuf,
        tmux: TmuxServer,
        environment: Vec<(String, Option<String>)>,
    ) -> Self {
        Self {
            shell,
            gate: ServerGate::local(&tmux.socket),
            tmux,
            environment,
            home: None,
            boxes: None,
        }
    }

    /// Tells the host what makes the boxes of its panes. Without it the host
    /// has no program for them, and a pane that is wanted in one is refused.
    pub fn boxes(mut self, boxes: Arc<Boxes>) -> Self {
        self.boxes = Some(boxes);
        self
    }

    /// The command line of a program in what it runs in. An error, and never
    /// the program alone, where a box cannot be written down.
    fn in_runtime(&self, program: Vec<String>, runs_in: RunsIn) -> Result<Vec<String>, HostError> {
        match runs_in.runtime {
            PaneRuntime::Plain => Ok(program),
            PaneRuntime::Box => self
                .boxes
                .as_ref()
                .ok_or(WhyNoBox::NoProgram)
                .and_then(|boxes| boxes.command(program))
                .map_err(HostError::NoBox),
        }
    }

    /// Tells the host where the home directory of the user is. Without it
    /// the host lists and reads no file ([`Host::list_files`],
    /// [`Host::read_file_end`]) and says that it cannot.
    pub fn home(mut self, home: PathBuf) -> Self {
        self.home = Some(home);
        self
    }

    /// The variables every program of a pane gets, apart from the name of
    /// the terminal.
    ///
    /// The mark of the pane and the socket for hooks are those of this
    /// pane or none: what a Mimir around this one put there (Mimir in a
    /// pane of Mimir) is taken away, so that no hook reaches the other.
    fn pane_environment(&self, hooks: Option<&PaneHooks>) -> Vec<(String, Option<String>)> {
        let mut environment = self.environment.clone();
        for (name, value) in [
            ("COLORTERM", "truecolor"),
            ("TERM_PROGRAM", "mimir"),
            ("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION")),
        ] {
            environment.push((name.to_owned(), Some(value.to_owned())));
        }
        let mark = hooks.map(|hooks| hooks.mark.as_str().to_owned());
        // A path that is no text cannot be handed on: no hooks then.
        let socket = hooks
            .and_then(|hooks| hooks.socket.as_deref())
            .and_then(Path::to_str)
            .map(str::to_owned);
        environment.push((crate::pane_mark::VARIABLE.to_owned(), mark));
        environment.push((crate::hooks::SOCKET_VARIABLE.to_owned(), socket));
        // `mimir mcp` in the pane reaches this instance, not the one a
        // Mimir around this one said.
        environment.push((
            crate::instance::VARIABLE.to_owned(),
            crate::instance::current().name().map(str::to_owned),
        ));
        // The key of an AI client is that client's alone: one this process
        // was started with would reach every program of every pane.
        environment.push((crate::client_keys::KEY_VARIABLE.to_owned(), None));
        environment
    }

    /// A tmux command line for Mimir's own server, without the user's
    /// configuration. It asks a server that runs and starts none.
    fn tmux(&self, arguments: &[&str]) -> tokio::process::Command {
        let mut tmux = tokio::process::Command::new(&self.tmux.program);
        match &self.tmux.socket {
            TmuxSocket::Name(name) => tmux.arg("-L").arg(name),
            TmuxSocket::Path(path) => tmux.arg("-S").arg(path),
        };
        tmux.args(["-f", "/dev/null"])
            .args(arguments)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        tmux
    }

    /// Opens a program of a pane, with the variables for hooks if there
    /// are any.
    fn open_here(
        &self,
        spec: SessionSpec,
        hooks: Option<&PaneHooks>,
        runs_in: RunsIn,
    ) -> Result<Session, HostError> {
        if spec.command.as_ref().is_some_and(Vec::is_empty) {
            return Err(HostError::Invalid("the command is empty".to_owned()));
        }
        let mut spec = spec;
        // Without a directory a program starts at home.
        spec.directory = spec.directory.or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|home| home.is_dir())
        });
        // The user's shell of an isolated pane keeps its history in no
        // file: the shell of the settings behind the words that say so.
        if spec.isolated && spec.command.is_none() {
            let shell = self.shell.to_string_lossy().into_owned();
            let words = before_shell(true).iter().map(|word| (*word).to_owned());
            spec.command = Some(words.chain([shell]).collect());
        }
        // The box stands outermost: what gives the program its limit for
        // core files back belongs to the program.
        if runs_in.runtime == PaneRuntime::Box {
            let program = spec
                .command
                .unwrap_or_else(|| vec![self.shell.to_string_lossy().into_owned()]);
            let program = crate::harden::program_with_core_limit(program);
            spec.command = Some(self.in_runtime(program, runs_in)?);
        }
        let opened = match spec.session.clone() {
            Some(session) => self.open_in_tmux(&session, spec, hooks, runs_in),
            None => self.open_plain(spec, hooks, runs_in),
        }?;
        Ok(opened.running_in(runs_in))
    }

    fn open_plain(
        &self,
        spec: SessionSpec,
        hooks: Option<&PaneHooks>,
        runs_in: RunsIn,
    ) -> Result<Session, HostError> {
        let mut process = match spec.command.as_deref() {
            Some([program, arguments @ ..]) => arguments
                .iter()
                .fold(PtyCommand::new(program), |process, argument| {
                    process.arg(argument)
                }),
            _ => PtyCommand::new(&self.shell),
        };
        for (name, value) in self.pane_environment(hooks) {
            process = match value {
                Some(value) => process.env(name, value),
                None => process.env_remove(name),
            };
        }
        process = process.env("TERM", "xterm-256color");
        if let Some(directory) = spec.directory {
            process = process.current_dir(directory);
        }
        let (pty, events) = Pty::spawn(process, spec.size)
            .map_err(|failure| HostError::Spawn(failure.to_string()))?;
        // The user's own programs dump core as they did before Mimir set
        // its own limit to 0 (`crate::harden`). In a box they were given
        // theirs with the command.
        let plain = runs_in.runtime == PaneRuntime::Plain;
        if let Some(pid) = pty.process_id().filter(|_| plain) {
            crate::harden::give_back_core_limit(pid);
        }
        Ok(Session::new(Backend::Pty(pty), events))
    }

    /// Whether tmux says that this session runs. Waits for it: not for the
    /// core's own task.
    fn has_session(&self, session: &str) -> bool {
        if check_session(session).is_err() {
            return false;
        }
        let mut tmux = std::process::Command::new(&self.tmux.program);
        match &self.tmux.socket {
            TmuxSocket::Name(name) => tmux.arg("-L").arg(name),
            TmuxSocket::Path(path) => tmux.arg("-S").arg(path),
        };
        tmux.args(["-f", "/dev/null", "has-session", "-t"])
            .arg(format!("={session}"))
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::spawn::start_blocking(&mut tmux)
            .and_then(|mut asked| asked.wait())
            .is_ok_and(|status| status.success())
    }

    /// Enters a session that runs. One that ended meanwhile is not made anew.
    fn enter_tmux(&self, session: &str, size: PtySize) -> Result<Session, HostError> {
        let mut tmux = TmuxCommand::new(session, Arc::clone(&self.gate))
            .tmux_program(&self.tmux.program)
            .only_enter();
        tmux = match &self.tmux.socket {
            TmuxSocket::Name(name) => tmux.socket_name(name.clone()),
            TmuxSocket::Path(path) => tmux.socket_path(path),
        };
        let (tmux, events) = spawn_tmux(tmux, size)?;
        Ok(Session::new(Backend::Tmux(tmux), events))
    }

    fn open_in_tmux(
        &self,
        session: &str,
        spec: SessionSpec,
        hooks: Option<&PaneHooks>,
        runs_in: RunsIn,
    ) -> Result<Session, HostError> {
        let shell = self.shell.to_string_lossy().into_owned();
        let program = spec.command.unwrap_or_else(|| vec![shell]);
        let program = match runs_in.runtime {
            // The user's own limit for core files (`crate::harden`).
            PaneRuntime::Plain => crate::harden::program_with_core_limit(program),
            // Within the box already.
            PaneRuntime::Box => program,
        };
        let mut tmux = TmuxCommand::new(session, Arc::clone(&self.gate))
            .tmux_program(&self.tmux.program)
            .program(program)
            .history_limit(spec.scrollback);
        tmux = match &self.tmux.socket {
            TmuxSocket::Name(name) => tmux.socket_name(name.clone()),
            TmuxSocket::Path(path) => tmux.socket_path(path),
        };
        // The name of the terminal is tmux's to set inside its sessions.
        for (name, value) in self.pane_environment(hooks) {
            tmux = match value {
                Some(value) => tmux.env(name, value),
                None => tmux.env_remove(name),
            };
        }
        if let Some(directory) = spec.directory {
            tmux = tmux.current_dir(directory);
        }
        let (tmux, events) = spawn_tmux(tmux, spec.size)?;
        Ok(Session::new(Backend::Tmux(tmux), events))
    }
}

fn spawn_tmux(
    command: TmuxCommand,
    size: PtySize,
) -> Result<(Tmux, mpsc::Receiver<PtyEvent>), HostError> {
    Tmux::spawn(command, size).map_err(|failure| match failure {
        TmuxError::NotFound { .. } | TmuxError::Spawn { .. } => {
            HostError::Spawn(failure.to_string())
        }
        _ => HostError::Invalid(failure.to_string()),
    })
}

impl Host for LocalHost {
    /// The home the program was told (`$HOME`, which is what a shell on
    /// this machine means by "~").
    fn home_directory(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    fn name(&self) -> String {
        std::fs::read_to_string("/proc/sys/kernel/hostname")
            .ok()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "localhost".to_owned())
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        Box::pin(async move {
            // Sessions are kept by tmux: without it nothing is taken up
            // again.
            let mut tmux = tokio::process::Command::new(&self.tmux.program);
            tmux.arg("-V")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let resume = matches!(
                timeout(TMUX_PATIENCE, spawn::status(&mut tmux)).await,
                Ok(Ok(status)) if status.success()
            );
            Capabilities {
                resume,
                // The system itself is asked what runs on it.
                processes: true,
                // Only below the home directory of the user, and only if
                // the host was told where that is.
                read_files: self.home.is_some(),
                // A program on this machine gets the mark of its pane and
                // the socket of the hooks in its environment
                // (`open_with_hooks`); whether the core serves that socket
                // is the core's to add.
                hooks: true,
                // The rest is not built for this machine.
                ..Capabilities::default()
            }
        })
    }

    fn open(&self, spec: SessionSpec) -> Result<Session, HostError> {
        self.open_here(spec, None, RunsIn::plainly(PaneRuntime::Plain))
    }

    fn open_with_hooks(&self, spec: SessionSpec, hooks: &PaneHooks) -> Result<Session, HostError> {
        self.open_here(spec, Some(hooks), RunsIn::plainly(PaneRuntime::Plain))
    }

    /// Tried once in a run, away from the runtime.
    fn can_box(&self) -> Answer<'_, Result<(), WhyNoBox>> {
        let boxes = self.boxes.clone();
        Box::pin(async move {
            let Some(boxes) = boxes else {
                return Err(WhyNoBox::NoProgram);
            };
            tokio::task::spawn_blocking(move || boxes.can())
                .await
                .unwrap_or(Err(WhyNoBox::Unknown))
        })
    }

    /// Starts programs, and the first time a box that is only tried: not for
    /// the core's own task.
    fn open_in(
        &self,
        spec: SessionSpec,
        hooks: Option<&PaneHooks>,
        wanted: Wanted,
    ) -> Result<Session, HostError> {
        let runs_in = wanted.with(|| match &self.boxes {
            Some(boxes) => boxes.can(),
            None => Err(WhyNoBox::NoProgram),
        });
        match (runs_in, &wanted, &spec.session) {
            (Ok(runs_in), ..) => self.open_here(spec, hooks, runs_in),
            // A session that runs already starts nothing: what it runs in was
            // settled when it was made, and nobody may lose sight of it for a
            // box it does not need.
            (Err(HostError::NoBox(_)), Wanted::AsSet(_), Some(session))
                if self.has_session(session) =>
            {
                let session = session.clone();
                let runs_in = RunsIn::plainly(PaneRuntime::Box);
                let entered = self.enter_tmux(&session, spec.size)?;
                Ok(entered.running_in(runs_in))
            }
            (Err(refused), ..) => Err(refused),
        }
    }

    /// By the command tmux says it started the pane with. A pane of which
    /// that cannot be read as a box counts as one without.
    fn runtime_of<'a>(
        &'a self,
        session: &'a str,
    ) -> Answer<'a, Result<Option<PaneRuntime>, HostError>> {
        Box::pin(async move {
            check_session(session).map_err(|failure| HostError::Invalid(failure.to_string()))?;
            let target = format!("={session}:");
            let mut tmux = self.tmux(&["list-panes", "-s", "-t", &target, "-F", ASKED_OF_TMUX]);
            match timeout(TMUX_PATIENCE, spawn::output(&mut tmux)).await {
                Ok(Ok(output)) if output.status.success() => {
                    let said = String::from_utf8_lossy(&output.stdout);
                    Ok(Some(if all_in_boxes(&said) {
                        PaneRuntime::Box
                    } else {
                        PaneRuntime::Plain
                    }))
                }
                Ok(_) => Ok(None),
                Err(_) => Err(HostError::Spawn("tmux did not answer in time".to_owned())),
            }
        })
    }

    fn boxed_processes(&self) -> Answer<'_, Result<Vec<u32>, HostError>> {
        Box::pin(async move {
            let asked = format!("{ASKED_OF_TMUX} #{{pane_pid}}");
            let mut tmux = self.tmux(&["list-panes", "-a", "-F", &asked]);
            match timeout(TMUX_PATIENCE, spawn::output(&mut tmux)).await {
                Ok(Ok(output)) if output.status.success() => {
                    Ok(boxed_among(&String::from_utf8_lossy(&output.stdout)))
                }
                // No server, no tmux: no pane.
                Ok(_) => Ok(Vec::new()),
                Err(_) => Err(HostError::Spawn("tmux did not answer in time".to_owned())),
            }
        })
    }

    fn boxes_without_hand(&self, first: Vec<u32>) -> Answer<'_, Vec<u32>> {
        Box::pin(async move {
            let without = on_disk(move || Ok(boxes_without_hand(&first))).await;
            without.unwrap_or_default()
        })
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async move {
            let mut tmux = self.tmux(&["list-sessions", "-F", "#{session_name}"]);
            let output = match timeout(TMUX_PATIENCE, spawn::output(&mut tmux)).await {
                Ok(Ok(output)) if output.status.success() => output,
                // No server, no tmux: no sessions.
                _ => return Vec::new(),
            };
            let mut sessions: Vec<String> = String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect();
            sessions.sort();
            sessions
        })
    }

    fn end_session<'a>(&'a self, name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async move { self.end_session_heard(name).await.map(|_| ()) })
    }

    fn end_session_heard<'a>(&'a self, name: &'a str) -> Answer<'a, Result<bool, HostError>> {
        Box::pin(async move {
            // The name goes into a tmux target: only a plain one may.
            check_session(name).map_err(|failure| HostError::Invalid(failure.to_string()))?;
            let target = format!("={name}");
            // Not while a client of this program signs on to the server:
            // tmux 3.3a can crash then and take every session with it. The
            // gate is held until tmux has answered.
            let _ending = self.gate.ending().await;
            let mut tmux = self.tmux(&["kill-session", "-t", &target]);
            tmux.stdout(Stdio::null());
            // tmux says no when the session or the server is not there:
            // then it is gone already, which is what was asked for. Only
            // status 0 says that tmux ended a session of that name.
            match timeout(TMUX_PATIENCE, spawn::status(&mut tmux)).await {
                Ok(ended) => Ok(ended.is_ok_and(|status| status.success())),
                Err(_) => Err(HostError::Spawn("tmux did not answer in time".to_owned())),
            }
        })
    }

    /// Asked of Mimir's own tmux server, which keeps the sessions. Without
    /// tmux or without its server there is no session, and so no process.
    fn first_process<'a>(&'a self, session: &'a str) -> Answer<'a, Result<Option<u32>, HostError>> {
        Box::pin(async move {
            // The name goes into a tmux target: only a plain one may.
            check_session(session).map_err(|failure| HostError::Invalid(failure.to_string()))?;
            // `=` and `:`: this session and no other whose name starts
            // like it. Of its panes the first one is the one Mimir made.
            let target = format!("={session}:");
            let mut tmux = self.tmux(&["list-panes", "-s", "-t", &target, "-F", "#{pane_pid}"]);
            match timeout(TMUX_PATIENCE, spawn::output(&mut tmux)).await {
                Ok(Ok(output)) if output.status.success() => Ok(process_number(&output.stdout)),
                // tmux says no when the session or the server is not
                // there, and without tmux there is neither.
                Ok(_) => Ok(None),
                Err(_) => Err(HostError::Spawn("tmux did not answer in time".to_owned())),
            }
        })
    }

    fn processes(&self) -> Answer<'_, Result<String, HostError>> {
        Box::pin(async move {
            let mut ps = tokio::process::Command::new(crate::helpers::path_of("ps"));
            ps.args(["-eo", "pid=,ppid=,args="])
                // The same columns and signs whatever language the user
                // reads.
                .env("LC_ALL", "C")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let mut child = spawn::start(&mut ps)
                .map_err(|failure| HostError::Spawn(format!("cannot start ps: {failure}")))?;
            let Some(mut stdout) = child.stdout.take() else {
                return Err(HostError::Spawn("ps has no output to read".to_owned()));
            };
            let reading = async {
                let mut listed = Vec::new();
                // One byte more than is handed over says that there is
                // more.
                let limit = MAX_LISTING_BYTES as u64 + 1;
                let _ = (&mut stdout).take(limit).read_to_end(&mut listed).await;
                // The rest of a listing that is too long is not read, and
                // how `ps` ends when nobody reads it says nothing.
                let ended = if listed.len() > MAX_LISTING_BYTES {
                    None
                } else {
                    Some(child.wait().await)
                };
                (listed, ended)
            };
            let read = timeout(LISTING_PATIENCE, reading).await;
            let Ok((listed, ended)) = read else {
                // It is not left running behind the answer.
                let _ = child.kill().await;
                return Err(HostError::Spawn("ps did not answer in time".to_owned()));
            };
            match ended {
                None => {
                    let _ = child.kill().await;
                }
                Some(Ok(status)) if status.success() => {}
                // Without a code a signal ended it.
                Some(Ok(status)) => return Err(HostError::Failed(status.code().unwrap_or(-1))),
                Some(Err(failure)) => {
                    return Err(HostError::Spawn(format!("ps did not end: {failure}")))
                }
            }
            Ok(listing(&listed))
        })
    }

    /// What the system itself says of the process. It says nothing of one
    /// that is gone or that is another user's. Of the box of a pane it is
    /// asked for the program in it: the box itself works nowhere.
    fn working_directory(&self, process: u32) -> Answer<'_, Result<Option<String>, HostError>> {
        Box::pin(async move {
            let inside = on_disk(move || Ok(program_of_pane(process))).await?;
            let Some(process) = inside.map(|pane| pane.program) else {
                return Ok(None);
            };
            let link = tokio::fs::read_link(format!("/proc/{process}/cwd")).await;
            Ok(link
                .ok()
                .and_then(|directory| directory_text(directory.as_os_str().as_bytes())))
        })
    }

    /// The home this program was told, which its shells get too.
    fn login_homes(&self) -> Answer<'_, Result<Vec<String>, HostError>> {
        Box::pin(async move {
            let Some(home) = self.home.clone() else {
                return Ok(Vec::new());
            };
            let resolved = tokio::fs::canonicalize(&home).await.ok();
            Ok(homes_of(
                [Some(home), resolved]
                    .into_iter()
                    .flatten()
                    .filter_map(|home| directory_text(home.as_os_str().as_bytes())),
            ))
        })
    }

    /// Asked of the system: a directory that cannot be looked at is none a
    /// program could start in either.
    fn is_directory<'a>(&'a self, path: &'a str) -> Answer<'a, Option<bool>> {
        Box::pin(async move {
            let found = tokio::fs::metadata(path).await;
            Some(found.is_ok_and(|found| found.is_dir()))
        })
    }

    /// Asked of Mimir's own tmux server with a fixed command and read all
    /// or nothing (`crate::sessions_listed::parse`). tmux that could not be
    /// started and tmux that did not answer are errors; what it means that
    /// tmux ran and said no is read from its own words
    /// (`crate::sessions_listed::refusal`).
    fn sessions_listed(&self) -> Answer<'_, Result<Listed, HostError>> {
        Box::pin(async move {
            let mut tmux = self.tmux(&[
                "list-panes",
                "-a",
                "-F",
                crate::sessions_listed::LINE_FORMAT,
            ]);
            tmux.stderr(Stdio::piped());
            let output = match timeout(TMUX_PATIENCE, spawn::output(&mut tmux)).await {
                Ok(Ok(output)) => output,
                // No program of that name, and not one that could not be
                // started just now; and no server it left behind.
                Ok(Err(error))
                    if error.kind() == std::io::ErrorKind::NotFound
                        && self.tmux.socket.is_nowhere() =>
                {
                    return Ok(Listed::NotInstalled)
                }
                Ok(Err(_)) => return Err(HostError::NotSupported("list its sessions")),
                Err(_) => return Err(HostError::Spawn("tmux did not answer in time".to_owned())),
            };
            if !output.status.success() {
                return Ok(crate::sessions_listed::refusal(&output.stderr));
            }
            crate::sessions_listed::parse(&output.stdout).ok_or_else(|| {
                HostError::Invalid("tmux listed its sessions in no form Mimir reads".to_owned())
            })
        })
    }

    /// Asked of Mimir's own tmux server with a fixed command, and read as
    /// strictly as the answer of a host (`parse_session_details`), with
    /// the clock of this machine in front. Without a server there is no
    /// session; without tmux, and where it says no for another reason,
    /// nothing can be said.
    fn session_details(&self) -> Answer<'_, Result<SessionDetails, HostError>> {
        Box::pin(async move {
            let mut tmux = self.tmux(&[
                "list-panes",
                "-a",
                "-F",
                "#{session_name}|#{session_created}|#{pane_pid}|#{session_attached}",
            ]);
            tmux.stderr(Stdio::piped());
            let output = match timeout(TMUX_PATIENCE, spawn::output(&mut tmux)).await {
                Ok(Ok(output)) => output,
                Ok(Err(_)) => return Err(HostError::NotSupported("say more about its sessions")),
                Err(_) => return Err(HostError::Spawn("tmux did not answer in time".to_owned())),
            };
            // Only tmux's own word that nobody listens there is "no session";
            // any other "no" says nothing about the sessions.
            if !output.status.success() {
                return match crate::sessions_listed::refusal(&output.stderr) {
                    Listed::NoServer | Listed::NoSocket => Ok(SessionDetails::default()),
                    _ => Err(HostError::Invalid(
                        "tmux did not say which sessions it has".to_owned(),
                    )),
                };
            }
            let now = std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| HostError::Invalid("the clock of this machine is before 1970".into()))?
                .as_secs();
            let mut answer = format!("{now}\n").into_bytes();
            answer.extend_from_slice(&output.stdout);
            crate::sessions_on_host::parse_session_details(&answer).ok_or_else(|| {
                HostError::Invalid("tmux told of its sessions in no form Mimir reads".to_owned())
            })
        })
    }

    /// Read from `/proc` of this machine: the process, every process in
    /// the foreground group of its terminal, and the state of that
    /// terminal ([`shell_listing`]).
    fn shell_waits(&self, process: u32) -> Answer<'_, Result<Option<bool>, HostError>> {
        Box::pin(async move {
            // The shell in the box of the pane, not the box. A box whose
            // program is not known waits for nothing.
            let listed = move || {
                // Bounded: a terminal is opened, and what a program without a
                // box calls one may never answer.
                Ok(crate::lineage::bounded(move || {
                    let pane = program_of_pane(process)?;
                    Some(shell_listing(pane.program, &pane.terminals))
                }))
            };
            let told = on_disk(listed).await?;
            Ok(told.map_or(Some(false), |told| shell_waits_in(&told)))
        })
    }

    /// Read from `/proc` of this machine, of the program in the box of the
    /// pane where it has one. Bounded, and in a place of the pane's own: it
    /// looks at what the programs there have open.
    fn agent_in_front(&self, process: u32) -> Answer<'_, Result<InFront, HostError>> {
        Box::pin(async move {
            let look = move || {
                Ok(crate::lineage::bounded_in(process, move || {
                    let pane = program_of_pane(process)?;
                    crate::agent_front::look(pane.program, &pane.terminals)
                }))
            };
            Ok(on_disk(look).await?.unwrap_or_default())
        })
    }

    /// Asked of the terminal the proof above is about, and bounded as it is.
    fn terminal_unread(&self, process: u32) -> Answer<'_, Result<Option<u64>, HostError>> {
        Box::pin(async move {
            let look = move || {
                Ok(crate::lineage::bounded_in(process, move || {
                    let pane = program_of_pane(process)?;
                    crate::agent_front::unread(pane.program, &pane.terminals)
                }))
            };
            on_disk(look).await
        })
    }

    /// Read from this machine's own files, the same files a host over SSH
    /// reads, and held to the same rules.
    fn load(&self) -> Answer<'_, Result<Option<mimir_proto::HostLoad>, HostError>> {
        Box::pin(async move {
            let told = on_disk(|| Ok(crate::host_load::told_here())).await?;
            Ok(crate::host_load::load_in(&told))
        })
    }

    /// Runs `git` itself, without a shell: the directory is one argument
    /// of its own. It is given a few seconds and never asks a question.
    fn remote_origin<'a>(
        &'a self,
        directory: &'a str,
    ) -> Answer<'a, Result<Option<String>, HostError>> {
        Box::pin(async move {
            let Some(directory) = directory_text(directory.as_bytes()) else {
                return Ok(None);
            };
            // A remote and the line break after it; more is no remote.
            let most = crate::forge::MAX_REMOTE_BYTES + 1;
            let told = git_said_within(&directory, &["remote", "get-url", "origin"], most).await?;
            // No Git, no repository, no such remote: no remote.
            Ok(told.as_deref().and_then(remote_text))
        })
    }

    /// Asks `git` itself, without a shell, as for the remote: where the
    /// repository keeps its data, and what is checked out. What it says is
    /// put into the lines every host tells and read from there, so that
    /// this machine is held to the same rules as any host.
    fn git_head<'a>(
        &'a self,
        directory: &'a str,
    ) -> Answer<'a, Result<Option<mimir_proto::GitHead>, HostError>> {
        Box::pin(async move {
            let Some(directory) = directory_text(directory.as_bytes()) else {
                return Ok(None);
            };
            let Some(data) = git_said(&directory, &["rev-parse", "--absolute-git-dir"]).await?
            else {
                return Ok(None);
            };
            let at = match git_said(&directory, &["symbolic-ref", "-q", "--short", "HEAD"]).await? {
                Some(branch) => [b"branch ".as_slice(), branch.as_slice()].concat(),
                // No branch: the commit the head stands on, if there is one.
                None => {
                    let commit = ["rev-parse", "-q", "--verify", "--short", "HEAD"];
                    match git_said(&directory, &commit).await? {
                        Some(commit) => [b"detached ".as_slice(), commit.as_slice()].concat(),
                        None => return Ok(None),
                    }
                }
            };
            let data = data.strip_suffix(b"\n").unwrap_or(&data[..]);
            let Some(data) = directory_text(data) else {
                return Ok(None);
            };
            // The data of a linked worktree name the data of the repository
            // they belong to; those of the main worktree do not.
            let data = Path::new(&data);
            let linked = tokio::fs::metadata(data.join("commondir"))
                .await
                .is_ok_and(|found| found.is_file());
            let mut told = if linked {
                let name = data.file_name().map(OsStrExt::as_bytes).unwrap_or_default();
                [b"worktree ".as_slice(), name, b"\n".as_slice()].concat()
            } else {
                b"main\n".to_vec()
            };
            told.extend_from_slice(&at);
            Ok(crate::git_head::head_in(&told))
        })
    }

    /// Asks `git` itself, without a shell, as for the branch.
    fn git_top<'a>(&'a self, directory: &'a str) -> Answer<'a, Result<Option<String>, HostError>> {
        Box::pin(async move {
            let Some(directory) = directory_text(directory.as_bytes()) else {
                return Ok(None);
            };
            let top = ["rev-parse", "--show-toplevel"];
            let told = git_said_within(&directory, &top, crate::git_head::MAX_TOP_BYTES).await?;
            Ok(told.as_deref().and_then(crate::git_head::top_in))
        })
    }

    fn list_files<'a>(
        &'a self,
        directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileInfo>, HostError>> {
        Box::pin(async move {
            let Some(home) = self.home.clone() else {
                return Err(HostError::NotSupported("list files"));
            };
            let names = directory.names().to_vec();
            on_disk(move || list_below(&home, &names)).await
        })
    }

    fn list_files_one_below<'a>(
        &'a self,
        directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileBelow>, HostError>> {
        Box::pin(async move {
            let Some(home) = self.home.clone() else {
                return Err(HostError::NotSupported("list files"));
            };
            let names = directory.names().to_vec();
            on_disk(move || list_one_below(&home, &names)).await
        })
    }

    fn read_file_end<'a>(
        &'a self,
        file: &'a HomePath,
        most: u64,
    ) -> Answer<'a, Result<Option<Vec<u8>>, HostError>> {
        Box::pin(async move {
            let Some(home) = self.home.clone() else {
                return Err(HostError::NotSupported("read files"));
            };
            let names = file.names().to_vec();
            on_disk(move || read_end_below(&home, &names, most)).await
        })
    }

    fn file_born_ms<'a>(
        &'a self,
        file: &'a HomePath,
    ) -> Answer<'a, Result<Option<u64>, HostError>> {
        Box::pin(async move {
            let Some(home) = self.home.clone() else {
                return Ok(None);
            };
            let names = file.names().to_vec();
            on_disk(move || {
                let found = below(&home, &names)?;
                Ok(found.and_then(|(_, metadata)| born_ms(&metadata)))
            })
            .await
        })
    }
}

/// How long `git` gets to say where a directory has its remote.
const REMOTE_PATIENCE: Duration = Duration::from_secs(5);

/// What `git -C <directory>` with these arguments printed, if it ended
/// well within [`REMOTE_PATIENCE`] and printed no more than
/// [`crate::git_head::MAX_HEAD_BYTES`]. `None` if this machine has no Git,
/// Git said no, or it printed more. It never asks a question, and it looks
/// where the directory is, not where Mimir's own environment points.
async fn git_said(directory: &str, arguments: &[&str]) -> Result<Option<Vec<u8>>, HostError> {
    git_said_within(directory, arguments, crate::git_head::MAX_HEAD_BYTES).await
}

/// Git, asked about a directory: the one way Mimir starts it on this
/// machine (`docs/SPEC.md`, "Wie Mimir Programme startet"; the scripts for
/// a host say the same, `crate::ssh`).
///
/// The directory may hold a repository of somebody else's, whose own
/// configuration can name programs. None of them may start for a question
/// of Mimir's:
///
/// - `core.fsmonitor` (a program asked for changed files), `core.hooksPath`
///   and the pager are switched off on the command line, which wins over
///   the configuration of the repository.
/// - Nothing is fetched: in a partial clone Git asks the remote for an
///   object that is missing, and the remote of a repository can name a
///   program (`remote.<name>.uploadpack`, `core.sshCommand`, `ext::`).
///   `GIT_NO_LAZY_FETCH` says so to a Git from 2.45 on; for an older one
///   `GIT_ALLOW_PROTOCOL` names no protocol there is, which wins over
///   every `protocol.*.allow` of a configuration.
/// - Nothing is written (`GIT_OPTIONAL_LOCKS`, as `--no-optional-locks`,
///   which a Git before 2.15 would not take as an option), and nothing is
///   asked.
///
/// The questions themselves are `remote get-url`, `rev-parse` and
/// `symbolic-ref`: they read the configuration and the references. None
/// of them reads the index, filters or shows a file, signs, or merges, so
/// no `filter.*`, `diff.*`, `gpg.*` or `merge.*` of a repository is used,
/// and an alias never stands in the place of a command Git has.
fn git_in(directory: &str, arguments: &[&str]) -> tokio::process::Command {
    let mut git = tokio::process::Command::new(crate::helpers::path_of("git"));
    git.args(["--no-pager", "-c", "core.fsmonitor=false"])
        .args(["-c", "core.hooksPath=/dev/null", "-C"])
        .arg(directory)
        .args(arguments)
        // The same words whatever language the user reads, and no question
        // on a terminal that is not there.
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "none")
        // Where Git looks is the directory, not what Mimir's own
        // environment says.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    git
}

/// [`git_said`], taking up to `most` bytes of what Git prints.
async fn git_said_within(
    directory: &str,
    arguments: &[&str],
    most: usize,
) -> Result<Option<Vec<u8>>, HostError> {
    let mut git = git_in(directory, arguments);
    let mut child = match spawn::start(&mut git) {
        Ok(child) => child,
        Err(failure) if failure.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(failure) => return Err(HostError::Spawn(format!("cannot start git: {failure}"))),
    };
    let Some(mut stdout) = child.stdout.take() else {
        return Err(HostError::Spawn("git has no output to read".to_owned()));
    };
    let reading = async {
        let mut told = Vec::new();
        // One byte more than is taken says that there is more.
        let _ = (&mut stdout)
            .take(most as u64 + 1)
            .read_to_end(&mut told)
            .await;
        let ended = if told.len() > most {
            None
        } else {
            Some(child.wait().await)
        };
        (told, ended)
    };
    let Ok((told, ended)) = timeout(REMOTE_PATIENCE, reading).await else {
        // It is not left running behind the answer.
        let _ = child.kill().await;
        return Err(HostError::Spawn("git did not answer in time".to_owned()));
    };
    match ended {
        None => {
            let _ = child.kill().await;
            Ok(None)
        }
        Some(Ok(status)) if status.success() => Ok(Some(told)),
        Some(_) => Ok(None),
    }
}
/// How long `ps` gets to list the processes of this machine.
const LISTING_PATIENCE: Duration = Duration::from_secs(10);
/// The most entries of a directory that one listing looks at. Only regular
/// files with plain names are listed; this keeps a directory full of other
/// things from being gone through without end.
const MAX_SEEN_ENTRIES: usize = 10 * MAX_LISTED_FILES;
/// The longest path of a directory that a host tells: what Linux takes for
/// a path.
pub(crate) const MAX_DIRECTORY_BYTES: usize = 4096;

/// A process listing as text, held to [`MAX_LISTING_BYTES`]: a longer one
/// is cut after the last whole line that fits. Bytes that are no text do
/// not make it fail; they are shown as the sign for what cannot be read.
pub(crate) fn listing(listed: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(listed).into_owned();
    if text.len() > MAX_LISTING_BYTES {
        // A line break is one byte: the cut is never inside a character.
        let whole_lines = text.as_bytes()[..MAX_LISTING_BYTES]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |last| last + 1);
        text.truncate(whole_lines);
    }
    text
}

/// The number of a process as tmux prints it (`#{pane_pid}`), a line for
/// each pane: the first line, if it is a number. Anything else is no
/// process.
pub(crate) fn process_number(answer: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(answer).ok()?;
    let first = text.lines().next()?.trim();
    if first.is_empty() || !first.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    first.parse::<u32>().ok().filter(|number| *number != 0)
}

/// Where a process works, as a host told it, if that can be handed on as
/// the text of a directory: an absolute path of at most
/// [`MAX_DIRECTORY_BYTES`] without a control character. What a host tells
/// is data; a path that is not text, or that has a line break or an escape
/// sequence in it, is not passed on changed but not at all.
pub(crate) fn directory_text(told: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(told).ok()?;
    let fits = text.starts_with('/') && text.len() <= MAX_DIRECTORY_BYTES;
    (fits && !text.chars().any(char::is_control)).then(|| text.to_owned())
}

/// The homes of a user, each once, without the root: that is nobody's.
pub(crate) fn homes_of(told: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut homes: Vec<String> = Vec::new();
    for home in told {
        if home.len() > 1 && !homes.contains(&home) {
            homes.push(home);
        }
    }
    homes
}

/// The most bytes of what a host tells about a shell and its children.
pub(crate) const MAX_SHELL_LISTING: usize = 64 << 10;

/// The major number of the devices of pseudo terminals (`/dev/pts/<n>`
/// has major 136 and minor `n`).
const PTS_MAJOR: u32 = 136;

/// What [`Host::shell_waits`] reads, in the form a host hands it over:
///
/// - the line of `/proc/<process>/stat`;
/// - `front`, then the `stat` line of every process whose group is the
///   foreground group of the process's terminal, whoever its parent is
///   (`front?` if the host cannot list its processes);
/// - `termios` with the words `stty -a` says of that terminal (here only
///   `icanon` and `echo`, each with `-` where it is off), or `termios?`
///   where the terminal cannot be read.
///
/// Nothing if the process is gone. A listing that grows past
/// [`MAX_SHELL_LISTING`] is handed over as far as it got, without its
/// `termios` line: it reads as no.
///
/// `terminals` is the directory in which the terminal of the process is found
/// by its number. Never through the process itself: it can hang what it likes
/// there (`crate::pane_box::inside`).
fn shell_listing(process: u32, terminals: &str) -> Vec<u8> {
    let Ok(stat) = std::fs::read(format!("/proc/{process}/stat")) else {
        return Vec::new();
    };
    let terminal = stat_fields(&stat).map(|fields| (fields.terminal_group, fields.terminal));
    let mut told = stat;
    end_line(&mut told);
    let Some((front, terminal)) = terminal.filter(|(front, _)| *front > 0) else {
        told.extend_from_slice(b"front?\ntermios?\n");
        return told;
    };
    let Ok(entries) = std::fs::read_dir("/proc") else {
        told.extend_from_slice(b"front?\ntermios?\n");
        return told;
    };
    told.extend_from_slice(b"front\n");
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        // A process that ended since the directory was listed is gone.
        let Ok(stat) = std::fs::read(format!("/proc/{name}/stat")) else {
            continue;
        };
        // A line that cannot be read is handed over as it is: it reads as
        // no, rather than a process being left out unseen.
        if stat_fields(&stat).is_none_or(|fields| fields.group == front) {
            told.extend_from_slice(&stat);
            end_line(&mut told);
        }
        if told.len() > MAX_SHELL_LISTING {
            return told;
        }
    }
    match terminal_modes(terminals, terminal) {
        Some(modes) => {
            let sign = |on: bool| if on { "" } else { "-" };
            let (lines, echo) = (sign(modes.reads_lines), sign(modes.echoes));
            told.extend_from_slice(format!("termios {lines}icanon {echo}echo\n").as_bytes());
        }
        None => told.extend_from_slice(b"termios?\n"),
    }
    told
}

/// Ends what was told with a line break, if it has none at its end.
fn end_line(told: &mut Vec<u8>) {
    if !told.ends_with(b"\n") {
        told.push(b'\n');
    }
}

/// The number `n` of the pseudo terminal `/dev/pts/<n>` that a `stat`
/// line names by its device number (`tty_nr`); `None` for every other
/// terminal and for none.
pub(crate) fn pts_number(terminal: i64) -> Option<u32> {
    let raw = u64::try_from(terminal).ok()?;
    let major = (raw >> 8) & 0xfff;
    let minor = (raw & 0xff) | ((raw >> 12) & 0xf_ff00);
    if major != u64::from(PTS_MAJOR) {
        return None;
    }
    u32::try_from(minor).ok()
}

/// What a terminal does with what is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TerminalModes {
    /// It reads lines itself (`ICANON`).
    pub(crate) reads_lines: bool,
    /// It shows what is typed (`ECHO`).
    pub(crate) echoes: bool,
    /// It makes signals of Ctrl+C, Ctrl+Z and Ctrl+\ (`ISIG`).
    pub(crate) signals: bool,
}

/// The modes of the terminal of a `stat` line, as the system says them
/// now. `None` if
/// it is no pseudo terminal or cannot be read. The terminal is opened only
/// to be asked: never as the controlling terminal of this process, never
/// waiting, and it has to be the very device the number names. `terminals` is
/// the directory of terminals the number counts in.
pub(crate) fn terminal_modes(terminals: &str, terminal: i64) -> Option<TerminalModes> {
    use rustix::fs::{FileType, Mode, OFlags};
    use rustix::termios::LocalModes;

    let number = pts_number(terminal)?;
    let opened = rustix::fs::open(
        format!("{terminals}/{number}").as_str(),
        OFlags::RDONLY | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let seen = rustix::fs::fstat(&opened).ok()?;
    let same = FileType::from_raw_mode(seen.st_mode) == FileType::CharacterDevice
        && rustix::fs::major(seen.st_rdev) == PTS_MAJOR
        && rustix::fs::minor(seen.st_rdev) == number;
    if !same {
        return None;
    }
    let modes = rustix::termios::tcgetattr(&opened).ok()?;
    Some(TerminalModes {
        reads_lines: modes.local_modes.contains(LocalModes::ICANON),
        echoes: modes.local_modes.contains(LocalModes::ECHO),
        signals: modes.local_modes.contains(LocalModes::ISIG),
    })
}

/// How many bytes wait in the input of the pseudo terminal with this number
/// (field 7 of `stat`) for a program to read them (`FIONREAD`); `None` if it
/// is no pseudo terminal or cannot be asked. Opened as [`terminal_modes`]
/// opens it: only to be asked, never waiting, and the very device.
pub(crate) fn terminal_unread(terminals: &str, terminal: i64) -> Option<u64> {
    use rustix::fs::{FileType, Mode, OFlags};

    let number = pts_number(terminal)?;
    let opened = rustix::fs::open(
        format!("{terminals}/{number}").as_str(),
        OFlags::RDONLY | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let seen = rustix::fs::fstat(&opened).ok()?;
    let same = FileType::from_raw_mode(seen.st_mode) == FileType::CharacterDevice
        && rustix::fs::major(seen.st_rdev) == PTS_MAJOR
        && rustix::fs::minor(seen.st_rdev) == number;
    if !same {
        return None;
    }
    rustix::io::ioctl_fionread(&opened).ok()
}

/// Whether the terminal of this process of this machine still reads lines
/// or shows what is typed. `false` for a process that is gone, or whose
/// terminal cannot be asked: whoever waits for a terminal does not wait
/// for that one.
///
/// Only for a program Mimir started itself and in no box (`ssh`): it is
/// asked by the path on this machine, because `ssh` lets nobody look through
/// it.
pub(crate) fn terminal_reads_lines(process: u32) -> bool {
    std::fs::read(format!("/proc/{process}/stat"))
        .ok()
        .and_then(|stat| stat_fields(&stat))
        .and_then(|fields| terminal_modes("/dev/pts", fields.terminal))
        .is_some_and(|modes| modes.reads_lines || modes.echoes)
}

/// The numbers of a `stat` line that do not depend on its name being
/// text: the fields after the last closing bracket.
pub(crate) struct StatFields {
    /// The process has ended and only waits to be reaped, or is about to go.
    pub(crate) ended: bool,
    pub(crate) group: i64,
    pub(crate) terminal: i64,
    pub(crate) terminal_group: i64,
}

/// Reads [`StatFields`] from the bytes of a `stat` line; `None` if they do
/// not read so.
pub(crate) fn stat_fields(stat: &[u8]) -> Option<StatFields> {
    let close = stat.iter().rposition(|byte| *byte == b')')?;
    let rest = std::str::from_utf8(&stat[close + 1..]).ok()?;
    // state, parent, group, session, terminal, foreground group.
    let fields: Vec<&str> = rest.split_whitespace().take(6).collect();
    if fields.len() < 6 {
        return None;
    }
    Some(StatFields {
        ended: has_ended(fields[0]),
        group: fields[2].parse().ok()?,
        terminal: fields[4].parse().ok()?,
        terminal_group: fields[5].parse().ok()?,
    })
}

/// Reads what a host told about a shell (see [`shell_listing`]). `None`
/// if the process is gone. `Some(true)` only if all of this holds:
///
/// - the process is a shell, and its terminal has the group of the shell
///   in the foreground;
/// - no other process stands in that group, whoever its parent is (a
///   grandchild left there reads the terminal as well as a child), except
///   one that has ended and waits to be reaped; the shell itself is listed
///   there once;
/// - the terminal is in the state of a line editor waiting for keys
///   (readline, zle, fish): it does not read lines itself (`-icanon`) and
///   does not show what is typed (`-echo`). A shell that reads with its
///   builtin `read` (a y/n question of a script, a function or a sourced
///   file) leaves the terminal reading lines and is told apart so.
///
/// Everything a host tells that does not read so is `Some(false)`: a host
/// that cannot say it for certain says no, and the gate asks.
pub(crate) fn shell_waits_in(told: &[u8]) -> Option<bool> {
    if told.is_empty() {
        return None;
    }
    if told.len() > MAX_SHELL_LISTING {
        return Some(false);
    }
    let Ok(text) = std::str::from_utf8(told) else {
        return Some(false);
    };
    let mut lines = text.split('\n');
    let Some(shell) = lines.next().and_then(ProcessStat::read) else {
        return Some(false);
    };
    if lines.next() != Some("front") {
        return Some(false);
    }
    let is_shell = crate::command::SHELLS.contains(&shell.name);
    let foreground = shell.terminal_group > 0 && shell.group == shell.terminal_group;
    if !(is_shell && foreground) {
        return Some(false);
    }
    let mut shell_listed = 0;
    let mut modes = None;
    for line in lines.by_ref() {
        if let Some(words) = line.strip_prefix("termios") {
            modes = Some(words);
            break;
        }
        match ProcessStat::read(line) {
            // Only processes of the foreground group were asked for.
            Some(other) if other.group != shell.terminal_group => return Some(false),
            Some(other) if other.process == shell.process => shell_listed += 1,
            // A process that has ended and was not reaped yet runs nothing
            // and reads nothing: bash leaves the one that fed it its own
            // settings (`--rcfile <(...)`) so for as long as it lives.
            Some(other) if other.ended() => {}
            // Another process in the foreground, or a line that is no
            // process (also a name with a line break in it).
            _ => return Some(false),
        }
    }
    // The shell once: a name made to look like its line is no second one.
    if shell_listed != 1 || !lines.all(str::is_empty) {
        return Some(false);
    }
    Some(modes.is_some_and(line_editor_waits))
}

/// Whether the words of `stty -a` (after `termios`) say what a line editor
/// sets while it waits for keys: `-icanon` and `-echo`, each once and not
/// contradicted. `termios?` (the terminal could not be read) is no.
fn line_editor_waits(words: &str) -> bool {
    if !words.starts_with(' ') {
        return false;
    }
    let words: Vec<&str> = words.split_whitespace().collect();
    let only_off = |on: &str, off: &str| words.contains(&off) && !words.contains(&on);
    only_off("icanon", "-icanon") && only_off("echo", "-echo")
}

/// Whether the state letter of a process says that it has ended and only
/// waits to be reaped (zombie) or is about to go (dead).
fn has_ended(state: &str) -> bool {
    matches!(state, "Z" | "X")
}

/// What one line of `/proc/<process>/stat` says that is needed here.
struct ProcessStat<'a> {
    /// The number of the process.
    process: i64,
    /// The name of the program, as the system keeps it (at most 15 bytes).
    name: &'a str,
    /// The state letter of the process (`R`, `S`, `Z` ...).
    state: &'a str,
    /// The process group.
    group: i64,
    /// The foreground group of its terminal; -1 without a terminal.
    terminal_group: i64,
}

impl<'a> ProcessStat<'a> {
    fn ended(&self) -> bool {
        has_ended(self.state)
    }

    /// The name stands in brackets and may hold anything, brackets too:
    /// it runs to the last closing bracket of the line.
    fn read(line: &'a str) -> Option<Self> {
        let open = line.find('(')?;
        let close = line.rfind(')')?;
        if close <= open {
            return None;
        }
        let process = line[..open].trim_end();
        if process.is_empty() || !process.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let name = &line[open + 1..close];
        // state, parent, group, session, terminal, foreground group.
        let fields: Vec<&str> = line[close + 1..].split_whitespace().take(6).collect();
        if fields.len() < 6 {
            return None;
        }
        Some(Self {
            process: process.parse().ok()?,
            name,
            state: fields[0],
            group: fields[2].parse().ok()?,
            terminal_group: fields[5].parse().ok()?,
        })
    }
}

/// The remote of a repository as a host told it, if that can be handed on
/// as text: one line (a line break at its end is dropped) of at most
/// [`crate::forge::MAX_REMOTE_BYTES`] bytes without a control character. A
/// host is not taken at its word: anything else is no remote, and nothing
/// of it is passed on changed.
pub(crate) fn remote_text(told: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(told).ok()?;
    let text = text.strip_suffix('\n').unwrap_or(text);
    let fits = !text.is_empty() && text.len() <= crate::forge::MAX_REMOTE_BYTES;
    (fits && !text.chars().any(char::is_control)).then(|| text.to_owned())
}

/// Whether a name is one a [`HomePath`] takes. A listing leaves out every
/// other name: nobody could ask for the file, and the name would go on as
/// data to whoever shows it.
pub(crate) fn plain_name(name: &str) -> bool {
    HomePath::new([name]).is_some()
}

/// Reads the disk away from the runtime.
async fn on_disk<T, W>(work: W) -> Result<T, HostError>
where
    T: Send + 'static,
    W: FnOnce() -> Result<T, HostError> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(read) => read,
        // The work was cut off or it panicked: nothing of it is handed on.
        Err(_) => Err(HostError::Spawn("the disk could not be read".to_owned())),
    }
}

/// Whether a failure says that a name is not there, or stands below
/// something that is no directory.
fn not_there(failure: &io::Error) -> bool {
    matches!(
        failure.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// The failure of the system as a failure of the host. It gives the
/// reason, never a name and never what is in a file.
fn unreadable(failure: &io::Error) -> HostError {
    HostError::Spawn(format!("cannot read below the home directory: {failure}"))
}

/// Goes from the home directory down the names of a path and looks at each
/// of them itself, not at what a link leads to. `None` if a name is not
/// there, if one of them is a link, or if one that has names below it is
/// no directory: such a path leads nowhere. Otherwise the place and what
/// stands there.
fn below(home: &Path, names: &[String]) -> Result<Option<(PathBuf, std::fs::Metadata)>, HostError> {
    let mut path = home.to_owned();
    let mut found = None;
    for (position, name) in names.iter().enumerate() {
        path.push(name);
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(failure) if not_there(&failure) => return Ok(None),
            Err(failure) => return Err(unreadable(&failure)),
        };
        let has_names_below = position + 1 < names.len();
        if metadata.file_type().is_symlink() || (has_names_below && !metadata.is_dir()) {
            return Ok(None);
        }
        found = Some(metadata);
    }
    Ok(found.map(|metadata| (path, metadata)))
}

/// When a file was changed last, in milliseconds since the Unix epoch; 0
/// if the system does not say or names a time before it.
fn modified_ms(metadata: &std::fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// When a regular file was made, in milliseconds since the Unix epoch.
/// `None` if the file system does not say: also where it names the beginning
/// of the epoch, as one does that keeps no such time.
fn born_ms(metadata: &std::fs::Metadata) -> Option<u64> {
    let made = metadata.is_file().then(|| metadata.created().ok())??;
    let since = made.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(since.as_millis())
        .ok()
        .filter(|time| *time > 0)
}

/// The last `most` bytes of the regular file at the end of a path below
/// the home, held to [`MAX_FILE_END_BYTES`]. `None` if the path leads to
/// no regular file.
fn read_end_below(home: &Path, names: &[String], most: u64) -> Result<Option<Vec<u8>>, HostError> {
    use std::io::{Read, Seek, SeekFrom};

    let most = most.min(MAX_FILE_END_BYTES);
    // Looked at before it is opened, and without following a link.
    let Some((path, seen)) = below(home, names)? else {
        return Ok(None);
    };
    if !seen.is_file() {
        return Ok(None);
    }
    // Opened without waiting and without following a link, and asked what
    // it is once it is open (finding B2 of the audit `agents-data`): a
    // pipe put under the name between the look and the opening would keep
    // a plain `open` waiting for a writer for good.
    let mut file = match crate::plain_file::open(&path, false) {
        Ok(file) => file,
        Err(failure) if not_there(&failure) => return Ok(None),
        // Something else than a regular file stands there by now.
        Err(failure) if failure.kind() == io::ErrorKind::InvalidInput => return Ok(None),
        Err(failure) => return Err(unreadable(&failure)),
    };
    // What was opened is looked at again, in case the name stands for
    // something else by now: it has to be a regular file, and the very one
    // that was seen under that name.
    let opened = file.metadata().map_err(|failure| unreadable(&failure))?;
    if !opened.is_file() || (opened.dev(), opened.ino()) != (seen.dev(), seen.ino()) {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(opened.len().saturating_sub(most)))
        .map_err(|failure| unreadable(&failure))?;
    // The file may grow while it is read: no more than the most is taken.
    let expected = usize::try_from(opened.len().min(most)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(expected);
    file.take(most)
        .read_to_end(&mut bytes)
        .map_err(|failure| unreadable(&failure))?;
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fails without the sort in `newest_first` (finding B5): the first
    // files in the order of the directory were kept, and the session that
    // is written now could be among those left out.
    #[test]
    fn of_too_many_files_the_newest_are_listed() {
        let mut files: Vec<FileInfo> = (0..MAX_LISTED_FILES as u64 + 3)
            .map(|number| FileInfo {
                name: format!("{number}.jsonl"),
                // The newest ones come last in the directory.
                modified_ms: number,
                size: 1,
            })
            .collect();
        newest_first(&mut files);
        assert_eq!(files.len(), MAX_LISTED_FILES);
        assert_eq!(files[0].modified_ms, MAX_LISTED_FILES as u64 + 2);
        assert_eq!(files[MAX_LISTED_FILES - 1].modified_ms, 3);
    }

    /// Finding P10: a repository's own configuration starts no program for
    /// a question of Mimir's. Every question goes through [`git_in`].
    ///
    /// Fails on the old code, whose Git took the configuration of the
    /// repository as it stood; and by mutation without any one of them.
    #[test]
    fn git_is_asked_with_everything_off_that_a_repository_could_start() {
        let git = git_in("/srv/project", &["rev-parse", "--show-toplevel"]);
        let git = git.as_std();
        let words: Vec<&str> = git.get_args().filter_map(|word| word.to_str()).collect();
        assert_eq!(
            words,
            [
                "--no-pager",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-C",
                "/srv/project",
                "rev-parse",
                "--show-toplevel",
            ]
        );
        for (name, value) in [
            ("GIT_OPTIONAL_LOCKS", "0"),
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_ALLOW_PROTOCOL", "none"),
            ("GIT_TERMINAL_PROMPT", "0"),
        ] {
            assert!(
                git.get_envs()
                    .any(|(set, to)| set == name && to == Some(std::ffi::OsStr::new(value))),
                "{name}"
            );
        }
        // Git is started in this one place and nowhere else in the
        // programs: every crate is read, at any depth (finding TQ-5: only
        // this file was). To see it fail: write
        // `let _ = std::process::Command::new(path_of("git"));` into any
        // other file, for example `forge.rs`.
        let sources = mimir_testkit::sources::production_sources(
            &mimir_testkit::sources::program_crates()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            mimir_testkit::sources::AtLeast {
                files: 190,
                bytes: 2_300_000,
            },
        );
        let started: Vec<String> = sources
            .iter()
            .flat_map(|source| {
                source
                    .lines()
                    .filter(|(_, line)| {
                        line.contains("Command::new(\"git\")") || line.contains("path_of(\"git\")")
                    })
                    .map(|(number, line)| format!("{}:{number}: {line}", source.name))
            })
            .collect();
        assert_eq!(started.len(), 1, "{started:#?}");
        assert!(
            started[0].contains("tokio::process::Command::new(crate::helpers::path_of(\"git\"));"),
            "{started:#?}"
        );
    }

    /// A line of `/proc/<process>/stat` with name, group and foreground
    /// group of the terminal.
    fn stat(process: u32, name: &str, group: i64, foreground: i64) -> String {
        format!("{process} ({name}) S 1 {group} {group} 34816 {foreground} 4194560 0 0 0\n")
    }

    /// What the terminal says while a line editor waits for keys.
    const EDITOR: &str = "termios -icanon -echo\n";

    /// What a host tells of a shell: its line, the processes of the
    /// foreground group (the shell's own line among them where it is in
    /// front), and the state of the terminal.
    fn told(shell: &str, front: &[&str], termios: &str) -> String {
        format!("{shell}front\n{}{termios}", front.concat())
    }

    #[test]
    fn a_shell_waits_only_with_its_own_group_in_front_and_no_child_there() {
        let bash_line = stat(40, "bash", 40, 40);
        let bash = bash_line.as_str();
        let waits = told(bash, &[bash], EDITOR);
        assert_eq!(shell_waits_in(waits.as_bytes()), Some(true));
        for shell in ["sh", "dash", "zsh", "fish", "ksh"] {
            let line = stat(40, shell, 40, 40);
            let at_prompt = told(&line, &[line.as_str()], EDITOR);
            assert_eq!(shell_waits_in(at_prompt.as_bytes()), Some(true), "{shell}");
        }
        // A job of its own in the background does not hold the terminal:
        // it is not in the foreground group, and so not listed there.
        let background = told(bash, &[bash], EDITOR);
        assert_eq!(shell_waits_in(background.as_bytes()), Some(true));
        // A host that lists a process of another group under `front` told
        // something that was not asked.
        let sleeping = stat(41, "sleep", 41, 40);
        let other_group = told(bash, &[bash, sleeping.as_str()], EDITOR);
        assert_eq!(shell_waits_in(other_group.as_bytes()), Some(false));

        // Something else holds the terminal.
        let vim = stat(41, "vim", 41, 41);
        let job = told(&stat(40, "bash", 40, 41), &[vim.as_str()], EDITOR);
        assert_eq!(shell_waits_in(job.as_bytes()), Some(false));
        // A process that has ended and waits to be reaped holds nothing.
        let zombie = told(
            bash,
            &[bash, "41 (bash) Z 40 40 40 34816 40 4194560 0\n"],
            EDITOR,
        );
        assert_eq!(shell_waits_in(zombie.as_bytes()), Some(true));
        // A process that runs in the foreground group holds it, whatever
        // its state letter.
        let reading = told(
            bash,
            &[bash, "41 (cat) D 40 40 40 34816 40 4194560 0\n"],
            EDITOR,
        );
        assert_eq!(shell_waits_in(reading.as_bytes()), Some(false));
        // A shell without job control runs its child in its own group.
        let sh = stat(40, "sh", 40, 40);
        let child = stat(41, "sleep", 40, 40);
        let script = told(&sh, &[sh.as_str(), child.as_str()], EDITOR);
        assert_eq!(shell_waits_in(script.as_bytes()), Some(false));
        // No shell.
        let ssh = stat(40, "ssh", 40, 40);
        assert_eq!(
            shell_waits_in(told(&ssh, &[ssh.as_str()], EDITOR).as_bytes()),
            Some(false)
        );
        // No terminal.
        let none = stat(40, "bash", 40, -1);
        assert_eq!(
            shell_waits_in(told(&none, &[], EDITOR).as_bytes()),
            Some(false)
        );
        // Processes that cannot be listed: cannot be told.
        let unlisted = format!("{bash}front?\ntermios?\n");
        assert_eq!(shell_waits_in(unlisted.as_bytes()), Some(false));
        // The process is gone.
        assert_eq!(shell_waits_in(b""), None);
    }

    /// Finding N7 of the fourth review: a process in the foreground group
    /// that is no child of the shell (a grandchild whose parent ended, a
    /// process of a subshell) reads the terminal as well as a child does.
    /// Before, only the children of the shell were looked at.
    #[test]
    fn any_process_in_the_foreground_group_holds_the_terminal_whoever_its_parent_is() {
        let bash_line = stat(40, "bash", 40, 40);
        let bash = bash_line.as_str();
        // Its parent is 1: it was left behind by a subshell.
        let grandchild = "57 (cat) S 1 40 40 34816 40 4194560 0\n";
        let held = told(bash, &[bash, grandchild], EDITOR);
        assert_eq!(shell_waits_in(held.as_bytes()), Some(false));
        // The shell has to be among them, once: a listing without it, or a
        // second line in its name (a name with a line break in it made to
        // look like the shell's), is no.
        let without = told(bash, &[], EDITOR);
        assert_eq!(shell_waits_in(without.as_bytes()), Some(false));
        let twice = told(bash, &[bash, bash], EDITOR);
        assert_eq!(shell_waits_in(twice.as_bytes()), Some(false));
        // A name broken by a line break leaves a line that is no process.
        let broken = told(
            bash,
            &[bash, "57 (a\n", "b) S 1 40 40 34816 40 4194560 0\n"],
            EDITOR,
        );
        assert_eq!(shell_waits_in(broken.as_bytes()), Some(false));
    }

    /// Finding N7 of the fourth review: a shell that reads with its
    /// builtin `read` (`read answer` of a y/n question, `read -n1`, `read
    /// -s`) is the foreground process as much as at its prompt. Only the
    /// state of the terminal tells them apart: a line editor that waits
    /// for keys has it neither read lines (`-icanon`) nor show what is
    /// typed (`-echo`). Every other state, and one that cannot be read, is
    /// no.
    #[test]
    fn a_shell_waits_only_while_its_terminal_is_in_the_state_of_a_line_editor() {
        let bash_line = stat(40, "bash", 40, 40);
        let bash = bash_line.as_str();
        let with = |termios: &str| shell_waits_in(told(bash, &[bash], termios).as_bytes());
        assert_eq!(with(EDITOR), Some(true));
        // The words of `stty -a` as they come, around the two.
        let stty = "termios speed 38400 baud; rows 24; columns 80; line = 0; \
                    intr = ^C; quit = ^\\; isig -icanon iexten -echo echoe echok\n";
        assert_eq!(with(stty), Some(true));
        for termios in [
            // `read answer`, and a shell without a line editor (dash).
            "termios icanon echo\n",
            // `read -n1`: single keys, shown.
            "termios -icanon echo\n",
            // `read -s`: lines, not shown.
            "termios icanon -echo\n",
            // A terminal that cannot be read.
            "termios?\n",
            // Words that contradict themselves, or none.
            "termios -icanon icanon -echo\n",
            "termios -icanon -echo echo\n",
            "termios\n",
            "termios-icanon -echo\n",
        ] {
            assert_eq!(with(termios), Some(false), "{termios:?}");
        }
        // Without a line about the terminal (a listing cut short), and
        // with anything after it.
        let cut = format!("{bash}front\n{bash}");
        assert_eq!(shell_waits_in(cut.as_bytes()), Some(false));
        let more = format!("{}nonsense\n", told(bash, &[bash], EDITOR));
        assert_eq!(shell_waits_in(more.as_bytes()), Some(false));
    }

    /// The device number a `stat` line gives its terminal, as `/dev/pts`
    /// numbers it; no other terminal is read.
    #[test]
    fn the_terminal_of_a_stat_line_is_a_pseudo_terminal_by_its_number_or_none() {
        // 136 << 8 is /dev/pts/0. Minor 300 keeps its high bits above the
        // major (bit 20 on).
        assert_eq!(pts_number(34816), Some(0));
        assert_eq!(pts_number(34816 + 3), Some(3));
        assert_eq!(pts_number(34816 + 44 + (1 << 20)), Some(300));
        // /dev/tty1 (4, 1), none, and nonsense.
        assert_eq!(pts_number(1025), None);
        assert_eq!(pts_number(0), None);
        assert_eq!(pts_number(-1), None);
    }

    #[test]
    fn what_a_host_tells_about_a_shell_that_does_not_read_so_is_no() {
        let bash = stat(40, "bash", 40, 40);
        for told in [
            "garbage\n".to_owned(),
            "40 (bash S 1 40 40 0 40\nfront\n".to_owned(),
            "40 (bash) S 1 x 40 0 40 0\nfront\n".to_owned(),
            "x (bash) S 1 40 40 34816 40 0\nfront\n".to_owned(),
            bash.clone(),
            format!("{bash}front\nnot a stat line\n{EDITOR}"),
            format!("{bash}nonsense\n"),
            // The form of before (children only) is no more.
            format!("{bash}children \n"),
        ] {
            assert_eq!(shell_waits_in(told.as_bytes()), Some(false), "{told:?}");
        }
        // A name with brackets and blanks runs to the last bracket.
        let odd_line = stat(40, "a) (b", 40, 40);
        let odd = told(&odd_line, &[odd_line.as_str()], EDITOR);
        assert_eq!(shell_waits_in(odd.as_bytes()), Some(false));
        // Bytes that are no text, and more than a host may tell.
        assert_eq!(shell_waits_in(&[0xff, 0xfe, b'\n']), Some(false));
        let long = vec![b'a'; MAX_SHELL_LISTING + 1];
        assert_eq!(shell_waits_in(&long), Some(false));
    }

    #[test]
    fn a_listing_that_is_too_long_is_cut_after_its_last_whole_line() {
        // What fits is handed over as it is.
        assert_eq!(listing(b"1 0 init\n2 1 sh\n"), "1 0 init\n2 1 sh\n");
        assert_eq!(listing(b""), "");

        // Eighteen bytes a line, which the most is no multiple of: the cut
        // falls into a line, and that line is left out whole.
        let line = "12345 1 a-program\n";
        let whole_lines = MAX_LISTING_BYTES / line.len();
        let long = line.repeat(whole_lines + 10);
        let cut = listing(long.as_bytes());
        assert_eq!(cut.len(), whole_lines * line.len());
        assert!(cut.len() <= MAX_LISTING_BYTES && cut.ends_with(line));

        // One line that never ends has no whole line in it.
        let endless = "x".repeat(MAX_LISTING_BYTES + 1);
        assert_eq!(listing(endless.as_bytes()), "");

        // Bytes that are no text do not make the listing fail.
        assert_eq!(listing(b"7 1 caf\xff\n"), "7 1 caf\u{fffd}\n");
    }

    #[test]
    fn the_number_of_a_process_is_the_first_line_if_that_is_a_number() {
        assert_eq!(process_number(b"4711\n"), Some(4711));
        // A session with more panes than the one Mimir made: the first.
        assert_eq!(process_number(b"4711\n4712\n"), Some(4711));
        assert_eq!(process_number(b"4711"), Some(4711));

        // An answer is data: what is no number of a process is none.
        let no_numbers: [&[u8]; 10] = [
            b"",
            b"\n",
            b"\n4711\n",
            b"0\n",
            b"-1\n",
            b"+5\n",
            b"12a\n",
            b"1 2\n",
            b"4294967296\n",
            b"\xff\n",
        ];
        for answer in no_numbers {
            assert_eq!(process_number(answer), None, "{answer:?}");
        }
    }

    #[test]
    fn a_directory_is_told_only_as_an_absolute_path_of_clean_text() {
        assert_eq!(directory_text(b"/srv/work").as_deref(), Some("/srv/work"));
        assert_eq!(directory_text(b"/").as_deref(), Some("/"));
        // Blanks and letters of any language are part of a path.
        assert_eq!(
            directory_text("/srv/café au lait".as_bytes()).as_deref(),
            Some("/srv/café au lait")
        );
        let longest = format!("/{}", "x".repeat(MAX_DIRECTORY_BYTES - 1));
        assert!(directory_text(longest.as_bytes()).is_some());

        // Not a path from the root, a line break, an escape sequence, bytes
        // that are no text, a NUL, more than a path can have.
        let too_long = format!("{longest}x");
        let not_told: [&[u8]; 7] = [
            b"",
            b"srv/work",
            b"/srv/work\n",
            b"/srv/\x1b[31mwork",
            b"/srv/\xff",
            b"/srv\0/work",
            too_long.as_bytes(),
        ];
        for told in not_told {
            assert_eq!(directory_text(told), None);
        }
    }

    #[test]
    fn a_name_is_plain_by_the_rules_of_a_path_below_the_home() {
        for plain in ["0b1c.jsonl", ".hidden", "-dash", "a_b"] {
            assert!(plain_name(plain), "{plain:?}");
        }
        for not_plain in ["", ".", "..", "a/b", "a b", "a\nb", "a\rb", "é", "$HOME"] {
            assert!(!plain_name(not_plain), "{not_plain:?}");
        }
    }

    /// Finding L1 of the review of 27 December 2026: a Mimir that was started
    /// with the key of an AI client in its environment handed it to every
    /// program of every pane.
    #[test]
    fn the_key_of_an_ai_client_reaches_no_pane() {
        let host = LocalHost::new("/bin/sh".into(), TmuxServer::default(), Vec::new());
        let taken = (crate::client_keys::KEY_VARIABLE.to_owned(), None);
        assert!(host.pane_environment(None).contains(&taken));
    }
}
