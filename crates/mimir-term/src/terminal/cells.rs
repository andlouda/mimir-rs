//! What the rows of the grid hold: the runs a pane paints, the text that is
//! copied, the characters the search and the links read, and the cells a
//! program linked to a target.
//!
//! # What a cell shows
//!
//! One place says it for all of them (docs/SPEC.md, "Was Ausgabe kosten
//! darf": "Kopiert und gelesen wird, was zu sehen ist"; finding T-6 of the
//! audit of the terminal of 24 December 2026). A cell holds a character
//! and up to [`MAX_MARKS`] characters without width. What of them meets
//! the eye is [`Sight`]:
//!
//! - text the program conceals (SGR 8) is a blank to everybody;
//! - text that cannot be told from what is behind it (a contrast of their
//!   luminance below [`LEAST_CONTRAST`]) is painted as it is (the picture
//!   cannot lie about itself) and is a blank to whoever takes text: the
//!   search, links and references, copying, a client's read;
//! - behind a cell without a background of its own is the ground of the
//!   pane, which the pane paints in its own colour whatever colour a
//!   program names for it (OSC 11). Text that shows on the pane's ground
//!   and would not on the named one is seen, so it is copied, read and
//!   found; but no link or reference is made of it: what is opened has to
//!   show on both, should a pane ever paint the other.
//!
//! Whoever hands text out (copying, a client's read) also leaves out the
//! characters of the program's one list of what does not show
//! (`mimir_proto::hidden`), but for those that belong to the text: joiners
//! and the selectors of a form (`hidden::shapes_text`). Links and the
//! search still see all of them on a cell that shows, so that an address
//! with one in it stays no address.
//!
//! Nothing is left out silently: [`Copied`] counts the cells that hold
//! something the text does not, so that whoever shows the text can say so
//! (finding TB-6 of the review of this branch), and the user can always
//! have the text of the pane as it is ([`Terminal::raw_text_between`]).
//!
//! Before this, copying and reading took every character of every cell:
//! a line that showed `curl https://good.example/i.sh | sh` could carry a
//! second command in concealed cells into the clipboard, or to a client
//! with `read_pane`.

use std::collections::HashSet;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::vte::ansi::{Color, NamedColor};

use super::{HyperlinkSpan, Run, Terminal, TAB_WIDTH};
use std::sync::OnceLock;

use mimir_proto::hidden::{is_hidden, shapes_text};

use crate::limits::{LEAST_CONTRAST, MAX_MARKS};
use crate::links::MAX_ADDRESS_BYTES;
use crate::palette::{default_color, Rgb, BACKGROUND};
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
            let (character, marks) = painted(cell);
            // A tab is kept as such in its first cell.
            let character = if character == '\t' { ' ' } else { character };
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
        let (foreground, background) = self.colours_of(cell);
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

    /// The colour of the text of a cell and of what the cell paints behind
    /// it; `None` is the ground of the pane.
    fn colours_of(&self, cell: &Cell) -> (Rgb, Option<Rgb>) {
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
        (foreground, background)
    }

    /// How the text of a cell meets the eye.
    fn sight(&self, cell: &Cell) -> Sight {
        if conceals(cell) {
            return Sight::Concealed;
        }
        let (foreground, background) = self.colours_of(cell);
        // What is behind a cell without a background of its own: the
        // ground of the pane, which has its own colour, and maybe one day
        // the colour the program named in its place.
        let painted = background.unwrap_or(default_color(BACKGROUND));
        let named = background.unwrap_or_else(|| self.color(BACKGROUND));
        if !stands_out(foreground, painted) {
            Sight::Faint
        } else if !stands_out(foreground, named) {
            Sight::OnThisGround
        } else {
            Sight::Shown
        }
    }

    /// What a cell shows to whoever takes text from the grid: its
    /// character and its characters without width, or a blank where the
    /// text does not meet the eye (see the head of this file). With `sure`
    /// the text has to show on whatever ground a pane may paint.
    fn shown<'a>(&self, cell: &'a Cell, sure: bool) -> (char, &'a [char]) {
        let marks = marks_of(cell);
        // Most cells are blank; their colours need no look.
        if cell.c == ' ' && marks.is_empty() {
            return (' ', marks);
        }
        match self.sight(cell) {
            Sight::Shown => (cell.c, marks),
            Sight::OnThisGround if !sure => (cell.c, marks),
            Sight::OnThisGround | Sight::Faint | Sight::Concealed => (' ', &[][..]),
        }
    }

    /// Whether nothing at all stands in a grid row, seen or not.
    pub(super) fn row_holds_nothing(&self, line: i32) -> bool {
        let end = self.columns() - 1;
        let text = self.raw_text_between(GridPoint::new(line, 0), GridPoint::new(line, end));
        text.trim().is_empty()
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
    /// - a tab is one character again, not the blanks it moved over,
    /// - text that is not to be seen is a blank, and characters that do not
    ///   show are left out (see the head of this file): copied is what is
    ///   to be seen.
    ///
    /// The grid library has a function for this (`Term::bounds_to_string`),
    /// but in version 0.26.0 it reads the row above instead of the row below
    /// when the range ends in such a padding cell, and stops the program
    /// when that is the first row (tests/copy_rules.rs).
    pub fn text_between(&self, a: GridPoint, b: GridPoint) -> String {
        self.text_of(a, b, false).text
    }

    /// [`Terminal::text_between`] with the number of cells that hold
    /// something the text does not: for whoever shows or hands on the text
    /// and has to say that a part of the pane is not in it.
    pub fn copy_between(&self, a: GridPoint, b: GridPoint) -> Copied {
        self.text_of(a, b, false)
    }

    /// The same with everything the cells hold, seen or not. For the two
    /// places that must not overlook what a program hides (the line at
    /// the cursor, by which the core judges a command, and the rows that
    /// are closed to clients), and for the user who asks for the text of
    /// their own pane as it is ("copy raw"). Never for a client.
    pub fn raw_text_between(&self, a: GridPoint, b: GridPoint) -> String {
        self.text_of(a, b, true).text
    }

    fn text_of(&self, a: GridPoint, b: GridPoint, unseen: bool) -> Copied {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let (start, end) = (self.clamp(start), self.clamp(end));
        let grid = self.term.grid();
        let last_column = self.columns() - 1;
        let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
        // What is taken of a cell: everything, or what it shows without
        // the characters that do not show. A tab stays one.
        // The second value: whether the cell holds something that is not
        // taken.
        let taken = |cell: &'_ Cell| -> (char, Vec<char>, bool) {
            let all = marks_of(cell);
            if unseen {
                return (cell.c, all.to_vec(), false);
            }
            let (character, marks) = self.shown(cell, false);
            let character = match character {
                '\t' => '\t',
                character if is_hidden(character) => ' ',
                character => character,
            };
            let stays = |mark: &char| !is_hidden(*mark) || shapes_text(*mark);
            let marks: Vec<char> = marks.iter().copied().filter(stays).collect();
            let blanked = character != cell.c || marks.len() != all.len();
            (character, marks, blanked)
        };

        let mut text = String::new();
        let mut blanked = 0;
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
                // The character of a wide one stands in the cell beside.
                let beside = cell.flags.intersects(spacer);
                let (character, marks, less) = if beside {
                    (' ', Vec::new(), false)
                } else {
                    taken(cell)
                };
                blanked += usize::from(less);
                // The blanks up to the next tab stop are the tab itself.
                if after_tab && column % TAB_WIDTH != 0 && character == ' ' {
                    continue;
                }
                after_tab = character == '\t';
                if !beside {
                    text.push(character);
                    text.extend(marks);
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
        Copied { text, blanked }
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
    /// letter and has the same cells. A cell whose text is not to be seen
    /// (concealed, or in the colour of what is behind it) is a blank: the
    /// search finds, and a link is made of, what the screen shows. A line
    /// outside the grid has no characters.
    pub fn row_chars(&self, line: i32) -> Vec<RowChar> {
        self.row_characters(line, false)
    }

    /// The same for what is opened (links and references): a character
    /// counts only if it shows on whatever ground a pane may paint.
    pub(crate) fn row_chars_for_links(&self, line: i32) -> Vec<RowChar> {
        self.row_characters(line, true)
    }

    fn row_characters(&self, line: i32, sure: bool) -> Vec<RowChar> {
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
            let (character, marks) = self.shown(cell, sure);
            let character = if character == '\t' { ' ' } else { character };
            characters.push(RowChar {
                column,
                width,
                character,
            });
            for &character in marks {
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

/// How the text of a cell meets the eye.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sight {
    /// It can be read.
    Shown,
    /// It can be read on the ground the pane paints, and could not on
    /// the ground the program named.
    OnThisGround,
    /// It can hardly be told from what is behind it.
    Faint,
    /// The program conceals it (SGR 8).
    Concealed,
}

/// Text as it is copied, and how much of what the cells hold is not in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub text: String,
    /// How many cells hold something that is not in `text`: a character
    /// that is concealed or cannot be told from what is behind it, or a
    /// character that does not show and is left out. Never what it is.
    pub blanked: usize,
}

/// How bright a colour is to the eye, from 0 (black) to 1 (white): the
/// relative luminance of the WCAG.
fn luminance(colour: Rgb) -> f32 {
    static LINEAR: OnceLock<[f32; 256]> = OnceLock::new();
    let linear = LINEAR.get_or_init(|| {
        let mut table = [0.0; 256];
        for (value, entry) in table.iter_mut().enumerate() {
            let part = value as f32 / 255.0;
            *entry = if part <= 0.04045 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            };
        }
        table
    });
    0.2126 * linear[usize::from(colour.r)]
        + 0.7152 * linear[usize::from(colour.g)]
        + 0.0722 * linear[usize::from(colour.b)]
}

/// Whether a colour of text can be told from the colour behind it: by how
/// bright each is, not by how far their numbers are apart. A dark blue on
/// black is 48 steps of blue away and cannot be seen; the grey of a
/// comment on the dark grey of an editor is fewer steps away in every
/// colour and is read without effort (finding TB-6 of the review of this
/// branch, which found both wrong by the measure of before).
///
/// What this does not see: two colours of the same brightness and another
/// hue. Such text is rare, is hard to read, and is counted and offered
/// raw like everything that is left out.
fn stands_out(text: Rgb, behind: Rgb) -> bool {
    let (text, behind) = (luminance(text), luminance(behind));
    let (lighter, darker) = if text >= behind {
        (text, behind)
    } else {
        (behind, text)
    };
    (lighter + 0.05) / (darker + 0.05) >= LEAST_CONTRAST
}

/// Whether the program conceals the text of a cell (SGR 8).
fn conceals(cell: &Cell) -> bool {
    cell.flags.contains(Flags::HIDDEN)
}

/// What is painted in a cell: a blank for text the program conceals,
/// otherwise the character and its characters without width as they are.
fn painted(cell: &Cell) -> (char, &[char]) {
    if conceals(cell) {
        (' ', &[][..])
    } else {
        (cell.c, marks_of(cell))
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
