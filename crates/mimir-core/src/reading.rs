//! Reading a pane in pieces (`docs/SPEC.md`, "Begrenztes Lesen mit
//! `read_pane`"): the last so many lines, or what came after a marker of
//! an earlier answer.
//!
//! The piece is cut on lines with lasting row numbers, here in the core and
//! not on text. Private keys are found on the whole text the pane keeps
//! before anything is cut: a piece that starts, ends or lies wholly inside
//! a key shows none of it. The gate hides keys once more on the text it
//! passes on (`command::hide_private_keys`), as a second layer.

use mimir_proto::ReadScope;
use mimir_term::{NumberedLine, Terminal};

use crate::command::{hide_private_keys, mark_private_keys, KeyMark, KEY_HIDDEN};

/// A marker holds the numbering of the rows above these bits and the row
/// below them: a marker from before the rows got new numbers is known as
/// such.
const ROW_BITS: u32 = 48;
const ROW_MASK: u64 = (1 << ROW_BITS) - 1;

/// What a read gives.
#[derive(Clone, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    /// False if a part of what was asked for was left out.
    pub complete: bool,
    /// What to give as `since` to read what comes after this; `None` where
    /// rows have no lasting numbers.
    pub marker: Option<u64>,
    /// How many cells of the lines of this piece hold something that is
    /// not in `text` because the screen does not show it (docs/SPEC.md,
    /// "Kopiert und gelesen wird, was zu sehen ist"). The number, never
    /// what it is.
    pub blanked: usize,
}

impl std::fmt::Debug for Piece {
    /// Says how much text there is, not what it is.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Piece")
            .field("bytes", &self.text.len())
            .field("complete", &self.complete)
            .field("marker", &self.marker)
            .field("blanked", &self.blanked)
            .finish()
    }
}

/// The lines a read is cut from.
pub struct Rows<'a> {
    /// Every line the pane keeps, oldest first: where keys are looked for.
    pub kept: &'a [NumberedLine],
    /// The lines of the part asked for, oldest first: all of `kept` for the
    /// scrollback, those of the screen for the screen.
    pub part: &'a [NumberedLine],
    /// The lasting number of the first row the part covers.
    pub start: u64,
    /// The marker of this state of the pane: where the next read with
    /// `since` starts. `None` where rows have no lasting numbers.
    pub marker: Option<u64>,
}

/// Makes a marker from the numbering of the rows and a row.
pub fn marker_at(numbering: u32, row: u64) -> u64 {
    ((u64::from(numbering) & 0xFFFF) << ROW_BITS) | (row & ROW_MASK)
}

/// Reads the part `scope` of a terminal, cut by `lines` and `since`.
/// Nothing of a time the pane was isolated, nor of before it
/// ([`Terminal::close_to_clients`]): the piece is not complete then.
pub fn read(
    terminal: &Terminal,
    scope: ReadScope,
    lines: Option<u32>,
    since: Option<u64>,
) -> Piece {
    let kept = terminal.numbered_lines(-(terminal.history_size() as i32));
    // The rows of the alternate screen are not numbered for long.
    let marker = (!terminal.alternate_screen())
        .then(|| marker_at(terminal.numbering(), terminal.screen_line_start()));
    let screen;
    let (part, start) = match scope {
        ReadScope::All => (&kept[..], terminal.oldest_row()),
        ReadScope::Screen => {
            screen = terminal.numbered_lines(0);
            (&screen[..], terminal.screen_line_start())
        }
    };
    let Some(open) = terminal.open_to_clients() else {
        return Piece {
            text: String::new(),
            complete: false,
            marker: None,
            blanked: 0,
        };
    };
    // Only lines that are open from their first row on.
    let first = part.partition_point(|line| line.row < open);
    let rows = Rows {
        kept: &kept,
        part: &part[first..],
        start: start.max(open),
        marker,
    };
    let mut piece = cut(&rows, lines, since);
    // A read from a marker behind the closed rows misses none of them.
    if since.is_none() && open > start {
        piece.complete = false;
    }
    piece
}

/// Cuts a piece out of `rows.part`: what comes after the marker `since`,
/// and of that the last `lines` lines. Lines inside a private key are one
/// hint per key, and a piece that starts inside a key starts with the hint.
pub fn cut(rows: &Rows, lines: Option<u32>, since: Option<u64>) -> Piece {
    let mut complete = true;
    let mut first = 0;
    if let (Some(since), Some(now)) = (since, rows.marker) {
        match since_row(since, now) {
            Some(row) => {
                // Rows between the marker and the part were left out: gone
                // from the scrollback, or not asked for.
                if row < rows.start {
                    complete = false;
                }
                // From the line the marker's row is part of.
                first = rows
                    .part
                    .partition_point(|line| line.row + line.rows <= row);
            }
            // A marker this pane never gave in its present numbering: the
            // whole part, and the client is told it cannot go by it.
            None => complete = false,
        }
    }
    if let Some(lines) = lines {
        let lines = lines as usize;
        if rows.part.len() - first > lines {
            first = rows.part.len() - lines;
            complete = false;
        }
    }
    Piece {
        text: shown(rows, first),
        complete,
        marker: rows.marker,
        blanked: rows.part[first..].iter().map(|line| line.blanked).sum(),
    }
}

/// The row of a marker if this state of the pane can have given it: rows
/// numbered the same way, and not after the marker of now.
fn since_row(since: u64, now: u64) -> Option<u64> {
    (since >> ROW_BITS == now >> ROW_BITS && since <= now).then_some(since & ROW_MASK)
}

/// The text of `rows.part` from the line `first` on, with the lines of
/// private keys replaced.
fn shown(rows: &Rows, first: usize) -> String {
    let texts: Vec<&str> = rows.kept.iter().map(|line| line.text.as_str()).collect();
    let marks = mark_private_keys(&texts);
    let mut out: Vec<&str> = Vec::new();
    let mut hiding = false;
    for line in &rows.part[first..] {
        match mark_of(rows.kept, &marks, line) {
            KeyMark::Shown => {
                out.push(&line.text);
                hiding = false;
            }
            KeyMark::First => {
                out.push(KEY_HIDDEN);
                hiding = true;
            }
            // Inside a key the piece starts with the hint.
            KeyMark::Inside if !hiding => {
                out.push(KEY_HIDDEN);
                hiding = true;
            }
            KeyMark::Inside => {}
        }
    }
    out.join("\n")
}

/// The mark of a line of the part, from the kept line it is (a part of). A
/// line that is in no kept line is hidden: nothing is shown that was not
/// looked at.
fn mark_of(kept: &[NumberedLine], marks: &[KeyMark], line: &NumberedLine) -> KeyMark {
    let after = kept.partition_point(|other| other.row <= line.row);
    let Some(at) = after.checked_sub(1) else {
        return KeyMark::Inside;
    };
    let whole = &kept[at];
    if line.row >= whole.row + whole.rows {
        return KeyMark::Inside;
    }
    match marks[at] {
        // Only the start of the line starts the hidden block.
        KeyMark::First if line.row != whole.row => KeyMark::Inside,
        mark => mark,
    }
}

/// The last `lines` lines of a text that has no lasting row numbers (the
/// output of the last command), with private keys hidden on the whole text
/// before it is cut. Returns the text and whether all of it is there.
pub fn last_lines(text: &str, lines: Option<u32>) -> (String, bool) {
    let (text, _) = hide_private_keys(text);
    let Some(lines) = lines else {
        return (text, true);
    };
    let all: Vec<&str> = text.split('\n').collect();
    let lines = lines as usize;
    if all.len() <= lines {
        return (text, true);
    }
    (all[all.len() - lines..].join("\n"), false)
}
