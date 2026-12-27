//! Terminal state: grid, scrollback and the text extraction behind copying.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::term::{ClipboardType, Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{self, Color, NamedColor, Processor};

use crate::links::MAX_ADDRESS_BYTES;
use crate::mouse::{MouseModes, MouseReporting};
use crate::palette::{default_color, Rgb, BACKGROUND, COLOR_COUNT};
use crate::search::RowChar;
use crate::selection::GridPoint;

/// Longest control string (OSC) that reaches the parser; the rest of a
/// longer one is dropped. The parser (vte 0.15.0) keeps such a string in
/// memory without any limit until it ends.
const MAX_CONTROL_STRING: usize = 1 << 20;
/// Longest title that is passed on, in bytes.
const MAX_TITLE: usize = 1024;
/// Rows the grid may hold beyond the scrollback the owner asked for, until
/// the next look at it.
const HISTORY_SLACK: usize = 4096;
/// Output goes to the parser in pieces of this size. A piece of ordinary
/// output cannot scroll more rows than the slack above.
const PARSE_PIECE: usize = 2048;
/// How many commands are remembered.
const MAX_COMMANDS: usize = 32;
/// The distance of the tab stops. Programs can set others; that is rare,
/// and the grid library does not tell where they are.
const TAB_WIDTH: usize = 8;

/// Widest grid a terminal can have; wider sizes are cut to this.
pub const MAX_COLUMNS: usize = 1_000;
/// Highest grid a terminal can have.
pub const MAX_SCREEN_LINES: usize = 500;

/// Collects what the terminal library reports while it parses.
#[derive(Clone, Default)]
struct Requests(Arc<Mutex<Vec<Event>>>);

impl Requests {
    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl EventListener for Requests {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(_)
            | Event::Title(_)
            | Event::ResetTitle
            | Event::Bell
            | Event::ClipboardStore(..)
            | Event::ColorRequest(..)
            | Event::TextAreaSizeRequest(_) => self
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(event),
            // Reading the clipboard is never allowed; the rest is about
            // redrawing, which the owner decides by itself.
            _ => {}
        }
    }
}

/// Follows the byte stream the way the parser does, as far as it takes to
/// know what the parser does not tell: how long a control string is
/// already, and that the screen or the scrollback has just been erased.
#[derive(Default)]
enum Scan {
    #[default]
    Text,
    /// After an escape.
    Escape,
    /// Inside a control sequence (`ESC [`), with the parameter so far.
    Sequence(Parameter),
    /// Inside a control string (`ESC ]`) of this length.
    String(usize, Picture),
}

/// The parameter of a control sequence, as far as it matters here.
#[derive(Clone, Copy, PartialEq)]
enum Parameter {
    None,
    Two,
    Three,
    Other,
}

/// Stands in the output of a pane right before and right after what
/// rebuilds its picture from the history of tmux: that output is not new,
/// and what was closed to clients stays closed ([`Terminal::close_to_clients`]).
/// A control string no program sends and every terminal ignores; a program
/// that sends one can only close more of its pane.
pub const PICTURE_BEGINS: &[u8] = b"\x1b]mimir;picture;begins\x07";
pub const PICTURE_ENDS: &[u8] = b"\x1b]mimir;picture;ends\x07";

/// How far a control string agrees with [`PICTURE_BEGINS`] or
/// [`PICTURE_ENDS`] so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Picture {
    begins: bool,
    ends: bool,
}

impl Picture {
    /// Behind `ESC ]` everything is possible.
    const OPEN: Self = Self {
        begins: true,
        ends: true,
    };

    /// With this byte at this place behind `ESC ]`.
    fn with(self, at: usize, byte: u8) -> Self {
        Self {
            begins: self.begins && PICTURE_BEGINS.get(at + 2) == Some(&byte),
            ends: self.ends && PICTURE_ENDS.get(at + 2) == Some(&byte),
        }
    }
}

/// What a byte means for the terminal beyond what the parser does with it.
enum Step {
    Nothing,
    /// The byte is beyond the limit of a control string and is left out.
    Drop,
    /// With this byte the screen is erased (`CSI 2 J`).
    ScreenErased,
    /// With this byte the scrollback is gone (`CSI 3 J` or a full reset).
    ScrollbackErased,
    /// This byte ends [`PICTURE_BEGINS`].
    PictureBegins,
    /// This byte ends [`PICTURE_ENDS`].
    PictureEnds,
}

impl Scan {
    fn step(&mut self, byte: u8) -> Step {
        match (&mut *self, byte) {
            // The bytes that end a control string in the parser.
            (Scan::String(length, picture), 0x07) => {
                let picture = picture.with(*length, byte);
                *self = Scan::Text;
                if picture.begins {
                    return Step::PictureBegins;
                }
                if picture.ends {
                    return Step::PictureEnds;
                }
            }
            (Scan::String(..), 0x18 | 0x1A) => *self = Scan::Text,
            // An escape starts over from anywhere.
            (_, 0x1B) => *self = Scan::Escape,
            (Scan::String(length, picture), _) => {
                if *length >= MAX_CONTROL_STRING {
                    return Step::Drop;
                }
                *picture = picture.with(*length, byte);
                *length += 1;
            }
            (Scan::Escape, b']') => *self = Scan::String(0, Picture::OPEN),
            (Scan::Escape, b'[') => *self = Scan::Sequence(Parameter::None),
            (Scan::Escape, b'c') => {
                *self = Scan::Text;
                return Step::ScrollbackErased;
            }
            (Scan::Escape, _) => *self = Scan::Text,
            (Scan::Sequence(parameter), b'0'..=b'?') => {
                *parameter = match (*parameter, byte) {
                    (Parameter::None, b'2') => Parameter::Two,
                    (Parameter::None, b'3') => Parameter::Three,
                    _ => Parameter::Other,
                };
            }
            // A byte between parameter and final byte makes it another sequence.
            (Scan::Sequence(parameter), 0x20..=0x2F) => *parameter = Parameter::Other,
            (Scan::Sequence(parameter), 0x40..=0x7E) => {
                let parameter = *parameter;
                *self = Scan::Text;
                match (parameter, byte) {
                    (Parameter::Two, b'J') => return Step::ScreenErased,
                    (Parameter::Three, b'J') => return Step::ScrollbackErased,
                    _ => {}
                }
            }
            (Scan::Sequence(_), 0x18 | 0x1A) => *self = Scan::Text,
            // Other control characters act without ending the sequence.
            (Scan::Sequence(_) | Scan::Text, _) => {}
        }
        Step::Nothing
    }
}

/// A place from which the output of a command can be found again.
#[derive(Clone, Copy, PartialEq)]
enum Command {
    /// The user sent off a line on this row; the output follows the line.
    Sent(u64),
    /// The screen or the scrollback was erased; what the running command
    /// writes from then on starts on this row.
    Erased(u64),
}

impl Command {
    fn row(self) -> u64 {
        match self {
            Command::Sent(row) | Command::Erased(row) => row,
        }
    }

    fn at(self, row: u64) -> Self {
        match self {
            Command::Sent(_) => Command::Sent(row),
            Command::Erased(_) => Command::Erased(row),
        }
    }
}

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

    /// The nearest size a grid can have.
    fn within_limits(columns: usize, screen_lines: usize) -> Self {
        Self {
            columns: columns.clamp(Self::MIN_COLUMNS, MAX_COLUMNS),
            screen_lines: screen_lines.clamp(Self::MIN_SCREEN_LINES, MAX_SCREEN_LINES),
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

/// What the program asks of the owner of the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// Bytes to send to the program: the answer to one of its queries.
    Reply(Vec<u8>),
    /// The program set the title; `None` puts the default one back.
    Title(Option<String>),
    Bell,
    /// The program wants to put text into the clipboard or, with `primary`,
    /// into the primary selection. Only arrives if the owner allowed it.
    ClipboardWrite {
        primary: bool,
        text: String,
    },
}

/// A piece of a row that is painted in one go: cells next to each other
/// with the same style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// The first column of the run.
    pub column: usize,
    /// How many columns the run takes.
    pub width: usize,
    pub text: String,
    pub foreground: Rgb,
    /// `None` is the default background of the pane.
    pub background: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
}

/// Cells next to each other in a grid row that the program linked to one
/// target (OSC 8): it showed words there and meant an address that need
/// not stand in the cells, as Claude Code shows "MR !222" for the page of a
/// merge request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyperlinkSpan {
    /// The first and the last column of the cells, both included. The two
    /// cells of a wide character both belong to it.
    pub first: usize,
    pub last: usize,
    /// The target as the program wrote it. `None` for a target longer than
    /// [`MAX_ADDRESS_BYTES`]: it can be no address, and it is not copied
    /// out of the grid. Its cells are a span all the same, so that the
    /// text around them stays apart from them.
    pub target: Option<String>,
}

/// What a command wrote, as far as it is still in the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub text: String,
    /// False if the first rows have left the scrollback already.
    pub complete: bool,
}

/// One line of text as it is copied (rows that wrap only because of the
/// pane width joined), with the lasting number of its first row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberedLine {
    /// The lasting number of its first row.
    pub row: u64,
    /// How many rows it takes.
    pub rows: u64,
    pub text: String,
}

/// Settings of a terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalOptions {
    /// Rows of history above the screen.
    pub scrollback: usize,
    /// Whether the program may write to the clipboard (OSC 52). Reading the
    /// clipboard is never possible.
    pub clipboard_write: bool,
}

impl Default for TerminalOptions {
    fn default() -> Self {
        Self {
            scrollback: 10_000,
            clipboard_write: false,
        }
    }
}

/// One terminal: parser, visible grid and scrollback.
pub struct Terminal {
    term: Term<Requests>,
    requests: Requests,
    parser: Processor,
    /// Start of a multi-byte character whose remaining bytes are still to come.
    partial: Vec<u8>,
    scan: Scan,
    /// Width and height of a cell in pixels.
    cell_size: (u16, u16),
    /// Rows of history the owner asked for. The grid itself is allowed
    /// `HISTORY_SLACK` rows more, see `settle_history`.
    scrollback: usize,
    /// How many rows have left the scrollback since the start. With it a
    /// row keeps one number for as long as it exists, however far it scrolls.
    evicted: u64,
    /// Counts the times the rows got new numbers: the scrollback was
    /// cleared, the grid dropped rows uncounted, or a new width rearranged
    /// the rows. A number is lasting only while this stays the same.
    numbering: u32,
    /// Rows of history after the last look, to notice a cleared scrollback.
    settled_history: usize,
    /// Where the output of the last commands starts, oldest first.
    commands: VecDeque<Command>,
    /// What is kept from clients; `None` for a terminal that never was.
    closed: Option<Closed>,
    /// The picture of the pane is being rebuilt ([`PICTURE_BEGINS`]).
    picture: bool,
}

/// What of a terminal is kept from clients ([`Terminal::close_to_clients`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Closed {
    /// The lasting number of the first row a client may read.
    before: u64,
    /// The alternate screen was shown then: it stays closed until the
    /// program leaves it.
    alternate: bool,
    /// The rows of the main screen could not be followed while the
    /// alternate one was shown: all of them are closed on the way back.
    on_return: bool,
}

/// How many rows without the mark in one line, and how many lines before a
/// continuation prompt, [`Terminal::line_at_cursor`] goes back at most.
const MOST_LINES: usize = 50;
/// The most rows of the screen, marked or not, and the most bytes of text the
/// whole of [`Terminal::line_at_cursor`] is made of. The bytes are what the
/// judge of the core reads of such a line (`mimir_judge::limits`).
const MOST_ROWS: usize = 200;
const MOST_BYTES: usize = 16 << 10;
/// What [`Terminal::line_at_cursor`] begins with where the line goes on
/// beyond what it reads. No cell of a grid holds it.
pub const CUT_SHORT: char = '\u{0}';

/// What is left of the bound of one [`Terminal::line_at_cursor`].
struct LineRoom {
    rows: usize,
    bytes: usize,
    /// Something was left out.
    cut: bool,
}

impl LineRoom {
    /// Whether this row still fits; notes it if not. Counted is what the row
    /// adds to the line, blanks and combining characters as well.
    fn takes(&mut self, terminal: &Terminal, row: i32) -> bool {
        let size = terminal.row_bytes(row) + 1;
        match (self.rows.checked_sub(1), self.bytes.checked_sub(size)) {
            (Some(rows), Some(bytes)) => {
                (self.rows, self.bytes) = (rows, bytes);
                true
            }
            _ => {
                self.cut = true;
                false
            }
        }
    }
}

impl Terminal {
    /// Creates an empty terminal with room for `scrollback` rows of history.
    /// The grid is at least two columns wide and one row high, and at most
    /// `MAX_COLUMNS` wide and `MAX_SCREEN_LINES` high.
    pub fn new(columns: usize, screen_lines: usize, scrollback: usize) -> Self {
        let options = TerminalOptions {
            scrollback,
            ..TerminalOptions::default()
        };
        Self::with_options(columns, screen_lines, options)
    }

    pub fn with_options(columns: usize, screen_lines: usize, options: TerminalOptions) -> Self {
        let config = Config {
            scrolling_history: options.scrollback + HISTORY_SLACK,
            osc52: if options.clipboard_write {
                Osc52::OnlyCopy
            } else {
                Osc52::Disabled
            },
            ..Config::default()
        };
        let size = Size::within_limits(columns, screen_lines);
        let requests = Requests::default();
        Self {
            term: Term::new(config, &size, requests.clone()),
            requests,
            parser: Processor::new(),
            partial: Vec::new(),
            scan: Scan::default(),
            cell_size: (0, 0),
            scrollback: options.scrollback,
            evicted: 0,
            numbering: 0,
            settled_history: 0,
            commands: VecDeque::new(),
            closed: None,
            picture: false,
        }
    }

    /// Keeps everything the terminal holds now from clients, for as long as
    /// it holds it (`docs/SPEC.md`, "Der Verlauf aus der Zeit einer
    /// Isolation"): called when the isolation of its pane is lifted. The
    /// user's own view is not changed.
    pub fn close_to_clients(&mut self) {
        if self.alternate_screen_active() {
            let before = self.closed.map_or(0, |closed| closed.before);
            self.closed = Some(Closed {
                before,
                alternate: true,
                on_return: true,
            });
            return;
        }
        // Down to the last row with anything on it, and the cursor's row if
        // something stands there.
        let bottom = self.screen_lines() as i32 - 1;
        let top = -(self.history_size() as i32);
        let empty = |line: i32| self.row_text(line).trim().is_empty();
        let last = (top..=bottom).rev().find(|line| !empty(*line));
        let cursor = self.term.grid().cursor.point.line.0;
        let first = last.map_or(top, |line| line + 1).max(cursor);
        let before = self
            .row_number(first)
            .max(self.closed.map_or(0, |closed| closed.before));
        self.closed = Some(Closed {
            before,
            alternate: false,
            on_return: false,
        });
    }

    /// Whether something of this terminal was ever closed to clients
    /// ([`Terminal::close_to_clients`]), also before it held anything.
    pub fn was_closed_to_clients(&self) -> bool {
        self.closed.is_some()
    }

    /// The lasting number of the first row a client may read; `None` if it
    /// may read nothing right now: the picture of the pane is being
    /// rebuilt, or the alternate screen is one it must not see.
    pub fn open_to_clients(&self) -> Option<u64> {
        let Some(closed) = self.closed else {
            return Some(0);
        };
        if self.picture || (closed.alternate && self.alternate_screen_active()) {
            return None;
        }
        // The rows of the alternate screen have no lasting numbers; one
        // that was entered later is open.
        if self.alternate_screen_active() {
            return Some(0);
        }
        (!closed.on_return).then_some(closed.before)
    }

    /// Closes the rows again whose numbers are lost, with everything that
    /// is there now: what is closed cannot be told from what is not.
    fn close_again(&mut self) {
        let Some(closed) = &mut self.closed else {
            return;
        };
        closed.before = 0;
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            closed.on_return = true;
        } else {
            self.close_to_clients();
        }
    }

    /// Size of one cell in pixels, for programs that ask for it.
    pub fn set_cell_size(&mut self, width: u16, height: u16) {
        self.cell_size = (width, height);
    }

    /// The colour behind an index: what the program set, or the default.
    pub fn color(&self, index: usize) -> Rgb {
        if index >= COLOR_COUNT {
            return default_color(index);
        }
        match self.term.colors()[index] {
            Some(color) => Rgb {
                r: color.r,
                g: color.g,
                b: color.b,
            },
            None => default_color(index),
        }
    }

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
            let marks = cell.zerowidth().filter(|_| !hidden).unwrap_or_default();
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

    /// Whether the program wants the cursor to be shown.
    pub fn cursor_visible(&self) -> bool {
        self.term.mode().contains(TermMode::SHOW_CURSOR)
    }

    /// Whether the program asked for the other form of the cursor keys.
    pub fn application_cursor(&self) -> bool {
        self.term.mode().contains(TermMode::APP_CURSOR)
    }

    /// Whether the program asked for pasted text to be marked as such.
    pub fn bracketed_paste(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// When an open synchronized update is to be ended with
    /// `end_sync_update`, because the program did not end it.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// Shows what an open synchronized update held back.
    pub fn end_sync_update(&mut self) -> Vec<TerminalEvent> {
        self.parser.stop_sync(&mut self.term);
        self.take_events()
    }

    /// Feeds program output (bytes read from the PTY) into the grid. A chunk
    /// may end anywhere, also inside a multi-byte character. Returns what
    /// the program asked for.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<TerminalEvent> {
        // The parser (vte 0.15.0) can drop a character when a chunk ends
        // inside a multi-byte character (tests/split_feed.rs). An incomplete
        // character therefore waits here until its remaining bytes arrive.
        if self.partial.is_empty() {
            let complete = len_without_partial_character(bytes);
            self.advance(&bytes[..complete]);
            self.partial.extend_from_slice(&bytes[complete..]);
        } else {
            let mut joined = std::mem::take(&mut self.partial);
            joined.extend_from_slice(bytes);
            let complete = len_without_partial_character(&joined);
            self.advance(&joined[..complete]);
            self.partial.extend_from_slice(&joined[complete..]);
        }
        self.take_events()
    }

    /// Hands bytes to the parser, without the part of a control string that
    /// goes beyond `MAX_CONTROL_STRING`, and notes where the program erases
    /// the screen or the scrollback.
    fn advance(&mut self, bytes: &[u8]) {
        // Start of the bytes that are not handed to the parser yet.
        let mut start = 0;
        for (index, &byte) in bytes.iter().enumerate() {
            match self.scan.step(byte) {
                Step::Nothing => {}
                Step::Drop => {
                    self.parse(start, index, bytes);
                    start = index + 1;
                }
                // The grid has to be in the state right after the erasing.
                Step::ScreenErased => {
                    self.parse(start, index + 1, bytes);
                    start = index + 1;
                    self.screen_erased();
                }
                Step::ScrollbackErased => {
                    // Asked before the parser acts: the look at the
                    // scrollback after it forgets the commands already.
                    let was_running = !self.commands.is_empty();
                    self.parse(start, index + 1, bytes);
                    start = index + 1;
                    self.scrollback_erased(was_running);
                }
                Step::PictureBegins => {
                    self.parse(start, index + 1, bytes);
                    start = index + 1;
                    self.picture = true;
                }
                Step::PictureEnds => {
                    self.parse(start, index + 1, bytes);
                    start = index + 1;
                    self.picture = false;
                    if self.closed.is_some() {
                        self.close_to_clients();
                    }
                }
            }
        }
        self.parse(start, bytes.len(), bytes);
    }

    /// The program erased the screen. The grid library moves the rows of
    /// the screen into the scrollback instead, so the commands so far stay
    /// where they are; what a running command writes next starts at the
    /// cursor.
    fn screen_erased(&mut self) {
        if self.alternate_screen_active() || self.commands.is_empty() {
            return;
        }
        let rest = Command::Erased(self.row_number(self.term.grid().cursor.point.line.0));
        match self.commands.back_mut() {
            // A program that erases over and over leaves one place, not many.
            Some(last @ Command::Erased(_)) => *last = rest,
            _ => self.commands.push_back(rest),
        }
        if self.commands.len() > MAX_COMMANDS {
            self.commands.pop_front();
        }
    }

    /// The program erased the scrollback or reset the terminal: the rows
    /// have new numbers and the commands so far cannot be found again. What
    /// a running command writes next starts at the cursor.
    fn scrollback_erased(&mut self, was_running: bool) {
        self.renumbered();
        self.close_again();
        if self.alternate_screen_active() {
            return;
        }
        self.commands.clear();
        self.settled_history = self.term.history_size();
        if was_running {
            let cursor = self.row_number(self.term.grid().cursor.point.line.0);
            self.commands.push_back(Command::Erased(cursor));
        }
    }

    /// Hands `bytes[from..to]` to the parser in pieces, with a look at the
    /// scrollback after each. A piece never ends inside a character: the
    /// parser would lose one there (tests/split_feed.rs).
    fn parse(&mut self, from: usize, to: usize, bytes: &[u8]) {
        let mut rest = &bytes[from..to];
        while !rest.is_empty() {
            let mut length = rest.len().min(PARSE_PIECE);
            if length < rest.len() {
                match len_without_partial_character(&rest[..length]) {
                    // Nothing but the start of a character: not text at all.
                    0 => {}
                    whole => length = whole,
                }
            }
            self.parser.advance(&mut self.term, &rest[..length]);
            self.settle_history();
            rest = &rest[length..];
        }
    }

    /// Brings the scrollback back to the size the owner asked for and counts
    /// the rows that leave it.
    ///
    /// The grid would drop old rows by itself, but without telling how many,
    /// and then no row could be found again after scrolling. So the grid may
    /// hold `HISTORY_SLACK` rows more than asked for, and the surplus is cut
    /// here after every piece of output, where it can be counted.
    fn settle_history(&mut self) {
        // The alternate screen has no scrollback, and the main screen does
        // not move while the other one is shown.
        if self.alternate_screen_active() {
            return;
        }
        if self.closed.is_some_and(|closed| closed.on_return) {
            self.close_again();
        }
        let limit = self.scrollback;
        let history = self.term.history_size();
        if history < self.settled_history {
            // The program cleared the scrollback: the rows have new numbers.
            self.commands.clear();
            self.renumbered();
            self.close_again();
        }
        if history >= limit + HISTORY_SLACK {
            // The grid was full and dropped rows itself; how many is unknown.
            self.commands.clear();
            self.renumbered();
            self.close_again();
        }
        if history > limit {
            let grid = self.term.grid_mut();
            grid.update_history(limit);
            grid.update_history(limit + HISTORY_SLACK);
            self.evicted += (history - limit) as u64;
        }
        self.settled_history = history.min(limit);
        self.forget_evicted_commands();
    }

    /// Drops the commands whose rows and whose output have left the grid: of
    /// those that scrolled out, only the newest can still have output here.
    fn forget_evicted_commands(&mut self) {
        while self.commands.len() > 1 && self.commands[1].row() < self.evicted {
            self.commands.pop_front();
        }
    }

    fn alternate_screen_active(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// The rows got new numbers: what was known by the old ones is lost.
    fn renumbered(&mut self) {
        self.numbering = self.numbering.wrapping_add(1);
    }

    /// A count that changes whenever the rows get new numbers (see
    /// `number_of`). Two numbers can be compared only while it stays the
    /// same.
    pub fn numbering(&self) -> u32 {
        self.numbering
    }

    /// The lasting number of a grid row: it stays the row's while the row
    /// scrolls, as long as `numbering` stays the same. Rows of the
    /// alternate screen have no lasting numbers.
    pub fn number_of(&self, line: i32) -> u64 {
        self.row_number(line)
    }

    /// The lasting number of the oldest row still kept: the rows before it
    /// have left the scrollback.
    pub fn oldest_row(&self) -> u64 {
        self.evicted
    }

    /// The lasting number of the first row of the line that the top row of
    /// the screen is part of: from there on, rows can still change.
    pub fn screen_line_start(&self) -> u64 {
        self.line_start(self.row_number(0))
    }

    /// The lines from grid line `first` to the last row with content, each
    /// with the lasting number of its first row. A line that started above
    /// `first` starts at `first`. Joined with line breaks the lines are
    /// the text that `text_between` gives for the same rows, without empty
    /// lines at the end.
    pub fn numbered_lines(&self, first: i32) -> Vec<NumberedLine> {
        let top = -(self.history_size() as i32);
        let bottom = self.screen_lines() as i32 - 1;
        let last_column = self.columns() - 1;
        let mut lines = Vec::new();
        let mut start = first.clamp(top, bottom);
        while start <= bottom {
            let mut end = start;
            while end < bottom && self.row_wraps(end) {
                end += 1;
            }
            let text =
                self.text_between(GridPoint::new(start, 0), GridPoint::new(end, last_column));
            lines.push(NumberedLine {
                row: self.row_number(start),
                rows: (end - start + 1) as u64,
                text,
            });
            start = end + 1;
        }
        while lines.last().is_some_and(|line| line.text.is_empty()) {
            lines.pop();
        }
        lines
    }

    /// The lasting number of a grid row.
    fn row_number(&self, line: i32) -> u64 {
        (self.evicted as i64 + self.term.history_size() as i64 + i64::from(line)) as u64
    }

    /// The grid row with a lasting number; it may be above the scrollback.
    fn line_of(&self, number: u64) -> i64 {
        number as i64 - self.evicted as i64 - self.term.history_size() as i64
    }

    /// Whether the row with this number goes on in the next row. A row that
    /// has left the scrollback does not.
    fn number_wraps(&self, number: u64) -> bool {
        number >= self.evicted && self.row_wraps(self.line_of(number) as i32)
    }

    /// The number of the first row of the line that the row `number` is part of.
    fn line_start(&self, mut number: u64) -> u64 {
        while number > self.evicted && self.number_wraps(number - 1) {
            number -= 1;
        }
        number
    }

    /// Notes that the user has just sent off a line: what the program
    /// writes from here on is the output of that command.
    pub fn mark_command_submitted(&mut self) {
        // Enter inside a full-screen program is not the start of an output.
        if self.alternate_screen_active() {
            return;
        }
        let sent = Command::Sent(self.row_number(self.term.grid().cursor.point.line.0));
        if self.commands.back() != Some(&sent) {
            self.commands.push_back(sent);
        }
        if self.commands.len() > MAX_COMMANDS {
            self.commands.pop_front();
        }
    }

    /// What the newest command with any output wrote: the rows after its
    /// command line up to the line the cursor is on or, for an older
    /// command, up to the next command line. `None` if there is no such
    /// command or while the alternate screen is shown.
    pub fn last_command_output(&self) -> Option<CommandOutput> {
        self.command_output_from(0)
    }

    /// The same for a client: `None` if the command, or a part of what it
    /// wrote, is from a time that is closed to clients
    /// ([`Terminal::close_to_clients`]).
    pub fn last_command_output_for_clients(&self) -> Option<CommandOutput> {
        self.command_output_from(self.open_to_clients()?)
    }

    /// [`Terminal::last_command_output`] of the commands from the row with
    /// the number `first` on.
    fn command_output_from(&self, first: u64) -> Option<CommandOutput> {
        if self.alternate_screen_active() {
            return None;
        }
        let last_column = self.columns() - 1;
        // The row after the output: the line with the cursor, which is the
        // next prompt or a line the program is still writing.
        let mut end = self.line_start(self.row_number(self.term.grid().cursor.point.line.0));
        for &command in self.commands.iter().rev() {
            if command.row() < first {
                break;
            }
            let complete = command.row() >= self.evicted;
            let mut start = command.row().max(self.evicted);
            if !complete || matches!(command, Command::Sent(_)) {
                // Past the rest of the command line or, if the start is
                // gone, past a line of which only the end may be left.
                while start < end && self.number_wraps(start) {
                    start += 1;
                }
                start += 1;
            }
            if start < end {
                let text = self.text_between(
                    GridPoint::new(self.line_of(start) as i32, 0),
                    GridPoint::new(self.line_of(end - 1) as i32, last_column),
                );
                let text = text.trim_end_matches('\n');
                if !text.trim().is_empty() {
                    return Some(CommandOutput {
                        text: text.to_owned(),
                        complete,
                    });
                }
            }
            if !complete {
                break;
            }
            end = self.line_start(command.row());
        }
        None
    }

    fn take_events(&mut self) -> Vec<TerminalEvent> {
        let requests = self.requests.take();
        if requests.is_empty() {
            return Vec::new();
        }
        requests
            .into_iter()
            .filter_map(|request| match request {
                Event::PtyWrite(text) => Some(TerminalEvent::Reply(text.into_bytes())),
                Event::Title(mut title) => {
                    let mut end = title.len().min(MAX_TITLE);
                    while !title.is_char_boundary(end) {
                        end -= 1;
                    }
                    title.truncate(end);
                    Some(TerminalEvent::Title(Some(title)))
                }
                Event::ResetTitle => Some(TerminalEvent::Title(None)),
                Event::Bell => Some(TerminalEvent::Bell),
                Event::ClipboardStore(kind, text) => Some(TerminalEvent::ClipboardWrite {
                    primary: matches!(kind, ClipboardType::Selection),
                    text,
                }),
                Event::ColorRequest(index, format) => {
                    let color = self.color(index);
                    let color = ansi::Rgb {
                        r: color.r,
                        g: color.g,
                        b: color.b,
                    };
                    Some(TerminalEvent::Reply(format(color).into_bytes()))
                }
                Event::TextAreaSizeRequest(format) => {
                    let size = WindowSize {
                        num_lines: self.screen_lines() as u16,
                        num_cols: self.columns() as u16,
                        cell_width: self.cell_size.0,
                        cell_height: self.cell_size.1,
                    };
                    Some(TerminalEvent::Reply(format(size).into_bytes()))
                }
                _ => None,
            })
            .collect()
    }

    /// Whether the program began a synchronized update (`CSI ? 2026 h`) and
    /// has not ended it yet. Until it ends the parser holds the output back,
    /// so the grid still shows the frame before the update.
    pub fn sync_update_pending(&self) -> bool {
        self.parser.sync_timeout().sync_timeout().is_some()
    }

    /// Changes the grid size; soft-wrapped lines reflow. The size is kept
    /// within the same limits as in `new`.
    pub fn resize(&mut self, columns: usize, screen_lines: usize) {
        let size = Size::within_limits(columns, screen_lines);
        // A new width rearranges the rows: they are counted anew.
        if size.columns != self.columns() {
            self.renumbered();
        }
        if self.alternate_screen_active() {
            // The main screen is rearranged out of sight; its rows cannot be
            // followed from here.
            self.commands.clear();
            if let Some(closed) = &mut self.closed {
                closed.on_return = true;
            }
            self.term.resize(size);
            return;
        }
        // A new width rearranges the rows, so the commands are found again
        // by the number of lines above them. Nothing may fall out of the
        // scrollback while the grid does that.
        let lines_above = self.lines_above_commands();
        let closed_lines = self.closed.map(|closed| {
            // A closed line that went on into an open row stays closed as
            // a whole.
            let goes_on = closed.before > 0 && self.number_wraps(closed.before - 1);
            self.lines_above(closed.before) + usize::from(goes_on)
        });
        self.term.grid_mut().update_history(usize::MAX / 4);
        self.term.resize(size);
        self.commands = self.commands_after_lines(&lines_above);
        if let Some(lines) = closed_lines {
            let before = self.row_after_lines(lines);
            if let Some(closed) = &mut self.closed {
                closed.before = before;
            }
        }

        let limit = self.scrollback;
        let history = self.term.history_size();
        if history > limit {
            self.evicted += (history - limit) as u64;
        }
        let grid = self.term.grid_mut();
        grid.update_history(limit);
        grid.update_history(limit + HISTORY_SLACK);
        self.settled_history = history.min(limit);
        self.forget_evicted_commands();
    }

    /// How many lines end above the row with this number.
    fn lines_above(&self, number: u64) -> usize {
        let end = self.row_number(self.screen_lines() as i32 - 1) + 1;
        (self.evicted..number.min(end))
            .filter(|row| !self.number_wraps(*row))
            .count()
    }

    /// The number of the first row that has this many lines above it; the
    /// one after the last row if there are not as many.
    fn row_after_lines(&self, lines: usize) -> u64 {
        let end = self.row_number(self.screen_lines() as i32 - 1) + 1;
        let mut above = 0;
        for row in self.evicted..end {
            if above == lines {
                return row;
            }
            if !self.number_wraps(row) {
                above += 1;
            }
        }
        end
    }

    /// For every command still in the grid: how many lines end above it.
    fn lines_above_commands(&self) -> Vec<(Command, usize)> {
        let top = self.evicted;
        let bottom = self.row_number(self.screen_lines() as i32 - 1);
        let mut wanted = self
            .commands
            .iter()
            .filter(|command| (top..=bottom).contains(&command.row()))
            .peekable();
        let mut lines_above = Vec::new();
        let mut lines = 0;
        for row in top..=bottom {
            while let Some(command) = wanted.next_if(|command| command.row() == row) {
                lines_above.push((*command, lines));
            }
            if wanted.peek().is_none() {
                break;
            }
            if !self.number_wraps(row) {
                lines += 1;
            }
        }
        lines_above
    }

    /// The commands again, each on the first row that has the given number
    /// of lines above it. The numbers must be in rising order.
    fn commands_after_lines(&self, lines_above: &[(Command, usize)]) -> VecDeque<Command> {
        let top = self.evicted;
        let bottom = self.row_number(self.screen_lines() as i32 - 1);
        let mut wanted = lines_above.iter().peekable();
        let mut commands = VecDeque::new();
        let mut lines = 0;
        for row in top..=bottom {
            while let Some((command, _)) = wanted.next_if(|(_, above)| *above == lines) {
                commands.push_back(command.at(row));
            }
            if wanted.peek().is_none() {
                break;
            }
            if !self.number_wraps(row) {
                lines += 1;
            }
        }
        commands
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

    /// Shows the live screen again.
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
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

    /// The most bytes a row adds to a line of several rows. A row that goes on
    /// in the next one keeps the blanks at its end there, so all of its cells
    /// count (finding M8.1 of the review of the fixes of 25 December 2026: rows
    /// of one letter and 999 blanks counted two bytes each).
    fn row_bytes(&self, line: i32) -> usize {
        if !self.row_wraps(line) {
            return self.row_text(line).len();
        }
        let row = &self.term.grid()[Line(line)];
        (0..self.columns())
            .map(|column| {
                let cell = &row[Column(column)];
                let marks = cell.zerowidth().unwrap_or_default();
                cell.c.len_utf8() + marks.iter().map(|mark| mark.len_utf8()).sum::<usize>()
            })
            .sum()
    }

    /// The line the cursor stands in, as the screen shows it: the rows the
    /// pane width broke it into joined again, without trailing blanks. What
    /// a program in the pane would run on Enter, prompt included.
    ///
    /// Rather more than less (finding G15, measured on 24 December 2026,
    /// `docs/PROBE-RESULTS.md`): who draws a line says whether its rows are
    /// one, and not everybody does. So
    ///
    /// - a row that is filled to the last column counts as continued without
    ///   the mark too (a shell in tmux whose pane was made narrower leaves
    ///   none), on a line of its own: whether it goes on is not known. What
    ///   the user is asked about must not begin in the middle;
    /// - behind a continuation prompt ([`Terminal::continues`]) the lines
    ///   before it come along, also where nothing was typed behind it yet,
    ///   each on a line of its own, back to the one that began the command:
    ///   Enter runs all of them.
    ///
    /// What is shown too much is a full row of output right above a prompt.
    ///
    /// All of it together has one bound ([`MOST_ROWS`], [`MOST_BYTES`]; finding
    /// M8 of the review of 25 December 2026: a host could have some thousand
    /// rows put into one question). A line that goes on beyond it, or beyond
    /// [`MOST_LINES`] or the oldest row that is kept, begins with
    /// [`CUT_SHORT`]: whoever judges it has to know that not all was read.
    pub fn line_at_cursor(&self) -> String {
        let cursor = self.cursor().line;
        let bottom = self.screen_lines() as i32 - 1;
        let top = -(self.history_size() as i32);
        let mut room = LineRoom {
            rows: MOST_ROWS,
            bytes: MOST_BYTES,
            cut: false,
        };
        // The row of the cursor is there whatever it holds: a name in it is
        // refused, however long it is. But a cell takes any number of combining
        // characters, and a row beyond the bound says so and leaves room for no
        // other (finding M8.2 of the same review).
        if !room.takes(self, cursor) {
            (room.rows, room.bytes) = (0, 0);
        }
        let mut last = cursor;
        while last < bottom && self.row_wraps(last) && room.takes(self, last + 1) {
            last += 1;
        }
        // Each line with its first and its last row, the lowest first.
        let mut first = self.first_row_of(cursor, &mut room);
        let mut lines = vec![(first, last)];
        while !room.cut && self.continues(first) {
            // Nothing is above the top; rows that are gone may have been.
            if first <= top {
                room.cut = self.history_size() > 0;
                break;
            }
            if lines.len() > MOST_LINES {
                room.cut = true;
                break;
            }
            let above = first - 1;
            if !room.takes(self, above) {
                break;
            }
            first = self.first_row_of(above, &mut room);
            lines.push((first, above));
        }
        let mut text = String::new();
        if room.cut {
            text.push(CUT_SHORT);
        }
        for (number, (first, last)) in lines.iter().rev().enumerate() {
            if number > 0 {
                text.push('\n');
            }
            text.push_str(&self.joined(*first, *last));
        }
        text
    }

    /// Whether a line that begins in this row begins with what a shell of the
    /// Bourne family writes in front of every further line of a command
    /// (`PS2`, `> `). Read from the cells: the text of a row is without the
    /// blanks at its end, so of the prompt alone only `>` is left there, and
    /// the question then showed nothing of what Enter runs (finding M7 of the
    /// review of 25 December 2026).
    fn continues(&self, row: i32) -> bool {
        let cells = &self.term.grid()[Line(row)];
        cells[Column(0)].c == '>' && cells[Column(1)].c == ' '
    }

    /// The first row of the line this row belongs to, as far as there is room.
    fn first_row_of(&self, row: i32, room: &mut LineRoom) -> i32 {
        let top = -(self.history_size() as i32);
        let mut first = row;
        let mut unmarked = 0;
        while first > top {
            if !self.row_wraps(first - 1) {
                if !self.row_goes_on(first - 1) {
                    break;
                }
                if unmarked == MOST_LINES {
                    room.cut = true;
                    break;
                }
                unmarked += 1;
            }
            if !room.takes(self, first - 1) {
                break;
            }
            first -= 1;
        }
        first
    }

    /// Whether a row without the mark is filled to its last column with what
    /// may be the middle of a line. Not on the alternate screen, where a
    /// program draws whole rows, and not where the frame of a box ends.
    ///
    /// A frame is told by more than the last column, for anything may stand
    /// there in the middle of a command (finding M7 of the review of 25
    /// December 2026: `echo xy|` over `wc` was asked about as `wc`): the row
    /// begins with a box-drawing character too, and the row below it begins and
    /// ends with one in the same columns (finding M7.1 of the review of the
    /// fixes of that day: it was enough that the row below began with one). A
    /// pipe of ASCII is never one; a box drawn with them is shown whole.
    ///
    /// Limit (finding M7.2): where the blank between two words fell on the last
    /// column and the row has no mark, nothing tells it from a row that ends
    /// one column earlier, as output does all the time. It ends the line.
    fn row_goes_on(&self, row: i32) -> bool {
        if self.alternate_screen() {
            return false;
        }
        let last = self.columns() - 1;
        let Some(edge) = self.drawn_at(row, last) else {
            return false;
        };
        let begins = self.frame_begins(row);
        let boxed = draws_boxes(edge)
            && begins.is_some()
            && begins == self.frame_begins(row + 1)
            && self.drawn_at(row + 1, last).is_some_and(draws_boxes);
        !boxed
    }

    /// The character in this cell, or the wide one whose second half it is;
    /// `None` for a blank.
    fn drawn_at(&self, row: i32, column: usize) -> Option<char> {
        let cell = GridPoint::new(row, column);
        let text = self.text_between(cell, cell);
        text.chars().next().filter(|drawn| !drawn.is_whitespace())
    }

    /// The column of the first character of a row, if that is a box-drawing
    /// one. `None` for a row outside the grid.
    fn frame_begins(&self, row: i32) -> Option<usize> {
        let first = self
            .row_chars(row)
            .into_iter()
            .find(|cell| !cell.character.is_whitespace())?;
        draws_boxes(first.character).then_some(first.column)
    }

    /// These rows as one text: where they carry the mark as they are copied,
    /// and each on a line of its own where they do not, as the screen shows
    /// them.
    fn joined(&self, first: i32, last: i32) -> String {
        let end = self.columns() - 1;
        let mut line = String::new();
        let mut from = first;
        for row in first..=last {
            if row == last || !self.row_wraps(row) {
                let part = (GridPoint::new(from, 0), GridPoint::new(row, end));
                line.push_str(&self.text_between(part.0, part.1));
                if row < last {
                    line.push('\n');
                }
                from = row + 1;
            }
        }
        line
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
            text.extend(cell.zerowidth().unwrap_or_default());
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
                let kept = mimir_proto::cut::part(&text, line_start..)
                    .trim_end_matches(' ')
                    .len();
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
            for &character in cell.zerowidth().unwrap_or_default() {
                characters.push(RowChar {
                    column,
                    width,
                    character,
                });
            }
        }
        characters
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

    /// Which mouse events the program asked for and in which encoding;
    /// `encode_mouse` makes the reports from it.
    pub fn mouse_modes(&self) -> MouseModes {
        let mode = self.term.mode();
        // The library keeps at most one of the three set, and at most one
        // of the two encodings.
        let reporting = if mode.contains(TermMode::MOUSE_MOTION) {
            MouseReporting::Motion
        } else if mode.contains(TermMode::MOUSE_DRAG) {
            MouseReporting::Drag
        } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
            MouseReporting::Clicks
        } else {
            MouseReporting::Off
        };
        MouseModes {
            reporting,
            sgr: mode.contains(TermMode::SGR_MOUSE),
            utf8: mode.contains(TermMode::UTF8_MOUSE),
        }
    }

    /// Whether the program switched to the alternate screen, as full-screen
    /// programs do. That screen has no scrollback.
    pub fn alternate_screen(&self) -> bool {
        self.alternate_screen_active()
    }

    /// Whether the wheel is to reach a program on the alternate screen as
    /// the arrow keys Up and Down, where it did not take the mouse: xterm's
    /// mode 1007 ("alternateScroll"). The alternate screen has no scrollback
    /// to scroll, and a pager or an editor there moves with the arrows. The
    /// library starts with it set, as alacritty does; a program can turn it
    /// off with `CSI ? 1007 l`. On the normal screen it means nothing.
    pub fn alternate_scroll(&self) -> bool {
        self.term.mode().contains(TermMode::ALTERNATE_SCROLL)
    }
}

/// Whether a character draws lines and blocks (U+2500 to U+259F).
fn draws_boxes(character: char) -> bool {
    ('\u{2500}'..='\u{259f}').contains(&character)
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
