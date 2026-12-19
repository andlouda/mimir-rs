//! Search in the scrollback and on the screen.

use std::collections::VecDeque;

use crate::selection::GridPoint;
use crate::terminal::Terminal;

/// The most matches a search returns.
pub const MAX_SEARCH_MATCHES: usize = 10_000;

/// A place where the text was found: its first and its last cell, in
/// reading order. A wide character counts with both of its cells, so the
/// cells from `start` to `end` are what to highlight or to select.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    pub start: GridPoint,
    pub end: GridPoint,
}

/// A character of a grid row and the cells it takes (`Terminal::row_chars`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowChar {
    /// The first cell of the character.
    pub column: usize,
    /// How many cells it takes: two for a wide character, otherwise one.
    pub width: usize,
    pub character: char,
}

/// All places where `query` occurs, from the oldest scrollback row to the
/// last screen row of the grid that is shown.
///
/// The text is searched as it is copied: rows that wrap only because of the
/// pane width are one line, so a match can run across them, but never
/// across a line break the program wrote; blanks after the last character
/// of a line are not text. A tab is the blanks it is shown as.
///
/// Without `case_sensitive` letters are compared in lower case, also
/// outside ASCII. Characters are compared one by one and nothing is
/// normalised: a letter with a combining mark and the same letter in one
/// piece are different texts.
///
/// Places that overlap are reported once, from the left. An empty query
/// finds nothing. Of more than `MAX_SEARCH_MATCHES` places the newest are
/// returned, those nearest to the live screen.
pub fn search(terminal: &Terminal, query: &str, case_sensitive: bool) -> Vec<SearchMatch> {
    let top = -(terminal.history_size() as i32);
    let bottom = terminal.screen_lines() as i32 - 1;
    search_between(terminal, query, case_sensitive, top, bottom)
}

/// The same search over the rows from `first` to `last` only, for whoever
/// needs the places in what is shown and not in all of the scrollback. Rows
/// that belong to one line of text are searched together: the range grows
/// to the start and the end of the lines it cuts, by at most
/// `ROWS_OF_A_LINE` rows each way.
pub fn search_rows(
    terminal: &Terminal,
    query: &str,
    case_sensitive: bool,
    first: i32,
    last: i32,
) -> Vec<SearchMatch> {
    let top = -(terminal.history_size() as i32);
    let bottom = terminal.screen_lines() as i32 - 1;
    let (mut first, mut last) = (first.max(top), last.min(bottom));
    if first > last {
        return Vec::new();
    }
    for _ in 0..ROWS_OF_A_LINE {
        if first > top && terminal.row_wraps(first - 1) {
            first -= 1;
        } else {
            break;
        }
    }
    for _ in 0..ROWS_OF_A_LINE {
        if last < bottom && terminal.row_wraps(last) {
            last += 1;
        } else {
            break;
        }
    }
    search_between(terminal, query, case_sensitive, first, last)
}

/// How far `search_rows` follows a line of text beyond the rows it was
/// given.
const ROWS_OF_A_LINE: usize = 64;

/// The search over the rows from `top` to `bottom`, which have to be rows
/// of the grid.
fn search_between(
    terminal: &Terminal,
    query: &str,
    case_sensitive: bool,
    top: i32,
    bottom: i32,
) -> Vec<SearchMatch> {
    let query: Vec<char> = query
        .chars()
        .map(|character| compared(character, case_sensitive))
        .collect();
    if query.is_empty() {
        return Vec::new();
    }

    let mut finder = Finder::new(query);
    for line in top..=bottom {
        let mut characters = terminal.row_chars(line);
        let wraps = line < bottom && terminal.row_wraps(line);
        if !wraps {
            // The line ends in this row: the blanks behind its last
            // character are not text. In a row that wraps they are.
            let text = characters
                .iter()
                .rposition(|character| character.character != ' ')
                .map_or(0, |last| last + 1);
            characters.truncate(text);
        }
        for character in characters {
            let first = GridPoint::new(line, character.column);
            let last_column = character.column + character.width.saturating_sub(1);
            let last = GridPoint::new(line, last_column);
            let character = compared(character.character, case_sensitive);
            finder.read(character, first, last);
        }
        if !wraps {
            finder.end_line();
        }
    }
    finder.found.into()
}

/// A character as the search compares it. The few letters whose lower case
/// is more than one character count as the first of them, so that one cell
/// stays one character.
fn compared(character: char, case_sensitive: bool) -> char {
    if case_sensitive {
        character
    } else {
        character.to_lowercase().next().unwrap_or(character)
    }
}

/// Finds a text in a stream of characters, with the method of Knuth, Morris
/// and Pratt: every character is read once and never again. A line can be
/// as long as the whole scrollback without the search slowing down, and no
/// more of it is kept than the query is long.
struct Finder {
    query: Vec<char>,
    /// For every length of a matched start of the query: the length of the
    /// longest shorter start of the query that this start also ends with.
    /// There the comparison goes on when the next character does not fit.
    fallback: Vec<usize>,
    /// How many characters of the query the text read so far ends with.
    matched: usize,
    /// The first cells of the characters read last, as many as the query
    /// is long: the oldest is where a match began that ends now.
    starts: VecDeque<GridPoint>,
    /// The matches so far, the oldest in front.
    found: VecDeque<SearchMatch>,
}

impl Finder {
    /// `query` must not be empty.
    fn new(query: Vec<char>) -> Self {
        let mut fallback: Vec<usize> = Vec::with_capacity(query.len());
        let mut matched = 0;
        for (index, &character) in query.iter().enumerate() {
            if index > 0 {
                while matched > 0 && character != query[matched] {
                    matched = fallback[matched - 1];
                }
                if character == query[matched] {
                    matched += 1;
                }
            }
            fallback.push(matched);
        }
        Self {
            starts: VecDeque::with_capacity(query.len()),
            query,
            fallback,
            matched: 0,
            found: VecDeque::new(),
        }
    }

    /// Reads the next character of a line; `first` and `last` are the cells
    /// it takes.
    fn read(&mut self, character: char, first: GridPoint, last: GridPoint) {
        if self.starts.len() == self.query.len() {
            self.starts.pop_front();
        }
        self.starts.push_back(first);

        while self.matched > 0 && character != self.query[self.matched] {
            self.matched = self.fallback[self.matched - 1];
        }
        if character == self.query[self.matched] {
            self.matched += 1;
        }
        if self.matched < self.query.len() {
            return;
        }

        // Matches do not overlap: the next one begins after this one.
        self.matched = 0;
        if let Some(&start) = self.starts.front() {
            if self.found.len() == MAX_SEARCH_MATCHES {
                self.found.pop_front();
            }
            self.found.push_back(SearchMatch { start, end: last });
        }
    }

    /// Ends the line: no match runs on into the next one.
    fn end_line(&mut self) {
        self.matched = 0;
        self.starts.clear();
    }
}
