//! Messages of the control interface, shared by core, UI and tests.
//!
//! A client sends a `Request` and gets exactly one `Response`. `Event`s tell
//! a client what happens in the core without being asked. Inside one process
//! the messages travel as values; on a socket each one is a line of JSON
//! (tests/wire_format.rs pins that form).

use std::fmt;

use serde::{Deserialize, Serialize};

pub mod agent_event;
pub mod control;
pub mod copies;
pub mod cut;
mod held;
pub mod hidden;
pub mod host_check;
pub mod host_lines;
mod host_sessions;
pub mod host_truth;
mod in_front;
pub mod open_place;
mod past;
pub mod permission_mode;
pub mod reach;
mod runtime;
pub mod ssh;

pub use agent_event::{AgentEvent, AgentEventKind};
pub use copies::{CopyLeftBehind, CopyToAdjust};
pub use held::{HeldCall, HeldOutcome};
pub use host_check::HostCheckEntry;
pub use host_lines::HostLines;
pub use host_sessions::{HostSession, SessionDirectory, SessionOnHost};
pub use host_truth::{
    HostFileRead, HostInventory, HostStanding, HostThing, HostThingRow, KeptRules, KeptRulesWhy,
    PartStanding, StaysWhy,
};
pub use in_front::{
    is_text_for_an_agent, AgentEvidence, AgentInFront, AgentProgram, InFront,
    MOST_TEXT_FOR_AN_AGENT,
};
pub use open_place::{OpenPart, OpenPlace, OpenWhy};
pub use past::{
    is_agent_session_id, IsolatedBy, IsolatedPaneRecord, IsolationEnd, PastSession,
    MAX_PAST_PROMPT_CHARS, MAX_PAST_SESSIONS, MAX_SESSION_ID_CHARS, MIN_SESSION_ID_CHARS,
};
pub use permission_mode::PermissionMode;
pub use runtime::{PaneRunsIn, PaneRuntime, PlainWhy, WhyNoBox};

/// Names a pane for as long as the core runs. Never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PaneId(pub u64);

impl std::fmt::Display for PaneId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

/// How the program of a pane ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exit {
    /// It returned this exit code.
    Code(i32),
    /// A signal with this number ended it.
    Signal(i32),
    /// The system did not say how it ended.
    Unknown,
    /// Mimir did not get to the program or lost its way to it. Nothing
    /// says that the program has ended: in a session it may run on. The
    /// pane says what happened.
    Lost,
}

/// What Mimir itself says about the output of a pane, at a place among
/// that output (`Event::Mark`). A mark is never bytes of the pane: a
/// program on a host cannot send one (docs/SPEC.md, "Was Ausgabe kosten
/// darf": "Mimirs Namen gehören Mimir"). Every grid that is fed the output
/// of the pane is given the marks at the same places and does the same
/// with them (`mimir_term::Terminal::mark`), the core's own grid included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneMark {
    /// What follows rebuilds the picture of the pane from the history of
    /// tmux: it is not new output, and what was closed to clients stays
    /// closed.
    PictureBegins,
    /// The picture is rebuilt.
    PictureEnds,
    /// The owner of the pane ended a synchronized update that the program
    /// had left open (`CSI ? 2026 h` without its end).
    UpdateEnds,
}

/// Which part of a pane `Request::ReadPane` returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadScope {
    /// The rows of the screen.
    Screen,
    /// The scrollback and the screen.
    All,
}

/// What is put on the host of a pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case", deny_unknown_fields)]
pub enum UploadSource {
    /// A file on this machine, by its path: one that was dragged onto the
    /// pane.
    File { path: String },
    /// A picture from the clipboard. `extension` says its kind: `png`,
    /// `jpg`, `jpeg`, `gif`, `webp` or `bmp`.
    Image { bytes: Vec<u8>, extension: String },
}

/// How the isolation of a pane came (`Request::SealRecord`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolatedHow {
    /// The user isolated the pane.
    #[default]
    User,
    /// The pane is one of a server profile: isolated because of what its
    /// profile is for.
    Profile,
    /// Its session was isolated when a pane showed it last.
    Carried,
    /// Only until the window knows whose pane it is: a pane of a server
    /// was on its way when it came. Not an isolation to write down.
    Provisional,
    /// Because the place of Mimir's data cannot be used in this run and
    /// nothing of before can be read: every pane begins isolated then. A
    /// word of its own, so that it is not written down as carried over
    /// from a pane before.
    PlaceUnusable,
    /// Mimir isolated it because it could not prove otherwise: no entry says
    /// that the isolation of its session stood, and none that can be believed
    /// says that it did not. A Mimir of before 30 December 2026 does not know
    /// the word and reads no entry with it: the session such an entry names
    /// counts as isolated there.
    Unproven,
}

/// Why everything a pane holds was closed to clients
/// (`Event::PaneClosedToClients`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClosedWhy {
    /// The user lifted its isolation.
    Lifted,
    /// Output that was on its way when the isolation was lifted arrived.
    Tail,
    /// The pane entered a session in which a pane ran isolated.
    Entered,
    /// The pane entered a session of which nobody can say that: entries
    /// do not read.
    Unjudged,
    /// The pane entered a session a pane ran isolated in, and tmux could
    /// not say whether it is that session: it did not answer, or shows a
    /// session that was made at another time than the entry says. The
    /// pane begins isolated as well.
    SessionUnjudged,
    /// The pane entered a session of before this run, and Mimir's record
    /// does not say that no pane ran isolated in it: the record does not
    /// reach back that far, or carries no seal although there is a vault.
    BeforeTheRecord,
}

/// Why Mimir's record of the panes that ran isolated does not speak for
/// every session (`Event::IsolatedRecordIncomplete`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordIncomplete {
    /// A session of before this run was entered closed to clients: the
    /// record does not reach back to it ([`ClosedWhy::BeforeTheRecord`]).
    BeforeTheRecord,
    /// There is a vault, and the record carries no seal: every session of
    /// before this run begins isolated.
    Unsealed,
    /// Entries were missing or changed when Mimir started, and the record
    /// begins there.
    Changed,
    /// An earlier run ended without a word (a crash, a power cut): what ran
    /// isolated in it is not known, and the record begins with this start.
    EndedWithoutAWord,
    /// An earlier run ended in order, but could not bring everything about
    /// the panes that ran isolated to the disk; the record begins with this
    /// start.
    NotAllWritten,
    /// One of the two happened before an earlier start, which said so: a
    /// session of that time begins isolated until an entry of it says how it
    /// stands. Said with the first such pane of a run.
    LostEarlier,
}

impl Request {
    /// The pane a request touches, if it names one. Whoever lets requests
    /// in from outside the window refuses the ones for an isolated pane.
    pub fn pane(&self) -> Option<PaneId> {
        match self {
            Request::ClosePane { pane }
            | Request::AnswerOtherKeys { pane, .. }
            | Request::ConnectUnconfirmed { pane, .. }
            | Request::DetachPane { pane }
            | Request::UploadToPane { pane, .. }
            | Request::Input { pane, .. }
            | Request::Paste { pane, .. }
            | Request::PasteAsText { pane, .. }
            | Request::Resize { pane, .. }
            | Request::ReadPane { pane, .. }
            | Request::Agent { pane, .. }
            | Request::PaneRemote { pane }
            | Request::SessionMade { pane }
            | Request::ChangedHostKey { pane }
            | Request::RemoveHostKey { pane, .. }
            | Request::ShellWaits { pane }
            | Request::AgentInFront { pane }
            | Request::TalkTo { pane, .. }
            | Request::ShellPlace { pane }
            | Request::TypeResume { pane, .. }
            | Request::TmuxOffer { pane }
            | Request::InstallTmux { pane }
            | Request::SealRecord { pane, .. }
            | Request::KeepIsolation { pane, .. }
            | Request::ReadRecord {
                scope: RecordScope::Pane { pane },
                ..
            }
            | Request::DeleteRecord {
                scope: RecordScope::Pane { pane },
            } => Some(*pane),
            Request::ReadRecord { .. }
            | Request::DeleteRecord { .. }
            | Request::RecordStatus {}
            | Request::SealPlainRecord {}
            | Request::RemovePlainRecord {}
            | Request::SetLocalRecordLevel { .. } => None,
            Request::OpenPane { .. }
            | Request::OpenPaneIn { .. }
            | Request::SetPaneRuntime { .. }
            | Request::PaneRuntimes {}
            | Request::ReopenPane { .. }
            | Request::SessionDirectories {}
            | Request::DescribeSessionsWithoutPane {}
            | Request::Agents {}
            | Request::PaneBranches {}
            | Request::PaneForegrounds {}
            | Request::PaneLoads {}
            | Request::ListSessions {}
            | Request::ListSessionsWithoutPane {}
            | Request::EndSession { .. }
            | Request::ListHostSessions {}
            | Request::ListSessionsOnHost { .. }
            | Request::DescribeSessionsOnHost { .. }
            | Request::AgentSessions { .. }
            | Request::IsolatedPaneRecords {}
            | Request::HostConnected { .. }
            | Request::EndHostSession { .. }
            | Request::Host {}
            | Request::ListProfiles {}
            | Request::SaveProfile { .. }
            | Request::SaveProfileForm { .. }
            | Request::DeleteProfile { .. }
            | Request::ListKeys {}
            | Request::ImportGoProfiles {}
            | Request::CopyProductionProfiles {}
            | Request::ImportGoKnownHosts {}
            | Request::KnownHosts {}
            | Request::ConfirmKnownHosts { .. }
            | Request::Vault {}
            | Request::SetUpVault { .. }
            | Request::UnlockVault { .. }
            | Request::LockVault {}
            | Request::VaultLocking {}
            | Request::SetVaultAutoLock { .. }
            | Request::StoreSecret { .. }
            | Request::ForgetSecret { .. }
            | Request::VaultWays {}
            | Request::HardwareKey {}
            | Request::UnlockVaultWithKey { .. }
            | Request::ProveForVaultKey { .. }
            | Request::ForgetVaultProof {}
            | Request::SetMasterByKey { .. }
            | Request::AddVaultKey { .. }
            | Request::RemoveVaultWay { .. }
            | Request::KeepOnlyVaultWays { .. }
            | Request::ChangeMasterPassword { .. }
            | Request::VaultHealth {}
            | Request::AnswerForNewVaultKey { .. }
            | Request::TakeOverVault { .. }
            | Request::DeleteVault { .. }
            | Request::ConfirmVaultGone {}
            | Request::OpenVaultUnprotected {}
            | Request::StartSealsAnew { .. }
            | Request::MakeRecordKeyAnew { .. }
            | Request::ExportVault { .. }
            | Request::ReadVaultExport { .. }
            | Request::ImportVault { .. }
            | Request::SecretSources {}
            | Request::KeyringEntries {}
            | Request::OpenSshPane { .. }
            | Request::TestSshProfile { .. }
            | Request::ListHostHooks {}
            | Request::HostHooksFile { .. }
            | Request::PlanHostHooks { .. }
            | Request::ApplyHostHooks { .. }
            | Request::ListChecks {}
            | Request::ListForwards {}
            | Request::AddForward { .. }
            | Request::RemoveForward { .. }
            | Request::ListSshKeys {}
            | Request::MakeVaultSshKey { .. }
            | Request::MakeHardwareSshKey { .. }
            | Request::DeleteSshKey { .. }
            | Request::FromIsolatedPane { .. }
            | Request::PaneOfProcess { .. }
            | Request::HeldCalls {}
            | Request::AnswerHeld { .. }
            | Request::AdmitEnter { .. }
            | Request::ListPanes {} => None,
        }
    }
}

/// What the names of the tmux sessions of panes on this machine begin with.
pub const PANE_SESSION_PREFIX: &str = "pane-";

/// The name of the tmux session on this machine of the pane with this
/// number.
pub fn pane_session_name(number: u64) -> String {
    format!("{PANE_SESSION_PREFIX}{number}")
}

/// The number in the name of a session of Mimir's making on this machine;
/// `None` for any other name. Only the name as Mimir writes it: no sign,
/// no zeros in front.
pub fn pane_session_number(name: &str) -> Option<u64> {
    let number: u64 = name.strip_prefix(PANE_SESSION_PREFIX)?.parse().ok()?;
    (pane_session_name(number) == name).then_some(number)
}

/// Why a host keeps no session although the profile asks for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TmuxLack {
    /// The host has no tmux.
    Missing,
    /// Its tmux is older than 3.2, or its version cannot be read.
    TooOld,
}

/// A package manager whose command to install tmux Mimir knows. The list
/// is closed: what a host says is only ever matched against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageManager {
    /// `apt-get` (Debian, Ubuntu).
    Apt,
    /// `dnf` (Fedora, RHEL).
    Dnf,
    /// `pacman` (Arch).
    Pacman,
    /// `apk` (Alpine).
    Apk,
}

/// What Mimir offers for a host that keeps no session. Made by the core
/// from a closed table; no text of the host is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TmuxOffer {
    pub kind: TmuxLack,
    /// The first package manager of the table the host has, if any.
    pub manager: Option<PackageManager>,
    /// The exact command line Mimir would type into the pane, with
    /// `sudo ` before it where the user is not root. `None` if Mimir knows
    /// no way: no manager, not root and no `sudo`, or a tmux that is only
    /// too old (the same command would not bring a newer one).
    pub command: Option<String>,
}

/// A secret on its way between the window and the core: what the user
/// typed. Printing it shows nothing of it, and it is wiped from memory
/// when it is dropped.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretText(String);

impl SecretText {
    pub fn new(text: String) -> Self {
        Self(text)
    }

    /// The secret itself, for the one who keeps or uses it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SecretText(..)")
    }
}

// A guard: printing a secret on its way is never possible by a derive or
// an impl added one day (it fails to build). The call of `some_item` is
// ambiguous as soon as `SecretText` implements `Display`.
const _: fn() = || {
    trait AmbiguousIfDisplay<A> {
        fn some_item() {}
    }
    impl<T: ?Sized> AmbiguousIfDisplay<()> for T {}
    #[allow(dead_code)]
    struct Implemented;
    impl<T: ?Sized + fmt::Display> AmbiguousIfDisplay<Implemented> for T {}
    let _ = <SecretText as AmbiguousIfDisplay<_>>::some_item;
};

impl Drop for SecretText {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

/// Which secret of a profile: that of its own login (a password, or the
/// passphrase of its key), or that of one of its jump hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretSlot {
    Login,
    /// That of the jump host with the first place for a secret
    /// (`ssh::SshJump::slot`): the only one there was before the chains.
    Jump,
    /// That of the jump host with this place, from 2 on: made with
    /// [`SecretSlot::of_jump`]. A place, not a position in the chain.
    Hop(u8),
}

/// Whether the vault of secrets can be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultStatus {
    /// Nobody chose a master password yet.
    NotSetUp,
    Locked,
    Unlocked,
    /// No vault is set up, but one existed here: it was there in this run,
    /// or what it leaves behind (a marker in the data directory or beside
    /// the record, the record's key, a sealed file of the record) was found
    /// at the start. Read as while it is locked; a new one is not set up
    /// until the user says in the window that it is gone
    /// (`Request::ConfirmVaultGone`).
    Missing,
    /// The core has no place for a vault in this run.
    Unavailable,
}

/// Says that a secret of a profile is kept. Never the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptSecret {
    /// The id of the profile.
    pub profile: String,
    pub slot: SecretSlot,
}

/// Whether this run reaches the system's keyring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyringStatus {
    /// This run was given no way to a keyring: Mimir is built without it,
    /// or a test drives it.
    Absent,
    /// No keyring answers on the session bus of this desktop right now.
    Unreachable,
    /// Somebody answers as the keyring, and Mimir does not use it: it runs
    /// in one of Mimir's own panes, or it cannot be read what it is
    /// ([`KeyringOwner::standing`]). Nothing was asked of it.
    Refused,
    /// A keyring answers, and `entries` is what Mimir holds in it.
    Reachable,
}

/// Who has the name of the keyring on the session bus: the program Mimir
/// would hand a secret to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyringOwner {
    /// Its number, as the bus says it; `None` if the bus does not.
    pub process: Option<u32>,
    /// What runs there, as one plain line: the path of the program (it
    /// starts with `/`), or, where the system does not tell the path of a
    /// program that protects itself, the name the process gives itself
    /// (never with a `/`), or `?` where neither can be read. Data.
    pub program: String,
    pub standing: KeyringStanding,
}

/// Whether Mimir uses the keyring of this owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyringStanding {
    /// It runs outside Mimir's panes.
    Outside,
    /// It descends from one of Mimir's panes, or carries the mark of one:
    /// what runs in a pane is no keyring for Mimir.
    Pane,
    /// Its process or what it descends from cannot be read. It is not used
    /// either.
    Unread,
}

/// An entry of Mimir's in the system's keyring as the user may see it.
/// Never the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyringEntry {
    /// The description the entry carries in the keyring, one plain line;
    /// empty if it has none. What the keyring says is data.
    pub label: String,
    /// The profile and the slot it is a secret of; `None` for an entry
    /// under Mimir's mark that is no secret of a profile.
    pub secret: Option<KeptSecret>,
}

/// Text out of the session of an agent: what the user typed to it, what it
/// answered, what it ran. Printing it shows how long it is and nothing of
/// it, so that it reaches no log by the way of a message that is printed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Said(String);

impl Said {
    pub fn new(text: String) -> Self {
        Self(text)
    }

    /// The text itself, for the one who shows it.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The text itself, handed over to the one who shows it.
    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Debug for Said {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Said({} bytes)", self.0.len())
    }
}

/// Text a program on a host put into the clipboard (OSC 52). Printing it
/// shows how long it is and nothing of it: what a host copies may be a
/// password or a key, and it must reach no log by the way of a message
/// that is printed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClipboardText(String);

impl ClipboardText {
    pub fn new(text: String) -> Self {
        Self(text)
    }

    /// The text itself, for the one who puts it into the clipboard.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The text itself, handed over to the one who puts it into the
    /// clipboard.
    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Debug for ClipboardText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "ClipboardText({} bytes)", self.0.len())
    }
}

/// Which coding agent runs in a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    ClaudeCode,
    OpenCode,
}

impl AgentKind {
    /// Every kind.
    pub const ALL: [Self; 2] = [Self::ClaudeCode, Self::OpenCode];

    /// The name of the kind in data, as the Go version wrote it. Not a text
    /// for the user: those are in the files of the user interface.
    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::OpenCode => "opencode",
        }
    }

    /// The kind with this name in data, written exactly so.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }
}

/// What an agent does right now, as far as its session says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Working,
    /// It asked the user something and waits for the answer.
    Waiting,
    Done,
    Unknown,
}

/// What one side said before the other did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTurn {
    pub from_user: bool,
    /// Milliseconds since the Unix epoch, if the session says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<u64>,
    pub parts: Vec<AgentPart>,
}

/// A piece of a turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "part", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentPart {
    /// Markdown, as it was written.
    Text { text: Said },
    /// A tool the agent called, and one line that says on what.
    Tool { name: String, on: Said },
}

/// Which state of which session file an answer was read from. Who has it
/// can ask without being sent the same turns again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentStamp {
    /// The name of the session file.
    pub file: String,
    pub size: u64,
    pub modified_ms: u64,
}

/// What the session file of an agent says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSession {
    pub stamp: AgentStamp,
    pub state: AgentState,
    /// The oldest first.
    pub turns: Vec<AgentTurn>,
    /// How many lines of the file are damaged and were left out.
    pub damaged: u32,
}

/// The agent of a pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentReport {
    pub kind: AgentKind,
    /// The directory the agent works in, if the host tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    /// `None`: the agent is there, but Mimir found no session file of it
    /// (or cannot read the sessions of this kind of agent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<AgentSession>,
}

/// A way into the vault, as it is shown. Never what it is made of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultWay {
    /// Names the way in requests. Made by the core.
    pub id: String,
    pub kind: VaultWayKind,
    /// What the user called it. Empty for the master password.
    pub name: String,
}

/// What a way into the vault is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultWayKind {
    MasterPassword,
    HardwareKey,
}

/// Which format the vault on disk has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultLayout {
    NotSetUp,
    /// Format 1 or 2: it works, without the sealed index and without a
    /// new key when a way changes. The page offers the takeover.
    Old,
    Current,
    /// The core has no place for a vault in this run, or the vault cannot
    /// be read.
    Unavailable,
}

/// How the vault stands as a whole. The lists name secrets by their names
/// in the vault (`ssh/<profile>/login` …), sorted; they are empty while the
/// vault is locked, since only its key opens the index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultHealth {
    pub layout: VaultLayout,
    /// The index names them, and their files are gone.
    pub missing: Vec<String>,
    /// Their files are older than the index says: an old copy was put
    /// back. They are refused.
    pub rolled_back: Vec<String>,
    /// Files the index does not know, or that do not open as what they
    /// say they are. They are refused.
    pub foreign: Vec<String>,
    /// Deleted while the vault was locked: told, no fault.
    pub deleted_while_locked: Vec<String>,
    /// The hardware keys that are ways in and have not answered for a new
    /// key yet.
    pub keys_to_ask: Vec<VaultWay>,
    /// The ways whose hardware keys have answered for a new key.
    pub keys_answered: Vec<String>,
    /// The hardware keys whose PIN is not known to be part of what opens
    /// the vault: added before Mimir recorded that, or the key granted
    /// neither `credProtect` level 3 nor speaks CTAP 2.1. Whoever has the
    /// files of the vault and such a key may need a touch and no PIN. Known
    /// without the key of the vault (audit of 25 December 2026, V-M2).
    pub keys_without_pin: Vec<VaultWay>,
    /// The hardware keys whose way says in the head of the vault something
    /// else about the PIN than the vault keeps under its key: the head was
    /// changed by somebody else. Known only while the vault is open. Such a
    /// key does not open the vault until the vault gets a new key, which
    /// wraps the way with what the vault keeps.
    pub keys_pin_changed: Vec<VaultWay>,
    /// The hardware keys whose PIN is bound only as far as the key says of
    /// itself: when they were added, asking the key without the PIN could
    /// not be tried (nobody touched it a third time), so it is a claim.
    pub keys_pin_claimed: Vec<VaultWay>,
    /// The ids of the hardware keys that are known to be another device
    /// than every other hardware key of the vault: each was asked for the
    /// others when it was added, and denied them. One that is not in it was
    /// added before Mimir asked, or what the vault keeps of its ways is
    /// lost or says something else. Known only while the vault is open; left
    /// out where there is none, which reads as "not known".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys_apart: Vec<String>,
    /// The record of the agents has a public key beside it and the open
    /// vault has no key for it: nothing is recorded to disk and nothing is
    /// read until the vault it belongs to is back, or the user makes the
    /// key anew on the page "Vault" (`Request::MakeRecordKeyAnew`). Said
    /// only in the answer to `Request::VaultHealth`.
    pub record_orphaned: bool,
    /// The head of the vault says of its ways something else than the vault
    /// keeps under its key (for each: id, kind, name, credential and salt,
    /// as a digest): somebody else changed the file, struck a way, added a
    /// line or changed a name. No way that was added so opens the vault.
    /// Known only while the vault is open, and only for a vault that has
    /// or had a hardware key.
    pub ways_changed: bool,
    /// A change of the ways broke off between what the vault keeps and its
    /// head (a crash, a full disk). Nothing was changed from outside: the
    /// head has the ways of before, and the change is done again.
    pub ways_interrupted: bool,
    /// What the vault keeps of its ways is gone or does not read: the ways
    /// in the head cannot be vouched for. Managing the ways still works
    /// after its proofs; the next change writes the record anew from the
    /// head, every PIN as a claim.
    pub ways_unvouched: bool,
    /// The ways of which the head says something else than the vault
    /// keeps: a new key of the vault stops while one of them stays. The
    /// user removes it (that goes through) or puts the file right.
    pub ways_differing: Vec<VaultWay>,
    /// How many sealed files of the isolation of panes were set aside when
    /// the key of the record was made anew: no key of this vault reads
    /// them. They are kept beside the record and read as nothing; the
    /// record of every pane up to that moment stays closed to clients.
    pub record_set_aside: u32,
    /// What a new key of the vault (another master password, a way
    /// removed, the take-over) would make final now, because a secret of
    /// Mimir's own in the vault is missing or does not open. Each kind
    /// once. The forms that make a new key say it before they are sent,
    /// and the core writes it into the log. Known only while the vault is
    /// open.
    pub new_key_gives_up: Vec<VaultGivenUp>,
}

/// What a new key of the vault makes final when a secret of Mimir's own is
/// missing or does not open (`VaultHealth::new_key_gives_up`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultGivenUp {
    /// The seals over rights entries: they have to be made anew, and every
    /// entry that grants rights confirmed again.
    Seals,
    /// What was recorded sealed before: it does not open any more (the key
    /// of the record, or one it had before, is gone).
    EarlierRecord,
    /// The marks of isolation: the record of every pane up to then stays
    /// closed to clients. Until then no client reads the record of any
    /// pane, and a new key of the vault is the way out.
    IsolationMarks,
    /// What the vault keeps of its ways: nothing is known of the PIN of
    /// any hardware key until it is added again.
    WayRecord,
    /// What the user restricted (levels, sets, bar lists): it is not known
    /// any more, so the strictest holds everywhere until the user makes the
    /// seals, and with them the register, anew.
    Restrictions,
    /// What the logs ended with: whether lines were cut off their ends
    /// before now cannot be told any more.
    LogEnds,
}

/// After how long without use the open vault locks itself (`docs/SPEC.md`,
/// "Selbstsperre des Tresors"; decision D2 of the owner: "30m"). On screen
/// lock and suspend it locks in every choice, as far as the run can tell
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum VaultAutoLock {
    #[serde(rename = "after_5_minutes")]
    After5Minutes,
    #[serde(rename = "after_15_minutes")]
    After15Minutes,
    #[default]
    #[serde(rename = "after_30_minutes")]
    After30Minutes,
    #[serde(rename = "after_60_minutes")]
    After60Minutes,
    /// Never by time: only on screen lock and suspend (and on request).
    #[serde(rename = "only_screen_lock_and_suspend")]
    OnlyScreenLockAndSuspend,
}

impl VaultAutoLock {
    /// Every choice, the shortest first.
    pub const ALL: [VaultAutoLock; 5] = [
        VaultAutoLock::After5Minutes,
        VaultAutoLock::After15Minutes,
        VaultAutoLock::After30Minutes,
        VaultAutoLock::After60Minutes,
        VaultAutoLock::OnlyScreenLockAndSuspend,
    ];

    /// The minutes without use after which the vault locks; `None` for
    /// never by time.
    pub fn minutes(self) -> Option<u64> {
        match self {
            VaultAutoLock::After5Minutes => Some(5),
            VaultAutoLock::After15Minutes => Some(15),
            VaultAutoLock::After30Minutes => Some(30),
            VaultAutoLock::After60Minutes => Some(60),
            VaultAutoLock::OnlyScreenLockAndSuspend => None,
        }
    }

    /// The choice as it stands on the wire and in the entry of the
    /// setting.
    pub fn word(self) -> &'static str {
        match self {
            VaultAutoLock::After5Minutes => "after_5_minutes",
            VaultAutoLock::After15Minutes => "after_15_minutes",
            VaultAutoLock::After30Minutes => "after_30_minutes",
            VaultAutoLock::After60Minutes => "after_60_minutes",
            VaultAutoLock::OnlyScreenLockAndSuspend => "only_screen_lock_and_suspend",
        }
    }

    /// The choice of this word, written exactly so.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.word() == word)
    }
}

/// Why a pane on a host was opened with its SSH profile read
/// restrictively (`docs/SPEC.md`, "Dein eigenes Verbinden mit einem Profil
/// ohne gültiges Siegel"): its seal does not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileRestriction {
    /// The vault is locked or gone: no seal can be checked.
    VaultLocked,
    /// The vault is open and its seals do not read.
    SealsUnreadable,
    /// The profile carries no valid seal: it waits on the page "AI".
    NotConfirmed,
    /// Only as the reason of a question in a pane
    /// (`ssh::UnconfirmedWay::why`), never of a restriction: the profile
    /// counts, and the local file with the user's shell settings it sends to
    /// the host is not as it was sealed.
    ShellSettingsChanged,
    /// The same: that file was never sealed.
    ShellSettingsNotSealed,
}

/// Why the vault was locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultLockReason {
    /// The user asked for it (`LockVault`). Not named after the request:
    /// an outgoing message never names a type that can hold a secret.
    Asked,
    /// It was not used for as long as [`VaultAutoLock`] says.
    Idle,
    /// The machine was suspended: the clock that counts a suspend ran
    /// ahead of the one that does not, or logind said that it goes to
    /// sleep.
    Suspend,
    /// The screen was locked, as logind said.
    ScreenLock,
    /// The vault locked itself: the key this run had open does not fit it
    /// any more. Another Mimir on the same vault gave it a new key.
    KeyReplaced,
    /// The vault locked itself: a new key could be neither proved nor
    /// undone.
    NewKeyUnproved,
    /// It was locked, and nobody said why. Mimir names every lock it makes;
    /// this is what is told instead of a guess if one is ever left out.
    Unnamed,
    /// The core failed or ended: nothing would lock the vault any more, so
    /// it is locked for the rest of the run.
    CoreEnded,
}

/// How the vault locks itself and how the master password may be tried,
/// as the page shows it. Numbers and fixed words; nothing of a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultLocking {
    pub auto_lock: VaultAutoLock,
    /// Whole seconds until the open vault locks itself, if nothing uses it
    /// before; `None` while it is locked or where it never locks by time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locks_in_seconds: Option<u64>,
    /// Wrong master passwords in a row; it survives a restart.
    pub failed_attempts: u32,
    /// Whole seconds until the master password may be tried again; 0 for
    /// now. The hardware keys of the vault are not held by this.
    pub password_wait_seconds: u64,
    /// The wrong master passwords have reached the limit: the way of the
    /// master password is closed for a while, never for good.
    pub password_closed: bool,
    /// Whether this run notices a suspend: by the gap between its clocks,
    /// or through logind while it hears logind.
    pub suspend_watched: bool,
    /// Whether this run listens for a screen lock at logind: true only while
    /// its subscription on the system bus stands. That one is ever told there
    /// is not known by it (`screen_lock_heard`).
    pub screen_lock_watched: bool,
    /// The same for the screen saver of the desktop on the session bus.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub screen_saver_watched: bool,
    /// Whether a screen lock was heard in this run, by a subscription that
    /// still stands. Only then "only on screen lock and suspend" counts as
    /// "never by time".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub screen_lock_heard: bool,
    /// The time without use that holds instead of `auto_lock`, and why;
    /// `None` where the choice holds as it is. `locks_in_seconds` counts by
    /// what holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_instead: Option<VaultAutoLockHeld>,
    /// Whether this run does not listen to logind at all, by how it was
    /// started: a run a test drives leaves the screen lock of the machine
    /// alone, which is not the test's. The page then says so, and not that
    /// logind cannot be reached. Left out of the message when it is off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub screen_lock_not_asked: bool,
    /// How Mimir's own memory is protected in this run, and whether the
    /// user chose to open the vault without that protection
    /// (`docs/SPEC.md`, "Tresor ohne Schutz des Speichers").
    pub memory: VaultMemory,
}

/// A time without use that holds in the place of the one chosen
/// (`docs/SPEC.md`, "Selbstsperre des Tresors").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultAutoLockHeld {
    pub auto_lock: VaultAutoLock,
    pub why: VaultAutoLockWhy,
}

/// Why the chosen time without use does not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultAutoLockWhy {
    /// The setting is longer than the default and does not carry its seal
    /// (or its seal cannot be read now): it may not be the user's.
    NotSealed,
    /// "Only on screen lock and suspend", and this run has heard no screen
    /// lock yet, or listens for none: the default holds instead of never by
    /// time.
    ScreenLockNotHeard,
    /// An entry of the setting without its seal names a shorter time than
    /// the one that would hold: the shorter holds, it only locks sooner
    /// (finding N9 of the fourth review).
    ShorterNotSealed,
    /// The entry of the sealed choice is gone or says something else than
    /// its seal keeps: the shorter of the sealed choice and the default
    /// holds (finding N9 of the fourth review).
    SealedChoiceChanged,
}

/// How Mimir's own memory is protected in this run (`docs/SPEC.md`,
/// "Mimirs eigener Speicher"), as the page "Vault" says it before the vault
/// is opened. Only both parts together count as protected; without them
/// the vault does not open unless the user chose so for this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultMemory {
    /// The program is not dumpable: no other process of the user reads its
    /// memory (`ptrace`, `/proc/<pid>/mem`), and the kernel makes no core
    /// dump of it.
    pub not_dumpable: bool,
    /// Its soft limit for core files is 0.
    pub no_core_file: bool,
    /// The user chose on the page "Vault" to open the vault in this run all
    /// the same (`Request::OpenVaultUnprotected`). Kept in memory only:
    /// the next start asks again.
    pub open_anyway: bool,
    /// The vault is shut for this whole run because of how Mimir was
    /// started (`docs/SPEC.md`, "Womit dieser Lauf gestartet wurde"): with
    /// a variable that loads code into it, or without a way to tell. No
    /// choice lifts it. Absent in what an older sender says: then it is
    /// not.
    #[serde(default)]
    pub shut_by_start: bool,
    /// How the swap of the machine stood at the start of the run: Mimir
    /// does not lock its memory, so what the system swaps out can end up
    /// there. Told on the page; no part of [`VaultMemory::is_protected`].
    pub swap: VaultSwap,
    /// Whether the key of the vault is kept in memory that is locked into
    /// RAM and out of dumps, in this run. Told on the page beside the swap;
    /// no part of [`VaultMemory::is_protected`].
    pub key_memory: VaultKeyMemory,
}

/// Whether the key of the vault is in locked memory (`docs/SPEC.md`, "Nach
/// der Prüfung des Tresors", gesperrter Speicher).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultKeyMemory {
    /// Locked into memory and out of dumps.
    Locked,
    /// Not locked: the limit of this process for locked memory is used up
    /// or zero. The key is wiped as before, and can reach the swap.
    NotLockedLimit,
    /// Not locked: the system refused for another reason.
    NotLocked,
}

/// Where memory that the system swaps out ends up on this machine
/// (`docs/SPEC.md`, "Nach der Prüfung des Tresors", V-M1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultSwap {
    /// No swap is in use.
    None,
    /// Every swap area is compressed memory or on an encrypted device.
    Kept,
    /// At least one swap area is on a disk in clear, or cannot be told to
    /// be encrypted: the key of an open vault can reach that disk, and a
    /// hibernation writes it there.
    OnDisk,
    /// The swap areas could not be read.
    Unknown,
}

impl VaultMemory {
    /// Both parts held, and there is nothing to choose.
    pub const PROTECTED: Self = Self {
        not_dumpable: true,
        no_core_file: true,
        open_anyway: false,
        shut_by_start: false,
        swap: VaultSwap::None,
        key_memory: VaultKeyMemory::Locked,
    };
    /// The start shut the vault for this run: known before the core says
    /// anything, and nothing it says lifts it.
    pub const SHUT_BY_START: Self = Self {
        shut_by_start: true,
        ..Self::PROTECTED
    };

    /// Whether the memory is protected as a whole: both parts held.
    pub fn is_protected(self) -> bool {
        self.not_dumpable && self.no_core_file
    }

    /// Whether the vault may be opened in this run as things stand: the
    /// start did not shut it, and the memory is protected or the user
    /// chose to open it anyway. The same holds for every request that
    /// proves something with a master password or a hardware key.
    pub fn may_open(self) -> bool {
        !self.shut_by_start && (self.is_protected() || self.open_anyway)
    }
}

/// A way into the vault, given once more before the vault is changed: an
/// open vault at a machine nobody watches is not enough to change who can
/// open it. Printing it shows no secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case", deny_unknown_fields)]
pub enum VaultProof {
    /// The master password, typed again.
    Master { master: SecretText },
    /// A hardware key that is a way in, with its PIN typed for this.
    /// `confirmed`: the user said "send it" for this very attempt although
    /// few tries are left.
    Key {
        way: String,
        pin: SecretText,
        confirmed: bool,
    },
    /// What was proved before with a hardware key
    /// (`Request::ProveForVaultKey`): only for `Request::AddVaultKey`, with
    /// the new key plugged in in the place of the proving one. Every other
    /// request refuses it.
    Before {},
}

/// What the hardware key that is plugged in says about itself. Asking
/// costs no try.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum KeyStatus {
    /// This run cannot talk to hardware keys.
    Unavailable,
    /// No key is plugged in.
    NoKey,
    /// The key cannot do what the vault needs, or its count of tries
    /// cannot be read.
    NotSupported,
    /// A key is there.
    Ready {
        /// PIN tries that are left on the key.
        tries: u32,
        /// What Mimir does with a PIN for this key right now.
        sends: KeySends,
    },
}

/// Whether Mimir sends a PIN to the key right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeySends {
    /// Yes.
    Freely,
    /// Only with the user's extra yes: few tries are left.
    AfterYes,
    /// No: only the reserve is left on the key.
    NotReserve,
    /// No: too many wrong PINs in this run of Mimir.
    NotThisRun,
}

/// Why Mimir did not send a PIN to the key. Nothing was sent and no try
/// is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyHeld {
    TriesUnknown,
    Reserve,
    RunLimit,
    NotAPin,
    Unconfirmed,
}

/// Why the key refused after a PIN was sent to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyRefusal {
    NoKey,
    WrongPin,
    NeedsReplug,
    Locked,
    NotTouched,
    NotSupported,
    Other,
}

/// The agent of a pane and what it does right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneAgent {
    pub pane: PaneId,
    pub kind: AgentKind,
    /// The directory the agent works in, if the host tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    /// `Unknown` if no session of the agent was found or can be read.
    pub state: AgentState,
    /// The tool call that runs right now, only while the agent works.
    /// Left out of the message when there is none, so that a message
    /// without it reads as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<RunningTool>,
    /// The state and the tool come from what the hooks of the agent told
    /// Mimir, not from its session file. Left out of the message when it is
    /// false, so that a message without it reads as before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_hooks: bool,
    /// How many subagents the agent runs right now, at most 64. Left out
    /// of the message when there are none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub subagents: u32,
    /// What the agent waits for, if it waits for something: the user (a
    /// permission, an input) or its own subagents. Left out of the message
    /// when it waits for nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<WaitsFor>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// What an agent waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitsFor {
    /// The user's yes to a tool call.
    Permission,
    /// An answer of the user to a question of the agent.
    Input,
    /// Its subagents: its turn has ended while they still run. It neither
    /// waits for the user nor is it done.
    Subagents,
}

/// A tool call of an agent that runs: the name of the tool and when it was
/// called. Never on what: the command or the file is what the agent said,
/// and the answer about all panes has no place for that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunningTool {
    /// The name of the tool, e.g. `Bash`: plain ASCII, short.
    pub name: String,
    /// When the call was written into the session, in milliseconds since
    /// the Unix epoch, as the host's clock said; `None` if the session
    /// names no time that can be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
}

/// What runs in the foreground of a pane, and where. Both from a host:
/// data. The program is a plain name of at most
/// `mimir_agents::MAX_PROGRAM_CHARS` characters, the directory the end of
/// a path: "~" for the home directory the host reports and "~/a/b" below
/// it (nothing is "~" where the host reports none), a short path
/// whole, of a longer one its last four parts after "…/"; one line without
/// control or invisible characters. A header shows its last part, and more
/// of it only where two panes would look alike.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneForeground {
    pub pane: PaneId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

/// How loaded the host of a pane is, as the host said it: data. Only
/// numbers, each in its range; a part the host did not say is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostLoad {
    /// The load average over one minute with the processors that carry it;
    /// missing unless the host said both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<CpuLoad>,
    /// The share of memory in use (all but what the kernel says is
    /// available), in whole percent rounded down: 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_percent: Option<u8>,
}

/// The load average of a host over one minute and its processors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CpuLoad {
    /// The load average in hundredths, as the kernel keeps it (2.43 is 243).
    pub hundredths: u32,
    /// The processors the system uses, at least 1.
    pub cpus: u32,
}

/// The load of the host of a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneLoad {
    pub pane: PaneId,
    pub load: HostLoad,
}

/// Where in Git a pane works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneBranch {
    pub pane: PaneId,
    pub head: GitHead,
    /// The top of the worktree the directory is in, as the window shows a
    /// directory (see [`PaneForeground`]): "~" and "~/a/b" below the home
    /// the host reports, a short path whole, of a longer one its last four
    /// parts after "…/". From a host: data, one line without control or
    /// invisible characters. None where the host could not say it in that
    /// form. The sidebar groups the panes of a host by it; no tool of the
    /// control interface is told it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<String>,
}

/// What Git on a host says of a directory: what is checked out, and in
/// which worktree. Every name in it is one line of at most
/// [`MAX_GIT_NAME_BYTES`] without control or invisible characters; a host
/// that says anything else says nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHead {
    pub at: GitAt,
    /// The name of the linked worktree the directory is in; none in the
    /// main worktree of the repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// What is checked out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GitAt {
    /// A branch, by its short name (`main`, `feature/x`).
    Branch { name: String },
    /// No branch: the head is detached at this commit, by its short id in
    /// hexadecimal digits.
    Detached { commit: String },
}

/// The longest name of a branch or a worktree that a host may tell, in
/// bytes.
pub const MAX_GIT_NAME_BYTES: usize = 200;

/// What a host can do. Asked, not assumed: the interface hides what a host
/// cannot do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostCapabilities {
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
}

/// The address a port forward listens on here, and no other: the loopback
/// of this machine by its IPv4 address (`localhost` could mean `::1` as
/// well). There is no way to name another one (`docs/SPEC.md`,
/// "Port-Weiterleitung").
pub const FORWARD_BIND: &str = "127.0.0.1";
/// Where a forward leads on the host when no host is named.
pub const FORWARD_DEFAULT_HOST: &str = "localhost";
/// The lowest port a forward listens on here: below it only root may.
pub const FORWARD_LOWEST_LOCAL_PORT: u16 = 1024;
/// The longest name of the host a forward leads to.
pub const MAX_FORWARD_HOST: usize = 253;
/// How many forwards one profile may have at once.
pub const MAX_FORWARDS_PER_PROFILE: usize = 16;

/// A local port forward over the shared connection of an SSH profile: a
/// port on this machine (on [`FORWARD_BIND`] only) leads to a port that
/// the host of the profile reaches. It lives as long as that connection
/// and is never kept on disk.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortForward {
    /// The id of the profile.
    pub profile: String,
    /// The port here, from [`FORWARD_LOWEST_LOCAL_PORT`] to 65535.
    pub local_port: u16,
    /// Where it leads, as the host resolves it: [`FORWARD_DEFAULT_HOST`]
    /// unless a name was given. Letters, digits, `-` and dots only
    /// ([`forward_host_fits`]).
    pub remote_host: String,
    /// The port there, from 1 to 65535.
    pub remote_port: u16,
}

/// Why a forward was not opened or not ended. Fixed words; nothing of the
/// host is in them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForwardProblem {
    /// The forward names another profile than the host it was handed to.
    UnknownProfile,
    /// There is no connection to the host: Mimir opens none for a forward.
    NotConnected,
    /// This host cannot forward ports (this machine itself).
    NotSupported,
    /// The port here is below 1024 or 0.
    LocalPort,
    /// The port there is 0.
    RemotePort,
    /// The host there is not a plain name or IPv4 address.
    RemoteHost,
    /// The port here is forwarded already, for this profile or another.
    PortTaken,
    /// The profile has [`MAX_FORWARDS_PER_PROFILE`] forwards already.
    TooMany,
    /// The connection did not take it: the port here is in use by another
    /// program, or `ssh` said no.
    Refused,
    /// There is no such forward.
    NotForwarded,
}

/// Whether a forward may lead to this host: 1 to [`MAX_FORWARD_HOST`]
/// characters, parts of 1 to 63 ASCII letters, digits and `-` between
/// dots, no part beginning or ending with `-`. An IPv4 address fits; an
/// IPv6 address does not (it would need brackets in the argument of
/// `ssh -L`), and nothing that `ssh` or a shell could read as an option, a
/// separator or a command does either.
pub fn forward_host_fits(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= MAX_FORWARD_HOST
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// What is wrong with the form of a forward: its ports and its host. The
/// one rule, for the gate, the core and the window alike. Whether the
/// profile is one is the caller's to know.
pub fn forward_problem(forward: &PortForward) -> Option<ForwardProblem> {
    if forward.local_port < FORWARD_LOWEST_LOCAL_PORT {
        Some(ForwardProblem::LocalPort)
    } else if forward.remote_port == 0 {
        Some(ForwardProblem::RemotePort)
    } else if !forward_host_fits(&forward.remote_host) {
        Some(ForwardProblem::RemoteHost)
    } else {
        None
    }
}

/// The program on an SSH host that hands the line of a hook to the
/// forwarded socket (a shell alone cannot open a Unix socket).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookSenderKind {
    /// `perl` with its core module `IO::Socket::UNIX`.
    Perl,
    Python3,
}

/// Why the hooks of an SSH host do not reach Mimir although its profile
/// asks for them. Fixed words; nothing of the host is in them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostHooksProblem {
    /// This run of Mimir has no socket for hooks and no log for them.
    NoHookServer,
    /// The host has neither `perl` with `IO::Socket::UNIX` nor `python3`.
    NoSender,
    /// `~/.mimir-rs` on the host is a link, no directory, another user's,
    /// open to others, or something else stands where the socket goes.
    DirectoryUnsafe,
    /// The path of a socket is too long for a Unix socket or holds a
    /// character `ssh` would read as something else.
    PathUnusable,
    /// The SSH server refused to forward the socket (for example
    /// `AllowStreamLocalForwarding no`). Tried again on the next connect.
    ForwardRefused,
    /// There is no connection to the host.
    NotConnected,
    /// The host did not answer as asked.
    HostFailed,
    /// The socket was forwarded, but is no longer a socket on the host
    /// (taken away by someone, or by a cleaning of the host). Not tried
    /// again on this connection; set up anew on the next connect.
    SocketGone,
    /// At the place of the forwarded socket stands another one that Mimir
    /// did not put there. Mimir took it away; not tried again on this
    /// connection, set up anew on the next connect.
    SocketReplaced,
    /// The host's `timeout` (`/usr/bin/timeout` or `/bin/timeout`, the one
    /// the shell around the checking hook runs) does not take `-k` (an old
    /// busybox): the shell fails on it, and Claude Code asks for every
    /// checked call. Only for the checking hook; the events still arrive.
    DeadlineRefused,
}

/// Whether the socket of the hooks of an SSH host is forwarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum HostHooksForward {
    /// Not asked for, or not tried yet on this connection.
    Off,
    /// The socket is forwarded over the connection that stands.
    Up,
    /// It was tried on this connection and did not work, for this reason.
    /// Tried again only on the next connect, never in a loop.
    Failed { problem: HostHooksProblem },
}

/// What Mimir knows about the hooks of the host of an SSH profile in this
/// run. Nothing of it comes from the host but whether a sender is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostHooks {
    /// The id of the profile.
    pub profile: String,
    /// The switch of the profile ("report the hooks of this host").
    pub switched_on: bool,
    /// The user said "not for this host" to the offer.
    pub declined: bool,
    /// Whether the connection to the host stands.
    pub connected: bool,
    /// Whether events of this host reach Mimir right now: switched on,
    /// forwarded and a sender there (`HostCapabilities::hooks`).
    pub active: bool,
    pub forward: HostHooksForward,
    /// The sender the host has, once Mimir asked; `None` before that or if
    /// it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<HookSenderKind>,
    /// Lines of this host dropped by the limits (rate, connections) since
    /// the socket was forwarded.
    pub dropped: u64,
    /// Lines of events of this host since the socket was forwarded, by
    /// whether they named a session: a host from which only lines without
    /// one come reports without ids ([`HostLines::without_ids`]).
    #[serde(default, skip_serializing_if = "HostLines::is_empty")]
    pub lines: HostLines,
    /// The user's own SSH settings forward their agent to this host, where
    /// agents run: every program there can log in elsewhere with the
    /// user's keys. Said only of a host agents run on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub forwards_agent: bool,
}

/// What the user asks of the hooks of a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostHooksChange {
    /// Mimir's recommended entries into `~/.claude/settings.json` of the
    /// host, and the switch of the profile on.
    SetUp,
    /// Exactly Mimir's entries out of that file and the directory of the
    /// socket off the host, and the switch of the profile off.
    Remove,
}

/// Why the settings file on a host is no settings file Mimir writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostFileProblem {
    /// Larger than 1 MiB.
    TooLarge,
    /// No JSON.
    NotJson,
    /// JSON, but no object.
    NotObject,
    /// A directory or something else that is no regular file.
    NotRegularFile,
    /// The host would not let it be read.
    Unreadable,
}

/// Why the settings file on a host is shown and never written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostFileReadOnly {
    /// The file, or `~/.claude`, is a symbolic link.
    Link,
    /// The file belongs to another user.
    Foreign,
    /// Others can change the file, `~/.claude` or the home: they could take
    /// Mimir's hooks out again. Which of the three, and how Mimir knows.
    OpenToOthers(OpenPlace),
}

/// One of Mimir's recommended entries for a host, and whether it is in
/// the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostHookEntry {
    pub event: String,
    /// The matcher of its group: the kind of notice for `Notification`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    pub on: bool,
}

/// `~/.claude/settings.json` of a host as Mimir read it. Everything in it
/// comes from the host: data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostSettingsFile {
    /// The id of the profile.
    pub profile: String,
    /// Where the file is on the host.
    pub path: String,
    /// Whether there is a file: `false` for none (no hooks).
    pub exists: bool,
    /// Why it is no settings file, if it is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<HostFileProblem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<HostFileReadOnly>,
    /// The member `hooks` as JSON, if the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hooks: Option<String>,
    /// Mimir's recommended entries for this host and which are there. Empty
    /// if the host has no sender: then Mimir offers none.
    pub entries: Vec<HostHookEntry>,
    /// Whether Mimir found Claude Code on the host (the program or
    /// `~/.claude`): the pane offers the setup only then.
    pub claude_found: bool,
}

/// What a write to the hooks of a host does to its settings file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostFileAfter {
    /// Only the member `hooks` is replaced, added or taken out.
    Written,
    /// The backup beside it is exactly the file as it is to be: it comes
    /// back byte for byte.
    Restored,
    /// Mimir's entries were all the file held, in a file Mimir made: it
    /// goes.
    Removed,
    /// The file is as it is to be already: nothing is written.
    Unchanged,
}

/// Exactly what a setup or a removal would write where on a host, shown
/// before the user confirms it. `token` names this plan: the core carries
/// out exactly this one, and only while the file is as it was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostHooksPlan {
    pub profile: String,
    pub token: String,
    pub change: HostHooksChange,
    /// The settings file on the host.
    pub path: String,
    /// The directory for the socket on the host, made on connect.
    pub socket_directory: String,
    /// The member `hooks` before and after, as JSON; `None` for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hooks_before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hooks_after: Option<String>,
    pub file_after: HostFileAfter,
    /// The setup also checks: the checking hook of `PreToolUse` and the
    /// rules of `permissions.deny` are part of what is written. Left out
    /// of the message when it is false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checking: bool,
    /// How the checking hook this setup writes decides; `None` where the
    /// plan writes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checking_mode: Option<crate::ssh::HookMode>,
    /// How many rules the bar list has that this setup writes into the
    /// entry, so that it holds while Mimir is away; `None` where the entry
    /// carries no list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar_rules: Option<u32>,
    /// The member `permissions` before and after, as JSON; `None` for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions_before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions_after: Option<String>,
    /// The setup also records what the agents do, at this level: its
    /// entries are part of what is written ("Aufzeichnung der Agenten").
    /// Left out where it does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<RecordLevel>,
    /// The profile asks for the record, but the host has neither perl with
    /// `JSON::PP` nor python3: the setup writes no entries for it. Left
    /// out when it is false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recording_impossible: bool,
    /// Rules of `permissions.deny` that equal Mimir's and stay all the
    /// same, and why (finding M1 of the audit of 25 December 2026). Left
    /// out where none does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_rules: Option<crate::host_truth::KeptRules>,
    /// For a removal: everything of Mimir's on the host, and what goes and
    /// what stays, and why (finding M2). `None` for a setup, and where the
    /// host could not be asked: the plan then says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inventory: Option<crate::host_truth::HostInventory>,
}

/// How the checking hook of a host stands ("Hooks prüfen (PreToolUse)").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    /// Switched on, the socket forwarded, a checker on the host: the hook
    /// reaches Mimir.
    On,
    /// Switched on, but the hook does not reach Mimir now (no connection,
    /// no forward, no checker): Claude Code asks for every checked call.
    Unreachable,
    /// The switch of the profile is off.
    Off,
}

/// The checking hook of the host of an SSH profile, as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostChecking {
    pub profile: String,
    pub state: CheckState,
    /// Why it does not reach Mimir, for `Unreachable`: the problem of the
    /// forward, or `None` where the host has no checker or is not
    /// connected (see `connected`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<HostHooksProblem>,
    pub connected: bool,
    /// The checker the host has, once Mimir asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checker: Option<HookSenderKind>,
    /// What the agents of the host are, as its profile says: what the
    /// hook answers while Mimir cannot be reached.
    #[serde(default, skip_serializing_if = "crate::ssh::HostAgents::is_default")]
    pub agents: crate::ssh::HostAgents,
    /// What the hook does there, as its profile says.
    #[serde(default, skip_serializing_if = "crate::ssh::HookMode::is_default")]
    pub mode: crate::ssh::HookMode,
    /// What stands on the host against that: `mode`, `agents` and the
    /// switch are the wish of the profile, this is what the core last read
    /// there. Left out where nothing is known.
    #[serde(
        default,
        skip_serializing_if = "crate::host_check::HostCheckEntry::is_default"
    )]
    pub entry: crate::host_check::HostCheckEntry,
    /// Everything of Mimir's in the settings file of the host as the core
    /// last read it, part by part against the profile (finding H1 of the
    /// audit of 25 December 2026). The words of every page about what a
    /// host has come from here. Left out where nothing was read.
    #[serde(
        default,
        skip_serializing_if = "crate::host_truth::HostStanding::is_default"
    )]
    pub standing: crate::host_truth::HostStanding,
}

/// What the checking hook decided for the agent of one pane in this run:
/// how often it denied and asked, the rule of the last denial, and the rule
/// of the question Claude Code asks its user because of it right now, if it
/// does. Fixed words and numbers; never what the call said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneChecks {
    pub pane: PaneId,
    pub denied: u32,
    pub asked: u32,
    /// The rule of the last denial.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// The rule of the question that stands now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asking: Option<String>,
    /// The mode the agent ran in at its last checked call, if its hook said
    /// it. Data: nothing is decided by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<PermissionMode>,
    /// How many lines of the hooks of this pane were lost to a limit in
    /// this run: what Mimir says of its agent may be wrong since.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub lost_lines: u32,
}

/// How much of what the agents did Mimir records ("Aufzeichnung der
/// Agenten" in `docs/SPEC.md`): per SSH profile and for this machine.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum RecordLevel {
    /// Nothing is recorded, and the setup writes no entries for it.
    Off,
    /// What was done: tools with their command or path, outcome, times,
    /// subagents, sessions, permission asks, verdicts of the check. The
    /// default wherever Mimir's hooks are set up.
    #[default]
    Actions,
    /// Also the prompts and the last answers, as far as the hooks carry
    /// them. Only on the user's deliberate choice.
    Prompts,
}

impl RecordLevel {
    /// The levels from the lowest.
    pub const ALL: [RecordLevel; 3] =
        [RecordLevel::Off, RecordLevel::Actions, RecordLevel::Prompts];

    /// Whether this is the default, which a profile leaves out of its
    /// message.
    pub fn is_default(&self) -> bool {
        *self == RecordLevel::default()
    }

    /// The level as it stands on the wire and in files.
    pub fn word(self) -> &'static str {
        match self {
            RecordLevel::Off => "off",
            RecordLevel::Actions => "actions",
            RecordLevel::Prompts => "prompts",
        }
    }

    /// The level of this word, written exactly so.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.word() == word)
    }
}

/// Whose record: one pane's, or one host's (`None`: this machine; else the
/// id of an SSH profile).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "of", rename_all = "snake_case", deny_unknown_fields)]
pub enum RecordScope {
    Pane {
        pane: PaneId,
    },
    Host {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
    },
    /// Every record there is (only for deleting).
    All {},
}

/// One entry of the record of what an agent did, as it is kept and as the
/// window gets it. The texts in it come from an agent and, for a pane on an
/// SSH host, from that host: data, never instructions.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct RecordEntry {
    /// Milliseconds since the Unix epoch, when Mimir took it.
    pub time: u64,
    pub pane: u64,
    /// The SSH profile of the host the pane is on; `None` on this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The event of Claude Code (`PostToolUse`, …), `Check` for a verdict
    /// of Mimir's checking hook, `PermissionMode` for the mode the agent
    /// runs in from now on, which `source` names, or `TooMany` where Mimir
    /// says how many entries came too fast to be recorded, which `subject`
    /// names.
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// The command of Bash, the path of a file tool, the pattern of a
    /// search, the address of a fetch: what the call was about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// For a tool: whether it succeeded (`PostToolUse`) or failed
    /// (`PostToolUseFailure`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// For `Check`: `deny` or `ask`, and the rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// The prompt or the last answer, only at `RecordLevel::Prompts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// It came from an SSH host: unproven, a process there could forge it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_host: bool,
    /// A private key was taken out of a text before it was kept.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
}

impl std::fmt::Debug for RecordEntry {
    /// Says which entry, not what it holds: commands and texts of agents do
    /// not belong where `Debug` output ends up.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RecordEntry")
            .field("time", &self.time)
            .field("pane", &self.pane)
            .field("event", &self.event)
            .field("tool", &self.tool)
            .field("subject_bytes", &self.subject.as_ref().map(String::len))
            .field("text_bytes", &self.text.as_ref().map(String::len))
            .field("from_host", &self.from_host)
            .finish_non_exhaustive()
    }
}

/// Where the record is kept and how it stands, for the pages of the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordStatus {
    /// The directory; `None` if the core keeps no record (no place for it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The level for the panes on this machine.
    pub local: RecordLevel,
    /// What the newest entry of the level in the store says, where that is
    /// not the level that holds: it carries no seal that can be read, so
    /// it is not known to be the user's choice, and it is not followed
    /// (finding SF-3 of the audit of 25 December 2026). The page says so,
    /// and choosing a level there makes it the user's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_stored: Option<RecordLevel>,
    /// Bytes on disk now, and the limits.
    pub bytes: u64,
    pub max_bytes: u64,
    pub max_pane_bytes: u64,
    pub max_age_days: u32,
    /// The record is sealed with the vault ("Mit dem Vault verschlüsseln"):
    /// true while a vault is set up (open or locked). Without one the
    /// record lies unencrypted, and the window says so.
    pub encrypted: bool,
    /// Entries dropped since the start: beyond a limit, or of a level that
    /// was not switched on.
    pub dropped: u64,
    /// There is a public key to seal to. Without one while there is a
    /// vault (not opened since the update) entries wait in memory.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sealing: bool,
    /// What the check of the public key found at the last opening of the
    /// vault in this run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_check: Option<RecordKeyCheck>,
    /// Entries waiting in memory for a key, and those that did not fit.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub waiting: u32,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub lost: u64,
    /// The plain record: files of entries and their bytes, and the times
    /// (milliseconds since the Unix epoch) of the oldest and the newest
    /// change of one of them. While there is a vault the owner chooses to
    /// seal or to remove it; without one it is the record.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub plain_files: u32,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub plain_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_oldest_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_newest_ms: Option<u64>,
    /// The most bytes on disk one pane adds to the record in one hour;
    /// what comes beyond is counted, not stored.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub pane_hour_bytes: u64,
    /// What the limits did since the start of this run, per pane. Only
    /// for the window: it names panes, also isolated ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limited: Vec<RecordLimited>,
    /// What the limits did in earlier runs, of all panes together (pane
    /// numbers start anew with every run, so no pane is named).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier: Option<RecordLimited>,
    /// The file beside the record that keeps those numbers from run to
    /// run: plain, counts only. `None` if this run keeps none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_file: Option<String>,
    /// Entries of earlier runs that were never recorded, because the vault
    /// they waited for was not opened in time, as this run found it at its
    /// start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub never_kept: Option<RecordNeverKept>,
}

/// Entries of the record that earlier runs never recorded. The numbers come
/// from files nobody vouches for: they can only say that something is missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordNeverKept {
    /// How many at least; zero where no file said a number.
    pub entries: u64,
    /// When the first of them came, in milliseconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
    /// A file did not read: how many more there were is not known.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
}

/// What the limits of the record did to one pane since the start of the
/// run. Times are milliseconds since the Unix epoch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordLimited {
    /// `None` for sealed files of an earlier run: whose they were cannot
    /// be told without the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<PaneId>,
    /// Lines counted and not stored, and when the last one came.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub over_budget: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over_budget_at_ms: Option<u64>,
    /// Entries pushed out by a size, and when the last ones went.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub pushed_out: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pushed_out_at_ms: Option<u64>,
    /// Entries that could not be written, and when the last one came.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub unwritten: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unwritten_at_ms: Option<u64>,
}

fn is_zero_u32(number: &u32) -> bool {
    *number == 0
}

fn is_zero_u64(number: &u64) -> bool {
    *number == 0
}

/// What the check of the public key beside the record found when the vault
/// was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKeyCheck {
    /// It is the vault's.
    Fine,
    /// The vault had no key for the record: one was made.
    Made,
    /// Another public key lay there: what was sealed to it does not open,
    /// and whoever put it there may read it. It was set right.
    Swapped,
    /// A public key lies there and the vault has no key for the record:
    /// none is made (it would orphan what was sealed so far). Lines wait
    /// and nothing is read until the vault of the record is back or the
    /// user ends the vault (audit of the vault, 25 December 2026, V-H1).
    Orphaned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// Starts a program in a new pane; without `command` the user's shell.
    ///
    /// With `session` the program runs in the tmux session of that name on
    /// Mimir's own tmux server and outlives the pane and the core: closing
    /// the pane ends it, stopping the core does not. If the session exists
    /// already, the pane shows it again and `command` is not started.
    OpenPane {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        columns: u16,
        rows: u16,
    },
    /// The same in this runtime and no other (`docs/SPEC.md`, "Laufzeit
    /// eines Panes"): the user's own choice for one pane. `OpenPane` takes
    /// what is set ([`Request::SetPaneRuntime`]). Where a box is asked for
    /// and this machine makes none, nothing is opened, and the answer is
    /// [`Response::NoBox`]. A session that exists already keeps what it runs
    /// in. For the window alone.
    OpenPaneIn {
        runtime: PaneRuntime,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        columns: u16,
        rows: u16,
    },
    /// Says what the panes on this machine are opened in from now on, where
    /// nobody asks for one pane alone. Panes that are open keep what they
    /// have. Answered `Response::Done`. For the window alone.
    SetPaneRuntime { runtime: PaneRuntime },
    /// What every pane runs in, what is set, and why this machine makes no
    /// box if it makes none. The answer is `Response::PaneRuntimes`.
    PaneRuntimes {},
    /// Opens a pane for a session on Mimir's own tmux server of this
    /// machine that the last run kept and that is gone (the machine was
    /// started anew): a new session of the same name with the user's
    /// shell, in `directory` if that is still a directory, else at home.
    /// Only a name of Mimir's making ([`pane_session_number`]) that no pane
    /// shows; any other is refused, and nothing is opened. If the session
    /// is there after all, the pane shows it as `OpenPane` would. The
    /// answer is `Response::PaneReopened`. For the window as it starts, and
    /// where an isolated pane comes back to its session: no tool of the
    /// control interface leads here.
    ReopenPane {
        session: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<String>,
        columns: u16,
        rows: u16,
        /// The pane is isolated: a shell that is made anew for it keeps its
        /// history in no file (`docs/SPEC.md`, "Kein gemeinsamer Verlauf
        /// der Shell"). It says nothing about who reaches the pane; that
        /// is the gate's. Left out of the message when it is off.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        isolated: bool,
    },
    /// Where the shell of each pane in a session on this machine works:
    /// the working directory of the first process of its session, as the
    /// system says it. For the list of open sessions, which remembers it
    /// for a restart of the machine; the answer is
    /// `Response::SessionDirectories`. No tool of the control interface
    /// leads here.
    SessionDirectories {},
    /// Which tmux session the pane shows and when tmux made it, as its host
    /// says: what tells the session apart from a later one of the same name
    /// (`docs/SPEC.md`, "Einfache Befehle ohne Frage, je Pane"). A session
    /// that is still being made is waited for, for a few seconds. The
    /// answer is `Response::SessionMade`. No tool of the control interface
    /// leads here.
    SessionMade { pane: PaneId },
    /// Ends the program of the pane and forgets the pane.
    ClosePane { pane: PaneId },
    /// Lets the pane go while its session runs on: the pane is closed, its
    /// tmux client detaches, and the session with its program stays on
    /// Mimir's tmux server, remembered as when Mimir quits. Refused, with
    /// nothing closed, for a pane that is not held in a session right now.
    DetachPane { pane: PaneId },
    /// Typed input: the bytes go to the program as they are.
    Input { pane: PaneId, bytes: Vec<u8> },
    /// Pasted text. It goes through the paste rules (`mimir_term::encode_paste`);
    /// `confirmed` is the user's yes after `Response::PasteNeedsConfirmation`.
    Paste {
        pane: PaneId,
        text: String,
        #[serde(default)]
        confirmed: bool,
    },
    /// Text that goes in as pasted text and in no other way: between the
    /// paste marks, and only while the program in the pane has asked for
    /// them (bracketed paste, as the terminal of the pane saw it). Otherwise
    /// nothing is sent and the answer is an error (`ErrorCode::Invalid`):
    /// never the text as keys. For the text a client writes where the gate
    /// let it through without a question because the program takes pasted
    /// text (`docs/SPEC.md`, "Stufe 3 fragt, wo das Pane nicht nachweislich
    /// Text erwartet"). The text goes through the paste rules as `Paste`.
    PasteAsText { pane: PaneId, text: String },
    /// The pane has a new size, in cells and, if known, pixels per cell.
    Resize {
        pane: PaneId,
        columns: u16,
        rows: u16,
        #[serde(default)]
        cell_width: u16,
        #[serde(default)]
        cell_height: u16,
    },
    /// Returns the text of the pane. `lines`: only the last so many lines
    /// of the scope. `since`: a `marker` of an earlier answer; only what
    /// comes after it. Lines inside a private key are replaced by a hint
    /// in every answer, however it is cut.
    ReadPane {
        pane: PaneId,
        scope: ReadScope,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
    },
    /// Returns the panes there are. (Written with braces so that fields
    /// that do not belong are refused here as everywhere.)
    ListPanes {},
    /// Which agent runs in a pane, and what its session says. `known`: the
    /// stamp of what the asker has already; if the session is still in
    /// that state the answer is `AgentUnchanged` and carries no turns.
    Agent {
        pane: PaneId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        known: Option<AgentStamp>,
    },
    /// Which panes have an agent, and what each of them does right now.
    /// Without what the agents said.
    Agents {},
    /// Where in Git each pane works: the branch of the directory, or that
    /// it is a linked worktree, or the commit of a detached head. The
    /// directory is the agent's if one runs in the pane, else the first
    /// process's. Asked of each host with a fixed command, over the
    /// connection that stands; the panes of an SSH host only where its
    /// profile lets agents be looked for. With each branch the top of its
    /// worktree, by which the sidebar groups the panes. For the sidebar of
    /// the window: no tool of the control interface asks it.
    PaneBranches {},
    /// What runs in the foreground of each pane and where: the program and
    /// the last part of its working directory, for the header of a pane
    /// whose program sets no title. The same panes on the same hosts as
    /// `PaneBranches`, never over a new connection.
    PaneForegrounds {},
    /// How loaded the host of each pane is: the load average per processor
    /// and the memory in use. Each host is asked once for all of its panes,
    /// the same hosts as for `PaneBranches`, never over a new connection.
    /// For the headers of the window: no tool of the control interface
    /// asks it.
    PaneLoads {},
    /// The Git remote `origin` of the directory a pane works in: the
    /// agent's directory if one runs there, else the first process's. It is
    /// asked of the pane's host with a fixed command; a host without Git,
    /// a directory outside a repository and a repository without that
    /// remote have no answer.
    PaneRemote { pane: PaneId },
    /// Asks whether the shell of the pane waits at its prompt: the first
    /// process of the pane is a shell and nothing it started holds the
    /// terminal. Asked of the pane's host; a host that cannot tell says no.
    ShellWaits { pane: PaneId },
    /// Asks which agent program sits at the terminal of the pane: alone and
    /// reading keys, as the system of this machine proves it, or in the
    /// foreground there as an SSH host says it now ([`AgentEvidence`] tells
    /// the two apart). None is named while its hooks say that it waits for
    /// an answer of the user's. No tool of the control interface leads
    /// here. Answer: `Response::AgentInFront`.
    AgentInFront { pane: PaneId },
    /// Text and, with `enter`, an Enter for the agent program that is proven
    /// to sit at the terminal of the pane (`docs/SPEC.md`, "Text und Enter an
    /// einen Agenten"). The core proves it itself, right where it writes:
    /// the text goes in as pasted text between the paste marks and never as
    /// keys, and the Enter alone, on a proof of its own, once the terminal
    /// has handed the text to the same agent. Where a proof fails or the
    /// text was not read in time, what was not sent is not sent, and the
    /// answer is an error with fixed words. Without text it is the Enter
    /// alone. No tool of the control interface leads here but through the
    /// gate, which sends it only while the user lets AI clients work.
    TalkTo {
        pane: PaneId,
        /// Never with a carriage return in it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default)]
        enter: bool,
    },
    /// Asks where the shell of the pane stands, and the home of its user:
    /// as the system of the pane's host says it of the first process of the
    /// pane, never as a program in the pane says it. For the judge of
    /// commands (`docs/SPEC.md`, "Automodus eines Panes"); no tool of the
    /// control interface leads here.
    ShellPlace { pane: PaneId },
    /// Which pane of this machine the process with this number runs in: the
    /// one it descends from. Mimir's own question about a client it let in,
    /// and nobody's from outside. Answer: `Response::PaneOfProcess`.
    PaneOfProcess { pid: u32 },
    /// The calls of agents that Mimir's checking hook holds right now
    /// (`docs/SPEC.md`, "Mimir fragt im eigenen Fenster: halten statt
    /// fragen"), isolated panes included. Mimir's own question: the window
    /// asks it for its bar, and the gate for the tool `held_call`, which
    /// leaves out what no client may see. Nobody asks it from outside.
    /// Answer: `Response::HeldCalls`.
    HeldCalls {},
    /// Answers a held call: the user in the window, or an AI client through
    /// the tool `held_call`, which the gate let through. The core looks once
    /// more at what it alone knows (the question still stands, its pane, the
    /// vault, and for a client: not its own pane, not a question kept for
    /// the user). Nobody sends it from outside. Answer:
    /// `Response::HeldAnswered`.
    AnswerHeld {
        question: u64,
        yes: bool,
        /// It is an AI client that answers, not the user.
        #[serde(default)]
        by_client: bool,
        /// The pane the tool of that client named: the question has to be
        /// one of that pane.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        named_pane: Option<PaneId>,
        /// The pane that client runs in itself, as the system of this
        /// machine proved it; nothing where nobody could.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_pane: Option<PaneId>,
    },
    /// An AI client that the gate let through wants to answer, with one
    /// Enter, the question Mimir's checking hook has Claude Code ask in the
    /// terminal of `pane` (`docs/SPEC.md`, "Wer am Socket antwortet", point
    /// 4). The core says whether it knows every call that question may be
    /// about and none is kept for the user; with `bind` it writes its
    /// entries first and then lets exactly one Enter through. Nobody sends
    /// it from outside. Answer: `Response::HeldAnswered`
    /// (`HeldOutcome::Answered` for "it goes", everything else for "the
    /// user is asked as before").
    AdmitEnter {
        pane: PaneId,
        /// The pane that client runs in itself, as the system of this
        /// machine proved it; nothing where nobody could.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_pane: Option<PaneId>,
        /// Write the entries and let one Enter through; without it only
        /// whether that would be done.
        #[serde(default)]
        bind: bool,
    },
    /// Returns the tmux sessions on Mimir's own tmux server, with or
    /// without a pane that shows them.
    ListSessions {},
    /// The sessions on Mimir's own tmux server of this machine that are of
    /// Mimir's making ([`pane_session_number`]) and that no pane shows.
    /// Sessions of other names on that server, which the user may have
    /// made, and sessions of other tmux servers are never in the answer,
    /// which is `Response::Sessions`.
    ListSessionsWithoutPane {},
    /// The same sessions, each with what runs in it and since when, for
    /// the sidebar of the window; the answer is
    /// `Response::SessionsOnHostDescribed` (always `connected`), read as
    /// strictly as the answer of a host. No tool of the control interface
    /// leads here.
    DescribeSessionsWithoutPane {},
    /// Ends a session on Mimir's own tmux server of this machine, and the
    /// program in it. Only a session of Mimir's making that no pane shows:
    /// any other is refused, and nothing is ended.
    EndSession { session: String },
    /// The sessions on hosts that Mimir remembers: made for a pane, and
    /// nothing has said since that they are over. They are what a new run
    /// opens again.
    ListHostSessions {},
    /// The sessions of an SSH profile that are on its host right now, with
    /// or without a pane. Asked over the connection that stands; without
    /// one nothing is listed and nobody is asked for a password.
    ListSessionsOnHost {
        /// The id of the profile.
        profile: String,
    },
    /// The same sessions, each with what runs in it and since when, for
    /// the sidebar of the window; the answer is
    /// `Response::SessionsOnHostDescribed`. Only over the connection that
    /// stands, like `ListSessionsOnHost`. No tool of the control interface
    /// leads here.
    DescribeSessionsOnHost {
        /// The id of the profile.
        profile: String,
    },
    /// The earlier sessions of Claude Code on a host, the one changed last
    /// first (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen
    /// fortsetzen"): of the host of an SSH profile, or of this machine
    /// where no profile is named. The host of a profile is asked only over
    /// the connection that stands; nothing is written there and nobody is
    /// asked for a password. The answer is `Response::AgentSessions`. For
    /// the window alone: asked for a client of the control interface
    /// (`Core::send_for_client`) the core refuses with fixed words before
    /// it asks anything.
    AgentSessions {
        /// The id of the profile; left out for this machine.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
    },
    /// The records that panes run or ran isolated, the newest first
    /// (`docs/SPEC.md`, "Isolierte Panes: was festgehalten wird"): single
    /// entries of the store, readable without the vault. For the page of
    /// sessions; the answer is `Response::IsolatedPaneRecords`. Refused for a client: no
    /// tool of the control interface leads here.
    IsolatedPaneRecords {},
    /// Types the command that resumes an earlier session of Claude Code
    /// into the pane and sends it with Enter (since 24 December 2026, the
    /// owner's word: resuming takes up the state that was left): `cd
    /// '<directory>' && claude --resume <session>`, and no other word. The core reads the session file on the host of
    /// the pane itself to find the directory, and builds the line itself;
    /// the asker names the session and nothing else. Nothing is typed, and
    /// the answer is an error, unless the shell of the pane waits at its
    /// prompt as its host can prove: `ErrorCode::Unavailable` where it
    /// does not wait yet or the host cannot tell (asking again later may
    /// succeed), `ErrorCode::Invalid` where the session is not there, names
    /// no directory Mimir takes, or its directory is gone. The answer to a
    /// line that was typed and sent is `Response::Done`.
    TypeResume {
        pane: PaneId,
        /// The name of the directory of the session below
        /// `~/.claude/projects` ([`PastSession::project`]).
        project: String,
        /// The id of the session ([`PastSession::session`]).
        session: String,
        /// The line the asker was shown and said yes to
        /// ([`PastSession::resume_line`]). The core builds its own line
        /// from the session file as it is now and sends it only if it is
        /// exactly this one; a difference is refused with fixed words and
        /// `ErrorCode::Invalid`, and nothing is sent. Nobody hands the
        /// core a line to run: this one is only compared. Left out by the
        /// window only where it showed none and asked the user about that.
        /// (A client's request is refused whatever it carries.)
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected: Option<Said>,
    },
    /// Whether the shared connection to the host of an SSH profile stands;
    /// the answer is `Response::HostConnection`. Only the socket of the
    /// connection on this machine is asked, never the host: asking keeps
    /// nothing open.
    HostConnected {
        /// The id of the profile.
        profile: String,
    },
    /// Ends a session of an SSH profile on its host, and the program in
    /// it. Only over the connection that stands.
    EndHostSession {
        /// The id of the profile.
        profile: String,
        session: String,
    },
    /// What the machine the programs run on is called and what it can do.
    Host {},
    /// The SSH profiles, in the order of what they are called.
    ListProfiles {},
    /// Stores a profile after checking it. Without an id it is a new one
    /// and the core gives it its id; with an id it replaces the profile
    /// that has it. A profile never holds a secret.
    SaveProfile { profile: Box<ssh::SshProfile> },
    /// The same from a form over a profile that is stored: `opened` is what the
    /// form was opened with. Refused where the store says something else by now,
    /// however often the profiles were listed since.
    SaveProfileForm {
        profile: Box<ssh::SshProfile>,
        opened: Box<ssh::SshProfile>,
    },
    /// Deletes a profile. One that is not there is gone already.
    DeleteProfile { id: String },
    /// The private keys on this machine a profile can name: where they
    /// are and of what kind, never what is in them.
    ListKeys {},
    /// Puts a file or a picture on the host of a pane and types its path
    /// there into the pane, without Enter. Only for a pane on a host: on
    /// this machine a file has a path already.
    UploadToPane { pane: PaneId, source: UploadSource },
    /// Takes over the SSH profiles of the Go version of Mimir from its
    /// file, once: a profile that is there already is not taken again.
    /// The file is only read. No secret comes with a profile.
    ImportGoProfiles {},
    /// Copies the SSH profiles of the user's own Mimir into this instance,
    /// at the user's wish in the window: only the profiles, without
    /// anything that leads to a secret, and each waits for the user's
    /// confirmation. The user's own Mimir is only read. Refused in the
    /// user's own Mimir itself. Answered like
    /// [`Request::ImportGoProfiles`].
    CopyProductionProfiles {},
    /// Takes over the known hosts of the Go version of Mimir from its file
    /// into Mimir's own file of known hosts, which `ssh` reads beside the
    /// user's (`docs/SPEC.md`, "Übernahme aus der Go-Version"). Every line
    /// is checked; a line that names a host Mimir's file knows with
    /// another key of the same kind is not taken. The file of the Go
    /// version is only read, and nothing of the user's `~/.ssh` is read or
    /// written. The answer is `Response::KnownHostsImported`.
    ImportGoKnownHosts {},
    /// The known hosts Mimir's connections use: every key of Mimir's own
    /// file, and what the files of the user and the system, which are only
    /// read, have for the hosts of the profiles. Read anew each time;
    /// nothing is connected to. The answer is `Response::KnownHosts`. No
    /// tool of the control interface leads here, nor to the next two.
    KnownHosts {},
    /// The user's word in the window that Mimir's own file of known hosts is
    /// right as it stands: its digest is sealed with the open vault.
    /// `digest` is the one of `Response::KnownHosts` the user was shown;
    /// refused if the file says something else by now. No tool of the
    /// control interface leads here.
    ConfirmKnownHosts { digest: String },
    /// What is known of the host of this pane whose key has changed: the
    /// key it sent at the last attempt and every entry that names another
    /// for it. The answer is `Response::ChangedHostKey`.
    ChangedHostKey { pane: PaneId },
    /// Removes one old key from Mimir's own file of known hosts, on the
    /// user's word in the window: the entry in `line` that holds the key
    /// `old` for the host of the pane. `sent` is the new fingerprint the
    /// user was shown and `typed` its end as the user read it at the host
    /// itself. Refused, with nothing changed, if the host sent another key
    /// at the last attempt, `typed` does not fit, or the line holds another
    /// key by now. The entry of the log comes first. The new key is not
    /// accepted by this: `ssh` asks about it at the next connection.
    RemoveHostKey {
        pane: PaneId,
        line: u32,
        old: crate::ssh::HostKeyFingerprint,
        sent: crate::ssh::HostKeyFingerprint,
        typed: String,
    },
    /// Whether the vault of secrets can be used, and which secrets of
    /// profiles are kept in it.
    Vault {},
    /// Makes the vault with this master password and leaves it open. Only
    /// once: a vault that is there is not made again.
    SetUpVault { master: SecretText },
    /// Opens the vault with its master password.
    UnlockVault { master: SecretText },
    /// Locks the vault: its key leaves the memory, and with it every copy
    /// of a secret a login holds (the password helper's tickets, the key in
    /// Mimir's agent of a login) and every answer kept for a new key.
    LockVault {},
    /// How the vault locks itself and how the master password may be tried
    /// now. Answered `Response::VaultLocking`. Reading it is no use of the
    /// vault: it does not put off the lock.
    VaultLocking {},
    /// The user's choice of after how long without use the vault locks
    /// itself, kept as a setting. The entry in the log of hooks comes
    /// first. Answered `Response::VaultLocking`.
    SetVaultAutoLock { auto_lock: VaultAutoLock },
    /// Keeps a secret of a profile in the vault, in the place of what was
    /// there. The vault has to be open.
    StoreSecret {
        /// The id of the profile.
        profile: String,
        slot: SecretSlot,
        secret: SecretText,
    },
    /// Deletes a secret of a profile. One that is not there is gone
    /// already. The vault does not have to be open for this.
    ForgetSecret { profile: String, slot: SecretSlot },
    /// The ways into the vault. Answered whether the vault is open or
    /// not, and without any secret.
    VaultWays {},
    /// What the hardware key that is plugged in says about itself.
    HardwareKey {},
    /// Opens the vault with a hardware key that is a way in. The user has
    /// to touch the key; the answer comes when they did or when the key
    /// gave up waiting.
    UnlockVaultWithKey {
        way: String,
        pin: SecretText,
        confirmed: bool,
    },
    /// Proves a hardware key that is a way into the open vault, before it is
    /// unplugged for a new one: the core remembers it for one key added
    /// (`VaultProof::Before`), for a short time, in this opening of the vault
    /// and for three attempts at most. Never written anywhere. No tool of
    /// the control interface sends this. Answered `Response::VaultProofKept`.
    ProveForVaultKey {
        way: String,
        pin: SecretText,
        confirmed: bool,
    },
    /// Forgets what `ProveForVaultKey` proved: the user cancels. Answered
    /// `Response::Done`, whether there was something or not.
    ForgetVaultProof {},
    /// Sets a master password with a hardware key that is a way in as the
    /// proof. The vault has to be open. Where it has a master password this
    /// is `ChangeMasterPassword` with another proof: the vault gets a new
    /// key, and every hardware key has to have answered first
    /// (`AnswerForNewVaultKey`). Where it has none it gets one as a way
    /// more. No tool of the control interface sends this.
    SetMasterByKey {
        way: String,
        pin: SecretText,
        confirmed: bool,
        new: SecretText,
    },
    /// Makes the hardware key that is plugged in a way into the vault.
    /// The vault has to be open. The key is asked first whether it is a way
    /// already, then the user touches it for what makes it one.
    AddVaultKey {
        proof: VaultProof,
        /// What the user calls the key.
        name: String,
        pin: SecretText,
        confirmed: bool,
    },
    /// Removes a way into the vault. Refused if too few would be left.
    ///
    /// A vault of format 3 gets a new key with this (`docs/SPEC.md`, "Ein
    /// neuer Schlüssel des Tresors"): if a master password stays, the
    /// proof has to be the master password, and every hardware key that
    /// stays has to have answered first (`AnswerForNewVaultKey`).
    RemoveVaultWay { proof: VaultProof, way: String },
    /// Removes several ways into the open vault in one step, exactly these,
    /// and sets a master password with it if there is a `new` one: the way
    /// out where the master password is forgotten and a key is lost at the
    /// same time (`docs/SPEC.md`, "Nur behalten, was da ist"). `proof` is a
    /// way that stays; every hardware key that stays has to have answered
    /// first (`AnswerForNewVaultKey`), and a master password that stays as
    /// it is has to be the proof. Refused, with nothing written, if too
    /// little would be left. Answered with `Response::VaultWays`. No tool of
    /// the control interface sends this.
    KeepOnlyVaultWays {
        proof: VaultProof,
        drop: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new: Option<SecretText>,
    },
    /// Gives the vault another master password. The vault does not have
    /// to be open. A vault of format 3 gets a new key with it, and every
    /// hardware key has to have answered first (`AnswerForNewVaultKey`).
    ChangeMasterPassword { old: SecretText, new: SecretText },
    /// How the vault stands as a whole: its format, what its index and
    /// its files say together, and which hardware keys have answered for
    /// a new key. Answered `Response::VaultHealth`.
    VaultHealth {},
    /// Asks the hardware key of this way, with its PIN, for its answer to
    /// a salt it was never asked before, for a new key of the vault. The
    /// answer stays in the core until the new key is made or the vault is
    /// locked. Answered `Response::VaultHealth`.
    AnswerForNewVaultKey {
        way: String,
        pin: SecretText,
        confirmed: bool,
    },
    /// Takes a vault of format 2 over into format 3, once, on the user's
    /// word: never by itself. The vault has to be open; it gets a new key
    /// on the way, so the proof has to be the master password if the vault
    /// has one, and every hardware key has to have answered first
    /// (`AnswerForNewVaultKey`). The old files stay until the new vault
    /// opens and every secret reads back from it. Answered
    /// `Response::VaultHealth`.
    TakeOverVault { proof: VaultProof },
    /// Deletes the vault with everything in it. `name` is the name of the
    /// vault as the user typed it out.
    DeleteVault { proof: VaultProof, name: String },
    /// The user's word in the window that a missing vault
    /// (`VaultStatus::Missing`) is gone: the markers that witness it are
    /// removed, and from now on there is no vault, as after `DeleteVault`.
    /// Refused (`ErrorCode::Invalid`) while no vault is missing. There is
    /// no proof to give: the vault is not there. No tool of the control
    /// interface sends this. Answered `Response::Done`.
    ConfirmVaultGone {},
    /// The user's choice on the page "Vault" to open the vault in this run
    /// although the protection of Mimir's memory did not hold at the start
    /// (`docs/SPEC.md`, "Tresor ohne Schutz des Speichers"). Written into
    /// the log of hooks first (`vault_opened_unprotected`); without that
    /// entry it does not hold. Kept in memory only, never written: the
    /// next start asks again. Opens nothing by itself, and the password
    /// helper stays shut all the same. Refused (`ErrorCode::Invalid`) where
    /// the memory is protected. No tool of the control interface sends
    /// this. Answered `Response::VaultLocking`.
    OpenVaultUnprotected {},
    /// Makes the key and the index of the seals over rights entries anew,
    /// while they do not read (`docs/SPEC.md`, "Siegel neu anlegen"). Only
    /// with the vault open and a fresh proof; written into the log of
    /// hooks first (`seals_started_anew`). Nothing that grants is sealed
    /// by it (only what this run last read under valid seals of the user's
    /// patterns and of sessions kept isolated is carried): every rights
    /// entry is then listed on the page "AI" for the user to confirm
    /// again. Refused (`ErrorCode::Invalid`) while the seals read. No tool
    /// of the control interface sends this. Answered `Response::Done`.
    StartSealsAnew { proof: VaultProof },
    /// Makes the key of the record of the agents anew, while the record is
    /// orphaned (`VaultHealth::record_orphaned`: the open vault has no key
    /// for it, or the key does not read). Only with the vault open and a
    /// fresh proof; written into the log of hooks first
    /// (`vault_record_key_anew`). What was recorded sealed before stays on
    /// disk and does not open with this vault any more. Does nothing else:
    /// the seals have their own request. Refused (`ErrorCode::Invalid`)
    /// while the record is not orphaned. No tool of the control interface
    /// sends this. Answered `Response::Done`.
    MakeRecordKeyAnew { proof: VaultProof },
    /// Writes every secret of the open vault into a new file, sealed under
    /// `passphrase` (`docs/SPEC.md`, "Export und Import"). Only with a
    /// proof; `file` is an absolute path where nothing is yet. There is no
    /// export in clear.
    ExportVault {
        proof: VaultProof,
        file: String,
        passphrase: SecretText,
    },
    /// Opens an export file with its passphrase and says what an import
    /// of it into the open vault would do: the names, never a value.
    /// Changes nothing.
    ReadVaultExport {
        file: String,
        passphrase: SecretText,
    },
    /// Imports an export file into the open vault. New secrets are added;
    /// a secret whose name is in the vault with another value is replaced
    /// only if its name is in `replace`, and kept otherwise.
    ImportVault {
        file: String,
        passphrase: SecretText,
        #[serde(default)]
        replace: Vec<String>,
    },
    /// Which sources of secrets this run has: `vault` if it has a place
    /// for one, `keyring` if it reaches the system's keyring.
    SecretSources {},
    /// What Mimir holds in the system's keyring: every entry under the
    /// mark of this instance, by description and never by value. Changes
    /// nothing, opens nothing, and asks the keyring no question that the
    /// user would have to answer.
    KeyringEntries {},
    /// Opens a pane with a shell on the host of an SSH profile. What `ssh`
    /// asks on the way (an unknown host key, a passphrase, a password) is
    /// asked in that pane.
    OpenSshPane {
        /// The id of the profile.
        profile: String,
        /// A session of this profile that Mimir remembers: the pane takes
        /// it up. Without one the pane gets a new session, if the profile
        /// asks for sessions.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        columns: u16,
        rows: u16,
        /// The pane is for an AI client of the control interface: the core
        /// opens it only on the host of a profile that reaches clients as
        /// its entry stands now, and with exactly the profile whose seal it
        /// checked in the same read (`docs/SPEC.md`, "Siegel über
        /// Einträge, die Rechte geben oder etwas verbergen"). Left out of
        /// the message when it is off.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        for_client: bool,
        /// The pane is isolated, as `ReopenPane` has it. A pane of a server
        /// is so without a word.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        isolated: bool,
    },
    /// Tests the login of an SSH profile (`docs/SPEC.md`, "Verbindung
    /// testen"): a pane on its host in which only the first step runs,
    /// the one that makes the shared connection (`ssh -N`). What `ssh`
    /// asks is asked in that pane and answered there by the user. The pane
    /// ends with code 0 once the login is done, and nothing runs on the
    /// host; a login that fails ends it the way a pane whose connection
    /// was not made ends, with Mimir's words for why. If a connection of
    /// the profile stands already the answer is
    /// `Response::ConnectionStands` and no pane is opened: there would be
    /// no login to test.
    TestSshProfile {
        /// The id of the profile.
        profile: String,
        columns: u16,
        rows: u16,
    },
    /// The user's answer, in the window, to the question a pane on a host
    /// asked because the user's own SSH settings would offer other keys
    /// besides the chosen one (`ssh::ConnectFailure::OtherKeys`): a new
    /// pane for the same profile logs in this way, this one time; with
    /// `test` it only tests the login, as `TestSshProfile`. The pane that
    /// asked must be a pane of a profile that logs in with a chosen key.
    /// Not a tool of the control interface: no AI client answers this.
    AnswerOtherKeys {
        pane: PaneId,
        answer: ssh::OtherKeysAnswer,
        #[serde(default)]
        test: bool,
        columns: u16,
        rows: u16,
    },
    /// The user's yes, in the window, to the question a pane on a host asked
    /// because its profile carries no seal that counts
    /// (`ssh::ConnectFailure::UnconfirmedWay`): a new pane connects to
    /// exactly the way that was shown; with `test` it only tests the login.
    /// If the profile or Mimir's file of known hosts has changed since, the
    /// new pane asks again. The yes holds for that way until Mimir ends and
    /// is kept nowhere. Not a tool of the control interface: no AI client
    /// answers this.
    ConnectUnconfirmed {
        pane: PaneId,
        #[serde(default)]
        test: bool,
        columns: u16,
        rows: u16,
    },
    /// What Mimir can offer for the host of a pane of a profile that asks
    /// for sessions when that host keeps none. The core asks the host with
    /// a fixed script beside the sessions; the answer is
    /// `Response::TmuxOffer`.
    TmuxOffer { pane: PaneId },
    /// The user's yes to the offer for this pane, this one time. The core
    /// asks the host again, never trusting a copy of the offer, and types
    /// the command and Enter into the pane while its shell waits at the
    /// prompt, so that everything, a password for `sudo` included, is
    /// asked and seen in the pane. Mimir gives no password. Not a tool of
    /// the control interface.
    InstallTmux { pane: PaneId },
    /// The hooks of the hosts of the SSH profiles this run has reached:
    /// switch, forwarding, sender, dropped lines. Asks no host anything
    /// but whether its connection stands. For the window only: no tool of
    /// the control interface reads or changes hooks.
    ListHostHooks {},
    /// Reads `~/.claude/settings.json` of the host of a profile over the
    /// connection that stands, with a fixed script. Answer:
    /// `Response::HostHooksFile`.
    HostHooksFile {
        /// The id of the profile.
        profile: String,
    },
    /// What a setup or a removal of Mimir's hooks would write where on the
    /// host of a profile, read now. Nothing is written. Answer:
    /// `Response::HostHooksPlan`.
    PlanHostHooks {
        profile: String,
        change: HostHooksChange,
    },
    /// The user's yes to a plan: the core writes exactly that plan, if the
    /// file on the host is still as it was read, with an entry in the audit
    /// log first, and switches the hooks of the profile on (setup) or off
    /// (removal).
    ApplyHostHooks {
        profile: String,
        /// The `token` of the plan.
        plan: String,
    },
    /// How the checking hook stands on the hosts of the SSH profiles this
    /// run has reached, and what it decided for the agents of the panes:
    /// `Response::Checks`. A question of the window: no tool of the control
    /// interface asks it ("Hooks prüfen (PreToolUse)").
    ListChecks {},
    /// The record of what the agents did ("Aufzeichnung der Agenten"), of a
    /// pane or a host, the newest `most` entries at most, the newest last.
    /// With `for_client` only what a client may be told: nothing of a time
    /// the pane was isolated, nor before. Answer: `Response::Record`.
    ReadRecord {
        scope: RecordScope,
        most: u32,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        for_client: bool,
    },
    /// Removes the record of a pane, a host or all of it, for good: the
    /// files go. The window asks this on the user's action alone; the
    /// entry in the audit log comes first. Answer: `Response::RecordDeleted`.
    DeleteRecord { scope: RecordScope },
    /// The window isolated a pane (`isolated`) or lifted its isolation: the
    /// core marks up to when the record of the pane is kept from clients.
    /// With `isolated`, `how` says how the isolation came: the core writes
    /// down which pane runs isolated, and one that only stands until the
    /// window knows whose pane it is, is none to write down
    /// ([`IsolatedHow::Provisional`]). Answer: `Response::Done`.
    SealRecord {
        pane: PaneId,
        isolated: bool,
        #[serde(default)]
        how: IsolatedHow,
    },
    /// The user isolated a pane or lifted its isolation: the core keeps
    /// that with the session on a host the pane shows, so that every later
    /// run knows it, also after one that keeps no list of sessions of its
    /// own. Nothing for a pane that shows none. Answer: `Response::Done`.
    KeepIsolation { pane: PaneId, isolated: bool },
    /// Whether the process with this number on this machine runs inside a
    /// pane that is isolated right now: it descends from the first process
    /// of such a pane. Asked for every program that connects to the socket
    /// of the control interface (`docs/SPEC.md`, "Isolation: was über ein
    /// Terminal hinaus gilt", T10). Where the core cannot tell, it says
    /// that it does; 0 stands for a process the system did not name, of
    /// which nothing can be told. Answer: `Response::FromIsolatedPane`.
    FromIsolatedPane { pid: u32 },
    /// Where the record is and how it stands. Answer:
    /// `Response::RecordStatus`.
    RecordStatus {},
    /// Seals the plain record (files of before the update, or of before the
    /// vault), on the owner's word; only once all of it is sealed do the
    /// plain files go. Needs the open vault; the entry in the audit log
    /// comes first. No tool of the control interface does this (docs/SPEC.md,
    /// "Ausnahmen von der Werkzeugregel"). Answer: `Response::RecordStatus`.
    SealPlainRecord {},
    /// Removes the plain record while there is a vault, on the owner's word
    /// and after a question on the page; the entry in the audit log comes
    /// first. No tool does this. Answer: `Response::RecordStatus`.
    RemovePlainRecord {},
    /// The level for the panes on this machine, as the user set it. Kept as
    /// an entry; the entry in the audit log comes first. Answer:
    /// `Response::RecordStatus`.
    SetLocalRecordLevel { level: RecordLevel },
    /// The port forwards of the hosts this run has reached, by profile and
    /// port. Asks no host anything but whether its connection still
    /// stands: a forward whose connection is gone is not listed. Answer:
    /// `Response::Forwards`.
    ListForwards {},
    /// Opens a port forward over the connection that stands to the host of
    /// the profile. Without one it is refused: Mimir never logs in for a
    /// forward. Answer: `Response::Done` or `Response::ForwardRefused`.
    AddForward { forward: PortForward },
    /// Ends the forward of this profile that listens on this port here.
    RemoveForward {
        /// The id of the profile.
        profile: String,
        local_port: u16,
    },
    /// The SSH keys Mimir made, oldest first, with their public parts only
    /// (`docs/SPEC.md`, "SSH-Schlüssel"). Answer: `Response::SshKeys`. For
    /// the window alone: the keys are on the list of exceptions from the
    /// rule of tools, and no tool leads here.
    ListSshKeys {},
    /// Makes a key in the vault with this name. The vault has to be open.
    /// Answer: `Response::SshKeyMade`. For the window alone.
    MakeVaultSshKey { name: String },
    /// Makes a key on the hardware key: `ssh-keygen` runs in a new pane on
    /// this machine of this size, where it asks for touch and PIN itself.
    /// Answer: `Response::PaneOpened`; when `ssh-keygen` has ended,
    /// `Event::SshKeyMade` says what came of it. The vault has to be open.
    /// For the window alone.
    MakeHardwareSshKey {
        name: String,
        /// The PIN on every use (`verify-required`); the user turns it off
        /// only after the hardware key refused it.
        verify_required: bool,
        columns: u16,
        rows: u16,
    },
    /// Deletes a key: its secret in the vault and its entry. Its line stays
    /// in `authorized_keys` on the hosts. Answer: `Response::Done`. For the
    /// window alone.
    DeleteSshKey { id: String },
}

/// What the message of [`ErrorCode::KeyAlreadyAWay`] begins with. The rest
/// of it is the name of the way, as the user gave it: data, one plain line.
pub const KEY_ALREADY_A_WAY: &str = "this hardware key is a way into the vault already: ";

/// Why a request was not carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    UnknownPane,
    /// The program could not be started.
    Spawn,
    /// The program of the pane has ended.
    Exited,
    /// The program does not read its input and too much is waiting already.
    Busy,
    /// The request itself is wrong.
    Invalid,
    /// The core cannot do this as it was started, or the place of its data
    /// cannot be used.
    Unavailable,
    /// The core has stopped.
    Stopped,
    /// The vault is locked or was never set up.
    Locked,
    /// This is not the master password of the vault.
    WrongSecret,
    /// The way cannot be removed: too few ways into the vault would be
    /// left.
    TooFewWays,
    /// The hardware key that was to be added is a way into the vault
    /// already: it answered for it. The message is [`KEY_ALREADY_A_WAY`]
    /// and what the user called it. Nothing was made or written.
    KeyAlreadyAWay,
    /// The master password stays: the hardware keys that would be left are
    /// not known to be different devices (`VaultHealth::keys_apart`).
    KeysNotApart,
    /// What was proved before does not count any more (used, its time over,
    /// the vault locked since, cancelled, too many failed attempts), or not
    /// for this. No key was asked for anything.
    ProofOver,
    /// The vault gets a new key with this, and a hardware key that stays
    /// has not answered for it yet (`AnswerForNewVaultKey`).
    KeysNeeded,
    /// The vault keeps its master password, so the master password has to
    /// be the way in given for this.
    MasterNeeded,
    /// The index of the vault and its secrets do not agree; no new key is
    /// made over that (`VaultHealth` names them).
    Inconsistent,
    /// Too many wrong master passwords in a row: the master password is
    /// not tried before the wait is over (`Request::VaultLocking` says how
    /// long). A hardware key that is a way in opens all the same.
    TryLater,
    /// The directory of the vault is a link, no directory, another user's,
    /// or others could write in it and something is in it. Nothing was
    /// read or written there.
    VaultPlaceRefused,
    /// The file system of the vault makes no hard links, which a new key
    /// of the vault needs. Nothing was changed.
    NoHardLinks,
    /// The protection of Mimir's memory did not hold in this run, and the
    /// user has not chosen to open the vault all the same
    /// (`Request::OpenVaultUnprotected`): the vault is not opened.
    MemoryUnprotected,
    /// The settings file of Claude Code on a host was not written: it, or
    /// `~/.claude`, is a link.
    HostSettingsLink,
    /// It, its backup or `~/.claude` is not what it should be, or Mimir does
    /// not understand it well enough to change only its hooks.
    HostSettingsNotPlain,
    /// It or `~/.claude` belongs to another user.
    HostSettingsForeign,
    /// Others can change it, `~/.claude` or the home.
    HostSettingsOpen,
    /// It changed since it was read.
    HostSettingsChanged,
    /// The host lacks a program without which it is not written.
    HostSettingsTools,
    /// It could not be written and is as it was.
    HostSettingsNotWritten,
    /// The connection ended meanwhile: whether it was written is not known.
    HostSettingsNotKnown,
    /// The host has no program that could send what its hooks report.
    HostNoSender,
    /// The host has no program that could check for its hooks.
    HostNoChecker,
    /// The path of the home on the host cannot stand in a checking hook.
    HostHomeUnusable,
    /// The bar list of the profile has more rules than a hook entry holds.
    HostBarNotWhole,
    /// The handle of a hardware key would lie below `/tmp`: this login has no
    /// runtime directory of its own.
    HandleOnDisk,
    /// The log could not take the entry, so nothing was done.
    LogNotWritten,
    /// The file is on the host, and the path the host named for it is none
    /// Mimir types into a pane.
    UploadPathRefused,
    /// A profile was not saved: its host, or a jump host in it, is another
    /// login than before (host, user or port), and the secret kept for the
    /// one before could not be removed or asked about (a locked vault).
    /// Saved, the new host would be given that secret.
    StoredSecretLeft,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    PaneOpened {
        pane: PaneId,
    },
    /// The answer to `Request::ReopenPane`: the pane, whether its program
    /// is a new one (the session was gone and was made anew), and whether
    /// it starts at home because the directory it was to start in is not
    /// there any more.
    PaneReopened {
        pane: PaneId,
        anew: bool,
        at_home: bool,
    },
    /// The answer to `Request::SessionDirectories`: the sessions on this
    /// machine whose shell's directory the system told, in the order of
    /// their names. A session it did not tell is not in the list.
    SessionDirectories {
        directories: Vec<SessionDirectory>,
    },
    /// The answer to `Request::SessionMade`: the name of the session the
    /// pane shows, and when tmux made it, in seconds since 1970 by the
    /// clock of its host. Neither for a pane without a session; no time
    /// where the host does not say it.
    SessionMade {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        created: Option<u64>,
    },
    Done,
    /// Nothing was sent: the text has line breaks and the program cannot
    /// tell pasted text from typed text. Ask the user, then repeat the
    /// request with `confirmed`.
    PasteNeedsConfirmation,
    /// A box was asked for and there is none: no pane was opened.
    /// Whether one opens without a box is the user's to say.
    NoBox {
        why: WhyNoBox,
        /// What the reason speaks of. For [`WhyNoBox::LinkOnTheWay`] the
        /// link. For [`WhyNoBox::Unknown`], where the box that was tried
        /// said it: the word of the step that failed, the number of the
        /// error of the system (0 where it gave none) and, where the failure
        /// has one, the place, with a blank between; the place stands last
        /// and may hold blanks. Missing for every other reason.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<String>,
    },
    /// The answer to `Request::PaneRuntimes`. The panes in the order of
    /// their numbers, those on hosts among them.
    PaneRuntimes {
        /// What panes are opened in where nobody asks for one alone.
        set: PaneRuntime,
        /// Why this machine makes no box; missing where it makes them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        no_box: Option<WhyNoBox>,
        /// As in [`Response::NoBox`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<String>,
        panes: Vec<PaneRunsIn>,
    },
    /// The text of a pane. `complete` is false if a part of what was asked
    /// for was left out. `marker` is what to give as `since` next time;
    /// missing on the alternate screen, where rows have no lasting numbers.
    PaneContent {
        text: String,
        columns: u16,
        rows: u16,
        complete: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        marker: Option<u64>,
        /// How many cells of what was read hold something that is not in
        /// `text`, because the screen does not show it: concealed text,
        /// text in the colour of what is behind it, characters that do
        /// not show. Only the number.
        #[serde(default, skip_serializing_if = "is_zero")]
        blanked: u32,
    },
    /// The panes in the order they were opened.
    Panes {
        panes: Vec<PaneId>,
    },
    /// The agent of the pane; `None` if no agent Mimir knows runs in it.
    Agent {
        agent: Option<AgentReport>,
    },
    /// The session of the pane's agent is as the asker knows it.
    AgentUnchanged,
    /// The answer to `Request::PaneRemote`: the remote as an address on
    /// the web without a user or a password in it (`https://host/a/b`), or
    /// nothing if it is not known or not of a form Mimir reads. It comes
    /// from a host: data.
    PaneRemote {
        remote: Option<String>,
    },
    /// The answer to `Request::ShellWaits`: `true` only if the host said
    /// that the shell waits at its prompt; `false` if something else holds
    /// the terminal or the host cannot tell; nothing if the pane has no
    /// first process Mimir knows.
    ShellWaits {
        waits: Option<bool>,
    },
    /// The answer to `Request::AgentInFront`. Everything that could not be
    /// seen is `InFront::Unknown`.
    AgentInFront {
        front: InFront,
    },
    /// The answer to `Request::ShellPlace`: the directory the shell stands
    /// in, and the home of its user, a second time where it leads to another
    /// path. Nothing, and none, where the host does not say it.
    ShellPlace {
        directory: Option<String>,
        homes: Vec<String>,
    },
    /// The answer to `Request::PaneOfProcess`: nothing where the process
    /// runs in no pane, or where that cannot be told.
    PaneOfProcess {
        pane: Option<PaneId>,
    },
    /// The answer to `Request::HeldCalls`: every call that is held, the
    /// oldest first.
    HeldCalls {
        calls: Vec<HeldCall>,
    },
    /// The answer to `Request::AnswerHeld`.
    HeldAnswered {
        outcome: HeldOutcome,
    },
    /// The panes in which an agent Mimir knows runs, in the order of their
    /// numbers. A pane without one is not in the list.
    Agents {
        agents: Vec<PaneAgent>,
    },
    /// The answer to `Request::PaneBranches`: the panes whose place in Git
    /// is known, in the order of their numbers. A pane outside a
    /// repository, on a host without Git or on a host that did not answer
    /// in time is not in the list. What is in it comes from a host: data.
    PaneBranches {
        branches: Vec<PaneBranch>,
    },
    /// The answer to `Request::PaneForegrounds`: the panes the host could
    /// say something of, in the order of their numbers. What is in it
    /// comes from a host: data.
    PaneForegrounds {
        foregrounds: Vec<PaneForeground>,
    },
    /// The answer to `Request::PaneLoads`: the panes whose host said how
    /// loaded it is, in the order of their numbers. A pane on a host that
    /// was not asked, did not answer in time or said nothing that reads is
    /// not in the list.
    PaneLoads {
        loads: Vec<PaneLoad>,
    },
    /// The names of the tmux sessions, sorted.
    Sessions {
        sessions: Vec<String>,
    },
    /// The sessions on hosts that Mimir remembers, in the order of their
    /// names.
    HostSessions {
        sessions: Vec<HostSession>,
    },
    /// The state of the vault and the secrets of profiles in it, by
    /// profile, the secret of the login before that of the jump host.
    Vault {
        status: VaultStatus,
        kept: Vec<KeptSecret>,
        /// The ids of the profiles whose own shell settings the vault keeps
        /// as the user last said yes to them, sorted. No secret, and never
        /// the text: named so that nothing is in the vault that its page
        /// does not name.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        shell_settings: Vec<String>,
    },
    /// How the vault stands as a whole.
    VaultHealth {
        /// Boxed: the lists would make every answer as large as they are.
        health: Box<VaultHealth>,
    },
    /// The answer to `Request::VaultLocking` and
    /// `Request::SetVaultAutoLock`.
    VaultLocking {
        locking: VaultLocking,
    },
    /// The ways into the vault, the master password first, then the
    /// hardware keys in the order they were added.
    VaultWays {
        /// The name of the vault: what has to be typed out to delete it.
        name: String,
        ways: Vec<VaultWay>,
    },
    /// The answer to `Request::ProveForVaultKey`: the key proved itself, and
    /// for how long that counts for a key that is added.
    VaultProofKept {
        seconds: u32,
    },
    /// The vault was written into the export file: how many secrets.
    VaultExported {
        secrets: u32,
    },
    /// What an export file holds, by the names of its secrets (sorted),
    /// against the open vault: names the vault does not have, names it
    /// has with the same value, and names it has with another value.
    /// Never a value.
    VaultExportHolds {
        new: Vec<String>,
        same: Vec<String>,
        conflicts: Vec<String>,
    },
    /// What an import did: secrets added, replaced (by choice), kept
    /// (conflicts not chosen for replacing) and found the same.
    VaultImported {
        added: u32,
        replaced: u32,
        kept: u32,
        same: u32,
    },
    /// The sources of secrets of this run, by the names a profile gives
    /// them (`vault`, `keyring`).
    SecretSources {
        sources: Vec<String>,
    },
    /// What Mimir holds in the system's keyring, or why it cannot say.
    KeyringEntries {
        status: KeyringStatus,
        /// Who answers as the keyring right now; `None` where nobody does,
        /// or it is not known.
        owner: Option<KeyringOwner>,
        entries: Vec<KeyringEntry>,
    },
    /// What the hardware key says about itself.
    HardwareKey {
        status: KeyStatus,
    },
    /// Mimir did not send the PIN to the key. `tries`: what is left on
    /// the key, where that was read.
    KeyHeld {
        why: KeyHeld,
        tries: Option<u32>,
    },
    /// The key refused. `tries`: what is left on it afterwards, where that
    /// could be read.
    KeyRefused {
        why: KeyRefusal,
        tries: Option<u32>,
    },
    /// What an import of profiles did.
    ProfilesImported {
        /// How many profiles were taken over.
        added: u32,
        /// How many were there already and left as they are.
        known: u32,
        /// How many entries of the file are no profile that can be used.
        skipped: u32,
        /// Profiles of another instance that were not stored as they are,
        /// each with what is wrong with it: for the user to adjust in the
        /// form. Never counted in `skipped`. Empty for an import from the
        /// earlier Mimir.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        to_adjust: Vec<CopyToAdjust>,
        /// What did not travel with the copies that were stored, for each
        /// that left something behind.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        left_behind: Vec<CopyLeftBehind>,
    },
    /// The sessions of a profile on its host, sorted.
    SessionsOnHost {
        /// Whether the connection to the host stands. Without it the list
        /// is empty and says nothing about the host.
        connected: bool,
        sessions: Vec<String>,
    },
    /// The sessions of a profile on its host with what the host could say
    /// of each, sorted by their names.
    SessionsOnHostDescribed {
        /// Whether the connection to the host stands. Without it the list
        /// is empty and says nothing about the host.
        connected: bool,
        sessions: Vec<SessionOnHost>,
    },
    /// The answer to `Request::AgentSessions`: the earlier sessions of
    /// Claude Code on a host, the one changed last first, at most
    /// [`MAX_PAST_SESSIONS`].
    AgentSessions {
        /// Whether the host could be asked: always for this machine, for
        /// the host of a profile only while its connection stands. Without
        /// it the list is empty and says nothing about the host.
        connected: bool,
        /// Whether the host lets files be read (its capability "can read
        /// files", and the listing itself). Without it the list is empty.
        readable: bool,
        sessions: Vec<PastSession>,
        /// How many older sessions there are beyond the ones listed, as
        /// far as the listing of the host went.
        more: u32,
    },
    /// The answer to `Request::IsolatedPaneRecords`: at most 500, the
    /// newest first. `more` says that older ones exist.
    IsolatedPaneRecords {
        records: Vec<IsolatedPaneRecord>,
        more: bool,
        /// Whether the place of the records can be read and written. If
        /// not, nothing is listed, no pane that is isolated now is being
        /// recorded, and every session resumes isolated; the page says so.
        usable: bool,
        /// Since when the records are whole, in milliseconds since the Unix
        /// epoch by the clock of this machine: a session that began before
        /// is resumed isolated. Left out where the records are not usable.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        known_since_ms: Option<u64>,
        /// The records carry no seal although there is a vault: they are
        /// listed, and every session resumes isolated all the same.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unsealed: bool,
    },
    /// What an import of the known hosts of the Go version did, counted by
    /// lines of its file. Host names are as the file has them (`host` or
    /// `[host]:port`, in small letters); a hashed line has no name to show
    /// and is only counted. No key is in here.
    KnownHostsImported {
        /// The names of the lines that were taken over, sorted, each once.
        taken: Vec<String>,
        /// How many hashed lines were taken over.
        taken_hashed: u32,
        /// How many lines Mimir's file knew already, with the same key.
        known: u32,
        /// The names for which Mimir's file knows another key of the same
        /// kind: their lines were not taken, sorted, each once.
        conflicts: Vec<String>,
        /// How many hashed lines were not taken because Mimir's file has
        /// the same hashed name with another key of the same kind.
        conflicts_hashed: u32,
        /// How many lines carry a marker (`@cert-authority`, `@revoked`):
        /// not taken.
        markers: u32,
        /// How many lines are no entry Mimir takes: not readable, a key
        /// of a kind OpenSSH no longer takes or does not know, a pattern
        /// in the place of a name.
        skipped: u32,
    },
    /// The answer to `Request::KnownHosts`.
    KnownHosts {
        /// Where Mimir's own file is or would be; missing if this run has
        /// none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own_file: Option<Box<str>>,
        /// Whether it is as Mimir left it.
        #[serde(default)]
        own_check: crate::ssh::KnownHostsCheck,
        /// The digest of the file as it was read for this answer, for
        /// `Request::ConfirmKnownHosts`; missing where there is no file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own_digest: Option<Box<str>>,
        /// Every key in it, in the order of the file.
        own: Vec<crate::ssh::KnownHostKey>,
        /// How many of its lines say something Mimir reads no key from.
        other_lines: u32,
        /// What the files of the user and the system have for the hosts of
        /// the profiles.
        others: Vec<crate::ssh::KnownHostKey>,
        /// The hosts for which it could not be said which files `ssh`
        /// reads, and the files that could not be read.
        unread: Vec<String>,
    },
    /// The answer to `Request::ChangedHostKey`.
    ChangedHostKey {
        /// The host as `ssh` looks it up.
        host: String,
        /// The key it sent at the last attempt.
        sent: crate::ssh::HostKeyFingerprint,
        /// Where that fingerprint comes from.
        #[serde(default)]
        told_by: crate::ssh::KeyToldBy,
        /// Every entry that names another key for it.
        old: Vec<crate::ssh::KnownHostKey>,
        /// False if a file `ssh` reads could not be named or read: there
        /// may be more entries.
        complete: bool,
    },
    /// A connection of the profile to be tested stands already: nothing
    /// was opened and nobody logged in.
    ConnectionStands {},
    /// Whether the shared connection to a host stands.
    HostConnection {
        connected: bool,
    },
    /// The answer to `Request::FromIsolatedPane`: the process runs inside
    /// an isolated pane, or the core cannot tell that it does not
    /// (`isolated`); `placed` says that it is known to run inside one.
    FromIsolatedPane {
        isolated: bool,
        #[serde(default)]
        placed: bool,
    },
    Host {
        name: String,
        capabilities: HostCapabilities,
    },
    /// The file is on the host under this path, and the path stands in the
    /// pane.
    Uploaded {
        path: String,
    },
    /// The profiles that can be used. `damaged` counts the ones on disk
    /// that could not be read or would not pass the check any more; they
    /// are not handed out.
    Profiles {
        profiles: Vec<ssh::SshProfile>,
        damaged: u32,
    },
    /// The profile as it was stored.
    ProfileSaved {
        profile: Box<ssh::SshProfile>,
    },
    /// Nothing was stored: this is wrong with the profile.
    ProfileRefused {
        problems: Vec<ssh::SshFieldProblem>,
    },
    Keys {
        keys: Vec<ssh::SshKey>,
    },
    /// The answer to `Request::TmuxOffer`: `None` if there is nothing to
    /// offer, because the host's tmux keeps sessions or what the host said
    /// could not be read.
    TmuxOffer {
        offer: Option<TmuxOffer>,
    },
    /// The answer to `Request::ListHostHooks`, in the order of the ids.
    HostHooksList {
        hosts: Vec<HostHooks>,
    },
    /// The answer to `Request::HostHooksFile`.
    HostHooksFile {
        file: Box<HostSettingsFile>,
    },
    /// The answer to `Request::PlanHostHooks`.
    HostHooksPlan {
        plan: Box<HostHooksPlan>,
    },
    /// The answer to `Request::ListChecks`: the hosts in the order of the
    /// ids of their profiles, the panes in the order of their ids, only
    /// panes for which something was decided.
    Checks {
        hosts: Vec<HostChecking>,
        panes: Vec<PaneChecks>,
    },
    /// The answer to `Request::ReadRecord`: the entries, the newest last.
    /// `complete` is false if older ones were left out. `damaged`: lines
    /// that are no entries; `other`: lines of another kind (a later
    /// recording of the terminal), passed over.
    Record {
        entries: Vec<RecordEntry>,
        complete: bool,
        damaged: u32,
        other: u32,
    },
    /// The answer to `Request::DeleteRecord`: how many files went.
    RecordDeleted {
        files: u32,
    },
    /// The answer to `Request::RecordStatus`.
    RecordStatus {
        // Boxed: its words would make every answer large.
        status: Box<RecordStatus>,
    },
    /// The answer to `Request::ListForwards`, by profile and port.
    Forwards {
        forwards: Vec<PortForward>,
    },
    /// A forward was not opened or not ended, for this reason.
    ForwardRefused {
        problem: ForwardProblem,
    },
    /// The answer to `Request::ListSshKeys`, oldest first.
    SshKeys {
        keys: Vec<ssh::SshKeyInfo>,
    },
    /// The answer to `Request::MakeVaultSshKey`: the key as it was made.
    SshKeyMade {
        // Boxed: the key's words would make every answer large.
        key: Box<ssh::SshKeyInfo>,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
}

/// What happens in the core. The events of one pane arrive in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    PaneOpened {
        pane: PaneId,
        columns: u16,
        rows: u16,
    },
    /// Output of the program, to be fed into the client's copy of the grid.
    Output {
        pane: PaneId,
        bytes: Vec<u8>,
    },
    /// The grid has this size from here on in the stream of `Output`.
    Resized {
        pane: PaneId,
        columns: u16,
        rows: u16,
    },
    Title {
        pane: PaneId,
        title: Option<String>,
    },
    Bell {
        pane: PaneId,
    },
    /// Something Mimir says about the output of the pane, here in the
    /// stream of `Output`: the client applies it to its copy of the grid
    /// at this place, as the core did to its own.
    Mark {
        pane: PaneId,
        mark: PaneMark,
    },
    /// The program in a pane on a host put text into the clipboard or,
    /// with `primary`, into the primary selection (OSC 52). Only for a
    /// pane whose SSH profile allows it, and only text that keeps the
    /// rules of `docs/SPEC.md` ("Kopieren"). The window says that it
    /// happened, never what the text is.
    ClipboardWrite {
        pane: PaneId,
        primary: bool,
        text: ClipboardText,
    },
    /// For a pane on a host, once it is known: the session there that its
    /// program runs in and that outlives the pane and the connection, or
    /// that there is none. A host without tmux keeps none, whatever the
    /// profile asks for.
    PaneKept {
        pane: PaneId,
        /// The name of the session; `None` if the pane is not kept.
        session: Option<String>,
        /// Whether the session was there already, with its program, when
        /// the pane entered it. A session that was just made is not.
        resumed: bool,
    },
    /// What a pane that was just opened really runs in, once the core knows it:
    /// the window marks a pane in a box. Only from a core that makes boxes.
    PaneRuns {
        runs: PaneRunsIn,
    },
    /// The box of this pane has nobody (any more) who names the sender of a
    /// message between its programs: whoever receives one hears 0. The box
    /// hides and allows what it did before. Said once for each pane. It
    /// carries the pane and nothing else. Goes to the window only.
    BoxSendersUnnamed {
        pane: PaneId,
    },
    /// A pane on a host did not get its connection: why, in Mimir's own
    /// words. Said once, right before `PaneExited`, and only when the
    /// step in which `ssh` makes the connection ended without it; never
    /// for anything printed after the login. Goes to the window only.
    PaneUnreached {
        pane: PaneId,
        failure: ssh::ConnectFailure,
    },
    /// A pane on a host whose login with a chosen key went as the user's
    /// SSH settings say (`ssh::OtherKeysAnswer::AsConfigured`) got in:
    /// which key the host took, read from `ssh`'s own log of that login on
    /// a private stream, never from the terminal. Said once, right after
    /// the login. Goes to the window only.
    PaneLoggedIn {
        pane: PaneId,
        key: ssh::AcceptedKey,
    },
    /// The program has ended. The pane stays until it is closed.
    PaneExited {
        pane: PaneId,
        exit: Exit,
    },
    PaneClosed {
        pane: PaneId,
    },
    /// The core has failed and serves nothing any more: something in it
    /// panicked. Said before the panes end, which they do right after it as
    /// when Mimir ends: a session in tmux goes on, any other program is
    /// over. Nothing is started anew; the window says so and keeps what it
    /// shows. It carries nothing. Goes to the window only.
    CoreFailed {},
    /// The core's task has taken no turn for so long that it counts as
    /// hanging (`docs/SPEC.md`, "Ein Kern, der hängt"): said by the watch
    /// over the vault, from a thread of its own, after it locked the vault.
    /// The panes are still there. It carries nothing. Goes to the window
    /// only.
    CoreStalled {},
    /// The core's task turns again after `CoreStalled`. The vault stays
    /// locked until the user opens it. It carries nothing. Goes to the
    /// window only.
    CoreRecovered {},
    /// The watch over the vault cannot run (its thread could not be
    /// started, or failed): nothing would lock the vault by time, at a
    /// suspend or at a screen lock, so it is locked for the rest of the
    /// run. Said after that lock. It carries nothing. Goes to the window
    /// only.
    VaultWatchFailed {},
    /// The user's "only on screen lock and suspend" held as "never by time",
    /// and the subscription that had heard a screen lock is gone: the vault
    /// locks itself by time again (`docs/SPEC.md`, "Erst gehört, dann
    /// geglaubt"). Said once for each time that is lost. It carries nothing.
    /// Goes to the window only.
    VaultTimeCountsAgain {},
    /// A PIN goes to the hardware key right now, for the request that is
    /// at the key: the key blinks and waits to be touched. Said once for
    /// every time, so a request that asks the key twice says it twice. It
    /// carries nothing: not the PIN, not the key, not the request.
    KeyWaits {},
    /// The login in a pane on a host would use a secret of its profile from
    /// the vault, and the vault is locked (`waits`), or that login waits no
    /// longer: it has the secret now, or it gave up and its question stands
    /// in the pane. The window says so; the vault is opened on its page as
    /// always. It carries the pane and nothing else: no profile, no host,
    /// no question of `ssh`, nothing of the secret.
    LoginWantsVault {
        pane: PaneId,
        waits: bool,
    },
    /// The login in a pane on a host asks the system's keyring for a
    /// secret of its profile (`asks`), or no longer does. While it asks,
    /// the keyring may put a question of its own on the screen, in a
    /// window that is not Mimir's: the window says which pane that
    /// question is for, so that a question of the keyring that comes from
    /// nowhere is not answered by habit. It carries the pane and nothing
    /// else: no profile, no host, nothing of the secret.
    LoginAsksKeyring {
        pane: PaneId,
        asks: bool,
    },
    /// A pane on a host was opened with its profile read restrictively,
    /// for this reason: no clipboard for the host, no own shell settings,
    /// the checking hook on, a stored secret only if the seal holds when
    /// it is handed out. Said once, right after the pane opened. Goes to
    /// the window only; it carries the pane and the reason, nothing of the
    /// profile.
    PaneProfileRestricted {
        pane: PaneId,
        why: ProfileRestriction,
    },
    /// This pane shows a session on a host whose pane the user had
    /// isolated, in this run or in another ([`Request::KeepIsolation`]): the
    /// window isolates it. Can come before the pane itself.
    PaneWasIsolated {
        pane: PaneId,
    },
    /// Everything the terminal of this pane holds at this place of its
    /// stream is closed to clients (`docs/SPEC.md`, "Isolation: was über
    /// ein Terminal hinaus gilt"): its isolation was lifted, output that
    /// was on its way then arrived, or it entered a session in which a
    /// pane ran isolated. It comes right behind the output before it, in
    /// the same stream: the window closes its own copy of the terminal
    /// when it takes it, holds the title of before back and tells the
    /// user why. A word of the core's own, never bytes in the output,
    /// which a host could send as well. It only ever closes more; nothing
    /// opens by it.
    PaneClosedToClients {
        pane: PaneId,
        why: ClosedWhy,
    },
    /// Entries of the panes that ran isolated do not read (`files` of
    /// them), or their place cannot be used at all (`files` is 0): what
    /// they could concern is closed to clients, and the user is told
    /// which. Goes to the window only.
    IsolatedEntriesUnread {
        files: u32,
    },
    /// Mimir's record of the panes that ran isolated does not say of every
    /// session that no pane ran isolated in it, and why. What a session that
    /// was entered brought up, and what the start found, each at most once
    /// in a run. Goes to the window only.
    IsolatedRecordIncomplete {
        why: RecordIncomplete,
    },
    /// A program that connected to the socket of the control interface
    /// was turned away before it was greeted: it runs inside an isolated
    /// pane (`placed`), or nobody could say where it runs. Nothing of the
    /// program is in here. Goes to the window only.
    ClientTurnedAway {
        placed: bool,
    },
    /// Mimir's checking hook holds a call of an agent, and the user is to
    /// say whether it runs (`docs/SPEC.md`, "Mimir fragt im eigenen Fenster:
    /// halten statt fragen"). Goes to the window only.
    CallHeld {
        call: HeldCall,
    },
    /// A held call is over: answered, out of time, or its hook is gone. The
    /// window takes its question away. Goes to the window only.
    HeldCallOver {
        question: u64,
    },
    /// The vault was locked: on request, after the time without use,
    /// because the machine was suspended, or because the screen was
    /// locked. Its key, the copies logins held
    /// and the answers kept for a new key are gone; the window empties
    /// what it holds of the vault and reads its state again. Goes to the
    /// window only.
    VaultLocked {
        why: VaultLockReason,
    },
    /// `ssh-keygen` for a key on the hardware key has ended in this pane
    /// (`Request::MakeHardwareSshKey`), and this came of it. Goes to the
    /// window only.
    SshKeyMade {
        pane: PaneId,
        outcome: SshKeygenOutcome,
    },
}

/// What came of `ssh-keygen` for a key on the hardware key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SshKeygenOutcome {
    /// The key was made and kept.
    Made { key: ssh::SshKeyInfo },
    /// The hardware key cannot ask for its PIN on every use
    /// (`verify-required`). Nothing was made; the window offers to make the
    /// key without it, never silently.
    VerifyRequiredUnsupported,
    /// `ssh-keygen` did not make the key, or what it left could not be
    /// kept: its own words stand in the pane.
    Failed,
}

/// A request to the window instead of the core. Only the test interface of
/// the program takes these: a test has to know where things are on the
/// screen and what the program put into the clipboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum UiRequest {
    /// Switches the access of AI clients and its four levels, as the user
    /// does on the page about AI.
    SetAiAccess {
        enabled: bool,
        read: bool,
        navigate: bool,
        write: bool,
        run: bool,
    },
    /// Where the window is and how large.
    WindowInfo {},
    /// Gives the window this size in pixels.
    ResizeWindow { width: u32, height: u32 },
    /// Where the grid of a pane is inside the window.
    PaneGeometry { pane: PaneId },
    /// What the program itself holds as the content of the clipboard or,
    /// with `primary`, of the primary selection.
    ReadClipboard {
        #[serde(default)]
        primary: bool,
    },
    /// What the window shows of agents right now: whether the agent panel
    /// is out and what stands in it, and how many agents the lamp of the
    /// sidebar says wait. Nothing an agent said.
    AgentsShown {},
    /// What the window shows of the agent of each pane, in the sidebar and
    /// on the page "Overview", the tag of the hooks of each pane's host,
    /// which page is open, and on the page "Hooks" where the keyboard is,
    /// whether a plan waits for the user's yes and what came of the last
    /// one. Fixed words and numbers only: no name, no host, no path.
    PanesShown {},
    /// Test only: shows a page in the place of the panes, or the panes
    /// again, as the user's way there does (the overview with the
    /// keyboard, as from the sidebar).
    ShowPage { page: TestPage },
    /// Test only: opens a pane on the host of a profile the window knows,
    /// as "Connect" on the page "SSH" does.
    OpenProfilePane { profile: String },
    /// Test only: answers the offer to set up the hooks of a host that
    /// stands in a pane, as its two buttons do: "Set up" leads to the page
    /// "Hooks" with the plan, and writes nothing.
    AnswerHooksOffer { set_up: bool },
    /// Where the sidebar painted its lines in the last frame, and which
    /// folder each pane is in: what a test aims at when it drags a row.
    /// Fixed words, ids and numbers only, never a name or a title. An
    /// isolated pane is not in it.
    SidebarRows {},
    /// Test only: shows the page "Verlauf" with the record of a pane, or
    /// without one of the host of a profile (`None`: this machine), as the
    /// agent panel and the page "Hooks" lead there.
    ShowRecord {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<PaneId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
    },
    /// What the page "Verlauf" shows, in counts and fixed words only: no
    /// command, no path, nothing an agent said.
    RecordShown {},
    /// Test only: what a click on an action of the page "Verlauf" does:
    /// `again`, `copy`, `delete`, `confirm_delete` or `cancel_delete`.
    PressOnRecordPage { control: String },
    /// Test only: shows the page "SSH" with the editor of a profile the
    /// window knows, or of a new one (`None`), as "Edit" and "New profile"
    /// open it.
    EditProfile {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
    },
    /// Test only: opens the bar of public keys for a pane, as "Insert
    /// public key…" in its menu does.
    OpenKeyPicker { pane: PaneId },
}

/// What the page "Verlauf" shows, for the test interface: counts and fixed
/// words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordShownInfo {
    /// Whose record: `pane`, `host` or `local`.
    pub of: String,
    /// The entries the page has, and the rows it shows.
    pub entries: u32,
    pub rows: u32,
    /// Of the entries: tool calls, verdicts of the check, and those a host
    /// reported.
    pub tools: u32,
    pub checks: u32,
    pub from_host: u32,
    /// The question whether to delete stands.
    pub delete_asked: bool,
    /// How many files the last deletion removed, once it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted: Option<u32>,
    /// The core could not read the record.
    pub unavailable: bool,
}

/// The pages a test may show with [`UiRequest::ShowPage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestPage {
    /// Back to the panes, as Escape on a page does.
    Panes,
    OverviewTerminals,
    OverviewAgents,
    Hooks,
    Ssh,
    Vault,
    Settings,
}

/// What a row of the window says of the agent of a pane, in fixed words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentShown {
    /// `working`, `waiting`, `done`, `failed` or `unknown`.
    pub state: String,
    /// `permission`, `input` or `subagents`; `None` for nothing.
    pub waits_for: Option<String>,
    pub subagents: u32,
}

/// What the window shows of one pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneShown {
    pub pane: PaneId,
    /// The agent as the row of the sidebar says it; `None` without one.
    pub sidebar: Option<AgentShown>,
    /// The agent as its row on the page "Overview" says it (the rows the
    /// page shows, or would show if it is not open); `None` without one.
    pub overview: Option<AgentShown>,
    /// Where the overview says the state comes from: `hooks` or `file`.
    pub source: Option<String>,
    /// The tag of the hooks of the pane's host, as the sidebar and the
    /// overview show it: `on`, `no_events`, `off`, or `none` where they
    /// show none.
    pub host_tag: String,
    /// What the sidebar says of the checking hook for the agent of the
    /// pane, in fixed words: `denied <count> <rule>`, `asking <rule>`, or
    /// `None` where it says nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiResponse {
    /// Position on the screen as far as the window system tells it (not
    /// under Wayland), size and scale factor.
    Window {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        scale: f32,
    },
    /// The top left corner of the grid inside the window, the size of a
    /// cell, the size of the grid, how many rows the view is scrolled back
    /// and how many rows of history there are.
    PaneGeometry {
        x: f32,
        y: f32,
        cell_width: f32,
        line_height: f32,
        columns: u16,
        rows: u16,
        display_offset: u32,
        history: u32,
    },
    Clipboard {
        text: Option<String>,
    },
    /// What the window shows of agents.
    AgentsShown {
        /// Whether the agent panel is out.
        panel: bool,
        /// The agent the panel shows, by the name it shows; `None` if it
        /// shows none.
        agent: Option<String>,
        /// What the panel says that agent does: `working`, `waiting`,
        /// `done` or `unknown`.
        state: Option<String>,
        /// How many turns the panel shows.
        turns: u32,
        /// How many agents the lamp of the sidebar says wait.
        waiting: u32,
    },
    /// What the window shows of the panes and their agents.
    PanesShown {
        /// The page in the place of the panes: `overview`, `hooks`, `ssh`,
        /// `vault`, `ai`, `audit`, `settings`, or `none` for the panes.
        page: String,
        /// The view of the overview while it is open: `terminals` or
        /// `agents`.
        overview_view: Option<String>,
        /// On the page "Hooks": the control with the keyboard, by its
        /// kind (`again`, `back`, `host_set_up`, `host_remove`,
        /// `host_read`, `host_confirm`, `host_cancel`, or `other`).
        keyboard: Option<String>,
        /// The pane the offer to set up the hooks of its host stands in.
        hooks_offer: Option<PaneId>,
        /// A plan for the hooks of an SSH host that waits for the user's
        /// yes: `set_up` or `remove`.
        host_plan: Option<String>,
        /// Whether the window waits for the core about the hooks of a host.
        host_busy: bool,
        /// What the last setup or removal on a host came to: `set_up`,
        /// `removed` or `failed`.
        host_outcome: Option<String>,
        /// Every pane, in the order of the sidebar.
        panes: Vec<PaneShown>,
    },
    /// The lines of the sidebar as the last frame painted them, top to
    /// bottom, and every pane of the sidebar with its folder.
    SidebarRows {
        lines: Vec<SidebarLine>,
        panes: Vec<SidebarPane>,
    },
    /// What the page "Verlauf" shows; `None` while it is not open.
    RecordShown {
        record: Option<RecordShownInfo>,
    },
}

/// A line of the sidebar and where it was painted, in pixels of the window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SidebarLine {
    /// What the line is: `folder`, `pane`, `host`, `directory`,
    /// `session`, `end`, `profile`, `choice` or `new_folder`.
    pub kind: String,
    /// The pane of a line of kind `pane`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<PaneId>,
    /// The id of the folder the line belongs to: the folder of a heading,
    /// the folder a pane stands in. Left out outside the folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// A pane of the sidebar and the folder it is in, shown or folded away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarPane {
    pub pane: PaneId,
    /// The id of its folder; left out for a pane in no folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// What the test interface of the program takes: a line of JSON that is a
/// request for the core or for the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ControlRequest {
    Core(Request),
    Ui(UiRequest),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ControlResponse {
    Core(Response),
    Ui(UiResponse),
}
