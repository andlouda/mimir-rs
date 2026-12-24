//! What the rows of the grid hold: the runs a pane paints, the text that is
//! copied, the characters the search and the links read, and the cells a
//! program linked to a target.

use std::collections::HashSet;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::vte::ansi::{Color, NamedColor};

use super::{HyperlinkSpan, Run, Terminal, TAB_WIDTH};
use crate::limits::MAX_MARKS;
use crate::links::MAX_ADDRESS_BYTES;
use crate::palette::{Rgb, BACKGROUND};
use crate::search::RowChar;
use crate::selection::GridPoint;

impl Terminal {
    /// What to paint for a grid row, from left to right.
    ///
    /// A run holds cells with the same style. A wide character, a character
    /// with combining marks and any character outside ASCII is a run of its
    /// own: the font may take such a glyph from elsewhere or join it with
    /// its neighbours, and alone it cannot shift the cells after it. Blank
    /// cells without background or line at the ends of a run are left out.
    pub fn row_runs(&self, line: i32) -> Vec<Run> {
        let top = self.term.topmost_line().0;
        let bottom = self.term.bottommost_line().0;
        let row = &self.term.grid()[Line(line.clamp(top, bottom))];
        let mut runs: Vec<Run> = Vec::new();
        let mut open: Option<Run> = None;
        for column in 0..self.columns() {
            let cell = &row[Column(column)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let hidden = cell.flags.contains(Flags::HIDDEN);
            // A tab is kept as such in its first cell.
            let character = if hidden || cell.c == '\t' {
                ' '
            } else {
                cell.c
            };
            let marks = if hidden { &[][..] } else { marks_of(cell) };
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let mut run = self.styled_run(cell, column);
            run.text.push(character);
            run.text.extend(marks);
            run.width = if wide { 2 } else { 1 };

            let alone = wide || !marks.is_empty() || !character.is_ascii();
            match &mut open {
                Some(before)
                    if !alone
                        && before.column + before.width == column
                        && same_style(before, &run) =>
                {
                    before.text.push(character);
                    before.width += 1;
                }
                _ => {
                    runs.extend(open.take().and_then(without_blank_edges));
                    if alone {
                        runs.push(run);
                    } else {
                        open = Some(run);
                    }
                }
            }
        }
        runs.extend(open.and_then(without_blank_edges));
        runs
    }

    /// An empty run with the style of `cell`.
    fn styled_run(&self, cell: &Cell, column: usize) -> Run {
        let flags = cell.flags;
        let mut foreground = self.resolve(cell.fg, flags.contains(Flags::DIM));
        let mut background = match cell.bg {
            Color::Named(NamedColor::Background) => None,
            color => Some(self.resolve(color, false)),
        };
        if flags.contains(Flags::INVERSE) {
            let text = background.unwrap_or_else(|| self.color(BACKGROUND));
            background = Some(foreground);
            foreground = text;
        }
        Run {
            column,
            width: 0,
            text: String::new(),
            foreground,
            background,
            bold: flags.contains(Flags::BOLD),
            italic: flags.contains(Flags::ITALIC),
            underline: flags.intersects(Flags::ALL_UNDERLINES),
            strikethrough: flags.contains(Flags::STRIKEOUT),
        }
    }

    fn resolve(&self, color: Color, dim: bool) -> Rgb {
        match color {
            Color::Named(name) if dim => self.color(name.to_dim() as usize),
            Color::Named(name) => self.color(name as usize),
            Color::Indexed(index) if dim => self.color(index.into()).dimmed(),
            Color::Indexed(index) => self.color(index.into()),
            Color::Spec(color) => {
                let color = Rgb {
                    r: color.r,
                    g: color.g,
                    b: color.b,
                };
                if dim {
                    color.dimmed()
                } else {
                    color
                }
            }
        }
    }

    /// Text between two cells (both inclusive, any order) as it is copied:
    ///
    /// - a row that wraps only because of the pane width continues without a
    ///   line break,
    /// - spaces at the end of every line are removed,
    /// - line breaks written by the program are kept,
    /// - a wide character counts if either of its cells is in the range,
    /// - the cell that pads a row before a wide character on the next row
    ///   holds nothing,
    /// - a tab is one character again, not the blanks it moved over.
    ///
    /// The grid library has a function for this (`Term::bounds_to_string`),
    /// but in version 0.26.0 it reads the row above instead of the row below
    /// when the range ends in such a padding cell, and stops the program
    /// when that is the first row (tests/copy_rules.rs).
    pub fn text_between(&self, a: GridPoint, b: GridPoint) -> String {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let (start, end) = (self.clamp(start), self.clamp(end));
        let grid = self.term.grid();
        let last_column = self.columns() - 1;
        let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
        let push = |text: &mut String, cell: &Cell| {
            text.push(cell.c);
            text.extend(marks_of(cell));
        };

        let mut text = String::new();
        for line in start.line.0..=end.line.0 {
            let row = &grid[Line(line)];
            let is_last = line == end.line.0;
            let mut from = if line == start.line.0 {
                start.column.0
            } else {
                0
            };
            let to = if is_last { end.column.0 } else { last_column };
            // The second cell of a wide character stands for the character.
            if from > 0 && row[Column(from)].flags.contains(Flags::WIDE_CHAR_SPACER) {
                from -= 1;
            }

            let line_start = text.len();
            let mut after_tab = false;
            for column in from..=to {
                let cell = &row[Column(column)];
                // The blanks up to the next tab stop are the tab itself.
                if after_tab && column % TAB_WIDTH != 0 && cell.c == ' ' {
                    continue;
                }
                after_tab = cell.c == '\t';
                if !cell.flags.intersects(spacer) {
                    push(&mut text, cell);
                }
            }

            let wraps = row[Column(last_column)].flags.contains(Flags::WRAPLINE);
            if !is_last && !wraps {
                let kept = text[line_start..].trim_end_matches(' ').len();
                text.truncate(line_start + kept);
                text.push('\n');
            }
        }
        let kept = text.trim_end_matches(' ').len();
        text.truncate(kept);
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

    /// The characters of a grid row from left to right, each with the cells
    /// it takes. The search finds the cells of a place in the text with it.
    ///
    /// Every cell is listed, blank ones too, with these exceptions: a wide
    /// character takes two cells and is listed once, and the cell that only
    /// fills the row before a wide character on the next row holds nothing.
    /// A tab is the blank it is shown as. A combining mark follows its
    /// letter and has the same cells. A line outside the grid has no
    /// characters.
    pub fn row_chars(&self, line: i32) -> Vec<RowChar> {
        let top = self.term.topmost_line().0;
        let bottom = self.term.bottommost_line().0;
        if !(top..=bottom).contains(&line) {
            return Vec::new();
        }
        let columns = self.columns();
        let row = &self.term.grid()[Line(line)];
        let mut characters = Vec::with_capacity(columns);
        for column in 0..columns {
            let cell = &row[Column(column)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            // A program can shift a wide character into the last column,
            // where its second cell is cut off: no width leaves the row.
            let wide = cell.flags.contains(Flags::WIDE_CHAR) && column + 1 < columns;
            let width = if wide { 2 } else { 1 };
            let character = if cell.c == '\t' { ' ' } else { cell.c };
            characters.push(RowChar {
                column,
                width,
                character,
            });
            for &character in marks_of(cell) {
                characters.push(RowChar {
                    column,
                    width,
                    character,
                });
            }
        }
        characters
    }

    /// How many bytes the terminal keeps beside the cells of its grid:
    /// the characters without width, the targets and names of the links
    /// (each once, however many cells share it), the title and the titles
    /// put aside. For the test of the rule that no output makes a
    /// terminal keep more than a fixed multiple of its bytes (docs/SPEC.md,
    /// "Was Ausgabe kosten darf"); it reads every cell, so it is nothing
    /// for a picture.
    pub fn kept_beside_the_grid(&self) -> usize {
        let grid = self.term.grid();
        let mut bytes = self.titles.kept_bytes();
        let mut links: HashSet<Hyperlink> = HashSet::new();
        let mut before: Option<Hyperlink> = None;
        for line in self.term.topmost_line().0..=self.term.bottommost_line().0 {
            let row = &grid[Line(line)];
            for column in 0..self.columns() {
                let cell = &row[Column(column)];
                // What the cell holds, not what a reader takes of it.
                bytes += 4 * cell.zerowidth().map_or(0, <[char]>::len);
                let link = cell.hyperlink();
                if link != before {
                    if let Some(link) = &link {
                        if links.insert(link.clone()) {
                            bytes += link.uri().len() + link.id().len();
                        }
                    }
                    before = link;
                }
            }
        }
        bytes
    }

    /// The cells of a grid row that the program linked to a target (OSC 8),
    /// from left to right: each run of cells next to each other with the
    /// same target is one span. Cells with another target, or with none,
    /// end a span. A line outside the grid has none.
    pub fn row_hyperlinks(&self, line: i32) -> Vec<HyperlinkSpan> {
        let top = self.term.topmost_line().0;
        let bottom = self.term.bottommost_line().0;
        if !(top..=bottom).contains(&line) {
            return Vec::new();
        }
        let row = &self.term.grid()[Line(line)];
        let mut spans: Vec<HyperlinkSpan> = Vec::new();
        // The hyperlink of the last span while it is still open.
        let mut open: Option<Hyperlink> = None;
        for column in 0..self.columns() {
            let link = row[Column(column)].hyperlink();
            let goes_on = match (&open, &link) {
                (Some(before), Some(link)) => before.uri() == link.uri(),
                _ => false,
            };
            if goes_on {
                if let Some(span) = spans.last_mut() {
                    span.last = column;
                }
                continue;
            }
            if let Some(link) = &link {
                let uri = link.uri();
                spans.push(HyperlinkSpan {
                    first: column,
                    last: column,
                    target: (uri.len() <= MAX_ADDRESS_BYTES).then(|| uri.to_owned()),
                });
            }
            open = link;
        }
        spans
    }
}

/// The characters without width of a cell. The guard lets no more than
/// [`MAX_MARKS`] into one, and no reader takes more should that ever fail:
/// a row is read for every picture.
fn marks_of(cell: &Cell) -> &[char] {
    let marks = cell.zerowidth().unwrap_or_default();
    &marks[..marks.len().min(MAX_MARKS)]
}

fn same_style(a: &Run, b: &Run) -> bool {
    a.foreground == b.foreground
        && a.background == b.background
        && a.bold == b.bold
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strikethrough == b.strikethrough
}

/// Removes blanks at both ends of a run that paint nothing; `None` if
/// nothing is left.
fn without_blank_edges(mut run: Run) -> Option<Run> {
    if run.background.is_none() && !run.underline && !run.strikethrough {
        let kept = run.text.trim_end_matches(' ').len();
        run.width -= run.text.len() - kept;
        run.text.truncate(kept);
        let blanks = run.text.len() - run.text.trim_start_matches(' ').len();
        run.text.drain(..blanks);
        run.column += blanks;
        run.width -= blanks;
    }
    (!run.text.is_empty()).then_some(run)
}
