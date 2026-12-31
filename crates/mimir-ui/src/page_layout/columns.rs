//! The columns of a page: the main part with the content, and what stands
//! at its right (`docs/SPEC.md`, "Seiten statt Dialoge";
//! `docs/UI-SEITEN.md`, "Die Spalten einer Seite").
//!
//! ```text
//! +----------------------------------+----------+------------+-----------+
//! | main part, up to its measure     |   room   |  sections  |   rail    |
//! +----------------------------------+----------+------------+-----------+
//!   starts at the left edge            what is    side columns: they end
//!                                      left over  at the right edge
//! ```
//!
//! One rule for every page, and no page measures a column of its own:
//!
//! - **A side column ends at the right edge of the page**, the way the
//!   agent panel ends at the right edge of the window. Until 31 December
//!   2026 the side columns followed the main part at once, and what a wide
//!   window had beyond them stayed empty at their right: on the page "AI"
//!   the list of the sections stood in the middle of the page at every
//!   width (seen in the built program).
//! - **The main part starts at the left edge** and takes what the side
//!   columns leave, up to its measure ([`main_column`]).
//! - **A side column has a least and a most width** ([`SideWidth`],
//!   [`side_column`]). It gets wider only once the main part has its
//!   measure.
//! - **What is left after that is room between the main part and the side
//!   columns** ([`body`]). Nothing is painted there.
//! - **Beside a side column the main part is never narrower than
//!   [`MAIN_LEAST`].** Below the width of its step a column is not built at
//!   all: the notes follow the content, the section stands in the bar above
//!   it ([`super::WidthStep`]). The widths of the steps are held against
//!   that when the program is built, below.
//!
//! The rule is flexbox and nothing else, so it holds in the first frame and
//! at every size of the text: the main part is a flex item that may shrink
//! from its measure and never grows, a side column one that may grow from
//! its least width and never shrinks, and the margin at the right of the
//! main part takes the rest.

use gpui::{div, prelude::*, AnyElement, Div, Stateful, Styled};

use super::{CONTENT_WIDTH, SECTIONS_FROM, SECTIONS_WIDTH};
use crate::page::{RAIL_WIDTH, WIDE_FROM};
use crate::theme::{m, INDENT};

/// The most the list of the sections gets wide: 40 cells, room for the
/// longest name of a section in one line in both languages.
pub const SECTIONS_MAX_WIDTH: f32 = INDENT * 20.;

/// How wide a side column is, at the default size of the text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SideWidth {
    /// It is never narrower.
    pub least: f32,
    /// It gets as wide as this where the page has the room.
    pub most: f32,
}

/// The list of the sections: 26 to 40 cells.
pub const SECTIONS: SideWidth = SideWidth {
    least: SECTIONS_WIDTH,
    most: SECTIONS_MAX_WIDTH,
};

/// The rail with the notes: 42 cells, about 50 characters of prose in a
/// line, at every width of the page.
pub const RAIL: SideWidth = SideWidth {
    least: RAIL_WIDTH,
    most: RAIL_WIDTH,
};

/// The least the main part of a page is wide beside a side column: the 80
/// cells of a page of text and switches.
pub const MAIN_LEAST: f32 = CONTENT_WIDTH;

// A step puts a column beside the content only where the content keeps its
// least width: the list from `SECTIONS_FROM` on, the rail from `WIDE_FROM`
// on, and both together on a page that has both.
const _: () = assert!(SECTIONS.most >= SECTIONS.least && RAIL.most >= RAIL.least);
const _: () = assert!(SECTIONS_FROM - SECTIONS.least >= MAIN_LEAST);
const _: () = assert!(WIDE_FROM - RAIL.least >= MAIN_LEAST);
const _: () = assert!(WIDE_FROM - RAIL.least - SECTIONS.least >= MAIN_LEAST);

/// Gives the main part of a page its width: its measure where the page has
/// the room, else what the side columns leave. It never grows past the
/// measure and is the only part of the row that gives way.
pub fn main_column<E: Styled>(element: E, measure: f32) -> E {
    element
        .flex_grow(0.)
        .flex_shrink(1.)
        .flex_basis(m(measure))
        .min_w_0()
        .max_w(m(measure))
}

/// Gives a side column its width: its least one, and more up to its most
/// where the main part has its measure and the page is wider still. It
/// never gives way to the main part.
pub fn side_column<E: Styled>(element: E, width: SideWidth) -> E {
    let grows = if width.most > width.least { 1. } else { 0. };
    element
        .flex_grow(grows)
        .flex_shrink(0.)
        .flex_basis(m(width.least))
        .min_w(m(width.least))
        .max_w(m(width.most))
}

/// What stands under the band: the main part at the left edge, and at the
/// right edge, one after the other, what the step of the page puts beside
/// it. The margin at the right of the main part takes the room that is left
/// over once every column has its width, so the last side column ends where
/// the page ends.
pub fn body(main: Stateful<Div>, beside: impl IntoIterator<Item = AnyElement>) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .child(main.mr_auto())
        .children(beside)
}
