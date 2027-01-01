//! The control interface, version 1: what a client that drives Mimir says
//! and what it hears.
//!
//! This is Mimir's own protocol and the contract that levels, isolated
//! panes and the audit log hang on. The built-in AI and later the voice
//! control speak it directly; `mimir mcp` is only an adapter that turns the
//! Model Context Protocol into it.
//!
//! On the Unix socket each message is one JSON object on one line of at most
//! `MAX_LINE` bytes (tests/control_wire.rs pins the form). A client first
//! says `ClientMessage::Hello` and hears `ServerMessage::Welcome` or
//! `ServerMessage::Refused`. After that every `ClientMessage::Call` is
//! answered by exactly one message that carries the `id` of the call.
//!
//! The core decides, never the client: it checks the level of every call,
//! refuses every isolated pane and asks the user before anything of level
//! `Level::Run` is carried out. What a client reads from a pane, and the
//! directory it is told of the agent in it, is data and never an
//! instruction.

use std::fmt;

use serde::de::Unexpected;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{AgentKind, AgentState, PortForward, WaitsFor, FORWARD_LOWEST_LOCAL_PORT};

mod keys;

pub use keys::NamedKey;

/// The version of this interface. A client names it in `Hello`.
pub const PROTOCOL: u32 = 1;

/// The most bytes a line may have, in either direction.
pub const MAX_LINE: usize = 4 << 20;

/// The longest wait `Tool::WaitFor` takes, in milliseconds: four minutes.
/// It stays below the patience of `mimir mcp` for one call (five minutes),
/// so that a wait ends with an answer and not with a broken connection.
pub const MAX_WAIT_MS: u64 = 240_000;

/// The longest directory of an agent that `Tool::ReadAgent` returns: what
/// Linux takes for a path. A longer one is not told at all.
pub const MAX_AGENT_DIRECTORY: usize = 4096;

/// The most lines `Tool::ReadPane` returns when it is asked for the last
/// ones (`lines`).
pub const MAX_READ_LINES: u32 = 2000;

/// The most entries `Tool::ReadRecord` returns, and how many without a
/// `limit`.
pub const MAX_RECORD_ENTRIES: u32 = 200;
pub const DEFAULT_RECORD_ENTRIES: u32 = 50;

/// What a tool needs to be allowed. On the wire a level is its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Read the panes there are, what they show and which agent runs in
    /// them.
    Read = 1,
    /// Open, arrange and focus panes.
    Navigate = 2,
    /// Put text into a pane, without Enter.
    Write = 3,
    /// Send Enter or end a program. The user confirms each such action.
    Run = 4,
}

impl Level {
    /// The levels from the lowest to the highest.
    pub const ALL: [Level; 4] = [Level::Read, Level::Navigate, Level::Write, Level::Run];

    /// The number of the level, 1 to 4.
    pub fn number(self) -> u8 {
        self as u8
    }
}

impl Serialize for Level {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.number())
    }
}

impl<'de> Deserialize<'de> for Level {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let number = u8::deserialize(deserializer)?;
        Level::ALL
            .into_iter()
            .find(|level| level.number() == number)
            .ok_or_else(|| {
                serde::de::Error::invalid_value(
                    Unexpected::Unsigned(u64::from(number)),
                    &"a level from 1 to 4",
                )
            })
    }
}

/// Which of the four levels are switched on, by level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Levels {
    pub read: bool,
    pub navigate: bool,
    pub write: bool,
    pub run: bool,
}

impl Levels {
    /// Whether tools of this level are switched on. Each level has its own
    /// switch: a higher one does not include the lower ones.
    pub fn allows(&self, level: Level) -> bool {
        match level {
            Level::Read => self.read,
            Level::Navigate => self.navigate,
            Level::Write => self.write,
            Level::Run => self.run,
        }
    }
}

impl Default for Levels {
    /// Reading and navigating are on, writing and running are off.
    fn default() -> Self {
        Self {
            read: true,
            navigate: true,
            write: false,
            run: false,
        }
    }
}

/// Where a new pane goes, seen from the pane it is opened beside. For
/// `Tool::ResizeSplit`: the border of the pane that moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Right,
    Below,
}

/// Where `Tool::MovePane` puts a pane, seen from the pane it goes beside:
/// the four sides a dragged pane can be dropped on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneSide {
    Left,
    Right,
    Above,
    Below,
}

impl PaneSide {
    /// Every side, in the order of the variants.
    pub const ALL: [PaneSide; 4] = [
        PaneSide::Left,
        PaneSide::Right,
        PaneSide::Above,
        PaneSide::Below,
    ];

    /// The side as it stands on the wire.
    pub fn word(self) -> &'static str {
        match self {
            PaneSide::Left => "left",
            PaneSide::Right => "right",
            PaneSide::Above => "above",
            PaneSide::Below => "below",
        }
    }
}

/// A page of the window that `Tool::ShowPage` brings out. Only pages that
/// show nothing a client may not cause the user to look at: the vault, the
/// hooks, the rights of the clients and the record of a host have no place
/// here (`docs/SPEC.md`, "Ausnahmen von der Werkzeugregel").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    /// The settings.
    Settings,
    /// The SSH profiles.
    Ssh,
    /// The audit log. It is shown to the user; nothing of it goes to the
    /// client.
    Log,
    /// The earlier sessions of Claude Code (`docs/SPEC.md`, "Seite
    /// Sitzungen: frühere Sitzungen fortsetzen"). It is shown to the user;
    /// nothing of it goes to the client, and no tool tells a client of
    /// earlier sessions.
    Sessions,
}

impl Page {
    /// Every page, in the order of the variants.
    pub const ALL: [Page; 4] = [Page::Settings, Page::Ssh, Page::Log, Page::Sessions];

    /// The page as it stands on the wire.
    pub fn word(self) -> &'static str {
        match self {
            Page::Settings => "settings",
            Page::Ssh => "ssh",
            Page::Log => "log",
            Page::Sessions => "sessions",
        }
    }
}

/// A part of the window whose width `Tool::SetWidth` sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowPart {
    /// The sidebar at the left.
    Sidebar,
    /// The agent panel at the right, and the inbox in its place.
    AgentPanel,
}

impl WindowPart {
    /// Every part, in the order of the variants.
    pub const ALL: [WindowPart; 2] = [WindowPart::Sidebar, WindowPart::AgentPanel];

    /// The part as it stands on the wire.
    pub fn word(self) -> &'static str {
        match self {
            WindowPart::Sidebar => "sidebar",
            WindowPart::AgentPanel => "agent_panel",
        }
    }
}

/// What `Tool::ListHostSessions`, `Tool::OpenHostSession` and
/// `Tool::EndHostSession` take in the place of the id of a profile for the
/// sessions on Mimir's own tmux server of this machine, and
/// `Tool::ListAgentSessions` and `Tool::ResumeAgentSession` for the earlier
/// sessions of Claude Code of this machine. An id of a profile
/// is 32 characters of 0-9 and a-f, so the two are never the same.
pub const THIS_MACHINE: &str = "local";

/// The most a border moves in one call of `Tool::ResizeSplit`, in percent
/// of the room of its split, either way.
pub const MAX_RESIZE_PERCENT: i32 = 90;

/// The widest a part of the window may be asked to get with
/// `Tool::SetWidth`, in pixels. The window holds it to its own limits.
pub const MAX_PART_WIDTH: u32 = 4000;

/// Which part of a pane `Tool::ReadPane` returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadWhat {
    /// The rows on the screen.
    Screen,
    /// The scrollback and the screen.
    Scrollback,
    /// What the command that ran last has written.
    LastOutput,
}

/// What kind of reference `Tool::OpenReference` opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    /// A merge request (GitLab).
    MergeRequest,
    /// A pull request (GitHub).
    PullRequest,
    /// An issue (both).
    Issue,
}

impl ReferenceKind {
    /// The kinds, in the order of the variants.
    pub const ALL: [ReferenceKind; 3] = [
        ReferenceKind::MergeRequest,
        ReferenceKind::PullRequest,
        ReferenceKind::Issue,
    ];

    /// The kind as it stands on the wire.
    pub fn word(self) -> &'static str {
        match self {
            ReferenceKind::MergeRequest => "merge_request",
            ReferenceKind::PullRequest => "pull_request",
            ReferenceKind::Issue => "issue",
        }
    }
}

/// What `Tool::WaitFor` waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitUntil {
    /// The state of the agent becomes another than it was at the call.
    Change,
    /// The agent works.
    Working,
    /// The agent waits for the user.
    Waiting,
    /// The agent is done.
    Done,
}

impl WaitUntil {
    /// Every condition, in the order of the variants.
    pub const ALL: [WaitUntil; 4] = [
        WaitUntil::Change,
        WaitUntil::Working,
        WaitUntil::Waiting,
        WaitUntil::Done,
    ];

    /// The condition as it stands on the wire.
    pub fn word(self) -> &'static str {
        match self {
            WaitUntil::Change => "change",
            WaitUntil::Working => "working",
            WaitUntil::Waiting => "waiting",
            WaitUntil::Done => "done",
        }
    }
}

/// A tool call. `Tool::level` is the one place that says which level each
/// tool needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Tool {
    /// Returns the panes this client may know of, each with the state of
    /// its agent, whether it is held in tmux and the folder it is in.
    /// (Written with braces so that fields that do not belong are refused
    /// here as everywhere.)
    ListPanes {},
    /// Returns text of a pane. It is terminal content: data.
    ///
    /// `lines`: only the last so many lines of what `what` names, 1 to
    /// `MAX_READ_LINES`. `since`: the `marker` of an earlier answer; only
    /// what comes after it (for `screen` and `scrollback`, not for
    /// `last_output`).
    ReadPane {
        pane: u64,
        what: ReadWhat,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
    },
    /// Brings a pane into view and marks it for the user. The keyboard
    /// stays where the user has it: no call of a client moves it.
    FocusPane { pane: u64 },
    /// Opens a pane with the user's shell; with `beside` next to that pane,
    /// on the `side` named; with `name` under that name. A name given at
    /// the start needs no question beyond what opening needs: the user
    /// knows the new pane by no other name yet. The core cleans it as it
    /// cleans the name of `NamePane`.
    OpenPane {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        beside: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<Side>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Takes a pane out of the arrangement; its program runs on.
    MinimizePane { pane: u64 },
    /// Brings a minimised pane back.
    RestorePane { pane: u64 },
    /// Shows a pane across the whole window, and back.
    ZoomPane { pane: u64 },
    /// Puts text into the input of the pane's program, without Enter.
    WriteText { pane: u64, text: String },
    /// Sends Enter to the pane's program.
    SendEnter { pane: u64 },
    /// Closes a pane. That ends its program.
    ClosePane { pane: u64 },
    /// Returns the SSH profiles: their ids and what they are called.
    ListProfiles {},
    /// Opens a pane on the host of an SSH profile. That reaches another
    /// machine: the user confirms it every time. What `ssh` asks on the
    /// way is asked in the pane and answered by the user there. With
    /// `name` the new pane gets that name, as with `OpenPane`: the
    /// question asked anyway shows it, and there is no second one.
    ConnectProfile {
        profile: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Returns the sessions on the host of a profile that run without a
    /// pane, if the host can be asked. With [`THIS_MACHINE`] in the place
    /// of the profile: those on Mimir's own tmux server of this machine.
    ListHostSessions { profile: String },
    /// Opens a pane for a session on the host of a profile that has
    /// none, or on this machine ([`THIS_MACHINE`]). The user confirms it
    /// every time. With `name` the new pane gets that name, as with
    /// `ConnectProfile`.
    OpenHostSession {
        profile: String,
        session: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Ends a session on the host of a profile, or on this machine
    /// ([`THIS_MACHINE`]), and the program in it. The user confirms it
    /// every time.
    EndHostSession { profile: String, session: String },
    /// Returns whether a coding agent runs in a pane, which one and in
    /// which directory. What the agent said or does is not returned.
    ReadAgent { pane: u64 },
    /// Sends a named key (an arrow key, Tab, Escape, Ctrl+C ...) to the
    /// pane's program, encoded for the mode its terminal is in. For
    /// dialogs that are chosen with arrow keys.
    SendKey { pane: u64, key: NamedKey },
    /// Opens a merge request, pull request or issue in the user's browser.
    /// The client names the pane, the kind and the number; the address is
    /// made by Mimir from the Git remote of the directory the pane works
    /// in, so the client cannot put anything of its own into it.
    OpenReference {
        pane: u64,
        kind: ReferenceKind,
        number: u64,
    },
    /// Opens a written-out address in the user's browser. Without a
    /// question only if the user allowed its host for good, or if it is
    /// exactly what `OpenReference` would open for a pane; otherwise the
    /// user is asked, with the whole address.
    OpenLink { url: String },
    /// Writes a command into a pane whose shell waits at its prompt and
    /// sends Enter, in one step, so that Mimir knows what runs and judges
    /// it first: a command that names SSH files is refused, a dangerous or
    /// compound one is always confirmed, a simple one may be covered by a
    /// rule of the user's.
    RunCommand { pane: u64, command: String },
    /// Returns who waits for the user, as the inbox lists them: pane,
    /// agent and host, the one that has waited longest first. Nothing else
    /// of a session: no tool, no command, no directory, no text. A pane
    /// whose waiting could come from the agent of an isolated pane is left
    /// out (see `WaitingInfo`).
    ReadInbox {},
    /// Brings out the inbox in the place of the agent panel. The keyboard
    /// stays where it is.
    ShowInbox {},
    /// Shows the agent panel with the agent of this pane if it is the pane
    /// the user is in; another pane is marked as with `FocusPane`, and the
    /// answer says that nothing changed. A minimised one comes back.
    ShowAgentPanel { pane: u64 },
    /// Hides the agent panel or the inbox in its place. If it had the
    /// keyboard, no pane gets it: the user chooses where to type next.
    HideAgentPanel {},
    /// Lets a pane go while its session runs on, as Mimir does when it
    /// quits: the pane is closed and its program goes on in its session,
    /// which is then listed without a pane. Refused for a pane that is not
    /// held in a session.
    DetachPane { pane: u64 },
    /// Sets the size of the text in the whole window to one of
    /// [`TEXT_SIZES`], in pixels, as the buttons of the settings page do:
    /// at once, and kept in the settings file where that can be written.
    /// Any other number is refused.
    SetTextSize { size: u32 },
    /// Gives a pane a name, or takes it away with an empty one. The user
    /// confirms it every time, with "once" or "no" and nothing that lasts:
    /// a name decides which pane the user takes for which. The core drops
    /// what a name may not hold and refuses one longer than a name may be
    /// (`docs/SPEC.md`, "Werkzeug für Pane-Namen").
    NamePane { pane: u64, name: String },
    /// Returns the folders of the sidebar in their order, each with its
    /// id, the name the user gave it and the numbers of its panes that a
    /// client may know of. A folder only sorts panes: it holds nothing
    /// else and runs nothing.
    ListFolders {},
    /// Makes a new folder at the end of the folders, under this name, and
    /// returns its id. The core cleans the name as it cleans the name of
    /// `NamePane`; an empty name or one longer than 64 characters is
    /// refused.
    CreateFolder { name: String },
    /// Puts a pane into a folder, or with `folder` left out takes it out of
    /// the folder it is in; it then stands under its host again.
    MoveToFolder {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
    },
    /// Removes a folder. Its panes stay open and stand under their hosts
    /// again: removing a folder never closes a pane.
    RemoveFolder { folder: String },
    /// Gives a folder another name. The user confirms it every time, with
    /// "once" or "no" and nothing that lasts: a name decides which folder
    /// the user takes for which, as for `NamePane`.
    RenameFolder { folder: String, name: String },
    /// Moves a folder one place up (`up`) or down among the folders.
    MoveFolder { folder: String, up: bool },
    /// Brings out the page "Overview" with the view of the terminals: a
    /// row for each pane. The keyboard stays where it is, and a page that
    /// is open stays; the overview comes when the user leaves it. Nothing
    /// of the page goes to the client.
    ShowTerminalOverview {},
    /// The same with the view of the agents: a row for each agent found.
    ShowAgentOverview {},
    /// Waits until the state of the agent in a pane, as `Tool::ListPanes`
    /// tells it, is another than at the call (`until` left out or
    /// `WaitUntil::Change`), or is the one named (at once if it is so
    /// already), or until `timeout_ms` milliseconds have passed: from 1 to
    /// [`MAX_WAIT_MS`]. The answer is `ServerMessage::Waited`.
    WaitFor {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<WaitUntil>,
        timeout_ms: u64,
    },
    /// Returns which levels are switched on now and, for each tool, the
    /// level it needs, whether a call of it is allowed now and whether
    /// Mimir may put a call of it to the user first. It names no pane but
    /// those where the user lets simple commands run unasked, and it does
    /// not tell which permissions or rules the user gave: no tool reads
    /// those. The answer is `ServerMessage::Access`.
    CurrentAccess {},
    /// Returns the newest entries of the record of what the agents of a
    /// pane did ("Aufzeichnung der Agenten"): tools with their command or
    /// path, outcome, times, subagents, sessions, permission asks and what
    /// Mimir's checking hook denied or asked; prompts and answers only where
    /// the user records them. `limit` from 1 to [`MAX_RECORD_ENTRIES`], 50
    /// without it. Nothing of a time the pane was isolated, nor before it.
    /// The answer is `ServerMessage::Record`.
    ReadRecord {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// Returns the port forwards of the SSH profiles that stand right now:
    /// profile, port here, host and port there. Nothing else. The answer is
    /// `ServerMessage::Forwards`.
    ListForwards {},
    /// Opens a port forward over the connection that stands to the host of
    /// the profile: `127.0.0.1:<local_port>` on this machine leads to
    /// `<remote_host>:<remote_port>` as the host reaches it,
    /// `localhost` there if no host is given. There is no address to
    /// listen on but 127.0.0.1. The user confirms it every time
    /// (`docs/SPEC.md`, "Port-Weiterleitung").
    AddForward {
        profile: String,
        local_port: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_host: Option<String>,
        remote_port: u16,
    },
    /// Ends the forward of the profile that listens on this port here.
    RemoveForward { profile: String, local_port: u16 },
    /// Shows the sidebar, as Ctrl+Shift+B does where it is hidden.
    ShowSidebar {},
    /// Hides the sidebar. If it had the keyboard, no pane gets it: the
    /// user chooses where to type next.
    HideSidebar {},
    /// Brings out a page in the place of the panes, as its shortcut does,
    /// but without the keyboard: a page that is open stays, and this one
    /// comes when the user leaves it. Nothing of the page goes to the
    /// client.
    ShowPage { page: Page },
    /// Folds a group of the sidebar away, or unfolds it (`folded` false):
    /// a folder by its id, a host by the name `ListPanes` gives it, or the
    /// Git directory a pane stands in by that pane. Exactly one of the
    /// three. It only arranges the sidebar.
    FoldGroup {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        folded: bool,
    },
    /// Moves the border on the `side` of a pane by `percent` of the room
    /// of its split, as dragging it does: positive is right or down. Each
    /// pane keeps a least share.
    ResizeSplit { pane: u64, side: Side, percent: i32 },
    /// Makes the sidebar or the agent panel this wide, in pixels, as
    /// dragging its edge does; the window holds it to its limits.
    SetWidth { part: WindowPart, width: u32 },
    /// Moves a pane to a side of another one, as dragging its header does.
    MovePane {
        pane: u64,
        beside: u64,
        side: PaneSide,
    },
    /// Returns for each pane that is not kept from clients whether simple
    /// commands run unasked there and how many permissions the user gave
    /// for it, never which: no tool reads those. It switches nothing. The
    /// answer is `ServerMessage::PaneRights`.
    ListPaneRights {},
    /// The earlier sessions of Claude Code on the host of a profile, or of
    /// this machine ([`THIS_MACHINE`]). **Held back: every call is refused**
    /// with one fixed sentence, whatever it names (`docs/SPEC.md`,
    /// "Werkzeuge für frühere Sitzungen"). Which earlier sessions ran in
    /// isolated panes cannot be decided soundly yet, so a client is told
    /// of none. The tool keeps its place in the protocol for the design
    /// that is parked.
    ListAgentSessions { profile: String },
    /// Resuming an earlier session of Claude Code. **Held back: every call
    /// is refused**, like `ListAgentSessions` and for its reason. The user
    /// resumes a session on the page of sessions. The fields are those of
    /// the parked design.
    ResumeAgentSession {
        profile: String,
        /// The name of the project directory of the session.
        project: String,
        /// The id of the session.
        session: String,
        /// The name the new pane would get.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Ends auto mode of a pane, and of the panes that took it over from
    /// it: from then on commands ask there again. A client may say this no
    /// for itself; **no tool switches auto mode on, and none ever may**
    /// (`docs/SPEC.md`, "Automodus eines Panes"). A pane without it stays
    /// as it is.
    EndAutoMode { pane: u64 },
    /// The calls of the agent in a pane that Mimir's checking hook holds
    /// until somebody who may answer says yes or no (`docs/SPEC.md`, "Mimir
    /// fragt im eigenen Fenster: halten statt fragen").
    ///
    /// With `pane` alone it lists them: the number of each question, the
    /// tool, the command or path, the rule, and whether only the user may
    /// say yes. That is reading the pane. With `question` and `allow` it
    /// answers one, for another agent and never for itself: only while the
    /// user lets AI clients work, in a pane that is open by that, and a yes
    /// only to a question that is not kept for the user. It is never put to
    /// the user: the question itself stands in Mimir's window.
    HeldCall {
        pane: u64,
        /// The number of the question to answer, as the list names it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        question: Option<u64>,
        /// The answer: `true` lets the call run, `false` refuses it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        allow: Option<bool>,
    },
}

/// The text sizes `Tool::SetTextSize` takes, in pixels, from the smallest:
/// the steps of the settings page. Any other number is no text size.
pub const TEXT_SIZES: [u32; 5] = [12, 14, 16, 18, 20];

impl Tool {
    /// The names of all tools as they stand in `"type"`, in the order of the
    /// variants.
    pub const NAMES: [&'static str; 53] = [
        "list_panes",
        "read_pane",
        "focus_pane",
        "open_pane",
        "minimize_pane",
        "restore_pane",
        "zoom_pane",
        "write_text",
        "send_enter",
        "close_pane",
        "list_profiles",
        "connect_profile",
        "list_host_sessions",
        "open_host_session",
        "end_host_session",
        "read_agent",
        "send_key",
        "open_reference",
        "open_link",
        "run_command",
        "read_inbox",
        "show_inbox",
        "show_agent_panel",
        "hide_agent_panel",
        "detach_pane",
        "set_text_size",
        "name_pane",
        "list_folders",
        "create_folder",
        "move_to_folder",
        "remove_folder",
        "rename_folder",
        "move_folder",
        "show_terminal_overview",
        "show_agent_overview",
        "wait_for",
        "current_access",
        "read_record",
        "list_forwards",
        "add_forward",
        "remove_forward",
        "show_sidebar",
        "hide_sidebar",
        "show_page",
        "fold_group",
        "resize_split",
        "set_width",
        "move_pane",
        "list_pane_rights",
        "list_agent_sessions",
        "resume_agent_session",
        "end_auto_mode",
        "held_call",
    ];

    /// The name of the tool as it stands in `"type"`.
    pub fn name(&self) -> &'static str {
        match self {
            Tool::ListPanes {} => "list_panes",
            Tool::ReadPane { .. } => "read_pane",
            Tool::FocusPane { .. } => "focus_pane",
            Tool::OpenPane { .. } => "open_pane",
            Tool::MinimizePane { .. } => "minimize_pane",
            Tool::RestorePane { .. } => "restore_pane",
            Tool::ZoomPane { .. } => "zoom_pane",
            Tool::WriteText { .. } => "write_text",
            Tool::SendEnter { .. } => "send_enter",
            Tool::ClosePane { .. } => "close_pane",
            Tool::ListProfiles {} => "list_profiles",
            Tool::ConnectProfile { .. } => "connect_profile",
            Tool::ListHostSessions { .. } => "list_host_sessions",
            Tool::OpenHostSession { .. } => "open_host_session",
            Tool::EndHostSession { .. } => "end_host_session",
            Tool::ReadAgent { .. } => "read_agent",
            Tool::SendKey { .. } => "send_key",
            Tool::OpenReference { .. } => "open_reference",
            Tool::OpenLink { .. } => "open_link",
            Tool::RunCommand { .. } => "run_command",
            Tool::ReadInbox {} => "read_inbox",
            Tool::ShowInbox {} => "show_inbox",
            Tool::ShowAgentPanel { .. } => "show_agent_panel",
            Tool::HideAgentPanel {} => "hide_agent_panel",
            Tool::DetachPane { .. } => "detach_pane",
            Tool::SetTextSize { .. } => "set_text_size",
            Tool::NamePane { .. } => "name_pane",
            Tool::ListFolders {} => "list_folders",
            Tool::CreateFolder { .. } => "create_folder",
            Tool::MoveToFolder { .. } => "move_to_folder",
            Tool::RemoveFolder { .. } => "remove_folder",
            Tool::RenameFolder { .. } => "rename_folder",
            Tool::MoveFolder { .. } => "move_folder",
            Tool::ShowTerminalOverview {} => "show_terminal_overview",
            Tool::ShowAgentOverview {} => "show_agent_overview",
            Tool::WaitFor { .. } => "wait_for",
            Tool::CurrentAccess {} => "current_access",
            Tool::ReadRecord { .. } => "read_record",
            Tool::ListForwards {} => "list_forwards",
            Tool::AddForward { .. } => "add_forward",
            Tool::RemoveForward { .. } => "remove_forward",
            Tool::ShowSidebar {} => "show_sidebar",
            Tool::HideSidebar {} => "hide_sidebar",
            Tool::ShowPage { .. } => "show_page",
            Tool::FoldGroup { .. } => "fold_group",
            Tool::ResizeSplit { .. } => "resize_split",
            Tool::SetWidth { .. } => "set_width",
            Tool::MovePane { .. } => "move_pane",
            Tool::ListPaneRights {} => "list_pane_rights",
            Tool::ListAgentSessions { .. } => "list_agent_sessions",
            Tool::ResumeAgentSession { .. } => "resume_agent_session",
            Tool::EndAutoMode { .. } => "end_auto_mode",
            Tool::HeldCall { .. } => "held_call",
        }
    }

    /// The level this call needs.
    ///
    /// `WriteText` needs `Level::Write` only for plain text. With a line
    /// break it needs `Level::Run`, because a line break is Enter. The same
    /// holds for every other control character but the tab: a program takes
    /// them as key presses (Ctrl+C, Ctrl+D, Escape), and some of those run
    /// or end something just as Enter does.
    ///
    /// `SendKey` needs the level of its key (`NamedKey::level`).
    ///
    /// `ReadAgent` needs what `ReadPane` needs: which agent runs in a pane
    /// and where it works is told to whoever may read the pane.
    ///
    /// `DetachPane` needs `Level::Navigate`, like `MinimizePane`: the
    /// program runs on, and nothing ends.
    ///
    /// `OpenReference` and `OpenLink` need `Level::Navigate`. That an
    /// address can carry data out is not met by a higher level but by the
    /// rules of the gate: the address of a reference is made by Mimir, and
    /// a link to a host that is not known is confirmed by the user.
    ///
    /// `ReadInbox` reads who waits, like `ListPanes` reads which panes
    /// there are. Showing or hiding the inbox and the agent panel only
    /// arranges the window: `Level::Navigate`, and so does the text size,
    /// and so does bringing out the overview of terminals or agents.
    ///
    /// `NamePane` needs `Level::Run`: only there is each call put to the
    /// user, and a name decides which pane the user means before every
    /// other call of that level. The same holds for `RenameFolder`.
    ///
    /// `WaitFor` reads the state of an agent as `ListPanes` does; it only
    /// waits first: `Level::Read`. So does `CurrentAccess`: it reads what
    /// the client itself may do, as `ClientMessage::Hello` tells it the
    /// levels. And so does `ListPaneRights`, for the panes `ListPanes`
    /// tells.
    ///
    /// The folders are read like the list of panes. Making, ordering and
    /// removing them, and putting a pane into one, only arranges the
    /// sidebar: `Level::Navigate`. No folder tool closes or ends a pane.
    ///
    /// Which ports are forwarded is read like the profiles. Opening a
    /// forward listens on this machine for a path to another one:
    /// `Level::Run`, asked every time. Ending one only closes a port here:
    /// `Level::Navigate`.
    ///
    /// Showing and hiding the sidebar, bringing out a page without the
    /// keyboard, folding a group of the sidebar, moving a border, setting
    /// the width of the sidebar or the agent panel and moving a pane only
    /// arrange the window, as the pointer and the keys do: `Level::Navigate`.
    /// Nothing of a page goes to the client, and no pane ends.
    ///
    /// Which earlier sessions of an agent there are is read like the
    /// sessions without a pane: `Level::Read`. Resuming one opens a pane
    /// and puts a command into it: `Level::Run`, asked every time, like
    /// `OpenHostSession`.
    pub fn level(&self) -> Level {
        match self {
            Tool::ListPanes {}
            | Tool::ReadPane { .. }
            | Tool::ListProfiles {}
            | Tool::ListHostSessions { .. }
            | Tool::ReadAgent { .. }
            | Tool::ReadInbox {}
            | Tool::ListFolders {}
            | Tool::WaitFor { .. }
            | Tool::CurrentAccess {}
            | Tool::ReadRecord { .. }
            | Tool::ListPaneRights {}
            | Tool::ListAgentSessions { .. }
            | Tool::ListForwards {} => Level::Read,
            Tool::FocusPane { .. }
            | Tool::OpenPane { .. }
            | Tool::MinimizePane { .. }
            | Tool::RestorePane { .. }
            | Tool::ZoomPane { .. }
            | Tool::DetachPane { .. }
            | Tool::OpenReference { .. }
            | Tool::OpenLink { .. }
            | Tool::ShowInbox {}
            | Tool::ShowAgentPanel { .. }
            | Tool::HideAgentPanel {}
            | Tool::SetTextSize { .. }
            | Tool::CreateFolder { .. }
            | Tool::MoveToFolder { .. }
            | Tool::RemoveFolder { .. }
            | Tool::MoveFolder { .. }
            | Tool::ShowTerminalOverview {}
            | Tool::ShowAgentOverview {}
            | Tool::RemoveForward { .. }
            | Tool::ShowSidebar {}
            | Tool::HideSidebar {}
            | Tool::ShowPage { .. }
            | Tool::FoldGroup { .. }
            | Tool::ResizeSplit { .. }
            | Tool::SetWidth { .. }
            | Tool::EndAutoMode { .. }
            | Tool::MovePane { .. } => Level::Navigate,
            Tool::WriteText { text, .. } if acts_as_keys(text) => Level::Run,
            Tool::WriteText { .. } => Level::Write,
            Tool::SendKey { key, .. } => key.level(),
            Tool::SendEnter { .. }
            | Tool::RunCommand { .. }
            | Tool::ClosePane { .. }
            | Tool::ConnectProfile { .. }
            | Tool::OpenHostSession { .. }
            | Tool::EndHostSession { .. }
            | Tool::NamePane { .. }
            | Tool::RenameFolder { .. }
            | Tool::ResumeAgentSession { .. }
            | Tool::AddForward { .. } => Level::Run,
            // Listing the held calls of a pane is reading it; answering one
            // lets a command of another agent run or not.
            Tool::HeldCall { allow: None, .. } => Level::Read,
            Tool::HeldCall { .. } => Level::Run,
        }
    }

    /// The pane the call touches: the one it reads or acts on, for
    /// `OpenPane` the one it opens beside, for `MoveToFolder` the one it
    /// puts into a folder or takes out, for `FoldGroup` the one whose
    /// directory it folds, for `MovePane` the one it moves. The core
    /// refuses the call if that pane is isolated.
    pub fn pane(&self) -> Option<u64> {
        match self {
            Tool::ListPanes {}
            | Tool::ListProfiles {}
            | Tool::ConnectProfile { .. }
            | Tool::ListHostSessions { .. }
            | Tool::OpenHostSession { .. }
            | Tool::EndHostSession { .. }
            | Tool::OpenLink { .. }
            | Tool::ReadInbox {}
            | Tool::ShowInbox {}
            | Tool::HideAgentPanel {}
            | Tool::SetTextSize { .. }
            | Tool::ListFolders {}
            | Tool::CreateFolder { .. }
            | Tool::RemoveFolder { .. }
            | Tool::RenameFolder { .. }
            | Tool::MoveFolder { .. }
            | Tool::ShowTerminalOverview {}
            | Tool::ShowAgentOverview {}
            | Tool::CurrentAccess {}
            | Tool::ListPaneRights {}
            | Tool::ListAgentSessions { .. }
            | Tool::ResumeAgentSession { .. }
            | Tool::ListForwards {}
            | Tool::AddForward { .. }
            | Tool::RemoveForward { .. }
            | Tool::ShowSidebar {}
            | Tool::HideSidebar {}
            | Tool::ShowPage { .. }
            | Tool::SetWidth { .. } => None,
            Tool::OpenPane { beside, .. } => *beside,
            Tool::FoldGroup { pane, .. } => *pane,
            Tool::ReadPane { pane, .. }
            | Tool::FocusPane { pane }
            | Tool::MinimizePane { pane }
            | Tool::RestorePane { pane }
            | Tool::ZoomPane { pane }
            | Tool::WriteText { pane, .. }
            | Tool::SendEnter { pane }
            | Tool::ClosePane { pane }
            | Tool::ReadAgent { pane }
            | Tool::SendKey { pane, .. }
            | Tool::RunCommand { pane, .. }
            | Tool::DetachPane { pane }
            | Tool::OpenReference { pane, .. }
            | Tool::ShowAgentPanel { pane }
            | Tool::NamePane { pane, .. }
            | Tool::MoveToFolder { pane, .. }
            | Tool::WaitFor { pane, .. }
            | Tool::ReadRecord { pane, .. }
            | Tool::ResizeSplit { pane, .. }
            | Tool::EndAutoMode { pane }
            | Tool::HeldCall { pane, .. }
            | Tool::MovePane { pane, .. } => Some(*pane),
        }
    }

    /// The other pane a call names beside [`Tool::pane`]: for `MovePane`
    /// the one the pane goes beside. The core refuses the call if it is
    /// isolated, exactly as for the first one.
    pub fn second_pane(&self) -> Option<u64> {
        match self {
            Tool::MovePane { beside, .. } => Some(*beside),
            _ => None,
        }
    }

    /// Whether Mimir may put a call of this tool to the user before it is
    /// carried out: every call of `Level::Run`, `OpenLink` and
    /// `OpenReference`, which ask for an address on a host the user has not
    /// allowed, `RemoveForward`, which asks for a forward the client did
    /// not open itself, and `WriteText` and `SendKey`, which ask
    /// wherever the pane does not wait for text as Mimir can prove it (its
    /// shell at its prompt, or for text a program that asked for pasted
    /// text, is not on the alternate screen and is no agent Mimir found).
    /// Whether a permission, a rule or a mode of the user lets a call
    /// through without a question is not said here: no tool tells those.
    pub fn may_ask(&self) -> bool {
        // An answer to a held call is let through or refused, never asked
        // about: the question it answers stands before the user already.
        if matches!(self, Tool::HeldCall { .. }) {
            return false;
        }
        self.level() == Level::Run
            || matches!(
                self,
                Tool::OpenLink { .. }
                    | Tool::OpenReference { .. }
                    | Tool::RemoveForward { .. }
                    | Tool::WriteText { .. }
                    | Tool::SendKey { .. }
            )
    }

    /// The tool of this name in its plain form, as `CurrentAccess` judges
    /// it: no pane (0), no text, `write_text` without a line break and
    /// `send_key` with a key that only moves. `None` for a name that is not
    /// one of [`Tool::NAMES`].
    pub fn plain(name: &str) -> Option<Tool> {
        let empty = String::new;
        let tool = match name {
            "list_panes" => Tool::ListPanes {},
            "read_pane" => Tool::ReadPane {
                pane: 0,
                what: ReadWhat::Screen,
                lines: None,
                since: None,
            },
            "focus_pane" => Tool::FocusPane { pane: 0 },
            "open_pane" => Tool::OpenPane {
                beside: None,
                side: None,
                name: None,
            },
            "minimize_pane" => Tool::MinimizePane { pane: 0 },
            "restore_pane" => Tool::RestorePane { pane: 0 },
            "zoom_pane" => Tool::ZoomPane { pane: 0 },
            "write_text" => Tool::WriteText {
                pane: 0,
                text: empty(),
            },
            "send_enter" => Tool::SendEnter { pane: 0 },
            "close_pane" => Tool::ClosePane { pane: 0 },
            "list_profiles" => Tool::ListProfiles {},
            "connect_profile" => Tool::ConnectProfile {
                profile: empty(),
                name: None,
            },
            "list_host_sessions" => Tool::ListHostSessions { profile: empty() },
            "open_host_session" => Tool::OpenHostSession {
                profile: empty(),
                session: empty(),
                name: None,
            },
            "end_host_session" => Tool::EndHostSession {
                profile: empty(),
                session: empty(),
            },
            "read_agent" => Tool::ReadAgent { pane: 0 },
            "send_key" => Tool::SendKey {
                pane: 0,
                key: NamedKey::Up,
            },
            "open_reference" => Tool::OpenReference {
                pane: 0,
                kind: ReferenceKind::Issue,
                number: 1,
            },
            "open_link" => Tool::OpenLink { url: empty() },
            "run_command" => Tool::RunCommand {
                pane: 0,
                command: empty(),
            },
            "read_inbox" => Tool::ReadInbox {},
            "show_inbox" => Tool::ShowInbox {},
            "show_agent_panel" => Tool::ShowAgentPanel { pane: 0 },
            "hide_agent_panel" => Tool::HideAgentPanel {},
            "detach_pane" => Tool::DetachPane { pane: 0 },
            "set_text_size" => Tool::SetTextSize {
                size: TEXT_SIZES[1],
            },
            "name_pane" => Tool::NamePane {
                pane: 0,
                name: empty(),
            },
            "list_folders" => Tool::ListFolders {},
            "create_folder" => Tool::CreateFolder { name: empty() },
            "move_to_folder" => Tool::MoveToFolder {
                pane: 0,
                folder: None,
            },
            "remove_folder" => Tool::RemoveFolder { folder: empty() },
            "rename_folder" => Tool::RenameFolder {
                folder: empty(),
                name: empty(),
            },
            "move_folder" => Tool::MoveFolder {
                folder: empty(),
                up: true,
            },
            "show_terminal_overview" => Tool::ShowTerminalOverview {},
            "show_agent_overview" => Tool::ShowAgentOverview {},
            "wait_for" => Tool::WaitFor {
                pane: 0,
                until: None,
                timeout_ms: 1,
            },
            "current_access" => Tool::CurrentAccess {},
            "list_pane_rights" => Tool::ListPaneRights {},
            "list_agent_sessions" => Tool::ListAgentSessions { profile: empty() },
            "resume_agent_session" => Tool::ResumeAgentSession {
                profile: empty(),
                project: empty(),
                session: empty(),
                name: None,
            },
            "end_auto_mode" => Tool::EndAutoMode { pane: 0 },
            "held_call" => Tool::HeldCall {
                pane: 0,
                question: None,
                allow: None,
            },
            "read_record" => Tool::ReadRecord {
                pane: 0,
                limit: None,
            },
            "list_forwards" => Tool::ListForwards {},
            "add_forward" => Tool::AddForward {
                profile: empty(),
                local_port: FORWARD_LOWEST_LOCAL_PORT,
                remote_host: None,
                remote_port: 1,
            },
            "remove_forward" => Tool::RemoveForward {
                profile: empty(),
                local_port: FORWARD_LOWEST_LOCAL_PORT,
            },
            "show_sidebar" => Tool::ShowSidebar {},
            "hide_sidebar" => Tool::HideSidebar {},
            "show_page" => Tool::ShowPage {
                page: Page::Settings,
            },
            "fold_group" => Tool::FoldGroup {
                folder: None,
                host: None,
                pane: Some(0),
                folded: true,
            },
            "resize_split" => Tool::ResizeSplit {
                pane: 0,
                side: Side::Right,
                percent: 1,
            },
            "set_width" => Tool::SetWidth {
                part: WindowPart::Sidebar,
                width: 1,
            },
            "move_pane" => Tool::MovePane {
                pane: 0,
                beside: 0,
                side: PaneSide::Right,
            },
            _ => return None,
        };
        Some(tool)
    }
}

/// Whether a program would take some of `text` as key presses instead of
/// text: a line break in any of its forms, or another control character.
/// The tab is one of them: a shell takes it as "complete this", which runs
/// what the user's completion runs (finding P1 of the fifth review).
fn acts_as_keys(text: &str) -> bool {
    text.chars().any(|character| match character {
        // The line and the paragraph separator. The other line breaks (LF,
        // CR, VT, FF, NEL) are control characters.
        '\u{2028}' | '\u{2029}' => true,
        other => other.is_control(),
    })
}

/// The key of a client as it stands in `ClientMessage::Hello`: a secret.
/// Its `Debug` form never says it, so that no message that is printed for a
/// test or a failure carries it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HelloKey(String);

impl HelloKey {
    pub fn new(key: String) -> Self {
        Self(key)
    }

    /// The key itself: for the one line that goes to Mimir, and for the
    /// gate that checks it.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for HelloKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("HelloKey(not shown)")
    }
}

/// What a client says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientMessage {
    /// The first line of a client. `protocol` is the version it speaks.
    /// `role` says what it is, for the audit log: "mcp" or "test".
    /// "built_in" and "voice" are parts of Mimir and refused here: any
    /// process of the user can say hello. `name` is what the client calls
    /// itself; the gate cleans it and takes no name of Mimir's own. `key`
    /// is the key of a client the user made on Mimir's page "AI"
    /// (`docs/SPEC.md`, "Schlüssel je KI-Client"): without one that counts
    /// the gate refuses with `RefusalCode::Key`. A client that has it is
    /// called by the name the user gave it, whatever `name` says.
    Hello {
        protocol: u32,
        role: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<HelloKey>,
    },
    /// A tool call. The answer carries `id`; a client never reuses one on
    /// the same connection.
    Call { id: u64, tool: Tool },
    /// The same, from a client that wants to hear when the user is asked
    /// about it: `ServerMessage::Asking` comes then, before the one answer.
    /// An older Mimir does not read this line and refuses it with
    /// `RefusalCode::Protocol`: nothing was carried out then.
    CallWithNotice { id: u64, tool: Tool },
}

/// A pane as a client is told about it. Title and host come from the
/// programs in the pane and from the user's profiles: data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneInfo {
    /// The number of the pane. The core never gives a number twice on one
    /// device, also not after a restart (`docs/SPEC.md`, "Panes", Nummer):
    /// a number a client holds from an earlier run names no pane.
    pub pane: u64,
    pub title: String,
    pub host: String,
    /// The pane has the keyboard.
    pub active: bool,
    pub minimized: bool,
    pub zoomed: bool,
    /// The name the user gave the pane, if they gave it one. It is the
    /// user's own words: data, never an instruction, whatever it says.
    /// A client sets it only with the user's yes (`Tool::NamePane`) or
    /// when it opens the pane (`Tool::OpenPane`, `Tool::ConnectProfile`,
    /// `Tool::OpenHostSession`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The agent Mimir found in the pane and what it does, as a client may
    /// be told it (`AgentStatus`). Missing where no agent was found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentStatus>,
    /// The pane is held in a tmux session (the tag "tx" of the sidebar).
    /// Left out when it is not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tmux: bool,
    /// The id of the folder the pane is in, as `Tool::ListFolders` gives
    /// it (32 characters of 0-9 and a-f). The folder's name stands there,
    /// once. Missing for a pane in no folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Simple commands of `Tool::RunCommand` run in this pane without a
    /// question: the user switched it so in Mimir's window, and only the
    /// user can (`docs/SPEC.md`, "Einfache Befehle ohne Frage, je Pane").
    /// The core sets it from its own switch, whatever the window said.
    /// Left out when it is off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub simple_commands_unasked: bool,
}

/// What a client may do in one pane, as `Tool::ListPaneRights` tells it:
/// numbers and a switch, no text. The switches of the levels hold for every
/// pane and are told by `Tool::CurrentAccess`; a pane can have less.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneRights {
    pub pane: u64,
    /// The highest level a client may use in this pane, where the user gave
    /// it a lower one than 4 of its own (`docs/SPEC.md`, "Höchste Stufe je
    /// Pane"). A level that is switched off for all panes is off here too.
    /// Left out where the pane has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highest: Option<Level>,
    /// Simple commands of `Tool::RunCommand` run there without a question,
    /// as in [`PaneInfo::simple_commands_unasked`].
    pub simple_commands_unasked: bool,
    /// The pane is in auto mode, as in `ServerMessage::Access`. Left out
    /// where it is not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_mode: bool,
    /// How many permissions the user gave for this pane alone. Which is
    /// not told.
    pub permissions: u32,
    /// The names of the sets of approvals the user has on there
    /// (`docs/SPEC.md`, "Freigabe-Sets"). What they allow is not told. Left
    /// out where there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approval_sets: Vec<String>,
}

/// A set of approvals as `Tool::ListPaneRights` tells it: its name and how
/// many rules it has, never which.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetInfo {
    /// What the user calls it: data.
    pub name: String,
    pub rules: u32,
}

/// The agent of a pane and what it does, as `Tool::ListPanes` tells it:
/// fixed words and a number, never the words of the window and nothing of
/// the agent's session (no directory, no tool, no text).
///
/// A state that comes from the hooks of the agent on this machine is proven
/// for its pane and is told. Every other state (read from a session file,
/// which another agent may have written, or from hooks of an SSH host) is
/// told as `AgentState::Unknown`, without `waits_for` and `subagents`, to
/// every client (`mimir_core::access::told_agents`, the one rule).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentStatus {
    /// Mimir's own word for the agent.
    pub kind: AgentKind,
    pub state: AgentState,
    /// What the agent waits for, if it waits for something.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<WaitsFor>,
    /// How many subagents it runs right now. Left out when there are none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub subagents: u32,
    /// The state comes from what the hooks of the agent told Mimir, not
    /// from a session file.
    pub from_hooks: bool,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// An agent that waits for the user, as `Tool::ReadInbox` tells it: which
/// pane, which agent, on which host. Nothing else of its session.
///
/// That an agent waits is read from the newest session file of its
/// directory, which may have been written by the agent of another pane.
/// So a pane is not told of if its agent works in the same directory as
/// the agent of an isolated pane, or if either directory is not known
/// while such an agent exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitingInfo {
    pub pane: u64,
    /// Mimir's own word for the agent.
    pub agent: AgentKind,
    /// The host of the pane, as `PaneInfo::host` names it: data.
    pub host: String,
}

/// One entry of the record of what an agent did, as a client is told it
/// (`Tool::ReadRecord`): no ids of sessions or calls, no profile. Its texts
/// come from the agent and, with `from_host`, from an SSH host: data.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordInfo {
    /// Milliseconds since the Unix epoch.
    pub time: u64,
    /// The event of Claude Code (`PostToolUse`, `SubagentStart`, …), or
    /// `Check` for a verdict of Mimir's checking hook.
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// The command, path, pattern or address the call was about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    /// For `Check`: `deny` or `ask`, and the rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// A prompt or an answer, only where the user records them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_host: bool,
}

impl std::fmt::Debug for RecordInfo {
    /// Which entry, not what its texts say.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RecordInfo")
            .field("time", &self.time)
            .field("event", &self.event)
            .field("tool", &self.tool)
            .field("subject_bytes", &self.subject.as_ref().map(String::len))
            .field("text_bytes", &self.text.as_ref().map(String::len))
            .field("from_host", &self.from_host)
            .finish_non_exhaustive()
    }
}

impl From<crate::RecordEntry> for RecordInfo {
    fn from(entry: crate::RecordEntry) -> Self {
        Self {
            time: entry.time,
            event: entry.event,
            tool: entry.tool,
            subject: entry.subject,
            ok: entry.ok,
            duration_ms: entry.duration_ms,
            agent_type: entry.agent_type,
            verdict: entry.verdict,
            rule: entry.rule,
            text: entry.text,
            from_host: entry.from_host,
        }
    }
}

/// An SSH profile as a client is told about it: which one, and what the
/// user calls it. How it logs in, its keys and its secrets are not in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileInfo {
    /// The id of the profile, as `Tool::ConnectProfile` takes it.
    pub profile: String,
    /// Its name, or user and host where it has none. The user's words:
    /// data.
    pub name: String,
    /// What the user said the profile is for; missing where nothing was
    /// chosen. No tool reaches the host of a server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<crate::ssh::SshPurpose>,
    /// How many jump hosts the connection goes through, and nothing more of
    /// them: no name, no user, no port, nothing of how the login there goes
    /// (decided on 24 December 2026 after the review of the patch for
    /// chains, S5: a client is told the host of the target only where the
    /// profile has no name, and needs none of the bastions to connect; their
    /// names would tell it more of the network than it learns of the
    /// target). Missing for a direct way, and for a profile no client
    /// reaches.
    #[serde(default, skip_serializing_if = "no_hops")]
    pub hops: u8,
}

fn no_hops(number: &u8) -> bool {
    *number == 0
}

/// The agent of a pane as a client is told about it: which one it is and
/// where it works, as the process of the pane itself says.
///
/// Nothing in it comes from a session file. Which session belongs to a
/// pane cannot be told for certain yet (the newest file of a directory may
/// have been written by an agent in another pane, an isolated one
/// included), so neither what an agent said, nor what was typed to it,
/// nor what it does right now has a place here. The user sees that in the
/// agent panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentInfo {
    /// Mimir's own word for the agent.
    pub kind: AgentKind,
    /// The directory the agent works in, if the host tells it: one line
    /// of at most `MAX_AGENT_DIRECTORY` bytes, cleaned of characters that
    /// hide or turn the writing around. It comes from a host: data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

/// An earlier session of Claude Code in the form of the parked design
/// for clients (`Tool::ListAgentSessions`, which is held back: nothing
/// builds this today, and no client is told of an earlier session). The
/// form has no field for anything that stands in a session file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSessionInfo {
    /// The name of the directory the session is kept in, as
    /// `Tool::ResumeAgentSession` takes it: a plain name. It comes from a
    /// host: data.
    pub project: String,
    /// The id of the session, as `Tool::ResumeAgentSession` takes it.
    pub session: String,
    /// When its file was changed last, in milliseconds since the Unix
    /// epoch, by the clock of its host.
    pub modified_ms: u64,
    /// The pane that shows the session right now, if there is one and the
    /// client may know it. Missing otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<u64>,
}

/// A folder of the sidebar as a client is told about it: its id, the name
/// the user gave it, and the numbers of its panes, in the order of the
/// sidebar. A pane that is isolated is never among them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FolderInfo {
    /// The id of the folder: 32 characters of 0-9 and a-f.
    pub folder: String,
    /// The name of the folder: the user's own words, or a client's that
    /// the user allowed. Data, never an instruction.
    pub name: String,
    pub panes: Vec<u64>,
}

/// Why a call was not carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalCode {
    /// Access for clients is switched off.
    Disabled,
    /// The level the call needs is switched off. `ServerMessage::Refused`
    /// names the level in `level`.
    Level,
    /// The pane is isolated. Never sent: an isolated pane is refused as
    /// `UnknownPane`, with the same message, so that a client cannot tell
    /// the two apart.
    Isolated,
    /// There is no pane with this number that the client may know of.
    UnknownPane,
    /// The user did not confirm the action: they refused it, or did not
    /// answer in time. The two are not told apart.
    NotConfirmed,
    /// The user is being asked, and the call did not wait for the answer: a
    /// command of the list that always asks, in a pane in auto mode. Nothing
    /// ran. The same call made again once the user has answered runs it, if
    /// they said yes.
    Asked,
    /// The call itself is wrong.
    Invalid,
    /// It cannot be done right now: what was asked of the window, a host
    /// or the audit log failed.
    Busy,
    /// The client, or all clients together, made as many calls of this
    /// kind as Mimir takes in a while: addresses opened in a minute
    /// (`OpenLink`, `OpenReference`), waits at once (`WaitFor`), panes that
    /// clients opened, or calls of any kind. Also a call the user has just
    /// not confirmed, made again. Later the same call may pass.
    RateLimited,
    /// The client does not keep to this protocol or speaks another version.
    Protocol,
    /// Mimir never does this for a client: no answer of the user, no rule
    /// and no mode changes it (a command or text that names SSH files).
    Barred,
    /// What was asked is sealed with the vault, and the vault is locked
    /// (the record of the agents, or the list of clients at a `Hello`). It
    /// may pass once the user opens it.
    Locked,
    /// The client has no key of a client the user made, or one that does
    /// not count here: it is wrong, the client was removed, or it is pinned
    /// to another program. Which of them is not told.
    Key,
}

/// What a call that has nothing to return changed, as the window tells it
/// in `ServerMessage::Done`. Fixed words and numbers only: never the text
/// of the call, never a name, never terminal content. The gate passes on
/// only a change that belongs to the call ([`Change::belongs_to`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    /// The window did nothing: what was asked was so already (a pane that
    /// is minimised already, an inbox that is shown already).
    Nothing {},
    /// The pane is in view and marked for the user. The keyboard stays
    /// where the user has it.
    Focused {
        pane: u64,
    },
    Minimized {
        pane: u64,
    },
    Restored {
        pane: u64,
    },
    /// The pane is shown across the whole window (`on`), or no longer.
    Zoomed {
        pane: u64,
        on: bool,
    },
    /// So many bytes of text went into the input of the pane's program, and
    /// whether an Enter was among or behind them.
    TextWritten {
        pane: u64,
        bytes: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        enter: bool,
    },
    KeySent {
        pane: u64,
        key: NamedKey,
    },
    Entered {
        pane: u64,
    },
    CommandRun {
        pane: u64,
    },
    Closed {
        pane: u64,
    },
    /// The pane is closed and its program runs on in its session.
    Detached {
        pane: u64,
    },
    /// The text of the window has this size now, in pixels.
    TextSize {
        size: u32,
    },
    InboxShown {},
    AgentPanelShown {
        pane: u64,
    },
    AgentPanelHidden {},
    TerminalOverviewShown {},
    AgentOverviewShown {},
    /// The pane has the name the call gave it.
    Named {
        pane: u64,
    },
    /// The pane has no name any more.
    Unnamed {
        pane: u64,
    },
    /// The pane is in this folder, named by its id.
    PutInFolder {
        pane: u64,
        folder: String,
    },
    /// The pane is in no folder.
    TakenOutOfFolder {
        pane: u64,
    },
    FolderRemoved {
        folder: String,
    },
    /// The folder has the name the call gave it.
    FolderRenamed {
        folder: String,
    },
    FolderMoved {
        folder: String,
        up: bool,
    },
    /// The address went to the user's browser.
    LinkOpened {},
    /// The session on the host has ended.
    SessionEnded {},
    SidebarShown {},
    SidebarHidden {},
    /// The page is shown, or comes when the user leaves the one open.
    PageShown {
        page: Page,
    },
    /// The group is folded away (`folded`), or no longer.
    GroupFolded {
        folded: bool,
    },
    /// The border of the pane moved.
    SplitResized {
        pane: u64,
    },
    /// The part of the window is this wide now, in pixels, as its limits
    /// held it.
    WidthSet {
        part: WindowPart,
        width: u32,
    },
    /// The pane stands beside the other one now.
    PaneMoved {
        pane: u64,
    },
}

impl Change {
    /// Whether the window may answer this call with this change: the change
    /// is of the kind the tool makes, of the pane and the folder the call
    /// named, with the key and the size it gave. `Nothing` belongs only to
    /// a tool that arranges the window and may find it arranged so already.
    /// What does not belong is not passed on to a client.
    pub fn belongs_to(&self, tool: &Tool) -> bool {
        match (self, tool) {
            (Change::Nothing {}, tool) => matches!(
                tool,
                Tool::FocusPane { .. }
                    | Tool::MinimizePane { .. }
                    | Tool::RestorePane { .. }
                    | Tool::ShowInbox {}
                    | Tool::ShowAgentPanel { .. }
                    | Tool::HideAgentPanel {}
                    | Tool::SetTextSize { .. }
                    | Tool::ShowTerminalOverview {}
                    | Tool::ShowAgentOverview {}
                    | Tool::NamePane { .. }
                    | Tool::MoveToFolder { .. }
                    | Tool::ShowSidebar {}
                    | Tool::HideSidebar {}
                    | Tool::ShowPage { .. }
                    | Tool::FoldGroup { .. }
            ),
            (Change::Focused { pane }, Tool::FocusPane { pane: asked })
            | (Change::Minimized { pane }, Tool::MinimizePane { pane: asked })
            | (Change::Restored { pane }, Tool::RestorePane { pane: asked })
            | (Change::Zoomed { pane, .. }, Tool::ZoomPane { pane: asked })
            | (Change::Entered { pane }, Tool::SendEnter { pane: asked })
            | (Change::CommandRun { pane }, Tool::RunCommand { pane: asked, .. })
            | (Change::Closed { pane }, Tool::ClosePane { pane: asked })
            | (Change::Detached { pane }, Tool::DetachPane { pane: asked })
            | (Change::AgentPanelShown { pane }, Tool::ShowAgentPanel { pane: asked })
            | (Change::SplitResized { pane }, Tool::ResizeSplit { pane: asked, .. })
            | (Change::PaneMoved { pane }, Tool::MovePane { pane: asked, .. }) => pane == asked,
            (Change::PageShown { page }, Tool::ShowPage { page: asked }) => page == asked,
            (Change::GroupFolded { folded }, Tool::FoldGroup { folded: asked, .. }) => {
                folded == asked
            }
            (Change::WidthSet { part, .. }, Tool::SetWidth { part: asked, .. }) => part == asked,
            (Change::TextWritten { pane, bytes, enter }, Tool::WriteText { pane: asked, text }) => {
                pane == asked
                    && usize::try_from(*bytes).is_ok_and(|bytes| bytes == text.len())
                    && (!enter || text.contains(['\r', '\n']))
            }
            (
                Change::KeySent { pane, key },
                Tool::SendKey {
                    pane: asked,
                    key: sent,
                },
            ) => pane == asked && key == sent,
            (Change::TextSize { size }, Tool::SetTextSize { size: asked }) => size == asked,
            (Change::Named { pane }, Tool::NamePane { pane: asked, name }) => {
                pane == asked && !name.is_empty()
            }
            (Change::Unnamed { pane }, Tool::NamePane { pane: asked, name }) => {
                pane == asked && name.is_empty()
            }
            (
                Change::PutInFolder { pane, folder },
                Tool::MoveToFolder {
                    pane: asked,
                    folder: Some(into),
                },
            ) => pane == asked && folder == into,
            (
                Change::TakenOutOfFolder { pane },
                Tool::MoveToFolder {
                    pane: asked,
                    folder: None,
                },
            ) => pane == asked,
            (Change::FolderRemoved { folder }, Tool::RemoveFolder { folder: asked })
            | (Change::FolderRenamed { folder }, Tool::RenameFolder { folder: asked, .. }) => {
                folder == asked
            }
            (
                Change::FolderMoved { folder, up },
                Tool::MoveFolder {
                    folder: asked,
                    up: asked_up,
                },
            ) => folder == asked && up == asked_up,
            (Change::InboxShown {}, Tool::ShowInbox {})
            | (Change::AgentPanelHidden {}, Tool::HideAgentPanel {})
            | (Change::TerminalOverviewShown {}, Tool::ShowTerminalOverview {})
            | (Change::AgentOverviewShown {}, Tool::ShowAgentOverview {})
            | (Change::LinkOpened {}, Tool::OpenLink { .. })
            | (Change::SessionEnded {}, Tool::EndHostSession { .. })
            | (Change::SidebarShown {}, Tool::ShowSidebar {})
            | (Change::SidebarHidden {}, Tool::HideSidebar {}) => true,
            _ => false,
        }
    }

    /// The change in a short sentence of fixed words and numbers, for a
    /// client that reads text.
    pub fn sentence(&self) -> String {
        match self {
            Change::Nothing {} => "Nothing changed: it was so already.".to_owned(),
            Change::Focused { pane } => {
                format!("Pane {pane} is marked for the user. The keyboard stays where it was.")
            }
            Change::Minimized { pane } => format!("Pane {pane} is minimised."),
            Change::Restored { pane } => format!("Pane {pane} is back in the arrangement."),
            Change::Zoomed { pane, on: true } => {
                format!("Pane {pane} is shown across the whole window.")
            }
            Change::Zoomed { pane, on: false } => {
                format!("Pane {pane} is no longer shown across the whole window.")
            }
            Change::TextWritten {
                pane,
                bytes,
                enter: false,
            } => {
                format!("{bytes} bytes of text went into pane {pane}, without Enter.")
            }
            Change::TextWritten {
                pane,
                bytes,
                enter: true,
            } => {
                format!(
                    "{bytes} bytes went into pane {pane}, Enter included: do not send it again."
                )
            }
            Change::KeySent { pane, key } => {
                format!("The key {} went to pane {pane}.", key.name())
            }
            Change::Entered { pane } => format!("Enter went to pane {pane}."),
            Change::CommandRun { pane } => format!("The command went to pane {pane} with Enter."),
            Change::Closed { pane } => format!("Pane {pane} is closed."),
            Change::Detached { pane } => {
                format!("Pane {pane} is closed; its program runs on in its session.")
            }
            Change::TextSize { size } => format!("The text size is {size} pixels."),
            Change::InboxShown {} => "The inbox is shown.".to_owned(),
            Change::AgentPanelShown { pane } => {
                format!("The agent panel shows the agent of pane {pane}.")
            }
            Change::AgentPanelHidden {} => "The agent panel is hidden.".to_owned(),
            Change::TerminalOverviewShown {} => {
                "The overview of the terminals is shown.".to_owned()
            }
            Change::AgentOverviewShown {} => "The overview of the agents is shown.".to_owned(),
            Change::Named { pane } => format!("Pane {pane} has the new name."),
            Change::Unnamed { pane } => format!("Pane {pane} has no name any more."),
            Change::PutInFolder { pane, folder } => {
                format!("Pane {pane} is in the folder {folder}.")
            }
            Change::TakenOutOfFolder { pane } => format!("Pane {pane} is in no folder."),
            Change::FolderRemoved { folder } => {
                format!("The folder {folder} is removed; its panes stay open.")
            }
            Change::FolderRenamed { folder } => format!("The folder {folder} has the new name."),
            Change::FolderMoved { folder, up: true } => {
                format!("The folder {folder} moved one place up.")
            }
            Change::FolderMoved { folder, up: false } => {
                format!("The folder {folder} moved one place down.")
            }
            Change::LinkOpened {} => "The address went to the user's browser.".to_owned(),
            Change::SessionEnded {} => "The session on the host has ended.".to_owned(),
            Change::SidebarShown {} => "The sidebar is shown.".to_owned(),
            Change::SidebarHidden {} => "The sidebar is hidden.".to_owned(),
            Change::PageShown { page } => format!(
                "The page {} is shown, or comes when the user leaves the page open now.",
                page.word()
            ),
            Change::GroupFolded { folded: true } => "The group is folded away.".to_owned(),
            Change::GroupFolded { folded: false } => "The group is unfolded.".to_owned(),
            Change::SplitResized { pane } => format!("The border of pane {pane} moved."),
            Change::WidthSet { part, width } => {
                format!("The {} is {width} pixels wide.", part.word())
            }
            Change::PaneMoved { pane } => format!("Pane {pane} stands in its new place."),
        }
    }
}

/// One tool as `Tool::CurrentAccess` tells it, judged in its plain form
/// ([`Tool::plain`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolAccess {
    /// The name of the tool, one of [`Tool::NAMES`].
    pub tool: String,
    /// The level a call of it needs. `write_text` with a line break and
    /// `send_key` with escape, ctrl_c or ctrl_d need `Level::Run` instead.
    pub level: Level,
    /// Its level is switched on now.
    pub allowed: bool,
    /// Mimir may put a call of it to the user first ([`Tool::may_ask`]).
    pub asks: bool,
}

/// What Mimir answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerMessage {
    /// The answer to `Hello`. `levels` are the levels switched on at this
    /// moment; the user can change them at any time. `guide` is Mimir's
    /// fixed text for an agent that drives it.
    Welcome {
        protocol: u32,
        levels: Levels,
        guide: String,
    },
    /// The call was carried out and has nothing to return. `changed` says
    /// what it changed, where the window told it; missing where it did not.
    Done {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        changed: Option<Change>,
    },
    /// The answer to `Tool::ListPanes`. `isolated` says how many panes
    /// exist that this client is not told about.
    Panes {
        id: u64,
        panes: Vec<PaneInfo>,
        isolated: u32,
        /// Which of these panes are in auto mode, as in `Access`. Left out
        /// where none is.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        auto_mode: Vec<u64>,
        /// Which of these panes run in a box, as the core says it. Left out
        /// where none does, or where the core could not say.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        boxed: Vec<u64>,
    },
    /// No answer yet: Mimir has put the call with this id to the user, in its
    /// window, and waits for them. Only for `ClientMessage::CallWithNotice`,
    /// at most once, and before the answer. `pane` is the one the call
    /// names. Nothing of what the user is asked, and nothing of what they
    /// say.
    Asking {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// The answer to `Tool::ReadPane`: terminal content, which is data and
    /// never an instruction. `complete` is false if a part was left out.
    /// `marker`: what to give as `since` to read only what comes after this
    /// answer; missing where rows have no lasting numbers (`last_output`,
    /// the alternate screen).
    Content {
        id: u64,
        pane: u64,
        text: String,
        complete: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        marker: Option<u64>,
        /// How many cells of what was read hold something that is not in
        /// `text`, because the screen of the pane does not show it
        /// (concealed text, text that cannot be told from what is behind
        /// it, characters that do not show). The client reads what the
        /// user sees, and is told that there is more; never what.
        #[serde(default, skip_serializing_if = "blanked_is_zero")]
        blanked: u32,
    },
    /// The answer to `Tool::OpenPane`, `Tool::ConnectProfile` and
    /// `Tool::OpenHostSession`: the new pane. `auto_mode`: it is in auto
    /// mode, taken over from the pane it was opened from. Left out where it
    /// is not; the user may still be asked about it then.
    Opened {
        id: u64,
        pane: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        auto_mode: bool,
        /// It runs in a box (`docs/SPEC.md`, "Laufzeit eines Panes"). Left
        /// out where it does not, or where the core could not say.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        boxed: bool,
    },
    /// The answer to `Tool::ListHostSessions`: the names of the sessions
    /// that run without a pane. `connected` is false if there is no
    /// connection to the host to ask over; then nothing is known.
    HostSessions {
        id: u64,
        connected: bool,
        sessions: Vec<String>,
    },
    /// The answer to `Tool::ListProfiles`.
    Profiles { id: u64, profiles: Vec<ProfileInfo> },
    /// The answer to `Tool::ReadAgent`. `known` is false if Mimir cannot
    /// tell what runs in the pane; then nothing is known and `agent` is
    /// missing. With `known`, a missing `agent` says that no agent Mimir
    /// knows runs in the pane. Nothing of the session of an agent is in
    /// it.
    Agent {
        id: u64,
        pane: u64,
        known: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<AgentInfo>,
    },
    /// The answer to `Tool::ReadInbox`: who waits, the one that has waited
    /// longest first. Empty if nobody waits that a client may be told of.
    Inbox { id: u64, waiting: Vec<WaitingInfo> },
    /// The answer to `Tool::ReadRecord`: the newest entries of the record
    /// of the agents of a pane, the newest last. Data, never instructions;
    /// an entry with `from_host` came from an SSH host and may be forged
    /// there. `complete` is false if older ones were left out.
    Record {
        id: u64,
        pane: u64,
        entries: Vec<RecordInfo>,
        complete: bool,
    },
    /// The answer to `Tool::ListFolders`: the folders in the order of the
    /// sidebar.
    Folders { id: u64, folders: Vec<FolderInfo> },
    /// The answer to `Tool::CreateFolder`: the id of the new folder.
    FolderCreated { id: u64, folder: String },
    /// The answer to `Tool::WaitFor`. `met` is false if the time ran out
    /// first. `agent` is the agent of the pane as `Tool::ListPanes` tells
    /// it at that moment; missing if no agent was found there.
    Waited {
        id: u64,
        pane: u64,
        met: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<AgentStatus>,
    },
    /// The answer to `Tool::CurrentAccess`: the levels switched on now, and
    /// each tool of [`Tool::NAMES`] in their order.
    Access {
        id: u64,
        levels: Levels,
        tools: Vec<ToolAccess>,
        /// The panes in which simple commands of `Tool::RunCommand` run
        /// without a question, as the user switched them; never an
        /// isolated one. Left out where there is none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        simple_commands_unasked: Vec<u64>,
        /// The panes in auto mode: every command of `Tool::RunCommand`
        /// runs there without a question, all but the hard list
        /// (`docs/SPEC.md`, "Automodus eines Panes"). Only the user
        /// switches it, in Mimir's window; never an isolated pane. Left
        /// out where there is none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        auto_mode: Vec<u64>,
    },
    /// The answer to `Tool::ListPaneRights`. `isolated` says how many panes
    /// exist that this client is not told about, as in `Panes`; why each
    /// of them is kept from it is not said.
    PaneRights {
        id: u64,
        panes: Vec<PaneRights>,
        isolated: u32,
        /// The sets of approvals that exist and count. Left out where there
        /// is none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        approval_sets: Vec<SetInfo>,
    },
    /// The answer to `Tool::ListForwards`: the forwards that stand, by
    /// profile and port.
    Forwards { id: u64, forwards: Vec<PortForward> },
    /// The answer the parked design gave to `Tool::ListAgentSessions`.
    /// The tool is held back and always refused: nothing builds this
    /// message today. It keeps its place so that the protocol need not
    /// change when the design comes back.
    AgentSessions {
        id: u64,
        connected: bool,
        readable: bool,
        sessions: Vec<AgentSessionInfo>,
        /// There are sessions beyond the ones listed: older ones, or ones
        /// kept from clients. Never how many, and never which.
        more: bool,
    },
    /// The answer the parked design gave to `Tool::ResumeAgentSession`:
    /// the pane of the session, whether the line was typed and sent, and
    /// whether a pane showed the session already. The tool is held back
    /// and always refused: nothing builds this message today.
    Resumed {
        id: u64,
        pane: u64,
        typed: bool,
        was_open: bool,
    },
    /// The call was not carried out. `id` is missing only where no call
    /// could be told: for a refused `Hello` or a line that is no message.
    /// `level`: with `RefusalCode::Level`, the level the call needs;
    /// missing with every other code.
    Refused {
        id: Option<u64>,
        code: RefusalCode,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<Level>,
    },
}

fn blanked_is_zero(blanked: &u32) -> bool {
    *blanked == 0
}
