//! The page "Log", shown in the place of the panes: Mimir's audit log in
//! full, what it holds, what it never holds, and where it is on disk.
//!
//! # What the page is for
//!
//! Mimir is meant for work where it has to be checked what a program did.
//! The page "AI" shows the newest entries of the log beside its switches;
//! this page is the log itself, and the place where the program says what
//! it keeps. Three rules hold it together.
//!
//! - **It says nothing that is not so.** A number on the page is counted
//!   from the entries while the frame is built. An empty list says why it
//!   is empty: no log in this run, a log without entries, lines that could
//!   not be read, or a filter that nothing passes. What the page says about
//!   the log on disk is what `mimir_core::audit` does.
//! - **It shows what it is given and reads nothing itself.** The owner
//!   reads the log and hands over an [`AuditState`]. "Read again" comes out
//!   as an [`AuditPageEvent`], and the list changes when the owner answers
//!   with [`AuditPage::set_state`].
//! - **What a client says is data.** The names in the log are set in the
//!   terminal's typeface, and every character that does not show is written
//!   as its code ([`as_data`]). What is typed to narrow the list is plain
//!   text too: it is looked for as it stands and never read as a pattern.
//!
//! # The look
//!
//! ```text
//! Log                                               Back to the panes
//!
//! What the log is, and what it never holds.
//!
//! Mimir keeps no other log.
//! What that means.
//!
//! Kept in    /home/someone/.local/state/mimir-rs/audit
//! What the files are. How many lines could not be read.
//!
//! Entries
//! How an entry is to be read.
//! [x] All  [ ] Refused  [ ] Carried out  [ text        ]   Read again
//! The list shows 200 of 450 entries. 12 of all entries were refused.
//! Times are UTC.
//!
//! 2026-12-19
//! 14:03:07    send_enter      pane 3   level 4   allowed
//! 2 min ago   MCP client  claude-code
//! 14:03:05    write_text      pane 3   level 3   refused: level is off
//! ...
//! Show 200 older entries    250 more can be shown.
//! ```
//!
//! The one loud thing is the sentence that Mimir keeps no other log: it is
//! what the page vouches for. Everything else is as on the page "AI", so
//! that the two read as one hand: the same ledger in the terminal's grid,
//! with the date above the entries of a day. A refused call is told by a
//! bar at the edge and by heavier words, not by the red lamp: that one
//! belongs to agents. The two actions that are the next step where they
//! stand (showing older entries, undoing a filter that nothing passes) have
//! a frame; the others are quiet.
//!
//! # The list
//!
//! The window may be drawn by the processor, so the page never lays out
//! the whole log. It shows the newest [`SHOWN_AT_ONCE`] entries that pass
//! the filter and the text; an action under the list adds as many again.
//! Changing the filter, the text or the state starts again from there. The
//! page takes at most the newest [`MOST_ENTRIES`] entries, and says so.
//!
//! # The keyboard
//!
//! Every control is a *stop*. Building the page puts the stops into the
//! order in which they are read, and Tab walks exactly that order. The
//! filter is one stop; the left and right arrow keys move inside it. Enter
//! and Space press the action with the keyboard, which has an outline in
//! the colour of text; the field has its brighter border.
//!
//! The up and down arrow keys, Page Up, Page Down, Home and End scroll, so
//! that the log can be read without a pointer. They do not while the field
//! has the keyboard: there Home and End move the cursor, and nothing moves
//! the page under what is being typed. Escape leaves the page from
//! anywhere.
//!
//! The keyboard is not left on the page itself: when it arrives there, it
//! goes on to the way back, never to a control that changes something.
//!
//! Like the other pages this one sets no background of its own: a cleared
//! window is black already, and with software rendering every painted area
//! costs time on each key press.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    actions, div, point, prelude::*, px, rgb, transparent_black, AnyElement, App, Context, Div,
    Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla, KeyBinding, MouseButton,
    MouseDownEvent, ScrollHandle, Stateful, Subscription, Window,
};
use rust_i18n::t;

use crate::ai_page::{
    as_data, damaged_text, outcome_text, role_text, span_text, utc_day, utc_time, LogLine,
    LogOutcome, LogRow,
};
use crate::settings_page::{hairline, section_title, COLUMN_WIDTH};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    INDENT, LINE, MONO_FONT, PAD, PAD_SMALL, PROSE_FONT, PROSE_HEADING, PROSE_LINE, PROSE_SIZE,
    RADIUS, ROW_HEIGHT, SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE,
    TEXT_SMALL,
};

actions!(
    audit_page,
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
        /// Scrolls to the top of the page.
        ScrollToTop,
        /// Scrolls to the end of the page.
        ScrollToBottom,
    ]
);

const KEY_CONTEXT: &str = "AuditPage";
/// An action: Enter and Space press it.
const CONTROL_CONTEXT: &str = "AuditControl";
/// The filter: the left and right arrow keys move in it.
const CHOICE_CONTEXT: &str = "AuditChoice";

/// How thick the outline of the stop with the keyboard is. Every stop keeps
/// room for it, so that nothing moves when the keyboard comes.
const OUTLINE: f32 = 1.;
/// Above and below one line of text, so that it is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
/// How wide a sentence that explains gets at most: about 75 characters.
const PROSE_WIDTH: f32 = INDENT * 32.;
/// The first column of a row: the time of an entry, the name of a value.
/// 11 cells, room for "59 min ago".
const FIRST_COLUMN: f32 = INDENT * 5.5;
/// The column with the name of a tool: 14 cells, the longest name has 13.
const TOOL_COLUMN: f32 = INDENT * 7.;
/// The columns with the pane and with the level of an entry: 8 cells each.
const PANE_COLUMN: f32 = INDENT * 4.;
const LEVEL_COLUMN: f32 = INDENT * 4.;
/// The bar at the edge of an entry that was refused.
const REFUSAL_BAR: f32 = 2.;
/// The mark of an option of the filter, a square frame.
const MARK_SIZE: f32 = 11.;
/// The least the field is wide, 16 cells; with less room the row of
/// controls takes another line.
const FIELD_MIN_WIDTH: f32 = INDENT * 8.;
/// How far an arrow key scrolls.
const SCROLL_STEP: f32 = 3. * ROW_HEIGHT;

/// How many entries the list shows at first, and how many each press of the
/// action under it adds. The window may be drawn by the processor: the page
/// does not lay out more rows than somebody asked for.
pub const SHOWN_AT_ONCE: usize = 200;
/// The most entries the page takes: the newest ones. The core reads no more
/// of the log at once; the page keeps to the same number whatever it is
/// given, so that the number it names is the true one.
pub const MOST_ENTRIES: usize = 1000;

/// Registers the key bindings of the page and of its field. They only apply
/// while the page has the keyboard, so Escape in a pane stays input for its
/// program.
pub fn init(cx: &mut App) {
    text_field::init(cx);
    cx.bind_keys([
        // In the field Escape is the field's own; the page takes it from
        // there (see `AuditPage::field_cancelled`).
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        // Not bound for the page as a whole: the field types its spaces.
        KeyBinding::new("enter", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("space", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("left", Previous, Some(CHOICE_CONTEXT)),
        KeyBinding::new("right", Next, Some(CHOICE_CONTEXT)),
        // In the field Home and End are the field's own, and the others do
        // nothing there (see `AuditPage::reads`).
        KeyBinding::new("up", ScrollUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", ScrollDown, Some(KEY_CONTEXT)),
        KeyBinding::new("pageup", PageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("pagedown", PageDown, Some(KEY_CONTEXT)),
        KeyBinding::new("home", ScrollToTop, Some(KEY_CONTEXT)),
        KeyBinding::new("end", ScrollToBottom, Some(KEY_CONTEXT)),
    ]);
}

/// Everything the page shows; the owner replaces it whenever it read the
/// log again.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuditState {
    /// Why there is no log in this run, if so. It comes from the program
    /// and is shown as it is.
    pub unavailable: Option<String>,
    /// Where the log is on disk.
    pub directory: Option<PathBuf>,
    /// The entries, the newest LAST, as many as the owner read (at most
    /// [`MOST_ENTRIES`]; of more the page takes the newest).
    pub entries: Vec<LogRow>,
    /// Lines of the log that could not be read.
    pub damaged: usize,
}

/// What the page asks of its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditPageEvent {
    /// The user wants back to the panes.
    Closed,
    /// The user wants the log read again.
    RefreshRequested,
}

/// Which entries the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AuditFilter {
    /// Every entry.
    #[default]
    All,
    /// The entries of calls and of requests to be let in that were refused.
    Refused,
    /// The entries that say a call was carried out.
    Done,
}

impl AuditFilter {
    /// The options in the order the page shows them.
    pub const ALL: [AuditFilter; 3] = [AuditFilter::All, AuditFilter::Refused, AuditFilter::Done];

    /// The name of the option for tests.
    fn selector(self) -> &'static str {
        match self {
            AuditFilter::All => "audit-filter-all",
            AuditFilter::Refused => "audit-filter-refused",
            AuditFilter::Done => "audit-filter-done",
        }
    }

    fn label(self) -> String {
        match self {
            AuditFilter::All => t!("audit.filter_all").into_owned(),
            AuditFilter::Refused => t!("audit.filter_refused").into_owned(),
            AuditFilter::Done => t!("audit.filter_done").into_owned(),
        }
    }
}

/// Whether an entry passes a filter and holds a text.
///
/// The text is looked for in the name of the client, in the name of the
/// tool and in the number of the pane, as these are shown. It is plain
/// text: every character stands for itself, none is part of a pattern.
/// Capital and small letters count as the same, and blanks at the ends of
/// the text do not count. An empty text is held by every entry.
pub fn passes(entry: &LogRow, filter: AuditFilter, text: &str) -> bool {
    fits(entry, filter, &needle(text))
}

/// A typed text as it is looked for: without the blanks at its ends, in
/// small letters.
fn needle(text: &str) -> String {
    text.trim().to_lowercase()
}

fn is_refused(entry: &LogRow) -> bool {
    matches!(entry.outcome, LogOutcome::Refused(_))
}

/// [`passes`] with the text made ready once for many entries.
fn fits(entry: &LogRow, filter: AuditFilter, needle: &str) -> bool {
    let kind = match filter {
        AuditFilter::All => true,
        AuditFilter::Refused => is_refused(entry),
        AuditFilter::Done => entry.outcome == LogOutcome::Done,
    };
    kind && (needle.is_empty() || holds(entry, needle))
}

/// Whether the client, the tool or the number of the pane holds the text.
/// `str::contains` with a text looks for that text and nothing else.
fn holds(entry: &LogRow, needle: &str) -> bool {
    as_data(&entry.client).to_lowercase().contains(needle)
        || as_data(&entry.tool).to_lowercase().contains(needle)
        || entry
            .pane
            .is_some_and(|pane| pane.to_string().contains(needle))
}

/// How many entries the list shows of how many there are, and how many of
/// all were refused, as two sentences.
pub fn count_text(shown: usize, total: usize, refused: usize) -> String {
    let list = match total {
        1 => t!("audit.count_one", shown = shown).into_owned(),
        total => t!("audit.count_many", shown = shown, total = total).into_owned(),
    };
    let refused = match refused {
        0 => t!("audit.count_refused_none").into_owned(),
        1 => t!("audit.count_refused_one").into_owned(),
        count => t!("audit.count_refused_many", count = count).into_owned(),
    };
    format!("{list} {refused}")
}

/// What the action under the list says: how many older entries it adds.
pub fn older_text(count: usize) -> String {
    match count {
        1 => t!("audit.older_one").into_owned(),
        count => t!("audit.older_many", count = count).into_owned(),
    }
}

/// How many entries that pass are not in the list yet, as a sentence.
pub fn left_text(count: usize) -> String {
    match count {
        1 => t!("audit.left_one").into_owned(),
        count => t!("audit.left_many", count = count).into_owned(),
    }
}

/// Why the list is empty although there are entries: what it is that none
/// of them passes.
fn none_text(filter: AuditFilter, with_text: bool) -> String {
    match (filter, with_text) {
        (AuditFilter::All, _) => t!("audit.none_text").into_owned(),
        (_, false) => t!("audit.none_filter").into_owned(),
        (_, true) => t!("audit.none_both").into_owned(),
    }
}

/// An entry as its row shows it. `now` is the moment "how long ago" counts
/// up to; without it that is left out.
fn line(entry: &LogRow, now: Option<u64>) -> LogLine {
    LogLine {
        day: utc_day(entry.time),
        time: utc_time(entry.time),
        ago: now
            .and_then(|now| span_text(entry.time, now))
            .map(|span| t!("audit.ago", span = span).into_owned()),
        role: role_text(&entry.role),
        client: as_data(&entry.client),
        tool: as_data(&entry.tool),
        pane: entry
            .pane
            .map(|pane| t!("audit.pane", pane = pane).into_owned()),
        level: entry
            .level
            .map(|level| t!("audit.level", level = level).into_owned()),
        outcome: outcome_text(&entry.outcome),
        refused: is_refused(entry),
    }
}

/// What the list shows of the entries, counted in one pass.
struct View {
    /// The rows of the list: the newest entry first, no more than asked
    /// for.
    lines: Vec<LogLine>,
    /// How many entries pass the filter and the text.
    matching: usize,
    /// How many entries there are.
    total: usize,
    /// How many of all entries were refused.
    refused: usize,
}

/// Where the keyboard can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    /// The way back to the panes.
    Back,
    /// The filter as a whole.
    Filter,
    /// The field that narrows the list.
    Search,
    /// The action that asks for the log to be read again.
    Again,
    /// The action that takes back a filter and a text that nothing passes.
    Clear,
    /// The action under the list that shows older entries.
    More,
}

/// What an action does. A click comes from a listener as old as the last
/// frame: what is done is worked out at the moment of the click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Close,
    Pick(AuditFilter),
    Refresh,
    Clear,
    ShowOlder,
}

/// How much an action stands out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    /// The next step where it stands: bright text in a frame.
    Framed,
    /// Everything else: quiet text.
    Quiet,
}

struct Button {
    stop: Stop,
    act: Act,
    /// Its name for tests.
    selector: &'static str,
    label: String,
    tone: Tone,
}

/// The page "Log". See the module documentation.
pub struct AuditPage {
    state: AuditState,
    /// The moment durations are counted up to, once the owner has said it.
    now: Option<u64>,
    filter: AuditFilter,
    /// What the field holds. Kept here as well, so that the list is worked
    /// out without asking the field; the field tells of every change.
    text: String,
    /// How many entries the list shows at most.
    limit: usize,
    /// The field that narrows the list. The page owns it for as long as it
    /// lives, so that it keeps its content while the page is hidden.
    field: Entity<TextField>,
    /// The focus handles of the stops that are no field.
    handles: HashMap<Stop, FocusHandle>,
    /// The stops of the frame that is shown, in the order of reading.
    order: Vec<Stop>,
    /// In which block of the page a stop is, for scrolling to it.
    place: HashMap<Stop, usize>,
    /// How many stops of `order` have a place already.
    placed: usize,
    /// The stop to bring into view with the next frame.
    reveal: Option<Stop>,
    /// Held here and not by the element, so that the page is where the user
    /// left it when its owner shows it again.
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<AuditPageEvent> for AuditPage {}

impl AuditPage {
    pub fn new(state: AuditState, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            let mut field = TextField::new(cx);
            field.set_placeholder(t!("audit.search").into_owned(), cx);
            field
        });
        let subscription =
            cx.subscribe(&field, |this: &mut Self, _, event: &TextFieldEvent, cx| {
                // Escape is taken on its way to the field, and Enter has nothing
                // to do: the list follows every key.
                if *event == TextFieldEvent::Changed {
                    this.text_changed(cx);
                }
            });
        Self {
            state,
            now: None,
            filter: AuditFilter::All,
            text: String::new(),
            limit: SHOWN_AT_ONCE,
            field,
            handles: HashMap::new(),
            order: Vec::new(),
            place: HashMap::new(),
            placed: 0,
            reveal: None,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    pub fn state(&self) -> &AuditState {
        &self.state
    }

    /// Replaces everything the page shows. The filter and the text stay;
    /// the list starts again at its first [`SHOWN_AT_ONCE`] entries.
    pub fn set_state(&mut self, state: AuditState, cx: &mut Context<Self>) {
        if self.state == state {
            return;
        }
        self.state = state;
        self.limit = SHOWN_AT_ONCE;
        cx.notify();
    }

    /// The time "now" in milliseconds since the Unix epoch, for "3 min
    /// ago"; the owner sets it when it sets the state, tests set a fixed
    /// one. Without it durations are left out. The page says which moment
    /// its durations count up to.
    pub fn set_now(&mut self, now: u64, cx: &mut Context<Self>) {
        if self.now != Some(now) {
            self.now = Some(now);
            cx.notify();
        }
    }

    /// Which entries the list shows.
    pub fn filter(&self) -> AuditFilter {
        self.filter
    }

    /// The text that narrows the list, as it stands in the field.
    pub fn search(&self) -> &str {
        &self.text
    }

    /// The rows of the list as they are shown: the newest entry first, of
    /// those that pass the filter and the text, no more than the list
    /// shows.
    pub fn lines(&self) -> Vec<LogLine> {
        self.view().lines
    }

    /// How many entries the page has: what it was given, at most
    /// [`MOST_ENTRIES`], and none while there is no log in this run.
    pub fn total(&self) -> usize {
        self.entries().len()
    }

    /// How many of all entries were refused.
    pub fn refused(&self) -> usize {
        self.view().refused
    }

    /// How many entries pass the filter and the text, shown or not.
    pub fn matching(&self) -> usize {
        self.view().matching
    }

    /// How many entries that pass are not in the list yet.
    pub fn left(&self) -> usize {
        let view = self.view();
        view.matching - view.lines.len()
    }

    /// The sentences beside the controls: how many entries the list shows
    /// of how many, and how many of all were refused.
    pub fn count(&self) -> String {
        let view = self.view();
        count_text(view.lines.len(), view.total, view.refused)
    }

    /// The line under the count: that times are UTC, and the moment
    /// durations count up to once the owner has said it.
    pub fn times(&self) -> String {
        match self.now {
            Some(now) => {
                let day = utc_day(now);
                let time = utc_time(now);
                t!("audit.times_as_of", day = day, time = time).into_owned()
            }
            None => t!("audit.times").into_owned(),
        }
    }

    /// The entries the page works with: the newest [`MOST_ENTRIES`] of what
    /// it was given, the newest last. None while there is no log in this
    /// run: the page then shows no list, and counts none.
    fn entries(&self) -> &[LogRow] {
        if self.state.unavailable.is_some() {
            return &[];
        }
        let given = &self.state.entries;
        &given[given.len().saturating_sub(MOST_ENTRIES)..]
    }

    /// What the list shows, worked out from the state, the filter and the
    /// text. Nothing of it is kept between two frames, so nothing of it can
    /// go stale. Only the rows that are shown are made.
    fn view(&self) -> View {
        let needle = needle(&self.text);
        let entries = self.entries();
        let mut lines = Vec::with_capacity(self.limit.min(entries.len()));
        let mut matching = 0;
        let mut refused = 0;
        for entry in entries.iter().rev() {
            if is_refused(entry) {
                refused += 1;
            }
            if !fits(entry, self.filter, &needle) {
                continue;
            }
            if matching < self.limit {
                lines.push(line(entry, self.now));
            }
            matching += 1;
        }
        View {
            lines,
            matching,
            total: entries.len(),
            refused,
        }
    }

    /// The field tells that its text is another one.
    fn text_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.field.read(cx).text().to_owned();
        if text != self.text {
            self.text = text;
            self.limit = SHOWN_AT_ONCE;
            cx.notify();
        }
    }

    /// Chooses an option of the filter.
    fn pick(&mut self, filter: AuditFilter, cx: &mut Context<Self>) {
        if self.filter != filter {
            self.filter = filter;
            self.limit = SHOWN_AT_ONCE;
            cx.notify();
        }
    }

    /// The arrow keys in the filter: to the option before or after. The
    /// ends are ends.
    fn step_filter(&mut self, forward: bool, cx: &mut Context<Self>) {
        let options = AuditFilter::ALL;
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

    /// Takes back the filter and the text: every entry passes again.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter = AuditFilter::All;
        self.text.clear();
        // The field does not tell of a text it was given.
        self.field.update(cx, |field, cx| field.set_text("", cx));
        self.limit = SHOWN_AT_ONCE;
        // The action is gone with the next frame. The keyboard goes to the
        // filter, which shows what was done.
        self.focus_stop(Stop::Filter, window, cx);
    }

    /// The focus handle of a stop. The field has its own.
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

    /// The focus handle of a stop that is being built: the stop takes the
    /// next place in the order of Tab.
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

    /// The stop of the shown frame that has the keyboard.
    fn focused_stop(&self, window: &Window, cx: &App) -> Option<Stop> {
        self.order
            .iter()
            .copied()
            .find(|stop| self.has_keyboard(*stop, window, cx))
    }

    /// Whether the keyboard is on something of this page, shown or not.
    fn owns_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle.is_focused(window)
            || self.field.focus_handle(cx).is_focused(window)
            || self
                .handles
                .values()
                .any(|handle| handle.is_focused(window))
    }

    /// Whether the keys that scroll are for the page: not while the field
    /// has the keyboard. Nothing moves the page under what is being typed.
    fn reads(&self, window: &Window, cx: &App) -> bool {
        !self.field.focus_handle(cx).is_focused(window)
    }

    /// Gives the keyboard to a stop and brings it into view.
    fn focus_stop(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.handle(stop, cx);
        handle.focus(window, cx);
        self.reveal = Some(stop);
        cx.notify();
    }

    /// Tab and Shift+Tab: to the next stop or the one before, round the
    /// ends.
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.order.len();
        let at = self
            .focused_stop(window, cx)
            .and_then(|stop| self.order.iter().position(|other| *other == stop));
        let stop = match at {
            Some(at) if forward => self.order[(at + 1) % count],
            Some(at) => self.order[(at + count - 1) % count],
            // On the page itself: to the way back, which is the first stop.
            None => match self.order.first() {
                Some(first) => *first,
                None => return,
            },
        };
        if stop == Stop::Search {
            // As everywhere: what a field holds is selected when Tab comes
            // to it, so that typing replaces it.
            self.field.update(cx, |field, cx| field.select_all(cx));
        }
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
    fn page_step(&self) -> f32 {
        let room = f32::from(self.scroll.bounds().size.height);
        (room - 2. * ROW_HEIGHT).max(ROW_HEIGHT)
    }

    /// An action was used, by a click or by a key.
    fn pressed(&mut self, stop: Stop, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            // Where the keyboard goes from here is up to the owner.
            Act::Close => cx.emit(AuditPageEvent::Closed),
            Act::Pick(filter) => {
                self.focus_stop(stop, window, cx);
                self.pick(filter, cx);
            }
            // The list is the one the owner gave until it gives another.
            Act::Refresh => {
                self.focus_stop(stop, window, cx);
                cx.emit(AuditPageEvent::RefreshRequested);
            }
            Act::Clear => self.clear(window, cx),
            Act::ShowOlder => {
                // The keyboard is where the hand is, but the page stays
                // where it is: the older entries appear where the action
                // stood, and that is where reading goes on.
                let handle = self.handle(stop, cx);
                handle.focus(window, cx);
                self.limit = self.limit.saturating_add(SHOWN_AT_ONCE);
            }
        }
        cx.notify();
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(AuditPageEvent::Closed);
    }

    /// Escape in the field. The field would tell its owner; the page takes
    /// the key on its way there and is left, as from anywhere else.
    fn field_cancelled(
        &mut self,
        _: &text_field::Cancel,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        cx.emit(AuditPageEvent::Closed);
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step(true, window, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step(false, window, cx);
    }

    fn scroll_up(&mut self, _: &ScrollUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(-SCROLL_STEP, cx);
        }
    }

    fn scroll_down(&mut self, _: &ScrollDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(SCROLL_STEP, cx);
        }
    }

    fn page_up(&mut self, _: &PageUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(-self.page_step(), cx);
        }
    }

    fn page_down(&mut self, _: &PageDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(self.page_step(), cx);
        }
    }

    fn scroll_to_top(&mut self, _: &ScrollToTop, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }
    }

    fn scroll_to_bottom(
        &mut self,
        _: &ScrollToBottom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reads(window, cx) {
            self.scroll.scroll_to_bottom();
            cx.notify();
        }
    }

    /// Runs when the frame is built and its stops are known: brings a stop
    /// into view, and sees to it that the keyboard is on a stop that is
    /// shown if it is on this page at all.
    fn settle_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(stop) = self.reveal.take() {
            self.bring_into_view(stop);
        }
        // The page moves the keyboard only while it has it, and only when
        // it is on the page itself or on something that is gone.
        if !self.owns_keyboard(window, cx) || self.focused_stop(window, cx).is_some() {
            return;
        }
        // To the way back and nowhere else: a stray Enter then leaves the
        // page and changes nothing on it.
        let handle = self.handle(Stop::Back, cx);
        // Not now: the frame is half built with the keyboard where it was.
        // Moving it afterwards draws one more frame with it in its place.
        window.defer(cx, move |window, cx| handle.focus(window, cx));
    }

    /// Scrolls the page as little as it takes to show the block a stop is
    /// in. The scroll handle does that while the frame is laid out.
    fn bring_into_view(&self, stop: Stop) {
        match self.place.get(&stop) {
            // The first block is the head of the page: with it the page is
            // at its very top, the room above the head included.
            Some(0) => self.scroll.set_offset(point(px(0.), px(0.))),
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
        let (text, frame): (u32, Hsla) = match tone {
            Tone::Framed => (TEXT, rgb(LINE).into()),
            Tone::Quiet => (TEXT_MUTED, transparent_black()),
        };
        let frame = if handle.is_focused(window) {
            rgb(TEXT).into()
        } else {
            frame
        };
        div()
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
            )
            .h(px(ROW_HEIGHT))
            .flex_none()
            .px(px(PAD - OUTLINE))
            .flex()
            .items_center()
            .border_1()
            .border_color(frame)
            .rounded(px(RADIUS))
            .whitespace_nowrap()
            .text_color(rgb(text))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(label)
    }

    /// The filter: its options side by side, the chosen one marked. The
    /// keyboard stops at the filter as a whole.
    fn filter_choice(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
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
            .flex_none()
            .flex()
            .items_center();
        for filter in AuditFilter::ALL {
            let on = filter == chosen;
            let selector = filter.selector();
            group = group.child(
                div()
                    .id(selector)
                    .debug_selector(move || selector.into())
                    .h(px(ROW_HEIGHT))
                    .flex_none()
                    .px(px(PAD - OUTLINE))
                    .flex()
                    .items_center()
                    .gap(px(PAD))
                    .border_1()
                    .border_color(outline(focused && on))
                    .rounded(px(RADIUS))
                    .whitespace_nowrap()
                    .text_color(rgb(if on { TEXT } else { TEXT_MUTED }))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(TEXT)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.pressed(Stop::Filter, Act::Pick(filter), window, cx);
                        }),
                    )
                    .child(choice_mark(on))
                    .child(filter.label()),
            );
        }
        group
    }

    /// The cell of the field: it takes the room the other controls leave,
    /// and the field's place in the order of Tab.
    fn search_cell(&mut self) -> Div {
        self.order.push(Stop::Search);
        div()
            .debug_selector(|| "audit-search".into())
            .flex_1()
            .min_w(px(FIELD_MIN_WIDTH))
            .child(self.field.clone())
    }

    /// The head row: the name of the page, and at its right end the way
    /// back to the panes.
    fn head(&mut self, blocks: &mut Vec<AnyElement>, window: &Window, cx: &mut Context<Self>) {
        let title = div()
            .min_w_0()
            .truncate()
            .font_family(PROSE_FONT)
            .text_size(px(PROSE_HEADING))
            .line_height(px(ROW_HEIGHT))
            .text_color(rgb(TEXT))
            .child(t!("audit.title").into_owned());
        let back = self.button(
            Button {
                stop: Stop::Back,
                act: Act::Close,
                selector: "audit-back",
                label: t!("audit.back").into_owned(),
                tone: Tone::Quiet,
            },
            window,
            cx,
        );
        let head = block()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(PAD))
            .child(title)
            .child(back);
        self.push(blocks, head);
    }

    /// What the log is and what it never holds; then, as the one loud thing
    /// on the page, that Mimir keeps no other log, and what that means.
    fn about_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        let what = prose(t!("audit.what").into_owned()).debug_selector(|| "audit-what".into());
        self.push(blocks, block().mt(px(PAD)).child(what));

        let sentence = div()
            .font_family(PROSE_FONT)
            .text_size(px(PROSE_HEADING))
            .line_height(px(ROW_HEIGHT))
            .child(t!("audit.no_other_log").into_owned());
        let statement = block()
            .debug_selector(|| "audit-no-other-log".into())
            .mt(px(2. * PAD))
            .flex()
            .flex_col()
            .gap(px(PAD_SMALL))
            .text_color(rgb(TEXT))
            .child(sentence)
            .child(prose(t!("audit.no_other_log_means").into_owned()));
        self.push(blocks, statement);
    }

    /// Where the log is on disk, what the files there are, and how many of
    /// their lines could not be read.
    fn disk_block(&mut self, blocks: &mut Vec<AnyElement>) {
        // A directory that is not known steps back, the way an empty list
        // does.
        let (directory, colour) = match &self.state.directory {
            Some(path) => (path.display().to_string(), TEXT),
            None => (t!("audit.directory_unknown").into_owned(), TEXT_FAINT),
        };
        let directory = pair(t!("audit.directory").into_owned(), directory, colour)
            .debug_selector(|| "audit-directory".into());
        let most = MOST_ENTRIES;
        let files = prose(t!("audit.files", count = most).into_owned());
        // Lines that could not be read are missing from the list below: the
        // page says so, as bright as text that is read.
        let damaged = damaged_text(self.state.damaged).map(|text| {
            prose(text)
                .text_color(rgb(TEXT))
                .debug_selector(|| "audit-damaged".into())
        });
        let disk = block()
            .mt(px(2. * PAD))
            .flex()
            .flex_col()
            .gap(px(PAD_SMALL))
            .child(directory)
            .child(files)
            .children(damaged);
        self.push(blocks, disk);
    }

    /// Why there is no log in this run, and that there is nothing to show
    /// for that reason. Nothing stands below it.
    fn unavailable_block(&mut self, blocks: &mut Vec<AnyElement>, reason: String) {
        // The reason comes from the program and is shown as it is.
        let reason = prose(reason)
            .text_color(rgb(TEXT))
            .debug_selector(|| "audit-unavailable".into());
        let empty = prose(t!("audit.empty_unavailable").into_owned())
            .debug_selector(|| "audit-empty".into());
        let none = block()
            .mt(px(2. * PAD))
            .flex()
            .flex_col()
            .gap(px(PAD_SMALL))
            .child(reason)
            .child(empty);
        self.push(blocks, none);
    }

    /// The entries: how one is read, the controls with the count beside
    /// them, and the list or what stands in its place.
    fn entry_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let title = section_title(t!("audit.entries").into_owned());
        self.push(blocks, block().child(title));
        let reading = prose(t!("audit.reading").into_owned());
        self.push(blocks, block().child(reading));

        let filter = self.filter_choice(window, cx);
        let search = self.search_cell();
        let again = self.button(
            Button {
                stop: Stop::Again,
                act: Act::Refresh,
                selector: "audit-again",
                label: t!("audit.again").into_owned(),
                tone: Tone::Quiet,
            },
            window,
            cx,
        );
        // The options reach to the edge of the column, so that their marks
        // stand at the text's edge. Where the room is too narrow for all
        // three controls, the row takes another line.
        let controls = bare_block()
            .mt(px(PAD))
            .pr(px(PAD))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(PAD))
            .child(filter)
            .child(search)
            .child(again);
        self.push(blocks, controls);

        let view = self.view();
        if view.total == 0 {
            // No entry and lines that could not be read: "nothing was
            // written" would not be true.
            let text = if self.state.damaged > 0 {
                t!("audit.empty_damaged").into_owned()
            } else {
                t!("audit.empty").into_owned()
            };
            let empty = prose(text).debug_selector(|| "audit-empty".into());
            self.push(blocks, block().mt(px(2. * PAD)).child(empty));
            return;
        }

        // The count is a fact of the moment: it is as bright as text that
        // is read.
        let count = prose(count_text(view.lines.len(), view.total, view.refused))
            .text_color(rgb(TEXT))
            .debug_selector(|| "audit-count".into());
        let times = div()
            .debug_selector(|| "audit-times".into())
            .text_size(px(TEXT_SMALL))
            .child(self.times());
        let beside = block()
            .mt(px(PAD_SMALL))
            .flex()
            .flex_col()
            .child(count)
            .child(times);
        self.push(blocks, beside);

        if view.lines.is_empty() {
            let with_text = !needle(&self.text).is_empty();
            let none = prose(none_text(self.filter, with_text))
                .debug_selector(|| "audit-none-match".into());
            self.push(blocks, block().mt(px(2. * PAD)).child(none));
            let clear = self.button(
                Button {
                    stop: Stop::Clear,
                    act: Act::Clear,
                    selector: "audit-clear",
                    label: t!("audit.clear").into_owned(),
                    tone: Tone::Framed,
                },
                window,
                cx,
            );
            self.push(blocks, block().mt(px(PAD)).flex().child(clear));
            return;
        }

        // The entries of a day stand under its date, with a line between
        // two days: a time alone would not say which day it belongs to.
        let mut day: Option<&str> = None;
        for (index, line) in view.lines.iter().enumerate() {
            if day != Some(line.day.as_str()) {
                if day.is_some() {
                    self.push(blocks, block().flex().flex_col().child(hairline()));
                }
                self.push(blocks, day_row(index, &line.day));
                day = Some(line.day.as_str());
            }
            self.push(blocks, log_row(index, line));
        }

        let left = view.matching - view.lines.len();
        if left == 0 {
            return;
        }
        let more = self.button(
            Button {
                stop: Stop::More,
                act: Act::ShowOlder,
                selector: "audit-more",
                label: older_text(left.min(SHOWN_AT_ONCE)),
                tone: Tone::Framed,
            },
            window,
            cx,
        );
        let note = div()
            .debug_selector(|| "audit-left".into())
            .min_w_0()
            .child(left_text(left));
        let older = block()
            .mt(px(PAD))
            .flex()
            .items_center()
            .gap(px(PAD))
            .child(more)
            .child(note);
        self.push(blocks, older);
    }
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
        .max_w(px(COLUMN_WIDTH + 2. * PAD))
}

/// A block whose content keeps away from the edges of the column.
fn block() -> Div {
    bare_block().px(px(PAD))
}

/// A sentence that explains, in the typeface of prose.
fn prose(text: String) -> Div {
    div()
        .max_w(px(PROSE_WIDTH))
        .font_family(PROSE_FONT)
        .text_size(px(PROSE_SIZE))
        .line_height(px(PROSE_LINE))
        .child(text)
}

/// A cell of a row that is as wide as its column, whatever stands in it.
fn cell(width: f32) -> Div {
    div().w(px(width)).flex_none()
}

/// A name and its value in one row. The value is what is read; it takes
/// another line where it does not fit and is never cut short.
fn pair(name: String, value: String, value_colour: u32) -> Div {
    div()
        .min_h(px(ROW_HEIGHT))
        .py(px(ROW_INSET))
        .flex()
        .items_start()
        .gap(px(PAD))
        .child(cell(FIRST_COLUMN).child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(rgb(value_colour))
                .child(value),
        )
}

/// The mark of an option: a frame, filled in the middle if it is the
/// chosen one. The choice is told by a shape, not by a colour.
fn choice_mark(on: bool) -> Div {
    div()
        .size(px(MARK_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(rgb(if on { TEXT } else { TEXT_MUTED }))
        .rounded(px(RADIUS))
        .when(on, |mark| {
            mark.child(div().size(px(MARK_SIZE - 6.)).bg(rgb(TEXT)))
        })
}

/// The date above the entries of a day: small, like the name of a group.
/// It carries the place of the first entry under it.
fn day_row(index: usize, day: &str) -> Div {
    block()
        .debug_selector(move || format!("audit-day-{index}"))
        .mt(px(PAD_SMALL))
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .text_size(px(TEXT_SMALL))
        .child(day.to_owned())
}

/// An entry of the log. The first line says what was called and what
/// became of it, in columns that can be read down the page; the second
/// says who called, and how long ago.
fn log_row(index: usize, line: &LogLine) -> Div {
    let outcome = div().flex_1().min_w_0().child(line.outcome.clone());
    // A refusal is told by its words, by their weight and by a bar at the
    // edge, not by a colour: red is the lamp of an agent that failed.
    let outcome = if line.refused {
        outcome.text_color(rgb(TEXT)).font_weight(FontWeight::BOLD)
    } else {
        outcome
    };
    let what = div()
        .flex()
        .items_start()
        .gap(px(PAD))
        .child(cell(FIRST_COLUMN).child(line.time.clone()))
        .child(
            cell(TOOL_COLUMN)
                .text_color(rgb(TEXT))
                .child(line.tool.clone()),
        )
        .child(cell(PANE_COLUMN).children(line.pane.clone()))
        .child(cell(LEVEL_COLUMN).children(line.level.clone()))
        .child(outcome);
    // A client that gave no name is said to have given none: an empty place
    // would say nothing.
    let client = if line.client.is_empty() {
        div()
            .text_color(rgb(TEXT_FAINT))
            .child(t!("audit.unnamed").into_owned())
    } else {
        div().child(line.client.clone())
    };
    let who = div()
        .flex()
        .items_start()
        .gap(px(PAD))
        .child(
            cell(FIRST_COLUMN)
                .text_color(rgb(TEXT_FAINT))
                .children(line.ago.clone()),
        )
        .child(div().min_w_0().child(line.role.clone()))
        .child(client.flex_1().min_w_0());
    block()
        .debug_selector(move || format!("audit-row-{index}"))
        .relative()
        .py(px(ROW_INSET))
        .flex()
        .flex_col()
        .child(what)
        .child(who)
        .when(line.refused, |row| {
            row.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(REFUSAL_BAR))
                    .bg(rgb(TEXT)),
            )
        })
}

impl Focusable for AuditPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AuditPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.order.clear();
        self.place.clear();
        self.placed = 0;

        let mut blocks = Vec::new();
        self.head(&mut blocks, window, cx);
        self.about_blocks(&mut blocks);
        self.disk_block(&mut blocks);
        match self.state.unavailable.clone() {
            Some(reason) => self.unavailable_block(&mut blocks, reason),
            None => self.entry_blocks(&mut blocks, window, cx),
        }
        self.settle_keyboard(window, cx);

        // The page scrolls as one, and its blocks are its only children:
        // the scroll handle counts them the way `place` does. It sets no
        // background: see the module documentation.
        div()
            .id("audit-page")
            .debug_selector(|| "audit-page".into())
            .size_full()
            .p(px(PAD))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::scroll_up))
            .on_action(cx.listener(Self::scroll_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::scroll_to_top))
            .on_action(cx.listener(Self::scroll_to_bottom))
            .capture_action(cx.listener(Self::field_cancelled))
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                // A click beside the controls leaves the keyboard where it
                // is.
                if this.owns_keyboard(window, cx) {
                    window.prevent_default();
                }
            }))
            .font_family(MONO_FONT)
            .text_size(px(TEXT_SIZE))
            .line_height(px(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .children(blocks)
    }
}
