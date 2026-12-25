//! What output may cost (docs/SPEC.md, "Was Ausgabe kosten darf").
//!
//! A host and the programs on it are not trusted. Whatever they write, a
//! terminal keeps no more than a fixed multiple of the bytes it was fed,
//! beside its grid, and one sequence costs no more work than one screen.
//! The grid library sets no such limits, or sets them far too high; every
//! number Mimir sets in its place stands here, and nowhere else.

use crate::links::MAX_ADDRESS_BYTES;

/// The most characters without width one cell keeps (combining marks,
/// joiners, selectors). Further ones are dropped. The library keeps them in
/// a list without an end.
pub const MAX_MARKS: usize = 8;

/// The most a repeat (`CSI n b`) may ask for in any grid; the count the
/// parser itself can hold.
const MAX_REPEAT: usize = u16::MAX as usize;

/// How often a repeat (`CSI n b`) writes its character at most in a grid
/// of this size: once into every cell of the screen. More could only push
/// the same rows into the scrollback again and again.
pub fn repeat_limit(columns: usize, screen_lines: usize) -> usize {
    columns.saturating_mul(screen_lines).clamp(1, MAX_REPEAT)
}

/// The longest control string (OSC) that reaches the parser, in bytes
/// behind its escape; the rest of a longer one is dropped up to its end.
/// Enough for a title, for a link with its target and for a set of colours.
/// The parser keeps such a string in memory without any limit of its own.
pub const MAX_CONTROL_STRING: usize = 4096;

/// The same for a write to the clipboard (`OSC 52`): the text comes in
/// the string itself. In every terminal, whether it takes such writes or
/// not: what reaches the parser must not depend on an option that one
/// grid of a pane has and another has not.
pub const MAX_CLIPBOARD_STRING: usize = 1 << 20;

/// The longest title that is kept or passed on, in bytes.
pub const MAX_TITLE: usize = 1024;

/// How many titles a program can put aside (`CSI 22 t`). The library would
/// keep 4096 of them, each a copy of its own.
pub const MAX_TITLE_STACK: usize = 16;

/// How many modes of the keyboard a program can put aside (`CSI > u`).
/// The library is not asked to keep any today (the keyboard protocol of
/// kitty is off); should that change, its own limit of 4096 ends in a
/// crash (it takes a title off the wrong stack once the stack is full).
pub const MAX_KEYBOARD_MODES: usize = 16;

/// The longest target of a link (OSC 8) a cell keeps, in bytes: one more
/// than an address may have, so that a longer target is still known to be
/// no address, and at most three more to end on a whole character.
pub const MAX_LINK_TARGET: usize = MAX_ADDRESS_BYTES + 1;

/// The longest name of a link (the `id` of OSC 8) that is kept, in bytes.
pub const MAX_LINK_ID: usize = 256;

/// The least contrast between text and what is behind it for the text to
/// count as seen: the ratio of their relative luminance by the formula of
/// the WCAG (1 is no contrast at all, 21 is black on white). Below it text
/// is not copied, not found and not given to a client; it is painted as it
/// is. Only what really is not seen is below it: `#000030` on black is
/// 1.04; the comments of a dark editor theme are about 1.7, and the
/// closest pair of colours that a program is likely to mean to be read
/// (the palette's black on the pane's black) is 1.27.
pub const LEAST_CONTRAST: f32 = 1.1;

/// The longest answer to a query of the program, in bytes.
pub const MAX_ANSWER: usize = 64;

/// How much a terminal fed in slices ([`crate::Backlog`]) takes in one go:
/// bytes of output plus characters written by repeats.
pub const SLICE_WORK: usize = 256 * 1024;

/// The size of the pieces such a terminal is fed in, in bytes: after each
/// the work so far is looked at.
pub const SLICE_PIECE: usize = 512;

/// The most output that may wait for such a terminal before its owner
/// holds the output back at its source, in bytes ([`crate::Backlog`]).
/// What is on its way by then still arrives; nothing is ever fed in one go
/// to catch up.
pub const MAX_BACKLOG: usize = 1024 * 1024;

/// How little has to wait before output that was held back flows again.
pub const BACKLOG_RELEASE: usize = SLICE_WORK;

/// Cuts `text` to at most `most` bytes, on a whole character.
pub(crate) fn cut(text: &mut String, most: usize) {
    if text.len() <= most {
        return;
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

/// Cuts `text` to the first whole character that ends at or behind `least`
/// bytes: the result is longer than `least - 1` bytes if `text` was.
pub(crate) fn cut_behind(text: &mut String, least: usize) {
    if text.len() <= least {
        return;
    }
    let mut end = least;
    while !text.is_char_boundary(end) {
        end += 1;
    }
    text.truncate(end);
}
