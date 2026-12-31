//! The parts every page is built from below its band: the head of a
//! section, what a section is for, a group, a table, a row, the mark of a
//! state, a sentence that helps (docs/UI-SEITEN.md, "Die Teile einer Seite").
//!
//! The band with the name of the page and its actions, the buttons and the
//! key caps are in [`crate::page`]; how wide a page is and the list of its
//! sections are in [`crate::page_layout`]. A page takes its parts from these
//! three and builds none of its own, so that a section looks the same on
//! every page and a new page cannot drift.
//!
//! # A ruled sheet
//!
//! A page is a sheet with one left edge. Nothing on it is filled: on the
//! Raspberry Pi every painted area costs time at each key press, and tests
//! of the pages read the painted rectangles. So what belongs together is
//! told by three lines, by type and by room:
//!
//! ```text
//! ==================================================   bright rule: a section begins
//! Installed program             ▮ is the installed one   its name, and how it stands
//! Whether the running program is the installed one…      what the section is for
//!
//! In the window                                         a group
//! --------------------------------------------------   hairline: these are its rows
//! Setting              Value                            or the names of a table's columns
//! --------------------------------------------------
//! Window is drawn      in software                      a row: label, value
//! --------------------------------------------------   hairline: the row ends
//! Settings file        – not known                      a row whose state has a mark
//! --------------------------------------------------
//! ```
//!
//! - **The bright rule** ([`section_head`]) is the only line in
//!   [`HEAD_RULE`]. It is painted in the room above the head and takes
//!   none: the head is as high as a row and stands [`SECTION_GAP`] under
//!   what is above it, as it always did.
//! - **A hairline under names** ([`group`], [`names`]) says that rows
//!   follow.
//! - **A hairline under a row** ([`ledger`]) keeps a label and its value
//!   one row, also where the value stands under the label or takes lines.
//!
//! # A state has a shape
//!
//! [`Status`] is what a page can say of a thing without a sentence: it is
//! on, it is off, it is missing, it should be looked at, it failed. Each
//! has a mark of its own outline in a cell of two characters ([`mark`]): a
//! filled bar and its hollow twin, drawn from strokes two pixels wide, and
//! a dash, a triangle and a cross from the terminal's typeface. Bars,
//! because discs are the marks of agents (`theme::AgentState`) and a drawn
//! square is a control. The colours are those of text; only what failed
//! has the red lamp, which stays reserved for it. A mark adds to what is
//! said and takes nothing from it: the words beside it keep the brightness
//! their page gave them ([`standing`]). What the marks mean is said on
//! every page that shows one ([`legend`], [`legend_line`]).
//!
//! A page gives a section a state only where it holds the fact. No mark is
//! a guess.
//!
//! Nothing here keeps state or takes the keyboard: these are the looks. A
//! page puts its own names for tests and its own handlers on what it gets.

use gpui::{div, prelude::*, px, rgb, Div, FontWeight, Styled};
use rust_i18n::t;

use crate::page;
use crate::page_layout::{self, ENTRY_GAP, LINE_GAP, PARAGRAPH_GAP, READING_WIDTH, SECTION_GAP};
use crate::theme::{
    m, CONTROL_CLEAR, CONTROL_GAP, FAILED, GAP, HEAD_RULE, INDENT, LINE, PAD, PAD_SMALL,
    PROSE_FONT, PROSE_HEADING, ROW_HEIGHT, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SMALL,
};

/// How far above the head of a section its rule is painted: in the room
/// that is above a head anyway, clear of the dots of a capital umlaut.
pub const HEAD_RULE_ABOVE: f32 = PAD_SMALL;
/// The least room above the head of the first section of a page, so that
/// its rule stands clear of the hairline under the band.
pub const FIRST_SECTION_GAP: f32 = 2. * PAD;
/// How wide the cell of a mark is: two characters of the terminal's type,
/// one step of indentation.
pub const MARK_WIDTH: f32 = INDENT;
/// How wide the column of the labels is on a page of text and switches: 26
/// cells. It holds the longest label of the settings in both languages and
/// the widest shortcut in its caps.
pub const LABEL_COLUMN: f32 = INDENT * 13.;
/// Between the column of the labels and the values: two cells, so that the
/// values start on the terminal's grid.
pub const COLUMN_GAP: f32 = INDENT;
/// Above and below the text of a row, so that a row with one line of text
/// is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;

/// What a page says of a thing without a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    /// It is on, set up, in place.
    On,
    /// It is off: a choice, nothing to mend.
    Off,
    /// It is not there: not set up, not found, or not known.
    Missing,
    /// It is as chosen or as found, and wider or other than the safe
    /// state: to be looked at.
    Risky,
    /// It failed or was refused: the red lamp.
    Failed,
}

impl Status {
    /// Every status, in the order of the legend.
    pub const ALL: [Status; 5] = [
        Status::On,
        Status::Off,
        Status::Missing,
        Status::Risky,
        Status::Failed,
    ];

    /// The status of a switch.
    pub const fn of(on: bool) -> Self {
        if on {
            Status::On
        } else {
            Status::Off
        }
    }

    /// The mark as a character: a filled bar, a hollow bar, a dash, a
    /// triangle, the cross of what failed. All five differ in outline, so
    /// that none rests on a colour. A page draws the two bars instead of
    /// writing them ([`mark`]): their characters are thin in the terminal's
    /// typeface. The others are written.
    pub const fn mark(self) -> &'static str {
        match self {
            Status::On => "\u{25ae}",
            Status::Off => "\u{25af}",
            Status::Missing => "\u{2013}",
            Status::Risky => "\u{25b2}",
            Status::Failed => "\u{2715}",
        }
    }

    /// The colour of the mark. What is on, what is missing and what is to
    /// be looked at are as bright as text that is read; what is off steps
    /// back, because it asks for nothing. Only a failure has a lamp.
    pub const fn colour(self) -> u32 {
        match self {
            Status::On | Status::Missing | Status::Risky => TEXT,
            Status::Off => TEXT_MUTED,
            Status::Failed => FAILED,
        }
    }

    /// Whether the words beside the mark are set in bold: what is to be
    /// looked at and what failed.
    pub const fn stands_out(self) -> bool {
        matches!(self, Status::Risky | Status::Failed)
    }

    /// The words of the legend.
    pub fn name(self) -> String {
        match self {
            Status::On => t!("page.status_on"),
            Status::Off => t!("page.status_off"),
            Status::Missing => t!("page.status_missing"),
            Status::Risky => t!("page.status_risky"),
            Status::Failed => t!("page.status_failed"),
        }
        .into_owned()
    }
}

/// How wide and how high the bar of "on" and "off" is drawn, at the default
/// text size: as high as a capital letter of the terminal's type and a
/// little, half as wide.
const BAR: (f32, f32) = (6., 12.);
/// How wide a stroke of a drawn mark is. The filled bar is three of them
/// side by side: nothing a page paints under its band is wider than this,
/// so that no page fills an area (`tests/settings_page.rs`,
/// `the_page_paints_no_background`).
const STROKE: f32 = 2.;

/// The sign of a status, as wide as it is and no wider: for "on" a filled
/// bar and for "off" its hollow twin, both drawn, because the characters of
/// the typeface for them are thin and uneven and read like a missing glyph
/// (seen in the built program on 30 December 2026); for the others the
/// character of [`Status::mark`]. It stands in the middle of a line of the
/// page's type.
fn sign(status: Status, colour: u32) -> Div {
    let line = div().flex_none().h(m(TEXT_LINE)).flex().items_center();
    let bar = || div().flex_none().w(m(BAR.0)).h(m(BAR.1));
    match status {
        Status::On => {
            let strokes = (0..3).map(|_| div().w(m(STROKE)).h_full().bg(rgb(colour)));
            line.child(bar().flex().children(strokes))
        }
        Status::Off => line.child(bar().border_1().border_color(rgb(colour))),
        Status::Missing | Status::Risky | Status::Failed => {
            line.text_color(rgb(colour)).child(status.mark())
        }
    }
}

/// The mark of a status in its cell. The cell is as wide for every mark,
/// so that what stands behind marks starts at one edge.
pub fn mark(status: Status) -> Div {
    mark_in(status, status.colour())
}

/// The same in another colour than the status has by itself.
fn mark_in(status: Status, colour: u32) -> Div {
    mark_room().child(sign(status, colour))
}

/// The cell of a mark with nothing in it: for a row without a state in a
/// table whose other rows have one.
pub fn mark_room() -> Div {
    div().w(m(MARK_WIDTH)).flex_none()
}

/// A mark and the words that say the same. The words keep the colour they
/// are given from outside; what is to be looked at and what failed is set
/// in bold. Where the words do not fit in one line the further lines start
/// where the first one does. Without words the sign stands alone and takes
/// only its own width, so that at the right end of a head it ends where
/// words would end.
pub fn standing(status: Status, words: String) -> Div {
    said(status, status.colour(), words)
}

/// The same with mark and words in one colour, for a page that gave such
/// words a colour of their own before they had a mark.
pub fn standing_in(status: Status, words: String, colour: u32) -> Div {
    said(status, colour, words).text_color(rgb(colour))
}

/// A mark in its cell and its words beside it, or the sign alone.
fn said(status: Status, colour: u32, words: String) -> Div {
    if words.is_empty() {
        return sign(status, colour);
    }
    let words = div()
        .min_w_0()
        .when(status.stands_out(), |text| {
            text.font_weight(FontWeight::BOLD)
        })
        .child(words);
    div()
        .flex()
        .items_start()
        .child(mark_in(status, colour))
        .child(words)
}

/// How a head says a state for which its page has no words of its own: with
/// the word of the legend for what is missing, to be looked at or failed,
/// so that such a mark never stands bare; for on and off with the sign
/// alone, because the rows under the head say the rest.
pub fn head_standing(status: Status) -> (Status, String) {
    let words = match status {
        Status::On | Status::Off => String::new(),
        Status::Missing | Status::Risky | Status::Failed => status.name(),
    };
    (status, words)
}

/// A value behind the cell of its mark, for a table in which some rows
/// have a state: every value starts at one edge, with a mark or without.
pub fn marked(status: Option<Status>, value: Div) -> Div {
    let cell = match status {
        Some(status) => mark(status),
        None => mark_room(),
    };
    div()
        .flex()
        .items_start()
        .child(cell)
        .child(value.flex_1().min_w_0())
}

/// The rule that opens a section, across the head and in the room above
/// it. It takes no room: the head keeps its box.
fn head_rule() -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(m(-HEAD_RULE_ABOVE))
        .h(px(GAP))
        .bg(rgb(HEAD_RULE))
}

/// The head of a section: the bright rule, under it the name of the section
/// one step larger and in bold, and at the right end of that line how the
/// section stands, where the page holds that fact. Where the line is too
/// narrow for both, the standing goes under the name; neither is cut.
///
/// The head is one row high and has [`SECTION_GAP`] above it, more room
/// than anything else on the page. The first section of a page takes
/// [`FIRST_SECTION_GAP`] in its place (`.mt(m(FIRST_SECTION_GAP))`).
pub fn section_head(title: String, stands: Option<(Status, String)>) -> Div {
    let name = div()
        .flex_grow(1.)
        .flex_shrink(1.)
        .flex_basis(gpui::Length::Auto)
        .min_w_0()
        .font_family(PROSE_FONT)
        .font_weight(FontWeight::BOLD)
        .text_size(m(PROSE_HEADING))
        .line_height(m(ROW_HEIGHT))
        .text_color(rgb(TEXT))
        .child(title);
    // The words are as bright as text that is read; the sign keeps the
    // colour of its status.
    let stands = stands.map(|(status, words)| {
        div()
            .flex_none()
            .max_w_full()
            .text_color(rgb(TEXT))
            .child(standing(status, words))
    });
    div()
        .relative()
        .mt(m(SECTION_GAP))
        .min_h(m(ROW_HEIGHT))
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(m(PAD))
        .child(head_rule())
        .child(name)
        .children(stands)
}

/// What a section is for, in one sentence under its head: muted, in the
/// typeface of prose, no wider than a line that reads well.
pub fn purpose(text: String) -> Div {
    help(text).pb(m(PARAGRAPH_GAP))
}

/// What holds in a section right now, in one sentence: as bright as text
/// that is read.
pub fn lead(text: String) -> Div {
    help(text).text_color(rgb(TEXT))
}

/// A sentence that explains, at the width a line reads well.
pub fn help(text: String) -> Div {
    page::note(text).max_w(m(READING_WIDTH))
}

/// The name of a group of rows inside a section, on a hairline: what
/// stands under the line are its rows. It is as bright as text that is
/// read, because it is what its rows hang on, and it has the room of an
/// entry above it.
pub fn group(title: String) -> Div {
    names()
        .h(gpui::Length::Auto)
        .min_h(m(ROW_HEIGHT))
        .mt(m(ENTRY_GAP))
        .text_color(rgb(TEXT))
        .child(div().min_w_0().child(title))
}

/// The row of the names of a table's columns, on a hairline. It is as high
/// as a row of chrome, the line included; the names are
/// [`page::column_head`]s in cells as wide as the columns.
pub fn names() -> Div {
    div()
        .h(m(ROW_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .border_b_1()
        .border_color(rgb(LINE))
}

/// Gives a row its hairline: the row of a ledger ends there. A label and
/// its value stay one row, also where the value stands under the label.
pub fn ledger<E: Styled>(row: E) -> E {
    row.border_b_1().border_color(rgb(LINE))
}

/// A row of a ledger: a label in the column of the labels and its value
/// beside it, or under it where the row is too narrow for both
/// ([`page::form_row`]). The label is muted, the value is what the page
/// gives it. A value that does not fit takes another line; nothing is cut.
pub fn row(label: impl IntoElement, value: Div) -> Div {
    ledger(bare_row(label, value))
}

/// The same without the hairline, for rows that stand close together and
/// are set apart by what is in them, such as shortcuts in their caps.
pub fn bare_row(label: impl IntoElement, value: Div) -> Div {
    page_layout::entry(page::cell(LABEL_COLUMN).child(label), value)
        .gap_x(m(COLUMN_GAP))
        .min_h(m(ROW_HEIGHT))
        .py(m(ROW_INSET + LINE_GAP / 2.))
}

/// Controls of one choice or one question side by side: the presets to
/// compare, the answers "yes" and "no", a button with what stands beside
/// it. Two of them stand [`CONTROL_GAP`] apart, also where the row is too
/// narrow and one goes under the other, and the row keeps [`CONTROL_CLEAR`]
/// of room above and below, so that no button stands right under a line or
/// right on a sentence. A page takes its rows of buttons from here and sets
/// no gap of its own. It paints nothing: room is all that sets them apart.
///
/// The buttons of one line are as high as the highest of them: where the
/// words of one take another line ([`page::long_button_look`]), its
/// neighbours get the same frame.
pub fn controls() -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap(m(CONTROL_GAP))
        .py(m(CONTROL_CLEAR))
}

/// The name of a day in the table of a log, with a faint rule from there to
/// the edge: where the entries of that day begin. It is no section: it has
/// no room above it and no bright rule.
pub fn day(name: String) -> Div {
    div()
        .min_h(m(ROW_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap(m(PAD))
        .child(
            div()
                .min_w_0()
                .font_family(PROSE_FONT)
                .text_size(m(PROSE_HEADING))
                .line_height(m(ROW_HEIGHT))
                .text_color(rgb(TEXT))
                .child(name),
        )
        .child(page::rule().flex_1())
}

/// The marks a legend explains: the four a page uses for a state, whatever
/// the sections of this page show (a mark may stand in a row and in no
/// head), and the cross only where something on the page failed.
fn explained(used: &[Status]) -> impl Iterator<Item = Div> + '_ {
    Status::ALL
        .into_iter()
        .filter(move |status| *status != Status::Failed || used.contains(status))
        .map(|status| {
            div()
                .flex_none()
                .max_w_full()
                .flex()
                .items_start()
                .child(mark(status))
                .child(div().min_w_0().child(status.name()))
        })
}

/// What the marks mean, one line each, small and faint because it is read
/// once: under the list of the sections of a page that uses marks. `used`
/// are the marks of that page's sections.
pub fn legend(used: &[Status]) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(m(LINE_GAP))
        .text_size(m(TEXT_SMALL))
        .text_color(rgb(TEXT_FAINT))
        .children(explained(used))
}

/// The same side by side, taking further lines where the page is narrow:
/// for the bar that names the section where the list has no room. A page
/// that shows marks says what they mean at every width.
pub fn legend_line(used: &[Status]) -> Div {
    div()
        .flex_none()
        .w_full()
        .flex()
        .flex_wrap()
        .gap_x(m(ENTRY_GAP))
        .gap_y(m(LINE_GAP))
        .text_size(m(TEXT_SMALL))
        .text_color(rgb(TEXT_FAINT))
        .children(explained(used))
}
