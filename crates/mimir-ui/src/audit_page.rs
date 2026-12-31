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
//! The page is built like a pane, from what all pages share
//! ([`crate::page`]): a band with its name and its actions, the log under
//! the band from the first row on, and the sentences that explain in a rail
//! beside the log. Whoever opens the page to check what a client did sees
//! entries, not paragraphs.
//!
//! ```text
//! +-------------------------------------------------------------------------+
//! | Log                                    [Read again] [Back to the panes] |
//! +------------------------------------------------------+------------------+
//! | [#] All 450  [ ] Refused 12  [ ] Carried out 201     | Mimir keeps no   |
//! | [ client, tool or pane          ]                    | other log.       |
//! | The list shows 200 of 450 entries. 12 of all ...     | What that means. |
//! | Times are UTC. Durations count up to ...             |                  |
//! | Time     Result                   Tool        Pane   | What the log     |
//! | 2026-12-19 ----------------------------------------- | holds            |
//! | 14:03:07 x refused: no valid key  write_text  pane 3 | ...              |
//! | 14:03:05 o allowed                write_text  pane 3 |                  |
//! | 14:03:02 v done                   list_panes         | Kept in          |
//! | 2026-12-18 ----------------------------------------- | /home/../audit   |
//! | 23:59:59 v done                   read_pane   pane 1 | What the files   |
//! | ...                                                  | are.             |
//! | [Show 200 older entries]  250 more can be shown.     |                  |
//! |                                                      | How an entry is  |
//! |                                                      | read             |
//! +------------------------------------------------------+------------------+
//!   main part: it scrolls                                  rail: it stays
//! ```
//!
//! - **The band** holds the name of the page, "Read again" and, last, the
//!   way back. It is never scrolled away. Without a log in this run there
//!   is nothing to read again, and the band holds the way back alone.
//! - **The main part** starts with the controls: the filter, each option
//!   with the number of entries it stands for, and the field. Under them
//!   the count and the note about times, then the table. Where there is no
//!   table, what is said instead stands in its place: why there is no log,
//!   that the log is empty, or that nothing passes the filter, with the
//!   action that undoes it.
//! - **Lines of the log that could not be read** are missing from the
//!   list. That is a fact about how complete the list is, so it is said
//!   with the count, right under it and as bright, and not among the notes:
//!   nobody reads "8 of 8 entries" without reading that three lines are
//!   not among them. Where the list is empty it stands above the sentence
//!   that says so.
//! - **The table** has the names of its columns above it and one row for
//!   each entry: the time, a mark with what became of the call in words,
//!   the tool, the pane, the level, and who called (role and name). The row
//!   ends with how long ago that was, faint, at its right edge. All of that
//!   is one line from [`ONE_ROW_FROM`] on, which the main part always has
//!   beside the rail. In a main part narrower than that, the row wraps like
//!   a line of text: who called and how long ago go to a second line. That
//!   line starts under the second column, so that the first column holds
//!   times and nothing else and the eye finds the start of every entry. A
//!   cell takes another line rather than cut its words short: a name goes
//!   under its role, a long reason for a refusal goes on. The words "pane"
//!   and "level" stay in the cells although the columns have names: a row
//!   can be read alone when the names are scrolled away.
//! - **The date of a day** stands on a rule above the entries of that day:
//!   a time alone would not say which day it belongs to.
//! - **The marks** are those of agents ([`AgentState::mark`]): a tick for a
//!   call that was carried out, a cross for one that was refused, an open
//!   ring for one that passed the checks and of which nothing more is known
//!   yet. A refused call is told by its cross and by brighter, heavier
//!   words, not by the red lamp: that one belongs to agents. The column of
//!   marks is what the eye runs down; there is no bar at the edge of a row
//!   beside it.
//! - **The notes** stand in the rail, or under the log in a window too
//!   narrow for both: that Mimir keeps no other log but the record of the agents and what that means,
//!   what the log holds and never holds, where it is kept and what the
//!   files are, and how an entry is read. The one loud thing is the
//!   sentence that Mimir keeps no other log but the record of the agents, because it is what the page
//!   vouches for: it is heavier than everything around it, and what it
//!   means is as bright as text that is read.
//! - **The actions** have frames. The one that is the next step where it
//!   stands (showing older entries, undoing a filter that nothing passes)
//!   is filled.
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
//! order in which they are read, and Tab walks exactly that order: the band
//! with "Read again" and the way back, then the filter, the field, and the
//! action under them. The filter is one stop; the left and right arrow keys
//! move inside it. Enter and Space press the action with the keyboard,
//! which has its frame in the colour of text; the field has its brighter
//! border.
//!
//! The up and down arrow keys, Page Up, Page Down, Home and End scroll the
//! main part, so that the log can be read without a pointer. A stop of the
//! main part is brought into view when the keyboard comes to it; the band
//! needs none of that. Where the window is too low for the notes in the
//! rail, the same keys move the rail as well, so that no sentence is out of
//! reach without a pointer. The keys do not scroll while the field has the
//! keyboard: there Home and End move the cursor, and nothing moves the page
//! under what is being typed. Escape leaves the page from anywhere.
//!
//! The keyboard is not left on the page itself: when it arrives there, it
//! goes on to the way back, never to a control that changes something.
//!
//! Like the other pages this one sets no background of its own behind the
//! log or the notes: a cleared window is black already, and with software
//! rendering every painted area costs time on each key press. The band,
//! the buttons and the field are small.

mod core_log;
mod heard;

use std::collections::HashMap;
use std::path::PathBuf;

pub use core_log::unwritten_text;

use gpui::{
    actions, div, point, prelude::*, px, rgb, AnyElement, App, Context, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, MouseDownEvent, ScrollHandle,
    Stateful, Subscription, Window,
};
use rust_i18n::t;

use crate::ai_page::{
    as_data, damaged_text, outcome_text, role_text, span_text, utc_day, utc_time, LogLine,
    LogOutcome, LogRow,
};
use crate::page::{self, Tone};
use crate::page_layout::{self, LaidOut, PageLayout};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    self, m, AgentState, INDENT, MONO_FONT, PAD, PAD_SMALL, RADIUS, ROW_HEIGHT, SURFACE_RAISED,
    TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE, TEXT_SMALL,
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

/// Above and below one line of text, so that it is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
/// How wide a sentence gets at most where it stands in the main part: about
/// 70 characters.
const PROSE_WIDTH: f32 = INDENT * 32.;
/// The column with the time of an entry: 8 cells, "23:59:59".
const TIME_COLUMN: f32 = INDENT * 4.;
/// The column with what became of a call: 24 cells, 2 for the mark and 22
/// for the words. Longer ones take another line, between two words.
const RESULT_COLUMN: f32 = INDENT * 12.;
/// As wide as it gets where the row has room to spare: 30 cells, so that the
/// longest words for a refusal take two lines and not three.
const RESULT_COLUMN_MOST: f32 = INDENT * 15.;
/// The mark before the words, and the blank after it: 2 cells.
const MARK_COLUMN: f32 = INDENT;
/// The column with the name of a tool: 22 cells, as many as the longest name
/// has (`show_terminal_overview`). A name has no blank to break at, and one that
/// goes on in the next line reads as two.
const TOOL_COLUMN: f32 = INDENT * 11.;
/// The columns with the pane and with the level of an entry: 8 cells each.
const PANE_COLUMN: f32 = INDENT * 4.;
const LEVEL_COLUMN: f32 = INDENT * 4.;
/// The least the column with the role and the name of a client is wide: 22
/// cells, as many as "MCP client claude-code" has. It takes the room the
/// other columns leave, and a name that finds none beside its role stands under
/// it.
const WHO_MIN_WIDTH: f32 = INDENT * 11.;
/// The cell at the end of a row that says how long ago: 12 cells, room for
/// "59 min ago".
const AGO_COLUMN: f32 = INDENT * 6.;
/// The least width of the main part in which an entry is one row of the
/// table with everything in it, how long ago included: the seven columns,
/// the gaps between them and the room at the two edges. In a narrower main
/// part the end of a row goes to a second line.
pub const ONE_ROW_FROM: f32 = TIME_COLUMN
    + RESULT_COLUMN
    + TOOL_COLUMN
    + PANE_COLUMN
    + LEVEL_COLUMN
    + WHO_MIN_WIDTH
    + AGO_COLUMN
    + 8. * PAD;
/// The mark of an option of the filter, a square frame.
const MARK_SIZE: f32 = 11.;
/// The least and the most the field is wide: 16 and 40 cells. With less
/// room than the least the row of controls takes another line.
const FIELD_MIN_WIDTH: f32 = INDENT * 8.;
const FIELD_MAX_WIDTH: f32 = INDENT * 20.;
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
    /// Lines of Mimir's own log that could not be written so far, and those
    /// of this run that are lost (`mimir_core::security_log`).
    pub core_waiting: u64,
    pub core_lost: u64,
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
    matches!(entry.outcome, LogOutcome::Refused(_)) && !is_failed_change(entry)
}

/// Whether the entry is the second one about a change of the user's, which
/// says that it failed (`mimir_core::audit::change`; and the removal of a
/// host key, which has entries of its own). Nobody refused anything there.
fn is_failed_change(entry: &LogRow) -> bool {
    use mimir_core::audit;
    let is_change = audit::change::UsersChange::of_word(&entry.tool).is_some()
        || audit::HOST_KEY_ACTIONS.contains(&entry.tool.as_str());
    is_change && matches!(&entry.outcome, LogOutcome::Refused(code) if code == "busy")
}

/// What became of what the entry speaks of, in words.
fn came_of(entry: &LogRow) -> String {
    if is_failed_change(entry) {
        t!("audit.change_failed").into_owned()
    } else {
        outcome_text(&entry.outcome)
    }
}

/// Where an address leads. The host is data: a client wrote it, or it came
/// from a remote.
fn address_text(address: &mimir_core::audit::LoggedAddress) -> String {
    let Some(site) = address.site() else {
        let bytes = address.unreadable_bytes().unwrap_or(0);
        return t!("audit.address_unreadable", bytes = bytes).into_owned();
    };
    let site = as_data(site);
    let said = match (address.has_path(), address.has_query()) {
        (false, false) => t!("audit.address", address = site),
        (true, false) => t!("audit.address_path", address = site),
        (false, true) => t!("audit.address_query", address = site),
        (true, true) => t!("audit.address_path_query", address = site),
    };
    said.into_owned()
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

/// Whether the client, the tool or the number of the pane holds the text: as the
/// log has them, or in the words the row shows for them.
/// `str::contains` with a text looks for that text and nothing else.
fn holds(entry: &LogRow, needle: &str) -> bool {
    as_data(&entry.client).to_lowercase().contains(needle)
        || client_text(entry).to_lowercase().contains(needle)
        || (is_nameless(entry) && t!("audit.unnamed").to_lowercase().contains(needle))
        || as_data(&entry.tool).to_lowercase().contains(needle)
        || tool_text(entry).to_lowercase().contains(needle)
        || entry
            .pane
            .is_some_and(|pane| pane.to_string().contains(needle))
        || entry
            .profile
            .as_deref()
            .is_some_and(|profile| as_data(profile).to_lowercase().contains(needle))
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

/// The mark of what became of a call: a tick for one that was carried out,
/// a cross for one that was not (refused, or its client left before), an
/// open ring for one that passed the checks and of which nothing more is
/// known. They are the marks of agents, so that a state has one shape
/// everywhere in Mimir.
pub fn outcome_mark(outcome: &LogOutcome) -> &'static str {
    match outcome {
        LogOutcome::Done => AgentState::Done.mark(),
        LogOutcome::Refused(_) | LogOutcome::ClientLeft => AgentState::Failed.mark(),
        LogOutcome::Allowed | LogOutcome::Unknown => AgentState::Working.mark(),
        LogOutcome::Asked => AgentState::Waiting.mark(),
    }
}

/// Marks each entry "allowed" that was written before a question the user
/// did not confirm as "asked". `rows` stand oldest first.
///
/// The gate writes "allowed" before it asks, and a second entry with what
/// became of the call. The log has no id of a call: the second entry is
/// the next one with the same client, tool, pane, level, key, size and
/// address that says more than "allowed". If that one says the user did
/// not confirm, the first was a question that did not go through. Only
/// the word of the row changes, never an entry.
pub fn mark_asked(rows: &mut [LogRow]) {
    let same_call = |first: &LogRow, later: &LogRow| {
        first.role == later.role
            && first.client == later.client
            && first.tool == later.tool
            && first.pane == later.pane
            && first.level == later.level
            && first.key == later.key
            && first.size == later.size
            && first.address == later.address
            && first.profile == later.profile
            && first.local_port == later.local_port
            && first.remote_port == later.remote_port
    };
    let asked: Vec<usize> = (0..rows.len())
        .filter(|&at| rows[at].outcome == LogOutcome::Allowed && rows[at].allowed_by.is_none())
        .filter(|&at| {
            rows[at + 1..]
                .iter()
                .find(|later| same_call(&rows[at], later) && later.outcome != LogOutcome::Allowed)
                .is_some_and(|later| {
                    later.outcome == LogOutcome::Refused("not_confirmed".to_owned())
                })
        })
        .collect();
    for at in asked {
        rows[at].outcome = LogOutcome::Asked;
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

/// What the column of the tool says for an entry: the name of the tool as
/// data, or for what the user had Mimir write into a settings file of
/// Claude Code (the page "Hooks") or switched about simple AI commands in a
/// pane what that was, in words.
pub fn tool_text(entry: &LogRow) -> String {
    // What the password helper did with a stored secret, in words.
    if entry.role == mimir_core::audit::LOGIN {
        return match entry.tool.as_str() {
            "login_secret_given" => t!("audit.tool_login_secret_given").into_owned(),
            "login_secret_withheld" => t!("audit.tool_login_secret_withheld").into_owned(),
            "login_secret_withheld_host_key" => {
                t!("audit.tool_login_secret_withheld_host_key").into_owned()
            }
            // The SSH keys of Mimir, in the same log.
            "login_key_used" => t!("audit.tool_login_key_used").into_owned(),
            "ssh_key_made" => t!("audit.tool_ssh_key_made").into_owned(),
            "ssh_key_deleted" => t!("audit.tool_ssh_key_deleted").into_owned(),
            word => match heard::accepted_key(word) {
                Some(key) => t!(key).into_owned(),
                None => as_data(&entry.tool),
            },
        };
    }
    // What a hook of Claude Code told Mimir.
    if entry.role == mimir_core::audit::HOOK {
        return match heard::hook_key(&entry.tool) {
            Some(key) => t!(key).into_owned(),
            None => as_data(&entry.tool),
        };
    }
    // A client that gave its place among the connections to another.
    match entry.tool.as_str() {
        mimir_core::audit::GAVE_WAY => return t!("audit.tool_gave_way").into_owned(),
        mimir_core::audit::GAVE_WAY_LOSING => return t!("audit.tool_gave_way_losing").into_owned(),
        mimir_core::audit::NO_HELLO => return t!("audit.tool_no_hello").into_owned(),
        mimir_core::audit::HELLO_WRONG_PROGRAM => {
            return t!("audit.tool_hello_wrong_program").into_owned()
        }
        _ => {}
    }
    // The words of the user's role, and those of what the core saw by
    // itself on a host (`audit::CORE`).
    if entry.role != mimir_core::audit::USER && entry.role != mimir_core::audit::CORE {
        return as_data(&entry.tool);
    }
    let key = match entry.tool.as_str() {
        "hooks_user_written" => "audit.tool_hooks_user_written",
        "hooks_mimir_written" => "audit.tool_hooks_mimir_written",
        "hooks_user_recommended_on" => "audit.tool_hooks_user_recommended_on",
        "hooks_user_recommended_off" => "audit.tool_hooks_user_recommended_off",
        "hooks_mimir_recommended_on" => "audit.tool_hooks_mimir_recommended_on",
        "hooks_mimir_recommended_off" => "audit.tool_hooks_mimir_recommended_off",
        "hooks_user_checking_on" => "audit.tool_hooks_user_checking_on",
        "hooks_user_checking_off" => "audit.tool_hooks_user_checking_off",
        "hooks_mimir_checking_on" => "audit.tool_hooks_mimir_checking_on",
        "hooks_mimir_checking_off" => "audit.tool_hooks_mimir_checking_off",
        "hook_program_as_installed" => "audit.tool_hook_program_as_installed",
        "hook_program_changed" => "audit.tool_hook_program_changed",
        "hook_program_missing" => "audit.tool_hook_program_missing",
        "hook_program_unreadable" => "audit.tool_hook_program_unreadable",
        "hook_program_put_back" => "audit.tool_hook_program_put_back",
        "hook_program_record_unreadable" => "audit.tool_hook_program_record_unreadable",
        "hooks_host_recommended_on" => "audit.tool_hooks_host_recommended_on",
        "hooks_host_recommended_off" => "audit.tool_hooks_host_recommended_off",
        "hooks_host_changed" => "audit.tool_hooks_host_changed",
        "hooks_host_unreadable" => "audit.tool_hooks_host_unreadable",
        "hooks_host_left" => "audit.tool_hooks_host_left",
        "hooks_host_cleared" => "audit.tool_hooks_host_cleared",
        "host_key_removed" => "audit.tool_host_key_removed",
        mimir_core::audit::WAY_CONFIRMED => "audit.tool_way_confirmed",
        "pane_opened_box" => "audit.tool_pane_opened_box",
        "pane_opened_plain" => "audit.tool_pane_opened_plain",
        "simple_commands_on" => "audit.tool_simple_commands_on",
        "simple_commands_off" => "audit.tool_simple_commands_off",
        "auto_mode_on" => "audit.tool_auto_mode_on",
        "auto_mode_off" => "audit.tool_auto_mode_off",
        "auto_mode_inherited" => "audit.tool_auto_mode_inherited",
        "auto_mode_confirmed" => "audit.tool_auto_mode_confirmed",
        "open_mode_on" => "audit.tool_open_mode_on",
        "open_mode_off" => "audit.tool_open_mode_off",
        "open_mode_confirmed" => "audit.tool_open_mode_confirmed",
        "auto_question_allowed" => "audit.tool_auto_question_allowed",
        "auto_question_refused" => "audit.tool_auto_question_refused",
        "developer_mode_on" => "audit.tool_developer_mode_on",
        "developer_mode_off" => "audit.tool_developer_mode_off",
        "developer_ssh_on" => "audit.tool_developer_ssh_on",
        "developer_ssh_off" => "audit.tool_developer_ssh_off",
        "developer_off_at_start_on" => "audit.tool_developer_off_at_start_on",
        "developer_off_at_start_off" => "audit.tool_developer_off_at_start_off",
        "isolation_lifted" => "audit.tool_isolation_lifted",
        "simple_commands_confirmed" => "audit.tool_simple_commands_confirmed",
        "access_confirmed" => "audit.tool_access_confirmed",
        "level_confirmed" => "audit.tool_level_confirmed",
        "developer_mode_confirmed" => "audit.tool_developer_mode_confirmed",
        "developer_ssh_confirmed" => "audit.tool_developer_ssh_confirmed",
        "developer_stays_confirmed" => "audit.tool_developer_stays_confirmed",
        "ai_client_make_confirmed" => "audit.tool_ai_client_make_confirmed",
        "ai_client_level_confirmed" => "audit.tool_ai_client_level_confirmed",
        "ai_client_unpin_confirmed" => "audit.tool_ai_client_unpin_confirmed",
        "ai_client_made" => "audit.tool_ai_client_made",
        "ai_client_removed" => "audit.tool_ai_client_removed",
        "ai_client_level" => "audit.tool_ai_client_level",
        "ai_client_pinned" => "audit.tool_ai_client_pinned",
        "ai_client_unpinned" => "audit.tool_ai_client_unpinned",
        "ai_clients_checked" => "audit.tool_ai_clients_checked",
        "ai_clients_checked_confirmed" => "audit.tool_ai_clients_checked_confirmed",
        "pane_level_confirmed" => "audit.tool_pane_level_confirmed",
        "pane_set_confirmed" => "audit.tool_pane_set_confirmed",
        "pane_level_read" => "audit.tool_pane_level_read",
        "pane_level_navigate" => "audit.tool_pane_level_navigate",
        "pane_level_write" => "audit.tool_pane_level_write",
        "pane_level_all" => "audit.tool_pane_level_all",
        "approval_set_on" => "audit.tool_approval_set_on",
        "approval_set_off" => "audit.tool_approval_set_off",
        "approval_set_saved" => "audit.tool_approval_set_saved",
        "approval_set_removed" => "audit.tool_approval_set_removed",
        "approval_set_imported" => "audit.tool_approval_set_imported",
        "approval_set_confirmed" => "audit.tool_approval_set_confirmed",
        "preset_saved" => "audit.tool_preset_saved",
        "preset_removed" => "audit.tool_preset_removed",
        "preset_confirmed" => "audit.tool_preset_confirmed",
        "preset_applied" => "audit.tool_preset_applied",
        "preset_opened" => "audit.tool_preset_opened",
        "preset_taken_back" => "audit.tool_preset_taken_back",
        "preset_partly" => "audit.tool_preset_partly",
        "preset_ended" => "audit.tool_preset_ended",
        "machine_level_off" => "audit.tool_machine_level_off",
        "standing_held" => "audit.tool_standing_held",
        "standing_counts_confirmed" => "audit.tool_standing_counts_confirmed",
        "bar_list_saved" => "audit.tool_bar_list_saved",
        "bar_list_removed" => "audit.tool_bar_list_removed",
        "local_hook_only_bar" => "audit.tool_local_hook_only_bar",
        "local_hook_asks" => "audit.tool_local_hook_asks",
        "record_deleted" => "audit.tool_record_deleted",
        "record_plain_sealed" => "audit.tool_record_plain_sealed",
        "record_plain_removed" => "audit.tool_record_plain_removed",
        "record_local_off" => "audit.tool_record_local_off",
        "record_local_actions" => "audit.tool_record_local_actions",
        "record_local_prompts" => "audit.tool_record_local_prompts",
        "vault_exported" => "audit.tool_vault_exported",
        "vault_imported" => "audit.tool_vault_imported",
        "vault_master_wrong" => "audit.tool_vault_master_wrong",
        "vault_locked_idle" => "audit.tool_vault_locked_idle",
        "vault_locked_suspend" => "audit.tool_vault_locked_suspend",
        "vault_auto_lock_changed" => "audit.tool_vault_auto_lock_changed",
        "vault_locked_screen" => "audit.tool_vault_locked_screen",
        "vault_locked_key_replaced" => "audit.tool_vault_locked_key_replaced",
        "vault_locked_key_unproved" => "audit.tool_vault_locked_key_unproved",
        "vault_locked_core_ended" => "audit.tool_vault_locked_core_ended",
        "vault_locked_unnamed" => "audit.tool_vault_locked_unnamed",
        "vault_record_key_swapped" => "audit.tool_vault_record_key_swapped",
        "vault_record_key_orphaned" => "audit.tool_vault_record_key_orphaned",
        "vault_limits_lost" => "audit.tool_vault_limits_lost",
        "vault_record_key_anew" => "audit.tool_vault_record_key_anew",
        "vault_ways_changed_while_differing" => "audit.tool_vault_ways_changed_while_differing",
        "vault_ways_changed_while_lost" => "audit.tool_vault_ways_changed_while_lost",
        "vault_ways_confirmed" => "audit.tool_vault_ways_confirmed",
        "vault_given_up_seals" => "audit.tool_vault_given_up_seals",
        "vault_given_up_record_key" => "audit.tool_vault_given_up_record_key",
        "vault_given_up_earlier_record_key" => "audit.tool_vault_given_up_earlier_record_key",
        "vault_given_up_isolation_marks" => "audit.tool_vault_given_up_isolation_marks",
        "vault_given_up_way_record" => "audit.tool_vault_given_up_way_record",
        "vault_given_up_restrictions" => "audit.tool_vault_given_up_restrictions",
        "vault_given_up_log_ends" => "audit.tool_vault_given_up_log_ends",
        "vault_seals_unreadable" => "audit.tool_vault_seals_unreadable",
        "vault_log_cut" => "audit.tool_vault_log_cut",
        "vault_record_cut" => "audit.tool_vault_record_cut",
        "vault_gone_confirmed" => "audit.tool_vault_gone_confirmed",
        "vault_deletions_taken_in" => "audit.tool_vault_deletions_taken_in",
        "vault_attempts_damaged" => "audit.tool_vault_attempts_damaged",
        "vault_opened_unprotected" => "audit.tool_vault_opened_unprotected",
        "seal_confirmed" => "audit.tool_seal_confirmed",
        "seal_discarded" => "audit.tool_seal_discarded",
        "peer_in_isolated_pane" => "audit.tool_peer_in_isolated_pane",
        "peer_not_placed" => "audit.tool_peer_not_placed",
        "seals_started_anew" => "audit.tool_seals_started_anew",
        "seals_settled" => "audit.tool_seals_settled",
        "rights_taken_over" => "audit.tool_rights_taken_over",
        "seals_confirmed_together" => "audit.tool_seals_confirmed_together",
        "session_limits_lifted" => "audit.tool_session_limits_lifted",
        "yes_held_up" => "audit.tool_yes_held_up",
        "yes_not_taken_back" => "audit.tool_yes_not_taken_back",
        mimir_core::audit::YES_VOID => "audit.tool_yes_void",
        mimir_core::audit::KEYRING_FROM_PANE => "audit.tool_keyring_from_pane",
        mimir_core::audit::KEYRING_UNREAD => "audit.tool_keyring_unread",
        word => match core_log::key_of(word) {
            Some(key) => key,
            None => return as_data(&entry.tool),
        },
    };
    t!(key).into_owned()
}

/// The way the user said yes to, as the question showed it: the hosts are
/// data, the reason and the state of Mimir's own file of known hosts are
/// words.
fn way_text(way: &mimir_core::audit::WayDetails) -> String {
    use mimir_proto::ssh::KnownHostsCheck;
    use mimir_proto::ProfileRestriction;

    let host = as_data(&way.host.to_string());
    let why = match way.why {
        ProfileRestriction::VaultLocked => t!("audit.way_locked"),
        ProfileRestriction::SealsUnreadable => t!("audit.way_unreadable"),
        ProfileRestriction::NotConfirmed => t!("audit.way_not_confirmed"),
        ProfileRestriction::ShellSettingsChanged => t!("audit.way_shell_changed"),
        ProfileRestriction::ShellSettingsNotSealed => t!("audit.way_shell_not_sealed"),
    };
    let known_hosts = match way.known_hosts {
        KnownHostsCheck::AsSealed => t!("audit.way_known_hosts_as_sealed"),
        KnownHostsCheck::Differs => t!("audit.way_known_hosts_differ"),
        KnownHostsCheck::NotSealed => t!("audit.way_known_hosts_not_sealed"),
        KnownHostsCheck::NotChecked => t!("audit.way_known_hosts_not_checked"),
    };
    if way.jumps.is_empty() {
        t!(
            "audit.way",
            host = host,
            why = why,
            known_hosts = known_hosts
        )
    } else {
        t!(
            "audit.way_jump",
            host = host,
            jump = crate::way::hops(&way.jumps),
            why = why,
            known_hosts = known_hosts
        )
    }
    .into_owned()
}

/// What the core writes in the place of a name that cannot be used
/// (`mimir_core::access`). No client of the user's can be called so.
const NAMELESS: &str = "unnamed";

/// Whether the name the core gives for a client is none.
pub(crate) fn is_no_name(name: &str) -> bool {
    name.is_empty() || name == NAMELESS
}

/// Whether an entry names nobody.
fn is_nameless(entry: &LogRow) -> bool {
    is_no_name(&entry.client)
}

/// The name of whoever did it. What the user did in the window is said in words;
/// any other name is data.
fn client_text(entry: &LogRow) -> String {
    if is_nameless(entry) {
        // The row says so in words of its own.
        String::new()
    } else if entry.role == mimir_core::audit::USER && entry.client == mimir_core::access::WINDOW {
        t!("audit.in_the_window").into_owned()
    } else {
        as_data(&entry.client)
    }
}

/// An entry as its row shows it, for whoever wants to know that without a
/// window.
pub fn line_of(entry: &LogRow, now: Option<u64>) -> LogLine {
    line(entry, now)
}

/// What named the agent that text or Enter went to unasked, by the word of
/// its entry (`mimir_core::access::TalkMark`): proven on this machine, with
/// its path where the log has it, or said by the host. `None` for any other
/// word. The path is data.
pub fn talk_words(by: &str) -> Option<String> {
    use mimir_core::access::{read_talk_mark, TalkMark};
    let said = match read_talk_mark(by)? {
        TalkMark::Proof(Some(path)) => {
            t!("audit.allowed_by_pane_talking_path", path = as_data(&path))
        }
        TalkMark::Proof(None) => t!("audit.allowed_by_pane_talking"),
        TalkMark::HostSays => t!("audit.allowed_by_pane_talking_host"),
    };
    Some(said.into_owned())
}

/// Why auto mode of a pane ended, by the word of its entry
/// (`mimir_core::access::AUTO_ENDS`); `None` for any other word.
pub fn auto_end_words(by: &str) -> Option<String> {
    let said = match by {
        "pane_isolated" => t!("audit.auto_end_pane_isolated"),
        "pane_closed" => t!("audit.auto_end_pane_closed"),
        "ssh_switched_off" => t!("audit.auto_end_ssh_switched_off"),
        "vault_locked" => t!("audit.auto_end_vault_locked"),
        "run_ended" => t!("audit.auto_end_run_ended"),
        "by_client" => t!("audit.auto_end_by_client"),
        _ => return None,
    };
    Some(said.into_owned())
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
        client: client_text(entry),
        // A key that was sent stands beside the tool: a key is no secret.
        // So does a text size that was set, and that a client gave the
        // pane it opened a name (the name stands on the pane, not here).
        tool: {
            // So do the ports of a port forward: where it listens here and
            // to which port on the host it leads. The host is not logged.
            let tool = match (entry.key.as_deref(), entry.size, entry.local_port) {
                (Some(key), _, _) => format!("{} {}", as_data(&entry.tool), as_data(key)),
                (None, Some(size), _) => format!("{} {size}", as_data(&entry.tool)),
                (None, None, Some(local)) => match entry.remote_port {
                    Some(remote) => format!(
                        "{} {}:{local} \u{2192} {remote}",
                        as_data(&entry.tool),
                        mimir_proto::FORWARD_BIND
                    ),
                    None => format!(
                        "{} {}:{local}",
                        as_data(&entry.tool),
                        mimir_proto::FORWARD_BIND
                    ),
                },
                (None, None, None) => match &entry.host_key {
                    // Which host key went, and for which new one: the host
                    // and the fingerprints are data.
                    Some(key) => format!(
                        "{} {}",
                        tool_text(entry),
                        t!(
                            "audit.host_key",
                            host = as_data(&key.host),
                            line = key.line,
                            old = as_data(&key.old),
                            sent = as_data(&key.sent)
                        )
                    ),
                    None => match &entry.way {
                        // Where the user let a pane go without a seal.
                        Some(way) => format!("{} {}", tool_text(entry), way_text(way)),
                        None => match &entry.void {
                            // Why a yes of the user's came to nothing.
                            Some(void) => {
                                let why = crate::void_texts::line_text(void);
                                format!("{}. {why}", tool_text(entry))
                            }
                            None => tool_text(entry),
                        },
                    },
                },
            };
            // Which program answered as the system's keyring, as data.
            let tool = match entry.keyring.as_deref() {
                Some(program) => {
                    format!("{tool} {}", t!("audit.keyring", program = as_data(program)))
                }
                None => tool,
            };
            // An entry that stands for several says how many.
            let tool = match entry.count {
                Some(count) => format!("{tool} {}", t!("audit.count_of", count = count)),
                None => tool,
            };
            if entry.named {
                format!("{tool} {}", t!("audit.named"))
            } else {
                tool
            }
        },
        // A call is about a pane or about a profile: the one it names
        // stands here. The name of a profile is the user's word: data.
        pane: entry
            .pane
            .map(|pane| t!("audit.pane", pane = pane).into_owned())
            .or_else(|| {
                let profile = as_data(entry.profile.as_deref()?);
                Some(t!("audit.profile", profile = profile).into_owned())
            })
            // A call that opened an address says where it leads.
            .or_else(|| entry.address.as_ref().map(address_text)),
        level: entry
            .level
            .map(|level| t!("audit.level", level = level).into_owned()),
        outcome: match entry.allowed_by.as_deref() {
            // Let through without a question: by what.
            Some("pane") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_pane")
            ),
            Some("developer_ssh") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_developer_ssh")
            ),
            Some("pane_simple") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_pane_simple")
            ),
            Some("pane_auto") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_pane_auto")
            ),
            // A pane that became an open one by the user's one switch.
            Some("open_mode") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_open_mode")
            ),
            Some("answered_before") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_answered_before")
            ),
            // Text and Enter that went to an agent, and what named it there.
            Some(by) if talk_words(by).is_some() => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                talk_words(by).unwrap_or_default()
            ),
            // Why auto mode of a pane ended, where it was not the user's key.
            Some(by) if auto_end_words(by).is_some() => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                auto_end_words(by).unwrap_or_default()
            ),
            // Auto mode taken over, or ended with the pane it was taken over
            // from: that pane, by its number.
            Some(by) if mimir_core::access::names_from_pane(by) => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!(
                    "audit.allowed_by_from_pane",
                    pane = by.trim_start_matches(mimir_core::access::FROM_PANE)
                )
            ),
            Some("shell_prompt") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_shell_prompt")
            ),
            Some("bracketed_paste") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_bracketed_paste")
            ),
            // The user was asked and said yes: by which way the yes came.
            Some("yes_key") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_yes_key")
            ),
            Some("yes_click") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_yes_click")
            ),
            Some("yes_hardware_key") => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                t!("audit.allowed_by_yes_hardware_key")
            ),
            Some(by) => format!(
                "{} {}",
                outcome_text(&entry.outcome),
                match mimir_core::sets::read_allowed_by(by) {
                    Some((mimir_core::sets::REVIEW, Some(rule))) => {
                        t!("audit.allowed_by_review", rule = as_data(rule))
                    }
                    Some((set, Some(rule))) => {
                        t!(
                            "audit.allowed_by_set",
                            set = as_data(set),
                            rule = as_data(rule)
                        )
                    }
                    Some((mimir_core::sets::REVIEW, None)) => t!("audit.about_review"),
                    Some((set, None)) => t!("audit.about_set", set = as_data(set)),
                    None => match mimir_core::bar_sets::read_named(by) {
                        Some(list) => t!("audit.about_bar_list", list = as_data(list)),
                        // The name of the client, or its id where it is gone.
                        None => match by.strip_prefix("client:") {
                            Some(client) => t!("audit.about_client", client = as_data(client)),
                            None => match mimir_core::presets::PresetId::read_named(by) {
                                Some(mimir_core::presets::PresetId::BuiltIn(preset)) => {
                                    let name = crate::preset_view::built_in_name(preset);
                                    t!("audit.about_preset", preset = name)
                                }
                                Some(preset) => {
                                    t!("audit.about_preset", preset = as_data(preset.word()))
                                }
                                None => t!("audit.allowed_by_rule", rule = as_data(by)),
                            },
                        },
                    },
                }
            ),
            None => came_of(entry),
        },
        refused: is_refused(entry),
    }
}

/// What the list shows of the entries, counted in one pass.
struct View {
    /// The rows of the list: the newest entry first, no more than asked
    /// for.
    lines: Vec<LogLine>,
    /// The mark of each row, in the order of `lines`.
    marks: Vec<&'static str>,
    /// How many entries pass the filter and the text.
    matching: usize,
    /// How many entries there are.
    total: usize,
    /// How many of all entries were refused.
    refused: usize,
    /// How many of all entries say that a call was carried out.
    done: usize,
}

impl View {
    /// How many of all entries an option of the filter stands for.
    fn number_of(&self, filter: AuditFilter) -> usize {
        match filter {
            AuditFilter::All => self.total,
            AuditFilter::Refused => self.refused,
            AuditFilter::Done => self.done,
        }
    }
}

/// Where the keyboard can be, in the order of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    /// The action in the band that asks for the log to be read again.
    Again,
    /// The way back to the panes, the last thing in the band.
    Back,
    /// The filter as a whole.
    Filter,
    /// The field that narrows the list.
    Search,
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

struct Button {
    stop: Stop,
    act: Act,
    /// Its name for tests.
    selector: &'static str,
    label: String,
    /// Filled if it is the next step where it stands, framed otherwise.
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
    /// In which block of the main part a stop is, for scrolling to it. A
    /// stop of the band has no place: it is in view wherever the main part
    /// is.
    place: HashMap<Stop, usize>,
    /// How many stops of `order` have a place already, or need none.
    placed: usize,
    /// The stop to bring into view with the next frame.
    reveal: Option<Stop>,
    /// How far the main part is scrolled. Held here and not by the element,
    /// so that the page is where the user left it when its owner shows it
    /// again.
    scroll: ScrollHandle,
    /// How the page is laid out at the width it has.
    layout: PageLayout,
    /// How far the rail is scrolled: not at all, unless the window is too
    /// low for its notes.
    rail_scroll: ScrollHandle,
    /// Whether the frame that is shown has the rail. In a window too narrow
    /// for it the notes are blocks of the main part.
    rail_shown: bool,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<AuditPageEvent> for AuditPage {}

impl LaidOut for AuditPage {
    fn page_layout(&mut self) -> &mut PageLayout {
        &mut self.layout
    }
}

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
        let scroll = ScrollHandle::new();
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
            layout: PageLayout::new(&scroll),
            scroll,
            rail_scroll: ScrollHandle::new(),
            rail_shown: false,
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

    /// How many of all entries an option of the filter stands for: the
    /// number the option carries. It is counted from the whole log, whatever
    /// the field holds and whichever option is chosen, so that it says the
    /// same as the count under the controls.
    pub fn number_of(&self, filter: AuditFilter) -> usize {
        self.view().number_of(filter)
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
        let shown = self.limit.min(entries.len());
        let mut lines = Vec::with_capacity(shown);
        let mut marks = Vec::with_capacity(shown);
        let mut matching = 0;
        let mut refused = 0;
        let mut done = 0;
        for entry in entries.iter().rev() {
            match entry.outcome {
                LogOutcome::Refused(_) if is_refused(entry) => refused += 1,
                LogOutcome::Done => done += 1,
                LogOutcome::Refused(_)
                | LogOutcome::Allowed
                | LogOutcome::Asked
                | LogOutcome::ClientLeft
                | LogOutcome::Unknown => {}
            }
            if !fits(entry, self.filter, &needle) {
                continue;
            }
            if matching < self.limit {
                lines.push(line(entry, self.now));
                marks.push(outcome_mark(&entry.outcome));
            }
            matching += 1;
        }
        View {
            lines,
            marks,
            matching,
            total: entries.len(),
            refused,
            done,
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
            // On the page itself: to the way back, as when the keyboard
            // arrives.
            None if self.order.contains(&Stop::Back) => Stop::Back,
            None => return,
        };
        if stop == Stop::Search {
            // As everywhere: what a field holds is selected when Tab comes
            // to it, so that typing replaces it.
            self.field.update(cx, |field, cx| field.select_all(cx));
        }
        self.focus_stop(stop, window, cx);
    }

    /// What the keys that scroll move: the main part, and with it the rail
    /// while there is one. A rail whose notes all fit has nothing to scroll
    /// and stays where it is; one in a window too low for them would keep
    /// its last sentences out of reach of the keyboard.
    fn scrolled(&self) -> impl Iterator<Item = &ScrollHandle> {
        std::iter::once(&self.scroll).chain(self.rail_shown.then_some(&self.rail_scroll))
    }

    /// Scrolls the page down by this much, or up if it is negative.
    fn scroll_by(&mut self, down: f32, cx: &mut Context<Self>) {
        for handle in self.scrolled() {
            let offset = handle.offset();
            // Further down the offset is more negative. The element keeps
            // it within what there is to scroll when it lays the frame out.
            handle.set_offset(point(offset.x, offset.y - px(down)));
        }
        cx.notify();
    }

    /// What Page Up and Page Down scroll by: what the window shows of the
    /// main part, less two rows that stay in view to read on from.
    fn page_step(&self, window: &Window) -> f32 {
        let room = f32::from(self.scroll.bounds().size.height);
        let row = ROW_HEIGHT * theme::scale(window);
        (room - 2. * row).max(row)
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

    fn scroll_to_top(&mut self, _: &ScrollToTop, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            for handle in self.scrolled() {
                handle.set_offset(point(px(0.), px(0.)));
            }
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
            for handle in self.scrolled() {
                handle.scroll_to_bottom();
            }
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

    /// Scrolls the main part as little as it takes to show the block a stop
    /// is in. The scroll handle does that while the frame is laid out.
    fn bring_into_view(&self, stop: Stop) {
        match self.place.get(&stop) {
            // The first block holds the controls: with it the main part is
            // at its very top, the room above the controls included.
            Some(0) => self.scroll.set_offset(point(px(0.), px(0.))),
            Some(block) => self.scroll.scroll_to_item(*block),
            // A stop of the band: it is in view already.
            None => {}
        }
    }

    /// Adds a block to the main part. The stops built since the last block
    /// are in this one.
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
        page::button_look(action, tone, handle.is_focused(window))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(label)
    }

    /// The filter: its options side by side, each a button with the number
    /// of entries it stands for, the chosen one marked. The keyboard stops
    /// at the filter as a whole.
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
            // In a column narrower than the three, the last go under the first.
            .max_w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD_SMALL));
        for filter in AuditFilter::ALL {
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
            // The chosen option is told by its mark and by brighter words;
            // the keyboard is where its frame is in the colour of text.
            let label = div()
                .when(on, |label| label.text_color(rgb(TEXT)))
                .child(filter.label());
            group = group.child(
                page::button_look(option, Tone::Plain, focused && on)
                    .gap(m(PAD))
                    .hover(|style| style.text_color(rgb(TEXT)))
                    .child(choice_mark(on))
                    .child(label)
                    .child(view.number_of(filter).to_string()),
            );
        }
        group
    }

    /// The cell of the field: it takes the room the filter leaves, up to
    /// what a name needs, and the field's place in the order of Tab.
    fn search_cell(&mut self) -> Div {
        self.order.push(Stop::Search);
        div()
            .debug_selector(|| "audit-search".into())
            .flex_1()
            .min_w(m(FIELD_MIN_WIDTH))
            .max_w(m(FIELD_MAX_WIDTH))
            .child(self.field.clone())
    }

    /// The band: the name of the page, and at its right end what can be
    /// done with the page, the way back last.
    fn band(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        // Without a log in this run there is nothing to read again.
        let again = if self.state.unavailable.is_none() {
            Some(self.button(
                Button {
                    stop: Stop::Again,
                    act: Act::Refresh,
                    selector: "audit-again",
                    label: t!("audit.again").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            ))
        } else {
            None
        };
        let back = self.button(
            Button {
                stop: Stop::Back,
                act: Act::Close,
                selector: "audit-back",
                label: t!("audit.back").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        // The band does not scroll: its stops are in view wherever the main
        // part is, and no block of the main part is theirs.
        self.placed = self.order.len();
        let title = page::band_title(t!("audit.title").into_owned())
            .debug_selector(|| "audit-title".into());
        page::band()
            .debug_selector(|| "audit-band".into())
            .child(title)
            .children(again)
            .child(back)
    }

    /// How many lines of the log could not be read, if any. They are missing
    /// from the list, so the sentence stands with the count, or where the
    /// list would stand, and is as bright as the count: it says how
    /// complete the list is.
    fn damaged_line(&self) -> Option<Div> {
        damaged_text(self.state.damaged).map(|text| {
            div()
                .debug_selector(|| "audit-damaged".into())
                .text_color(rgb(TEXT))
                .child(text)
        })
    }

    /// The notes of the page in the order they are read: that Mimir keeps
    /// no other log, what the log holds and never holds, where it is kept,
    /// and how an entry is read. They stand in the rail, or under the log
    /// in a window too narrow for both.
    fn notes(&self) -> Vec<Div> {
        // The one loud thing on the page. The sentence is heavier than the
        // name of any other note, and what it means is as bright as text
        // that is read.
        let sentence =
            page::note_title(t!("audit.no_other_log").into_owned()).font_weight(FontWeight::BOLD);
        let means = page::note(t!("audit.no_other_log_means").into_owned()).text_color(rgb(TEXT));
        let statement = note_block()
            .debug_selector(|| "audit-no-other-log".into())
            .child(sentence)
            .child(means);

        let what = page::note(t!("audit.what").into_owned()).debug_selector(|| "audit-what".into());
        let holds = note_block()
            .child(page::note_title(t!("audit.what_title").into_owned()))
            .child(what);

        // A directory that is not known steps back, the way an empty list
        // does.
        let (path, colour) = match &self.state.directory {
            Some(path) => (path.display().to_string(), TEXT),
            None => (t!("audit.directory_unknown").into_owned(), TEXT_FAINT),
        };
        // The path is literal: it stands in the terminal's typeface, on as
        // many lines as it takes, and is never cut short.
        let directory = note_block()
            .debug_selector(|| "audit-directory".into())
            .child(page::note_title(t!("audit.directory").into_owned()))
            .child(div().flex_none().text_color(rgb(colour)).child(path));
        let most = MOST_ENTRIES;
        let files = page::note(t!("audit.files", count = most).into_owned())
            .debug_selector(|| "audit-files".into());
        let disk = note_block().child(directory).child(files);

        let reading =
            page::note(t!("audit.reading").into_owned()).debug_selector(|| "audit-reading".into());
        let read = note_block()
            .child(page::note_title(t!("audit.reading_title").into_owned()))
            .child(reading);

        vec![statement, holds, disk, read]
    }

    /// Why there is no log in this run, and that there is nothing to show
    /// for that reason. The two sentences stand where the table would.
    fn unavailable_block(&mut self, blocks: &mut Vec<AnyElement>, reason: String) {
        // The reason comes from the program and is shown as it is.
        let reason = said(reason)
            .text_color(rgb(TEXT))
            .debug_selector(|| "audit-unavailable".into());
        let empty = said(t!("audit.empty_unavailable").into_owned())
            .debug_selector(|| "audit-empty".into());
        // Whatever the owner says about lines that could not be read is
        // shown here as well: the page keeps nothing of that kind back.
        let none = block()
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(reason)
            .children(self.damaged_line())
            .children(self.unwritten_line())
            .child(empty);
        self.push(blocks, none);
    }

    /// The log: the controls, the count with the note about times, and the
    /// table or what stands in its place.
    fn entry_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.view();
        let filter = self.filter_choice(&view, window, cx);
        let search = self.search_cell();
        // Where the room is too narrow for the filter and the field, the
        // field takes another line.
        let controls = block()
            .debug_selector(|| "audit-controls".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD))
            .child(filter)
            .child(search);
        self.push(blocks, controls);

        if view.total == 0 {
            // No entry and lines that could not be read: "nothing was
            // written" would not be true.
            let text = if self.state.damaged > 0 {
                t!("audit.empty_damaged").into_owned()
            } else {
                t!("audit.empty").into_owned()
            };
            let empty = said(text).debug_selector(|| "audit-empty".into());
            // The list is empty because of the lines that could not be
            // read, or in spite of them: how many there are is said first.
            let none = block()
                .mt(m(2. * PAD))
                .flex()
                .flex_col()
                .gap(m(PAD_SMALL))
                .children(self.damaged_line())
                .children(self.unwritten_line())
                .child(empty);
            self.push(blocks, none);
            return;
        }

        // The count is a fact of the moment: it is as bright as text that
        // is read.
        let count = div()
            .debug_selector(|| "audit-count".into())
            .text_color(rgb(TEXT))
            .child(count_text(view.lines.len(), view.total, view.refused));
        let times = div()
            .debug_selector(|| "audit-times".into())
            .text_size(m(TEXT_SMALL))
            .child(self.times());
        // Lines that could not be read are not among the entries counted:
        // the count is not read without them.
        let beside = block()
            .mt(m(PAD))
            .flex()
            .flex_col()
            .child(count)
            .children(self.damaged_line())
            .children(self.unwritten_line())
            .child(times);
        self.push(blocks, beside);

        if view.lines.is_empty() {
            let with_text = !needle(&self.text).is_empty();
            let none = said(none_text(self.filter, with_text))
                .debug_selector(|| "audit-none-match".into());
            self.push(blocks, block().mt(m(2. * PAD)).child(none));
            let clear = self.button(
                Button {
                    stop: Stop::Clear,
                    act: Act::Clear,
                    selector: "audit-clear",
                    label: t!("audit.clear").into_owned(),
                    tone: Tone::Primary,
                },
                window,
                cx,
            );
            self.push(blocks, block().mt(m(PAD)).flex().child(clear));
            return;
        }

        // Once the owner has said what time it is, every row keeps room
        // for "how long ago", and so do the names of the columns: all of
        // them then wrap at the same width, or none does.
        let with_ago = self.now.is_some();
        self.push(blocks, column_heads(with_ago));
        // The entries of a day stand under its date: a time alone would not
        // say which day it belongs to.
        let mut day: Option<&str> = None;
        for (index, (line, &mark)) in view.lines.iter().zip(&view.marks).enumerate() {
            if day != Some(line.day.as_str()) {
                self.push(blocks, day_row(index, &line.day));
                day = Some(line.day.as_str());
            }
            self.push(blocks, log_row(index, line, mark, with_ago));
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
                tone: Tone::Primary,
            },
            window,
            cx,
        );
        let note = div()
            .debug_selector(|| "audit-left".into())
            .min_w_0()
            .child(left_text(left));
        let older = block()
            .mt(m(PAD))
            .flex()
            .items_center()
            .gap(m(PAD))
            .child(more)
            .child(note);
        self.push(blocks, older);
    }

    /// The notes as the last blocks of the main part, behind a rule: where
    /// they stand in a window too narrow for the rail.
    fn note_blocks(&mut self, blocks: &mut Vec<AnyElement>, notes: Vec<Div>) {
        self.push(blocks, block().mt(m(2. * PAD)).child(page::rule()));
        for note in notes {
            let note = note.max_w(m(PROSE_WIDTH));
            self.push(blocks, block().mt(m(2. * PAD)).child(note));
        }
    }

    /// The notes in the rail beside the main part. The rail scrolls if the
    /// window is too low for them: no sentence is lost in a low window.
    fn rail(&self, notes: Vec<Div>) -> Stateful<Div> {
        // The rail keeps a small gap between its children; a note is set
        // apart from the one before it by as much again.
        let notes = notes
            .into_iter()
            .enumerate()
            .map(|(index, note)| note.when(index > 0, |note| note.mt(m(PAD))));
        page::rail("audit-rail")
            .debug_selector(|| "audit-rail".into())
            .track_scroll(&self.rail_scroll)
            .children(notes)
    }
}

/// A part of the main part that lies directly in it: as wide as the main
/// part, with its content kept away from the edges, and never squeezed when
/// the log is taller than the window. The main part scrolls to such parts.
fn block() -> Div {
    div().flex_none().w_full().px(m(PAD))
}

/// A sentence that stands in the main part where the table would: in the
/// typeface of prose, and no wider than can be read.
fn said(text: String) -> Div {
    page::note(text).max_w(m(PROSE_WIDTH))
}

/// A note: its name or its first sentence, and under it what belongs to it.
fn note_block() -> Div {
    div().flex_none().flex().flex_col().gap(m(PAD_SMALL))
}

/// A row of the table: the time at its left edge, and beside it the other
/// cells ([`rest_of_row`]).
fn table_row() -> Div {
    block().py(m(ROW_INSET)).flex().items_start().gap(m(PAD))
}

/// The cells of a row after the time, side by side. Where the main part is
/// too narrow for all of them, the last ones go to another line, the way
/// words do. That line starts under the second column: the first one holds
/// times and nothing else.
fn rest_of_row() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_x(m(PAD))
}

/// The cell of what became of a call. It takes the room that is over before the
/// end of the row does. How much that is follows from the widths alone and not
/// from what stands in the row, so it is the same in every row and in the names
/// of the columns.
fn result_cell() -> Div {
    div()
        .flex_basis(m(RESULT_COLUMN))
        .flex_grow(1000.)
        .flex_shrink(0.)
        .min_w_0()
        .max_w(m(RESULT_COLUMN_MOST))
}

/// The end of a row: who called and, once the owner has said what time it
/// is, how long ago. It takes the room the columns before it leave. Where
/// that is less than a role, a name and a duration need side by side, it
/// goes to the next line as a whole and has that line to itself.
fn row_end(with_ago: bool) -> Div {
    let least = if with_ago {
        WHO_MIN_WIDTH + PAD + AGO_COLUMN
    } else {
        WHO_MIN_WIDTH
    };
    // Its least width decides when it goes to a line of its own, and is no
    // more than that line has: the duration would run out of the window.
    div()
        .flex_basis(m(least))
        .flex_grow(1.)
        .flex_shrink(1.)
        .min_w_0()
        .flex()
        .items_start()
        .gap(m(PAD))
}

/// The names of the columns, above the table. They stand in cells like
/// those of a row, so that each stands above its column wherever the cells
/// of the rows are.
fn column_heads(with_ago: bool) -> Div {
    let head = |width: f32, name: String| page::cell(width).child(page::column_head(name));
    let client = page::column_head(t!("audit.column_client").into_owned());
    let rest = rest_of_row()
        .child(result_cell().child(page::column_head(t!("audit.column_result").into_owned())))
        .child(head(TOOL_COLUMN, t!("audit.column_tool").into_owned()))
        .child(head(PANE_COLUMN, t!("audit.column_pane").into_owned()))
        .child(head(LEVEL_COLUMN, t!("audit.column_level").into_owned()))
        .child(row_end(with_ago).child(client));
    table_row()
        .debug_selector(|| "audit-columns".into())
        .mt(m(PAD))
        .child(head(TIME_COLUMN, t!("audit.column_time").into_owned()))
        .child(rest)
}

/// The mark of an option: a frame, filled in the middle if it is the
/// chosen one. The choice is told by a shape, not by a colour.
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

/// The date above the entries of a day, on a rule that runs to the edge.
/// It carries the place of the first entry under it.
fn day_row(index: usize, day: &str) -> Div {
    // The room above the rule is the block's, so that it is the same
    // wherever the rule stands. The first date follows the names of the
    // columns at once; every other one is set apart from the day before.
    let above = if index == 0 { 0. } else { 2. * PAD };
    block()
        .debug_selector(move || format!("audit-day-{index}"))
        .mt(m(above))
        .child(crate::page_parts::day(day.to_owned()))
}

/// An entry of the log in the columns of the table: when, what became of
/// the call, which tool, which pane, which level, who called, and at the
/// end of the row how long ago. With `with_ago` the row keeps room for the
/// last of these even if this entry has no duration, so that all rows wrap
/// alike.
fn log_row(index: usize, line: &LogLine, mark: &'static str, with_ago: bool) -> Div {
    // A time never takes two lines, even if a typeface makes it a little
    // wider than its eight cells.
    let time = page::cell(TIME_COLUMN)
        .whitespace_nowrap()
        .child(line.time.clone());
    // A refusal is told by its mark and by brighter, heavier words, not by
    // a colour: red is the lamp of an agent that failed.
    let words = div()
        .flex_1()
        .min_w_0()
        .when(line.refused, |words| words.font_weight(FontWeight::BOLD))
        .child(line.outcome.clone());
    let result = result_cell()
        .flex()
        .items_start()
        .when(line.refused, |result| result.text_color(rgb(TEXT)))
        .child(div().w(m(MARK_COLUMN)).flex_none().child(mark))
        .child(words);
    let tool = page::cell(TOOL_COLUMN)
        .text_color(rgb(TEXT))
        .child(line.tool.clone());
    let pane = page::cell(PANE_COLUMN).children(line.pane.clone());
    let level = page::cell(LEVEL_COLUMN).children(line.level.clone());
    // A client that gave no name is said to have given none: an empty place
    // would say nothing.
    let client = if line.client.is_empty() {
        div()
            .text_color(rgb(TEXT_FAINT))
            .child(t!("audit.unnamed").into_owned())
    } else {
        div().child(line.client.clone())
    };
    // The role and the name stand side by side; a name too long for that
    // goes under the role, on as many lines as it takes.
    let who = div()
        .debug_selector(move || format!("audit-who-{index}"))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_wrap()
        .gap_x(m(PAD))
        .child(div().min_w_0().child(line.role.clone()))
        .child(client.min_w_0());
    // How long ago is the time said a second way: it is faint, and it
    // stands at the far end of the row, out of the way of what is read.
    let ago = with_ago.then(|| {
        let duration = line.ago.clone().map(|ago| {
            div()
                .debug_selector(move || format!("audit-ago-{index}"))
                .child(ago)
        });
        page::cell(AGO_COLUMN)
            .text_color(rgb(TEXT_FAINT))
            .children(duration)
    });
    let rest = rest_of_row()
        .child(result)
        .child(tool)
        .child(pane)
        .child(level)
        .child(row_end(with_ago).child(who).children(ago));
    table_row()
        .debug_selector(move || format!("audit-row-{index}"))
        .child(time)
        .child(rest)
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

        // The order of building is the order of reading, and so the order
        // of Tab: the band, then the main part.
        let band = self.band(window, cx);
        let mut blocks = Vec::new();
        match self.state.unavailable.clone() {
            Some(reason) => self.unavailable_block(&mut blocks, reason),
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

        // Only the main part scrolls, and its blocks are its only children:
        // the scroll handle counts them the way `place` does. Neither it nor
        // the rail sets a background: see the module documentation.
        let main = page_layout::main_part("audit-main", &self.scroll, page::MAIN_MAX_WIDTH)
            .py(m(PAD))
            .children(blocks);
        let below = page_layout::body(main, rail.map(IntoElement::into_any_element));

        div()
            .debug_selector(|| "audit-page".into())
            .size_full()
            .flex()
            .flex_col()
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
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(band)
            .child(below)
            .child(self.layout.measure(step, cx))
    }
}
