//! Merge requests and issues named by their number: `!243` and `#17`
//! (docs/SPEC.md, section "Terminal und Copy/Paste", "MR- und
//! Issue-Verweise").
//!
//! What is found here is a sign and a number, nothing more. Which address
//! they stand for is not to be read from a screen: the window makes it from
//! the Git remote of the pane (`mimir_core::forge`), and a reference
//! without a remote is no link.
//!
//! # The rule
//!
//! A reference is `!` or `#` and then 1 to [`MAX_REFERENCE_DIGITS`] digits
//! `0` to `9`, the first of which is not `0`. It is a word of its own:
//!
//! - before the sign stands the start of the text, a blank, or one of
//!   `(` `[` `{` `"` `'` `` ` ``;
//! - after the digits stands the end of the text, a blank, or up to the
//!   next blank nothing but the punctuation of a sentence: `.` `,` `;` `:`
//!   `!` `?` `)` `]` `}` `"` `'` `` ` ``.
//!
//! So `a#1`, `MR!243`, `#fff`, `#12ab`, `# 17` (a comment of the shell),
//! `#!/bin/sh`, `#1.5`, `!0`, `#017` and a number of ten digits or more are
//! none. A colour of digits alone (`#123`) cannot be told from an issue.
//!
//! # In the grid
//!
//! [`reference_at`] reads the line of text around a cell as
//! `crate::links` reads it: rows the terminal wrapped are one line, and a
//! character that does not show is a blank. A reference in an address, or
//! in text the program linked to a target of its own (OSC 8), is none.

use std::ops::Range;

use mimir_proto::cut::part;

use crate::links::{links_in_rows, rows_of_bytes, shown_characters, REPLACEMENT};
use crate::selection::GridPoint;
use crate::terminal::Terminal;

/// The most digits the number of a reference has: nine, far more than a
/// project has merge requests or issues.
pub const MAX_REFERENCE_DIGITS: usize = 9;

/// The most bytes that are read of a line around a reference: the sign,
/// the digits and a character on either side. (The punctuation of a
/// sentence after it may reach further; where it reaches beyond what is
/// read, the reference is not taken.)
const READ_BYTES: usize = 1 + MAX_REFERENCE_DIGITS + 2;

/// The sign in front of the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceSign {
    /// `!`: a merge request (GitLab).
    Bang,
    /// `#`: an issue (GitLab and GitHub; on GitHub the address of an issue
    /// also leads to the pull request of that number).
    Hash,
}

/// A merge request or an issue named by its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference {
    pub sign: ReferenceSign,
    /// From 1 to 999 999 999.
    pub number: u64,
}

/// Whether this may stand before the sign of a reference.
fn opens(character: char) -> bool {
    character.is_whitespace() || matches!(character, '(' | '[' | '{' | '"' | '\'' | '`')
}

/// Whether this may stand after the digits of a reference, up to the next
/// blank.
fn closes(character: char) -> bool {
    matches!(
        character,
        '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '\'' | '`'
    )
}

/// The references a text names, in reading order: the bytes of each, from
/// its sign to its last digit, and what it is.
pub fn references(text: &str) -> Vec<(Range<usize>, Reference)> {
    let mut found = Vec::new();
    for (start, character) in text.char_indices() {
        let sign = match character {
            '!' => ReferenceSign::Bang,
            '#' => ReferenceSign::Hash,
            _ => continue,
        };
        let before = part(text, ..start).chars().next_back();
        if before.is_some_and(|before| !opens(before)) {
            continue;
        }
        let first = start + 1;
        let digits = part(text, first..)
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        if digits == 0 || digits > MAX_REFERENCE_DIGITS || text.as_bytes()[first] == b'0' {
            continue;
        }
        let end = first + digits;
        let ends_well = part(text, end..)
            .chars()
            .take_while(|character| !character.is_whitespace())
            .all(closes);
        if !ends_well {
            continue;
        }
        let Ok(number) = part(text, first..end).parse::<u64>() else {
            continue;
        };
        found.push((start..end, Reference { sign, number }));
    }
    found
}

/// A reference in the grid of a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridReference {
    /// Its first cell: the sign.
    pub start: GridPoint,
    /// Its last cell, in reading order: the last digit.
    pub end: GridPoint,
    pub reference: Reference,
    /// The text in the cells, as it is shown: `!243`.
    pub shown: String,
}

impl GridReference {
    /// Whether the cell is one of the reference's.
    pub fn contains(&self, point: GridPoint) -> bool {
        self.start <= point && point <= self.end
    }
}

/// The reference that covers a cell, if there is one. The row of the cell
/// is read with the rows of its line of text around it, as far as a
/// reference and a character on either side can reach.
pub fn reference_at(terminal: &Terminal, point: GridPoint) -> Option<GridReference> {
    let top = -(terminal.history_size() as i32);
    let bottom = terminal.screen_lines() as i32 - 1;
    let columns = terminal.columns();
    if point.line < top || point.line > bottom || point.column >= columns {
        return None;
    }

    let reach = rows_of_bytes(columns, READ_BYTES);
    let mut from = point.line;
    while from > top && point.line - from < reach && terminal.row_wraps(from - 1) {
        from -= 1;
    }
    let mut to = point.line;
    while to < bottom && to - point.line < reach && terminal.row_wraps(to) {
        to += 1;
    }

    // Where the line goes on beyond what is read, the text there is not
    // known: a sign that stands for "something was here", which neither
    // opens nor closes a reference.
    let mut text = String::new();
    // Where each character of the text begins in it, and its first and
    // last cell.
    let mut places: Vec<(usize, GridPoint, GridPoint)> = Vec::new();
    if from > top && terminal.row_wraps(from - 1) {
        text.push(REPLACEMENT);
    }
    for line in from..=to {
        for character in shown_characters(terminal, line) {
            let last_column = character.column + character.width.saturating_sub(1);
            places.push((
                text.len(),
                GridPoint::new(line, character.column),
                GridPoint::new(line, last_column),
            ));
            text.push(character.character);
        }
    }
    if to < bottom && terminal.row_wraps(to) {
        text.push(REPLACEMENT);
    }

    let found = references(&text)
        .into_iter()
        .find_map(|(range, reference)| {
            let first = places
                .binary_search_by_key(&range.start, |(offset, _, _)| *offset)
                .ok()?;
            let after = places.partition_point(|(offset, _, _)| *offset < range.end);
            let last = after.checked_sub(1)?;
            let found = GridReference {
                start: places.get(first)?.1,
                end: places.get(last)?.2,
                reference,
                shown: text.get(range)?.to_owned(),
            };
            found.contains(point).then_some(found)
        })?;

    // A reference in an address, or in text the program linked to a target
    // of its own, is none: such text is judged as a whole.
    let in_a_link = links_in_rows(terminal, found.start.line, found.end.line)
        .iter()
        .any(|link| link.start <= found.end && found.start <= link.end);
    let linked = (found.start.line..=found.end.line).any(|line| {
        let from = if line == found.start.line {
            found.start.column
        } else {
            0
        };
        let to = if line == found.end.line {
            found.end.column
        } else {
            columns.saturating_sub(1)
        };
        terminal
            .row_hyperlinks(line)
            .iter()
            .any(|span| span.first <= to && from <= span.last)
    });
    (!in_a_link && !linked).then_some(found)
}
