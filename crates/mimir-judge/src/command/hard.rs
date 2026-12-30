//! The hard list: what is asked about also where the user lets everything
//! else run unasked in a pane (`docs/SPEC.md`, "Automodus eines Panes").
//!
//! Auto mode lifts the question for commands that reach another machine,
//! for compound ones and for an `rm` alone on its line that stays below the
//! directory the shell is known to stand in. What stays is said here, in the
//! judge, so the gate, the hook and the page read one list and no pane mode
//! can take an entry off it:
//!
//! - every fixed pattern ([`Pattern::ALL`]) and every pattern of the user's
//!   own;
//! - every `rm` that is not that one ([`rm_is_wide`]);
//! - what [`programs`] finds: more programs for disks, other users, jobs
//!   that go on, containers with a part of the machine, trees and files
//!   changed outside the directory or at a place nobody can name;
//! - a line that is not at its end ([`unfinished`]).
//!
//! It is a list for auto mode alone. Nothing here changes what is asked
//! about in any other pane or by the checking hook: there all of it asks
//! already, or is asked about as "not simple", or was never a danger.
//!
//! A command that names SSH files or Mimir's directories is refused before
//! any of this is asked, in every mode.
//!
//! The judge reads the words of a command line. It does not look at the
//! disk and does not run the shell. No list of words is a wall against a
//! program that runs with the user's rights; the box of a pane is.

use super::{judge_at, judge_shown, Danger};
use crate::limits::Limit;

mod ground;
mod programs;
mod remove;
mod unfinished;
mod writes;

pub use ground::Ground;
pub use remove::rm_is_wide;

/// Why a command is asked about also in auto mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HardLimit {
    /// It names SSH files or Mimir's directories: refused in every mode.
    Refused,
    /// One of the fixed patterns or one of the user's own.
    Danger(Danger),
    /// An `rm` that is not alone on its line.
    RemoveInCompound,
    /// `rm` whose words do not stay below the directory it runs in, or
    /// where that directory is not known.
    RemoveWide,
    /// A disk, a file system, a device, what is mounted.
    Disk,
    /// Another user, or out of reach of the pane.
    OtherUser,
    /// It goes on after auto mode has ended.
    Lasts,
    /// A container with a part of this machine, or with its rights.
    Container,
    /// A directory of the system is changed.
    SystemPath,
    /// A file every later shell or login runs is changed.
    StartupFile,
    /// It overwrites, moves or deletes something at a place outside, or at
    /// one that is not written out.
    Overwrites,
    /// It walks a tree at a place nobody can name.
    WalksTree,
    /// A relative path that can lead into Mimir's directories.
    OwnNames,
    /// Processes nobody named one by one, or those that hold the panes.
    Processes,
    /// The line waits for more.
    Unfinished,
    /// It could not be read to its end.
    Unread,
}

impl HardLimit {
    /// One fixed word for it.
    pub fn word(&self) -> &'static str {
        match self {
            HardLimit::Refused => "refused",
            HardLimit::Danger(danger) => danger.word(),
            HardLimit::RemoveInCompound => "rm_compound",
            HardLimit::RemoveWide => "rm_wide",
            HardLimit::Disk => "disk",
            HardLimit::OtherUser => "other_user",
            HardLimit::Lasts => "lasts",
            HardLimit::Container => "container",
            HardLimit::SystemPath => "system_path",
            HardLimit::StartupFile => "startup_file",
            HardLimit::Overwrites => "overwrites",
            HardLimit::WalksTree => "walks_tree",
            HardLimit::OwnNames => "own_names",
            HardLimit::Processes => "processes",
            HardLimit::Unfinished => "unfinished",
            HardLimit::Unread => "unread",
        }
    }
}

impl Danger {
    /// Whether auto mode leaves this danger asked by itself. `rm` and
    /// reaching another machine are the two it can lift; whether it lifts
    /// an `rm` the whole line says ([`auto_limits`]).
    pub fn is_hard(&self) -> bool {
        match self {
            Danger::Remove | Danger::Remote => false,
            Danger::Pattern(_) | Danger::Own(_) => true,
        }
    }
}

/// Everything of the hard list in a command line, each once. Empty: a pane
/// in auto mode lets it run without a question.
///
/// `own` are the user's own patterns, `ground` says where it stands.
pub fn auto_limits(command: &str, own: &[Vec<String>], ground: &Ground) -> Vec<HardLimit> {
    if command.len() > Limit::Field.bound() {
        return vec![HardLimit::Unread];
    }
    let judgment = judge_at(command, own, &ground.place);
    if judgment.refused {
        return vec![HardLimit::Refused];
    }
    let floor = ground.floor();
    let floor = floor.as_deref();
    let homes = ground.place.homes;
    let mut hard: Vec<HardLimit> = judgment
        .dangers
        .iter()
        .filter(|danger| danger.is_hard())
        .cloned()
        .map(HardLimit::Danger)
        .collect();
    if judgment.dangers.contains(&Danger::Remove) {
        // Alone on the line, and the program itself: whatever else runs one
        // (`ssh host 'rm …'`, `sh -c`, `xargs`) also decides where.
        if judgment.compound || !remove::is_rm(&judgment.words) {
            hard.push(HardLimit::RemoveInCompound);
        } else if rm_is_wide(&judgment.words[1..], floor, homes) {
            hard.push(HardLimit::RemoveWide);
        }
    }
    if !judgment.compound && judgment.words.is_empty() {
        hard.push(HardLimit::Unread);
    }
    if unfinished::is_unfinished(command) {
        hard.push(HardLimit::Unfinished);
    }
    if defines_a_function(command) {
        hard.push(HardLimit::Lasts);
    }
    let mut look = programs::Look::new(homes);
    look.line(command, floor, 0);
    hard.append(&mut look.hard);
    each_once(hard)
}

/// The same for a line as it stands on the screen, before Enter is sent to
/// it. Where the prompt ends nobody says, so every word is tried as the
/// beginning of the command, as [`judge_shown`] does, and what asks in one
/// reading asks. Any `rm` asks, and so does a variable, a substitution or a
/// wildcard anywhere: what runs then is not on the screen. So does a line of
/// more than one row, where nobody says whether the rows belong together.
pub fn auto_limits_shown(line: &str, own: &[Vec<String>], ground: &Ground) -> Vec<HardLimit> {
    let judgment = judge_shown(line, own);
    if judgment.refused {
        return vec![HardLimit::Refused];
    }
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.is_empty() || line.contains('\n') || tokens.len() > SHOWN_WORDS {
        return vec![HardLimit::Unread];
    }
    let mut hard: Vec<HardLimit> = judgment
        .dangers
        .iter()
        .filter(|danger| **danger != Danger::Remote)
        .cloned()
        .map(HardLimit::Danger)
        .collect();
    if tokens.iter().any(|token| is_not_written_out(token)) {
        hard.push(HardLimit::Unread);
    }
    if unfinished::is_unfinished(line) {
        hard.push(HardLimit::Unfinished);
    }
    if defines_a_function(line) {
        hard.push(HardLimit::Lasts);
    }
    let floor = ground.floor();
    let mut look = programs::Look::new(ground.place.homes);
    for start in 0..tokens.len() {
        let rest = tokens[start..].join(" ");
        if judge_at(&rest, own, &ground.place).refused {
            return vec![HardLimit::Refused];
        }
        look.line(&rest, floor.as_deref(), 0);
    }
    hard.append(&mut look.hard);
    each_once(hard)
}

/// How many words of a line on the screen are tried; one with more asks.
const SHOWN_WORDS: usize = 64;

/// Whether a word of a line on the screen stands for something else than
/// itself. A `$` alone or at the end of a word is a prompt.
fn is_not_written_out(token: &str) -> bool {
    let behind_dollar = |(at, _): (usize, &str)| {
        token[at + 1..].starts_with(|next: char| {
            next.is_alphanumeric() || matches!(next, '_' | '{' | '(' | '\'' | '"' | '@' | '*' | '!')
        })
    };
    token.match_indices('$').any(behind_dollar)
        || token.contains(['`', '\\', '*', '?', '{'])
        || (token.contains('[') && token.contains(']'))
}

/// Whether a line gives a name to commands of its own: what later commands
/// of the same shell do is then not in their words.
fn defines_a_function(text: &str) -> bool {
    let compact: String = text.chars().filter(|one| !one.is_whitespace()).collect();
    compact.contains("(){") || compact.contains("()(")
}

fn each_once(found: Vec<HardLimit>) -> Vec<HardLimit> {
    let mut once: Vec<HardLimit> = Vec::new();
    for limit in found {
        if !once.contains(&limit) {
            once.push(limit);
        }
    }
    once
}
