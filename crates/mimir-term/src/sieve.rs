//! The look at output before the grid library gets it.
//!
//! The grid library (`alacritty_terminal` 0.26.0 with `vte` 0.15.0) does
//! not tell everything a terminal has to know, and it sets no limit where
//! Mimir needs one:
//!
//! - its parser keeps a control string (OSC) in memory until the string
//!   ends, however long it is;
//! - a repeat (`CSI n b`) writes up to 65535 characters for a few bytes;
//! - it does not say that the screen or the scrollback was erased.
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

use crate::limits::{repeat_limit, MAX_CLIPBOARD_STRING, MAX_CONTROL_STRING};

/// The name that begins every control string of Mimir's own making. In
/// the output of a pane it means nothing: what stands behind it is left
/// out before any grid gets it, for every name there is or will be. What
/// Mimir has to say about the output of a pane it says beside the output
/// (`mimir_proto::PaneMark`), never in it (finding TB-7 of the review of
/// this branch: a program on a host could send the marks, and the grids
/// obeyed).
const OWN_NAME: &[u8] = b"]mimir;";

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
pub(crate) enum Sign {
    /// The screen is erased (`CSI 2 J`).
    ScreenErased,
    /// The scrollback is gone (`CSI 3 J` or a full reset).
    ScrollbackErased,
    /// A synchronized update begins (`CSI ? 2026 h`), or one that is open
    /// is begun again.
    UpdateBegins,
}

/// What the sieve hands on, in the order of the output.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Part<'a> {
    /// Bytes for the grid library.
    Bytes(&'a [u8]),
    /// The last byte of a sequence that means `Sign`. Everything before it
    /// was handed on already; with this byte the library acts.
    Ends(Sign, u8),
    /// What was handed on last costs the grid this many cells of work
    /// beyond its bytes: the characters a repeat writes, a screen or a row
    /// for a sequence that works on one. It stands right behind the bytes
    /// of that sequence, so that whoever counts work knows where it falls.
    Cost(usize),
}

/// The limits of a sieve. For a terminal they depend on the size of its
/// grid and on nothing else ([`Limits::of_grid`]): two grids of one pane
/// that are fed the same output must hand the same bytes to their parsers,
/// or they stop showing the same screen (finding TB2-1 of the second
/// review of this branch: the limit of a string followed an option that
/// the core's grid had and the window's had not).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// How often a repeat writes at most ([`crate::limits::repeat_limit`]).
    pub repeat: usize,
    /// How many cells the screen has: what a sequence that works on all of
    /// the screen counts as.
    pub screen: usize,
    /// How many cells a row has: what a sequence that works on a row
    /// counts as.
    pub row: usize,
    /// How long a control string may be, in bytes behind its escape.
    pub string: usize,
    /// The same for a write to the clipboard (`OSC 52`).
    pub clipboard_string: usize,
}

impl Limits {
    /// The limits of a terminal with a grid of this size. No option of
    /// the terminal has a say here: whether a write to the clipboard is
    /// taken is decided behind the parser, by the grid library, and a
    /// terminal that does not take such writes lets the string through
    /// all the same.
    pub(crate) fn of_grid(columns: usize, screen_lines: usize) -> Self {
        Self {
            repeat: repeat_limit(columns, screen_lines),
            screen: columns.saturating_mul(screen_lines),
            row: columns,
            string: MAX_CONTROL_STRING,
            clipboard_string: MAX_CLIPBOARD_STRING,
        }
    }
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
    /// How many sequences it read that work on all of the screen, and how
    /// many that work on a row.
    screens: usize,
    rows: usize,
}

/// What a sequence costs the grid beyond its bytes.
enum Cost {
    Nothing,
    Row,
    Screen,
}

/// What a control sequence costs. Only what is known to be cheap is
/// cheap: colours, the cursor and where it goes, tabs, the region that
/// scrolls, queries, switches that leave the screen alone. A sequence
/// nobody knows counts as a screen; it can then only slow its own pane
/// down (finding TB-4 of the review of this branch: work was counted for
/// repeats alone, and `ESC # 8` or `CSI 2 J` cost a screen for three
/// bytes all the same).
fn cost_of_sequence(params: &Params, intermediates: &[u8], action: char) -> Cost {
    match (intermediates, action) {
        // A repeat is counted by its count.
        ([], 'b') => Cost::Nothing,
        ([], 'A'..='I' | 'Z' | 'a' | 'c'..='h' | 'l'..='n' | 'r'..='u') => Cost::Nothing,
        ([], 'K' | 'X' | '@' | 'P') | ([b'?'], 'K') => Cost::Row,
        // Switches: the other screen and the width cost a screen.
        ([b'?'], 'h' | 'l') => {
            let whole = |mode: &u16| matches!(*mode, 3 | 47 | 1047 | 1049);
            if params.iter().flatten().any(whole) {
                Cost::Screen
            } else {
                Cost::Nothing
            }
        }
        ([b'?'], 'n' | 'u' | 'm') | ([b'$'] | [b'?', b'$'], 'p') | ([b' '], 'q') => Cost::Nothing,
        ([b'>'], 'c' | 'm' | 'u') | ([b'='], 'c' | 'u') | ([b'<'], 'u') => Cost::Nothing,
        _ => Cost::Screen,
    }
}

/// The same for an escape sequence.
fn cost_of_escape(intermediates: &[u8], byte: u8) -> Cost {
    match (intermediates, byte) {
        // Save and restore, the keypad, a line down or up, a tab stop,
        // the end of a string, who the terminal is.
        ([], b'7' | b'8' | b'=' | b'>' | b'D' | b'E' | b'H' | b'M' | b'Z' | b'\\') => Cost::Nothing,
        // A set of characters.
        ([b'(' | b')' | b'*' | b'+'], _) => Cost::Nothing,
        // A full reset, the screen full of letters, and what nobody knows.
        _ => Cost::Screen,
    }
}

enum Found {
    Sign(Sign),
    /// A repeat of this count.
    Repeat(usize),
}

impl Watch {
    fn ended(&mut self) {
        self.acted = true;
        self.over = true;
    }

    /// What the sequences of this step cost, in cells.
    fn cost(&self, limits: Limits) -> usize {
        (self.screens.saturating_mul(limits.screen))
            .saturating_add(self.rows.saturating_mul(limits.row))
    }

    fn costs(&mut self, cost: Cost) {
        match cost {
            Cost::Nothing => {}
            Cost::Row => self.rows += 1,
            Cost::Screen => self.screens += 1,
        }
    }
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

    /// A control string means nothing to the sieve, whatever its name.
    fn osc_dispatch(&mut self, _params: &[&[u8]], _bell_terminated: bool) {
        self.ended();
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        self.ended();
        // The library does nothing with a sequence it could not take whole.
        if ignore {
            return;
        }
        self.costs(cost_of_sequence(params, intermediates, action));
        // As the library reads it: any of the switches may be the one.
        let begins = |parameter: &[u16]| parameter.first() == Some(&2026);
        if intermediates == [b'?'] && action == 'h' && params.iter().any(begins) {
            self.found = Some(Found::Sign(Sign::UpdateBegins));
        }
        // The next three have no byte between parameter and final byte.
        if !intermediates.is_empty() {
            return;
        }
        // The first parameter, as the library reads it.
        let first = params
            .iter()
            .next()
            .and_then(|parameter| parameter.first().copied())
            .unwrap_or(0);
        self.found = match (action, first) {
            ('J', 2) => Some(Found::Sign(Sign::ScreenErased)),
            ('J', 3) => Some(Found::Sign(Sign::ScrollbackErased)),
            // No count and a count of zero are one.
            ('b', count) => Some(Found::Repeat(usize::from(count.max(1)))),
            _ => None,
        };
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        self.ended();
        self.costs(cost_of_escape(intermediates, byte));
        if byte == b'c' && intermediates.is_empty() {
            self.found = Some(Found::Sign(Sign::ScrollbackErased));
        }
    }

    /// The parser stops right behind what was found or costs work, so that
    /// its place in the output is known to the byte. It also stops behind a control
    /// character that acted without ending anything: inside a sequence
    /// that is the last byte it was not silent for, and what follows may
    /// be a string. (Behind text, or behind the end of a sequence, it
    /// reads text or the data of a device string, which it keeps none of.)
    fn terminated(&self) -> bool {
        self.found.is_some() || self.screens + self.rows > 0 || (self.acted && !self.over)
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
    head: [u8; OWN_NAME.len()],
    head_length: usize,
    /// A sequence began with the last escape and may still be a repeat: it
    /// is not handed on yet.
    holding: bool,
    /// The part of such a sequence that came with earlier output.
    held: Vec<u8>,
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
                // While the first bytes behind an escape are not all
                // known, no more than those are read: they decide which
                // limit holds.
                let head = self.head.len() - self.head_length;
                let head = if head == 0 { usize::MAX } else { head };
                run = &run[..run.len().min(limit - self.silent).min(head)];
                // The parser can lose a character where a piece ends inside
                // one (tests/split_feed.rs).
                match len_without_partial_character(run) {
                    0 => {}
                    whole => run = &run[..whole],
                }
            }

            let taken = self.step(run);
            at += taken;
            let mut cost = self.last.cost(limits);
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
                    cost = cost.saturating_add(count.min(limits.repeat));
                }
                Some(Found::Sign(sign)) => {
                    self.holding = false;
                    self.hand_on(bytes, &mut from, at - 1, sink);
                    from = at;
                    sink(Part::Ends(sign, bytes[at - 1]));
                }
            }
            if cost > 0 {
                // Right behind the sequence that costs it.
                self.holding = false;
                self.hand_on(bytes, &mut from, at, sink);
                sink(Part::Cost(cost));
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

    /// How many bytes the parser may be silent for behind the last escape.
    fn limit(&self, limits: Limits) -> usize {
        let head = &self.head[..self.head_length];
        if head == OWN_NAME {
            // Nothing behind Mimir's own name reaches a grid.
            OWN_NAME.len()
        } else if head.starts_with(b"]52;") {
            // Only a string that begins exactly so is a write to the
            // clipboard. Anything else that is long has the small limit;
            // a wrong guess here can cost a string, never memory without
            // end.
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
