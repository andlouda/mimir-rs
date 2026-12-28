//! Terminal state: grid, scrollback and the text extraction behind copying.

use std::collections::VecDeque;
use std::time::Instant;

use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{ClipboardType, Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{self, Processor};

use crate::guard::{Guard, Titles};
use crate::limits::{MAX_MARKS, MAX_UPDATE_WORK};
use crate::mouse::{MouseModes, MouseReporting};
use crate::palette::{default_color, Rgb, COLOR_COUNT};
use crate::requests::{is_known_answer, Requests};
use crate::selection::GridPoint;
use crate::sieve::{len_without_partial_character, Limits, Part, Sieve, Sign};
use crate::Mark;

mod cells;

pub use cells::Copied;

/// Rows the grid may hold beyond the scrollback the owner asked for, until
/// the next look at it.
const HISTORY_SLACK: usize = 4096;
/// Output goes to the parser in pieces of this size. A piece of ordinary
/// output cannot scroll more rows than the slack above; where one full of
/// repeats does, the rows count as lost (`settle_history`).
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
    /// [`crate::links::MAX_ADDRESS_BYTES`]: it can be no address, and it is not copied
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
    /// How many cells of it hold something that is not in `text`, because
    /// it is not to be seen ([`Copied::blanked`]).
    pub blanked: usize,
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
    /// How many of its cells hold something that is not in `text`,
    /// because it is not to be seen ([`Copied::blanked`]).
    pub blanked: usize,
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
    /// Looks at the output before the parser gets it.
    sieve: Sieve,
    /// What is known of the titles the library keeps.
    titles: Titles,
    /// What an open synchronized update holds back costs the grid beyond
    /// its bytes, in cells.
    sync_work: usize,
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
    /// The picture of the pane is being rebuilt ([`Mark::PictureBegins`]).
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
        // The guard keeps no more than so many combining characters in a cell
        // and drops the rest: a cell that is full may stand for more than it
        // holds, and Enter runs all of it.
        if terminal.may_lack_marks(row) {
            self.cut = true;
            return false;
        }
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
            sieve: Sieve::default(),
            titles: Titles::default(),
            sync_work: 0,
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
        // Also a row that holds nothing but what is not to be seen.
        let empty = |line: i32| self.row_holds_nothing(line);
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

    /// When an open synchronized update is to be ended, because the
    /// program did not end it. Only the owner of the pane goes by this
    /// clock: it ends the update with [`Mark::UpdateEnds`] and hands every
    /// other grid of the same output the same mark at the same place.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// Shows what an open synchronized update held back: the same as
    /// [`Mark::UpdateEnds`].
    pub fn end_sync_update(&mut self) -> Vec<TerminalEvent> {
        self.mark(Mark::UpdateEnds)
    }

    /// Takes what Mimir says about the output at this place of it. There
    /// is one way to apply a mark, for the grid of the pane's owner and
    /// for every copy: the same marks at the same places between the same
    /// output leave the same grid. Returns what the program asked for in
    /// output that the mark let through.
    ///
    /// A mark is no output and reaches no parser: a sequence the program
    /// has begun stays begun, in every grid alike (finding TB-1 of the
    /// review of this branch: as bytes, the mark ended such a sequence in
    /// the copy and not in the owner's grid).
    pub fn mark(&mut self, mark: Mark) -> Vec<TerminalEvent> {
        match mark {
            Mark::PictureBegins => self.picture = true,
            Mark::PictureEnds => {
                self.picture = false;
                if self.closed.is_some() {
                    self.close_to_clients();
                }
            }
            Mark::UpdateEnds => {
                if self.sync_update_pending() {
                    self.stop_sync();
                }
            }
        }
        self.take_events()
    }

    /// Lets the parser read what an open synchronized update held back.
    fn stop_sync(&mut self) {
        let mut guard = Guard::new(&mut self.term, &mut self.titles);
        self.parser.stop_sync(&mut guard);
        self.sync_work = 0;
        self.settle_history();
    }

    /// How much an open synchronized update holds back: the bytes the
    /// library keeps for it, and what they cost beyond that.
    fn held_back(&self) -> usize {
        self.parser
            .sync_bytes_count()
            .saturating_add(self.sync_work)
    }

    /// Ends a synchronized update that holds back more than
    /// [`MAX_UPDATE_WORK`]. The library would let it hold 2 MiB and then carry all of it
    /// out in one go, past every slice (finding TB-5 of the review of this
    /// branch: about 300 000 screens in one call). Where that is depends
    /// on the output alone, to the byte (`parse` sees to that), so every
    /// grid that is fed the same output ends the update at the same place.
    fn end_overdue_update(&mut self) {
        if self.sync_update_pending() && self.held_back() > MAX_UPDATE_WORK {
            self.stop_sync();
        }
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

    /// Hands output to the parser by way of the sieve, which leaves out what
    /// goes beyond the limits of `crate::limits` and says where the program
    /// erases the screen or the scrollback.
    fn advance(&mut self, bytes: &[u8]) {
        // By the size of the grid alone: every grid of a pane sieves alike.
        let limits = Limits::of_grid(self.columns(), self.screen_lines());
        // Out of the terminal for as long as it hands parts back to it.
        let mut sieve = std::mem::take(&mut self.sieve);
        sieve.feed(bytes, limits, &mut |part| self.take_part(part));
        self.sieve = sieve;
    }

    /// Takes a part of the output from the sieve.
    fn take_part(&mut self, part: Part<'_>) {
        let (sign, last) = match part {
            Part::Bytes(bytes) => return self.parse(bytes),
            // It stands right behind the sequence that costs it, so
            // whether that sequence is held back is known here.
            Part::Cost(cells) => {
                if self.sync_update_pending() {
                    self.sync_work = self.sync_work.saturating_add(cells);
                    self.end_overdue_update();
                }
                return;
            }
            Part::Ends(Sign::UpdateBegins, last) => {
                // What an update holds back is counted from where it
                // begins; one that is begun again goes on counting.
                let begins = !self.sync_update_pending();
                self.parse(&[last]);
                if begins {
                    self.sync_work = 0;
                }
                return;
            }
            Part::Ends(sign, last) => (sign, [last]),
        };
        // Asked before the parser acts: the look at the scrollback after
        // it forgets the commands already.
        let was_running = !self.commands.is_empty();
        // The grid has to be in the state right after the sequence.
        self.parse(&last);
        match sign {
            Sign::ScreenErased => self.screen_erased(),
            Sign::ScrollbackErased => self.scrollback_erased(was_running),
            // Taken above.
            Sign::UpdateBegins => {}
        }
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

    /// Hands `bytes` to the parser in pieces, with a look at the scrollback
    /// after each. A piece never ends inside a character: the parser would
    /// lose one there (tests/split_feed.rs). Between the parser and the grid
    /// stands the guard with its limits.
    fn parse(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while !rest.is_empty() {
            let mut length = rest.len().min(PARSE_PIECE);
            if self.sync_update_pending() {
                // No more than brings what the update holds back just
                // over its limit, and on to the end of a character: so the
                // update is ended at a place the output alone decides.
                let room = MAX_UPDATE_WORK.saturating_sub(self.held_back());
                length = length.min(room + 1);
                while length < rest.len() && (0x80..=0xBF).contains(&rest[length]) {
                    length += 1;
                }
            } else if length < rest.len() {
                match len_without_partial_character(&rest[..length]) {
                    // Nothing but the start of a character: not text at all.
                    0 => {}
                    whole => length = whole,
                }
            }
            let mut guard = Guard::new(&mut self.term, &mut self.titles);
            self.parser.advance(&mut guard, &rest[..length]);
            self.settle_history();
            self.end_overdue_update();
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
            let copied =
                self.copy_between(GridPoint::new(start, 0), GridPoint::new(end, last_column));
            lines.push(NumberedLine {
                row: self.row_number(start),
                rows: (end - start + 1) as u64,
                text: copied.text,
                blanked: copied.blanked,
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
                let copied = self.copy_between(
                    GridPoint::new(self.line_of(start) as i32, 0),
                    GridPoint::new(self.line_of(end - 1) as i32, last_column),
                );
                let text = copied.text.trim_end_matches('\n');
                if !text.trim().is_empty() {
                    return Some(CommandOutput {
                        text: text.to_owned(),
                        complete,
                        blanked: copied.blanked,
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
                Event::PtyWrite(text) => answer(text),
                // Cut where it was set and where it was reported.
                Event::Title(title) => Some(TerminalEvent::Title(Some(title))),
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
                    answer(format(color))
                }
                Event::TextAreaSizeRequest(format) => {
                    let size = WindowSize {
                        num_lines: self.screen_lines() as u16,
                        num_cols: self.columns() as u16,
                        cell_width: self.cell_size.0,
                        cell_height: self.cell_size.1,
                    };
                    answer(format(size))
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

    /// The same with everything the cells hold, seen or not.
    fn raw_row_text(&self, line: i32) -> String {
        let end = self.columns() - 1;
        self.raw_text_between(GridPoint::new(line, 0), GridPoint::new(line, end))
    }

    /// The most bytes a row adds to a line of several rows. A row that goes on
    /// in the next one keeps the blanks at its end there, so all of its cells
    /// count (finding M8.1 of the review of the fixes of 25 December 2026: rows
    /// of one letter and 999 blanks counted two bytes each).
    fn row_bytes(&self, line: i32) -> usize {
        if !self.row_wraps(line) {
            return self.raw_row_text(line).len();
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

    /// Whether a cell of this row holds as many combining characters as a cell
    /// may ([`MAX_MARKS`]).
    fn may_lack_marks(&self, line: i32) -> bool {
        let row = &self.term.grid()[Line(line)];
        (0..self.columns()).any(|column| {
            let marks = row[Column(column)].zerowidth().unwrap_or_default();
            marks.len() >= MAX_MARKS
        })
    }

    /// The line the cursor stands in, as the screen shows it: the rows the
    /// pane width broke it into joined again, without trailing blanks. What
    /// a program in the pane would run on Enter, prompt included.
    ///
    /// With everything the cells hold, also what a program conceals there: the
    /// core judges a command by this line, and the user is asked about it, and
    /// neither must overlook a part of it.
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
        let text = self.raw_text_between(cell, cell);
        text.chars().next().filter(|drawn| !drawn.is_whitespace())
    }

    /// The column of the first character of a row, if that is a box-drawing
    /// one that is to be seen: a concealed one frames nothing, and neither does
    /// one with something concealed before it. `None` for a row outside the
    /// grid.
    fn frame_begins(&self, row: i32) -> Option<usize> {
        let column = self.row_chars(row).into_iter().find_map(|cell| {
            let drawn = cell.character;
            (!drawn.is_whitespace()).then_some((cell.column, drawn))
        });
        let (column, first) = column?;
        let cells = &self.term.grid()[Line(row)];
        let nothing_before = (0..column).all(|before| cells[Column(before)].c.is_whitespace());
        (nothing_before && draws_boxes(first)).then_some(column)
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
                line.push_str(&self.raw_text_between(part.0, part.1));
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

/// An answer to a query of the program, if it is one a terminal gives
/// (`is_known_answer`); anything else is not sent.
fn answer(text: String) -> Option<TerminalEvent> {
    is_known_answer(text.as_bytes()).then(|| TerminalEvent::Reply(text.into_bytes()))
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
