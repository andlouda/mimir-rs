//! The page "AI", shown in the place of the panes: whether AI clients may
//! reach Mimir, what they may do there, who is connected right now, and
//! the way to the log of what they did.
//!
//! # What the page is for
//!
//! Mimir is meant for work where it has to be checked what a program did.
//! This page answers the first half of that in the program itself: is the
//! access on, which levels count, which clients are connected. What each of
//! them called is the log, and the log has a page of its own
//! ([`crate::audit_page`]): this page lists no entry of it and is given
//! none. It ends with one sentence that says what is found there and one
//! action that leads there. Three rules hold it together.
//!
//! - **It shows what it is given and decides nothing.** The owner fills in
//!   an [`AiState`] and replaces it whenever something changes. A click on
//!   a switch changes nothing here: it comes out as an [`AiPageEvent`], and
//!   the switch moves when the owner answers with [`AiPage::set_state`]. A
//!   switch therefore shows what is, never what was wished for. Nothing is
//!   kept between two frames that could go stale: every row is made from
//!   the state while the frame is built.
//! - **Nothing that matters is behind a click.** The levels with the tools
//!   they cover, the fixed rules and the connected clients stand on the
//!   page, one under the other. Of long explanations what
//!   matters stands there and the rest behind "More"
//!   ([`page_layout::explained`]); what holds right now, and what a choice
//!   does not give, always stands whole. The log is the one thing that is
//!   elsewhere, and the page says where.
//! - **What a client says is data.** Its role, and its name although the
//!   user gave it that, are set in the
//!   terminal's typeface, and every character that does not show is written
//!   as its code ([`as_data`]), so that a name cannot pose as a part of the
//!   page.
//!
//! # The look
//!
//! The one loud thing is the sentence under the title, which says the truth
//! of the moment. Everything else is quiet: switches stand at the left edge
//! and what a switch means hangs under its words; the one action of a
//! section stands at the right end of its title, the way the way back
//! stands in the band. Which section stands where on the page, and how far
//! things are apart, comes from [`crate::page_layout`].
//!
//! The way to the log is the exception to that, because it has no list
//! under it that would say what it belongs to. It stands under its
//! sentence, where the entries stood, and has the frame every page gives an
//! action ([`page::button_look`]), so that nobody takes it for the last
//! words of the sentence. Its frame stands in the margin like the frame of
//! the command, and its label at the edge of the text. Beside it are the
//! keys that open the same page from anywhere, each in its cap
//! ([`page::keys`]), the way the foot of the sidebar names a page and its
//! keys.
//!
//! ```text
//! What clients did
//! Everything an AI client did through Mimir, and everything it was
//! refused, is on the page "Log": each call with its time, tool, pane
//! and result.
//!
//! [ Open the log ]  [Ctrl] [Shift] [L]
//! ```
//!
//! # The keyboard
//!
//! Every switch and action is a *stop*. Building the page puts the stops
//! into the order in which they are read, and Tab walks exactly that order;
//! the way to the log is the last of them. Enter and Space press the stop
//! with the keyboard, which has an outline in the colour of text. The arrow
//! keys, Page Up, Page Down, Home and End scroll, so that the page can be
//! read without a pointer.
//!
//! The keyboard is not left on the page itself: when it arrives there, it
//! goes on to the action it was on last, else to the way back. It never
//! goes to a switch by itself, so no stray key press switches the access:
//! a switch gets the keyboard by Tab or by a click, where the user sees it.
//!
//! Disconnecting every client asks in place. The keyboard goes to the
//! answer that changes nothing, and the question lives as long as the
//! keyboard is on one of its answers: Escape, an answer or moving on takes
//! it back.
//!
//! Like the other pages this one sets no background of its own: a cleared
//! window is black already, and with software rendering every painted area
//! costs time on each key press.
//!
//! # What is here for the page "Log"
//!
//! An entry of the log and how it is said in words ([`LogRow`],
//! [`LogOutcome`], [`LogLine`], [`outcome_text`], [`damaged_text`]) were
//! written for the list this page once had. The page "Log" builds its list
//! from them, together with what both pages need ([`as_data`],
//! [`role_text`], [`span_text`], [`utc_day`], [`utc_time`]). They are kept
//! here so that the other page finds them where it looks; nothing on this
//! page uses the first five.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    actions, div, point, prelude::*, px, rgb, transparent_black, AnyElement, App, Context, Div,
    Entity, EventEmitter, FocusHandle, Focusable, Hsla, KeyBinding, MouseButton, MouseDownEvent,
    ScrollHandle, Stateful, Window,
};
use mimir_core::access::{
    Allows, DeveloperMode, DeveloperSwitch, IsolatedBySeal, KeptLimit, LevelsWait, ListedClient,
    ListedSet, MadeClient, OwnPattern, PanePermission, PaneSets, Rule, SealedBefore, SealedKind,
    Unconfirmed, VoidReason,
};
use mimir_core::between_programs::{BetweenPrograms, MadeKeys, Memory};
use mimir_core::command::{Danger, Pattern};
use mimir_core::seal::SealState;
use mimir_core::sets::SetValue;
use mimir_proto::control::{Level, Levels, NamedKey, ReadWhat, ReferenceKind, Tool};
use rust_i18n::t;

use crate::page;
use crate::page_layout::{
    self, explained, LaidOut, PageLayout, CONTENT_WIDTH, ENTRY_GAP, LINE_GAP, PARAGRAPH_GAP,
    READING_WIDTH, SECTION_GAP,
};
use crate::shortcuts;
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    self, m, INDENT, LINE, MONO_FONT, PAD, PAD_SMALL, PROSE_FONT, PROSE_HEADING, PROSE_LINE,
    PROSE_SIZE, RADIUS, ROW_HEIGHT, SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED,
    TEXT_SIZE, TEXT_SMALL,
};

mod auto;
mod keys;
mod limits;
mod sets;

use keys::ClientControl;
pub use keys::{client_program_text, client_says};
pub use limits::{file_stays_text, limit_text};
use sets::SetControl;
pub use sets::{rule_text, set_name};

actions!(
    ai_page,
    [
        /// Takes back an open question, else goes back to the panes.
        Close,
        /// Gives the keyboard to the next switch or action.
        FocusNext,
        /// Gives the keyboard to the one before.
        FocusPrevious,
        /// Does what a click on the thing with the keyboard does.
        Press,
        /// Scrolls the page up by a few lines.
        ScrollUp,
        /// Scrolls the page down by a few lines.
        ScrollDown,
        /// Scrolls the page up by what the window shows of it.
        PageUp,
        /// Scrolls the page down by what the window shows of it.
        PageDown,
        /// Scrolls to the top of the page.
        ScrollToTop,
        /// Scrolls to the end of the page.
        ScrollToBottom,
    ]
);

const KEY_CONTEXT: &str = "AiPage";
/// A switch or an action: Enter and Space press it.
const CONTROL_CONTEXT: &str = "AiControl";

/// How thick the outline of the stop with the keyboard is. Every stop keeps
/// room for it, so that nothing moves when the keyboard comes.
const OUTLINE: f32 = 1.;
/// Above and below one line of text, so that it is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
/// The most the part of the page that scrolls gets wide: a block with the
/// room of the frames at its edges, and the edges of the page.
const MEASURE: f32 = CONTENT_WIDTH + 4. * PAD;
/// The track of a switch and the knob in it.
const SWITCH_WIDTH: f32 = 26.;
const SWITCH_HEIGHT: f32 = 12.;
const KNOB_WIDTH: f32 = 10.;
/// Where the words of a switch start, and with them what hangs under it.
const HANG: f32 = PAD + SWITCH_WIDTH + PAD;
/// The first column of a row with a name and its value: 11 cells.
const FIRST_COLUMN: f32 = INDENT * 5.5;
/// The column with the name of a tool: 24 cells, the longest name
/// ("show_terminal_overview") has 22.
pub const TOOL_COLUMN: f32 = INDENT * 12.;
/// How far an arrow key scrolls.
const SCROLL_STEP: f32 = 3. * ROW_HEIGHT;
/// What the list of shortcuts calls the key that opens the page "Log". The
/// keys beside the way to the log are found there by this.
const LOG_SHORTCUT: &str = "keys.open_audit";
/// The most characters of a text from a client that are shown. A name is a
/// few words; what is longer is cut, and the page says by how much.
const DATA_SHOWN: usize = 120;
/// The most characters of a text the user is asked to confirm: a path or a
/// name on Linux fits.
const ASKED_SHOWN: usize = 4096;

/// Registers the key bindings of the page. They only apply while the page
/// has the keyboard, so Escape in a pane stays input for its program.
pub fn init(cx: &mut App) {
    // The part about sets has two fields. Bound before the keys of the page,
    // as on the other pages with fields.
    text_field::init(cx);
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("space", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("up", ScrollUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", ScrollDown, Some(KEY_CONTEXT)),
        KeyBinding::new("pageup", PageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("pagedown", PageDown, Some(KEY_CONTEXT)),
        KeyBinding::new("home", ScrollToTop, Some(KEY_CONTEXT)),
        KeyBinding::new("end", ScrollToBottom, Some(KEY_CONTEXT)),
    ]);
    cx.bind_keys(page_layout::keys(KEY_CONTEXT));
}

/// Everything the page shows; the owner fills it in and replaces it
/// whenever something changes. No entry of the log is among it: the log is
/// what the page "Log" shows, and this page only leads there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AiState {
    /// Why AI clients cannot connect in this run at all, if so (for
    /// example: another Mimir holds the socket). Then the switches are
    /// shown unavailable and this sentence says why. It comes from the
    /// program and is shown as it is.
    pub unavailable: Option<String>,
    /// Whether clients are admitted.
    pub enabled: bool,
    /// Which levels are switched on.
    pub levels: Levels,
    /// The socket clients connect to, for the user to see where it is.
    pub socket: Option<PathBuf>,
    /// The command line that adds Mimir to Claude Code, to be read and
    /// copied, e.g. `claude mcp add mimir -- /path/to/mimir mcp --key-file
    /// /path/to/the/key`. It names the file with the key and never the key.
    pub command: Option<String>,
    /// The same for each client whose key file is there, by its id.
    pub client_commands: std::collections::BTreeMap<String, String>,
    /// Which clients the user removed cannot be told, and nobody connects
    /// until they have looked at the list (`Gate::clients_in_doubt`).
    pub clients_in_doubt: bool,
    /// The clients the user made (`Gate::ai_clients`). Nobody else can
    /// connect. Never a key.
    pub ai_clients: Vec<ListedClient>,
    /// The clients connected right now, in the order they came.
    pub clients: Vec<ClientRow>,
    /// How many panes are isolated (no client is told about them).
    pub isolated: usize,
    /// What this machine lets one program of the user do to another, read
    /// once at the start: a part of what isolation does not hold.
    pub between_programs: BetweenPrograms,
    /// The control interface of the test mode is open in this run (a start
    /// switch opens it; it is not this access and has no levels).
    pub test_interface: bool,
    /// The approval rules the user gave ("always"): every one, with what it
    /// allows. Permissions for a pane are not rules and not in it: they end
    /// with the pane.
    pub rules: Vec<Rule>,
    /// Where the rules are kept on disk, if they are kept.
    pub rules_place: Option<PathBuf>,
    /// The developer mode as the user left it: what its switches show.
    pub developer: DeveloperMode,
    /// It is switched on and does not hold: its entry carries no valid
    /// seal, or the vault is locked (`Gate::developer`). The page says so
    /// beside the switch, which stays as the user left it.
    pub developer_withheld: bool,
    /// What can be said of the seals over rights entries right now
    /// (`Gate::seal_state`): no vault, locked, open. `None` until the owner
    /// said it; the page then shows nothing about seals.
    pub seals: Option<SealState>,
    /// The levels no yes can switch on right now, and why
    /// (`Gate::levels_wait`): the page says so, and the window does not ask.
    pub levels_wait: Option<LevelsWait>,
    /// The entries without a valid seal, for the user to confirm or take
    /// away (`Gate::unconfirmed`). Empty unless the vault is open, or
    /// entries wait since one ended.
    pub unconfirmed: Vec<Unconfirmed>,
    /// What is kept for sessions no open pane shows (`Gate::kept_limits`).
    pub kept_limits: Vec<KeptLimit>,
    /// What was restricted is lost, and every session is at the lowest level
    /// until the user raises it (`Gate::limits_lost`).
    pub limits_lost: bool,
    /// Something the user took away is written nowhere yet, or no other window
    /// could be told of it (`Gate::limits_not_kept`).
    pub limits_not_kept: bool,
    /// The entries Mimir took over once without a vault and that still say
    /// what they said then (`Gate::taken_over`): they count without the
    /// user having been asked, so the page lists them.
    pub taken_over: Vec<Unconfirmed>,
    /// When they were taken over, in milliseconds since the Unix epoch, as
    /// the marker says: the page shows the day, so that a take-over nobody
    /// expected can be noticed.
    pub taken_over_at: Option<u64>,
    /// Of `unconfirmed`, the entries that counted before a vault was set up
    /// (`Gate::noted_unconfirmed`): the page marks each and offers one
    /// action for all of them. Nothing is sealed that it did not show.
    pub noted: Vec<Unconfirmed>,
    /// The panes a seal keeps from AI clients right now
    /// (`Gate::withheld_panes`): the window marks them as locked until the
    /// vault is open, apart from the panes the user isolated.
    pub withheld_panes: std::collections::BTreeSet<u64>,
    /// The panes whose session the user isolated in another window
    /// (`Gate::isolated_elsewhere`): no client reaches them here either.
    pub isolated_elsewhere: std::collections::BTreeSet<u64>,
    /// The remembered sessions, by name, a seal keeps isolated while their
    /// entry is gone or says otherwise, or that nothing can be told of
    /// them yet (`Gate::isolated_by_seal`). The window isolates a pane that
    /// shows one and keeps one without a pane from clients.
    pub isolated_by_seal: IsolatedBySeal,
    /// The ids of the entries of remembered sessions that may reach
    /// clients right now (`Gate::released_sessions`): a session the window
    /// holds to the seal of its entry is kept from clients until its entry
    /// is among them.
    pub released_sessions: std::collections::BTreeSet<String>,
    /// The user's own dangerous patterns, beside the fixed ones.
    pub own_patterns: Vec<OwnPattern>,
    /// Where the own patterns are kept on disk, if they are kept.
    pub patterns_place: Option<PathBuf>,
    /// The panes in which simple commands of `run_command` run without a
    /// question, as the gate says (`Gate::simple_commands_panes`). The
    /// window marks them; it does not decide it.
    pub simple_commands_unasked: std::collections::BTreeSet<u64>,
    /// The panes in auto mode, as the gate says (`Gate::auto_switched`).
    /// The window marks them; it does not decide it.
    pub auto_mode: std::collections::BTreeSet<u64>,
    /// The user's one switch, "AI may work", is on, as the gate says
    /// (`Gate::open_mode`): every pane that is not isolated is an open one.
    pub open: bool,
    /// The standing approvals rest, and auto mode with them: commands ask.
    pub auto_rests: bool,
    /// How auto mode ended last in a pane (`Gate::auto_ended`).
    pub auto_ended: std::collections::BTreeMap<u64, mimir_core::access::AutoEnd>,
    /// The panes an AI client opened that take auto mode over from the pane
    /// they come from, those the user is asked about once, and those for
    /// which a yes could come to nothing (`Gate::auto_births`).
    pub auto_inherit: Vec<u64>,
    pub auto_offer: Vec<u64>,
    pub auto_barred: Vec<u64>,
    /// The settings presets and what holds on this machine, for the page
    /// "Settings". `None` until the owner said it.
    pub presets: Option<crate::preset_view::PresetsState>,
    /// What the user allowed for each pane alone, as the gate says
    /// (`Gate::pane_permissions`).
    pub pane_permissions: std::collections::BTreeMap<u64, Vec<PanePermission>>,
    /// The panes with a highest level of their own that is lower than 4, as
    /// the gate says (`Gate::pane_levels`).
    pub pane_levels: std::collections::BTreeMap<u64, Level>,
    /// The sets of approvals there are, the one that comes with Mimir first
    /// (`Gate::sets`). Empty until the owner said them; the page then shows
    /// nothing about sets.
    pub sets: Vec<ListedSet>,
    /// The sets that are on in each pane, as the gate says
    /// (`Gate::pane_sets`).
    pub pane_sets: std::collections::BTreeMap<u64, PaneSets>,
    /// The user's bar lists of the checking hook (`Gate::bar_lists`): the
    /// pages "Hooks" and "SSH" show them, this one only those that wait.
    pub bars: Vec<mimir_core::access::ListedBar>,
    /// What the checking hook of this machine does (`Gate::local_hook_mode`),
    /// for the page "Hooks".
    pub local_hook: mimir_core::access::LocalHookMode,
    /// How many seals stand for an entry the user took away, because the
    /// vault did not take the write that drops them (`Gate::seals_left`).
    /// Until they are gone, the old file put back would count again; the
    /// page says so.
    pub seals_left: usize,
    /// The vault has no room for one more seal (`Gate::seals_full`).
    pub seals_full: bool,
}

impl AiState {
    /// Whether no client of the user's can let anybody in, whatever the
    /// switches say. While the seals cannot be checked those that are listed
    /// only wait for the vault.
    pub fn lets_nobody_in(&self) -> bool {
        let withheld = self.seals.is_some_and(SealState::waits_for_vault);
        !self
            .ai_clients
            .iter()
            .any(|client| client.counts || withheld)
    }

    /// The highest level of a pane where it is lower than what the switches
    /// of the levels let an AI do anywhere: what the pane is marked with.
    /// `None` where the pane takes nothing away.
    pub fn lower_level(&self, pane: u64) -> Option<Level> {
        let everywhere = Level::ALL
            .into_iter()
            .filter(|level| self.levels.allows(*level))
            .max()?;
        self.pane_levels
            .get(&pane)
            .copied()
            .filter(|highest| *highest < everywhere)
    }
}

/// An open pane as the page lists it, with what an AI may do in it now
/// (`docs/SPEC.md`, "Was die KI in jedem Pane darf").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneRow {
    pub pane: u64,
    /// What the header of the pane calls it. A program may have set it:
    /// data.
    pub name: String,
    /// The host it runs on.
    pub host: String,
    pub reach: PaneReach,
    /// Simple commands run unasked there, as far as the switch goes.
    pub simple: bool,
    /// What the user allowed does not count right now ([`held_back`]): then
    /// every command asks, whatever the switch says.
    pub approvals_rest: bool,
    pub permissions: Vec<PanePermission>,
    /// The highest level an AI may use there; level 4 where the pane has
    /// none of its own. The switches of the levels stay the upper bound.
    pub highest: Level,
}

/// Whether an AI reaches a pane at all, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneReach {
    /// It does, as far as the levels go.
    Reached,
    /// The user isolated the pane.
    Isolated,
    /// The user isolated its session in another window
    /// ([`AiState::isolated_elsewhere`]).
    IsolatedElsewhere,
    /// A seal that is missing or cannot be checked keeps it back.
    Withheld,
    /// It is on the host of a server.
    Server,
}

impl PaneRow {
    /// What holds in the pane now, in one sentence.
    pub fn words(&self) -> String {
        match self.reach {
            PaneReach::Isolated => t!("ai.pane_isolated"),
            PaneReach::IsolatedElsewhere => t!("ai.pane_isolated_elsewhere"),
            PaneReach::Withheld => t!("ai.pane_withheld"),
            PaneReach::Server => t!("ai.pane_server"),
            // Below level 4 no command runs there, whatever else is set.
            PaneReach::Reached => match self.highest {
                Level::Read => t!("ai.pane_level_read"),
                Level::Navigate => t!("ai.pane_level_navigate"),
                Level::Write => t!("ai.pane_level_write"),
                Level::Run if self.simple && !self.approvals_rest => t!("ai.pane_simple"),
                Level::Run => t!("ai.pane_asks"),
            },
        }
        .into_owned()
    }

    /// What the user allowed for this pane alone, in one sentence; `None`
    /// where that is nothing. The words of a command are data.
    pub fn permission_words(&self) -> Option<String> {
        let given: Vec<String> = self
            .permissions
            .iter()
            .map(|permission| match permission {
                PanePermission::Tool(name) => as_data(name),
                PanePermission::Key(name) => {
                    t!("ai.pane_permission_key", key = as_data(name)).into_owned()
                }
                PanePermission::Command(words) => {
                    let words = as_data(&words.join(" "));
                    t!("ai.pane_permission_command", words = words).into_owned()
                }
            })
            .collect();
        (!given.is_empty())
            .then(|| t!("ai.pane_permissions", given = given.join(", ")).into_owned())
    }
}

/// A client that is connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientRow {
    /// What the client says it is: "mcp", "built_in", "voice" or "test".
    pub role: String,
    /// What the user calls the client; for a test client what it calls
    /// itself.
    pub name: String,
    /// Since when it is connected, in milliseconds since the Unix epoch.
    pub since: u64,
}

/// An entry of the audit log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRow {
    /// When, in milliseconds since the Unix epoch.
    pub time: u64,
    /// The role and the name of the client that called.
    pub role: String,
    pub client: String,
    /// The name of the tool, as the log has it.
    pub tool: String,
    /// The level the call needed, if the log says so.
    pub level: Option<u8>,
    /// The pane the call was about, if it was about one.
    pub pane: Option<u64>,
    /// The SSH profile the call named, if it named one: its id as the log
    /// holds it, or what the user calls the profile where the owner of
    /// the row knows that.
    pub profile: Option<String>,
    /// The key a `send_key` call sent, by its name in the log.
    pub key: Option<String>,
    /// The text size a `set_text_size` call chose, in pixels.
    pub size: Option<u32>,
    /// Where the address leads that a call opened or was refused to open, if
    /// it was about one. The host was written by a client or came from a
    /// remote: data.
    pub address: Option<mimir_core::audit::LoggedAddress>,
    /// `"pane"` or the id of the rule that let the call through without a
    /// question.
    pub allowed_by: Option<String>,
    /// The call gave the pane it opened a name. The name itself is not in
    /// the log.
    pub named: bool,
    /// Which old host key the user removed, and for which new one.
    pub host_key: Option<mimir_core::audit::HostKeyDetails>,
    /// Which way no seal vouched for the user said yes to.
    pub way: Option<mimir_core::audit::WayDetails>,
    /// Why a yes of the user's came to nothing.
    pub void: Option<mimir_core::audit::VoidDetails>,
    /// The program that answered as the system's keyring: data.
    pub keyring: Option<String>,
    /// How many of the same this entry stands for, if it says so.
    pub count: Option<u64>,
    pub outcome: LogOutcome,
    /// The port on this machine of a port forward the call opened or
    /// ended.
    pub local_port: Option<u16>,
    /// The port on the host of a forward the call opened. Where it led is
    /// not in the log.
    pub remote_port: Option<u16>,
}

/// What became of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogOutcome {
    Allowed,
    /// Passed the checks, and the user was asked; a later entry of the
    /// same call says the user did not confirm it.
    Asked,
    Done,
    /// With the refusal code as the log has it, e.g. "level".
    Refused(String),
    /// The client left before anything was carried out.
    ClientLeft,
    /// It was being carried out and no answer came any more: whether it
    /// was carried out is not known.
    Unknown,
}

/// What the page asks of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiPageEvent {
    /// The user wants back to the panes.
    Closed,
    /// The user switched the access on or off.
    AccessToggled(bool),
    /// The user switched one level on or off.
    LevelToggled(Level, bool),
    /// The user wants these levels on, all of them with one yes: those the
    /// page showed as off at the click, never empty (`docs/SPEC.md`, "Alle
    /// Stufen mit einem Ja").
    LevelsOn(Vec<Level>),
    /// The user wants every level off now. It names none: what this page
    /// shows as off can be on in another window.
    LevelsOff,
    /// The user wants every connected client disconnected now. The user was
    /// asked and said yes.
    DisconnectRequested,
    /// The user wants to see the log: the page "Log", in the place of this
    /// one.
    LogRequested,
    /// The user wants to see the hooks of Claude Code: the page "Hooks",
    /// in the place of this one.
    HooksRequested,
    /// What the page shows may be old: the owner is asked to say what is
    /// true now. No control of the page asks for this. Whoever shows the
    /// page sends it in the page's name when it opens it.
    StateRequested,
    /// The user wants the command line in the clipboard.
    CommandCopied,
    /// The user wants the command line that names the key file of the client
    /// with this id in the clipboard. Never the key.
    ClientCommandCopied(String),
    /// The user makes a client of this name that may use this level at
    /// most. The window asks first, the gate makes it and writes its key
    /// file, and the page shows which ([`AiPage::show_made`]).
    ClientAdded(String, Level),
    /// The user gives the client with this id this highest level.
    ClientLevelChosen(String, Level),
    /// The user pins the client with this id to this program, which the page
    /// named as the one that used its key last.
    ClientPinned(String, String),
    /// The user lets go of the program this client is pinned to.
    ClientUnpinned(String),
    /// The user has looked at the list of clients ([`AiState::clients_in_doubt`]).
    ClientsChecked,
    /// The user removed the client with this id: its connections end now.
    ClientRemoved(String),
    /// The user removed an approval rule, named by the id of its entry.
    /// The owner removes it and answers with a new state.
    RuleRemoved(String),
    /// The user wants this pane isolated, or no longer: the window does
    /// what its key for the active pane does.
    PaneIsolationToggled(u64),
    /// The user wants simple commands to run unasked in this pane, or asked
    /// again: the window asks the gate, as from the menu of the pane.
    PaneSimpleToggled(u64),
    /// The user ends auto mode of every pane: the window does what its key
    /// for that does.
    AutoModeAllOff,
    /// The user uses the one switch, "AI may work": the window does what
    /// its key for that does (off at once, on after the bar that asks).
    OpenToggled,
    /// The user gives this pane this highest level; level 4 takes its own
    /// away. The gate decides and logs it.
    PaneLevelChosen(u64, Level),
    /// The user takes away what was allowed for this pane alone.
    PanePermissionsTaken(u64),
    /// The user switches a set of approvals on or off in this pane. The gate
    /// decides, keeps and logs it.
    PaneSetToggled { pane: u64, set: String, on: bool },
    /// The user makes a set of this name, without a rule.
    SetAdded(String),
    /// The user wants a set from this file: it comes unconfirmed.
    SetImportRequested(PathBuf),
    /// The user wants this set written into this new file.
    SetExportRequested(String, PathBuf),
    /// The user confirmed a set from a file, as the page showed it.
    SetConfirmed(String, Box<SetValue>),
    /// The user removed a set.
    SetRemoved(String),
    /// The user took a rule out of a set.
    SetRuleRemoved { set: String, rule: String },
    /// The user put this switch of the developer mode to this. The owner
    /// tells the gate, which knows what the others are: the page never
    /// sends what it read of them (finding E1 of the third review of 24
    /// December 2026).
    DeveloperChanged(DeveloperSwitch, bool),
    /// The user confirmed an entry without its seal, as the page showed it:
    /// the owner has the gate seal exactly that, as the user's, and answers
    /// with a new state. If the entry says something else by now, the gate
    /// seals nothing.
    SealConfirmed(Box<Unconfirmed>),
    /// The user chose "seal these" for the entries that counted before a
    /// vault was set up, as the page showed them: the owner has the gate
    /// seal each that still says exactly that, and log each.
    NotedSealed(Vec<Unconfirmed>),
    /// The user took such an entry away (for a pattern removed outside the
    /// window: kept it), as the page showed it: what gives something back is
    /// done only while the entry still says that.
    SealDiscarded(Box<Unconfirmed>),
    /// The user lifted what is kept for a session no pane shows, as the page
    /// showed it: the owner has the gate do it, only while exactly that is
    /// still kept.
    LimitLifted(Box<KeptLimit>),
    /// The user wants to open or set up the vault, from the part about
    /// seals: the page "Vault", in the place of this one.
    VaultRequested,
    /// The user's word, from the part about seals, that the missing vault
    /// is gone (`SealState::Gone`): the owner asks the core
    /// (`Request::ConfirmVaultGone`), and from then on there is no vault.
    /// No tool of the control interface does this.
    VaultGoneConfirmed,
    /// The user wants the key and the index of the seals made anew, while
    /// they do not read (`SealState::Unreadable`; `docs/SPEC.md`, "Siegel
    /// neu anlegen"): the page "Vault", in the place of this one, with the
    /// form that asks for the way in once more. No tool of the control
    /// interface does this.
    SealsAnewRequested,
}

/// A tool as the page lists it under its level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolLine {
    /// The name of the tool, as a client calls it and as the log has it.
    pub name: &'static str,
    /// What the tool does, in the language of the interface.
    pub words: String,
}

/// A connected client as its row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientLine {
    /// The role in words; a role the page does not know as it was given.
    pub role: String,
    /// The name of the client, as data. Empty if it has none.
    pub name: String,
    /// When it connected: the day and the time in UTC.
    pub since: String,
    /// For how long it has been connected. `None` until the owner has said
    /// what time it is.
    pub duration: Option<String>,
}

/// An entry of the log as its row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    /// The day in UTC. It stands once above the entries of that day.
    pub day: String,
    /// The time of day in UTC.
    pub time: String,
    /// How long ago that was. `None` until the owner has said what time it
    /// is.
    pub ago: Option<String>,
    /// The role of the client in words, and its name as data.
    pub role: String,
    pub client: String,
    pub tool: String,
    /// The pane and the level in words, or nothing.
    pub pane: Option<String>,
    pub level: Option<String>,
    /// What became of the call, in words.
    pub outcome: String,
    /// Whether the call was refused; such a row is set apart.
    pub refused: bool,
}

/// The sentence at the top of the page: the truth of the moment.
pub fn summary_text(state: &AiState) -> String {
    if state.unavailable.is_some() {
        return t!("ai.summary_unavailable").into_owned();
    }
    match (state.enabled, state.clients.len()) {
        (false, 0) => t!("ai.summary_off").into_owned(),
        // Off, and somebody is still there: "nobody" would not be true.
        (false, 1) => t!("ai.summary_off_still_one").into_owned(),
        (false, count) => t!("ai.summary_off_still_many", count = count).into_owned(),
        (true, 0) => t!("ai.summary_on_none").into_owned(),
        (true, 1) => t!("ai.summary_on_one").into_owned(),
        (true, count) => t!("ai.summary_on_many", count = count).into_owned(),
    }
}

/// How many panes are isolated, as a sentence.
pub fn isolated_text(count: usize) -> String {
    match count {
        0 => t!("ai.isolated_none").into_owned(),
        1 => t!("ai.isolated_one").into_owned(),
        count => t!("ai.isolated_many", count = count).into_owned(),
    }
}

/// What this machine lets one program of the user do to another, and what
/// that means for an isolated pane: a sentence for the memory of a program
/// and one for keys nobody pressed.
pub fn between_programs_text(machine: BetweenPrograms) -> [String; 2] {
    let memory = match machine.memory {
        Memory::OfAny => t!("ai.machine_memory_any"),
        Memory::OfItsChildren => t!("ai.machine_memory_children"),
        Memory::WithAdminRights => t!("ai.machine_memory_admin"),
        Memory::OfNone => t!("ai.machine_memory_none"),
        Memory::NotKnown => t!("ai.machine_memory_unknown"),
    };
    let made_keys = match machine.made_keys {
        MadeKeys::IntoItsOwn => t!("ai.machine_keys_own"),
        MadeKeys::WithAdminRights => t!("ai.machine_keys_admin"),
        MadeKeys::NotKnown => t!("ai.machine_keys_unknown"),
    };
    [memory.into_owned(), made_keys.into_owned()]
}

/// How many lines of the log could not be read, as a sentence. Nothing if
/// every line could.
pub fn damaged_text(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some(t!("ai.log_damaged_one").into_owned()),
        count => Some(t!("ai.log_damaged_many", count = count).into_owned()),
    }
}

/// The question before every client is disconnected.
pub fn disconnect_question(count: usize) -> String {
    match count {
        1 => t!("ai.disconnect_question_one").into_owned(),
        count => t!("ai.disconnect_question_many", count = count).into_owned(),
    }
}

/// What a client says it is, in words. A role the page does not know is
/// shown as it was given, as data.
pub fn role_text(role: &str) -> String {
    match role {
        "mcp" => t!("ai.role_mcp").into_owned(),
        "built_in" => t!("ai.role_built_in").into_owned(),
        "voice" => t!("ai.role_voice").into_owned(),
        "test" => t!("ai.role_test").into_owned(),
        "hook" => t!("ai.role_hook").into_owned(),
        "login" => t!("ai.role_login").into_owned(),
        "core" => t!("ai.role_core").into_owned(),
        "user" => t!("ai.role_user").into_owned(),
        other => as_data(other),
    }
}

/// What became of a call, in words. Every refusal code of the protocol has
/// its own text; a code the page does not know is shown as itself.
pub fn outcome_text(outcome: &LogOutcome) -> String {
    let code = match outcome {
        LogOutcome::Allowed => return t!("ai.outcome_allowed").into_owned(),
        LogOutcome::Asked => return t!("ai.outcome_asked").into_owned(),
        LogOutcome::Done => return t!("ai.outcome_done").into_owned(),
        LogOutcome::ClientLeft => return t!("ai.outcome_client_left").into_owned(),
        LogOutcome::Unknown => return t!("ai.outcome_unknown").into_owned(),
        LogOutcome::Refused(code) => code.as_str(),
    };
    match code {
        "disabled" => t!("ai.refused_disabled").into_owned(),
        "level" => t!("ai.refused_level").into_owned(),
        "isolated" => t!("ai.refused_isolated").into_owned(),
        "unknown_pane" => t!("ai.refused_unknown_pane").into_owned(),
        "not_confirmed" => t!("ai.refused_not_confirmed").into_owned(),
        "invalid" => t!("ai.refused_invalid").into_owned(),
        "busy" => t!("ai.refused_busy").into_owned(),
        "rate_limited" => t!("ai.refused_rate_limited").into_owned(),
        "protocol" => t!("ai.refused_protocol").into_owned(),
        "barred" => t!("ai.refused_barred").into_owned(),
        "locked" => t!("ai.refused_locked").into_owned(),
        "key" => t!("ai.refused_key").into_owned(),
        "asked" => t!("ai.refused_asked").into_owned(),
        other => {
            let code = as_data(other);
            t!("ai.refused_other", code = code).into_owned()
        }
    }
}

/// The tools a level covers, in the order the page lists them.
///
/// Which level a tool needs is asked of the protocol itself, with one call
/// of each tool: the page then cannot say something else than the core
/// checks.
pub fn level_tools(level: Level) -> Vec<ToolLine> {
    let calls = [
        Tool::ListPanes {},
        Tool::ReadPane {
            pane: 0,
            what: ReadWhat::Screen,
            lines: None,
            since: None,
        },
        // Beside what a pane shows: which agent runs in it, and who waits.
        Tool::ReadAgent { pane: 0 },
        Tool::ReadInbox {},
        // What the agents of a pane did, as Mimir recorded it.
        Tool::ReadRecord {
            pane: 0,
            limit: None,
        },
        // Waiting for an agent reads its state, as the list of panes does.
        Tool::WaitFor {
            pane: 0,
            until: None,
            timeout_ms: 1,
        },
        // What a client may do now: its own levels, read like the panes.
        Tool::CurrentAccess {},
        // The same for each pane.
        Tool::ListPaneRights {},
        Tool::FocusPane { pane: 0 },
        Tool::OpenPane {
            beside: None,
            side: None,
            name: None,
        },
        Tool::MinimizePane { pane: 0 },
        Tool::RestorePane { pane: 0 },
        Tool::ZoomPane { pane: 0 },
        Tool::ShowAgentPanel { pane: 0 },
        Tool::HideAgentPanel {},
        Tool::ShowInbox {},
        // The page "Overview" in either view: it only arranges the window.
        Tool::ShowTerminalOverview {},
        Tool::ShowAgentOverview {},
        // The rest of the arrangement, as the keys and the pointer do it.
        Tool::ShowSidebar {},
        Tool::HideSidebar {},
        Tool::ShowPage {
            page: mimir_proto::control::Page::Settings,
        },
        Tool::FoldGroup {
            folder: None,
            host: None,
            pane: Some(0),
            folded: true,
        },
        Tool::ResizeSplit {
            pane: 0,
            side: mimir_proto::control::Side::Right,
            percent: 10,
        },
        Tool::SetWidth {
            part: mimir_proto::control::WindowPart::Sidebar,
            width: 240,
        },
        Tool::MovePane {
            pane: 0,
            beside: 1,
            side: mimir_proto::control::PaneSide::Right,
        },
        // Asked again in a pane: a no is welcome from a client too.
        Tool::EndAutoMode { pane: 0 },
        // A pane let go ends nothing: navigating, like minimising.
        Tool::DetachPane { pane: 0 },
        Tool::OpenReference {
            pane: 0,
            kind: ReferenceKind::MergeRequest,
            number: 1,
        },
        Tool::OpenLink { url: String::new() },
        // The text size, as the settings page sets it.
        Tool::SetTextSize { size: 14 },
        // The folders of the sidebar: read like the panes, arranged like
        // them.
        Tool::ListFolders {},
        Tool::CreateFolder {
            name: String::new(),
        },
        Tool::MoveToFolder {
            pane: 0,
            folder: None,
        },
        Tool::MoveFolder {
            folder: String::new(),
            up: true,
        },
        Tool::RemoveFolder {
            folder: String::new(),
        },
        Tool::WriteText {
            pane: 0,
            text: String::new(),
        },
        Tool::SendEnter { pane: 0 },
        // The level of a call follows from its key: one that only moves is
        // written like text. The keys that run are added below.
        Tool::SendKey {
            pane: 0,
            key: NamedKey::Up,
        },
        Tool::ClosePane { pane: 0 },
        Tool::ListProfiles {},
        Tool::ConnectProfile {
            profile: String::new(),
            name: None,
        },
        Tool::ListHostSessions {
            profile: String::new(),
        },
        Tool::OpenHostSession {
            profile: String::new(),
            session: String::new(),
            name: None,
        },
        Tool::EndHostSession {
            profile: String::new(),
            session: String::new(),
        },
        // Port forwards: which stand is read like the profiles; opening
        // one is asked every time; ending one only closes a port here.
        Tool::ListForwards {},
        Tool::AddForward {
            profile: String::new(),
            local_port: mimir_proto::FORWARD_LOWEST_LOCAL_PORT,
            remote_host: None,
            remote_port: 1,
        },
        Tool::RemoveForward {
            profile: String::new(),
            local_port: mimir_proto::FORWARD_LOWEST_LOCAL_PORT,
        },
        // The earlier sessions of Claude Code: both tools keep their
        // levels and are held back at the gate, which refuses every call
        // (`docs/SPEC.md`, "Werkzeuge für frühere Sitzungen").
        Tool::ListAgentSessions {
            profile: String::new(),
        },
        Tool::ResumeAgentSession {
            profile: String::new(),
            project: String::new(),
            session: String::new(),
            name: None,
        },
    ];
    let mut lines: Vec<ToolLine> = calls
        .iter()
        .filter(|call| call.level() == level)
        .map(|call| ToolLine {
            name: call.name(),
            words: tool_words(call.name()),
        })
        .collect();
    // Text with a line break in it is a key press, and needs the level of
    // one. The page lists that under the level it needs.
    let with_keys = Tool::WriteText {
        pane: 0,
        text: "\n".to_owned(),
    };
    if with_keys.level() == level {
        lines.push(ToolLine {
            name: with_keys.name(),
            words: t!("ai.tool_write_text_keys").into_owned(),
        });
    }
    // `send_key` stands at both levels: with the keys that move at the
    // first (from the list above), with the keys that run at the second.
    let running_key = Tool::SendKey {
        pane: 0,
        key: NamedKey::Escape,
    };
    if running_key.level() == level {
        lines.push(ToolLine {
            name: running_key.name(),
            words: t!("ai.tool_send_key_run").into_owned(),
        });
    }
    // A command with Enter, judged by Mimir first: last, after the tools
    // whose Enter is not judged.
    let command = Tool::RunCommand {
        pane: 0,
        command: String::new(),
    };
    if command.level() == level {
        lines.push(ToolLine {
            name: command.name(),
            words: tool_words(command.name()),
        });
    }
    // A name for a pane, asked every time: last, after the commands.
    let naming = Tool::NamePane {
        pane: 0,
        name: String::new(),
    };
    if naming.level() == level {
        lines.push(ToolLine {
            name: naming.name(),
            words: tool_words(naming.name()),
        });
    }
    // A name for a folder, asked every time like the name of a pane.
    let folder_naming = Tool::RenameFolder {
        folder: String::new(),
        name: String::new(),
    };
    if folder_naming.level() == level {
        lines.push(ToolLine {
            name: folder_naming.name(),
            words: tool_words(folder_naming.name()),
        });
    }
    lines
}

/// What a tool does, in plain words. Empty for a tool the page has no
/// words for; a test holds that there is none.
fn tool_words(name: &str) -> String {
    match name {
        "list_panes" => t!("ai.tool_list_panes").into_owned(),
        "read_pane" => t!("ai.tool_read_pane").into_owned(),
        "read_agent" => t!("ai.tool_read_agent").into_owned(),
        "read_inbox" => t!("ai.tool_read_inbox").into_owned(),
        "read_record" => t!("ai.tool_read_record").into_owned(),
        "wait_for" => t!("ai.tool_wait_for").into_owned(),
        "current_access" => t!("ai.tool_current_access").into_owned(),
        "list_pane_rights" => t!("ai.tool_list_pane_rights").into_owned(),
        "show_agent_panel" => t!("ai.tool_show_agent_panel").into_owned(),
        "hide_agent_panel" => t!("ai.tool_hide_agent_panel").into_owned(),
        "show_inbox" => t!("ai.tool_show_inbox").into_owned(),
        "show_terminal_overview" => t!("ai.tool_show_terminal_overview").into_owned(),
        "show_agent_overview" => t!("ai.tool_show_agent_overview").into_owned(),
        "set_text_size" => t!("ai.tool_set_text_size").into_owned(),
        "focus_pane" => t!("ai.tool_focus_pane").into_owned(),
        "open_pane" => t!("ai.tool_open_pane").into_owned(),
        "minimize_pane" => t!("ai.tool_minimize_pane").into_owned(),
        "restore_pane" => t!("ai.tool_restore_pane").into_owned(),
        "zoom_pane" => t!("ai.tool_zoom_pane").into_owned(),
        "detach_pane" => t!("ai.tool_detach_pane").into_owned(),
        "open_reference" => t!("ai.tool_open_reference").into_owned(),
        "open_link" => t!("ai.tool_open_link").into_owned(),
        "write_text" => t!("ai.tool_write_text").into_owned(),
        "send_enter" => t!("ai.tool_send_enter").into_owned(),
        "run_command" => t!("ai.tool_run_command").into_owned(),
        "send_key" => t!("ai.tool_send_key").into_owned(),
        "close_pane" => t!("ai.tool_close_pane").into_owned(),
        "list_profiles" => t!("ai.tool_list_profiles").into_owned(),
        "connect_profile" => t!("ai.tool_connect_profile").into_owned(),
        "list_host_sessions" => t!("ai.tool_list_host_sessions").into_owned(),
        "open_host_session" => t!("ai.tool_open_host_session").into_owned(),
        "end_host_session" => t!("ai.tool_end_host_session").into_owned(),
        "name_pane" => t!("ai.tool_name_pane").into_owned(),
        "list_folders" => t!("ai.tool_list_folders").into_owned(),
        "create_folder" => t!("ai.tool_create_folder").into_owned(),
        "move_to_folder" => t!("ai.tool_move_to_folder").into_owned(),
        "move_folder" => t!("ai.tool_move_folder").into_owned(),
        "remove_folder" => t!("ai.tool_remove_folder").into_owned(),
        "rename_folder" => t!("ai.tool_rename_folder").into_owned(),
        "list_forwards" => t!("ai.tool_list_forwards").into_owned(),
        "list_agent_sessions" => t!("ai.tool_list_agent_sessions").into_owned(),
        "resume_agent_session" => t!("ai.tool_resume_agent_session").into_owned(),
        "add_forward" => t!("ai.tool_add_forward").into_owned(),
        "remove_forward" => t!("ai.tool_remove_forward").into_owned(),
        "show_sidebar" => t!("ai.tool_show_sidebar").into_owned(),
        "hide_sidebar" => t!("ai.tool_hide_sidebar").into_owned(),
        "show_page" => t!("ai.tool_show_page").into_owned(),
        "fold_group" => t!("ai.tool_fold_group").into_owned(),
        "resize_split" => t!("ai.tool_resize_split").into_owned(),
        "set_width" => t!("ai.tool_set_width").into_owned(),
        "move_pane" => t!("ai.tool_move_pane").into_owned(),
        "end_auto_mode" => t!("ai.tool_end_auto_mode").into_owned(),
        _ => String::new(),
    }
}

/// A text that came from a client, made fit to be shown: what can be read
/// stays as it is, whatever it says. A character that does not show, or
/// that changes how the text around it is laid out, is written as its code,
/// so that a name cannot break out of its row or hide a part of itself.
/// What is longer than a name has reason to be is cut, and the text says by
/// how much.
pub fn as_data(text: &str) -> String {
    coded(text, DATA_SHOWN, mimir_proto::hidden::is_hidden)
}

/// A text of a client, a host or a file as it stands in what the user is
/// asked to confirm: as [`as_data`], and what misleads where a decision is
/// made ([`mimir_proto::hidden::misleads`]: blanks that are no plain ones,
/// letters from right to left) is written as its code too, and so is every
/// double quotation mark, so that a name cannot close the marks Mimir puts
/// round it and go on in Mimir's voice (findings P2 and P15 of the fifth
/// review). Elsewhere a Hebrew name of a pane stays readable
/// ([`as_data`]). Cut only where it is longer than anything the user could
/// have meant: what is confirmed has to be seen.
pub fn as_asked(text: &str) -> String {
    coded(text, ASKED_SHOWN, |character| {
        mimir_proto::hidden::misleads(character) || is_quotation_mark(character)
    })
}

/// A double quotation mark, of any of the forms Mimir's texts use or that
/// look like one.
pub fn is_quotation_mark(character: char) -> bool {
    matches!(
        character,
        '"' | '\u{201c}'..='\u{201f}' | '\u{ab}' | '\u{bb}' | '\u{2039}' | '\u{203a}' | '\u{ff02}'
    )
}

/// The text with every character `hides` names written as its code, cut
/// after `most` characters.
fn coded(text: &str, most: usize, hides: impl Fn(char) -> bool) -> String {
    // The place of the cut is found without reading the text to its end: a
    // client may have sent a very long one.
    let cut = text.char_indices().nth(most).map(|(at, _)| at);
    let (head, rest) = match cut {
        Some(at) => text.split_at(at),
        None => (text, ""),
    };
    let mut shown = String::with_capacity(head.len());
    for character in head.chars() {
        if hides(character) {
            shown.extend(character.escape_unicode());
        } else {
            shown.push(character);
        }
    }
    if !rest.is_empty() {
        let count = rest.len();
        shown.push(' ');
        shown.push_str(&t!("ai.data_more", count = count));
    }
    shown
}

/// The day of a moment in UTC, as `YYYY-MM-DD`. `millis` counts from the
/// Unix epoch.
pub fn utc_day(millis: u64) -> String {
    // The calendar from a count of days, without a library: the days are
    // counted from 1 March of the year 0, so that the leap day is the last
    // day of a year, in eras of 400 years, which all have the same length.
    let days = millis / 86_400_000 + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    // The month, counted from March.
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The time of day of a moment in UTC, as `HH:MM:SS`.
pub fn utc_time(millis: u64) -> String {
    let seconds = millis / 1000;
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// How long it is from `then` to `now`, as one number and its unit. `None`
/// if `then` is the later one: a duration that is not known is left out.
pub fn span_text(then: u64, now: u64) -> Option<String> {
    let seconds = now.checked_sub(then)? / 1000;
    let text = if seconds < 60 {
        t!("ai.span_seconds", count = seconds).into_owned()
    } else if seconds < 3600 {
        let minutes = seconds / 60;
        t!("ai.span_minutes", count = minutes).into_owned()
    } else if seconds < 86_400 {
        let hours = seconds / 3600;
        t!("ai.span_hours", count = hours).into_owned()
    } else {
        let days = seconds / 86_400;
        t!("ai.span_days", count = days).into_owned()
    };
    Some(text)
}

/// The keys that open the page "Log" from anywhere in the window, as a
/// user reads them in the language of the interface, e.g. "Ctrl+Shift+L".
///
/// They are written down once, in the list of shortcuts, and found there by
/// what they do, so that this page cannot name other keys than the page
/// with the settings does. `None` if the list names none; the page then
/// shows the action without keys.
pub fn log_keys() -> Option<String> {
    shortcuts::all()
        .iter()
        .find(|shortcut| shortcut.label == LOG_SHORTCUT)
        .map(|shortcut| shortcuts::display(shortcut.keys))
}

/// The name of a level's switch for tests.
fn level_selector(level: Level) -> &'static str {
    match level {
        Level::Read => "ai-level-1",
        Level::Navigate => "ai-level-2",
        Level::Write => "ai-level-3",
        Level::Run => "ai-level-4",
    }
}

/// Why less is in force than the switches and lists of the page say: the
/// approvals rest, by the user's word or because nothing could be read since
/// the start. `None` where they count.
pub fn held_back(presets: &crate::preset_view::PresetsState) -> Option<String> {
    use mimir_core::presets::Standing;
    match presets.posture.standing {
        Some(Standing::Counts) => None,
        Some(Standing::Held) => Some(t!("ai.approvals_rest").into_owned()),
        None => Some(t!("ai.not_read_yet").into_owned()),
    }
}

pub(crate) fn level_name(level: Level) -> String {
    match level {
        Level::Read => t!("ai.level_read").into_owned(),
        Level::Navigate => t!("ai.level_navigate").into_owned(),
        Level::Write => t!("ai.level_write").into_owned(),
        Level::Run => t!("ai.level_run").into_owned(),
    }
}

/// A level in one line for a question that names several: its number, its
/// name and, in short, what a client does with it. The whole of it stands at
/// its switch ([`level_meaning`]).
pub(crate) fn level_in_short(level: Level) -> String {
    let means = match level {
        Level::Read => t!("lift.level_read_short"),
        Level::Navigate => t!("lift.level_navigate_short"),
        Level::Write => t!("lift.level_write_short"),
        Level::Run => t!("lift.level_run_short"),
    };
    t!(
        "lift.level_line",
        number = level.number(),
        name = level_name(level),
        means = means
    )
    .into_owned()
}

/// What switching a level on means for the user, beyond the list of tools.
fn level_meaning(level: Level) -> String {
    match level {
        Level::Read => t!("ai.level_read_means").into_owned(),
        Level::Navigate => t!("ai.level_navigate_means").into_owned(),
        Level::Write => t!("ai.level_write_means").into_owned(),
        Level::Run => t!("ai.level_run_means").into_owned(),
    }
}

/// Where the keyboard can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    /// The way back to the panes.
    Back,
    /// The one switch, "AI may work".
    Open,
    /// What folds the details of the page in and out.
    Details,
    /// The main switch.
    Access,
    /// The action that switches every level on that is off, and the one
    /// that switches every level off.
    AllLevelsOn,
    AllLevelsOff,
    Level(Level),
    CopyCommand,
    /// The action that asks whether to disconnect every client.
    Disconnect,
    /// The answer to that question that disconnects.
    Yes,
    /// The answer that changes nothing.
    No,
    /// The way to the page "Log".
    OpenLog,
    /// The way to the page "Hooks".
    OpenHooks,
    /// The way to the page "Vault", from the part about seals.
    OpenVault,
    /// The same way, from the switches of the levels.
    OpenVaultForLevels,
    /// The action, from the part about seals, that says the missing vault
    /// is gone.
    VaultGone,
    /// The action, from the part about seals, that has them made anew
    /// while they do not read.
    SealsAnew,
    /// The action, from the part about seals, that seals at once every
    /// entry that counted before a vault was set up.
    SealNoted,
    /// The action that removes the rule shown in this row.
    Rule(usize),
    /// A switch or the action at this pane, by its number.
    Pane(u64, PaneControl),
    /// The action that ends auto mode of every pane.
    AutoAllOff,
    /// A switch of the developer mode.
    Developer(DeveloperSwitch),
    /// An action on the entry without its seal in this row: confirm it
    /// (`true`) or take it away.
    Seal(usize, bool),
    /// The action that lifts what is kept for the session in this row.
    Limit(usize),
    /// An action at the set in this row.
    Set(usize, SetControl),
    /// The action that takes this rule out of the set in this row.
    SetRule(usize, usize),
    /// The field for the name of a new set, and the action that makes it.
    SetName,
    SetAdd,
    /// The field for the path of a file, and the action that takes a set
    /// from it.
    SetPath,
    SetImport,
    /// The field for the name of a new client, the choice of its highest
    /// level, and the action that makes it.
    ClientName,
    NewClientLevel(Level),
    ClientAdd,
    /// A choice or an action at the client in this row.
    Client(usize, ClientControl),
    /// The actions at a client that was just made.
    CopyMadeCommand,
    ShowKey,
    HideKey,
    /// The action that says the user has looked at the list.
    ClientsChecked,
}

/// What a switch or an action does. A click comes from a listener as old
/// as the last frame: what a switch asks for is worked out from the state
/// at the moment of the click, not kept in the listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Close,
    ToggleAccess,
    /// Every level that is off goes on (after the user's yes to the bar);
    /// which those are is read from the state at the click.
    AllLevelsOn,
    /// Every level goes off, whatever the state says.
    AllLevelsOff,
    ToggleLevel(Level),
    CopyCommand,
    AskDisconnect,
    Answer {
        yes: bool,
    },
    OpenLog,
    OpenHooks,
    OpenVault,
    VaultGone,
    SealsAnew,
    SealNoted,
    RemoveRule(usize),
    /// A switch or the action at this pane. By its number, which is given
    /// only once: a click from an old frame reaches no other pane.
    Pane(u64, PaneControl),
    /// End auto mode of every pane.
    AutoAllOff,
    /// The one switch, "AI may work": the other way round.
    ToggleOpen,
    /// Fold the details of the page in or out.
    ToggleDetails,
    ToggleDeveloper(DeveloperSwitch),
    /// Confirm (`true`) or take away the entry without its seal in this
    /// row.
    Seal(usize, bool),
    LiftLimit(usize),
    Set(usize, SetControl),
    RemoveSetRule(usize, usize),
    AddSet,
    ImportSet,
    AddClient,
    NewClientLevel(Level),
    Client(usize, ClientControl),
    CopyMadeCommand,
    ShowKey,
    HideKey,
    ClientsChecked,
}

/// What the page offers at a pane.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum PaneControl {
    /// The switch "isolated".
    Isolated,
    /// The switch "simple commands without a question".
    Simple,
    /// The action that takes away what was allowed for the pane.
    TakePermissions,
    /// The choice of this highest level.
    Level(Level),
    /// The switch of the set in this row of the list of sets.
    Set(usize),
}

impl Act {
    /// Whether the owner decides where the keyboard goes after this: both
    /// of these leave the page.
    fn hands_over(self) -> bool {
        matches!(
            self,
            Act::Close | Act::OpenLog | Act::OpenHooks | Act::OpenVault | Act::SealsAnew
        )
    }
}

/// How much an action stands out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    /// The answer that changes nothing: bright text in a frame.
    Main,
    /// Everything else: quiet text.
    Quiet,
    /// The way to another page: the frame every page gives an action, so
    /// that it is not taken for a word of the sentence above it.
    Framed,
}

struct Button {
    stop: Stop,
    act: Act,
    /// Its name for tests.
    selector: &'static str,
    label: String,
    tone: Tone,
}

struct Switch {
    stop: Stop,
    act: Act,
    /// Its name for tests.
    selector: &'static str,
    label: String,
    on: bool,
}

/// The open question whether to disconnect every client, and where the
/// keyboard was when it was asked.
struct Asked {
    from: Option<Stop>,
}

pub struct AiPage {
    state: AiState,
    /// Whether everything below the one switch is folded out.
    details: bool,
    /// What the panes run in, as the core said it; `None` until then.
    runtimes: Option<crate::runtime_view::RuntimeState>,
    /// How the vault locks itself, for what is said of auto mode; `None`
    /// until the core said it.
    vault_locks: Option<mimir_proto::VaultAutoLock>,
    /// Every open pane with what an AI may do in it now, as the window put
    /// it together.
    panes: Vec<PaneRow>,
    /// The moment durations are counted up to, once the owner has said it.
    now: Option<u64>,
    asked: Option<Asked>,
    /// The ids of the rules as the frame that is shown lists them, so that
    /// a click removes the rule the user saw in that row and no other.
    shown_rules: Vec<String>,
    /// The entries without their seal as the frame that is shown lists
    /// them, with what they say, for the same reason: a confirmation seals
    /// what the user saw in that row and nothing else.
    shown_seals: Vec<Unconfirmed>,
    /// Of those, the entries the action "seal these" is for, as shown.
    shown_noted: Vec<Unconfirmed>,
    /// The sessions with something kept as they were last drawn.
    shown_limits: Vec<KeptLimit>,
    /// The sets as the frame that is shown lists them, for the same reason.
    shown_sets: Vec<ListedSet>,
    /// The name of a new set, and the path of a file with one.
    set_name: Entity<TextField>,
    set_path: Entity<TextField>,
    /// The clients as the frame that is shown lists them, for the same
    /// reason.
    shown_clients: Vec<ListedClient>,
    /// The name and the highest level of a new client, and whether the name
    /// that was typed last is none a client can have.
    client_name: Entity<TextField>,
    new_client_level: Level,
    client_name_refused: bool,
    /// The client that was just made, with its key: in this place alone.
    made: Option<MadeClient>,
    /// The user asked to see that key.
    made_shown: bool,
    /// The focus handles of the stops.
    handles: HashMap<Stop, FocusHandle>,
    /// The stops of the frame that is shown, in the order of reading.
    order: Vec<Stop>,
    /// In which block of the page a stop is, for scrolling to it.
    place: HashMap<Stop, usize>,
    /// How many stops of `order` have a place already.
    placed: usize,
    /// The stop the keyboard was on last.
    last_stop: Option<Stop>,
    /// The stop to bring into view with the next frame.
    reveal: Option<Stop>,
    /// Held here and not by the element, so that the page is where the user
    /// left it when its owner shows it again.
    scroll: ScrollHandle,
    /// How the page is laid out at the width it has, and its sections.
    layout: PageLayout,
    focus_handle: FocusHandle,
}

impl EventEmitter<AiPageEvent> for AiPage {}

impl LaidOut for AiPage {
    fn page_layout(&mut self) -> &mut PageLayout {
        &mut self.layout
    }
}

impl AiPage {
    pub fn new(state: AiState, cx: &mut Context<Self>) -> Self {
        let set_name = cx.new(TextField::new);
        let set_path = cx.new(TextField::new);
        for (field, act) in [(&set_name, Act::AddSet), (&set_path, Act::ImportSet)] {
            cx.subscribe(
                field,
                move |this: &mut Self, _, event: &TextFieldEvent, cx| {
                    if *event == TextFieldEvent::Submitted {
                        this.act_on_sets(act, cx);
                    }
                },
            )
            .detach();
        }
        let client_name = cx.new(TextField::new);
        cx.subscribe(
            &client_name,
            |this: &mut Self, _, event: &TextFieldEvent, cx| {
                if *event == TextFieldEvent::Submitted {
                    this.act_on_clients(Act::AddClient, cx);
                    cx.notify();
                }
            },
        )
        .detach();
        // The fields hold their own focus; the page walks them like a stop.
        let handles = HashMap::from([
            (Stop::ClientName, client_name.focus_handle(cx)),
            (Stop::SetName, set_name.focus_handle(cx)),
            (Stop::SetPath, set_path.focus_handle(cx)),
        ]);
        let scroll = ScrollHandle::new();
        Self {
            state,
            panes: Vec::new(),
            now: None,
            runtimes: None,
            vault_locks: None,
            asked: None,
            shown_rules: Vec::new(),
            shown_seals: Vec::new(),
            shown_noted: Vec::new(),
            shown_limits: Vec::new(),
            shown_sets: Vec::new(),
            set_name,
            set_path,
            shown_clients: Vec::new(),
            client_name,
            new_client_level: Level::Read,
            client_name_refused: false,
            made: None,
            made_shown: false,
            handles,
            order: Vec::new(),
            place: HashMap::new(),
            placed: 0,
            last_stop: None,
            reveal: None,
            layout: PageLayout::new(&scroll),
            scroll,
            focus_handle: cx.focus_handle(),
            details: true,
        }
    }

    /// The page as the window opens it: the one switch and what it means,
    /// with everything else folded in under "Details" (`docs/SPEC.md`, "Zwei
    /// Arten von Panes: offen und geschlossen").
    pub fn folded(state: AiState, cx: &mut Context<Self>) -> Self {
        let mut page = Self::new(state, cx);
        page.details = false;
        page
    }

    /// Whether the details are folded out.
    pub fn shows_details(&self) -> bool {
        self.details
    }

    pub fn state(&self) -> &AiState {
        &self.state
    }

    /// Replaces everything the page shows. This is the only way a switch
    /// moves.
    pub fn set_state(&mut self, state: AiState, cx: &mut Context<Self>) {
        if self.state == state {
            return;
        }
        self.state = state;
        // Without clients there is nothing to ask about.
        if self.state.clients.is_empty() {
            self.asked = None;
        }
        cx.notify();
    }

    /// The rows of the panes as the page lists them.
    pub fn panes(&self) -> &[PaneRow] {
        &self.panes
    }

    /// Replaces the rows of the panes; the window sets them whenever its
    /// panes or what the gate says of them change.
    pub fn set_panes(&mut self, panes: Vec<PaneRow>, cx: &mut Context<Self>) {
        if self.panes != panes {
            self.panes = panes;
            cx.notify();
        }
    }

    /// The time "now" in milliseconds since the Unix epoch, for "connected
    /// for 3 min"; the owner sets it when it sets the state, tests set a
    /// fixed one. Without it durations are left out. The page says which
    /// moment its durations count up to.
    pub fn set_now(&mut self, now: u64, cx: &mut Context<Self>) {
        if self.now != Some(now) {
            self.now = Some(now);
            cx.notify();
        }
    }

    /// Says what the panes run in: the page lists those without a box beside
    /// what isolation does not hold.
    pub fn set_runtimes(
        &mut self,
        runtimes: crate::runtime_view::RuntimeState,
        cx: &mut Context<Self>,
    ) {
        self.runtimes = Some(runtimes);
        cx.notify();
    }

    /// The sentence at the top, as it is shown.
    pub fn summary(&self) -> String {
        summary_text(&self.state)
    }

    /// The connected clients as their rows show them, in the order they
    /// came.
    pub fn client_lines(&self) -> Vec<ClientLine> {
        self.state
            .clients
            .iter()
            .map(|client| {
                let day = utc_day(client.since);
                let time = utc_time(client.since);
                ClientLine {
                    role: role_text(&client.role),
                    // The row says in words of its own that there is none.
                    name: if crate::audit_page::is_no_name(&client.name) {
                        String::new()
                    } else {
                        as_data(&client.name)
                    },
                    since: t!("ai.client_since", day = day, time = time).into_owned(),
                    duration: self
                        .now
                        .and_then(|now| span_text(client.since, now))
                        .map(|span| t!("ai.client_for", span = span).into_owned()),
                }
            })
            .collect()
    }

    /// Whether the page asks if every client is really to be disconnected.
    pub fn asks_disconnect(&self) -> bool {
        self.asked.is_some() && !self.state.clients.is_empty()
    }

    /// Whether the switches can be used in this run.
    fn switchable(&self) -> bool {
        self.state.unavailable.is_none()
    }

    /// The levels whose switch shows "off", lowest first.
    fn levels_off(&self) -> Vec<Level> {
        let levels = Level::ALL.into_iter();
        levels
            .filter(|level| !self.state.levels.allows(*level))
            .collect()
    }

    /// Whether a client can connect right now. Where none can in this run,
    /// the main switch does not show "on", whatever is stored: what is
    /// shown as off is off.
    fn admits(&self) -> bool {
        self.state.enabled && self.switchable()
    }

    /// The focus handle of a stop.
    fn handle(&mut self, stop: Stop, cx: &mut Context<Self>) -> FocusHandle {
        self.handles
            .entry(stop)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// The focus handle of a stop that is being built: the stop takes the
    /// next place in the order of Tab.
    fn stop_handle(&mut self, stop: Stop, cx: &mut Context<Self>) -> FocusHandle {
        self.order.push(stop);
        self.handle(stop, cx)
    }

    /// The stop of the shown frame that has the keyboard.
    fn focused_stop(&self, window: &Window) -> Option<Stop> {
        self.order.iter().copied().find(|stop| {
            self.handles
                .get(stop)
                .is_some_and(|handle| handle.is_focused(window))
        })
    }

    /// Whether the keyboard is on something of this page, shown or not.
    fn owns_keyboard(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
            || self
                .handles
                .values()
                .any(|handle| handle.is_focused(window))
    }

    /// Gives the keyboard to a stop and brings it into view.
    fn focus_stop(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.handle(stop, cx);
        handle.focus(window, cx);
        // The keyboard is somewhere of its own again.
        self.layout.take_landing();
        self.reveal = Some(stop);
        cx.notify();
    }

    /// Where the keyboard goes when it comes to the page: to the action it
    /// was on last, else to the way back. Never to a switch (see
    /// `settle_keyboard`): a stray Enter then leaves the page or asks a
    /// question, and switches nothing.
    fn home(&self) -> Option<Stop> {
        let last = self.last_stop.filter(|stop| self.order.contains(stop));
        last.or_else(|| self.order.first().copied())
    }

    /// Tab and Shift+Tab: to the next stop or the one before, round the
    /// ends.
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        // After a jump to a section Tab goes on from there: to the first
        // stop in it, or back to the last one before it.
        if let Some(block) = self.layout.take_landing() {
            let place = |stop: &Stop| self.place.get(stop).copied();
            let stop = page_layout::landing_stop(&self.order, place, block, forward);
            if let Some(stop) = stop {
                self.focus_stop(stop, window, cx);
                return;
            }
        }
        let count = self.order.len();
        let at = self
            .focused_stop(window)
            .and_then(|stop| self.order.iter().position(|other| *other == stop));
        let stop = match at {
            Some(at) if forward => self.order[(at + 1) % count],
            Some(at) => self.order[(at + count - 1) % count],
            None => match self.home() {
                Some(home) => home,
                None => return,
            },
        };
        self.focus_stop(stop, window, cx);
    }

    /// Scrolls the page down by this much, or up if it is negative.
    fn scroll_by(&mut self, down: f32, cx: &mut Context<Self>) {
        let offset = self.scroll.offset();
        // Further down the offset is more negative. The element keeps it
        // within what there is to scroll when it lays the frame out.
        self.scroll.set_offset(point(offset.x, offset.y - px(down)));
        cx.notify();
    }

    /// What Page Up and Page Down scroll by: what the window shows of the
    /// page, less two rows that stay in view to read on from.
    fn page_step(&self, window: &Window) -> f32 {
        let room = f32::from(self.scroll.bounds().size.height);
        let row = ROW_HEIGHT * theme::scale(window);
        (room - 2. * row).max(row)
    }

    /// Asks in place whether to disconnect every client. The keyboard goes
    /// to the answer that changes nothing.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.clients.is_empty() {
            return;
        }
        let from = self.focused_stop(window);
        self.asked = Some(Asked { from });
        self.focus_stop(Stop::No, window, cx);
    }

    /// Gives the keyboard back to where the question was asked from.
    fn back_to(&mut self, from: Option<Stop>, window: &mut Window, cx: &mut Context<Self>) {
        match from {
            Some(stop) => self.focus_stop(stop, window, cx),
            None => self.focus_handle.focus(window, cx),
        }
    }

    /// An answer to the question. It counts only while the question is
    /// open: the button may be older than that.
    fn answer(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = self.asked.take() else {
            return;
        };
        if yes && !self.state.clients.is_empty() {
            cx.emit(AiPageEvent::DisconnectRequested);
        }
        // The clients are listed until the owner says they are gone.
        self.back_to(asked.from, window, cx);
    }

    /// Escape: takes back the question if one is open, else leaves the
    /// page.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(asked) = self.asked.take() {
            self.back_to(asked.from, window, cx);
            cx.notify();
            return;
        }
        cx.emit(AiPageEvent::Closed);
    }

    /// A switch or an action was used, by a click or by a key.
    fn pressed(&mut self, stop: Stop, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        // The keyboard is where the hand is, unless the owner takes it from
        // here anyway.
        if !act.hands_over() {
            self.focus_stop(stop, window, cx);
        }
        self.act(act, window, cx);
    }

    /// Does what was asked for. A switch changes nothing here: the owner is
    /// told what the user wants, and answers with a new state.
    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Close => cx.emit(AiPageEvent::Closed),
            Act::ToggleAccess => {
                if self.switchable() {
                    cx.emit(AiPageEvent::AccessToggled(!self.state.enabled));
                }
            }
            Act::ToggleLevel(level) => {
                if self.switchable() {
                    let on = self.state.levels.allows(level);
                    cx.emit(AiPageEvent::LevelToggled(level, !on));
                }
            }
            Act::AllLevelsOn => {
                // Those that are off, as the page shows them now. Nothing to
                // do is no event.
                let levels = self.levels_off();
                if self.switchable() && !levels.is_empty() {
                    cx.emit(AiPageEvent::LevelsOn(levels));
                }
            }
            Act::AllLevelsOff => {
                if self.switchable() {
                    cx.emit(AiPageEvent::LevelsOff);
                }
            }
            Act::CopyCommand => {
                if self.state.command.is_some() {
                    cx.emit(AiPageEvent::CommandCopied);
                }
            }
            Act::AskDisconnect => self.ask(window, cx),
            Act::Answer { yes } => self.answer(yes, window, cx),
            // Which page stands in the place of the panes is the owner's
            // to say.
            Act::OpenLog => cx.emit(AiPageEvent::LogRequested),
            Act::OpenHooks => cx.emit(AiPageEvent::HooksRequested),
            // A no is never held back, whatever the page knows.
            Act::AutoAllOff => cx.emit(AiPageEvent::AutoModeAllOff),
            // The window decides: off at once, on only after its bar.
            Act::ToggleOpen => cx.emit(AiPageEvent::OpenToggled),
            // The page's own: nothing a gate hears of.
            Act::ToggleDetails => {
                self.details = !self.details;
                cx.notify();
            }
            Act::OpenVault => cx.emit(AiPageEvent::VaultRequested),
            // Only while the vault is missing: the action is not shown
            // otherwise, and a click from an old frame changes nothing.
            Act::VaultGone => {
                if self.state.seals == Some(SealState::Gone) {
                    cx.emit(AiPageEvent::VaultGoneConfirmed);
                }
            }
            // Only while the seals do not read; the page "Vault" asks for
            // the way in once more, and nothing is made before that.
            Act::SealsAnew => {
                if self.state.seals == Some(SealState::Unreadable) {
                    cx.emit(AiPageEvent::SealsAnewRequested);
                }
            }
            // Only what the page showed, and only on a page that can be
            // used in this run; the gate seals each only if it still says
            // exactly that.
            Act::SealNoted => {
                if self.switchable() && !self.shown_noted.is_empty() {
                    cx.emit(AiPageEvent::NotedSealed(self.shown_noted.clone()));
                }
            }
            Act::RemoveRule(row) => {
                if let Some(id) = self.shown_rules.get(row).cloned() {
                    cx.emit(AiPageEvent::RuleRemoved(id));
                }
            }
            // Only while the pane is still listed; the owner decides.
            Act::Pane(pane, PaneControl::Set(row)) => {
                if self.panes.iter().any(|row| row.pane == pane) {
                    self.toggle_pane_set(pane, row, cx);
                }
            }
            Act::Set(..) | Act::RemoveSetRule(..) | Act::AddSet | Act::ImportSet => {
                self.act_on_sets(act, cx);
            }
            Act::AddClient
            | Act::NewClientLevel(_)
            | Act::Client(..)
            | Act::CopyMadeCommand
            | Act::ShowKey
            | Act::HideKey
            | Act::ClientsChecked => self.act_on_clients(act, cx),
            Act::Pane(pane, control) => {
                if self.switchable() && self.panes.iter().any(|row| row.pane == pane) {
                    cx.emit(match control {
                        PaneControl::Isolated => AiPageEvent::PaneIsolationToggled(pane),
                        PaneControl::Simple => AiPageEvent::PaneSimpleToggled(pane),
                        PaneControl::TakePermissions => AiPageEvent::PanePermissionsTaken(pane),
                        PaneControl::Level(level) => AiPageEvent::PaneLevelChosen(pane, level),
                        // Above.
                        PaneControl::Set(_) => return,
                    });
                }
            }
            Act::ToggleDeveloper(switch) => {
                if self.switchable() {
                    let mode = self.state.developer;
                    let shown = match switch {
                        DeveloperSwitch::Mode => mode.on,
                        DeveloperSwitch::Ssh => mode.ssh,
                        DeveloperSwitch::OffAtStart => mode.off_at_start,
                    };
                    cx.emit(AiPageEvent::DeveloperChanged(switch, !shown));
                }
            }
            Act::LiftLimit(row) => self.lift_limit(row, cx),
            // Only the entry the user saw in that row, and only on a page
            // that can be used in this run.
            Act::Seal(row, confirm) => {
                if let (true, Some(entry)) = (self.switchable(), self.shown_seals.get(row).cloned())
                {
                    cx.emit(if confirm {
                        AiPageEvent::SealConfirmed(Box::new(entry))
                    } else {
                        AiPageEvent::SealDiscarded(Box::new(entry))
                    });
                }
            }
        }
        cx.notify();
    }

    fn close(&mut self, _: &Close, window: &mut Window, cx: &mut Context<Self>) {
        self.escape(window, cx);
    }

    /// Escape in one of the fields: out of the field, not off the page.
    fn field_cancelled(
        &mut self,
        _: &text_field::Cancel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if let Some(home) = self.home() {
            self.focus_stop(home, window, cx);
        }
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step(true, window, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step(false, window, cx);
    }

    fn scroll_up(&mut self, _: &ScrollUp, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(-SCROLL_STEP * theme::scale(window), cx);
    }

    fn scroll_down(&mut self, _: &ScrollDown, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(SCROLL_STEP * theme::scale(window), cx);
    }

    fn page_up(&mut self, _: &PageUp, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(-self.page_step(window), cx);
    }

    fn page_down(&mut self, _: &PageDown, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(self.page_step(window), cx);
    }

    fn scroll_to_top(&mut self, _: &ScrollToTop, _window: &mut Window, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn scroll_to_bottom(
        &mut self,
        _: &ScrollToBottom,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    /// A question whose answers lost the keyboard is taken back: the user
    /// has moved on.
    fn settle_question(&mut self, window: &Window) {
        if self.asked.is_none() {
            return;
        }
        let on_answer = [Stop::Yes, Stop::No].iter().any(|stop| {
            self.handles
                .get(stop)
                .is_some_and(|handle| handle.is_focused(window))
        });
        if !on_answer {
            self.asked = None;
        }
    }

    /// Runs when the frame is built and its stops are known: brings a stop
    /// into view, and sees to it that the keyboard is on a stop that is
    /// shown if it is on this page at all.
    fn settle_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(stop) = self.reveal.take() {
            self.bring_into_view(stop);
        }
        let focused = self.focused_stop(window);
        // Not where the page is left from (the way back, the way to the
        // log), and not an answer that will be gone: the keyboard does not
        // come back to those. And not a switch: the keyboard never arrives
        // on one without the user putting it there.
        let lasting = focused.filter(|stop| {
            !matches!(
                stop,
                Stop::Back
                    | Stop::OpenLog
                    | Stop::OpenHooks
                    | Stop::OpenVault
                    | Stop::OpenVaultForLevels
                    | Stop::VaultGone
                    | Stop::SealsAnew
                    | Stop::SealNoted
                    | Stop::Yes
                    | Stop::No
                    | Stop::Access
                    | Stop::AllLevelsOn
                    | Stop::AllLevelsOff
                    | Stop::Level(_)
                    | Stop::Rule(_)
                    | Stop::Pane(..)
                    | Stop::AutoAllOff
                    | Stop::Developer(_)
                    | Stop::Seal(..)
                    | Stop::Limit(_)
                    | Stop::Set(..)
                    | Stop::SetRule(..)
                    | Stop::SetName
                    | Stop::SetAdd
                    | Stop::SetPath
                    | Stop::SetImport
                    | Stop::ClientName
                    | Stop::NewClientLevel(_)
                    | Stop::ClientAdd
                    | Stop::Client(..)
                    | Stop::CopyMadeCommand
                    | Stop::ShowKey
                    | Stop::HideKey
                    | Stop::ClientsChecked
            )
        });
        if let Some(stop) = lasting {
            self.last_stop = Some(stop);
        }
        // The page moves the keyboard only while it has it, and only when
        // it is on the page itself or on something that is gone.
        if !self.owns_keyboard(window) || focused.is_some() {
            return;
        }
        // The user went to a section: Tab leads on from there.
        if self.layout.has_landing() && self.focus_handle.is_focused(window) {
            return;
        }
        let Some(home) = self.home() else {
            return;
        };
        let handle = self.handle(home, cx);
        // Not now: the frame is half built with the keyboard where it was.
        // Moving it afterwards draws one more frame with it in its place.
        window.defer(cx, move |window, cx| handle.focus(window, cx));
    }

    /// Scrolls the page as little as it takes to show the block a stop is
    /// in. The scroll handle does that while the frame is laid out.
    fn bring_into_view(&self, stop: Stop) {
        match self.place.get(&stop) {
            // The first block says what is true right now, and the first
            // switch is in the one after it: with either the page is at its
            // very top.
            Some(0 | 1) => self.scroll.set_offset(point(px(0.), px(0.))),
            Some(block) => self.scroll.scroll_to_item(*block),
            None => {}
        }
    }

    /// Adds a block to the page. The stops built since the last block are
    /// in this one.
    fn push(&mut self, blocks: &mut Vec<AnyElement>, block: impl IntoElement) {
        let index = blocks.len();
        for stop in &self.order[self.placed..] {
            self.place.insert(*stop, index);
        }
        self.placed = self.order.len();
        blocks.push(block.into_any_element());
    }

    /// An action. It takes the keyboard and its place in the order of Tab.
    fn button(&mut self, button: Button, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let Button {
            stop,
            act,
            selector,
            label,
            tone,
        } = button;
        let handle = self.stop_handle(stop, cx);
        let focused = handle.is_focused(window);
        let action: Stateful<Div> = div()
            .id(selector)
            .debug_selector(move || selector.into())
            .track_focus(&handle)
            .key_context(CONTROL_CONTEXT)
            .on_action(cx.listener(move |this, _: &Press, window, cx| {
                this.pressed(stop, act, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The page says where the keyboard goes, and what lies
                    // under the button does not hear of the click.
                    window.prevent_default();
                    cx.stop_propagation();
                    // The second click of a double click is no second wish.
                    if event.click_count <= 1 {
                        this.pressed(stop, act, window, cx);
                    }
                }),
            );
        let action = match tone {
            Tone::Main => own_look(action, TEXT, rgb(LINE).into(), focused),
            Tone::Quiet => own_look(action, TEXT_MUTED, transparent_black(), focused),
            // The look all pages share. Whatever has a frame that is seen
            // starts with the frame at the edge of the text, so it stands in
            // a `block`; a quiet label starts there itself.
            Tone::Framed => {
                page::button_look(action, page::Tone::Plain, focused).px(m(PAD - OUTLINE))
            }
        };
        action
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(label)
    }

    /// A switch with what it switches. While clients cannot connect in this
    /// run it is shown, but it is no stop and hears no click: there is
    /// nothing to switch.
    fn switch(&mut self, switch: Switch, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let Switch {
            stop,
            act,
            selector,
            label,
            on,
        } = switch;
        let available = self.switchable();
        let row = div()
            .id(selector)
            .debug_selector(move || selector.into())
            .max_w_full()
            .min_h(m(ROW_HEIGHT))
            .py(m(ROW_INSET - OUTLINE))
            .px(m(PAD - OUTLINE))
            .flex()
            .items_center()
            .gap(m(PAD))
            .border_1()
            .rounded(m(RADIUS))
            .child(switch_mark(on, available, selector))
            .child(div().min_w_0().child(label));
        if !available {
            return row
                .border_color(transparent_black())
                .text_color(rgb(TEXT_FAINT));
        }
        let handle = self.stop_handle(stop, cx);
        row.track_focus(&handle)
            .key_context(CONTROL_CONTEXT)
            .border_color(outline(handle.is_focused(window)))
            .text_color(rgb(if on { TEXT } else { TEXT_MUTED }))
            .cursor_pointer()
            .hover(|style| style.text_color(rgb(TEXT)))
            .on_action(cx.listener(move |this, _: &Press, window, cx| {
                this.pressed(stop, act, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    // The second click of a double click is no second wish:
                    // it would switch back what the first one switched.
                    if event.click_count <= 1 {
                        this.pressed(stop, act, window, cx);
                    }
                }),
            )
    }

    /// The question in place: what is asked, the answer that does it and
    /// the answer that changes nothing.
    fn question(&mut self, text: String, window: &Window, cx: &mut Context<Self>) -> Div {
        let yes = self.button(
            Button {
                stop: Stop::Yes,
                act: Act::Answer { yes: true },
                selector: "ai-disconnect-yes",
                label: t!("ai.disconnect").into_owned(),
                tone: Tone::Quiet,
            },
            window,
            cx,
        );
        let no = self.button(
            Button {
                stop: Stop::No,
                act: Act::Answer { yes: false },
                selector: "ai-disconnect-no",
                label: t!("ai.keep").into_owned(),
                tone: Tone::Main,
            },
            window,
            cx,
        );
        div()
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD_SMALL))
            .child(
                div()
                    .debug_selector(|| "ai-disconnect-question".into())
                    .pr(m(PAD_SMALL))
                    .text_color(rgb(TEXT))
                    .child(text),
            )
            .child(yes)
            .child(no)
    }

    /// The name of a section, and its place in the list of the sections.
    fn section(&mut self, blocks: &mut Vec<AnyElement>, title: String) {
        self.section_marked(blocks, title, None);
    }

    /// The same for a section of which the page holds how it stands: its
    /// mark is in the head and in the list of the sections
    /// (`crate::page_parts`). The switch under the head says the same in
    /// words; the mark adds to it and replaces nothing.
    fn section_marked(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        title: String,
        status: Option<crate::page_parts::Status>,
    ) {
        self.layout
            .section_marked(title.clone(), blocks.len(), status);
        let stands = status.map(|status| (status, String::new()));
        let head = crate::page_parts::section_head(title, stands);
        self.push(blocks, block().child(head));
    }

    /// What holds in a section right now, the first thing under its name.
    fn standing(&mut self, blocks: &mut Vec<AnyElement>, text: String, selector: &'static str) {
        let standing = prose(text)
            .text_color(rgb(TEXT))
            .debug_selector(move || selector.into());
        self.push(blocks, block().mt(m(LINE_GAP)).child(standing));
    }

    /// The band every page has: its name, and at its right end the way back
    /// to the panes. It is no block of the part that scrolls.
    fn band(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let back = self.button(
            Button {
                stop: Stop::Back,
                act: Act::Close,
                selector: "ai-back",
                label: t!("ai.back").into_owned(),
                tone: Tone::Framed,
            },
            window,
            cx,
        );
        // Always in view: nothing is scrolled for it.
        self.placed = self.order.len();
        page::band()
            .debug_selector(|| "ai-band".into())
            .child(page::band_title(t!("ai.title").into_owned()))
            .child(back)
    }

    /// The truth of the moment in one sentence, the one loud thing on the
    /// page; under it why clients cannot connect, if they cannot, and the
    /// moment the durations on the page count up to.
    fn summary_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let sentence = div()
            .debug_selector(|| "ai-summary".into())
            .font_family(PROSE_FONT)
            .text_size(m(PROSE_HEADING))
            .line_height(m(ROW_HEIGHT))
            .text_color(rgb(TEXT))
            .child(summary_text(&self.state));
        // The reason comes from the program, in Mimir's words and the
        // language of the interface (`access::socket_problem_text`).
        let reason = self.state.unavailable.clone().map(|reason| {
            prose(reason)
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-unavailable".into())
        });
        // The test interface is another way in. The sentence above is about
        // this access only, so the other one is named right here as well.
        let test = self.state.test_interface.then(|| {
            prose(t!("ai.summary_test").into_owned()).debug_selector(|| "ai-summary-test".into())
        });
        let as_of = self.now.map(|now| {
            let day = utc_day(now);
            let time = utc_time(now);
            div()
                .debug_selector(|| "ai-as-of".into())
                .text_size(m(TEXT_SMALL))
                .child(t!("ai.as_of", day = day, time = time).into_owned())
        });
        // The first section is the access itself: on where a client can
        // connect right now, off otherwise, as the switch under it shows.
        let access = crate::page_parts::Status::of(self.admits());
        let title = t!("ai.access").into_owned();
        self.layout
            .section_marked(title.clone(), blocks.len(), Some(access));
        // It has the head every section has, in the same block as the
        // sentence, so that no block and no stop of Tab changes its place.
        // The sentence under it stays the one loud thing on the page.
        let stands = crate::page_parts::head_standing(access);
        let head = crate::page_parts::section_head(title, Some(stands))
            .mt(m(crate::page_parts::FIRST_SECTION_GAP))
            .debug_selector(|| "ai-access-head".into());
        let summary = block()
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(head)
            .child(sentence)
            .children(reason)
            .children(test)
            .children(as_of);
        self.push(blocks, summary);
    }

    /// The main switch, and under it what a client is and what switching
    /// does.
    fn access_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let on = self.admits();
        let switch = self.switch(
            Switch {
                stop: Stop::Access,
                act: Act::ToggleAccess,
                selector: "ai-access",
                label: t!("ai.access").into_owned(),
                on,
            },
            window,
            cx,
        );
        let help = prose(t!("ai.access_help").into_owned())
            .pl(m(HANG))
            .pr(m(PAD));
        // The switch reaches to the edge of the column, so that its outline
        // stands clear of its mark and the mark stands at the text's edge.
        let access = bare_block()
            .mt(m(2. * PAD))
            .flex()
            .flex_col()
            .child(div().flex().child(switch))
            .child(help)
            // What holds everything below it back, before anything else.
            .children(self.state.presets.as_ref().and_then(held_back).map(|held| {
                prose(held)
                    .debug_selector(|| "ai-held-back".into())
                    .text_color(rgb(TEXT))
                    .pl(m(HANG))
                    .pr(m(PAD))
                    .pt(m(PAD_SMALL))
            }))
            // Where the owner says nothing of presets the line would lead
            // to nothing.
            .children(self.state.presets.is_some().then(|| {
                prose(t!("preset.on_ai_page").into_owned())
                    .debug_selector(|| "ai-presets".into())
                    .pl(m(HANG))
                    .pr(m(PAD))
                    .pt(m(PAD_SMALL))
            }));
        self.push(blocks, access);
    }

    /// The four levels: each a switch, the tools it covers by their names,
    /// and what switching it on means.
    fn level_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.section(blocks, t!("ai.levels_title").into_owned());
        let named = |on: bool| -> Vec<String> {
            Level::ALL
                .into_iter()
                .filter(|level| self.state.levels.allows(*level) == on)
                .map(level_name)
                .collect()
        };
        let standing = page_layout::standing(&named(true), &named(false));
        self.standing(blocks, standing, "ai-levels-standing");
        if let Some(wait) = self.state.levels_wait {
            self.levels_wait_blocks(blocks, wait, window, cx);
        }
        let intro = prose(t!("ai.levels_intro").into_owned());
        self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(intro));
        self.all_levels_block(blocks, window, cx);

        for level in Level::ALL {
            let on = self.state.levels.allows(level);
            let number = level.number();
            let name = level_name(level);
            let label = t!("ai.level_label", number = number, name = name).into_owned();
            let selector = level_selector(level);
            let switch = self.switch(
                Switch {
                    stop: Stop::Level(level),
                    act: Act::ToggleLevel(level),
                    selector,
                    label: label.clone(),
                    on,
                },
                window,
                cx,
            );
            let lines = level_tools(level);
            let tools = page_layout::entries()
                .debug_selector(move || format!("{selector}-tools"))
                .children(
                    lines
                        .iter()
                        .enumerate()
                        .map(|(index, tool)| tool_row(selector, index, tool, &label)),
                );
            // What the level covers and means hangs under its name.
            let detail = div()
                .pl(m(HANG))
                .pr(m(PAD))
                .flex()
                .flex_col()
                .gap(m(ENTRY_GAP))
                // What it means is read before the list of its tools: it is
                // what the switch is decided by.
                .child(prose(level_meaning(level)))
                .child(tools);
            let level_block = bare_block()
                .mt(m(SECTION_GAP))
                .flex()
                .flex_col()
                .child(div().flex().child(switch))
                .child(detail);
            self.push(blocks, level_block);
        }
    }

    /// Everything below the one switch: who gets in, what each level covers,
    /// rules, panes, sets, seals, the developer mode, how to connect, hooks
    /// and the log. As it stood before there was a fold.
    fn detail_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.access_block(blocks, window, cx);
        // Who gets in stands right under the switch that lets anybody in.
        // Only where clients can connect: the list is the gate's.
        if self.state.unavailable.is_none() {
            self.key_blocks(blocks, window, cx);
        }
        self.level_blocks(blocks, window, cx);
        self.rule_blocks(blocks);
        self.pane_blocks(blocks, window, cx);
        self.permission_blocks(blocks, window, cx);
        self.set_blocks(blocks, window, cx);
        // Only where clients can connect: the seals are what the gate
        // of this run reads.
        if self.state.unavailable.is_none() {
            self.seal_blocks(blocks, window, cx);
            self.limit_blocks(blocks, window, cx);
            self.taken_over_blocks(blocks);
        }
        self.danger_blocks(blocks);
        self.developer_blocks(blocks, window, cx);
        self.connect_blocks(blocks, window, cx);
        self.client_blocks(blocks, window, cx);
        self.hooks_blocks(blocks, window, cx);
        self.log_blocks(blocks, window, cx);
        self.test_block(blocks);
    }

    /// The one switch, "AI may work" (`docs/SPEC.md`, "Zwei Arten von Panes:
    /// offen und geschlossen"), what it means, and the fold of everything
    /// else. The switch only asks the window: off holds at once, on comes
    /// after the bar that names what opens. Not while clients cannot connect
    /// in this run: there is no gate that could switch anything. The fold is
    /// always there.
    fn open_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let on = self.state.open;
        let says = if on {
            t!("ai.open_on")
        } else {
            t!("ai.open_off")
        };
        let head = prose(says.into_owned())
            .debug_selector(|| "ai-open-says".into())
            .text_color(rgb(TEXT));
        self.push(blocks, block().mt(m(2. * PAD)).child(head));
        // Why a yes would come to nothing, before anybody gives one.
        let waits = self.state.seals.is_some_and(SealState::waits_for_vault);
        if !on && waits {
            let why = prose(t!("ai.open_needs_vault").into_owned())
                .debug_selector(|| "ai-open-waits".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(why));
        }
        let mut actions = Vec::new();
        if self.switchable() {
            let label = if on {
                t!("ai.open_switch_off")
            } else {
                t!("ai.open_switch_on")
            };
            let switch = Button {
                stop: Stop::Open,
                act: Act::ToggleOpen,
                selector: "ai-open",
                label: label.into_owned(),
                tone: Tone::Framed,
            };
            actions.push(self.button(switch, window, cx));
        }
        let fold = if self.details {
            t!("ai.details_hide")
        } else {
            t!("ai.details_show")
        };
        let fold = Button {
            stop: Stop::Details,
            act: Act::ToggleDetails,
            selector: "ai-details",
            label: fold.into_owned(),
            tone: Tone::Framed,
        };
        actions.push(self.button(fold, window, cx));
        // Room on every side: side by side where there is room, one under
        // the other where not.
        let row = block()
            .my(m(PAD))
            .flex()
            .flex_wrap()
            .gap(m(PAD))
            .children(actions);
        self.push(blocks, row);
        let help = prose(t!("ai.open_help").into_owned()).debug_selector(|| "ai-open-help".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(help));
    }

    /// The two actions for all levels at once (`docs/SPEC.md`, "Alle Stufen
    /// mit einem Ja"). "On" only while a level is off; "off" always, for a no
    /// can always be reached and another window may have on what is off here.
    /// Neither while clients cannot connect in this run: there is no gate that
    /// could switch anything.
    fn all_levels_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.switchable() {
            return;
        }
        let on = Button {
            stop: Stop::AllLevelsOn,
            act: Act::AllLevelsOn,
            selector: "ai-levels-all-on",
            label: t!("ai.levels_all_on").into_owned(),
            tone: Tone::Framed,
        };
        let off = Button {
            stop: Stop::AllLevelsOff,
            act: Act::AllLevelsOff,
            selector: "ai-levels-all-off",
            label: t!("ai.levels_all_off").into_owned(),
            tone: Tone::Framed,
        };
        let on = (!self.levels_off().is_empty()).then_some(on);
        let mut actions = Vec::new();
        for button in on.into_iter().chain([off]) {
            actions.push(self.button(button, window, cx));
        }
        // Side by side where there is room, one under the other where not.
        let row = block()
            .mt(m(PARAGRAPH_GAP))
            .flex()
            .flex_wrap()
            .gap(m(PAD))
            .children(actions);
        self.push(blocks, row);
        let help = prose(t!("ai.levels_all_help").into_owned());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(help));
    }

    /// That some levels cannot be switched on right now, why, and the way to
    /// the page "Vault" where that is what helps.
    fn levels_wait_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        wait: LevelsWait,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let said = crate::void_texts::levels_wait(wait);
        self.standing(blocks, said, "ai-levels-wait");
        if wait.why != VoidReason::VaultLocked {
            return;
        }
        let open = self.button(
            Button {
                stop: Stop::OpenVaultForLevels,
                act: Act::OpenVault,
                selector: "ai-levels-vault",
                label: t!("ai.seals_open_vault").into_owned(),
                tone: Tone::Framed,
            },
            window,
            cx,
        );
        self.push(blocks, block().mt(m(PARAGRAPH_GAP)).flex().child(open));
    }

    /// What no switch changes, and how many panes are isolated right now.
    fn rule_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        self.section(blocks, t!("ai.rules").into_owned());
        // The count is a fact of the moment: it is as bright as text that
        // is read.
        let isolated = prose(isolated_text(self.state.isolated))
            .text_color(rgb(TEXT))
            .debug_selector(|| "ai-isolated".into());
        let isolation = div()
            .flex()
            .flex_col()
            .child(prose(t!("ai.rule_isolation").into_owned()))
            .child(prose(t!("ai.rule_isolation_beside").into_owned()))
            // Every pane from which these ways are open, with why.
            .children(self.runtimes.iter().flat_map(|runtimes| {
                let lines = std::iter::once(runtimes.holds()).chain(runtimes.without_box());
                lines.map(|line| prose(line).debug_selector(|| "ai-runtime".into()))
            }))
            .child(isolated);
        // What this machine adds to that, by the word of its kernel.
        let [memory, made_keys] = between_programs_text(self.state.between_programs);
        let machine = div()
            .flex()
            .flex_col()
            .child(prose(memory).debug_selector(|| "ai-machine-memory".into()))
            .child(prose(made_keys).debug_selector(|| "ai-machine-keys".into()));
        let rules = block()
            .flex()
            .flex_col()
            .gap(m(PAD))
            .child(prose(t!("ai.rule_checked").into_owned()))
            .child(isolation)
            .child(machine)
            .child(prose(t!("ai.rule_marked_data").into_owned()))
            .child(prose(t!("ai.rule_yours").into_owned()));
        self.push(blocks, rules);
    }

    /// Every open pane with what an AI may do in it now, and the switches
    /// for it (`docs/SPEC.md`, "Was die KI in jedem Pane darf"). A pane
    /// no AI reaches says why. Nothing where the owner named no pane.
    fn pane_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.panes.is_empty() {
            return;
        }
        self.section(blocks, t!("ai.panes_title").into_owned());
        let what = explained("ai-panes-more", &t!("ai.panes_what"), &self.layout, cx);
        self.push(blocks, block().child(what));
        for row in self.panes.clone() {
            let pane = row.pane;
            // The number is Mimir's own word; the name and the host are
            // data and step back behind it.
            let title = div()
                .flex()
                .flex_wrap()
                .gap_x(m(PAD))
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(TEXT))
                        .child(t!("ai.pane_number", pane = pane).into_owned()),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_color(rgb(TEXT))
                        .child(as_data(&row.name)),
                )
                .child(div().min_w_0().child(as_data(&row.host)));
            let now = prose(row.words())
                .debug_selector(move || format!("ai-pane-{pane}-now"))
                .text_color(rgb(TEXT));
            // Built before the switches: Tab goes in the order of reading.
            let levels = (row.reach == PaneReach::Reached)
                .then(|| self.pane_level_choice(pane, row.highest, window, cx));
            let mut controls = Vec::new();
            // At a server nothing that could be switched would change
            // anything: no AI reaches it.
            if row.reach != PaneReach::Server {
                let isolated = self.switch(
                    Switch {
                        stop: Stop::Pane(pane, PaneControl::Isolated),
                        act: Act::Pane(pane, PaneControl::Isolated),
                        selector: "ai-pane-isolated",
                        label: t!("ai.pane_isolate").into_owned(),
                        on: row.reach == PaneReach::Isolated,
                    },
                    window,
                    cx,
                );
                controls.push(pane_control(pane, "isolated").child(isolated));
            }
            // Below level 4 no command runs there: the switch would do
            // nothing.
            if row.reach == PaneReach::Reached && row.highest == Level::Run {
                let simple = self.switch(
                    Switch {
                        stop: Stop::Pane(pane, PaneControl::Simple),
                        act: Act::Pane(pane, PaneControl::Simple),
                        selector: "ai-pane-simple",
                        label: t!("ai.pane_simple_switch").into_owned(),
                        on: row.simple,
                    },
                    window,
                    cx,
                );
                controls.push(pane_control(pane, "simple").child(simple));
            }
            let sets = (row.reach == PaneReach::Reached && row.highest == Level::Run)
                .then(|| self.pane_set_switches(&row, window, cx))
                .flatten();
            let given = row.permission_words().map(|words| {
                let take = self.button(
                    Button {
                        stop: Stop::Pane(pane, PaneControl::TakePermissions),
                        act: Act::Pane(pane, PaneControl::TakePermissions),
                        selector: "ai-pane-permissions-take",
                        label: t!("ai.pane_permissions_take").into_owned(),
                        tone: Tone::Quiet,
                    },
                    window,
                    cx,
                );
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .justify_between()
                    .gap_x(m(PAD))
                    .child(
                        prose(words)
                            .debug_selector(move || format!("ai-pane-{pane}-permissions"))
                            .min_w_0(),
                    )
                    .child(pane_control(pane, "take").child(take))
            });
            let listed = block()
                .mt(m(ENTRY_GAP))
                .debug_selector(move || format!("ai-pane-{pane}"))
                .flex()
                .flex_col()
                .gap(m(LINE_GAP))
                .child(title)
                .child(now)
                .children(levels)
                .children(given)
                // The marks of the switches stand at the edge of the text.
                .child(
                    div()
                        .ml(m(-PAD))
                        .flex()
                        .flex_wrap()
                        .gap_x(m(PAD))
                        .children(controls),
                )
                .children(sets);
            self.push(blocks, listed);
        }
        self.auto_blocks(blocks, window, cx);
    }

    /// The four levels a pane can have as its highest, the one it has with a
    /// filled mark before it: told by its shape, not by a colour. Level 4 is
    /// "as the switches above say".
    fn pane_level_choice(
        &mut self,
        pane: u64,
        highest: Level,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut choices = Vec::new();
        for level in Level::ALL {
            let (selector, control) = match level {
                Level::Read => ("ai-pane-level-read", "level-1"),
                Level::Navigate => ("ai-pane-level-navigate", "level-2"),
                Level::Write => ("ai-pane-level-write", "level-3"),
                Level::Run => ("ai-pane-level-run", "level-4"),
            };
            let words = match level {
                Level::Run => t!("ai.pane_level_all").into_owned(),
                level => format!("{} {}", level.number(), level_name(level)),
            };
            let mark = if level == highest {
                '\u{25cf}'
            } else {
                '\u{25cb}'
            };
            let choice = self.button(
                Button {
                    stop: Stop::Pane(pane, PaneControl::Level(level)),
                    act: Act::Pane(pane, PaneControl::Level(level)),
                    selector,
                    label: format!("{mark} {words}"),
                    tone: if level == highest {
                        Tone::Main
                    } else {
                        Tone::Quiet
                    },
                },
                window,
                cx,
            );
            choices.push(pane_control(pane, control).child(choice));
        }
        div()
            .debug_selector(move || format!("ai-pane-{pane}-levels"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(m(PAD_SMALL))
            .child(
                div()
                    .pr(m(PAD_SMALL))
                    .child(t!("ai.pane_level_title").into_owned()),
            )
            .children(choices)
    }

    /// The dangerous patterns: the fixed ones, which only grow, and the
    /// user's own, with where they are kept.
    fn danger_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        self.section(blocks, t!("ai.dangers_title").into_owned());
        self.push(
            blocks,
            block().child(prose(t!("ai.dangers_what").into_owned())),
        );
        let names: Vec<String> = [Danger::Remove, Danger::Remote]
            .iter()
            .cloned()
            .chain(Pattern::ALL.iter().map(|pattern| Danger::Pattern(*pattern)))
            .map(|danger| danger_name(&danger))
            .collect();
        let fixed = prose(names.join("; ")).debug_selector(|| "ai-dangers".into());
        self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(fixed));
        let own = if self.state.own_patterns.is_empty() {
            prose(t!("ai.dangers_own_none").into_owned())
        } else {
            let words: Vec<String> = self
                .state
                .own_patterns
                .iter()
                .map(|own| as_data(&own.words.join(" ")))
                .collect();
            prose(t!("ai.dangers_own", words = words.join(", ")).into_owned())
        };
        self.push(
            blocks,
            block()
                .mt(m(PARAGRAPH_GAP))
                .child(own.debug_selector(|| "ai-dangers-own".into())),
        );
        if let Some(place) = &self.state.patterns_place {
            let place = t!(
                "ai.dangers_place",
                place = as_data(&place.to_string_lossy())
            )
            .into_owned();
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(prose(place)));
        }
        self.push(
            blocks,
            block()
                .mt(m(PARAGRAPH_GAP))
                .child(prose(t!("ai.dangers_net").into_owned())),
        );
    }

    /// The developer mode: its switch, and while it is on the switches for
    /// whole kinds of actions, the first of them SSH.
    fn developer_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // To be looked at while it is on, as the switch under the head was
        // left: with it whole kinds of actions pass with one switch each.
        let stands = if self.state.developer.on {
            crate::page_parts::Status::Risky
        } else {
            crate::page_parts::Status::Off
        };
        let title = t!("ai.developer_title").into_owned();
        self.section_marked(blocks, title, Some(stands));
        self.push(
            blocks,
            block().child(prose(t!("ai.developer_what").into_owned())),
        );
        // Its first switch says whether it is on.
        let mode = self.state.developer;
        let mut rows = vec![(
            DeveloperSwitch::Mode,
            "ai-developer",
            t!("ai.developer_mode").into_owned(),
            mode.on,
        )];
        // The switches of the mode stand under it while it is on.
        if mode.on {
            rows.push((
                DeveloperSwitch::Ssh,
                "ai-developer-ssh",
                t!("ai.developer_ssh").into_owned(),
                mode.ssh,
            ));
            rows.push((
                DeveloperSwitch::OffAtStart,
                "ai-developer-off-at-start",
                t!("ai.developer_off_at_start").into_owned(),
                mode.off_at_start,
            ));
        }
        for (which, selector, label, on) in rows {
            let switch = self.switch(
                Switch {
                    stop: Stop::Developer(which),
                    act: Act::ToggleDeveloper(which),
                    selector,
                    label,
                    on,
                },
                window,
                cx,
            );
            self.push(blocks, bare_block().mt(m(PAD)).flex().child(switch));
        }
        // Switched on, and not holding: without its seal, or while the
        // vault is locked, it is off whatever the switch shows. The switch
        // stays as the user left it; this says what holds.
        if mode.on && self.state.developer_withheld {
            let note = prose(t!("ai.developer_not_holding").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-developer-not-holding".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(note));
        }
        // While the vault is locked, or its seals cannot be checked for
        // another reason, a switch changes nothing: said, not hidden, and
        // never "locked" of a vault that is open.
        if let Some(seals) = self.state.seals.filter(|seals| seals.waits_for_vault()) {
            let (said, selector) = if seals == SealState::Locked {
                (t!("ai.developer_waits_for_vault"), "ai-developer-waits")
            } else {
                (
                    t!("ai.developer_waits_for_seals"),
                    "ai-developer-waits-seals",
                )
            };
            let note = prose(said.into_owned()).debug_selector(move || selector.into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(note));
        }
        self.push(
            blocks,
            block()
                .mt(m(PARAGRAPH_GAP))
                .child(prose(t!("ai.developer_bounds").into_owned())),
        );
    }

    /// The approval rules: what the user allowed for good, each with the
    /// action that removes it, and where they are kept. Removing takes
    /// effect at the next call.
    fn permission_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.shown_rules = self
            .state
            .rules
            .iter()
            .map(|rule| rule.id.clone())
            .collect();
        self.section(blocks, t!("ai.permissions_title").into_owned());
        if self.state.rules.is_empty() {
            let none = t!("ai.permissions_none").into_owned();
            self.standing(blocks, none, "ai-permissions-none");
        } else {
            let count = self.state.rules.len();
            let some = t!("ai.permissions_count", count = count).into_owned();
            self.standing(blocks, some, "ai-permissions-count");
        }
        self.push(
            blocks,
            block()
                .mt(m(PARAGRAPH_GAP))
                .child(prose(t!("ai.permissions_what").into_owned())),
        );
        let rules = self.state.rules.clone();
        for (row, rule) in rules.iter().enumerate() {
            // A tool is a name from the list of tools; a host is data.
            let words = match &rule.allows {
                Allows::Tool(name) => t!("ai.permission_tool", tool = as_data(name)).into_owned(),
                Allows::Host(host) => t!("ai.permission_host", host = as_data(host)).into_owned(),
                Allows::Command(words) => {
                    t!("ai.permission_command", words = as_data(&words.join(" "))).into_owned()
                }
            };
            let remove = self.button(
                Button {
                    stop: Stop::Rule(row),
                    act: Act::RemoveRule(row),
                    selector: "ai-permission-remove",
                    label: t!("ai.permission_remove").into_owned(),
                    tone: Tone::Quiet,
                },
                window,
                cx,
            );
            let line = block()
                .mt(m(ENTRY_GAP))
                .flex()
                .items_start()
                .justify_between()
                .gap(m(PAD))
                .debug_selector(|| "ai-permission".into())
                .child(div().flex_1().min_w_0().text_color(rgb(TEXT)).child(words))
                .child(remove);
            self.push(blocks, line);
        }
        let place = match &self.state.rules_place {
            Some(place) => t!(
                "ai.permissions_place",
                place = as_data(&place.to_string_lossy())
            )
            .into_owned(),
            None => t!("ai.permissions_unkept").into_owned(),
        };
        self.push(
            blocks,
            block()
                .mt(m(PARAGRAPH_GAP))
                .child(prose(place).debug_selector(|| "ai-permissions-place".into())),
        );
    }

    /// What Mimir took over once without a vault (`docs/SPEC.md`, "Ohne
    /// Tresor"): each entry in words, so that nothing counts that the page
    /// does not name. Nothing where nothing was taken over or all of it was
    /// changed since, and nothing once there is a vault.
    fn taken_over_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        let listed = self.state.taken_over.clone();
        // With a vault its seals say what counts, and what is said here
        // would be wrong (finding E13 of the third review of 24 December
        // 2026).
        if listed.is_empty() || !matches!(self.state.seals, None | Some(SealState::NoVault)) {
            return;
        }
        // The day comes from a file: shown as a day and nothing else.
        let what = match self.state.taken_over_at {
            Some(at) => t!(
                "ai.taken_over_what",
                count = listed.len(),
                day = utc_day(at)
            ),
            None => t!("ai.taken_over_what_undated", count = listed.len()),
        };
        let what = prose(what.into_owned())
            .text_color(rgb(TEXT))
            .debug_selector(|| "ai-taken-over".into());
        self.push(blocks, block().mt(m(PAD)).child(what));
        for entry in &listed {
            let line = prose(taken_over_text(entry))
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-taken-over-row".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(line));
        }
    }

    /// The seals over rights entries (`docs/SPEC.md`, "Siegel über
    /// Einträge, die Rechte geben oder etwas verbergen"): what holds right
    /// now in one sentence, and the way to the vault where it is missing or
    /// locked; with the vault open every entry without a valid seal, in
    /// plain words, what it does not do until the user confirms it, and the
    /// two actions.
    fn seal_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // Not told yet (a page made before its owner said what is true):
        // nothing to say.
        let Some(seals) = self.state.seals else {
            self.shown_seals.clear();
            self.shown_noted.clear();
            return;
        };
        let listed = self.state.unconfirmed.clone();
        self.shown_seals = listed.clone();
        // Only what is in the list below: each of them is shown there.
        let noted: Vec<Unconfirmed> = self
            .state
            .noted
            .iter()
            .filter(|entry| listed.contains(entry))
            .cloned()
            .collect();
        self.shown_noted = noted.clone();
        self.section(blocks, t!("ai.seals_title").into_owned());
        // What holds now, as a fact of the moment: as bright as text that
        // is read.
        let (now, way) = match seals {
            SealState::NoVault => (t!("ai.seals_no_vault"), Some(t!("ai.seals_make_vault"))),
            // One ended here: what gives a right holds for the run.
            SealState::AfterVault => (t!("ai.seals_after_vault"), Some(t!("ai.seals_make_vault"))),
            SealState::Locked => (t!("ai.seals_locked"), Some(t!("ai.seals_open_vault"))),
            // A vault existed and is not found: the user is asked to put
            // it back or say that it is gone (finding H5).
            SealState::Gone => (t!("ai.seals_gone"), Some(t!("ai.seals_to_vault"))),
            SealState::Unreadable => (t!("ai.seals_unreadable"), None),
            SealState::Open {
                rollback_checked: true,
            } => (t!("ai.seals_open"), None),
            SealState::Open {
                rollback_checked: false,
            } => (t!("ai.seals_open_old_vault"), None),
        };
        self.standing(blocks, now.into_owned(), "ai-seals-now");
        let what = explained("ai-seals-more", &t!("ai.seals_what"), &self.layout, cx);
        self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(what));
        let withheld = self.state.withheld_panes.len();
        if withheld > 0 {
            let panes = prose(t!("ai.seals_panes_withheld", count = withheld).into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-seals-panes".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(panes));
        }
        if self.state.limits_lost {
            let lost = prose(t!("ai.limits_lost").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-limits-lost".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(lost));
        }
        if self.state.limits_not_kept {
            let not_kept = prose(t!("ai.limits_not_kept").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-limits-not-kept".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(not_kept));
        }
        // Seals that could not go with their entries: said, with what that
        // means until they are gone.
        if self.state.seals_left > 0 {
            let left = prose(t!("ai.seals_left", count = self.state.seals_left).into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-seals-left".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(left));
        }
        if self.state.seals_full {
            let full = prose(t!("ai.seals_full").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-seals-full".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(full));
        }
        if let Some(way) = way {
            let open = self.button(
                Button {
                    stop: Stop::OpenVault,
                    act: Act::OpenVault,
                    selector: "ai-seals-vault",
                    label: way.into_owned(),
                    tone: Tone::Framed,
                },
                window,
                cx,
            );
            // The user's word that the missing vault is gone, beside the
            // way to the page Vault, which asks the same.
            let gone = (seals == SealState::Gone).then(|| {
                self.button(
                    Button {
                        stop: Stop::VaultGone,
                        act: Act::VaultGone,
                        selector: "ai-seals-vault-gone",
                        label: t!("ai.seals_vault_gone").into_owned(),
                        tone: Tone::Framed,
                    },
                    window,
                    cx,
                )
            });
            self.push(
                blocks,
                block()
                    .mt(m(PAD))
                    .flex()
                    .flex_wrap()
                    .gap(m(PAD))
                    .child(open)
                    .children(gone),
            );
        }
        // The way back from seals that do not read (`docs/SPEC.md`,
        // "Siegel neu anlegen"): what it does and what holds afterwards,
        // said before the action, which leads to the page Vault for the
        // way in once more.
        if seals == SealState::Unreadable {
            let anew = prose(t!("ai.seals_anew_what").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-seals-anew-what".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(anew));
            let action = self.button(
                Button {
                    stop: Stop::SealsAnew,
                    act: Act::SealsAnew,
                    selector: "ai-seals-anew",
                    label: t!("ai.seals_anew").into_owned(),
                    tone: Tone::Framed,
                },
                window,
                cx,
            );
            self.push(blocks, block().mt(m(PAD)).flex().child(action));
        }
        // Without a vault the entries that wait since one ended
        // (`Reading::Held`): said why, then listed like the others.
        if seals.unsealed() && !listed.is_empty() {
            let waiting = if seals == SealState::NoVault {
                t!("ai.seals_held", count = listed.len())
            } else {
                t!("ai.seals_held_each_start", count = listed.len())
            };
            let waiting = prose(waiting.into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-seals-held".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(waiting));
        } else if !matches!(seals, SealState::Open { .. }) {
            return;
        }
        if listed.is_empty() {
            let none =
                prose(t!("ai.seals_none").into_owned()).debug_selector(|| "ai-seals-none".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(none));
            return;
        }
        // After a vault was set up: what counted before it, to be sealed
        // with one action or one by one. Each of them stands in the list
        // below, marked, with everything its seal would vouch for.
        if !noted.is_empty() && matches!(seals, SealState::Open { .. }) {
            let what = prose(t!("ai.seals_noted", count = noted.len()).into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-seals-noted".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(what));
            let all = self.button(
                Button {
                    stop: Stop::SealNoted,
                    act: Act::SealNoted,
                    selector: "ai-seals-noted-seal",
                    label: t!("ai.seals_noted_seal", count = noted.len()).into_owned(),
                    tone: Tone::Framed,
                },
                window,
                cx,
            );
            self.push(blocks, block().mt(m(PAD)).flex().child(all));
        }
        for (row, entry) in listed.iter().enumerate() {
            let words = unconfirmed_text(entry);
            let removed = matches!(
                entry.kind,
                SealedKind::PatternRemoved
                    | SealedKind::SessionRemoved
                    | SealedKind::PaneLevelRemoved
                    | SealedKind::BarListRemoved
            );
            // What is no list, or no choice, cannot be confirmed: its line
            // says so.
            let confirm = entry.may_be_confirmed().then(|| {
                self.button(
                    Button {
                        stop: Stop::Seal(row, true),
                        act: Act::Seal(row, true),
                        selector: "ai-seal-confirm",
                        label: if removed {
                            t!("ai.seal_confirm_removal").into_owned()
                        } else {
                            t!("ai.seal_confirm").into_owned()
                        },
                        tone: Tone::Quiet,
                    },
                    window,
                    cx,
                )
            });
            let discard_label = match entry.kind {
                SealedKind::PatternRemoved => t!("ai.seal_keep_pattern"),
                SealedKind::Session => t!("ai.seal_isolate"),
                SealedKind::SessionRemoved => t!("ai.seal_keep_isolated"),
                SealedKind::PaneLevelRemoved => t!("ai.seal_keep_level"),
                SealedKind::BarListRemoved => t!("ai.seal_keep_bar_list"),
                SealedKind::PaneSets if entry.is_of_other_session() => t!("ai.seal_keep_sets"),
                SealedKind::Developer
                | SealedKind::PaneSwitch
                | SealedKind::PaneSets
                | SealedKind::LocalHookMode => t!("ai.seal_switch_off"),
                SealedKind::Preset => t!("preset.delete"),
                _ => t!("ai.seal_delete"),
            };
            let discard = self.button(
                Button {
                    stop: Stop::Seal(row, false),
                    act: Act::Seal(row, false),
                    selector: "ai-seal-discard",
                    label: discard_label.into_owned(),
                    tone: Tone::Quiet,
                },
                window,
                cx,
            );
            // What the seal would vouch for stands below the name and the
            // buttons, over the whole width: the user confirms what is shown
            // here (finding M2), and in a narrow window the buttons beside
            // it would leave it a column of single words.
            let details = unconfirmed_details(entry).map(|details| {
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .debug_selector(|| "ai-seal-shown".into())
                    .child(details)
            });
            // What differs from what was sealed, as bright as the name: the
            // one line to read before a yes (finding P16).
            let changes = unconfirmed_changes(entry).map(|changes| {
                div()
                    .text_color(rgb(TEXT))
                    .debug_selector(|| "ai-seal-changed".into())
                    .child(changes)
            });
            let line = block()
                .mt(m(ENTRY_GAP))
                .debug_selector(|| "ai-seal".into())
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap(m(PAD))
                        .child(div().flex_1().min_w_0().text_color(rgb(TEXT)).child(words))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .gap(m(PAD_SMALL))
                                .children(confirm)
                                .child(discard),
                        ),
                )
                .children(changes)
                .children(details)
                .children(noted.contains(entry).then(|| {
                    div()
                        .text_color(rgb(TEXT_MUTED))
                        .debug_selector(|| "ai-seal-noted".into())
                        .child(t!("ai.seal_noted_row").into_owned())
                }));
            self.push(blocks, line);
        }
    }

    /// How an agent gets connected: the command line, to be read and
    /// copied, and the socket.
    fn connect_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.section(blocks, t!("ai.connect_title").into_owned());
        match self.state.command.clone() {
            Some(command) => {
                let intro = prose(t!("ai.connect_intro").into_owned());
                self.push(blocks, block().child(intro));
                let copy = self.button(
                    Button {
                        stop: Stop::CopyCommand,
                        act: Act::CopyCommand,
                        selector: "ai-copy",
                        label: t!("ai.copy").into_owned(),
                        // An action, framed like every action of a page:
                        // never a bare word beside the command.
                        tone: Tone::Framed,
                    },
                    window,
                    cx,
                );
                // Framed like a field, because it is there to be taken
                // literally. It is never cut short: a long path takes
                // another line.
                let line = div()
                    .debug_selector(|| "ai-command".into())
                    .flex_1()
                    .min_w_0()
                    .px(m(PAD - OUTLINE))
                    .py(m(ROW_INSET - OUTLINE))
                    .border_1()
                    .border_color(rgb(LINE))
                    .text_color(rgb(TEXT))
                    .child(command);
                let row = block()
                    .mt(m(PARAGRAPH_GAP))
                    .flex()
                    .items_start()
                    .gap(m(PAD_SMALL))
                    .child(line)
                    .child(copy);
                self.push(blocks, row);
            }
            None => {
                let unknown = prose(t!("ai.command_none").into_owned())
                    .debug_selector(|| "ai-no-command".into());
                self.push(blocks, block().child(unknown));
            }
        }

        // A socket that is not there steps back, the way an empty list
        // does.
        let (socket, colour) = match &self.state.socket {
            Some(path) => (path.display().to_string(), TEXT),
            None => (t!("ai.socket_none").into_owned(), TEXT_FAINT),
        };
        let socket = pair(t!("ai.socket").into_owned(), socket, colour)
            .debug_selector(|| "ai-socket".into());
        let place = block()
            .mt(m(PARAGRAPH_GAP))
            .flex()
            .flex_col()
            .child(socket)
            .child(prose(t!("ai.socket_note").into_owned()));
        self.push(blocks, place);
    }

    /// Who is connected right now, and the action that disconnects them
    /// all, or the question whether to.
    fn client_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let lines = self.client_lines();
        let action = if lines.is_empty() {
            None
        } else if self.asked.is_some() {
            let question = self.question(disconnect_question(lines.len()), window, cx);
            Some(question.into_any_element())
        } else {
            let disconnect = self.button(
                Button {
                    stop: Stop::Disconnect,
                    act: Act::AskDisconnect,
                    selector: "ai-disconnect",
                    label: t!("ai.disconnect_all").into_owned(),
                    tone: Tone::Quiet,
                },
                window,
                cx,
            );
            Some(disconnect.into_any_element())
        };
        // The action of a section stands at the right end of its title.
        // Where the row is too narrow for both it goes under the title.
        let title = t!("ai.clients_title").into_owned();
        self.layout.section(title.clone(), blocks.len());
        let head = block()
            .flex()
            .flex_wrap()
            .items_end()
            .justify_between()
            .gap_x(m(PAD))
            .gap_y(m(LINE_GAP))
            .child(
                page::section(title)
                    .flex_grow(1.)
                    .flex_shrink(1.)
                    .flex_basis(m(page::FORM_VALUE_MIN))
                    .min_w_0(),
            )
            .children(action);
        self.push(blocks, head);

        if lines.is_empty() {
            let none =
                prose(t!("ai.no_clients").into_owned()).debug_selector(|| "ai-no-clients".into());
            self.push(blocks, block().child(none));
            return;
        }
        for (index, line) in lines.iter().enumerate() {
            let above = if index == 0 { PARAGRAPH_GAP } else { ENTRY_GAP };
            self.push(blocks, client_row(index, line).mt(m(above)));
        }
        let note = prose(t!("ai.clients_note").into_owned());
        self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(note));
    }

    /// The way to the page "Hooks": one sentence that says what is found
    /// there, and the action that leads there. The hooks decide what
    /// Claude Code runs with the user's rights, so they are the user's to
    /// change there, never a client's.
    fn hooks_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.section(blocks, t!("ai.hooks_title").into_owned());
        let found_there =
            prose(t!("ai.hooks_where").into_owned()).debug_selector(|| "ai-hooks-where".into());
        self.push(blocks, block().child(found_there));
        let open = self.button(
            Button {
                stop: Stop::OpenHooks,
                act: Act::OpenHooks,
                selector: "ai-open-hooks",
                label: t!("ai.hooks_open").into_owned(),
                tone: Tone::Framed,
            },
            window,
            cx,
        );
        self.push(blocks, block().mt(m(PAD)).flex().child(open));
    }

    /// The way to the log, where its entries stood: one sentence that says
    /// what is found there, and the action that leads there with the keys
    /// that do the same from anywhere. The entries themselves are the page
    /// "Log"'s to show; this page is given none.
    fn log_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.section(blocks, t!("ai.log_title").into_owned());
        let found_there =
            prose(t!("ai.log_where").into_owned()).debug_selector(|| "ai-log-where".into());
        self.push(blocks, block().child(found_there));

        let open = self.button(
            Button {
                stop: Stop::OpenLog,
                act: Act::OpenLog,
                selector: "ai-open-log",
                label: t!("ai.log_open").into_owned(),
                tone: Tone::Framed,
            },
            window,
            cx,
        );
        let keys =
            log_keys().map(|keys| page::keys(&keys).debug_selector(|| "ai-open-log-keys".into()));
        // Where the row is too narrow for both, the keys go under the
        // action.
        let way = block()
            .mt(m(PAD))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD))
            .child(open)
            .children(keys);
        self.push(blocks, way);
    }

    /// The last line of the page, while the test interface is open: it is
    /// another way in, and these switches are not its switches.
    fn test_block(&mut self, blocks: &mut Vec<AnyElement>) {
        if !self.state.test_interface {
            return;
        }
        let note = prose(t!("ai.test_interface").into_owned())
            .debug_selector(|| "ai-test-interface".into());
        self.push(blocks, block().mt(m(2. * PAD)).child(note));
    }
}

/// The place of a switch or an action at a pane, with a name of its own:
/// the same control stands at every pane.
fn pane_control(pane: u64, control: &'static str) -> Stateful<Div> {
    div()
        .id((control, pane as usize))
        .debug_selector(move || format!("ai-pane-{pane}-{control}"))
        .flex()
        // Its words break in a window narrower than they are.
        .min_w_0()
        .max_w_full()
}

/// The look of this page's own actions: words in a row, with a frame of
/// the given colour that turns to the colour of text where the keyboard is.
fn own_look(action: Stateful<Div>, text: u32, frame: Hsla, focused: bool) -> Stateful<Div> {
    let frame: Hsla = if focused { rgb(TEXT).into() } else { frame };
    action
        .h(m(ROW_HEIGHT))
        .flex_none()
        .px(m(PAD - OUTLINE))
        .flex()
        .items_center()
        .border_1()
        .border_color(frame)
        .rounded(m(RADIUS))
        .whitespace_nowrap()
        .text_color(rgb(text))
        .cursor_pointer()
}

/// The outline of a stop: in the colour of text where the keyboard is, not
/// to be seen elsewhere.
fn outline(on: bool) -> Hsla {
    if on {
        rgb(TEXT).into()
    } else {
        transparent_black()
    }
}

/// A part of the page that lies directly in it: as wide as the column of
/// the page, and never squeezed when the page is taller than the window.
/// The page scrolls to such parts.
fn bare_block() -> Div {
    div()
        .flex_none()
        .w_full()
        .max_w(m(CONTENT_WIDTH + 2. * PAD))
}

/// A block whose content keeps away from the edges of the column.
fn block() -> Div {
    bare_block().px(m(PAD))
}

/// A sentence that explains, in the typeface of prose.
fn prose(text: String) -> Div {
    div()
        .max_w(m(READING_WIDTH))
        .font_family(PROSE_FONT)
        .text_size(m(PROSE_SIZE))
        .line_height(m(PROSE_LINE))
        .child(crate::page::whole_options(&text))
}

/// A cell of a row that is as wide as its column, whatever stands in it.
fn cell(width: f32) -> Div {
    div().w(m(width)).flex_none()
}

/// A name and its value in one row. The value is what is read; it takes
/// another line where it does not fit and is never cut short.
fn pair(name: String, value: String, value_colour: u32) -> Div {
    div()
        .min_h(m(ROW_HEIGHT))
        .py(m(ROW_INSET))
        .flex()
        .items_start()
        .gap(m(PAD))
        .child(cell(FIRST_COLUMN).child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(rgb(value_colour))
                .child(value),
        )
}

/// A tool under its level, an entry of its own: its name as a client calls
/// it and the level it belongs to, and beside them what it does. The name is
/// one word a client types and is never broken: its column is as wide as the
/// longest name, a longer one takes more room, and where the row has too
/// little room beside it ([`page_layout::entry`]) the words go under it.
fn tool_row(level: &'static str, index: usize, tool: &ToolLine, label: &str) -> Div {
    let name = div()
        .debug_selector(move || format!("{level}-tool-{index}"))
        .whitespace_nowrap()
        .text_color(rgb(TEXT))
        .child(tool.name);
    let belongs = div()
        .text_size(m(TEXT_SMALL))
        .text_color(rgb(TEXT_FAINT))
        .child(label.to_owned());
    let words = page::note(tool.words.clone())
        .debug_selector(move || format!("{level}-tool-{index}-words"));
    let names = div()
        .min_w(m(TOOL_COLUMN))
        .flex()
        .flex_col()
        .child(name)
        .child(belongs);
    page_layout::entry(names, words).debug_selector(move || format!("{level}-tool-{index}-entry"))
}

/// The row of a connected client: what it says it is and what it calls
/// itself, and under that since when it is connected.
fn client_row(index: usize, line: &ClientLine) -> Div {
    // A client that gave no name is said to have given none: an empty
    // place would say nothing.
    let name = if line.name.is_empty() {
        div()
            .text_color(rgb(TEXT_FAINT))
            .child(t!("audit.unnamed").into_owned())
    } else {
        div().text_color(rgb(TEXT)).child(line.name.clone())
    };
    let who = div()
        .flex()
        .items_start()
        .gap(m(2. * PAD))
        .child(div().min_w_0().child(line.role.clone()))
        .child(name.flex_1().min_w_0());
    // Since when and for how long, set apart by room.
    let when = div()
        .flex()
        .items_start()
        .gap(m(2. * PAD))
        .child(div().min_w_0().child(line.since.clone()))
        .children(
            line.duration
                .clone()
                .map(|duration| div().min_w_0().child(duration)),
        );
    block()
        .debug_selector(move || format!("ai-client-{index}"))
        .flex()
        .flex_col()
        .gap(m(LINE_GAP))
        .child(who)
        .child(when)
}

/// The mark of a switch: a track with a knob, on the left and hollow while
/// it is off, on the right and filled while it is on. The state is told by
/// place and shape, not by a colour. Track and knob carry names, so that a
/// test can see where the knob stands.
fn switch_mark(on: bool, available: bool, selector: &'static str) -> Div {
    let colour = match (available, on) {
        (false, _) => LINE,
        (true, false) => TEXT_MUTED,
        (true, true) => TEXT,
    };
    let knob = div()
        .debug_selector(move || format!("{selector}-knob"))
        .w(m(KNOB_WIDTH))
        .h(m(SWITCH_HEIGHT - 4.))
        .flex_none()
        .border_1()
        .border_color(rgb(colour))
        .when(on, |knob| knob.bg(rgb(colour)));
    let track = div()
        .debug_selector(move || format!("{selector}-track"))
        .w(m(SWITCH_WIDTH))
        .h(m(SWITCH_HEIGHT))
        .flex_none()
        .p(px(1.))
        .flex()
        .items_center()
        .border_1()
        .border_color(rgb(colour))
        .rounded(m(RADIUS));
    if on {
        track.justify_end().child(knob)
    } else {
        track.justify_start().child(knob)
    }
}

impl Focusable for AiPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AiPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle_question(window);
        self.order.clear();
        self.place.clear();
        self.placed = 0;
        self.shown_sets = self.state.sets.clone();
        self.shown_clients = self.state.ai_clients.clone();

        self.layout.begin();
        let step = self.layout.step(window);

        let band = self.band(window, cx);
        let mut blocks = Vec::new();
        self.summary_block(&mut blocks);
        self.open_block(&mut blocks, window, cx);
        // Everything else is the detail of that one switch, folded in until
        // the user asks for it.
        if self.details {
            self.detail_blocks(&mut blocks, window, cx);
        }
        self.settle_keyboard(window, cx);

        // Only the main part scrolls, and its blocks are its only children:
        // the scroll handle counts them the way `place` and the list of the
        // sections do. It sets no background: see the module documentation.
        let main = page_layout::main_part("ai-main", &self.scroll, MEASURE)
            .p(m(PAD))
            .children(blocks);
        let list = step
            .sections_beside()
            .then(|| page_layout::section_list("ai-sections", &self.layout, cx).into_any_element());
        let bar = (!step.sections_beside())
            .then(|| page_layout::section_bar("ai-section-bar", &self.layout, cx));
        page_layout::with_keys(div(), cx)
            .id("ai-page")
            .debug_selector(|| "ai-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .capture_action(cx.listener(Self::field_cancelled))
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::scroll_up))
            .on_action(cx.listener(Self::scroll_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::scroll_to_top))
            .on_action(cx.listener(Self::scroll_to_bottom))
            .on_any_mouse_down(cx.listener(|this, _, window, _| {
                // A click beside the switches and actions leaves the
                // keyboard where it is.
                if this.owns_keyboard(window) {
                    window.prevent_default();
                }
            }))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(band)
            .children(bar)
            .child(page_layout::body(main, list))
            .child(self.layout.measure(step, cx))
    }
}

/// An entry that was taken over without a vault in plain words: what it is.
/// What it names came from a file: data.
pub fn taken_over_text(entry: &Unconfirmed) -> String {
    let what = as_asked(&entry.what);
    match entry.kind {
        SealedKind::Rule => t!("ai.over_rule", what = what),
        SealedKind::Developer if entry.what == "ssh" => t!("ai.over_developer_ssh"),
        SealedKind::Developer => t!("ai.over_developer"),
        SealedKind::PaneSwitch => t!("ai.over_switch", what = what),
        SealedKind::Profile | SealedKind::ProfileOlderSeal | SealedKind::ProfilePartSeal => {
            t!("ai.over_profile", what = what)
        }
        SealedKind::Session | SealedKind::SessionRemoved => t!("ai.over_session", what = what),
        SealedKind::ApprovalSet => t!("ai.over_set", what = what),
        SealedKind::PaneSets => t!("ai.over_pane_sets", what = what),
        SealedKind::LocalHookMode => t!("ai.over_local_hook"),
        SealedKind::Preset => t!("ai.over_preset", what = what),
        // These hold without anybody's word and are never taken over.
        SealedKind::Pattern
        | SealedKind::PatternRemoved
        | SealedKind::PaneLevel
        | SealedKind::PaneLevelRemoved
        | SealedKind::PaneSetsUnread
        | SealedKind::BarList
        | SealedKind::BarListRemoved => t!("ai.over_other", what = what),
    }
    .into_owned()
}

/// An entry without its seal in plain words: what it is and what it does
/// not do until the user confirms it. What it names came from a file:
/// data.
pub fn unconfirmed_text(entry: &Unconfirmed) -> String {
    let what = as_asked(&entry.what);
    // The level an entry of a pane says now, by its number.
    let level = || {
        entry
            .content()
            .get("highest")
            .and_then(serde_json::Value::as_u64)
            .map_or_else(|| "?".to_owned(), |level| level.to_string())
    };
    let said = match entry.kind {
        SealedKind::Rule => t!("ai.seal_rule", what = what),
        SealedKind::Developer if entry.what == "ssh" => t!("ai.seal_developer_ssh"),
        SealedKind::Developer => t!("ai.seal_developer"),
        SealedKind::PaneSwitch => t!("ai.seal_switch", what = what),
        SealedKind::Profile => t!("ai.seal_profile", what = what),
        SealedKind::ProfileOlderSeal => t!("ai.seal_profile_older", what = what),
        SealedKind::ProfilePartSeal => t!("ai.seal_profile_part", what = what),
        SealedKind::Session => t!("ai.seal_session", what = what),
        SealedKind::SessionRemoved => t!("ai.seal_session_removed", what = what),
        SealedKind::Pattern => t!("ai.seal_pattern", what = what),
        SealedKind::PatternRemoved => t!("ai.seal_pattern_removed", what = what),
        SealedKind::PaneLevel => t!("ai.seal_level", what = what, level = level()),
        SealedKind::PaneLevelRemoved => t!("ai.seal_level_removed", what = what),
        SealedKind::ApprovalSet => t!("ai.seal_set", what = what),
        SealedKind::Preset => t!(
            "ai.seal_preset",
            what = what,
            holds = crate::preset_view::values_in(entry.content())
        ),
        SealedKind::BarList => t!("ai.seal_bar_list", what = what),
        SealedKind::BarListRemoved => t!("ai.seal_bar_list_removed", what = what),
        SealedKind::LocalHookMode if entry.what.is_empty() => t!("ai.seal_local_hook"),
        SealedKind::LocalHookMode => t!("ai.seal_local_hook_list", what = what),
        SealedKind::PaneSetsUnread if entry.what == mimir_core::sets::PANE_SETS_KIND => {
            t!("ai.seal_sets_unlisted")
        }
        SealedKind::PaneSetsUnread => t!("ai.seal_sets_unread", what = what),
        SealedKind::PaneSets => {
            let on = entry.switches_on.as_ref();
            let sets: Vec<String> = on
                .map(|on| on.sets.as_slice())
                .unwrap_or_default()
                .iter()
                .map(|(id, name)| match name {
                    _ if id == mimir_core::sets::REVIEW => t!("ai.set_review").into_owned(),
                    Some(name) => as_asked(name),
                    None => t!("ai.seal_set_unknown", id = as_asked(id)).into_owned(),
                })
                .collect();
            let sets = sets.join(", ");
            match on.and_then(|on| on.host.as_deref()) {
                Some(host) => t!(
                    "ai.seal_pane_sets_on",
                    sets = sets,
                    what = what,
                    host = as_asked(host)
                ),
                None => t!("ai.seal_pane_sets", sets = sets, what = what),
            }
        }
    }
    .into_owned();
    if entry.is_no_list() {
        return format!("{said} {}", t!("ai.seal_no_list"));
    }
    // Either answer puts the choice of the sealed session in force again.
    if entry.is_of_other_session() {
        return format!("{said} {}", t!("ai.seal_sets_other"));
    }
    // A yes to it would be a yes to a list nobody confirmed.
    match entry.list.as_ref().filter(|list| !list.stands) {
        Some(list) => {
            let first = t!("ai.seal_list_first", what = as_asked(&list.name));
            format!("{said} {first}")
        }
        None => said,
    }
}

/// What an entry to confirm says otherwise than what was sealed before,
/// each field with its old value (finding P16 of the fifth review). `None`
/// where nothing is to be said: nothing differs, or the entry is of a kind
/// whose line says all of it and nothing of its seal is known. For a
/// profile it is also said that it was never sealed, or that Mimir cannot
/// tell what changed: silence would read as "nothing changed". Every part
/// came from a file: data.
pub fn unconfirmed_changes(entry: &Unconfirmed) -> Option<String> {
    match &entry.before {
        SealedBefore::Kept(changed) if changed.is_empty() => None,
        SealedBefore::Kept(changed) => {
            let said = |value: &Option<String>| match value {
                Some(value) if value.is_empty() => t!("ai.seal_field_empty").into_owned(),
                Some(value) => as_asked(value),
                None => t!("ai.seal_field_unset").into_owned(),
            };
            let fields = changed
                .iter()
                .map(|field| {
                    t!(
                        "ai.seal_changed_field",
                        name = as_asked(&field.name),
                        now = said(&field.now),
                        before = said(&field.sealed)
                    )
                    .into_owned()
                })
                .collect::<Vec<_>>()
                .join(" · ");
            Some(t!("ai.seal_changed", fields = fields).into_owned())
        }
        // The line of a profile with an older seal says why it waits.
        SealedBefore::Unknown if entry.kind == SealedKind::Profile => {
            Some(t!("ai.seal_changed_unknown").into_owned())
        }
        SealedBefore::Never if entry.kind == SealedKind::Profile => {
            Some(t!("ai.seal_never").into_owned())
        }
        SealedBefore::Unknown | SealedBefore::Never => None,
    }
}

/// What the seal of a profile without one would vouch for, in one short
/// line below its name: what it is for, where it leads, through which jump
/// hosts, and what its agents are. `None` for the other kinds, whose line
/// says all of it. Every part came from a file: data.
pub fn unconfirmed_details(entry: &Unconfirmed) -> Option<String> {
    // The seal of a session covers the profile it belongs to as well
    // (finding N15 of the fourth review): its id, as the entry says it.
    // So do the seals of the switch and of the level of its pane.
    if matches!(
        entry.kind,
        SealedKind::Session
            | SealedKind::SessionRemoved
            | SealedKind::PaneSwitch
            | SealedKind::PaneLevel
            | SealedKind::PaneLevelRemoved
            | SealedKind::PaneSets
    ) {
        return match entry.content().get("profile") {
            Some(serde_json::Value::String(profile)) => {
                Some(t!("ai.seal_session_profile", profile = as_asked(profile)).into_owned())
            }
            Some(serde_json::Value::Null) => Some(t!("ai.seal_session_local").into_owned()),
            Some(other) => Some(
                t!(
                    "ai.seal_session_profile",
                    profile = as_asked(&other.to_string())
                )
                .into_owned(),
            ),
            // An entry that is gone, or a session of this machine whose
            // entry names no profile.
            None if entry.content().is_null() => None,
            None => Some(t!("ai.seal_session_local").into_owned()),
        };
    }
    let shown = entry.profile.as_ref()?;
    let purpose = match shown.purpose.as_deref() {
        None => t!("ai.seal_shown_no_purpose").into_owned(),
        Some("agent_host") => t!("ssh.purpose_agent_host").into_owned(),
        Some("server") => t!("ssh.purpose_server").into_owned(),
        Some(other) => as_asked(other),
    };
    let mut parts = vec![purpose, as_asked(&shown.target)];
    if !shown.jumps.is_empty() {
        let hops = crate::way::joined(shown.jumps.iter().map(|jump| as_asked(jump)));
        parts.push(t!("ai.seal_shown_jump", jump = hops).into_owned());
    }
    let agents = match shown.agents.as_deref() {
        None | Some("personal") => t!("hooks.agents_personal_word").into_owned(),
        Some("autonomous") => t!("hooks.agents_autonomous_word").into_owned(),
        Some(other) => as_asked(other),
    };
    parts.push(t!("ai.seal_shown_agents", agents = agents).into_owned());
    // What else the confirmation seals (how it logs in, what the host may
    // do, what its hooks check), by the names and values in the entry.
    if !shown.also.is_empty() {
        let also = shown
            .also
            .iter()
            .map(|(name, value)| format!("{}: {}", as_asked(name), as_asked(value)))
            .collect::<Vec<_>>()
            .join(", ");
        parts.push(t!("ai.seal_shown_also", also = also).into_owned());
    }
    Some(parts.join(" · "))
}

/// A danger as the page and the question name it.
pub fn danger_name(danger: &Danger) -> String {
    match danger {
        Danger::Remove => t!("danger.rm"),
        Danger::Remote => t!("danger.remote"),
        Danger::Pattern(Pattern::RecursiveRoot) => t!("danger.recursive_root"),
        Danger::Pattern(Pattern::Delete) => t!("danger.delete"),
        Danger::Pattern(Pattern::Disk) => t!("danger.disk"),
        Danger::Pattern(Pattern::DdDevice) => t!("danger.dd_device"),
        Danger::Pattern(Pattern::Shutdown) => t!("danger.shutdown"),
        Danger::Pattern(Pattern::ForkBomb) => t!("danger.fork_bomb"),
        Danger::Pattern(Pattern::PipeToShell) => t!("danger.pipe_to_shell"),
        Danger::Pattern(Pattern::ForcePush) => t!("danger.force_push"),
        Danger::Pattern(Pattern::Sudo) => t!("danger.sudo"),
        Danger::Pattern(Pattern::MimirVariables) => t!("danger.mimir_variables"),
        Danger::Pattern(Pattern::HiddenGlob) => t!("danger.hidden_glob"),
        Danger::Pattern(Pattern::ManyBraces) => t!("danger.undecided"),
        Danger::Pattern(Pattern::OwnDirectory) => t!("danger.own_directory"),
        Danger::Pattern(Pattern::VariableInPath) => t!("danger.variables"),
        Danger::Pattern(Pattern::DotGlobs) => t!("danger.dot_globs"),
        Danger::Pattern(Pattern::OtherTerminal) => t!("danger.other_terminal"),
        Danger::Pattern(Pattern::HookFiles) => t!("danger.hook_files"),
        Danger::Pattern(Pattern::ProgramUnreadable) => t!("danger.program_unreadable"),
        Danger::Own(words) => t!("danger.own", words = as_data(&words.join(" "))),
    }
    .into_owned()
}
