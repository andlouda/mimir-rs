//! The page "Hooks": the hooks of Claude Code in Mimir's own settings file
//! and in the user's, shown whole, with Mimir's recommended set in one
//! step, and changed only when the user clicks.
//!
//! # What the page is for
//!
//! Hooks are the supported way to see what a session of Claude Code does,
//! and they run with the user's rights. So the safe way has to be the easy
//! one: the page says what is on and what is missing, sets up what Mimir
//! recommends with one click, and explains each rule beside it with a link
//! to the documentation. The rules of reading and writing are those of
//! [`mimir_core::claude_hooks`]: a file is read whole, a link or an invalid
//! file is shown and never written, and a write changes nothing but the
//! `hooks` member, keeps a backup and is one entry of the audit log. No
//! tool of the control interface reaches this page or the files.
//!
//! # The look
//!
//! Built like the other pages ([`crate::page`]): a band with the name and
//! the actions, the content from the first row on, and the notes in a rail
//! at the right (under the content in a narrow window).
//!
//! ```text
//! +----------------------------------------------------------------------+
//! | Hooks                               [Read again] [Back to the panes] |
//! +-------------------------------------------------+--------------------+
//! | Program   /opt/mimir/mimir-hook  ✓ ready        | What hooks are     |
//! | Mimir's own file ------------------------------ | ...  [Docs: Hooks] |
//! | File      ~/.local/share/mimir-rs/claude/...    |                    |
//! | State     ✓ valid                               | Hooks run with     |
//! | Start     claude --settings ...  [Copy]         | your rights        |
//! | Recommended hooks: 9 of 11 are on               | ...                |
//! | ✓ SessionStart  on                              |                    |
//! | – Stop          missing                         |                    |
//! | [Set up recommended hooks] [Remove ...]         |                    |
//! | Event  Matcher  Type  Command  Timeout  Other   |                    |
//! | Stop            command /x/y   5 s     [Edit] [Remove]               |
//! | [Add a hook]                                    |                    |
//! | Your file ------------------------------------- |                    |
//! | ...                                             |                    |
//! +-------------------------------------------------+--------------------+
//! ```
//!
//! - **State has a shape.** On is a tick, missing a dash, invalid a cross;
//!   the words say it as well. Colour comes second.
//! - **Edits are a draft.** Edit, remove and add change what the page
//!   shows; the file is written when the user saves, and the page says so
//!   until then. Setting up or removing the recommended hooks writes at
//!   once, and asks to save or discard a draft first.
//! - **What happened is said in words**, under the file it is about.
//!
//! The SSH hosts stand first, a section each (see [`host`]): where agents
//! mostly run, the hooks of Claude Code reach Mimir over the connection,
//! and the page shows and changes them through the core, with the user's
//! yes to an exact plan.
//!
//! The keyboard: Tab and Shift+Tab go through every control in the order
//! it is read (the band, then each SSH host from Set up to the answers to
//! its plan, then each file from its command to its draft,
//! with an open form where it stands, then the links of the notes), round
//! the ends; the control with the keyboard wears the frame in the colour
//! of text, and Enter or Space does what a click does. Escape leaves the
//! page; in a field of the form it closes the form, and Enter applies it.
//! Opening a form gives the keyboard to its first control, closing it
//! gives it back to where the form was opened from. A control that is
//! gone hands the keyboard to the one that stands in its place now.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    actions, div, point, prelude::*, px, rgb, AnyElement, App, ClipboardItem, Context, Div, Entity,
    EventEmitter, FocusHandle, Focusable, KeyBinding, MouseButton, MouseDownEvent, ScrollHandle,
    Stateful, Subscription, Window,
};
use mimir_core::audit::AuditSink;
use mimir_core::claude_hooks::{
    self, Change, EditError, FileState, Finding, HandlerEdit, HookRow, Invalid, Loaded, NewKind,
    Problem, ProgramState, ReadOnly, RecordingGap, Request, SaveError, Saved, Which, KNOWN_EVENTS,
};
use mimir_core::hook_program::{Checks, HookProgram};
use rust_i18n::t;
use serde_json::Value;

mod bars;
pub mod check_entry;
mod host;
pub mod line_ids;
mod record;
pub mod standing;

pub use bars::{bar_rule_text, BarChange, BarsView};
pub use host::{
    agents_text, agents_word, file_after_text, forward_text, host_checking_text, host_file_text,
    host_outcome_text, host_state_text, host_state_text_for, host_tag_text, mode_text,
    plan_socket_text, problem_text, reporting_set_up, sender_text, HooksTag, HostOutcome, HostView,
};
pub use record::{record_level_text, three_switches_text};

use crate::closing::{self, CloseMessage};
use crate::page::{self, Tone};
use crate::page_layout::{self, LaidOut, PageLayout};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    m, AgentState, INDENT, MONO_FONT, PAD, PAD_SMALL, ROW_HEIGHT, SURFACE_RAISED, TEXT, TEXT_FAINT,
    TEXT_LINE, TEXT_MUTED, TEXT_SIZE,
};

actions!(
    hooks_page,
    [
        /// Leaves the page for the panes.
        Close,
        /// Gives the keyboard to the next control.
        FocusNext,
        /// Gives the keyboard to the one before.
        FocusPrevious,
        /// Does what a click on the control with the keyboard does.
        Press,
    ]
);

const KEY_CONTEXT: &str = "HooksPage";
/// A control of the page: Enter and Space press it.
const CONTROL_CONTEXT: &str = "HooksControl";

/// The pages of the documentation of Claude Code the page links to, by a
/// short name and their address.
pub const DOCS: [(&str, &str); 8] = [
    ("hooks", "https://code.claude.com/docs/en/hooks"),
    ("settings", "https://code.claude.com/docs/en/settings"),
    (
        "cli-reference",
        "https://code.claude.com/docs/en/cli-reference",
    ),
    ("sessions", "https://code.claude.com/docs/en/sessions"),
    ("env-vars", "https://code.claude.com/docs/en/env-vars"),
    (
        "cross-session-messaging",
        "https://code.claude.com/docs/en/cross-session-messaging",
    ),
    // Where the walls are that the checking hook is not.
    ("permissions", "https://code.claude.com/docs/en/permissions"),
    ("sandboxing", "https://code.claude.com/docs/en/sandboxing"),
];

/// The notes in the rail: the key of the title, the key of the text and
/// the pages of the documentation each one links to.
const NOTES: [(&str, &str, &[&str]); 10] = [
    (
        "hooks.note_what_title",
        "hooks.note_what",
        &["hooks", "sessions"],
    ),
    ("hooks.note_rights_title", "hooks.note_rights", &["hooks"]),
    ("hooks.note_fast_title", "hooks.note_fast", &["hooks"]),
    ("hooks.note_block_title", "hooks.note_block", &["hooks"]),
    (
        "hooks.note_sources_title",
        "hooks.note_sources",
        &["settings"],
    ),
    (
        "hooks.note_managed_title",
        "hooks.note_managed",
        &["settings"],
    ),
    ("hooks.note_backup_title", "hooks.note_backup", &[]),
    (
        "hooks.note_own_title",
        "hooks.note_own",
        &["cli-reference", "settings"],
    ),
    (
        "hooks.note_more_title",
        "hooks.note_more",
        &["env-vars", "cross-session-messaging"],
    ),
    // The checking hook: a guard rail, and where the walls are
    // ("Hooks prüfen (PreToolUse)").
    (
        "hooks.note_check_title",
        "hooks.note_check",
        &["permissions", "sandboxing"],
    ),
];

/// The marks of a state: a tick for on and valid, a dash for missing, a
/// cross for invalid and for an error, a dot for what is only unknown.
pub const ON_MARK: &str = AgentState::Done.mark();
pub const MISSING_MARK: &str = "\u{2013}";
pub const FAILED_MARK: &str = AgentState::Failed.mark();
pub const KEPT_MARK: &str = "\u{00b7}";

/// The first column of the rows that name a thing and give its value: 14
/// cells; the longest name, "Weiterleitung", has 13.
const NAME_COLUMN: f32 = INDENT * 7.;
/// Between two columns: two cells.
const COLUMN_GAP: f32 = INDENT;
/// Above and below the text of a row, so that a row with one line of text
/// is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
/// The columns of the table of hooks: the event (20 cells, the longest
/// name has 18), the matcher, the type ("command" has 7), the timeout and
/// the other fields. The command takes the room that is left.
const EVENT_COLUMN: f32 = INDENT * 10.;
const MATCHER_COLUMN: f32 = INDENT * 6.;
const TYPE_COLUMN: f32 = INDENT * 4.;
const TIMEOUT_COLUMN: f32 = INDENT * 5.;
const OTHER_COLUMN: f32 = INDENT * 8.;
/// The least room of the command: where the window has less beside the
/// columns before it, the command and the columns after it go on in the
/// next line, in the head as in every row, so that a column never narrows
/// to a letter and heads never run into each other.
const TARGET_LEAST: f32 = INDENT * 12.;
/// Room for the actions of a row ("Edit", "Remove"; the longest words of
/// both languages), also in rows and the head without them, so that the
/// columns stand one under the other.
const ACTIONS_COLUMN: f32 = INDENT * 11.;
/// How wide a field of the form gets at most: 40 cells.
const FIELD_WIDTH: f32 = INDENT * 20.;
/// Below this a field is no place to write in: the name, the field and the
/// action beside it go under each other instead.
const FIELD_LEAST: f32 = 200.;
/// How wide a sentence that explains gets at most, in the main part as in
/// the rail: about 64 characters, as on the other pages.
pub const PROSE_WIDTH: f32 = INDENT * 32.;

/// Registers the key binding of the page and those of its fields. They
/// only apply while the page has the keyboard.
pub fn init(cx: &mut App) {
    text_field::init(cx);
    cx.bind_keys([
        // In a field Escape and Enter are the field's own: they close and
        // apply the form.
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        // Not for the page as a whole: a field takes spaces.
        KeyBinding::new("enter", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("space", Press, Some(CONTROL_CONTEXT)),
    ]);
    cx.bind_keys(page_layout::keys(KEY_CONTEXT));
}

/// What the page works with; its owner fills it in.
#[derive(Clone, Default)]
pub struct HooksSetup {
    /// Mimir's own settings file for Claude Code, if its place is known.
    pub mimir_file: Option<PathBuf>,
    /// The user's `~/.claude/settings.json`, if the home is known.
    pub user_file: Option<PathBuf>,
    /// Where Mimir's hook is: beside the program that runs.
    pub hook_program: Option<PathBuf>,
    /// What that program is, held against what was installed
    /// ([`crate::hook_watch`]); `None` until somebody looked.
    pub compared: Option<HookProgram>,
    /// It was another file between two looks, in this run, and is as
    /// installed again.
    pub put_back: bool,
    /// The audit log. Without it nothing is written.
    pub audit: Option<Arc<dyn AuditSink>>,
}

/// What the page asks of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HooksPageEvent {
    /// The user wants back to the panes.
    Closed,
    /// The user wants a page of the documentation, in the program the
    /// system has for the web.
    LinkChosen(String),
    /// The user wants everything about the SSH hosts read again.
    HostsReadRequested,
    /// The user wants the settings file on the host of this profile read
    /// again.
    HostReadRequested { profile: String },
    /// The user wants to see what a setup or a removal on the host of this
    /// profile would write. Nothing is written for it.
    HostPlanRequested {
        profile: String,
        change: mimir_proto::HostHooksChange,
    },
    /// The user's yes to the plan with this token, the one the page showed.
    HostApplyRequested { profile: String, plan: String },
    /// The user does not want the plan for this profile.
    HostPlanDropped { profile: String },
    /// The user closes what the last setup or removal on the host of this
    /// profile came to. Nothing on the host changes.
    HostOutcomeClosed { profile: String },
    /// The user chose the level of the record of the agents
    /// ("Aufzeichnung der Agenten") of the host of this profile, or with
    /// `None` of this machine. Prompts only after the yes to the warning.
    RecordLevelChosen {
        profile: Option<String>,
        level: mimir_proto::RecordLevel,
    },
    /// The user wants to see the record of the host of this profile, or
    /// with `None` of this machine.
    RecordRequested { profile: Option<String> },
    /// The user changes the bar lists of the checking hook. The gate does
    /// it, and says what holds afterwards ([`HooksPage::set_bars`]).
    Bars(BarChange),
}

/// What the page says after an action on a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The file was written; the old one is kept here, if there was one.
    Saved { backup: Option<PathBuf> },
    /// Checking was taken out and the file went with it: Mimir had made it
    /// for its entries, and it held nothing else.
    FileRemoved,
    /// The file holds these hooks already.
    Unchanged,
    /// A draft has to be saved or discarded before the recommended hooks
    /// are set up or removed.
    SaveFirst,
    /// There is no audit log in this run, so nothing is written.
    NoAudit,
    /// The place of Mimir's hook is not known in this run.
    NoProgram,
    /// The bar list that holds has more rules than an entry can name, and it
    /// is never shortened.
    BarNotWhole,
    /// The change could not be made to the hooks.
    Edit(EditError),
    /// The file was not written.
    Save(SaveError),
}

/// One file as the page shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct FileView {
    pub which: Which,
    /// As it was read last.
    pub loaded: Loaded,
    /// The hooks as the user is changing them; what was read until then.
    pub draft: Value,
    /// What the last action on this file came to.
    pub outcome: Option<Outcome>,
}

impl FileView {
    fn read(which: Which, path: &Path) -> Self {
        let loaded = claude_hooks::load(path);
        Self {
            which,
            draft: loaded.hooks.clone(),
            loaded,
            outcome: None,
        }
    }

    /// Whether the draft differs from the file.
    pub fn dirty(&self) -> bool {
        self.draft != self.loaded.hooks
    }
}

/// The form that is open, if one is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// One handler is being changed.
    Edit {
        which: Which,
        event: String,
        group: usize,
        handler: usize,
        kind: Option<String>,
    },
    /// A new handler is being made.
    Add {
        which: Which,
        event: Option<&'static str>,
        kind: NewKind,
    },
}

impl Form {
    fn which(&self) -> Which {
        match self {
            Form::Edit { which, .. } | Form::Add { which, .. } => *which,
        }
    }
}

/// The fields of the form.
struct Fields {
    matcher: Entity<TextField>,
    target: Entity<TextField>,
    timeout: Entity<TextField>,
}

/// The types a new hook can have, in the order they are offered.
const KINDS: [(NewKind, &str); 2] = [(NewKind::Command, "command"), (NewKind::Http, "http")];

/// A control of the page: a place in the order of Tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    Again,
    Back,
    /// Copies the command that starts Claude Code with Mimir's own file.
    Copy,
    SetUp(Which),
    RemoveRecommended(Which),
    /// Sets the checking hook of a file up, or takes it out where it is
    /// on ("Hooks prüfen (PreToolUse)").
    Checking(Which),
    /// The actions of a row of the table.
    Edit(Which, usize),
    Delete(Which, usize),
    /// The choices of the form for a new hook: an event, a type (by its
    /// place in [`KINDS`]).
    Event(&'static str),
    Kind(usize),
    /// The fields of the form; they have their own focus handles.
    Matcher,
    Target,
    Timeout,
    Apply,
    Cancel,
    Add(Which),
    Save(Which),
    Discard(Which),
    /// A link of a note: the number of the note and the page.
    Doc(usize, &'static str),
    /// The actions of the section of an SSH host, by its place: set up,
    /// remove, read again, and the yes and the no to a plan.
    HostSetUp(usize),
    HostRemove(usize),
    HostRead(usize),
    HostConfirm(usize),
    HostCancel(usize),
    /// The level of the record of a host (by its place) or, with `None`,
    /// of this machine; the yes and the no to the warning before prompts
    /// are recorded; and the way to the record.
    RecordLevel(Option<usize>, mimir_proto::RecordLevel),
    RecordConfirm(Option<usize>),
    RecordCancel(Option<usize>),
    RecordView(Option<usize>),
    /// Writes the recording entries of a file of this machine anew, at the
    /// level that was chosen.
    RecordInForce(Which),
    /// The user's bar lists.
    Bar(bars::BarStop),
}

/// The controls of the frame being built, in the order they are read,
/// and where they stand.
#[derive(Default)]
struct TabStops {
    /// The controls of the shown frame, in the order of Tab.
    order: Vec<Stop>,
    /// The focus handles of every control that was ever shown; those of
    /// the fields are the fields' own.
    handles: HashMap<Stop, FocusHandle>,
    /// The control that had the keyboard when the frame was begun.
    focused: Option<Stop>,
    /// The block each control stands in: in the rail or in the main part,
    /// and which child of it.
    place: HashMap<Stop, (bool, usize)>,
    /// How many controls of `order` have their block already.
    placed: usize,
    /// The names of the sections, each with the block it starts with.
    sections: Vec<(String, usize)>,
}

impl TabStops {
    /// Starts a new frame.
    fn begin(&mut self, window: &Window) {
        self.order.clear();
        self.place.clear();
        self.placed = 0;
        self.sections.clear();
        self.focused = self
            .handles
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(stop, _)| *stop);
    }

    /// A control takes the next place in the order of Tab. Its focus
    /// handle, and whether it has the keyboard.
    fn take(&mut self, stop: Stop, cx: &App) -> (FocusHandle, bool) {
        self.order.push(stop);
        let handle = self
            .handles
            .entry(stop)
            .or_insert_with(|| cx.focus_handle())
            .clone();
        (handle, self.focused == Some(stop))
    }

    /// The controls taken until now stand in no block: those of the band,
    /// which is always in view.
    fn unplaced(&mut self) {
        self.placed = self.order.len();
    }

    /// A section of the main part starts here: its name, found under this
    /// selector.
    fn section(&mut self, blocks: &mut Vec<AnyElement>, title: String, selector: String) {
        self.sections.push((title.clone(), blocks.len()));
        // The first one stands right under the band.
        let first = blocks.is_empty();
        let title = page::section(title)
            .when(first, |title| {
                title.mt(m(crate::page_parts::FIRST_SECTION_GAP))
            })
            .debug_selector(move || selector);
        self.push(blocks, false, title);
    }

    /// Adds a block to the main part or to the rail. The controls taken
    /// since the last block are in this one.
    fn push(&mut self, blocks: &mut Vec<AnyElement>, rail: bool, block: impl IntoElement) {
        let index = blocks.len();
        for stop in &self.order[self.placed..] {
            self.place.insert(*stop, (rail, index));
        }
        self.placed = self.order.len();
        blocks.push(block.into_any_element());
    }

    /// The control of the shown frame that has the keyboard, with its
    /// place in the order.
    fn focused_in_order(&self, window: &Window) -> Option<(usize, Stop)> {
        self.order.iter().copied().enumerate().find(|(_, stop)| {
            self.handles
                .get(stop)
                .is_some_and(|handle| handle.is_focused(window))
        })
    }

    /// Whether the keyboard is on a control of this page, shown or not.
    fn owns_keyboard(&self, window: &Window) -> bool {
        self.handles
            .values()
            .any(|handle| handle.is_focused(window))
    }
}

pub struct HooksPage {
    setup: HooksSetup,
    /// Mimir's file first, then the user's; only those whose place is
    /// known.
    files: Vec<FileView>,
    /// Whether Mimir's hook is there, as of the last reading.
    program: Option<ProgramState>,
    form: Option<Form>,
    /// Why the form could not be applied.
    form_error: Option<EditError>,
    fields: Fields,
    _field_events: Vec<Subscription>,
    scroll: ScrollHandle,
    /// How the page is laid out at the width it has.
    layout: PageLayout,
    rail_scroll: ScrollHandle,
    focus_handle: FocusHandle,
    stops: TabStops,
    /// Where the keyboard goes once the frame is built: into a form that
    /// opened, back to where a closed one was opened from.
    want: Option<Stop>,
    /// The control to bring into view once the frame is built.
    reveal: Option<Stop>,
    /// The place in the order of Tab of the control that had the keyboard
    /// last: the one standing there takes it if that control is gone.
    last_at: Option<usize>,
    /// The SSH hosts, as the owner handed them over.
    hosts: Vec<HostView>,
    /// What the sections of the hosts showed in the last frame, by place.
    shown_hosts: Vec<host::ShownHost>,
    /// The level of the record of the agents on this machine, as the core
    /// said it: the recommended setup writes its entries along.
    record_level: mimir_proto::RecordLevel,
    /// What the store says of that level where it is not followed: an
    /// entry without a seal that can be read (`RecordStatus::local_stored`).
    record_stored: Option<mimir_proto::RecordLevel>,
    /// Where the warning before recording prompts stands: a host by its
    /// place, or with `None` this machine.
    record_pending: Option<Option<usize>>,
    /// The part about bar lists.
    bars: bars::BarsPart,
}

impl EventEmitter<HooksPageEvent> for HooksPage {}

impl LaidOut for HooksPage {
    fn page_layout(&mut self) -> &mut PageLayout {
        &mut self.layout
    }
}

/// The files of a setup, read now.
fn read_files(setup: &HooksSetup) -> Vec<FileView> {
    [
        (Which::Mimir, setup.mimir_file.as_ref()),
        (Which::User, setup.user_file.as_ref()),
    ]
    .into_iter()
    .filter_map(|(which, path)| path.map(|path| FileView::read(which, path)))
    .collect()
}

/// Whether any of Mimir's reporting hooks is set up for the panes of this
/// machine, in Mimir's own settings file or in the user's, read now:
/// `Some(false)` where the files were read and neither holds one, `None`
/// where the place of Mimir's hook or of both files is not known. With
/// `Some(false)` no event can arrive, whatever the core serves
/// ([`HooksTag::decide`]).
pub fn local_reporting_set_up(setup: &HooksSetup) -> Option<bool> {
    let command = claude_hooks::hook_command(setup.hook_program.as_deref()?);
    let mut read = false;
    for path in [&setup.mimir_file, &setup.user_file].into_iter().flatten() {
        read = true;
        let loaded = claude_hooks::load(path);
        if claude_hooks::status(&loaded.hooks, &command)
            .iter()
            .any(|(_, on)| *on)
        {
            return Some(true);
        }
    }
    read.then_some(false)
}

/// Whether this level of the record does not hold yet for the panes of this
/// machine: Mimir's hooks stand in one of the two files, read now, and send
/// less than it says ([`claude_hooks::recording_gap`]).
pub fn local_record_waits(setup: &HooksSetup, level: mimir_proto::RecordLevel) -> bool {
    let Some(program) = setup.hook_program.as_deref() else {
        return false;
    };
    let files = [&setup.mimir_file, &setup.user_file];
    files.into_iter().flatten().any(|path| {
        let hooks = claude_hooks::load(path).hooks;
        let gap = claude_hooks::recording_gap(&hooks, program, level);
        gap == Some(RecordingGap::SendsLess)
    })
}

/// Milliseconds since the Unix epoch, for the audit log.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// What a file is called in the names for tests.
fn tag(which: Which) -> &'static str {
    match which {
        Which::Mimir => "mimir",
        Which::User => "user",
    }
}

impl HooksPage {
    pub fn new(setup: HooksSetup, cx: &mut Context<Self>) -> Self {
        let matcher = cx.new(TextField::new);
        let target = cx.new(TextField::new);
        let timeout = cx.new(TextField::new);
        let field_events = [&matcher, &target, &timeout]
            .into_iter()
            .map(|field| {
                cx.subscribe(
                    field,
                    |this: &mut Self, _, event: &TextFieldEvent, cx| match event {
                        TextFieldEvent::Submitted => this.apply_form(cx),
                        TextFieldEvent::Cancelled => this.cancel_form(cx),
                        TextFieldEvent::Changed => {}
                    },
                )
            })
            .collect();
        let mut stops = TabStops::default();
        for (stop, field) in [
            (Stop::Matcher, &matcher),
            (Stop::Target, &target),
            (Stop::Timeout, &timeout),
        ] {
            stops.handles.insert(stop, field.focus_handle(cx));
        }
        let bars = bars::BarsPart::new(&mut stops, cx);
        let files = read_files(&setup);
        let program = setup
            .hook_program
            .as_deref()
            .map(claude_hooks::program_state);
        let scroll = ScrollHandle::new();
        Self {
            setup,
            files,
            program,
            form: None,
            bars,
            form_error: None,
            fields: Fields {
                matcher,
                target,
                timeout,
            },
            _field_events: field_events,
            layout: PageLayout::new(&scroll),
            scroll,
            rail_scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            stops,
            want: None,
            reveal: None,
            last_at: None,
            hosts: Vec::new(),
            shown_hosts: Vec::new(),
            record_level: mimir_proto::RecordLevel::default(),
            record_stored: None,
            record_pending: None,
        }
    }

    /// Reads both files again. A draft is dropped: it was made against
    /// what was read before.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.files = read_files(&self.setup);
        self.program = self
            .setup
            .hook_program
            .as_deref()
            .map(claude_hooks::program_state);
        self.form = None;
        self.form_error = None;
        cx.notify();
    }

    /// Replaces what the page works with and reads the files again.
    pub fn set_setup(&mut self, setup: HooksSetup, cx: &mut Context<Self>) {
        self.setup = setup;
        self.reload(cx);
    }

    /// What the program of the hook is now. The files stay as they were
    /// read, and a draft stays.
    pub fn set_compared(&mut self, program: HookProgram, put_back: bool, cx: &mut Context<Self>) {
        if self.setup.compared != Some(program) || self.setup.put_back != put_back {
            self.setup.compared = Some(program);
            self.setup.put_back = put_back;
            cx.notify();
        }
    }

    /// Whether a checking hook that is set up here checks at all: not where
    /// its program is not the one that was installed.
    fn program_checks(&self) -> Checks {
        self.setup
            .compared
            .map_or(Checks::Compared, HookProgram::checks)
    }

    /// A file as the page shows it, if its place is known.
    pub fn file(&self, which: Which) -> Option<&FileView> {
        self.files.iter().find(|file| file.which == which)
    }

    fn file_mut(&mut self, which: Which) -> Option<&mut FileView> {
        self.files.iter_mut().find(|file| file.which == which)
    }

    /// The rows of the table of a file, from its draft.
    pub fn rows(&self, which: Which) -> Vec<HookRow> {
        self.file(which)
            .map(|file| claude_hooks::rows(&file.draft))
            .unwrap_or_default()
    }

    /// The command of Mimir's hook, if its place is known.
    pub fn hook_command(&self) -> Option<String> {
        self.setup
            .hook_program
            .as_deref()
            .map(claude_hooks::hook_command)
    }

    /// For every recommended event of a file whether Mimir's hook is on
    /// there; empty if the place of the hook is not known.
    pub fn status(&self, which: Which) -> Vec<(&'static str, bool)> {
        match (self.file(which), self.hook_command()) {
            (Some(file), Some(command)) => claude_hooks::status(&file.loaded.hooks, &command),
            _ => Vec::new(),
        }
    }

    /// The form that is open.
    pub fn form(&self) -> Option<&Form> {
        self.form.as_ref()
    }

    /// Why the form could not be applied.
    pub fn form_error(&self) -> Option<EditError> {
        self.form_error
    }

    /// The kind of control that has the keyboard, in a fixed word; `None`
    /// where no control of the page has it. For the test interface, which
    /// moves the keyboard with real keys and has to see where it is.
    pub fn keyboard_on(&self, window: &Window) -> Option<&'static str> {
        let (_, stop) = self.stops.focused_in_order(window)?;
        Some(match stop {
            Stop::Again => "again",
            Stop::Back => "back",
            Stop::HostSetUp(_) => "host_set_up",
            Stop::HostRemove(_) => "host_remove",
            Stop::HostRead(_) => "host_read",
            Stop::HostConfirm(_) => "host_confirm",
            Stop::HostCancel(_) => "host_cancel",
            Stop::RecordLevel(..) => "record_level",
            Stop::RecordConfirm(_) => "record_confirm",
            Stop::RecordCancel(_) => "record_cancel",
            Stop::RecordView(_) => "record_view",
            _ => "other",
        })
    }

    /// The fields of the form: the matcher, the command or address, and
    /// the timeout.
    pub fn fields(&self) -> [Entity<TextField>; 3] {
        [
            self.fields.matcher.clone(),
            self.fields.target.clone(),
            self.fields.timeout.clone(),
        ]
    }

    fn tell(&mut self, which: Which, outcome: Outcome, cx: &mut Context<Self>) {
        if let Some(file) = self.file_mut(which) {
            file.outcome = Some(outcome);
        }
        cx.notify();
    }

    /// The user closes what the page says came of an action on a file.
    fn close_outcome(&mut self, which: Which, cx: &mut Context<Self>) {
        let outcome = self.file_mut(which).and_then(|file| file.outcome.take());
        if let Some(outcome) = outcome {
            closing::keep(outcome_text(&outcome), cx);
            cx.notify();
        }
    }

    /// The same for a host. Its owner keeps the outcome.
    fn close_host_outcome(&mut self, profile: &str, cx: &mut Context<Self>) {
        let host = self.hosts.iter().find(|host| host.hooks.profile == profile);
        if let Some(outcome) = host.and_then(|host| host.outcome.as_ref()) {
            closing::keep(host::host_outcome_text(outcome), cx);
            let profile = profile.to_owned();
            cx.emit(HooksPageEvent::HostOutcomeClosed { profile });
        }
    }

    /// The key: closes the first such message of the page, or leaves the
    /// key to the window.
    fn close_message(&mut self, _: &CloseMessage, _: &mut Window, cx: &mut Context<Self>) {
        let file = self.files.iter().find(|file| file.outcome.is_some());
        let host = self.hosts.iter().find(|host| host.outcome.is_some());
        if let Some(which) = file.map(|file| file.which) {
            self.close_outcome(which, cx);
        } else if let Some(profile) = host.map(|host| host.hooks.profile.clone()) {
            self.close_host_outcome(&profile, cx);
        } else {
            cx.propagate();
        }
    }

    /// The level of the record of the agents on this machine, as the core
    /// says it: what the next recommended setup writes along.
    pub fn set_record_level(&mut self, level: mimir_proto::RecordLevel, cx: &mut Context<Self>) {
        if self.record_level != level {
            self.record_level = level;
            cx.notify();
        }
    }

    /// What the store says of the level of this machine where the core
    /// does not follow it, because no seal that can be read vouches for
    /// it; `None` where the stored level is the one that holds.
    pub fn set_record_stored(
        &mut self,
        stored: Option<mimir_proto::RecordLevel>,
        cx: &mut Context<Self>,
    ) {
        if self.record_stored != stored {
            self.record_stored = stored;
            cx.notify();
        }
    }

    /// The level of the record the next recommended setup writes.
    pub fn record_level(&self) -> mimir_proto::RecordLevel {
        self.record_level
    }

    /// Sets up Mimir's recommended hooks in a file, and writes it.
    pub fn set_up_recommended(&mut self, which: Which, cx: &mut Context<Self>) {
        self.recommended(which, true, cx);
    }

    /// Removes Mimir's recommended hooks from a file, and writes it.
    pub fn remove_recommended(&mut self, which: Which, cx: &mut Context<Self>) {
        self.recommended(which, false, cx);
    }

    fn recommended(&mut self, which: Which, on: bool, cx: &mut Context<Self>) {
        let Some(command) = self.hook_command() else {
            self.tell(which, Outcome::NoProgram, cx);
            return;
        };
        let Some(file) = self.file(which) else {
            return;
        };
        if file.dirty() {
            self.tell(which, Outcome::SaveFirst, cx);
            return;
        }
        // The record of the agents comes and goes with the recommended
        // hooks, at the level of this machine ("Aufzeichnung der Agenten").
        let program = self.setup.hook_program.clone();
        let level = self.record_level;
        let (changed, change) = if on {
            (
                claude_hooks::add_recommended(&file.loaded.hooks, &command).and_then(|hooks| {
                    match &program {
                        Some(program) => claude_hooks::add_recording(&hooks, program, level),
                        None => Ok(hooks),
                    }
                }),
                Change::RecommendedOn,
            )
        } else {
            let hooks = claude_hooks::remove_recommended(&file.loaded.hooks, &command);
            let hooks = match &program {
                Some(program) => claude_hooks::remove_recording(&hooks, program),
                None => hooks,
            };
            (Ok(hooks), Change::RecommendedOff)
        };
        match changed {
            Ok(hooks) => self.write(which, &hooks, change, cx),
            Err(error) => self.tell(which, Outcome::Edit(error), cx),
        }
    }

    /// Whether removing the recommended hooks from a file would take
    /// anything out of it, as it was read: Mimir's reporting hooks or its
    /// recording entries. Where it would not, the page does not offer it.
    pub fn has_recommended(&self, which: Which) -> bool {
        let (Some(file), Some(command)) = (self.file(which), self.hook_command()) else {
            return false;
        };
        let hooks = &file.loaded.hooks;
        let removed = claude_hooks::remove_recommended(hooks, &command);
        let removed = match &self.setup.hook_program {
            Some(program) => claude_hooks::remove_recording(&removed, program),
            None => removed,
        };
        removed != *hooks
    }

    /// The command of Mimir's checking hook for the mode that holds on this
    /// machine, if the place of its program is known and an entry can hold
    /// the bar list whole.
    pub fn check_command(&self) -> Option<String> {
        let program = self.setup.hook_program.as_deref()?;
        claude_hooks::check_command_with(program, self.bars.local_bar())
    }

    /// The same without a list, by which an entry with any list is found and
    /// taken out.
    fn check_command_without_bar(&self) -> Option<String> {
        let program = self.setup.hook_program.as_deref()?;
        Some(claude_hooks::check_command(program))
    }

    /// Whether Mimir's checking hook is in a file for another mode than the
    /// one that holds: with a bar list it should not have, or without the
    /// one it should. Not said while the vault is locked: the mode comes
    /// back with it.
    pub fn checking_differs(&self, which: Which) -> bool {
        !self.bars.waits() && !self.checking_on(which) && self.checking_with_any_bar(which)
    }

    fn checking_with_any_bar(&self, which: Which) -> bool {
        match (self.file(which), self.check_command_without_bar()) {
            (Some(file), Some(command)) => {
                claude_hooks::is_checking_on_with_any_bar(&file.loaded.hooks, &command)
            }
            _ => false,
        }
    }

    /// Whether Mimir's checking hook is in a file, as it was read.
    pub fn checking_on(&self, which: Which) -> bool {
        match (self.file(which), self.check_command()) {
            (Some(file), Some(command)) => {
                claude_hooks::is_checking_on(&file.loaded.hooks, &command)
                    || (self.bars.waits() && self.checking_with_any_bar(which))
            }
            _ => false,
        }
    }

    /// Whether Mimir's checking hook is in a file while no entry can hold the
    /// bar list that applies: it cannot be set up anew then, and is offered to
    /// be taken out (`docs/SPEC.md`: "Herausnehmen geht immer"; finding H2.1 of
    /// the review of the fixes of 25 December 2026).
    fn checking_only_goes(&self, which: Which) -> bool {
        self.check_command().is_none() && self.checking_with_any_bar(which)
    }

    /// How the checking hook of a file stands, in words, with its mark. An
    /// entry for another mode or bar list than the one that holds runs all
    /// the same, so it is not "off".
    pub fn checking_text(&self, which: Which) -> (&'static str, String) {
        let checking = self.checking_on(which);
        let there = checking || self.checking_with_any_bar(which);
        // An entry whose program is not Mimir's any more checks nothing.
        match (there, self.program_checks()) {
            (false, _) => (MISSING_MARK, t!("hooks.checking_off").into_owned()),
            (true, _) if self.switched_off() => {
                (FAILED_MARK, t!("hooks.switched_off_here").into_owned())
            }
            (true, Checks::No) => (
                FAILED_MARK,
                t!("hooks.checking_off_by_program").into_owned(),
            ),
            (true, _) if !checking => (FAILED_MARK, t!("hooks.checking_old_entry").into_owned()),
            (true, Checks::Compared) => (ON_MARK, t!("hooks.checking_on").into_owned()),
            (true, Checks::NotCompared) => {
                (ON_MARK, t!("hooks.checking_on_not_compared").into_owned())
            }
        }
    }

    /// Whether calls are checked by the hook of this file: it is set up, and
    /// its program is the one that was installed, or one nobody can
    /// compare.
    pub fn checks_here(&self, which: Which) -> bool {
        self.checking_on(which) && self.program_checks().is_on() && !self.switched_off()
    }

    /// Whether a settings file of this machine switches every hook off. In
    /// whichever of the files it stands: which of two files counts for
    /// Claude Code is not held against each other here.
    pub fn switched_off(&self) -> bool {
        self.files.iter().any(|file| file.loaded.switched_off())
    }

    /// Sets Mimir's checking hook and its rules for permissions up in a
    /// file (`on`), or takes both out, and writes it at once, as the
    /// recommended hooks are written.
    pub fn set_checking(&mut self, which: Which, on: bool, cx: &mut Context<Self>) {
        let Some(without_bar) = self.check_command_without_bar() else {
            self.tell(which, Outcome::NoProgram, cx);
            return;
        };
        let command = if on {
            let Some(command) = self.check_command() else {
                self.tell(which, Outcome::BarNotWhole, cx);
                return;
            };
            command
        } else {
            without_bar
        };
        let Some(audit) = self.setup.audit.clone() else {
            self.tell(which, Outcome::NoAudit, cx);
            return;
        };
        let Some(file) = self.file(which) else {
            return;
        };
        if file.dirty() {
            self.tell(which, Outcome::SaveFirst, cx);
            return;
        }
        let request = Request {
            which,
            change: if on {
                Change::CheckingOn
            } else {
                Change::CheckingOff
            },
            time: now(),
        };
        let path = file.loaded.path.clone();
        let had_file = file.loaded.seen.bytes().is_some();
        let result =
            claude_hooks::save_checking(&path, &file.loaded.seen, on, &command, request, &*audit);
        let mut outcome = match result {
            Ok(Saved::Written) => Outcome::Saved {
                backup: had_file.then(|| claude_hooks::backup_path(&path)),
            },
            Ok(Saved::Unchanged) => Outcome::Unchanged,
            Err(error) => Outcome::Save(error),
        };
        if matches!(outcome, Outcome::Saved { .. } | Outcome::Unchanged) {
            if let Some(file) = self.file_mut(which) {
                // What is on the disk now is what the page shows.
                *file = FileView::read(which, &path);
                // The core deletes a file only here, and only one it made.
                let gone = file.loaded.state == FileState::Missing;
                if !on && gone && matches!(outcome, Outcome::Saved { .. }) {
                    outcome = Outcome::FileRemoved;
                }
            }
        }
        self.tell(which, outcome, cx);
    }

    /// Writes the draft of a file.
    pub fn save(&mut self, which: Which, cx: &mut Context<Self>) {
        let Some(hooks) = self.file(which).map(|file| file.draft.clone()) else {
            return;
        };
        self.write(which, &hooks, Change::Written, cx);
        if self.file(which).is_some_and(|file| !file.dirty()) {
            // Save and Discard are gone with the draft.
            self.want = Some(Stop::Add(which));
        }
    }

    /// Writes hooks into a file, as the user asked, and reads it again.
    fn write(&mut self, which: Which, hooks: &Value, change: Change, cx: &mut Context<Self>) {
        let Some(audit) = self.setup.audit.clone() else {
            self.tell(which, Outcome::NoAudit, cx);
            return;
        };
        let Some(file) = self.file(which) else {
            return;
        };
        let request = Request {
            which,
            change,
            time: now(),
        };
        let path = file.loaded.path.clone();
        let had_file = file.loaded.seen.bytes().is_some();
        let result = claude_hooks::save(&path, &file.loaded.seen, hooks, request, &*audit);
        let outcome = match result {
            Ok(Saved::Written) => Outcome::Saved {
                backup: had_file.then(|| claude_hooks::backup_path(&path)),
            },
            Ok(Saved::Unchanged) => Outcome::Unchanged,
            Err(error) => Outcome::Save(error),
        };
        let done = matches!(outcome, Outcome::Saved { .. } | Outcome::Unchanged);
        if done {
            if self.form.as_ref().is_some_and(|form| form.which() == which) {
                self.form = None;
                self.form_error = None;
            }
            if let Some(file) = self.file_mut(which) {
                // What is on the disk now is what the page shows.
                *file = FileView::read(which, &path);
            }
        }
        self.tell(which, outcome, cx);
    }

    /// Drops the draft of a file.
    pub fn discard(&mut self, which: Which, cx: &mut Context<Self>) {
        if let Some(file) = self.file_mut(which) {
            file.draft = file.loaded.hooks.clone();
            file.outcome = None;
        }
        if self.form.as_ref().is_some_and(|form| form.which() == which) {
            self.form = None;
            self.form_error = None;
        }
        // Save and Discard are gone with the draft.
        self.want = Some(Stop::Add(which));
        cx.notify();
    }

    /// Opens the form for a row of the table of a file.
    pub fn start_edit(&mut self, which: Which, row: usize, cx: &mut Context<Self>) {
        let rows = self.rows(which);
        let Some(row) = rows.get(row) else {
            return;
        };
        let (Some(group), Some(handler)) = (row.group, row.handler) else {
            self.tell(which, Outcome::Edit(EditError::NotEditable), cx);
            return;
        };
        if claude_hooks::target_field(row.kind.as_deref()).is_none() {
            self.tell(which, Outcome::Edit(EditError::NotEditable), cx);
            return;
        }
        self.form = Some(Form::Edit {
            which,
            event: row.event.clone(),
            group,
            handler,
            kind: row.kind.clone(),
        });
        self.form_error = None;
        let matcher = row.matcher.clone().unwrap_or_default();
        let target = row.target.clone().unwrap_or_default();
        let timeout = row.timeout.clone().unwrap_or_default();
        self.fill_fields(&matcher, &target, &timeout, cx);
        self.want = Some(Stop::Matcher);
        cx.notify();
    }

    /// Opens the form for a new hook in a file.
    pub fn start_add(&mut self, which: Which, cx: &mut Context<Self>) {
        self.form = Some(Form::Add {
            which,
            event: None,
            kind: NewKind::Command,
        });
        self.form_error = None;
        self.fill_fields("", "", "", cx);
        self.want = Some(Stop::Event(KNOWN_EVENTS[0]));
        cx.notify();
    }

    /// Chooses the event of the new hook.
    pub fn choose_event(&mut self, chosen: &'static str, cx: &mut Context<Self>) {
        if let Some(Form::Add { event, .. }) = &mut self.form {
            *event = Some(chosen);
            self.form_error = None;
            cx.notify();
        }
    }

    /// Chooses the type of the new hook.
    pub fn choose_kind(&mut self, chosen: NewKind, cx: &mut Context<Self>) {
        if let Some(Form::Add { kind, .. }) = &mut self.form {
            *kind = chosen;
            cx.notify();
        }
    }

    fn fill_fields(&mut self, matcher: &str, target: &str, timeout: &str, cx: &mut Context<Self>) {
        self.fields
            .matcher
            .update(cx, |field, cx| field.set_text(matcher, cx));
        self.fields
            .target
            .update(cx, |field, cx| field.set_text(target, cx));
        self.fields
            .timeout
            .update(cx, |field, cx| field.set_text(timeout, cx));
    }

    /// Puts what the form holds into the draft of its file. Nothing is
    /// written.
    pub fn apply_form(&mut self, cx: &mut Context<Self>) {
        let edit = HandlerEdit {
            matcher: self.fields.matcher.read(cx).text().to_owned(),
            target: self.fields.target.read(cx).text().to_owned(),
            timeout: self.fields.timeout.read(cx).text().to_owned(),
        };
        let Some(form) = self.form.clone() else {
            return;
        };
        let which = form.which();
        let Some(draft) = self.file(which).map(|file| file.draft.clone()) else {
            return;
        };
        let result = match &form {
            Form::Edit {
                event,
                group,
                handler,
                ..
            } => claude_hooks::edit_handler(&draft, event, *group, *handler, &edit),
            Form::Add {
                event: Some(event),
                kind,
                ..
            } => claude_hooks::add_handler(&draft, event, *kind, &edit),
            Form::Add { event: None, .. } => Err(EditError::EventEmpty),
        };
        match result {
            Ok(hooks) => {
                if let Some(file) = self.file_mut(which) {
                    file.draft = hooks;
                    file.outcome = None;
                }
                self.form = None;
                self.form_error = None;
                self.fill_fields("", "", "", cx);
                self.want = Some(self.opened_from(&form));
            }
            Err(error) => self.form_error = Some(error),
        }
        cx.notify();
    }

    /// Closes the form; the draft stays as it was.
    pub fn cancel_form(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.form.take() {
            self.form_error = None;
            self.want = Some(self.opened_from(&form));
            cx.notify();
        }
    }

    /// The control a form was opened from: the action Edit of its row, or
    /// Add.
    fn opened_from(&self, form: &Form) -> Stop {
        match form {
            Form::Edit {
                which,
                event,
                group,
                handler,
                ..
            } => self
                .rows(*which)
                .iter()
                .position(|row| {
                    row.event == *event
                        && row.group == Some(*group)
                        && row.handler == Some(*handler)
                })
                .map_or(Stop::Add(*which), |row| Stop::Edit(*which, row)),
            Form::Add { which, .. } => Stop::Add(*which),
        }
    }

    /// Takes a row of the table out of the draft of its file.
    pub fn remove_row(&mut self, which: Which, row: usize, cx: &mut Context<Self>) {
        let rows = self.rows(which);
        let Some(row) = rows.get(row) else {
            return;
        };
        let Some(draft) = self.file(which).map(|file| file.draft.clone()) else {
            return;
        };
        let result = match (row.group, row.handler) {
            (Some(group), Some(handler)) => {
                claude_hooks::remove_handler(&draft, &row.event, group, handler)
            }
            _ => Err(EditError::NotEditable),
        };
        match result {
            Ok(hooks) => {
                if let Some(file) = self.file_mut(which) {
                    file.draft = hooks;
                    file.outcome = None;
                }
                // The rows have moved: an open form would point elsewhere.
                if matches!(&self.form, Some(Form::Edit { which: at, .. }) if *at == which) {
                    self.form = None;
                    self.form_error = None;
                }
                cx.notify();
            }
            Err(error) => self.tell(which, Outcome::Edit(error), cx),
        }
    }

    /// Puts the command that starts Claude Code with Mimir's own file into
    /// the clipboard.
    pub fn copy_command(&mut self, cx: &mut Context<Self>) {
        if let Some(file) = &self.setup.mimir_file {
            let command = claude_hooks::settings_command(file);
            cx.write_to_clipboard(ClipboardItem::new_string(command));
        }
    }

    /// Asks the owner to open a page of the documentation.
    pub fn open_doc(&mut self, url: &str, cx: &mut Context<Self>) {
        cx.emit(HooksPageEvent::LinkChosen(url.to_owned()));
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(HooksPageEvent::Closed);
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step(true, window, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step(false, window, cx);
    }

    /// The field of a control, if the control is one.
    fn field(&self, stop: Stop) -> Option<&Entity<TextField>> {
        match stop {
            Stop::Matcher => Some(&self.fields.matcher),
            Stop::Target => Some(&self.fields.target),
            Stop::Timeout => Some(&self.fields.timeout),
            Stop::Bar(stop) => self.bars.field(stop),
            _ => None,
        }
    }

    /// Gives the keyboard to a control now and brings it into view.
    fn focus_stop(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.stops.handles.get(&stop).cloned() {
            handle.focus(window, cx);
        }
        self.reveal = Some(stop);
        cx.notify();
    }

    /// Tab and Shift+Tab: to the next control or the one before, round the
    /// ends. From the page itself to the first or the last.
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.stops.order.len();
        if count == 0 {
            return;
        }
        let place = |stop: &Stop| match self.stops.place.get(stop) {
            Some((false, block)) => Some(*block),
            // The rail is read after the main part.
            Some((true, _)) => Some(usize::MAX),
            None => None,
        };
        let landing = self.layout.take_landing().and_then(|block| {
            let stop = page_layout::landing_stop(&self.stops.order, place, block, forward)?;
            self.stops.order.iter().position(|other| *other == stop)
        });
        let next = match self.stops.focused_in_order(window) {
            // After a jump to a section Tab goes on from there.
            _ if landing.is_some() => landing.unwrap_or_default(),
            Some((at, _)) if forward => (at + 1) % count,
            Some((at, _)) => (at + count - 1) % count,
            None if forward => 0,
            None => count - 1,
        };
        let stop = self.stops.order[next];
        if let Some(field) = self.field(stop).cloned() {
            // As everywhere: what a field holds is selected when Tab comes
            // to it, so that typing replaces it.
            field.update(cx, |field, cx| field.select_all(cx));
        }
        self.focus_stop(stop, window, cx);
    }

    /// A control was used, by a click or by a key: the same thing happens.
    fn pressed(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        // The keyboard is where the hand is, unless the page is left.
        if stop != Stop::Back {
            self.focus_stop(stop, window, cx);
        }
        match stop {
            Stop::Again => {
                self.reload(cx);
                // The hosts are the core's to read: the owner asks it.
                cx.emit(HooksPageEvent::HostsReadRequested);
            }
            Stop::Back => cx.emit(HooksPageEvent::Closed),
            Stop::Copy => self.copy_command(cx),
            Stop::SetUp(which) => self.set_up_recommended(which, cx),
            Stop::RemoveRecommended(which) => self.remove_recommended(which, cx),
            Stop::Checking(which) => {
                let there = self.checking_on(which) || self.checking_only_goes(which);
                self.set_checking(which, !there, cx);
            }
            Stop::Edit(which, row) => self.start_edit(which, row, cx),
            Stop::Delete(which, row) => self.remove_row(which, row, cx),
            Stop::Event(event) => self.choose_event(event, cx),
            Stop::Kind(index) => {
                if let Some((kind, _)) = KINDS.get(index) {
                    self.choose_kind(*kind, cx);
                }
            }
            Stop::Apply => self.apply_form(cx),
            Stop::Cancel => self.cancel_form(cx),
            Stop::Add(which) => self.start_add(which, cx),
            Stop::Save(which) => self.save(which, cx),
            Stop::Discard(which) => self.discard(which, cx),
            Stop::Doc(_, slug) => {
                if let Some(url) = doc_url(slug) {
                    self.open_doc(url, cx);
                }
            }
            Stop::HostSetUp(_)
            | Stop::HostRemove(_)
            | Stop::HostRead(_)
            | Stop::HostConfirm(_)
            | Stop::HostCancel(_) => self.host_pressed(stop, cx),
            Stop::RecordLevel(..)
            | Stop::RecordConfirm(_)
            | Stop::RecordCancel(_)
            | Stop::RecordView(_) => self.record_pressed(stop, cx),
            Stop::RecordInForce(which) => self.put_record_in_force(which, cx),
            Stop::Bar(stop) => self.bar_pressed(stop, cx),
            // A field takes the keyboard by its own click.
            Stop::Matcher | Stop::Target | Stop::Timeout => {}
        }
    }

    /// Runs when the frame is built and its controls are known: sees to it
    /// that the keyboard, if it is on this page, is on a control that is
    /// shown, and brings that control into view.
    fn settle_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let want = self.want.take();
        let owns = self.stops.owns_keyboard(window);
        let wanted = want.filter(|stop| owns && self.stops.order.contains(stop));
        let focused = self.stops.focused_in_order(window);
        let give = match (wanted, focused) {
            (Some(stop), _) => Some(stop),
            (None, Some((at, _))) => {
                self.last_at = Some(at);
                None
            }
            // On a control that is gone: the one in its place takes it.
            (None, None) if owns => self.last_at.and_then(|at| {
                let last = self.stops.order.len().checked_sub(1)?;
                self.stops.order.get(at.min(last)).copied()
            }),
            // On the page itself, or elsewhere: not the page's to move.
            (None, None) => None,
        };
        if let Some(stop) = give {
            self.last_at = self.stops.order.iter().position(|other| *other == stop);
            self.reveal = Some(stop);
            if let Some(handle) = self.stops.handles.get(&stop).cloned() {
                // Not now: the frame is half built with the keyboard where
                // it was. Moving it afterwards draws one more frame.
                window.defer(cx, move |window, cx| handle.focus(window, cx));
            }
        }
        if let Some(stop) = self.reveal.take() {
            self.bring_into_view(stop);
        }
    }

    /// Scrolls the main part or the rail as little as it takes to show the
    /// block a control is in. The scroll handle does that while the frame
    /// is laid out.
    fn bring_into_view(&self, stop: Stop) {
        match self.stops.place.get(&stop).copied() {
            // The first block is the row about Mimir's hook: with it the
            // main part is at its very top.
            Some((false, 0)) => self.scroll.set_offset(point(px(0.), px(0.))),
            Some((false, block)) => self.scroll.scroll_to_item(block),
            Some((true, block)) => self.rail_scroll.scroll_to_item(block),
            // A control of the band: it is in view already.
            None => {}
        }
    }

    /// The row about Mimir's hook.
    fn program_row(&self) -> Div {
        let (value, mark, colour) = match (&self.setup.hook_program, self.program) {
            (Some(path), Some(ProgramState::Ready)) => (
                format!("{}  {}", path.display(), t!("hooks.program_ready")),
                ON_MARK,
                TEXT,
            ),
            (Some(path), Some(ProgramState::NotExecutable)) => (
                format!("{}  {}", path.display(), t!("hooks.program_not_executable")),
                FAILED_MARK,
                TEXT,
            ),
            (Some(path), _) => (
                format!("{}  {}", path.display(), t!("hooks.program_missing")),
                MISSING_MARK,
                TEXT,
            ),
            (None, _) => (
                t!("hooks.program_unknown").into_owned(),
                MISSING_MARK,
                TEXT_FAINT,
            ),
        };
        value_row(
            t!("hooks.program").into_owned(),
            marked(mark, value).text_color(rgb(colour)),
        )
        .mt(m(PAD))
        .debug_selector(|| "hooks-program".into())
    }

    /// What the program is, held against what was installed; nothing until
    /// somebody looked. One that does not check has the mark of what
    /// failed and the text that is read first.
    fn compared_row(&self) -> Option<Div> {
        let program = self.setup.compared?;
        let path = self.setup.hook_program.as_ref()?.display().to_string();
        let fails = program.checks() == Checks::No;
        let said = if self.setup.put_back && program == HookProgram::AsInstalled {
            t!("hooks.installed_program_put_back", path = path).into_owned()
        } else {
            crate::hook_watch::text(program, &path)
        };
        // A Mimir that runs goes on judging what the program sends it; a
        // program that was replaced need not send anything.
        let still = fails.then(|| {
            div()
                .mt(m(PAD_SMALL))
                .text_color(rgb(TEXT_MUTED))
                .child(t!("hooks.installed_program_core_still_judges").into_owned())
        });
        let line = div().max_w(m(PROSE_WIDTH)).child(said).children(still);
        let line = if fails {
            div()
                .flex()
                .gap(m(PAD_SMALL))
                .text_color(rgb(TEXT))
                .child(div().flex_none().child(FAILED_MARK))
                .child(line.flex_1().min_w_0())
        } else {
            line.text_color(rgb(TEXT_MUTED))
        };
        Some(div().mt(m(PAD_SMALL)).child(line).debug_selector(move || {
            if fails {
                "hooks-program-fails".into()
            } else {
                "hooks-program-compared".into()
            }
        }))
    }

    /// Everything about one file, in the order it is read.
    fn file_blocks(
        &self,
        index: usize,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.files.get(index) else {
            return;
        };
        let which = file.which;
        let tag = tag(which);
        let title = match which {
            Which::Mimir => t!("hooks.mimir_title").into_owned(),
            Which::User => t!("hooks.user_title").into_owned(),
        };
        stops.section(blocks, title, format!("hooks-{tag}-section"));
        stops.push(
            blocks,
            false,
            value_row(
                t!("hooks.path").into_owned(),
                div().child(file.loaded.path.display().to_string()),
            )
            .debug_selector(move || format!("hooks-{tag}-path")),
        );
        let (mark, state) = state_text(&file.loaded);
        stops.push(
            blocks,
            false,
            value_row(t!("hooks.state").into_owned(), marked(mark, state))
                .debug_selector(move || format!("hooks-{tag}-state")),
        );
        if which == Which::Mimir {
            let command = claude_hooks::settings_command(&file.loaded.path);
            let copy = control(
                stops,
                Stop::Copy,
                "hooks-mimir-copy".to_owned(),
                t!("hooks.copy").into_owned(),
                Tone::Plain,
                cx,
            );
            let value = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(m(PAD))
                .child(div().min_w_0().child(command))
                .child(copy);
            stops.push(
                blocks,
                false,
                value_row(t!("hooks.use").into_owned(), value)
                    .debug_selector(|| "hooks-mimir-command".into()),
            );
        }
        self.recommended_blocks(file, stops, blocks, cx);
        self.table_blocks(file, stops, blocks, cx);
        for finding in finding_blocks(file) {
            stops.push(blocks, false, finding);
        }
        self.change_blocks(file, stops, blocks, cx);
    }

    /// The recommended hooks of a file: a line for each event with its
    /// mark, and the two actions.
    fn recommended_blocks(
        &self,
        file: &FileView,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let which = file.which;
        let tag = tag(which);
        let status = self.status(which);
        let on = status.iter().filter(|(_, on)| *on).count();
        let head = if status.is_empty() {
            t!("hooks.no_program").into_owned()
        } else {
            let all = status.len();
            t!("hooks.summary", on = on, all = all).into_owned()
        };
        stops.push(
            blocks,
            false,
            value_row(t!("hooks.recommended").into_owned(), head)
                .mt(m(PAD))
                .debug_selector(move || format!("hooks-{tag}-summary")),
        );
        let off = on > 0 && self.switched_off();
        if off {
            stops.push(
                blocks,
                false,
                marked(FAILED_MARK, t!("hooks.switched_off_here").into_owned())
                    .max_w(m(PROSE_WIDTH))
                    .text_color(rgb(TEXT))
                    .debug_selector(move || format!("hooks-{tag}-switched-off")),
            );
        }
        for (event, is_on) in &status {
            let (mark, word, colour) = if *is_on && off {
                (
                    FAILED_MARK,
                    t!("hooks.three_switched_off").into_owned(),
                    TEXT_MUTED,
                )
            } else if *is_on {
                (ON_MARK, t!("hooks.on").into_owned(), TEXT)
            } else {
                (MISSING_MARK, t!("hooks.missing").into_owned(), TEXT_MUTED)
            };
            let event = *event;
            stops.push(
                blocks,
                false,
                div()
                    .h(m(ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(m(COLUMN_GAP))
                    .text_color(rgb(colour))
                    .child(page::cell(NAME_COLUMN))
                    .child(div().w(m(INDENT)).flex_none().child(mark))
                    .child(page::cell(EVENT_COLUMN).child(event))
                    .child(word)
                    .debug_selector(move || format!("hooks-{tag}-on-{event}")),
            );
        }
        if !file.loaded.writable() {
            stops.push(
                blocks,
                false,
                prose_row(t!("hooks.not_written_here").into_owned())
                    .debug_selector(move || format!("hooks-{tag}-read-only")),
            );
            return;
        }
        if status.is_empty() {
            return;
        }
        let missing = on < status.len();
        let set_up = control(
            stops,
            Stop::SetUp(which),
            format!("hooks-{tag}-set-up"),
            t!("hooks.set_up").into_owned(),
            if missing { Tone::Primary } else { Tone::Plain },
            cx,
        );
        // Removing is offered only where there is something to remove.
        let remove = self.has_recommended(which).then(|| {
            control(
                stops,
                Stop::RemoveRecommended(which),
                format!("hooks-{tag}-remove"),
                t!("hooks.remove_recommended").into_owned(),
                Tone::Plain,
                cx,
            )
        });
        stops.push(
            blocks,
            false,
            div()
                .mt(m(PAD_SMALL))
                .flex()
                .flex_wrap()
                .gap(m(PAD))
                .child(set_up)
                .children(remove),
        );
        // The checking hook of this file: whether it is on, and the one
        // action that sets it up or takes it out.
        let checking = self.checking_on(which);
        let (mark, state) = self.checking_text(which);
        stops.push(
            blocks,
            false,
            value_row(t!("hooks.checking").into_owned(), marked(mark, state))
                .mt(m(PAD))
                .debug_selector(move || format!("hooks-{tag}-checking-state")),
        );
        let only_goes = self.checking_only_goes(which);
        if only_goes {
            stops.push(
                blocks,
                false,
                marked(FAILED_MARK, t!("hooks.checking_only_goes").into_owned())
                    .max_w(m(PROSE_WIDTH))
                    .text_color(rgb(TEXT))
                    .debug_selector(move || format!("hooks-{tag}-checking-only-goes")),
            );
        } else if self.checking_differs(which) {
            stops.push(
                blocks,
                false,
                marked(FAILED_MARK, t!("hooks.checking_differs").into_owned())
                    .max_w(m(PROSE_WIDTH))
                    .text_color(rgb(TEXT))
                    .debug_selector(move || format!("hooks-{tag}-checking-differs")),
            );
        }
        let toggle = control(
            stops,
            Stop::Checking(which),
            format!("hooks-{tag}-checking"),
            if checking || only_goes {
                t!("hooks.checking_remove").into_owned()
            } else {
                t!("hooks.checking_set_up").into_owned()
            },
            Tone::Plain,
            cx,
        );
        stops.push(
            blocks,
            false,
            div()
                .mt(m(PAD_SMALL))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(m(PAD))
                .child(toggle)
                .child(
                    div()
                        .min_w_0()
                        .max_w(m(PROSE_WIDTH))
                        .text_color(rgb(TEXT_MUTED))
                        .child(t!("hooks.checking_help").into_owned()),
                ),
        );
    }

    /// The whole hooks part of a file as a table, with the form under the
    /// row it changes.
    fn table_blocks(
        &self,
        file: &FileView,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let which = file.which;
        let tag = tag(which);
        stops.push(
            blocks,
            false,
            div()
                .mt(m(PAD))
                .h(m(ROW_HEIGHT))
                .flex()
                .items_center()
                .text_color(rgb(TEXT))
                .child(t!("hooks.table").into_owned()),
        );
        let rows = claude_hooks::rows(&file.draft);
        if rows.is_empty() {
            stops.push(
                blocks,
                false,
                prose_row(t!("hooks.none").into_owned())
                    .debug_selector(move || format!("hooks-{tag}-none")),
            );
            return;
        }
        let head = |width: f32, key: &str| {
            page::cell(width).child(page::column_head(t!(key).into_owned()))
        };
        // The names of the columns stand on a hairline, as on every page:
        // what follows are the rows of the table.
        stops.push(
            blocks,
            false,
            crate::page_parts::ledger(div())
                .min_h(m(ROW_HEIGHT))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(m(PAD))
                .child(head(EVENT_COLUMN, "hooks.column_event"))
                .child(head(MATCHER_COLUMN, "hooks.column_matcher"))
                .child(head(TYPE_COLUMN, "hooks.column_type"))
                .child(
                    div()
                        .flex_1()
                        .min_w(m(TARGET_LEAST))
                        .debug_selector(|| "hooks-head-target".into())
                        .child(page::column_head(t!("hooks.column_target").into_owned())),
                )
                .child(
                    head(TIMEOUT_COLUMN, "hooks.column_timeout")
                        .debug_selector(|| "hooks-head-timeout".into()),
                )
                .child(head(OTHER_COLUMN, "hooks.column_other"))
                .child(page::cell(ACTIONS_COLUMN)),
        );
        let writable = file.loaded.writable();
        let editing = match &self.form {
            Some(Form::Edit {
                which: at,
                event,
                group,
                handler,
                ..
            }) if *at == which => Some((event.clone(), *group, *handler)),
            _ => None,
        };
        for (index, row) in rows.iter().enumerate() {
            let line = self.table_row(which, index, row, writable, stops, cx);
            stops.push(blocks, false, line);
            let is_edited = editing.as_ref().is_some_and(|(event, group, handler)| {
                row.event == *event && row.group == Some(*group) && row.handler == Some(*handler)
            });
            if is_edited {
                let form = self.form_block(stops, cx);
                stops.push(blocks, false, form);
            }
        }
    }

    /// One row of the table.
    fn table_row(
        &self,
        which: Which,
        index: usize,
        row: &HookRow,
        writable: bool,
        stops: &mut TabStops,
        cx: &mut Context<Self>,
    ) -> Div {
        let tag = tag(which);
        let faint = |text: Option<String>| match text {
            Some(text) => div().text_color(rgb(TEXT)).child(text),
            None => div().text_color(rgb(TEXT_FAINT)).child(MISSING_MARK),
        };
        let timeout = row
            .timeout
            .as_ref()
            .map(|seconds| t!("hooks.seconds", seconds = seconds).into_owned());
        let mut line = div()
            .min_h(m(ROW_HEIGHT))
            .py(m(ROW_INSET))
            .flex()
            .flex_wrap()
            .items_start()
            .gap(m(PAD))
            .child(
                page::cell(EVENT_COLUMN)
                    .text_color(rgb(TEXT))
                    .child(row.event.clone()),
            )
            .child(page::cell(MATCHER_COLUMN).child(faint(row.matcher.clone())))
            .child(page::cell(TYPE_COLUMN).child(faint(row.kind.clone())))
            .child(
                div()
                    .flex_1()
                    .min_w(m(TARGET_LEAST))
                    .debug_selector(move || format!("hooks-{tag}-target-{index}"))
                    .child(faint(row.target.clone())),
            )
            .child(
                page::cell(TIMEOUT_COLUMN)
                    .debug_selector(move || format!("hooks-{tag}-timeout-{index}"))
                    .child(faint(timeout)),
            )
            .child(
                page::cell(OTHER_COLUMN)
                    .text_color(rgb(TEXT_MUTED))
                    .child(row.other.clone()),
            )
            .debug_selector(move || format!("hooks-{tag}-row-{index}"));
        if writable && row.is_handler() {
            let edit = control(
                stops,
                Stop::Edit(which, index),
                format!("hooks-{tag}-edit-{index}"),
                t!("hooks.edit").into_owned(),
                Tone::Plain,
                cx,
            );
            let remove = control(
                stops,
                Stop::Delete(which, index),
                format!("hooks-{tag}-delete-{index}"),
                t!("hooks.delete").into_owned(),
                Tone::Plain,
                cx,
            );
            line = line.child(
                page::cell(ACTIONS_COLUMN)
                    .flex()
                    .justify_end()
                    .gap(m(PAD_SMALL))
                    .child(edit)
                    .child(remove),
            );
        } else {
            line = line.child(page::cell(ACTIONS_COLUMN));
        }
        line
    }

    /// The form: for a new hook the event and the type to choose, then the
    /// fields, what is wrong, and the actions.
    fn form_block(&self, stops: &mut TabStops, cx: &mut Context<Self>) -> Div {
        let mut form = div()
            .debug_selector(|| "hooks-form".into())
            .my(m(PAD_SMALL))
            .ml(m(COLUMN_GAP))
            .pl(m(PAD))
            .border_l_1()
            .border_color(rgb(TEXT_FAINT))
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL));
        let target_key = match &self.form {
            Some(Form::Edit { event, kind, .. }) => {
                form = form.child(
                    div()
                        .text_color(rgb(TEXT))
                        .child(t!("hooks.form_edit_title", event = event).into_owned()),
                );
                match kind.as_deref() {
                    Some("http") => "hooks.form_target_url",
                    Some("prompt" | "agent") => "hooks.form_target_prompt",
                    _ => "hooks.form_target_command",
                }
            }
            Some(Form::Add { event, kind, .. }) => {
                form = form
                    .child(
                        div()
                            .text_color(rgb(TEXT))
                            .child(t!("hooks.form_add_title").into_owned()),
                    )
                    .child(page::column_head(t!("hooks.form_event").into_owned()));
                let mut events = div().flex().flex_wrap().gap(m(PAD_SMALL));
                for known in KNOWN_EVENTS {
                    let chosen = *event == Some(known);
                    events = events.child(control(
                        stops,
                        Stop::Event(known),
                        format!("hooks-form-event-{known}"),
                        known.to_owned(),
                        if chosen { Tone::Primary } else { Tone::Plain },
                        cx,
                    ));
                }
                form = form
                    .child(events)
                    .child(page::column_head(t!("hooks.form_type").into_owned()));
                let mut kinds = div().flex().gap(m(PAD_SMALL));
                for (index, (choice, word)) in KINDS.into_iter().enumerate() {
                    kinds = kinds.child(control(
                        stops,
                        Stop::Kind(index),
                        format!("hooks-form-kind-{word}"),
                        word.to_owned(),
                        if *kind == choice {
                            Tone::Primary
                        } else {
                            Tone::Plain
                        },
                        cx,
                    ));
                }
                form = form.child(kinds);
                match kind {
                    NewKind::Command => "hooks.form_target_command",
                    NewKind::Http => "hooks.form_target_url",
                }
            }
            None => return form,
        };
        stops.order.push(Stop::Matcher);
        form = form.child(field_row(
            "matcher",
            t!("hooks.form_matcher").into_owned(),
            &self.fields.matcher,
        ));
        stops.order.push(Stop::Target);
        form = form.child(field_row(
            "target",
            t!(target_key).into_owned(),
            &self.fields.target,
        ));
        stops.order.push(Stop::Timeout);
        form = form.child(field_row(
            "timeout",
            t!("hooks.form_timeout").into_owned(),
            &self.fields.timeout,
        ));
        if let Some(error) = self.form_error {
            form = form.child(
                marked(FAILED_MARK, edit_error_text(error))
                    .text_color(rgb(TEXT))
                    .debug_selector(|| "hooks-form-error".into()),
            );
        }
        let apply = control(
            stops,
            Stop::Apply,
            "hooks-form-apply".to_owned(),
            t!("hooks.form_apply").into_owned(),
            Tone::Primary,
            cx,
        );
        let cancel = control(
            stops,
            Stop::Cancel,
            "hooks-form-cancel".to_owned(),
            t!("hooks.form_cancel").into_owned(),
            Tone::Plain,
            cx,
        );
        form.child(div().flex().gap(m(PAD)).child(apply).child(cancel))
    }

    /// Adding a hook, the draft and what the last action came to.
    fn change_blocks(
        &self,
        file: &FileView,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let which = file.which;
        let tag = tag(which);
        if file.loaded.writable() {
            let adding = matches!(&self.form, Some(Form::Add { which: at, .. }) if *at == which);
            if adding {
                let form = self.form_block(stops, cx);
                stops.push(blocks, false, form);
            } else {
                let add = control(
                    stops,
                    Stop::Add(which),
                    format!("hooks-{tag}-add"),
                    t!("hooks.add").into_owned(),
                    Tone::Plain,
                    cx,
                );
                stops.push(blocks, false, div().mt(m(PAD_SMALL)).flex().child(add));
            }
        }
        if file.dirty() {
            let save = control(
                stops,
                Stop::Save(which),
                format!("hooks-{tag}-save"),
                t!("hooks.save").into_owned(),
                Tone::Primary,
                cx,
            );
            let discard = control(
                stops,
                Stop::Discard(which),
                format!("hooks-{tag}-discard"),
                t!("hooks.discard").into_owned(),
                Tone::Plain,
                cx,
            );
            stops.push(
                blocks,
                false,
                div()
                    .mt(m(PAD))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(m(PAD))
                    .child(
                        div()
                            .text_color(rgb(TEXT))
                            .child(t!("hooks.unsaved").into_owned()),
                    )
                    .child(save)
                    .child(discard)
                    .debug_selector(move || format!("hooks-{tag}-unsaved")),
            );
        }
        if let Some(outcome) = &file.outcome {
            let mark = match outcome {
                Outcome::Saved { .. } | Outcome::FileRemoved | Outcome::Unchanged => ON_MARK,
                _ => FAILED_MARK,
            };
            let close = closing::control(
                format!("hooks-{tag}-note-close"),
                cx.listener(move |this, _, _, cx| this.close_outcome(which, cx)),
            );
            stops.push(
                blocks,
                false,
                closing::row(marked(mark, outcome_text(outcome)), close)
                    .mt(m(PAD_SMALL))
                    .text_color(rgb(TEXT))
                    .debug_selector(move || format!("hooks-{tag}-note")),
            );
        }
    }

    /// The notes, each with the pages of the documentation it rests on: a
    /// block each, in the rail or at the end of the main part.
    fn notes(
        &self,
        rail: bool,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        for (number, (title, text, links)) in NOTES.into_iter().enumerate() {
            let mut note = div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(m(PAD_SMALL))
                .child(page::note_title(t!(title).into_owned()))
                // The note about checking is built from the hosts shown:
                // what it says depends on their modes (finding T5 of the
                // audit of 25 December 2026).
                .child(page::note(if text == "hooks.note_check" {
                    standing::check_note(&self.hosts)
                } else {
                    t!(text).into_owned()
                }));
            if !links.is_empty() {
                let mut row = div().flex().flex_wrap().gap(m(PAD_SMALL));
                for slug in links {
                    // A link without its address or its own name is left
                    // out rather than named for another page.
                    let (Some(_), Some(name)) = (doc_url(slug), doc_name(slug)) else {
                        continue;
                    };
                    let label = t!("hooks.doc_open", name = name).into_owned();
                    row = row.child(control(
                        stops,
                        Stop::Doc(number, slug),
                        format!("hooks-doc-{number}-{slug}"),
                        label,
                        Tone::Plain,
                        cx,
                    ));
                }
                note = note.child(row);
            }
            // In the rail its gap stands between the notes; in the main
            // part each note keeps that much room above it.
            let note = match (rail, number) {
                (_, 0) => note.mt(m(PAD)),
                (true, _) => note,
                (false, _) => note.mt(m(2. * PAD)),
            };
            // In the main part a note is read like prose, not across the
            // whole width of a table.
            let note = if rail {
                note
            } else {
                note.max_w(m(PROSE_WIDTH))
            };
            stops.push(
                blocks,
                rail,
                note.debug_selector(move || format!("hooks-note-{number}")),
            );
        }
    }
}

/// A row with a field of the form and its name.
fn field_row(name: &'static str, label: String, entity: &Entity<TextField>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(m(PAD))
        .child(page::cell(NAME_COLUMN * 2.).child(label))
        .child(
            div()
                .debug_selector(move || format!("hooks-field-{name}"))
                .flex_1()
                .min_w(m(FIELD_LEAST))
                .max_w(m(FIELD_WIDTH))
                .child(entity.clone()),
        )
}

/// A row with a name and its value. The value is what is read: beside its
/// name where it has room, under it where it would be squeezed
/// ([`page::form_row`]), so that a long sentence is never a narrow strip.
fn value_row(name: String, value: impl IntoElement) -> Div {
    page::form_row(
        page::cell(NAME_COLUMN).child(name),
        div().text_color(rgb(TEXT)).child(value),
    )
    // The columns of the page: the value starts where the events of the
    // recommended hooks start.
    .gap_x(m(COLUMN_GAP))
    .min_h(m(ROW_HEIGHT))
    .py(m(ROW_INSET))
}

/// A sentence as a row of the main part, no wider than prose is read.
fn prose_row(text: String) -> Div {
    div()
        .min_h(m(ROW_HEIGHT))
        .py(m(ROW_INSET))
        .max_w(m(PROSE_WIDTH))
        .child(page::whole_options(&text))
}

/// A text behind its mark.
fn marked(mark: &'static str, text: String) -> Div {
    div()
        .flex()
        .items_start()
        .gap(m(PAD))
        .child(div().flex_none().child(mark))
        .child(div().min_w_0().child(text))
}

/// A control: a frame with words, with its place in the order of Tab. A
/// press of the left button sets it off once, and so do Enter and Space
/// while it has the keyboard; then its frame is in the colour of text.
fn control(
    stops: &mut TabStops,
    stop: Stop,
    selector: String,
    label: String,
    tone: Tone,
    cx: &mut Context<HooksPage>,
) -> Stateful<Div> {
    let (handle, focused) = stops.take(stop, cx);
    let name = selector.clone();
    let button = div()
        .id(selector)
        .debug_selector(move || name)
        .track_focus(&handle)
        .key_context(CONTROL_CONTEXT)
        .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
        .on_action(cx.listener(move |this, _: &Press, window, cx| {
            this.pressed(stop, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                // The page says where the keyboard goes, what lies under
                // the control does not hear of the click, and the second
                // click of a double click is no second wish.
                window.prevent_default();
                cx.stop_propagation();
                if event.click_count <= 1 {
                    this.pressed(stop, window, cx);
                }
            }),
        )
        .child(label);
    page::button_look(button, tone, focused)
}

/// The findings about the hooks of a file, errors first.
fn finding_blocks(file: &FileView) -> Vec<AnyElement> {
    let tag = tag(file.which);
    let mut findings = claude_hooks::validate(&file.draft);
    findings.sort_by_key(|finding| !finding.problem.is_error());
    findings
        .iter()
        .enumerate()
        .map(|(index, finding)| {
            let (mark, colour) = if finding.problem.is_error() {
                (FAILED_MARK, TEXT)
            } else {
                (KEPT_MARK, TEXT_MUTED)
            };
            marked(mark, finding_text(finding))
                .text_color(rgb(colour))
                .debug_selector(move || format!("hooks-{tag}-finding-{index}"))
                .into_any_element()
        })
        .collect()
}

/// The address of a page of the documentation, by its short name.
pub fn doc_url(slug: &str) -> Option<&'static str> {
    DOCS.iter()
        .find(|(name, _)| *name == slug)
        .map(|(_, url)| *url)
}

/// The key of the text a page of the documentation is called by on its
/// action, by its short name. Every page of [`DOCS`] has its own; a short
/// name the page does not know has none, and no page is named for another.
pub fn doc_key(slug: &str) -> Option<&'static str> {
    Some(match slug {
        "hooks" => "hooks.doc_hooks",
        "settings" => "hooks.doc_settings",
        "cli-reference" => "hooks.doc_cli",
        "sessions" => "hooks.doc_sessions",
        "env-vars" => "hooks.doc_env",
        "cross-session-messaging" => "hooks.doc_cross",
        "permissions" => "hooks.doc_permissions",
        "sandboxing" => "hooks.doc_sandboxing",
        _ => return None,
    })
}

/// What a page of the documentation is called on its action, if the page
/// knows it.
fn doc_name(slug: &str) -> Option<String> {
    doc_key(slug).map(|key| t!(key).into_owned())
}

/// The state of a file in words, with its mark.
pub fn state_text(loaded: &Loaded) -> (&'static str, String) {
    let (mark, text) = match &loaded.state {
        FileState::Missing => (MISSING_MARK, t!("hooks.state_missing").into_owned()),
        FileState::Valid => (ON_MARK, t!("hooks.state_valid").into_owned()),
        FileState::Invalid(invalid) => (FAILED_MARK, invalid_text(invalid)),
    };
    match loaded.read_only {
        Some(ReadOnly::Link) => (MISSING_MARK, format!("{text}; {}", t!("hooks.state_link"))),
        Some(ReadOnly::Foreign) => (
            MISSING_MARK,
            format!("{text}; {}", t!("hooks.state_foreign")),
        ),
        Some(ReadOnly::OpenToOthers(place)) => (
            MISSING_MARK,
            format!("{text}; {}", crate::open_place::state(place, false)),
        ),
        None => (mark, text),
    }
}

/// Why a file is no settings file, in words.
fn invalid_text(invalid: &Invalid) -> String {
    match invalid {
        Invalid::TooLarge => t!("hooks.invalid_too_large").into_owned(),
        Invalid::NotJson { line, column } => {
            t!("hooks.invalid_not_json", line = line, column = column).into_owned()
        }
        Invalid::NotObject => t!("hooks.invalid_not_object").into_owned(),
        Invalid::NotRegularFile => t!("hooks.invalid_not_file").into_owned(),
        Invalid::Unreadable(reason) => t!("hooks.invalid_unreadable", reason = reason).into_owned(),
    }
}

/// What does not match, in words, with where it is.
pub fn finding_text(finding: &Finding) -> String {
    let problem = match &finding.problem {
        Problem::HooksNotObject => t!("hooks.problem_hooks_not_object").into_owned(),
        Problem::EventNotArray => t!("hooks.problem_event_not_array").into_owned(),
        Problem::GroupNotObject => t!("hooks.problem_group_not_object").into_owned(),
        Problem::MatcherNotString => t!("hooks.problem_matcher").into_owned(),
        Problem::HandlersMissing => t!("hooks.problem_handlers_missing").into_owned(),
        Problem::HandlersNotArray => t!("hooks.problem_handlers_not_array").into_owned(),
        Problem::HandlerNotObject => t!("hooks.problem_handler_not_object").into_owned(),
        Problem::TypeMissing => t!("hooks.problem_type").into_owned(),
        Problem::CommandMissing => t!("hooks.problem_command").into_owned(),
        Problem::UrlMissing => t!("hooks.problem_url").into_owned(),
        Problem::TimeoutInvalid => t!("hooks.problem_timeout").into_owned(),
        Problem::UnknownEvent => t!("hooks.problem_unknown_event").into_owned(),
        Problem::UnknownType(name) => t!("hooks.problem_unknown_type", name = name).into_owned(),
        Problem::UnknownField(name) => t!("hooks.problem_unknown_field", name = name).into_owned(),
    };
    let place = match (&finding.event, finding.group, finding.handler) {
        (None, _, _) => return problem,
        (Some(event), None, _) => event.clone(),
        (Some(event), Some(group), None) => {
            let group = group + 1;
            t!("hooks.place_group", event = event, group = group).into_owned()
        }
        (Some(event), Some(group), Some(handler)) => {
            let group = group + 1;
            let handler = handler + 1;
            t!(
                "hooks.place_handler",
                event = event,
                group = group,
                handler = handler
            )
            .into_owned()
        }
    };
    format!("{place}: {problem}")
}

/// Why a change could not be made, in words.
pub fn edit_error_text(error: EditError) -> String {
    match error {
        EditError::NotEditable => t!("hooks.edit_not_editable").into_owned(),
        EditError::NoSuchHook => t!("hooks.edit_no_such").into_owned(),
        EditError::TargetEmpty => t!("hooks.edit_target_empty").into_owned(),
        EditError::TimeoutInvalid => t!("hooks.edit_timeout").into_owned(),
        EditError::EventEmpty => t!("hooks.edit_event_empty").into_owned(),
    }
}

/// What the last action on a file came to, in words.
pub fn outcome_text(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Saved {
            backup: Some(backup),
        } => {
            let backup = backup.display().to_string();
            t!("hooks.saved", backup = backup).into_owned()
        }
        Outcome::Saved { backup: None } => t!("hooks.saved_new").into_owned(),
        Outcome::FileRemoved => t!("hooks.removed_file_gone").into_owned(),
        Outcome::Unchanged => t!("hooks.unchanged").into_owned(),
        Outcome::SaveFirst => t!("hooks.save_first").into_owned(),
        Outcome::NoAudit => t!("hooks.no_audit").into_owned(),
        Outcome::NoProgram => t!("hooks.no_program").into_owned(),
        Outcome::BarNotWhole => t!("hooks.bar_not_whole").into_owned(),
        Outcome::Edit(error) => edit_error_text(*error),
        Outcome::Save(error) => match error {
            SaveError::Invalid(_) => t!("hooks.error_invalid").into_owned(),
            SaveError::ReadOnly(ReadOnly::OpenToOthers(place)) => {
                crate::open_place::save_error(*place)
            }
            SaveError::ReadOnly(_) => t!("hooks.error_read_only").into_owned(),
            SaveError::FileInvalid(_) => t!("hooks.error_file_invalid").into_owned(),
            SaveError::Changed => t!("hooks.error_changed").into_owned(),
            SaveError::Ambiguous => t!("hooks.error_ambiguous").into_owned(),
            SaveError::Audit => t!("hooks.error_audit").into_owned(),
            SaveError::Io(reason) => t!("hooks.error_io", reason = reason).into_owned(),
        },
    }
}

impl Focusable for HooksPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for HooksPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.layout.step(window);
        let wide = step.notes_beside();
        // The order of building is the order of reading, and so the order
        // of Tab: the band, the main part, then the rail.
        let mut stops = std::mem::take(&mut self.stops);
        stops.begin(window);
        let again = control(
            &mut stops,
            Stop::Again,
            "hooks-again".to_owned(),
            t!("hooks.again").into_owned(),
            Tone::Plain,
            cx,
        );
        let back = control(
            &mut stops,
            Stop::Back,
            "hooks-back".to_owned(),
            t!("hooks.back").into_owned(),
            Tone::Plain,
            cx,
        );
        stops.unplaced();
        let band = page::band()
            .debug_selector(|| "hooks-band".into())
            .child(page::band_title(t!("hooks.title").into_owned()))
            .child(again)
            .child(back);
        let mut blocks: Vec<AnyElement> = Vec::new();
        // The SSH hosts first: that is where agents mostly run.
        self.host_blocks(&mut stops, &mut blocks, cx);
        stops.push(&mut blocks, false, self.program_row());
        if let Some(said) = self.compared_row() {
            stops.push(&mut blocks, false, said);
        }
        self.local_mode_blocks(&mut stops, &mut blocks, cx);
        self.local_record_blocks(&mut stops, &mut blocks, cx);
        for index in 0..self.files.len() {
            self.file_blocks(index, &mut stops, &mut blocks, cx);
        }
        if self.files.is_empty() {
            stops.push(
                &mut blocks,
                false,
                prose_row(t!("hooks.no_files").into_owned()),
            );
        }
        let mut notes: Vec<AnyElement> = Vec::new();
        if wide {
            self.notes(true, &mut stops, &mut notes, cx);
        } else {
            stops.push(&mut blocks, false, page::rule().mt(m(2. * PAD)));
            self.notes(false, &mut stops, &mut blocks, cx);
        }
        self.layout.begin();
        for (title, block) in stops.sections.drain(..) {
            self.layout.section(title, block);
        }
        self.stops = stops;
        self.settle_keyboard(window, cx);
        // Only this part scrolls; the band stays. Its blocks are its only
        // children, so that the scroll handle counts them as `place` does.
        let bar = self
            .layout
            .has_sections()
            .then(|| page_layout::section_bar("hooks-section-bar", &self.layout, cx));
        let main = page_layout::main_part("hooks-main", &self.scroll, page::MAIN_MAX_WIDTH)
            .px(m(2. * PAD))
            .pb(m(2. * PAD))
            .children(
                blocks
                    .into_iter()
                    .map(|block| div().flex_none().w_full().flex().flex_col().child(block)),
            );
        let rail = wide.then(|| {
            page::rail("hooks-rail")
                .debug_selector(|| "hooks-rail".into())
                .gap(m(2. * PAD))
                .track_scroll(&self.rail_scroll)
                .children(notes)
                .into_any_element()
        });
        let body = page_layout::body(main, rail);
        page_layout::with_keys(div(), cx)
            .id("hooks-page")
            .debug_selector(|| "hooks-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::close_message))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(band)
            .children(bar)
            .child(body)
            .child(self.layout.measure(step, cx))
    }
}
