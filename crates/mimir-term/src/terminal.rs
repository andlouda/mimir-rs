//! Terminal state: grid, scrollback and the text extraction behind copying.

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;

use crate::selection::GridPoint;

struct Size {
    columns: usize,
    screen_lines: usize,
}

impl Size {
    /// The grid of alacritty_terminal 0.26.0 breaks at one column: a wide
    /// character panics, and a resize with wide characters in the grid
    /// allocates memory without end (tests/tiny_grid.rs).
    const MIN_COLUMNS: usize = 2;
    const MIN_SCREEN_LINES: usize = 1;

    fn at_least_minimum(columns: usize, screen_lines: usize) -> Self {
        Self {
            columns: columns.max(Self::MIN_COLUMNS),
            screen_lines: screen_lines.max(Self::MIN_SCREEN_LINES),
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// One terminal: parser, visible grid and scrollback.
pub struct Terminal {
    term: Term<VoidListener>,
    parser: Processor,
    /// Start of a multi-byte character whose remaining bytes are still to come.
    partial: Vec<u8>,
}

impl Terminal {
    /// Creates an empty terminal with room for `scrollback` rows of history.
    /// The grid is at least two columns wide and one row high.
    pub fn new(columns: usize, screen_lines: usize, scrollback: usize) -> Self {
        let config = Config {
            scrolling_history: scrollback,
            ..Config::default()
        };
        let size = Size::at_least_minimum(columns, screen_lines);
        Self {
            term: Term::new(config, &size, VoidListener),
            parser: Processor::new(),
            partial: Vec::new(),
        }
    }

    /// Feeds program output (bytes read from the PTY) into the grid. A chunk
    /// may end anywhere, also inside a multi-byte character.
    pub fn feed(&mut self, bytes: &[u8]) {
        // The parser (vte 0.15.0) can drop a character when a chunk ends
        // inside a multi-byte character (tests/split_feed.rs). An incomplete
        // character therefore waits here until its remaining bytes arrive.
        if self.partial.is_empty() {
            let complete = len_without_partial_character(bytes);
            self.parser.advance(&mut self.term, &bytes[..complete]);
            self.partial.extend_from_slice(&bytes[complete..]);
        } else {
            let mut joined = std::mem::take(&mut self.partial);
            joined.extend_from_slice(bytes);
            let complete = len_without_partial_character(&joined);
            self.parser.advance(&mut self.term, &joined[..complete]);
            self.partial.extend_from_slice(&joined[complete..]);
        }
    }

    /// Whether the program began a synchronized update (`CSI ? 2026 h`) and
    /// has not ended it yet. Until it ends the parser holds the output back,
    /// so the grid still shows the frame before the update.
    pub fn sync_update_pending(&self) -> bool {
        self.parser.sync_timeout().sync_timeout().is_some()
    }

    /// Changes the grid size; soft-wrapped lines reflow. The grid stays at
    /// least two columns wide and one row high.
    pub fn resize(&mut self, columns: usize, screen_lines: usize) {
        self.term
            .resize(Size::at_least_minimum(columns, screen_lines));
    }

    pub fn columns(&self) -> usize {
        self.term.columns()
    }

    pub fn screen_lines(&self) -> usize {
        self.term.screen_lines()
    }

    /// Number of rows above the screen.
    pub fn history_size(&self) -> usize {
        self.term.history_size()
    }

    /// How many rows the view is scrolled back; 0 shows the live screen.
    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Scrolls the view; positive `rows` go back into the scrollback.
    pub fn scroll_display(&mut self, rows: i32) {
        self.term.scroll_display(Scroll::Delta(rows));
    }

    pub fn cursor(&self) -> GridPoint {
        let point = self.term.grid().cursor.point;
        GridPoint::new(point.line.0, point.column.0)
    }

    /// Grid position of a cell of the view, taking the scroll offset into account.
    pub fn viewport_to_grid(&self, row: usize, column: usize) -> GridPoint {
        GridPoint::new(row as i32 - self.display_offset() as i32, column)
    }

    /// Whether the row continues on the next row only because of the pane width.
    pub fn row_wraps(&self, line: i32) -> bool {
        let last = self.term.last_column();
        self.term.grid()[Line(line)][last]
            .flags
            .contains(Flags::WRAPLINE)
    }

    /// Text of a single grid row, without trailing blanks.
    pub fn row_text(&self, line: i32) -> String {
        let end = self.columns() - 1;
        self.text_between(GridPoint::new(line, 0), GridPoint::new(line, end))
    }

    /// Everything from the oldest scrollback row to the last row with content.
    pub fn all_text(&self) -> String {
        let start = GridPoint::new(-(self.history_size() as i32), 0);
        let end = GridPoint::new(self.screen_lines() as i32 - 1, self.columns() - 1);
        let text = self.text_between(start, end);
        text.trim_end_matches('\n').to_owned()
    }

    /// Text between two cells (both inclusive, any order) as it is copied:
    ///
    /// - a row that wraps only because of the pane width continues without a
    ///   line break,
    /// - spaces at the end of every line are removed,
    /// - line breaks written by the program are kept.
    pub fn text_between(&self, a: GridPoint, b: GridPoint) -> String {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let raw = self
            .term
            .bounds_to_string(self.clamp(start), self.clamp(end));

        let mut text = String::with_capacity(raw.len());
        for (index, line) in raw.split('\n').enumerate() {
            if index > 0 {
                text.push('\n');
            }
            text.push_str(line.trim_end_matches(' '));
        }
        text
    }

    fn clamp(&self, point: GridPoint) -> Point {
        let top = self.term.topmost_line().0;
        let bottom = self.term.bottommost_line().0;
        Point::new(
            Line(point.line.clamp(top, bottom)),
            Column(point.column.min(self.columns() - 1)),
        )
    }
}

/// Length of `bytes` without an incomplete UTF-8 character at the end.
fn len_without_partial_character(bytes: &[u8]) -> usize {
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
mod tests {
    use super::len_without_partial_character;

    #[test]
    fn an_incomplete_character_at_the_end_is_left_out() {
        assert_eq!(len_without_partial_character("aä✓".as_bytes()), 6);
        assert_eq!(len_without_partial_character(b"a\xc3"), 1);
        assert_eq!(len_without_partial_character(b"a\xe2\x9c"), 1);
        assert_eq!(len_without_partial_character(b"\xf0\x9f\x8e"), 0);
        // Continuation bytes without a start are not held back.
        assert_eq!(len_without_partial_character(b"\x9c\x93"), 2);
        assert_eq!(len_without_partial_character(b""), 0);
    }
}
