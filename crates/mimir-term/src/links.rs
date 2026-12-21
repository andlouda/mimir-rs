//! Addresses on the web: what one is, and where they are in what a
//! terminal shows (docs/SPEC.md, section "Terminal und Copy/Paste": "URLs
//! werden auch über Zeilenumbrüche hinweg erkannt").
//!
//! # The rule
//!
//! What an address on the web is, is said once for the whole program, here:
//! [`web_addresses`] finds the addresses a text writes out, and
//! [`is_web_link`] says which of them may be handed to the system. The
//! agent panel and the panes judge by these two and by nothing else. They
//! take plain text and know nothing of a grid.
//!
//! # In the grid
//!
//! A coding agent prints an address, the terminal breaks it over two or
//! three rows, and the user wants to open it without selecting it by hand.
//! [`links_in_rows`] and [`link_at`] find the addresses in rows of a
//! [`Terminal`], each with the cells it covers and its text:
//!
//! - **Rows the terminal wrapped are one line**, so an address broken over
//!   rows is one address. A row the program ended ends an address. Wide
//!   characters, and the cell that stays empty before one that moved to the
//!   next row, are read as the search reads them (`Terminal::row_chars`).
//! - **What is shown is what is found.** The address is the text in the
//!   cells, as the user sees it. A character the program conceals, or
//!   writes in the colour of its background, is a blank here and ends an
//!   address, so that no part of an address can hide ([`links_in_rows`]
//!   says where that ends).
//! - **Looking for addresses costs what the rows asked for cost.** It is
//!   given a range of rows and reads these and, where a line of text goes on
//!   above or below them, as many rows more as an address can cover. A run
//!   of characters longer than [`MAX_ADDRESS_BYTES`] holds no address.
//!
//! # Links with a target of their own (OSC 8)
//!
//! A program can link words to an address that does not stand there:
//! Claude Code shows "MR !222" and means the page of the merge request. The
//! grid keeps that target in every cell, also in the scrollback, and the
//! same functions report such text as a [`Link`] whose `address` is the
//! target and whose `shown` holds the words:
//!
//! - **The target is what opens**, and only if it passes [`is_web_link`]
//!   unchanged. Otherwise the text is no link at all, not even where its
//!   words write out an address.
//! - **The target goes first.** No address written in the words, or
//!   running into them, is found as an address of its own.
//! - **Cells next to each other with the same target are one link,** also
//!   across rows the terminal wrapped. Other text between them, or another
//!   target, makes two.
//! - **The cost stays as bounded as for written addresses.** Linked text is
//!   read in the same rows; text that goes on beyond them is longer than
//!   an address may be and is no link.

use std::ops::Range;

use crate::palette::{default_color, Rgb, BACKGROUND};
use crate::search::RowChar;
use crate::selection::GridPoint;
use crate::terminal::{HyperlinkSpan, Run, Terminal};

/// The most bytes an address may have. A longer one could not be read by
/// the user before it is opened, and a longer run of characters in a grid
/// is not searched for one.
pub const MAX_ADDRESS_BYTES: usize = 2048;

/// The sign for "something was here": what stands in the place of a
/// character that must not be shown as it is, and what a terminal shows for
/// bytes that are no text. It is never part of an address.
pub const REPLACEMENT: char = '\u{fffd}';

/// How far the colour of a character has to be from the colour behind it,
/// in red, green or blue, to count as shown. Below that the two can hardly
/// be told apart: the darkest of the sixteen colours on the black of a
/// pane, for one. The measure is coarse on purpose. It only has to tell
/// text that is meant to be read from text that is meant not to be seen.
const LEAST_CONTRAST: u8 = 0x30;

/// Whether a character does not show or changes the direction or the lines
/// of the text around it: control characters, characters without width,
/// marks and overrides of the writing direction, and the invisible tags.
/// No address holds one, and the agent panel puts [`REPLACEMENT`] in the
/// place of each. (The page "AI" of the interface judges the names of
/// clients by the same list.)
pub fn hides(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{ad}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

/// Whether an address may be handed to the system as a link. Only
/// addresses on the web may, and only in their plainest form; everything
/// else is shown as the text it is. In doubt the answer is no:
///
/// - it starts with exactly `http://` or `https://`, in lower case and
///   without anything before it,
/// - it names a host in ASCII, without a user or password before it,
/// - it has no blank, no backslash, and no character that does not show or
///   that changes the direction of writing,
/// - it is no longer than [`MAX_ADDRESS_BYTES`] bytes.
///
/// A host in another script has to be written in its ASCII form, so that
/// letters that only look alike cannot stand in for each other.
pub fn is_web_link(url: &str) -> bool {
    if url.len() > MAX_ADDRESS_BYTES {
        return false;
    }
    let rest = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(rest), _) | (None, Some(rest)) => rest,
        (None, None) => return false,
    };
    let forbidden = |character: char| {
        character.is_whitespace()
            || character == '\\'
            || character == REPLACEMENT
            || hides(character)
    };
    if url.chars().any(forbidden) {
        return false;
    }
    let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    host.chars()
        .any(|character| character.is_ascii_alphanumeric())
        && host.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | ':' | '[' | ']')
        })
}

/// Whether no address runs across this character: a blank, a line break
/// or another control character, the sign for a character that was
/// replaced, and what a text puts around an address to set it off.
fn ends_address(character: char) -> bool {
    character.is_whitespace()
        || character.is_control()
        || character == REPLACEMENT
        || matches!(character, '<' | '>' | '"' | '`')
}

/// The addresses on the web that a text writes out, like
/// `https://example.org/a`, without the punctuation of the sentence around
/// them. Whether one of them may be a link is [`is_web_link`]'s to say.
pub fn web_addresses(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(offset) = text[from..].find("http") {
        let start = from + offset;
        let rest = &text[start..];
        let scheme = if rest.starts_with("https://") {
            "https://".len()
        } else if rest.starts_with("http://") {
            "http://".len()
        } else {
            from = start + "http".len();
            continue;
        };
        // Not in the middle of a word, as in "xhttp://".
        let in_a_word = text[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        let length = rest.find(ends_address).unwrap_or(rest.len());
        let address = without_trailing_punctuation(&rest[..length]);
        if !in_a_word && address.len() > scheme {
            found.push(start..start + address.len());
        }
        from = start + address.len().max(scheme);
    }
    found
}

/// An address without what the sentence put behind it: a full stop, a
/// comma, a bracket that was opened before the address began.
fn without_trailing_punctuation(mut address: &str) -> &str {
    loop {
        let Some(last) = address.chars().next_back() else {
            return address;
        };
        let opening = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' => None,
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => return address,
        };
        // A closing bracket belongs to the address if it closes one in it.
        if let Some(opening) = opening {
            let opened = address.matches(opening).count();
            let closed = address.matches(last).count();
            if closed <= opened {
                return address;
            }
        }
        address = &address[..address.len() - last.len_utf8()];
    }
}

/// An address on the web in the grid of a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Its first cell.
    pub start: GridPoint,
    /// Its last cell, in reading order. A wide character counts with both
    /// of its cells, so the cells from `start` to `end` are what to
    /// underline.
    pub end: GridPoint,
    /// The address that opens. It has passed [`is_web_link`]. For an
    /// address written out it is the characters in those cells, the rows
    /// joined without a line break; for text the program linked to a
    /// target (OSC 8) it is that target.
    pub address: String,
    /// The words the program showed for a target of its own (OSC 8): the
    /// text in the cells, as it is copied. `None` for an address that is
    /// written out, where the words are the address.
    pub shown: Option<String>,
}

impl Link {
    /// Whether the cell is one of the address's.
    pub fn contains(&self, point: GridPoint) -> bool {
        self.start <= point && point <= self.end
    }

    /// The cells of the address in one grid row that is `columns` wide: the
    /// columns from and to, the end not included. `None` for a row the
    /// address does not reach.
    pub fn columns_in(&self, line: i32, columns: usize) -> Option<(usize, usize)> {
        if line < self.start.line || line > self.end.line {
            return None;
        }
        let from = if line == self.start.line {
            self.start.column
        } else {
            0
        };
        let to = if line == self.end.line {
            self.end.column + 1
        } else {
            columns
        };
        Some((from, to))
    }
}

/// The addresses on the web that reach into the grid rows from `first` to
/// `last`, in reading order. Negative lines are in the scrollback; rows
/// that are not there are not looked at.
///
/// Rows that belong to one line of text are read together, so an address is
/// found whole whichever of its rows is asked for. For that the range grows
/// along the lines it cuts, but by no more rows each way than a run of
/// [`MAX_ADDRESS_BYTES`] characters can cover.
///
/// An address is looked for in each run of characters by itself: what
/// stands between two blanks, or between other characters that no address
/// runs across. A run of more than [`MAX_ADDRESS_BYTES`] bytes holds no
/// address, whatever stands in it. That keeps the cost within the rows
/// asked for, and it makes the answer the same whichever rows of a long
/// line are asked for.
///
/// The address is what is shown. The cell of a character that the program
/// conceals, and of one whose colour can hardly be told from the colour
/// behind it, is read as a blank. That holds for what the grid knows: text
/// that is dim but can be told from its background, or a glyph the font
/// does not have, is text like any other.
pub fn links_in_rows(terminal: &Terminal, first: i32, last: i32) -> Vec<Link> {
    let top = -(terminal.history_size() as i32);
    let bottom = terminal.screen_lines() as i32 - 1;
    let (first, last) = (first.max(top), last.min(bottom));
    if first > last {
        return Vec::new();
    }

    let reach = rows_of_a_run(terminal.columns());
    let mut from = first;
    while from > top && first - from < reach && terminal.row_wraps(from - 1) {
        from -= 1;
    }
    let mut to = last;
    while to < bottom && to - last < reach && terminal.row_wraps(to) {
        to += 1;
    }
    // Where the line still goes on beyond what is read, a run that touches
    // that edge is not whole. It is too long for an address in any case:
    // it reaches from there into the rows asked for.
    let cut_above = from > top && terminal.row_wraps(from - 1);
    let cut_below = to < bottom && terminal.row_wraps(to);

    let mut reading = Reading::default();
    for line in from..=to {
        for character in shown_characters(terminal, line) {
            let last_column = character.column + character.width.saturating_sub(1);
            reading.places.push(Place {
                offset: reading.text.len(),
                first: GridPoint::new(line, character.column),
                last: GridPoint::new(line, last_column),
            });
            reading.text.push(character.character);
        }
        let goes_on = if line < to {
            terminal.row_wraps(line)
        } else {
            cut_below
        };
        if !goes_on {
            reading.text.push('\n');
        }
    }

    // Text the program linked to a target is judged by the target alone:
    // an address in its words, or one that runs into it, is not one here.
    let linked = linked_text(terminal, from, to, cut_above, cut_below);
    let mut links = reading.links(cut_above, cut_below);
    links.retain(|link| !linked.iter().any(|text| text.overlaps(link)));
    links.extend(linked.iter().filter_map(|text| text.link(terminal)));
    links.sort_by_key(|link| link.start);
    links.retain(|link| link.start.line <= last && link.end.line >= first);
    links
}

/// Cells the program linked to one target (OSC 8), joined over the rows the
/// terminal wrapped.
struct LinkedText {
    start: GridPoint,
    end: GridPoint,
    /// `None` for a target too long to be an address (`HyperlinkSpan`).
    target: Option<String>,
    /// False where the text may go on beyond the rows that were read: then
    /// it is longer than an address may be, and no link.
    whole: bool,
}

impl LinkedText {
    /// Whether an address written in the cells shares a cell with it.
    fn overlaps(&self, link: &Link) -> bool {
        link.start <= self.end && self.start <= link.end
    }

    /// The link it is: only if it is whole and its target is an address.
    fn link(&self, terminal: &Terminal) -> Option<Link> {
        let target = self.target.as_deref().filter(|_| self.whole)?;
        if !is_web_link(target) {
            return None;
        }
        Some(Link {
            start: self.start,
            end: self.end,
            address: target.to_owned(),
            shown: Some(terminal.text_between(self.start, self.end)),
        })
    }
}

/// The text linked to a target in the grid rows from `from` to `to`, in
/// reading order. `cut_above` and `cut_below` say that the line of text
/// goes on above or below these rows; linked text that goes on there too is
/// marked as not whole.
fn linked_text(
    terminal: &Terminal,
    from: i32,
    to: i32,
    cut_above: bool,
    cut_below: bool,
) -> Vec<LinkedText> {
    let last_column = terminal.columns().saturating_sub(1);
    let mut found: Vec<LinkedText> = Vec::new();
    for line in from..=to {
        for span in terminal.row_hyperlinks(line) {
            let HyperlinkSpan {
                first,
                last,
                target,
            } = span;
            // It goes on from the end of the row before, which the terminal
            // wrapped, with the same target.
            if let Some(before) = found.last_mut() {
                if first == 0
                    && line > from
                    && before.end == GridPoint::new(line - 1, last_column)
                    && before.target == target
                    && terminal.row_wraps(line - 1)
                {
                    before.end = GridPoint::new(line, last);
                    continue;
                }
            }
            found.push(LinkedText {
                start: GridPoint::new(line, first),
                end: GridPoint::new(line, last),
                target,
                whole: true,
            });
        }
    }
    if cut_above {
        let before = terminal.row_hyperlinks(from - 1);
        if let Some(text) = found.first_mut() {
            let goes_on = text.start == GridPoint::new(from, 0)
                && before
                    .last()
                    .is_some_and(|span| span.last == last_column && span.target == text.target);
            if goes_on {
                text.whole = false;
            }
        }
    }
    if cut_below {
        let after = terminal.row_hyperlinks(to + 1);
        if let Some(text) = found.last_mut() {
            let goes_on = text.end == GridPoint::new(to, last_column)
                && after
                    .first()
                    .is_some_and(|span| span.first == 0 && span.target == text.target);
            if goes_on {
                text.whole = false;
            }
        }
    }
    found
}

/// The address on the web that covers a cell, if there is one: the target
/// the program linked the cell to (OSC 8), or an address written there. The
/// row of the cell is read, with the rows of its line of text around it as
/// [`links_in_rows`] reads them.
pub fn link_at(terminal: &Terminal, point: GridPoint) -> Option<Link> {
    links_in_rows(terminal, point.line, point.line)
        .into_iter()
        .find(|link| link.contains(point))
}

/// More rows than a run of characters covers at most, if it is short enough
/// to hold an address. A cell holds at least one byte of the run it is part
/// of, except the last cell of a row, which stays empty where a wide
/// character did not fit. So the rows a run fills are at most as many as
/// the limit allows, and it begins and ends in one more each.
fn rows_of_a_run(columns: usize) -> i32 {
    rows_of_bytes(columns, MAX_ADDRESS_BYTES)
}

/// More rows than `bytes` characters of one line cover at most in a grid
/// `columns` wide, by the reckoning of [`rows_of_a_run`].
pub(crate) fn rows_of_bytes(columns: usize, bytes: usize) -> i32 {
    let bytes_of_a_row = columns.saturating_sub(1).max(1);
    (bytes / bytes_of_a_row + 2) as i32
}

/// The characters of a grid row as they are shown: `Terminal::row_chars`,
/// with a blank in every cell whose character does not show. Those are the
/// cells the program conceals, which `Terminal::row_runs` paints as blanks,
/// and the cells whose character has the colour of what is behind it.
pub(crate) fn shown_characters(terminal: &Terminal, line: i32) -> Vec<RowChar> {
    let mut characters = terminal.row_chars(line);
    // What is behind a cell without a background of its own: the ground of
    // a pane, or the colour the program set in its place. Which of the two
    // is painted is the pane's business, so text has to show on both.
    let grounds = [default_color(BACKGROUND), terminal.color(BACKGROUND)];
    // The columns in which something is painted that can be seen.
    let mut shown = vec![false; terminal.columns()];
    for run in terminal.row_runs(line) {
        if !grounds.iter().all(|ground| stands_out(&run, *ground)) {
            continue;
        }
        if run.text.len() == run.width {
            // Characters of one cell each (`Terminal::row_runs`).
            let painted = run.text.bytes().enumerate();
            for (offset, _) in painted.filter(|(_, byte)| *byte != b' ') {
                if let Some(cell) = shown.get_mut(run.column + offset) {
                    *cell = true;
                }
            }
        } else if !run.text.starts_with(' ') {
            // One character, with its marks, that has the run to itself.
            if let Some(cell) = shown.get_mut(run.column) {
                *cell = true;
            }
        }
    }
    for character in &mut characters {
        let is_shown = shown.get(character.column).copied().unwrap_or(false);
        if !is_shown {
            character.character = ' ';
        }
    }
    characters
}

/// Whether the text of a run can be told from what is behind it; `ground`
/// is what is behind a cell that has no background of its own.
fn stands_out(run: &Run, ground: Rgb) -> bool {
    let behind = run.background.unwrap_or(ground);
    let apart = |text: u8, behind: u8| text.abs_diff(behind) >= LEAST_CONTRAST;
    apart(run.foreground.r, behind.r)
        || apart(run.foreground.g, behind.g)
        || apart(run.foreground.b, behind.b)
}

/// Where a character of a [`Reading`] stands.
struct Place {
    /// Where the character begins in the text.
    offset: usize,
    /// The first and the last cell it takes.
    first: GridPoint,
    last: GridPoint,
}

/// Some rows of a grid as text: the rows of one line joined, a line break
/// after every line that ends.
#[derive(Default)]
struct Reading {
    text: String,
    /// The cells of every character of the text that stands in a cell, in
    /// the order of the text. The line breaks stand in none.
    places: Vec<Place>,
}

impl Reading {
    /// The addresses in the text. `cut_above` and `cut_below` say that the
    /// text begins or ends in the middle of a line.
    fn links(&self, cut_above: bool, cut_below: bool) -> Vec<Link> {
        let text = self.text.as_str();
        let mut links = Vec::new();
        let mut start = 0;
        while start < text.len() {
            let rest = &text[start..];
            let length = rest.find(ends_address).unwrap_or(rest.len());
            if length == 0 {
                // A character that no address runs across.
                start += rest.chars().next().map_or(1, char::len_utf8);
                continue;
            }
            let (run, end) = (&rest[..length], start + length);
            // A run at an edge where the line goes on is only a part of
            // one, and longer than an address may be.
            let cut = (cut_above && start == 0) || (cut_below && end == text.len());
            if !cut && length <= MAX_ADDRESS_BYTES {
                for range in web_addresses(run) {
                    if is_web_link(&run[range.clone()]) {
                        links.extend(self.link(start + range.start, start + range.end));
                    }
                }
            }
            start = end;
        }
        links
    }

    /// The address that is the text from `start` to `end`, with its cells.
    fn link(&self, start: usize, end: usize) -> Option<Link> {
        let first = self
            .places
            .binary_search_by_key(&start, |place| place.offset)
            .ok()?;
        // The last character that begins before the end of the address.
        let after = self.places.partition_point(|place| place.offset < end);
        let last = after.checked_sub(1)?;
        Some(Link {
            start: self.places.get(first)?.first,
            end: self.places.get(last)?.last,
            address: self.text.get(start..end)?.to_owned(),
            shown: None,
        })
    }
}
