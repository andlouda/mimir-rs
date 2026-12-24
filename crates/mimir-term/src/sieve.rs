//! The look at output before the grid library gets it.
//!
//! The grid library (`alacritty_terminal` 0.26.0 with `vte` 0.15.0) does
//! not tell everything a terminal has to know, and it sets no limit where
//! Mimir needs one:
//!
//! - its parser keeps a control string (OSC) in memory until the string
//!   ends, however long it is;
//! - a repeat (`CSI n b`) writes up to 65535 characters for a few bytes;
//! - it does not say that the screen or the scrollback was erased, nor
//!   where one of Mimir's own marks stands in the output.
//!
//! Mimir once followed the bytes with a state machine of its own for that.
//! The two disagreed (`ESC NUL ]` began a control string for the parser and
//! not for the copy), and the limit could be stepped around (finding T-3 of
//! the audit of the terminal of 24 December 2026). A copy can always drift
//! from what it copies, so there is none any more: the sieve runs a second
//! parser of the very same type (`vte::Parser`) over the same bytes, one
//! step ahead of the library, and goes by what that parser reports.
//!
//! What the sieve relies on, each with a test against the parser itself
//! (`tests/sieve.rs`):
//!
//! 1. The library hands its parser every byte it is given, in order
//!    (during a synchronized update later, but the same bytes). So the two
//!    parsers are in the same state after the same bytes.
//! 2. A parser that reads plain text reports something for every
//!    character. One that has reported nothing for more bytes than a
//!    character has is inside a sequence or a string.
//! 3. Only an escape leads into a control string, and the string is empty
//!    then. So the string is never longer than the bytes since the last
//!    escape that the parser was silent for.
//! 4. An escape, a cancel (0x18) and a substitute (0x1A) end every string;
//!    a bell ends a control string.
//!
//! From 2 to 4: once the parser has been silent for as many bytes as a
//! control string may have, everything up to the next of those four bytes
//! is left out (but for the up to three bytes that end a character begun
//! before). Nothing is lost but the rest of a string or of a sequence that
//! is far too long.

use alacritty_terminal::vte::{Params, Parser, Perform};

/// Stands in the output of a pane right before and right after what
/// rebuilds its picture from the history of tmux: that output is not new,
/// and what was closed to clients stays closed
/// ([`crate::Terminal::close_to_clients`]). A control string no program
/// sends and every terminal ignores; a program that sends one can only
/// close more of its pane.
pub const PICTURE_BEGINS: &[u8] = b"\x1b]mimir;picture;begins\x07";
pub const PICTURE_ENDS: &[u8] = b"\x1b]mimir;picture;ends\x07";

/// Stands in the output of a pane where its owner ended a synchronized
/// update that the program left open (`CSI ? 2026 h` without its end). The
/// owner of a pane decides that, by its clock; every other grid that is fed
/// the same output ends the update at this very place and so shows the
/// same screen (finding T-5 of the same audit). A program that sends the
/// mark itself ends its own update early, which it may do anyway.
pub const UPDATE_ENDS: &[u8] = b"\x1b]mimir;update;ends\x07";

const ESCAPE: u8 = 0x1B;
const BELL: u8 = 0x07;
const CANCEL: u8 = 0x18;
const SUBSTITUTE: u8 = 0x1A;

/// The second parser is fed in pieces of at most this many bytes.
const PIECE: usize = 256;

/// A sequence is held back for this many bytes at most, for the case that
/// it turns out to be a repeat that is to be made smaller. The longest
/// repeat a program writes without padding has nine.
const HOLD: usize = 32;

/// What the sieve found at a place in the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    /// The screen is erased (`CSI 2 J`).
    ScreenErased,
    /// The scrollback is gone (`CSI 3 J` or a full reset).
    ScrollbackErased,
    /// [`PICTURE_BEGINS`].
    PictureBegins,
    /// [`PICTURE_ENDS`].
    PictureEnds,
    /// [`UPDATE_ENDS`].
    UpdateEnds,
}

/// What the sieve hands on, in the order of the output.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Part<'a> {
    /// Bytes for the grid library.
    Bytes(&'a [u8]),
    /// The last byte of a sequence that means `Mark`. Everything before it
    /// was handed on already; with this byte the library acts.
    Ends(Mark, u8),
}

/// The limits that depend on the terminal.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// How often a repeat writes at most ([`crate::limits::repeat_limit`]).
    pub repeat: usize,
    /// How long a control string may be, in bytes behind its escape.
    pub string: usize,
    /// The same for a write to the clipboard (`OSC 52`).
    pub clipboard_string: usize,
}

/// What the second parser reported for the bytes of one step.
#[derive(Default)]
struct Watch {
    /// It reported anything at all.
    acted: bool,
    /// A sequence ended, or text was read: what began with the last escape
    /// is over.
    over: bool,
    found: Option<Found>,
}

enum Found {
    Mark(Mark),
    /// A repeat of this count.
    Repeat(usize),
}

impl Watch {
    fn ended(&mut self) {
        self.acted = true;
        self.over = true;
    }
}

/// Whether a control string is these three words.
fn is_words(params: &[&[u8]], words: [&[u8]; 3]) -> bool {
    params.len() == words.len() && params.iter().zip(words).all(|(param, word)| *param == word)
}

impl Perform for Watch {
    fn print(&mut self, _character: char) {
        self.ended();
    }

    fn execute(&mut self, byte: u8) {
        self.acted = true;
        // The other control characters act without ending a sequence.
        if matches!(byte, CANCEL | SUBSTITUTE) {
            self.over = true;
        }
    }

    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: char) {
        self.ended();
    }

    fn put(&mut self, _byte: u8) {
        self.ended();
    }

    fn unhook(&mut self) {
        self.ended();
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], bell_terminated: bool) {
        self.ended();
        // Mimir's marks end with a bell.
        if !bell_terminated {
            return;
        }
        let mark = if is_words(params, [b"mimir", b"picture", b"begins"]) {
            Mark::PictureBegins
        } else if is_words(params, [b"mimir", b"picture", b"ends"]) {
            Mark::PictureEnds
        } else if is_words(params, [b"mimir", b"update", b"ends"]) {
            Mark::UpdateEnds
        } else {
            return;
        };
        self.found = Some(Found::Mark(mark));
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        self.ended();
        // The library does nothing with a sequence it could not take whole,
        // and these three have no byte between parameter and final byte.
        if ignore || !intermediates.is_empty() {
            return;
        }
        // The first parameter, as the library reads it.
        let first = params
            .iter()
            .next()
            .and_then(|parameter| parameter.first().copied())
            .unwrap_or(0);
        self.found = match (action, first) {
            ('J', 2) => Some(Found::Mark(Mark::ScreenErased)),
            ('J', 3) => Some(Found::Mark(Mark::ScrollbackErased)),
            // No count and a count of zero are one.
            ('b', count) => Some(Found::Repeat(usize::from(count.max(1)))),
            _ => None,
        };
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        self.ended();
        if byte == b'c' && intermediates.is_empty() {
            self.found = Some(Found::Mark(Mark::ScrollbackErased));
        }
    }

    /// The parser stops right behind what was found, so that its place in
    /// the output is known to the byte. It also stops behind a control
    /// character that acted without ending anything: inside a sequence
    /// that is the last byte it was not silent for, and what follows may
    /// be a string. (Behind text, or behind the end of a sequence, it
    /// reads text or the data of a device string, which it keeps none of.)
    fn terminated(&self) -> bool {
        self.found.is_some() || (self.acted && !self.over)
    }
}

/// Follows the output one step ahead of the grid library; see the head of
/// this file.
#[derive(Default)]
pub(crate) struct Sieve {
    /// The second parser.
    twin: Parser,
    /// Bytes since the last escape for which the second parser reported
    /// nothing, up to the last time it did.
    silent: usize,
    /// Bytes that were let through beyond the limit to end a character.
    overrun: u8,
    /// The first bytes behind the last escape.
    head: [u8; 4],
    head_length: usize,
    /// A sequence began with the last escape and may still be a repeat: it
    /// is not handed on yet.
    holding: bool,
    /// The part of such a sequence that came with earlier output.
    held: Vec<u8>,
    /// Characters that repeats wrote since the last question.
    repeated: usize,
    /// What the second parser reported for the last step.
    last: Watch,
}

impl Sieve {
    /// Takes output and hands on, through `sink` and in order, what the
    /// grid library is to get of it and what was found in it.
    pub(crate) fn feed(&mut self, bytes: &[u8], limits: Limits, sink: &mut dyn FnMut(Part<'_>)) {
        // Where the bytes begin that are not handed on yet.
        let mut from = 0;
        // Where the sequence that is held begins, or goes on if it began
        // with earlier output.
        let mut sequence = 0;
        let mut at = 0;
        while at < bytes.len() {
            let byte = bytes[at];
            if byte == ESCAPE {
                // What was held from earlier output is no repeat.
                self.hand_on_held(sink);
                self.step(&bytes[at..at + 1]);
                self.holding = true;
                self.silent = 0;
                self.overrun = 0;
                self.head_length = 0;
                sequence = at;
                at += 1;
                continue;
            }
            let piece = &bytes[at..bytes.len().min(at + PIECE)];
            let run = piece
                .iter()
                .position(|byte| *byte == ESCAPE)
                .unwrap_or(piece.len());
            let mut run = &piece[..run];
            let limit = self.limit(limits);
            if self.silent >= limit {
                let ends = matches!(byte, BELL | CANCEL | SUBSTITUTE);
                // A string that is cut inside a character would not be
                // text any more, and the library would drop all of it.
                let completes = (0x80..=0xBF).contains(&byte) && self.overrun < 3;
                if completes {
                    self.overrun += 1;
                }
                if !ends && !completes {
                    self.overrun = 3;
                    self.holding = false;
                    self.hand_on(bytes, &mut from, at, sink);
                    at += run
                        .iter()
                        .position(|byte| matches!(*byte, BELL | CANCEL | SUBSTITUTE))
                        .unwrap_or(run.len());
                    from = at;
                    continue;
                }
                run = &run[..1];
            } else {
                run = &run[..run.len().min(limit - self.silent)];
                // The parser can lose a character where a piece ends inside
                // one (tests/split_feed.rs).
                match len_without_partial_character(run) {
                    0 => {}
                    whole => run = &run[..whole],
                }
            }

            let taken = self.step(run);
            at += taken;
            match self.take_found() {
                None => {
                    let length = self.held.len() + (at - sequence);
                    if self.holding && (self.over() || length > HOLD) {
                        self.holding = false;
                    }
                }
                Some(Found::Repeat(count)) => {
                    if count > limits.repeat {
                        // By the length of the sequence alone, so that it
                        // does not matter in which pieces the output came.
                        let length = self.held.len() + (at - sequence);
                        if self.holding && length <= HOLD {
                            // The whole sequence is still here: a smaller
                            // one takes its place.
                            if self.held.is_empty() {
                                self.hand_on(bytes, &mut from, sequence, sink);
                            }
                            self.held.clear();
                            sink(Part::Bytes(&repeat_of(limits.repeat)));
                        } else {
                            // Its beginning is handed on already: a cancel
                            // in place of its last byte ends it unread.
                            self.hand_on(bytes, &mut from, at - 1, sink);
                            sink(Part::Bytes(&[CANCEL]));
                        }
                        from = at;
                    }
                    self.holding = false;
                    self.repeated = self.repeated.saturating_add(count.min(limits.repeat));
                }
                Some(Found::Mark(mark)) => {
                    self.holding = false;
                    self.hand_on(bytes, &mut from, at - 1, sink);
                    from = at;
                    sink(Part::Ends(mark, bytes[at - 1]));
                }
            }
        }
        if self.holding {
            if self.held.is_empty() {
                self.hand_on(bytes, &mut from, sequence, sink);
            }
            self.held.extend_from_slice(&bytes[sequence.max(from)..]);
        } else {
            self.hand_on(bytes, &mut from, bytes.len(), sink);
        }
    }

    /// How many characters repeats wrote since this was asked last, after
    /// their counts were made smaller.
    pub(crate) fn take_repeated(&mut self) -> usize {
        std::mem::take(&mut self.repeated)
    }

    /// How many bytes the parser may be silent for behind the last escape.
    fn limit(&self, limits: Limits) -> usize {
        // Only a string that begins exactly so is a write to the
        // clipboard. Anything else that is long has the small limit; a
        // wrong guess here can cost a string, never memory without end.
        if self.head[..self.head_length] == *b"]52;" {
            limits.clipboard_string
        } else {
            limits.string
        }
    }

    /// Lets the second parser read `bytes`, up to and with the byte that
    /// ends something worth a [`Found`]. Returns how many bytes it read.
    fn step(&mut self, bytes: &[u8]) -> usize {
        let mut watch = Watch::default();
        let mut taken = self.twin.advance_until_terminated(&mut watch, bytes);
        if taken == 0 {
            // Never seen: the parser reads at least one byte. Should it
            // not, the two parsers still get the same bytes.
            self.twin.advance(&mut watch, bytes);
            taken = bytes.len();
        }
        for byte in &bytes[..taken] {
            if self.head_length < self.head.len() && *byte != ESCAPE {
                self.head[self.head_length] = *byte;
                self.head_length += 1;
            }
        }
        if watch.acted {
            self.silent = 0;
            self.overrun = 0;
        } else {
            self.silent += taken;
        }
        self.last = watch;
        taken
    }

    fn take_found(&mut self) -> Option<Found> {
        self.last.found.take()
    }

    fn over(&self) -> bool {
        self.last.over
    }

    /// Hands on what is held from earlier output.
    fn hand_on_held(&mut self, sink: &mut dyn FnMut(Part<'_>)) {
        if !self.held.is_empty() {
            sink(Part::Bytes(&self.held));
            self.held.clear();
        }
    }

    /// Hands on what is held from earlier output and `bytes[*from..to]`.
    fn hand_on(
        &mut self,
        bytes: &[u8],
        from: &mut usize,
        to: usize,
        sink: &mut dyn FnMut(Part<'_>),
    ) {
        self.hand_on_held(sink);
        if *from < to {
            sink(Part::Bytes(&bytes[*from..to]));
            *from = to;
        }
    }
}

/// A repeat of `count`, as a program writes it.
fn repeat_of(count: usize) -> Vec<u8> {
    format!("\x1b[{count}b").into_bytes()
}

/// Length of `bytes` without an incomplete UTF-8 character at the end.
pub(crate) fn len_without_partial_character(bytes: &[u8]) -> usize {
    let len = bytes.len();
    for back in 1..=len.min(3) {
        let needed = match bytes[len - back] {
            0x80..=0xBF => continue,
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        return if needed > back { len - back } else { len };
    }
    len
}

#[cfg(test)]
mod tests;
