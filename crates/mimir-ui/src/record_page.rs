//! The page "Verlauf", shown in the place of the panes: the record of what
//! the agents of one pane, or of one host, did ("Aufzeichnung der Agenten"
//! in docs/SPEC.md).
//!
//! # What the page is for
//!
//! What ran, when, with which outcome, in which subagent, and what Mimir's
//! checking hook denied or had Claude Code ask. It is no history of what
//! the user typed and has no way to run anything again; it is not terminal
//! content either: the record never holds the output of a tool.
//!
//! - **It shows what it is given and reads nothing itself.** The owner asks
//!   the core and hands over a [`RecordState`]. "Read again" and "Delete"
//!   come out as [`RecordPageEvent`]s. Deleting takes a second step on the
//!   page: the question, then the yes.
//! - **Everything an agent wrote is data.** Commands, paths, prompts and
//!   answers stand in the terminal's typeface with every character that
//!   does not show written as its code ([`as_data`]); what is copied is
//!   exactly what is shown. An entry that came from an SSH host says so:
//!   any program of the user there could have written it.
//! - **The search is plain text.** What is typed is looked for as it stands
//!   in the tool, the command or path, the text, the kind of subagent and
//!   the words of the outcome; capital and small letters count as the
//!   same.
//!
//! # The look
//!
//! Built like the page "Log" ([`crate::audit_page`]): a band with the name
//! of the page and what it shows, its actions and the way back; under it
//! the filter, the field and the table, newest first, under the date of
//! its day; the notes in a rail, or under the table in a narrow window. A
//! row is one line from [`ONE_ROW_FROM`] on; in a narrower main part what
//! the call was about goes to a second line under the second column.
//!
//! # The keyboard
//!
//! Tab walks the controls in the order they are read: "Read again",
//! "Copy the list", "Delete", the way back, the filter (left and right
//! move in it), the field, and the actions under the list. Enter and Space
//! press an action. The arrow keys and the page keys scroll; Escape leaves
//! the page from anywhere.

mod kept;

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    actions, div, point, prelude::*, px, rgb, AnyElement, App, ClipboardItem, Context, Div, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, MouseDownEvent,
    ScrollHandle, Stateful, Subscription, Window,
};
use mimir_core::record::TOO_MANY_EVENT;
use mimir_proto::{PaneId, RecordEntry, RecordKeyCheck, RecordLevel};
use rust_i18n::t;

pub use kept::{KeptLine, RecordKept};

use crate::ai_page::{as_data, span_text, utc_day, utc_time};
use crate::closing::{self, CloseMessage};
use crate::page::{self, Tone};
use crate::page_layout::{self, LaidOut, PageLayout};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    self, m, AgentState, INDENT, MONO_FONT, PAD, PAD_SMALL, RADIUS, ROW_HEIGHT, SURFACE_RAISED,
    TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE, TEXT_SMALL,
};
use crate::vault_content::HoldsVaultContent;

actions!(
    record_page,
    [
        /// Goes back to the panes.
        Close,
        /// Gives the keyboard to the next control.
        FocusNext,
        /// Gives the keyboard to the one before.
        FocusPrevious,
        /// Does what a click on the action with the keyboard does.
        Press,
        /// Chooses the option of the filter before the chosen one.
        Previous,
        /// Chooses the option of the filter after the chosen one.
        Next,
        /// Scrolls the page up by a few lines.
        ScrollUp,
        /// Scrolls the page down by a few lines.
        ScrollDown,
        /// Scrolls the page up by what the window shows of it.
        PageUp,
        /// Scrolls the page down by what the window shows of it.
        PageDown,
    ]
);

const KEY_CONTEXT: &str = "RecordPage";
const CONTROL_CONTEXT: &str = "RecordControl";
const CHOICE_CONTEXT: &str = "RecordChoice";

const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
const PROSE_WIDTH: f32 = INDENT * 32.;
/// The time of an entry: 8 cells.
const TIME_COLUMN: f32 = INDENT * 4.;
/// What came of it, with its mark: 24 cells.
const RESULT_COLUMN: f32 = INDENT * 12.;
const MARK_COLUMN: f32 = INDENT;
/// The tool: 14 cells.
const TOOL_COLUMN: f32 = INDENT * 7.;
/// The least room for what the call was about: 24 cells.
const WHAT_MIN_WIDTH: f32 = INDENT * 12.;
/// How long ago, at the end of a row: 12 cells.
const AGO_COLUMN: f32 = INDENT * 6.;
/// The least width of the main part in which an entry is one row.
pub const ONE_ROW_FROM: f32 =
    TIME_COLUMN + RESULT_COLUMN + TOOL_COLUMN + WHAT_MIN_WIDTH + AGO_COLUMN + 6. * PAD;
const MARK_SIZE: f32 = 11.;
const FIELD_MIN_WIDTH: f32 = INDENT * 8.;
const FIELD_MAX_WIDTH: f32 = INDENT * 20.;
const SCROLL_STEP: f32 = 3. * ROW_HEIGHT;
/// How many entries the list shows at first, and how many each press of
/// the action under it adds.
pub const SHOWN_AT_ONCE: usize = 200;
/// How many entries the owner asks the core for.
pub const MOST_ENTRIES: u32 = 5000;

/// Registers the key bindings of the page. They only apply while the page
/// has the keyboard.
pub fn init(cx: &mut App) {
    text_field::init(cx);
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("space", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("left", Previous, Some(CHOICE_CONTEXT)),
        KeyBinding::new("right", Next, Some(CHOICE_CONTEXT)),
        KeyBinding::new("up", ScrollUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", ScrollDown, Some(KEY_CONTEXT)),
        KeyBinding::new("pageup", PageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("pagedown", PageDown, Some(KEY_CONTEXT)),
    ]);
}

/// Whose record the page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordFor {
    /// The agent of one pane, named as the sidebar names it: its name or
    /// label there, and its digit where it has one. The internal number of
    /// the pane is never shown for it.
    Pane {
        pane: PaneId,
        name: String,
        digit: Option<u8>,
    },
    /// Every pane of a host: `None` for this machine, else the id of the
    /// SSH profile, with what the profile is called.
    Host {
        profile: Option<String>,
        label: String,
    },
}

/// Everything the page shows; the owner replaces it when it read the
/// record again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordState {
    pub of: RecordFor,
    /// The entries, the newest LAST.
    pub entries: Vec<RecordEntry>,
    /// False if the core left older entries out.
    pub complete: bool,
    /// Lines that are no entries.
    pub damaged: u32,
    /// Where the record lies on disk.
    pub place: Option<PathBuf>,
    /// The level of the record for what the page shows, where known.
    pub level: Option<RecordLevel>,
    /// Why there is no record to read, if so: the core's words.
    pub unavailable: Option<String>,
    /// How many files the last deletion removed, once it did.
    pub deleted: Option<u32>,
    /// The record is sealed with the vault and the vault is not open: the
    /// page says so in the place of the entries.
    pub locked: bool,
    /// How the seal stands, as the core said it.
    pub seal: RecordSeal,
    /// What the limits of the record did since Mimir started: lines
    /// counted and not stored, entries pushed out.
    pub kept: RecordKept,
    /// The level was chosen, and the hooks on this machine still send less:
    /// it does not hold yet.
    pub level_waits: bool,
}

/// How the seal of the record stands ("Mit dem Vault verschlüsseln").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordSeal {
    /// There is a vault (open or locked): the record is sealed with it.
    /// Without one it lies unencrypted, and the page says so and offers
    /// the way to the vault. `true` until the core said otherwise, so that
    /// the page never claims more than it knows in the other direction
    /// either: it says "unencrypted" only when the core said so.
    pub vault: bool,
    /// There is a key to seal to; without one entries wait in memory.
    pub sealing: bool,
    /// What the check of the public key found when the vault was opened.
    pub key_check: Option<RecordKeyCheck>,
    /// Entries waiting in memory, and those that did not fit.
    pub waiting: u32,
    pub lost: u64,
    /// The plain record: files of entries and their bytes, and the times
    /// of the oldest and the newest change of one of them.
    pub plain_files: u32,
    pub plain_bytes: u64,
    pub plain_oldest: Option<u64>,
    pub plain_newest: Option<u64>,
}

impl Default for RecordSeal {
    fn default() -> Self {
        Self {
            vault: true,
            sealing: false,
            key_check: None,
            waiting: 0,
            lost: 0,
            plain_files: 0,
            plain_bytes: 0,
            plain_oldest: None,
            plain_newest: None,
        }
    }
}

impl RecordState {
    /// A state with nothing read yet.
    pub fn empty(of: RecordFor) -> Self {
        Self {
            of,
            entries: Vec::new(),
            complete: true,
            damaged: 0,
            place: None,
            level: None,
            unavailable: None,
            deleted: None,
            locked: false,
            seal: RecordSeal::default(),
            kept: RecordKept::default(),
            level_waits: false,
        }
    }
}

/// What the page asks of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordPageEvent {
    /// The user wants back to the panes.
    Closed,
    /// The user wants the record read again.
    RefreshRequested,
    /// The user said yes to deleting what the page shows, for good.
    DeleteRequested(RecordFor),
    /// The owner chose to seal the plain record of before the seal.
    SealPlainRequested,
    /// The owner said yes to removing the plain record of before the seal.
    RemovePlainRequested,
    /// There is no vault and the user wants to set one up, or the vault is
    /// locked and the user wants to open it: the window shows the page
    /// "Tresor".
    VaultRequested,
    /// "Copy the list" put the rows shown on the clipboard.
    Copied,
}

/// Which entries the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RecordFilter {
    #[default]
    All,
    /// Tool calls and the permissions they asked for.
    Tools,
    /// Failed tool calls and what Mimir denied.
    Failed,
    /// What Mimir's checking hook decided.
    Checks,
    /// Subagents starting and ending.
    Subagents,
    /// Sessions, prompts and answers.
    Sessions,
}

impl RecordFilter {
    pub const ALL: [RecordFilter; 6] = [
        RecordFilter::All,
        RecordFilter::Tools,
        RecordFilter::Failed,
        RecordFilter::Checks,
        RecordFilter::Subagents,
        RecordFilter::Sessions,
    ];

    pub fn selector(self) -> &'static str {
        match self {
            RecordFilter::All => "record-filter-all",
            RecordFilter::Tools => "record-filter-tools",
            RecordFilter::Failed => "record-filter-failed",
            RecordFilter::Checks => "record-filter-checks",
            RecordFilter::Subagents => "record-filter-subagents",
            RecordFilter::Sessions => "record-filter-sessions",
        }
    }

    fn label(self) -> String {
        match self {
            RecordFilter::All => t!("record.filter_all").into_owned(),
            RecordFilter::Tools => t!("record.filter_tools").into_owned(),
            RecordFilter::Failed => t!("record.filter_failed").into_owned(),
            RecordFilter::Checks => t!("record.filter_checks").into_owned(),
            RecordFilter::Subagents => t!("record.filter_subagents").into_owned(),
            RecordFilter::Sessions => t!("record.filter_sessions").into_owned(),
        }
    }

    /// Whether an entry is of this kind.
    pub fn takes(self, entry: &RecordEntry) -> bool {
        let event = entry.event.as_str();
        match self {
            RecordFilter::All => true,
            RecordFilter::Tools => {
                matches!(
                    event,
                    "PostToolUse" | "PostToolUseFailure" | "PermissionRequest"
                )
            }
            RecordFilter::Failed => {
                event == "PostToolUseFailure"
                    || (event == "Check" && entry.verdict.as_deref() == Some("deny"))
            }
            RecordFilter::Checks => event == "Check",
            RecordFilter::Subagents => matches!(event, "SubagentStart" | "SubagentStop"),
            RecordFilter::Sessions => {
                matches!(
                    event,
                    "SessionStart" | "SessionEnd" | "UserPromptSubmit" | "Stop" | "PermissionMode"
                )
            }
        }
    }
}

/// What came of an entry, in words of the interface.
pub fn result_text(entry: &RecordEntry) -> String {
    match (entry.event.as_str(), entry.verdict.as_deref()) {
        ("PostToolUse", _) => t!("record.event_done").into_owned(),
        ("PostToolUseFailure", _) => t!("record.event_failed").into_owned(),
        ("PermissionRequest", _) => t!("record.event_permission").into_owned(),
        ("SessionStart", _) => t!("record.event_session_start").into_owned(),
        ("SessionEnd", _) => t!("record.event_session_end").into_owned(),
        ("SubagentStart", _) => t!("record.event_subagent_start").into_owned(),
        ("SubagentStop", _) => t!("record.event_subagent_stop").into_owned(),
        ("UserPromptSubmit", _) => t!("record.event_prompt").into_owned(),
        ("Stop", _) => t!("record.event_answer").into_owned(),
        ("Check", Some("deny")) => t!("record.event_denied").into_owned(),
        ("Check", _) => t!("record.event_asked").into_owned(),
        ("PermissionMode", _) => t!("record.event_mode").into_owned(),
        (TOO_MANY_EVENT, _) => t!("record.event_too_many").into_owned(),
        (other, _) => as_data(other),
    }
}

/// The mark of an entry: the marks of agents, so that a state has one
/// shape everywhere in Mimir. A failure and a denial are a cross, a call
/// that ran a tick, a question the dot of waiting, the rest the ring.
pub fn entry_mark(entry: &RecordEntry) -> &'static str {
    match (entry.event.as_str(), entry.verdict.as_deref()) {
        ("PostToolUse", _) => AgentState::Done.mark(),
        ("PostToolUseFailure", _) | ("Check", Some("deny")) | (TOO_MANY_EVENT, _) => {
            AgentState::Failed.mark()
        }
        ("PermissionRequest", _) | ("Check", _) => AgentState::Waiting.mark(),
        _ => AgentState::Working.mark(),
    }
}

/// Whether an entry is told brighter and heavier: a failure or a denial, or
/// that entries are missing here.
fn is_failure(entry: &RecordEntry) -> bool {
    RecordFilter::Failed.takes(entry) || entry.event == TOO_MANY_EVENT
}

/// An entry as its row shows it. Everything that came from an agent or a
/// host is data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordRow {
    pub day: String,
    pub time: String,
    pub mark: &'static str,
    pub result: String,
    pub tool: String,
    /// What the call was about, with the rule of a check.
    pub what: String,
    /// A prompt or an answer, where the record has one.
    pub text: Option<String>,
    /// The kind of subagent, where the entry names one.
    pub agent: Option<String>,
    /// How long the call took.
    pub took: Option<String>,
    pub from_host: bool,
    pub failed: bool,
    pub ago: Option<String>,
}

/// The row of an entry; `now` is the moment "how long ago" counts up to.
pub fn row_of(entry: &RecordEntry, now: Option<u64>) -> RecordRow {
    let mut what = entry.subject.as_deref().map(as_data).unwrap_or_default();
    if entry.event == "PermissionMode" {
        let word = entry.source.as_deref().unwrap_or_default();
        what = match mimir_proto::PermissionMode::from_word(word) {
            Some(mode) => crate::tags::mode_words(mode),
            None => as_data(word),
        };
    }
    if entry.event == TOO_MANY_EVENT {
        what = t!("record.too_many", count = what).into_owned();
    }
    if let Some(rule) = &entry.rule {
        let rule = as_data(rule);
        what = if what.is_empty() {
            t!("record.rule", rule = rule).into_owned()
        } else {
            format!("{what} {}", t!("record.rule", rule = rule))
        };
    }
    RecordRow {
        day: utc_day(entry.time),
        time: utc_time(entry.time),
        mark: entry_mark(entry),
        result: result_text(entry),
        tool: entry.tool.as_deref().map(as_data).unwrap_or_default(),
        what,
        text: entry.text.as_deref().map(as_data),
        agent: entry.agent_type.as_deref().map(as_data),
        took: entry
            .duration_ms
            .map(|ms| t!("record.took", ms = ms).into_owned()),
        from_host: entry.from_host,
        failed: is_failure(entry),
        ago: now
            .and_then(|now| span_text(entry.time, now))
            .map(|span| t!("audit.ago", span = span).into_owned()),
    }
}

/// A typed text as it is looked for.
fn needle(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Whether an entry passes a filter and holds a text: plain text, looked
/// for in the tool, what the call was about, the text, the kind of
/// subagent and the words of what came of it.
pub fn passes(entry: &RecordEntry, filter: RecordFilter, text: &str) -> bool {
    fits(entry, filter, &needle(text))
}

fn fits(entry: &RecordEntry, filter: RecordFilter, needle: &str) -> bool {
    if !filter.takes(entry) {
        return false;
    }
    if needle.is_empty() {
        return true;
    }
    let holds =
        |text: Option<&str>| text.is_some_and(|text| as_data(text).to_lowercase().contains(needle));
    holds(entry.tool.as_deref())
        || holds(entry.subject.as_deref())
        || holds(entry.text.as_deref())
        || holds(entry.agent_type.as_deref())
        || holds(entry.rule.as_deref())
        || result_text(entry).to_lowercase().contains(needle)
}

/// A row as text, the way "Copy the list" puts it on the clipboard: the
/// columns as the page shows them, one line, the text of a prompt or an
/// answer on the next.
pub fn copied_line(row: &RecordRow) -> String {
    let mut line = format!("{} {} {}", row.day, row.time, row.result);
    for part in [&row.tool, &row.what] {
        if !part.is_empty() {
            line.push_str("  ");
            line.push_str(part);
        }
    }
    if let Some(agent) = &row.agent {
        line.push_str("  ");
        line.push_str(agent);
    }
    if row.from_host {
        line.push_str("  ");
        line.push_str(&t!("record.from_host"));
    }
    if let Some(text) = &row.text {
        line.push('\n');
        line.push_str(text);
    }
    line
}

struct View {
    rows: Vec<RecordRow>,
    matching: usize,
    numbers: HashMap<RecordFilter, usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    Again,
    Copy,
    Delete,
    Back,
    Filter,
    Search,
    /// The yes and the no to the deletion.
    ConfirmDelete,
    CancelDelete,
    Clear,
    More,
    /// The owner's choice about the plain record of before the seal.
    SealPlain,
    RemovePlain,
    ConfirmRemovePlain,
    CancelRemovePlain,
    /// The way to the vault, while there is none or it is locked.
    Vault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Close,
    Refresh,
    Copy,
    AskDelete,
    ConfirmDelete,
    CancelDelete,
    Pick(RecordFilter),
    Clear,
    ShowOlder,
    SealPlain,
    AskRemovePlain,
    ConfirmRemovePlain,
    CancelRemovePlain,
    OpenVault,
}

/// The page "Verlauf". See the module documentation.
pub struct RecordPage {
    state: RecordState,
    now: Option<u64>,
    filter: RecordFilter,
    text: String,
    limit: usize,
    /// The question whether to delete stands.
    delete_asked: bool,
    /// The question whether to remove the plain record stands.
    remove_plain_asked: bool,
    field: Entity<TextField>,
    handles: HashMap<Stop, FocusHandle>,
    order: Vec<Stop>,
    place: HashMap<Stop, usize>,
    placed: usize,
    reveal: Option<Stop>,
    scroll: ScrollHandle,
    /// How the page is laid out at the width it has.
    layout: PageLayout,
    rail_scroll: ScrollHandle,
    rail_shown: bool,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<RecordPageEvent> for RecordPage {}

impl LaidOut for RecordPage {
    fn page_layout(&mut self) -> &mut PageLayout {
        &mut self.layout
    }
}

impl HoldsVaultContent for RecordPage {
    const NAME: &'static str = "record";

    /// The entries go, and what was searched for in them. The owner reads
    /// the record again; until then a record sealed with the vault says
    /// that the vault is locked.
    fn vault_locked(&mut self, cx: &mut Context<Self>) -> bool {
        let mut state = RecordState::empty(self.state.of.clone());
        state.level = self.state.level;
        state.place = self.state.place.clone();
        state.locked = self.state.seal.vault;
        state.seal = self.state.seal.clone();
        // Counts and times of the core, nothing the vault holds.
        state.kept = self.state.kept.clone();
        state.level_waits = self.state.level_waits;
        self.text.clear();
        self.field.update(cx, |field, cx| field.set_text("", cx));
        self.set_state(state, cx);
        cx.notify();
        false
    }

    fn holds_vault_content(&self, cx: &App) -> bool {
        self.state.seal.vault
            && !(self.state.entries.is_empty()
                && self.text.is_empty()
                && self.field.read(cx).text().is_empty())
    }
}

impl RecordPage {
    pub fn new(state: RecordState, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            let mut field = TextField::new(cx);
            field.set_placeholder(t!("record.search").into_owned(), cx);
            field
        });
        let subscription =
            cx.subscribe(&field, |this: &mut Self, _, event: &TextFieldEvent, cx| {
                if *event == TextFieldEvent::Changed {
                    this.text_changed(cx);
                }
            });
        let scroll = ScrollHandle::new();
        Self {
            state,
            now: None,
            filter: RecordFilter::All,
            text: String::new(),
            limit: SHOWN_AT_ONCE,
            delete_asked: false,
            remove_plain_asked: false,
            field,
            handles: HashMap::new(),
            order: Vec::new(),
            place: HashMap::new(),
            placed: 0,
            reveal: None,
            layout: PageLayout::new(&scroll),
            scroll,
            rail_scroll: ScrollHandle::new(),
            rail_shown: false,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    pub fn state(&self) -> &RecordState {
        &self.state
    }

    /// Replaces what the page shows. Another record (another pane or host)
    /// starts the page anew: filter, text and question go.
    pub fn set_state(&mut self, state: RecordState, cx: &mut Context<Self>) {
        if self.state == state {
            return;
        }
        if self.state.of != state.of {
            self.filter = RecordFilter::All;
            self.text.clear();
            self.field.update(cx, |field, cx| field.set_text("", cx));
            self.delete_asked = false;
            self.remove_plain_asked = false;
        }
        if state.seal.plain_files == 0 || state.locked {
            self.remove_plain_asked = false;
        }
        self.state = state;
        self.limit = SHOWN_AT_ONCE;
        cx.notify();
    }

    pub fn set_now(&mut self, now: u64, cx: &mut Context<Self>) {
        if self.now != Some(now) {
            self.now = Some(now);
            cx.notify();
        }
    }

    pub fn filter(&self) -> RecordFilter {
        self.filter
    }

    pub fn search(&self) -> &str {
        &self.text
    }

    /// Whether the question to delete stands.
    pub fn delete_asked(&self) -> bool {
        self.delete_asked
    }

    /// The rows as they are shown, the newest first.
    pub fn rows(&self) -> Vec<RecordRow> {
        self.view().rows
    }

    /// How many entries the page has.
    pub fn total(&self) -> usize {
        self.state.entries.len()
    }

    /// How many pass the filter and the text.
    pub fn matching(&self) -> usize {
        self.view().matching
    }

    /// How many of all entries an option of the filter stands for.
    pub fn number_of(&self, filter: RecordFilter) -> usize {
        self.view().numbers.get(&filter).copied().unwrap_or(0)
    }

    /// The text "Copy the list" puts on the clipboard: the rows that are
    /// shown, newest first.
    pub fn copy_text(&self) -> String {
        self.view()
            .rows
            .iter()
            .map(copied_line)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Test only: what a click on an action does, by its name: `again`,
    /// `copy`, `delete`, `confirm_delete` or `cancel_delete`. False for any
    /// other name.
    pub fn press_for_test(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (stop, act) = match name {
            "again" => (Stop::Again, Act::Refresh),
            "copy" => (Stop::Copy, Act::Copy),
            "delete" => (Stop::Delete, Act::AskDelete),
            "confirm_delete" if self.delete_asked => (Stop::ConfirmDelete, Act::ConfirmDelete),
            "cancel_delete" if self.delete_asked => (Stop::CancelDelete, Act::CancelDelete),
            "seal_plain" if self.offers_plain() => (Stop::SealPlain, Act::SealPlain),
            "remove_plain" if self.offers_plain() => (Stop::RemovePlain, Act::AskRemovePlain),
            "confirm_remove_plain" if self.remove_plain_asked => {
                (Stop::ConfirmRemovePlain, Act::ConfirmRemovePlain)
            }
            "cancel_remove_plain" if self.remove_plain_asked => {
                (Stop::CancelRemovePlain, Act::CancelRemovePlain)
            }
            "vault" if !self.state.seal.vault || self.state.locked => (Stop::Vault, Act::OpenVault),
            _ => return false,
        };
        self.pressed(stop, act, window, cx);
        true
    }

    /// Whether the page offers to seal or remove the plain record: only
    /// while there is one beside a vault, and the vault is open, so that the
    /// owner's choice can be carried out. Without a vault the plain record
    /// is the record, and "Delete" is the way to remove it.
    pub fn offers_plain(&self) -> bool {
        self.state.seal.vault && self.state.seal.plain_files > 0 && !self.state.locked
    }

    /// Whether the page says that the record lies unencrypted, for want of
    /// a vault, and offers the way to set one up.
    pub fn says_unencrypted(&self) -> bool {
        !self.state.seal.vault
    }

    /// Whether the question to remove the plain record stands.
    pub fn remove_plain_asked(&self) -> bool {
        self.remove_plain_asked
    }

    fn view(&self) -> View {
        let needle = needle(&self.text);
        let mut rows = Vec::new();
        let mut matching = 0;
        let mut numbers: HashMap<RecordFilter, usize> = HashMap::new();
        for entry in self.state.entries.iter().rev() {
            for filter in RecordFilter::ALL {
                if filter.takes(entry) {
                    *numbers.entry(filter).or_insert(0) += 1;
                }
            }
            if !fits(entry, self.filter, &needle) {
                continue;
            }
            if matching < self.limit {
                rows.push(row_of(entry, self.now));
            }
            matching += 1;
        }
        View {
            rows,
            matching,
            numbers,
        }
    }

    fn text_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.field.read(cx).text().to_owned();
        if text != self.text {
            self.text = text;
            self.limit = SHOWN_AT_ONCE;
            cx.notify();
        }
    }

    fn pick(&mut self, filter: RecordFilter, cx: &mut Context<Self>) {
        if self.filter != filter {
            self.filter = filter;
            self.limit = SHOWN_AT_ONCE;
            cx.notify();
        }
    }

    fn step_filter(&mut self, forward: bool, cx: &mut Context<Self>) {
        let options = RecordFilter::ALL;
        let at = options
            .iter()
            .position(|option| *option == self.filter)
            .unwrap_or(0);
        let to = if forward {
            (at + 1).min(options.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        self.pick(options[to], cx);
    }

    fn handle(&mut self, stop: Stop, cx: &mut Context<Self>) -> FocusHandle {
        match stop {
            Stop::Search => self.field.focus_handle(cx),
            other => self
                .handles
                .entry(other)
                .or_insert_with(|| cx.focus_handle())
                .clone(),
        }
    }

    fn stop_handle(&mut self, stop: Stop, cx: &mut Context<Self>) -> FocusHandle {
        self.order.push(stop);
        self.handle(stop, cx)
    }

    fn has_keyboard(&self, stop: Stop, window: &Window, cx: &App) -> bool {
        match stop {
            Stop::Search => self.field.focus_handle(cx).is_focused(window),
            other => self
                .handles
                .get(&other)
                .is_some_and(|handle| handle.is_focused(window)),
        }
    }

    fn focused_stop(&self, window: &Window, cx: &App) -> Option<Stop> {
        self.order
            .iter()
            .copied()
            .find(|stop| self.has_keyboard(*stop, window, cx))
    }

    fn owns_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle.is_focused(window)
            || self.field.focus_handle(cx).is_focused(window)
            || self
                .handles
                .values()
                .any(|handle| handle.is_focused(window))
    }

    fn reads(&self, window: &Window, cx: &App) -> bool {
        !self.field.focus_handle(cx).is_focused(window)
    }

    fn focus_stop(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.handle(stop, cx);
        handle.focus(window, cx);
        self.reveal = Some(stop);
        cx.notify();
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.order.len();
        if count == 0 {
            return;
        }
        let at = self
            .focused_stop(window, cx)
            .and_then(|stop| self.order.iter().position(|other| *other == stop));
        let stop = match at {
            Some(at) if forward => self.order[(at + 1) % count],
            Some(at) => self.order[(at + count - 1) % count],
            None if self.order.contains(&Stop::Back) => Stop::Back,
            None => return,
        };
        if stop == Stop::Search {
            self.field.update(cx, |field, cx| field.select_all(cx));
        }
        self.focus_stop(stop, window, cx);
    }

    fn scrolled(&self) -> impl Iterator<Item = &ScrollHandle> {
        std::iter::once(&self.scroll).chain(self.rail_shown.then_some(&self.rail_scroll))
    }

    fn scroll_by(&mut self, down: f32, cx: &mut Context<Self>) {
        for handle in self.scrolled() {
            let offset = handle.offset();
            handle.set_offset(point(offset.x, offset.y - px(down)));
        }
        cx.notify();
    }

    fn page_step(&self, window: &Window) -> f32 {
        let room = f32::from(self.scroll.bounds().size.height);
        let row = ROW_HEIGHT * theme::scale(window);
        (room - 2. * row).max(row)
    }

    fn pressed(&mut self, stop: Stop, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Close => cx.emit(RecordPageEvent::Closed),
            Act::Refresh => {
                self.focus_stop(stop, window, cx);
                cx.emit(RecordPageEvent::RefreshRequested);
            }
            Act::Copy => {
                self.focus_stop(stop, window, cx);
                cx.write_to_clipboard(ClipboardItem::new_string(self.copy_text()));
                cx.emit(RecordPageEvent::Copied);
            }
            Act::AskDelete => {
                self.delete_asked = true;
                // The question stands under the band: the keyboard goes to
                // its no, so that a second Enter deletes nothing.
                self.focus_stop(Stop::CancelDelete, window, cx);
            }
            Act::ConfirmDelete => {
                self.delete_asked = false;
                cx.emit(RecordPageEvent::DeleteRequested(self.state.of.clone()));
                self.focus_stop(Stop::Delete, window, cx);
            }
            Act::CancelDelete => {
                self.delete_asked = false;
                self.focus_stop(Stop::Delete, window, cx);
            }
            Act::Pick(filter) => {
                self.focus_stop(stop, window, cx);
                self.pick(filter, cx);
            }
            Act::Clear => {
                self.filter = RecordFilter::All;
                self.text.clear();
                self.field.update(cx, |field, cx| field.set_text("", cx));
                self.limit = SHOWN_AT_ONCE;
                self.focus_stop(Stop::Filter, window, cx);
            }
            Act::ShowOlder => {
                let handle = self.handle(stop, cx);
                handle.focus(window, cx);
                self.limit = self.limit.saturating_add(SHOWN_AT_ONCE);
            }
            Act::SealPlain => {
                self.remove_plain_asked = false;
                self.focus_stop(Stop::Back, window, cx);
                cx.emit(RecordPageEvent::SealPlainRequested);
            }
            Act::AskRemovePlain => {
                self.remove_plain_asked = true;
                // The keyboard goes to the no, as for a deletion.
                self.focus_stop(Stop::CancelRemovePlain, window, cx);
            }
            Act::ConfirmRemovePlain => {
                self.remove_plain_asked = false;
                self.focus_stop(Stop::Back, window, cx);
                cx.emit(RecordPageEvent::RemovePlainRequested);
            }
            Act::CancelRemovePlain => {
                self.remove_plain_asked = false;
                self.focus_stop(Stop::RemovePlain, window, cx);
            }
            Act::OpenVault => cx.emit(RecordPageEvent::VaultRequested),
        }
        cx.notify();
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(RecordPageEvent::Closed);
    }

    fn field_cancelled(
        &mut self,
        _: &text_field::Cancel,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        cx.emit(RecordPageEvent::Closed);
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step(true, window, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step(false, window, cx);
    }

    fn scroll_up(&mut self, _: &ScrollUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(-SCROLL_STEP * theme::scale(window), cx);
        }
    }

    fn scroll_down(&mut self, _: &ScrollDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(SCROLL_STEP * theme::scale(window), cx);
        }
    }

    fn page_up(&mut self, _: &PageUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(-self.page_step(window), cx);
        }
    }

    fn page_down(&mut self, _: &PageDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(self.page_step(window), cx);
        }
    }

    fn settle_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(stop) = self.reveal.take() {
            match self.place.get(&stop) {
                Some(0) => self.scroll.set_offset(point(px(0.), px(0.))),
                Some(block) => self.scroll.scroll_to_item(*block),
                None => {}
            }
        }
        if !self.owns_keyboard(window, cx) || self.focused_stop(window, cx).is_some() {
            return;
        }
        let handle = self.handle(Stop::Back, cx);
        window.defer(cx, move |window, cx| handle.focus(window, cx));
    }

    fn push(&mut self, blocks: &mut Vec<AnyElement>, block: impl IntoElement) {
        let index = blocks.len();
        for stop in &self.order[self.placed..] {
            self.place.insert(*stop, index);
        }
        self.placed = self.order.len();
        blocks.push(block.into_any_element());
    }

    /// An action: where the keyboard stops for it and what it does, its
    /// name for tests, its words and its tone.
    fn button(
        &mut self,
        (stop, act): (Stop, Act),
        selector: &'static str,
        label: String,
        tone: Tone,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let handle = self.stop_handle(stop, cx);
        let action = div()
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
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count <= 1 {
                        this.pressed(stop, act, window, cx);
                    }
                }),
            );
        page::button_look(action, tone, handle.is_focused(window))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(label)
    }

    /// What the page shows, in the words of the band: the pane or the
    /// host.
    pub fn title(&self) -> String {
        match &self.state.of {
            RecordFor::Pane { name, digit, .. } => {
                let pane = shown_pane(name, *digit);
                t!("record.title_pane", pane = pane).into_owned()
            }
            RecordFor::Host { profile: None, .. } => t!("record.title_local").into_owned(),
            RecordFor::Host { label, .. } => {
                t!("record.title_host", host = as_data(label)).into_owned()
            }
        }
    }

    fn band(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let readable = self.state.unavailable.is_none();
        let again = readable.then(|| {
            self.button(
                (Stop::Again, Act::Refresh),
                "record-again",
                t!("record.again").into_owned(),
                Tone::Plain,
                window,
                cx,
            )
        });
        let has_entries = readable && !self.state.entries.is_empty();
        let copy = has_entries.then(|| {
            self.button(
                (Stop::Copy, Act::Copy),
                "record-copy",
                t!("record.copy").into_owned(),
                Tone::Plain,
                window,
                cx,
            )
        });
        let delete = has_entries.then(|| {
            self.button(
                (Stop::Delete, Act::AskDelete),
                "record-delete",
                t!("record.delete").into_owned(),
                Tone::Plain,
                window,
                cx,
            )
        });
        let back = self.button(
            (Stop::Back, Act::Close),
            "record-back",
            t!("record.back").into_owned(),
            Tone::Plain,
            window,
            cx,
        );
        self.placed = self.order.len();
        let title = page::band_title(self.title()).debug_selector(|| "record-title".into());
        page::band()
            .debug_selector(|| "record-band".into())
            .child(title)
            .children(again)
            .children(copy)
            .children(delete)
            .child(back)
    }

    /// The question before deleting, with its two answers; the no first in
    /// the order of reading, and filled is neither: deleting is no next
    /// step.
    fn delete_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let question = match &self.state.of {
            RecordFor::Pane { name, digit, .. } => {
                let pane = shown_pane(name, *digit);
                t!("record.delete_question_pane", pane = pane).into_owned()
            }
            RecordFor::Host { profile: None, .. } => {
                t!("record.delete_question_local").into_owned()
            }
            RecordFor::Host { label, .. } => {
                t!("record.delete_question_host", host = as_data(label)).into_owned()
            }
        };
        let no = self.button(
            (Stop::CancelDelete, Act::CancelDelete),
            "record-delete-no",
            t!("record.delete_no").into_owned(),
            Tone::Plain,
            window,
            cx,
        );
        let yes = self.button(
            (Stop::ConfirmDelete, Act::ConfirmDelete),
            "record-delete-yes",
            t!("record.delete_yes").into_owned(),
            Tone::Plain,
            window,
            cx,
        );
        let block = block()
            .debug_selector(|| "record-delete-question".into())
            .mb(m(PAD))
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(
                said(question)
                    .text_color(rgb(TEXT))
                    .font_weight(FontWeight::BOLD),
            )
            .child(div().flex().flex_wrap().gap(m(PAD)).child(no).child(yes));
        self.push(blocks, block);
    }

    /// What the page says about the seal before the entries: a public key
    /// that was not the vault's, entries that waited or were lost, and the
    /// offer to seal or remove the plain record of before the seal.
    fn seal_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let seal = self.state.seal.clone();
        let warning = match seal.key_check {
            Some(RecordKeyCheck::Swapped) => Some(t!("record.key_swapped").into_owned()),
            Some(RecordKeyCheck::Orphaned) => Some(t!("record.key_orphaned").into_owned()),
            _ => None,
        };
        if let Some(warning) = warning {
            let warning = said(warning)
                .text_color(rgb(TEXT))
                .font_weight(FontWeight::BOLD)
                .debug_selector(|| "record-key-warning".into());
            self.push(blocks, block().mb(m(PAD)).child(warning));
        }
        if seal.waiting > 0 || seal.lost > 0 {
            let mut waiting = t!("record.waiting", count = seal.waiting).into_owned();
            if seal.lost > 0 {
                waiting.push(' ');
                waiting.push_str(&t!("record.lost", count = seal.lost));
            }
            let waiting = said(waiting)
                .text_color(rgb(TEXT))
                .debug_selector(|| "record-waiting".into());
            self.push(blocks, block().mb(m(PAD)).child(waiting));
        }
        if !seal.vault {
            let notice = said(t!("record.no_vault").into_owned())
                .text_color(rgb(TEXT))
                .font_weight(FontWeight::BOLD);
            let way = self.button(
                (Stop::Vault, Act::OpenVault),
                "record-vault",
                t!("record.no_vault_action").into_owned(),
                Tone::Primary,
                window,
                cx,
            );
            let block = block()
                .debug_selector(|| "record-no-vault".into())
                .mb(m(PAD))
                .flex()
                .flex_col()
                .gap(m(PAD_SMALL))
                .child(notice)
                .child(div().flex().child(way));
            self.push(blocks, block);
            return;
        }
        if !self.offers_plain() {
            return;
        }
        let kib = seal.plain_bytes.div_ceil(1024);
        let oldest = seal.plain_oldest.map(utc_day).unwrap_or_default();
        let newest = seal.plain_newest.map(utc_day).unwrap_or_default();
        let offer = said(
            t!(
                "record.plain_offer",
                files = seal.plain_files,
                kib = kib,
                oldest = oldest,
                newest = newest
            )
            .into_owned(),
        )
        .text_color(rgb(TEXT));
        let mut actions = div().flex().flex_wrap().gap(m(PAD));
        if self.remove_plain_asked {
            let no = self.button(
                (Stop::CancelRemovePlain, Act::CancelRemovePlain),
                "record-plain-remove-no",
                t!("record.plain_remove_no").into_owned(),
                Tone::Plain,
                window,
                cx,
            );
            let yes = self.button(
                (Stop::ConfirmRemovePlain, Act::ConfirmRemovePlain),
                "record-plain-remove-yes",
                t!("record.plain_remove_yes").into_owned(),
                Tone::Plain,
                window,
                cx,
            );
            actions = actions
                .child(said(t!("record.plain_remove_question").into_owned()).text_color(rgb(TEXT)))
                .child(no)
                .child(yes);
        } else {
            let seal_button = self.button(
                (Stop::SealPlain, Act::SealPlain),
                "record-plain-seal",
                t!("record.plain_seal").into_owned(),
                Tone::Primary,
                window,
                cx,
            );
            let remove_button = self.button(
                (Stop::RemovePlain, Act::AskRemovePlain),
                "record-plain-remove",
                t!("record.plain_remove").into_owned(),
                Tone::Plain,
                window,
                cx,
            );
            actions = actions.child(seal_button).child(remove_button);
        }
        let block = block()
            .debug_selector(|| "record-plain".into())
            .mb(m(PAD))
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(offer)
            .child(actions);
        self.push(blocks, block);
    }

    fn filter_choice(&mut self, view: &View, window: &Window, cx: &mut Context<Self>) -> Div {
        let handle = self.stop_handle(Stop::Filter, cx);
        let focused = handle.is_focused(window);
        let chosen = self.filter;
        let mut group = div()
            .track_focus(&handle)
            .key_context(CHOICE_CONTEXT)
            .on_action(cx.listener(|this, _: &Previous, _, cx| {
                this.step_filter(false, cx);
            }))
            .on_action(cx.listener(|this, _: &Next, _, cx| {
                this.step_filter(true, cx);
            }))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD_SMALL));
        for filter in RecordFilter::ALL {
            let on = filter == chosen;
            let selector = filter.selector();
            let option = div()
                .id(selector)
                .debug_selector(move || selector.into())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.pressed(Stop::Filter, Act::Pick(filter), window, cx);
                    }),
                );
            let label = div()
                .when(on, |label| label.text_color(rgb(TEXT)))
                .child(filter.label());
            let number = view.numbers.get(&filter).copied().unwrap_or(0);
            group = group.child(
                page::button_look(option, Tone::Plain, focused && on)
                    .gap(m(PAD))
                    .hover(|style| style.text_color(rgb(TEXT)))
                    .child(choice_mark(on))
                    .child(label)
                    .child(number.to_string()),
            );
        }
        group
    }

    fn search_cell(&mut self) -> Div {
        self.order.push(Stop::Search);
        div()
            .debug_selector(|| "record-search".into())
            .flex_1()
            .min_w(m(FIELD_MIN_WIDTH))
            .max_w(m(FIELD_MAX_WIDTH))
            .child(self.field.clone())
    }

    fn deleted_words(&self) -> Option<String> {
        let files = self.state.deleted?;
        Some(t!("record.deleted", count = files).into_owned())
    }

    /// The user closes what was said about deleting. `false` if nothing is.
    fn close_deleted(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(words) = self.deleted_words() else {
            return false;
        };
        closing::keep(words, cx);
        self.state.deleted = None;
        cx.notify();
        true
    }

    /// The key: closes the message of the page, or leaves the key to the
    /// window.
    fn close_message(&mut self, _: &CloseMessage, _: &mut Window, cx: &mut Context<Self>) {
        if !self.close_deleted(cx) {
            cx.propagate();
        }
    }

    fn entry_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(words) = self.deleted_words() {
            let done = said(words)
                .text_color(rgb(TEXT))
                .debug_selector(|| "record-deleted".into());
            let close = closing::control(
                "record-deleted-close".to_owned(),
                cx.listener(|this, _, _, cx| {
                    this.close_deleted(cx);
                }),
            );
            let row = closing::row(done, close);
            self.push(blocks, block().mb(m(PAD)).child(row));
        }
        let view = self.view();
        let filter = self.filter_choice(&view, window, cx);
        let search = self.search_cell();
        let controls = block()
            .debug_selector(|| "record-controls".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD))
            .child(filter)
            .child(search);
        self.push(blocks, controls);

        if self.state.entries.is_empty() {
            let empty =
                said(t!("record.empty").into_owned()).debug_selector(|| "record-empty".into());
            self.push(blocks, block().mt(m(2. * PAD)).child(empty));
            // Lines that are there and cannot be read are no empty record.
            if self.state.damaged > 0 {
                let damaged = said(t!("record.damaged", count = self.state.damaged).into_owned())
                    .debug_selector(|| "record-damaged".into());
                self.push(blocks, block().mt(m(PAD)).child(damaged));
            }
            return;
        }
        let mut count = t!(
            "record.count",
            shown = view.rows.len(),
            total = self.state.entries.len()
        )
        .into_owned();
        if !self.state.complete {
            count.push(' ');
            count.push_str(&t!("record.incomplete"));
        }
        if self.state.damaged > 0 {
            count.push(' ');
            count.push_str(&t!("record.damaged", count = self.state.damaged));
        }
        let count = div()
            .debug_selector(|| "record-count".into())
            .text_color(rgb(TEXT))
            .child(count);
        let times = div()
            .text_size(m(TEXT_SMALL))
            .child(t!("audit.times").into_owned());
        self.push(
            blocks,
            block()
                .mt(m(PAD))
                .flex()
                .flex_col()
                .child(count)
                .child(times),
        );

        if view.rows.is_empty() {
            let none = said(t!("record.none_match").into_owned())
                .debug_selector(|| "record-none-match".into());
            self.push(blocks, block().mt(m(2. * PAD)).child(none));
            let clear = self.button(
                (Stop::Clear, Act::Clear),
                "record-clear",
                t!("record.clear").into_owned(),
                Tone::Primary,
                window,
                cx,
            );
            self.push(blocks, block().mt(m(PAD)).flex().child(clear));
            return;
        }

        let with_ago = self.now.is_some();
        self.push(blocks, column_heads());
        let mut day: Option<String> = None;
        for (index, row) in view.rows.iter().enumerate() {
            if day.as_deref() != Some(row.day.as_str()) {
                self.push(blocks, day_row(index, &row.day));
                day = Some(row.day.clone());
            }
            self.push(blocks, entry_row(index, row, with_ago));
        }
        let left = view.matching - view.rows.len();
        if left > 0 {
            let more = self.button(
                (Stop::More, Act::ShowOlder),
                "record-more",
                t!("record.older", count = left.min(SHOWN_AT_ONCE)).into_owned(),
                Tone::Primary,
                window,
                cx,
            );
            self.push(blocks, block().mt(m(PAD)).flex().child(more));
        }
    }

    fn notes(&self) -> Vec<Div> {
        let what = note_block()
            .debug_selector(|| "record-what".into())
            .child(page::note_title(t!("record.what_title").into_owned()))
            .child(page::note(t!("record.what").into_owned()).text_color(rgb(TEXT)));
        let level = match self.state.level {
            Some(RecordLevel::Off) => t!("record.level_off").into_owned(),
            Some(RecordLevel::Actions) => t!("record.level_actions").into_owned(),
            Some(RecordLevel::Prompts) => t!("record.level_prompts").into_owned(),
            None => t!("record.level_unknown").into_owned(),
        };
        let waits = self.state.level_waits.then(|| {
            page::note(t!("record.level_waits").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "record-level-waits".into())
        });
        let level = note_block()
            .debug_selector(|| "record-level".into())
            .child(page::note_title(t!("record.level_title").into_owned()))
            .child(page::note(level))
            .children(waits);
        let (path, colour) = match &self.state.place {
            Some(path) => (path.display().to_string(), TEXT),
            None => (t!("record.place_unknown").into_owned(), TEXT_FAINT),
        };
        let place = note_block()
            .debug_selector(|| "record-place".into())
            .child(page::note_title(t!("record.place_title").into_owned()))
            .child(div().flex_none().text_color(rgb(colour)).child(path))
            .child(page::note(if self.state.seal.vault {
                t!("record.place").into_owned()
            } else {
                t!("record.place_plain").into_owned()
            }));
        let trust = note_block()
            .debug_selector(|| "record-trust".into())
            .child(page::note_title(t!("record.trust_title").into_owned()))
            .child(page::note(t!("record.trust").into_owned()));
        vec![what, level, place, trust, self.kept_note()]
    }

    fn note_blocks(&mut self, blocks: &mut Vec<AnyElement>, notes: Vec<Div>) {
        self.push(blocks, block().mt(m(2. * PAD)).child(page::rule()));
        for note in notes {
            let note = note.max_w(m(PROSE_WIDTH));
            self.push(blocks, block().mt(m(2. * PAD)).child(note));
        }
    }

    fn rail(&self, notes: Vec<Div>) -> Stateful<Div> {
        let notes = notes
            .into_iter()
            .enumerate()
            .map(|(index, note)| note.when(index > 0, |note| note.mt(m(PAD))));
        page::rail("record-rail")
            .debug_selector(|| "record-rail".into())
            .track_scroll(&self.rail_scroll)
            .children(notes)
    }
}

/// A pane as the sidebar shows it: its digit, where it has one, before its
/// name. The name is data (a title a program set, a branch).
pub fn shown_pane(name: &str, digit: Option<u8>) -> String {
    let name = as_data(name);
    match digit {
        Some(digit) => format!("{digit} {name}"),
        None => name,
    }
}

fn block() -> Div {
    div().flex_none().w_full().px(m(PAD))
}

fn said(text: String) -> Div {
    page::note(text).max_w(m(PROSE_WIDTH))
}

fn note_block() -> Div {
    div().flex_none().flex().flex_col().gap(m(PAD_SMALL))
}

fn table_row() -> Div {
    block().py(m(ROW_INSET)).flex().items_start().gap(m(PAD))
}

/// The cells after the time; what does not fit goes to another line under
/// the second column.
fn rest_of_row() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_x(m(PAD))
}

fn column_heads() -> Div {
    let head = |width: f32, name: String| page::cell(width).child(page::column_head(name));
    let rest = rest_of_row()
        .child(head(RESULT_COLUMN, t!("record.column_result").into_owned()))
        .child(head(TOOL_COLUMN, t!("record.column_tool").into_owned()))
        .child(
            div()
                .flex_1()
                .min_w(m(WHAT_MIN_WIDTH))
                .child(page::column_head(t!("record.column_what").into_owned())),
        );
    table_row()
        .debug_selector(|| "record-columns".into())
        .mt(m(PAD))
        .child(head(TIME_COLUMN, t!("record.column_time").into_owned()))
        .child(rest)
}

fn choice_mark(on: bool) -> Div {
    div()
        .size(m(MARK_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(rgb(if on { TEXT } else { TEXT_MUTED }))
        .rounded(m(RADIUS))
        .when(on, |mark| {
            mark.child(div().size(m(MARK_SIZE - 6.)).bg(rgb(TEXT)))
        })
}

fn day_row(index: usize, day: &str) -> Div {
    let above = if index == 0 { 0. } else { 2. * PAD };
    block()
        .debug_selector(move || format!("record-day-{index}"))
        .mt(m(above))
        .child(page::section(day.to_owned()).mt(m(0.)))
}

/// One entry: when, what came of it, which tool, what it was about (with
/// the kind of subagent, how long it took, and that a host reported it),
/// and a prompt or an answer under it where the record has one.
fn entry_row(index: usize, row: &RecordRow, with_ago: bool) -> Div {
    let time = page::cell(TIME_COLUMN)
        .whitespace_nowrap()
        .child(row.time.clone());
    let words = div()
        .flex_1()
        .min_w_0()
        .when(row.failed, |words| words.font_weight(FontWeight::BOLD))
        .child(row.result.clone());
    let result = page::cell(RESULT_COLUMN)
        .flex()
        .items_start()
        .when(row.failed, |result| result.text_color(rgb(TEXT)))
        .child(div().w(m(MARK_COLUMN)).flex_none().child(row.mark))
        .child(words);
    let tool = page::cell(TOOL_COLUMN)
        .text_color(rgb(TEXT))
        .child(row.tool.clone());
    let mut faint: Vec<String> = Vec::new();
    if let Some(agent) = &row.agent {
        faint.push(t!("record.subagent", kind = agent).into_owned());
    }
    if let Some(took) = &row.took {
        faint.push(took.clone());
    }
    if row.from_host {
        faint.push(t!("record.from_host").into_owned());
    }
    if with_ago {
        if let Some(ago) = &row.ago {
            faint.push(ago.clone());
        }
    }
    let what = div()
        .debug_selector(move || format!("record-what-{index}"))
        .flex_1()
        .min_w(m(WHAT_MIN_WIDTH))
        .flex()
        .flex_col()
        .child(div().text_color(rgb(TEXT)).child(row.what.clone()))
        .when(!faint.is_empty(), |what| {
            what.child(
                div()
                    .debug_selector(move || format!("record-about-{index}"))
                    .text_color(rgb(TEXT_FAINT))
                    .child(faint.join(" · ")),
            )
        })
        .children(row.text.clone().map(|text| {
            div()
                .debug_selector(move || format!("record-text-{index}"))
                .mt(m(PAD_SMALL))
                .child(text)
        }));
    table_row()
        .debug_selector(move || format!("record-row-{index}"))
        .child(time)
        .child(rest_of_row().child(result).child(tool).child(what))
}

impl Focusable for RecordPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for RecordPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.order.clear();
        self.place.clear();
        self.placed = 0;

        let band = self.band(window, cx);
        let mut blocks = Vec::new();
        if self.delete_asked && !self.state.entries.is_empty() {
            self.delete_block(&mut blocks, window, cx);
        }
        self.seal_blocks(&mut blocks, window, cx);
        self.kept_blocks(&mut blocks);
        match self.state.unavailable.clone() {
            // The page says why it shows nothing and offers the way to the
            // vault, where it is opened: a page that says "locked" and
            // leaves the user to find the vault is a dead end.
            _ if self.state.locked => {
                let locked = said(t!("record.locked").into_owned()).text_color(rgb(TEXT));
                let way = self.button(
                    (Stop::Vault, Act::OpenVault),
                    "record-open-vault",
                    t!("record.locked_action").into_owned(),
                    Tone::Primary,
                    window,
                    cx,
                );
                let block = block()
                    .debug_selector(|| "record-locked".into())
                    .flex()
                    .flex_col()
                    .gap(m(PAD_SMALL))
                    .child(locked)
                    .child(div().flex().child(way));
                self.push(&mut blocks, block);
            }
            Some(reason) => {
                let reason = said(reason)
                    .text_color(rgb(TEXT))
                    .debug_selector(|| "record-unavailable".into());
                self.push(&mut blocks, block().child(reason));
            }
            None => self.entry_blocks(&mut blocks, window, cx),
        }
        let notes = self.notes();
        let step = self.layout.step(window);
        self.rail_shown = step.notes_beside();
        let rail = if self.rail_shown {
            Some(self.rail(notes))
        } else {
            self.note_blocks(&mut blocks, notes);
            None
        };
        self.settle_keyboard(window, cx);

        let main = page_layout::main_part("record-main", &self.scroll, page::MAIN_MAX_WIDTH)
            .py(m(PAD))
            .children(blocks);
        let below = page_layout::body(main, rail.map(IntoElement::into_any_element));

        div()
            .debug_selector(|| "record-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::close_message))
            .on_action(cx.listener(Self::scroll_up))
            .on_action(cx.listener(Self::scroll_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .capture_action(cx.listener(Self::field_cancelled))
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                if this.owns_keyboard(window, cx) {
                    window.prevent_default();
                }
            }))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(band)
            .child(below)
            .child(self.layout.measure(step, cx))
    }
}
