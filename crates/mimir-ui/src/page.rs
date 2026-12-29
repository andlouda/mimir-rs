//! What the pages in the place of the panes are built from: "SSH", "Log"
//! and "Settings".
//!
//! # A page is a pane
//!
//! A page stands where the panes stand, so it is built like one. It has the
//! band of a pane at its top, with its name at the left and what can be
//! done with the page at the right, and below the band the terminal's grid:
//! the same typeface, the same row height, hairlines and no boxes. Nobody
//! has to learn a second kind of screen.
//!
//! ```text
//! +---------------------------------------------------------------------+
//! | Log                                    Read again  Back to the panes |  band
//! +---------------------------------------------------+-----------------+
//! | what the page is about, from the first row on:     | notes: what it  |
//! | a table that is read down the page, a form,        | means, where it |
//! | a list                                             | is kept         |
//! |                                                    |                 |
//! +---------------------------------------------------+-----------------+
//!   main                                                 rail
//! ```
//!
//! - **The content comes first.** What a page is about starts in the first
//!   row under the band. Sentences that explain stand in the rail beside
//!   it, where they can be read without pushing the content down. On a page
//!   too narrow for both the notes follow the content. How wide a page is
//!   and what then stands beside what is said in [`crate::page_layout`].
//! - **The name of a page stands whole.** Where the band has no room for
//!   the name and all its actions in one row, the actions that do not fit
//!   go to a second row of the band ([`band`]); neither the name nor an
//!   action is cut.
//! - **Columns are read down the page.** A table has a faint row of names
//!   above it ([`column_head`]) and cells of a fixed width, in steps of the
//!   terminal's cell.
//! - **A section starts with its name on a rule** ([`section`]): the line
//!   runs from the name to the edge and says where the section begins.
//! - **A button looks like one.** Every action has a frame ([`button_look`]).
//!   The action that is the next step is filled; the one with the keyboard
//!   has its frame in the colour of text. No action is a bare word.
//! - **Keys are keys.** A shortcut is shown as the keys to press, each in
//!   its own cap ([`keys`]).
//! - **A form fits its window.** A row of a form ([`form_row`]) has its
//!   name in a column of its own and its value beside it; where the value
//!   would get less than [`FORM_VALUE_MIN`], it goes under the name and
//!   takes the whole width. What stands beside a field ([`beside`]) goes
//!   under it in the same way. Nothing of a form runs past the edge of
//!   the page or is cut.
//! - **Shape before colour.** The two lamps of the theme stay what they
//!   are. On a page a state is told by a mark and by the weight of its
//!   words.
//!
//! Nothing here keeps state or takes the keyboard: these are the looks. A
//! page puts its own handlers on what it gets.

use gpui::{div, prelude::*, px, rgb, transparent_black, Div, Hsla, Stateful, Styled};

use crate::page_layout::SECTION_GAP;
use crate::theme::{
    m, GAP, INDENT, LINE, PAD, PAD_SMALL, PROSE_FONT, PROSE_HEADING, PROSE_LINE, PROSE_SIZE,
    RADIUS, ROW_HEIGHT, SURFACE, SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED,
    TEXT_SMALL,
};

/// How high the band at the top of a page is: as high as the header of a
/// pane, with room for the frame of a button in it.
pub const BAND_HEIGHT: f32 = ROW_HEIGHT + 2. * PAD_SMALL;
/// How wide the rail with the notes is: 42 cells, about 50 characters of
/// prose in a line.
pub const RAIL_WIDTH: f32 = INDENT * 21.;
/// The most the main part of a page gets wide: 132 cells, room for a row
/// of the widest table with its actions behind it. Wider than that, the
/// eye loses the row on its way across.
pub const MAIN_MAX_WIDTH: f32 = INDENT * 66.;
/// From this width of the page on the notes stand beside the content: the
/// main part then still has the 112 cells a table needs for one row an
/// entry. It is the page's own width, without sidebar and agent panel
/// ([`crate::page_layout::WidthStep`]).
pub const WIDE_FROM: f32 = 1314.;
/// How high a key cap is: a line of text and a pixel above and below.
const CAP_HEIGHT: f32 = TEXT_LINE + 2.;

/// The band at the top of a page. Its children stand in one row, as high
/// as the header of a pane, where they fit; where they do not, the actions
/// that have no room go to a second row, at the right edge as before. The
/// name of the page ([`band_title`]) is never cut for an action: in a
/// narrow window, at a large text, or in a language with longer words the
/// band gets higher instead.
///
/// The hairline under the band takes no room, so that a band of one row is
/// exactly [`BAND_HEIGHT`] high.
pub fn band() -> Div {
    div()
        .relative()
        .min_h(m(BAND_HEIGHT))
        .flex_none()
        .w_full()
        .px(m(PAD))
        .py(m(PAD_SMALL))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_x(m(PAD))
        .gap_y(m(PAD_SMALL))
        .bg(rgb(SURFACE))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(GAP))
                .bg(rgb(LINE)),
        )
}

/// The name of the page in its band, in the type of a pane's title. It is
/// laid out whole and takes the room the actions leave; only a name wider
/// than the whole band is cut.
pub fn band_title(title: String) -> Div {
    div()
        .flex_grow(1.)
        .flex_shrink(1.)
        .flex_basis(gpui::Length::Auto)
        .min_w_0()
        .truncate()
        .text_color(rgb(TEXT))
        .child(title)
}

/// A text in the band that is data, not the name of a page (the agent the
/// agent panel shows): it takes the room the actions leave and is cut
/// where that is too little, so that the band stays one row.
pub fn band_label(label: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_color(rgb(TEXT))
        .child(label)
}

/// How much an action stands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// The next step where it stands: filled.
    Primary,
    /// Any other action: a frame.
    Plain,
}

/// The frame of an action: in the colour of text where the keyboard is, a
/// hairline elsewhere.
pub fn frame(focused: bool) -> Hsla {
    if focused {
        rgb(TEXT).into()
    } else {
        rgb(LINE).into()
    }
}

/// The frame of something that only shows one where the keyboard is.
pub fn outline(focused: bool) -> Hsla {
    if focused {
        rgb(TEXT).into()
    } else {
        transparent_black()
    }
}

/// Gives an element the look of an action. The element keeps what it had:
/// its handlers, its name for tests, its child.
pub fn button_look<E: Styled>(element: E, tone: Tone, focused: bool) -> E {
    let element = element
        .h(m(ROW_HEIGHT))
        .flex_none()
        .px(m(PAD))
        .flex()
        .items_center()
        .border_1()
        .border_color(frame(focused))
        .rounded(m(RADIUS))
        .whitespace_nowrap()
        .cursor_pointer();
    match tone {
        Tone::Primary => element.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)),
        Tone::Plain => element.text_color(rgb(TEXT_MUTED)),
    }
}

/// The look of an action whose words are a whole phrase, or a name of the
/// user's: where the row is narrower than they are, as at a large text, they
/// take another line. They are never cut and never run past the edge. The row
/// it stands in has to wrap, or it has to be the only thing in it.
pub fn long_button_look<E: Styled>(element: E, tone: Tone, focused: bool) -> E {
    may_wrap(button_look(element, tone, focused))
}

/// The same for an action that has its look already.
pub fn may_wrap<E: Styled>(element: E) -> E {
    element
        .h(gpui::Length::Auto)
        .min_h(m(ROW_HEIGHT))
        .max_w_full()
        .whitespace_normal()
}

/// The keys of a shortcut as they are named, one for each cap: "Ctrl+Shift+D"
/// is Ctrl, Shift and D. A plus that stands where a key is expected is the
/// plus key itself.
pub fn key_pieces(shortcut: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut piece = String::new();
    // Whether a key is expected: at the start and after a plus that joins.
    let mut expects_key = true;
    for character in shortcut.chars() {
        if character == '+' && !expects_key {
            pieces.push(std::mem::take(&mut piece));
            expects_key = true;
        } else {
            piece.push(character);
            expects_key = false;
        }
    }
    if !piece.is_empty() {
        pieces.push(piece);
    }
    pieces
}

/// One key in its cap.
pub fn keycap(key: String) -> Div {
    div()
        .h(m(CAP_HEIGHT))
        .min_w(m(CAP_HEIGHT))
        .flex_none()
        .px(m(PAD_SMALL + 1.))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(LINE))
        .rounded(m(RADIUS))
        .whitespace_nowrap()
        .text_color(rgb(TEXT))
        .child(key)
}

/// A shortcut as the keys to press, side by side.
pub fn keys(shortcut: &str) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(m(PAD_SMALL))
        .children(key_pieces(shortcut).into_iter().map(keycap))
}

/// The start of a section: its name, and a rule from there to the edge. The
/// name is one step larger than what stands under it and has more room above
/// it than anything else on the page, so that it is found at a glance. Where
/// the page is narrower than the name, the name takes another line.
pub fn section(title: String) -> Div {
    div()
        .mt(m(SECTION_GAP))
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
                .child(title),
        )
        .child(rule().flex_1())
}

/// A hairline. In a column it is as wide as the column; in a row it takes
/// the width it is given.
pub fn rule() -> Div {
    div().h(px(GAP)).flex_none().bg(rgb(LINE))
}

/// The name of a column above a table, or of a group above its rows:
/// small and faint, because it is read once.
pub fn column_head(name: String) -> Div {
    div()
        .flex_none()
        .whitespace_nowrap()
        .text_size(m(TEXT_SMALL))
        .text_color(rgb(TEXT_FAINT))
        .child(name)
}

/// A cell of a table that is as wide as its column, whatever stands in it.
pub fn cell(width: f32) -> Div {
    div().w(m(width)).flex_none().min_w_0()
}

/// The least width the value of a form row keeps beside its name: 32
/// cells. In a narrower row the value goes under the name.
pub const FORM_VALUE_MIN: f32 = INDENT * 16.;

/// A row of a form: `name` (a cell of the width of the page's column of
/// names) and `value` beside it. Where the row is too narrow for the name
/// and [`FORM_VALUE_MIN`] of the value, the value goes under the name and
/// takes the whole width of the row: a field or a button never runs past
/// the edge, and the value is never squeezed to nothing.
pub fn form_row(name: Div, value: Div) -> Div {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_x(m(PAD))
        .child(name.flex_none())
        .child(
            value
                .flex_grow(1.)
                .flex_shrink(1.)
                .flex_basis(m(FORM_VALUE_MIN))
                .min_w(m(FORM_VALUE_MIN.min(INDENT * 8.)))
                .max_w_full(),
        )
}

/// Things side by side in a form, such as a field and its button: in a row
/// too narrow for all of them the ones that do not fit go to the next line,
/// each whole.
pub fn beside() -> Div {
    div().flex().flex_wrap().items_center().gap(m(PAD_SMALL))
}

/// The rail: the notes of a page, behind a hairline at its left. In a
/// window too low for all of them it scrolls on its own: no page can have a
/// rail that cuts a note off.
pub fn rail(name: &'static str) -> Stateful<Div> {
    div()
        .id(name)
        .w(m(RAIL_WIDTH))
        .flex_none()
        .h_full()
        .px(m(2. * PAD))
        .py(m(PAD))
        .flex()
        .flex_col()
        .gap(m(PAD))
        .border_l_1()
        .border_color(rgb(LINE))
        .overflow_y_scroll()
}

/// The same text for the screen, where no line ends inside an option of a
/// command: GPUI may break after a hyphen, and "-o -" over "H" reads as two
/// other options. Only for what is painted, never for what is compared,
/// copied or run: it holds a character nobody sees (U+2060).
pub fn whole_options(text: &str) -> String {
    let words = text.split(' ').map(|word| match word.starts_with('-') {
        true => word.replace('-', "-\u{2060}"),
        false => word.to_owned(),
    });
    words.collect::<Vec<_>>().join(" ")
}

/// The name of a note in the rail.
pub fn note_title(title: String) -> Div {
    div().flex_none().text_color(rgb(TEXT)).child(title)
}

/// A note: a sentence that explains, in the typeface of prose.
pub fn note(text: String) -> Div {
    div()
        .flex_none()
        .font_family(PROSE_FONT)
        .text_size(m(PROSE_SIZE))
        .line_height(m(PROSE_LINE))
        .text_color(rgb(TEXT_MUTED))
        .child(whole_options(&text))
}
