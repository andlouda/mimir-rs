//! The commands of one line in their order, each with the directory it runs
//! in (`docs/SPEC.md`, "Automodus eines Panes", "Ein `cd` am Anfang").
//!
//! A line that changes its directory was asked about whenever it wrote or
//! removed anything by a relative path: nobody knew where that lay. Read
//! are now the two forms that say it themselves: `cd ./src` and `cd` with
//! the whole path, to a directory below the floor. The floor moves along for
//! what stands behind it on this line, and for nothing else: before the next
//! line the system is asked again.
//!
//! - **`cd src` is not one of them.** With `CDPATH` set a shell looks for
//!   such a name elsewhere first, and nothing on the line says whether it is
//!   set.
//! - **Whether the `cd` worked nobody knows** (`cd ./x; rm -r y`). Where it
//!   did not, what follows runs in the directory before, which is the floor
//!   or below it as well. A path that climbs (`..`) is the one thing that
//!   leads to another place from there, so behind a `cd` it has no floor.
//! - **Every other change of the directory** (`pushd`, `cd -`, a `cd` in
//!   brackets, in a pipe, behind a word of the shell, or to any other place)
//!   leaves the whole line without a floor, as before.

use super::super::base_name;
use super::super::program::{read, walk, Command, CommandWord, End, Walk};
use super::ground::{targets, Target};

/// One command of a line.
pub(super) struct Step {
    pub(super) command: Command,
    pub(super) found: Walk,
    /// The directory "below" is counted from for it.
    pub(super) floor: Option<String>,
}

impl Step {
    pub(super) fn words(&self) -> Vec<&str> {
        self.command.words.iter().map(CommandWord::text).collect()
    }

    /// The names of the programs it runs, one behind the other.
    pub(super) fn programs(&self) -> impl Iterator<Item = &str> {
        self.found
            .programs
            .iter()
            .map(|at| base_name(self.command.words[*at].text()))
    }

    /// The command as it was written, redirections left out.
    pub(super) fn written(&self) -> String {
        let words: Vec<&str> = self.command.words.iter().map(CommandWord::raw).collect();
        words.join(" ")
    }

    /// Whether the command is its program and nothing else: no assignment,
    /// no word of the shell and no wrapper in front, not in brackets.
    pub(super) fn is_plain(&self) -> bool {
        self.command.depth == 0 && self.found.programs == [0] && self.found.lines.is_empty()
    }
}

/// A line, taken apart.
pub(super) struct Steps {
    pub(super) each: Vec<Step>,
    /// The lines inside its substitutions.
    pub(super) substitutions: Vec<String>,
    /// It has the patterns of a `case`, which are no commands and are not
    /// among [`Steps::each`].
    pub(super) has_patterns: bool,
    /// Every directory some part of it runs in; one `None` where none is
    /// known.
    pub(super) floors: Vec<Option<String>>,
    /// It changes its directory.
    pub(super) moves: bool,
}

/// Whether a program changes where the next command stands.
fn goes(program: &str) -> bool {
    matches!(program, "cd" | "pushd" | "popd" | "chdir")
}

/// Whether a word is a path written out plainly: nothing in it that some
/// shell reads as something else. Quotes may stand around it.
pub(super) fn is_plainly_written(raw: &str) -> bool {
    !raw.starts_with('=')
        && !raw.chars().any(|one| {
            matches!(
                one,
                '\\' | '$'
                    | '`'
                    | '('
                    | ')'
                    | '<'
                    | '>'
                    | '{'
                    | '}'
                    | '!'
                    | '^'
                    | '#'
                    | ';'
                    | '&'
                    | '|'
            ) || one.is_control()
        })
}

/// Where a `cd` leads that says so itself; `None` for any other change of
/// the directory.
fn named_directory(step: &Step) -> Option<&str> {
    let [program, directory] = step.command.words.as_slice() else {
        return None;
    };
    let is_alone = step.is_plain()
        && program.raw() == "cd"
        && !step.command.piped
        && matches!(step.command.end, End::And | End::Other);
    let (raw, text) = (directory.raw(), directory.text());
    let says_where = text.starts_with('/') || text.starts_with("./") || raw.starts_with("~/");
    let is_written = is_plainly_written(raw) && !raw.contains(['*', '?', '[']);
    (is_alone && says_where && is_written).then_some(text)
}

/// Whether a word names a place by climbing.
pub(super) fn climbs(word: &str) -> bool {
    word.contains("..")
}

impl Steps {
    /// `floor` is where the line begins.
    pub(super) fn of(text: &str, floor: Option<&str>, homes: &[&str]) -> Self {
        let (commands, substitutions) = read(text);
        let has_patterns = commands.iter().any(|command| command.pattern);
        let mut each: Vec<Step> = commands
            .into_iter()
            .filter(|command| !command.pattern)
            .map(|command| {
                let mut found = Walk::default();
                walk(&command.words, 0, &mut found);
                Step {
                    command,
                    found,
                    floor: None,
                }
            })
            .collect();
        let moves = each.iter().any(|step| step.programs().any(goes));
        let known = floor.and_then(|floor| set_floors(&mut each, floor, homes));
        if known.is_none() {
            for step in &mut each {
                step.floor = None;
            }
        }
        Self {
            each,
            substitutions,
            has_patterns,
            floors: known.unwrap_or_else(|| vec![None]),
            moves,
        }
    }

    /// The one floor of a line that stays where it is; `None` for a line
    /// that moves, and where none is known.
    pub(super) fn standing(&self) -> Option<&str> {
        let first = self.floors.first()?.as_deref();
        first.filter(|_| !self.moves)
    }
}

/// Gives each command its floor and says which there were; `None` where one
/// change of the directory leads nobody knows where, or out of the floor.
fn set_floors(each: &mut [Step], floor: &str, homes: &[&str]) -> Option<Vec<Option<String>>> {
    let mut here = floor.to_owned();
    let mut floors = vec![Some(here.clone())];
    let mut has_moved = false;
    for step in each {
        let is_loose = has_moved && step.command.words.iter().any(|word| climbs(word.text()));
        step.floor = (!is_loose).then(|| here.clone());
        if !step.programs().any(goes) {
            continue;
        }
        let directory = named_directory(step).filter(|directory| !climbs(directory))?;
        match targets(directory, Some(&here), homes).as_slice() {
            [Target::Floor] => {}
            [Target::Below(below)] => {
                here = format!("{here}/{below}");
                floors.push(Some(here.clone()));
            }
            _ => return None,
        }
        has_moved = true;
    }
    Some(floors)
}
