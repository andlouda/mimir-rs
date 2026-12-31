//! The one scale of room, and what a control gets of it at least
//! (`docs/SPEC.md`, "Seiten statt Dialoge"; `docs/UI-SEITEN.md`, "Maße").
//!
//! The owner on 31 December 2026: the buttons should have some room in
//! every direction, it all looks packed together. Room is the one means
//! there is for that: on the Raspberry Pi every filled area costs time at
//! each key press, and the design has no cards, no shadows and no rounded
//! boxes to set things apart with. So what belongs together stands close,
//! what does not stands apart, and both come from one scale.
//!
//! # The steps
//!
//! ```text
//! SPACE_TIGHT    4   what belongs together: the lines of one entry, a mark
//!                    and its word
//! SPACE_NEAR     8   two paragraphs; two controls; a control and its text
//! SPACE_ROOMY   12   the frame of a button and its words
//! SPACE_APART   16   two entries of a list; the content and the edge of
//!                    its page
//! SPACE_WIDE    32   two sections
//! ```
//!
//! [`super::PAD_SMALL`] and [`super::PAD`] are the first two steps under
//! the names chrome always had for them; the gaps of a page
//! (`crate::page_layout`) are steps of it by what they separate. That is
//! held below, so that there is one scale and not three.
//!
//! # What a control gets
//!
//! A control is whatever is clicked or typed into: a button, a choice, a
//! field. The parts the pages share give it this much and a page sets no
//! number of its own ([`crate::page::button_look`], [`crate::page::beside`],
//! `crate::page_parts::controls`):
//!
//! - [`HIT_MIN`]: it is never lower than a row of chrome.
//! - [`BUTTON_PAD`]: between the frame of a button and its words, at the
//!   left and at the right. Above and below, the words stand in the middle
//!   of the row.
//! - [`CONTROL_GAP`]: between two controls, side by side or, where a row of
//!   them wraps, one above the other.
//! - [`CONTROL_CLEAR`]: between a row of controls and the text or the line
//!   above and below it.
//!
//! All of these are measures at the default size of the text and grow with
//! it ([`super::m`]).

use super::{PAD, PAD_SMALL, ROW_HEIGHT};

/// What belongs together: the lines of one entry, a mark and its word, the
/// caps of one shortcut.
pub const SPACE_TIGHT: f32 = 4.;
/// Two paragraphs about the same thing; two controls; a control and the
/// text that belongs to it.
pub const SPACE_NEAR: f32 = 8.;
/// The frame of a button and its words.
pub const SPACE_ROOMY: f32 = 12.;
/// Two entries of a list; the content of a page and its edge.
pub const SPACE_APART: f32 = 16.;
/// Two sections.
pub const SPACE_WIDE: f32 = 32.;

/// The least height of whatever is clicked: a row of chrome. It is the
/// height of a row of the terminal with its padding, so a control sits on
/// the grid, and it is the least target size WCAG 2.2 asks for (24 pixels).
pub const HIT_MIN: f32 = ROW_HEIGHT;
/// Between the frame of a button and its words, left and right.
pub const BUTTON_PAD: f32 = SPACE_ROOMY;
/// Between two controls that are neighbours, in either direction.
pub const CONTROL_GAP: f32 = SPACE_NEAR;
/// Between a row of controls and the text or the line above and below it.
pub const CONTROL_CLEAR: f32 = SPACE_NEAR;

// One scale: the paddings of chrome are its first two steps, the steps
// stand in one order, and nothing a control gets is off the scale or below
// what a pointer needs.
const _: () = assert!(PAD_SMALL == SPACE_TIGHT && PAD == SPACE_NEAR);
const _: () = assert!(SPACE_TIGHT < SPACE_NEAR && SPACE_NEAR < SPACE_ROOMY);
const _: () = assert!(SPACE_ROOMY < SPACE_APART && SPACE_APART < SPACE_WIDE);
const _: () = assert!(HIT_MIN >= 24.);
const _: () = assert!(BUTTON_PAD > PAD && CONTROL_GAP > PAD_SMALL && CONTROL_CLEAR > PAD_SMALL);
