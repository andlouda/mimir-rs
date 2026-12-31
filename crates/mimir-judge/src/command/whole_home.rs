//! A command that takes a whole home (finding L8 of the third review of
//! the judge; the owner's answer of 24 December 2026: "ja das ganze
//! homeverzeichnis soll gesichert behandelt werden"; `docs/SPEC.md`, "Das
//! Heimatverzeichnis als Ganzes").
//!
//! `tar czf x ~`, `cp -a ~/. x`, `cd ~ && tar cf x .` and `rg KEY` from a
//! home name nothing that is protected and take `~/.ssh` with them. The
//! home is a directory above protected files like `~/.local/share`, and the
//! same programs are asked about for it, by the same rule
//! ([`super::Pattern::OwnDirectory`], [`recurses`]). So is every directory
//! above a home: `/`, `/home`, and those above the home the account database
//! names (the owner, the same day: "komplett / oder ~ soll auf jeden fall
//! nachgefragt wreden"; [`holds_a_home`]). That an option keeps the program
//! on one file system changes nothing.
//!
//! Two things are read more closely than for the directories of the user's
//! data, because a home is where people work:
//!
//! - **The program and its words**, as [`super::program`] reads them, and
//!   not every word tried as a program: `git commit -m "mv everything to
//!   ~"` takes nothing. What a variable holds is not made up: read as if it
//!   were empty, `cp -r src ~/$name` would name the home.
//! - **Where a command stands.** Everything below a home stays as it was, so
//!   a program that stands in one is asked about only where it is given no
//!   place of its own ([`operands`]), and a `cd` that is followed by `&&`
//!   replaces the directory ([`stands_after`]): `cd project && rg x` from a
//!   home searches the project. Behind a `;` the `cd` may have failed, and
//!   both hold. What changes the directory in parentheses holds in them.
//!
//! `rm` of everything in a home is `rm` of the home: `rm -rf ~/*`, `cd ~ &&
//! rm -rf *` ([`what_holds_it_all`]). The usual entry of the hook asks about
//! every `rm` anyway; this holds where it decides nothing but a bar list the
//! user took `rm` from ("fragt immer, wenn ganz `/` oder `~` gemeint ist").
//!
//! The scripts of the checking hook on a host read the same way (`wt`, `op`,
//! `cg`, called from `sj`); the lists `whole_home` and `not_whole_home` of
//! `ssh_file_forms.json` hold the three readers against each other.

use super::own_directory::{holds_a_home, recurses, with_value, written_out, Behind};
use super::place::{self, is_a_number, normal, Place, DIRECTORY_OPTIONS, MAX_BASES};
use super::program::{read, walk, CommandWord, End, Walk, Word};
use super::{base_name, MAX_DEPTH};

/// How many commands and nested lines are followed; a command beyond it is
/// unreadable, which is asked about by itself.
const MAX_COMMANDS: usize = 4096;

/// How a program that reads the directory it stands in, where it is given
/// no other, takes its words.
struct Reads {
    names: &'static [&'static str],
    /// Its short options with a value.
    values: &'static str,
    /// Those that give the pattern, so that no word is one.
    patterns: &'static str,
    /// Whether its first word is a pattern.
    pattern_first: bool,
}

const fn reads(
    names: &'static [&'static str],
    values: &'static str,
    patterns: &'static str,
    pattern_first: bool,
) -> Reads {
    Reads {
        names,
        values,
        patterns,
        pattern_first,
    }
}

/// `find` is read by itself ([`operands`]). The scripts: `WD`, `WN`.
const READS_WHERE_IT_STANDS: [Reads; 8] = [
    reads(&["du"], "dtBX", "", false),
    reads(&["tree"], "LIPHTo", "", false),
    reads(&["ls", "dir", "vdir"], "IwT", "", false),
    reads(
        &["grep", "egrep", "fgrep", "zgrep", "rgrep"],
        "efmABCdD",
        "ef",
        true,
    ),
    reads(&["rg"], "efgtTmABCjMrdE", "ef", true),
    reads(&["ag"], "ABCmGgp", "g", true),
    reads(&["ack"], "ABCmg", "fg", true),
    reads(&["fd", "fdfind"], "eEtdcjS", "", true),
];

/// Long options of these programs whose value can be the next word. The
/// scripts: `WL`.
const LONG_WITH_VALUE: [&str; 20] = [
    "--type",
    "--type-not",
    "--glob",
    "--iglob",
    "--max-depth",
    "--context",
    "--after-context",
    "--before-context",
    "--max-count",
    "--include",
    "--exclude",
    "--exclude-dir",
    "--ignore",
    "--threads",
    "--extension",
    "--sort",
    "--replace",
    "--encoding",
    "--regexp",
    "--file",
];

/// Long options whose value is a place to look in. The scripts: `WP`.
const LONG_WITH_PLACE: [&str; 2] = ["--search-path", "--base-directory"];

/// The words behind a program that can name a place, by their positions,
/// and whether it takes the directory it stands in because none does. The
/// scripts: `op`.
pub(super) fn operands(program: &str, words: &[&str]) -> (Vec<usize>, bool) {
    let count = words.len();
    if program == "find" {
        // The places stand in front of the first test.
        let mut from = 0;
        while let Some(option) = words.get(from) {
            let level = option
                .strip_prefix("-O")
                .is_some_and(|level| level.bytes().all(|byte| byte.is_ascii_digit()));
            from += match *option {
                "-D" => 2,
                "-H" | "-L" | "-P" => 1,
                _ if level => 1,
                _ => break,
            };
        }
        let from = from.min(count);
        let to = words[from..]
            .iter()
            .position(|word| word.starts_with(['-', '(', ')', '!']))
            .map_or(count, |test| from + test);
        return ((from..to).collect(), from == to);
    }
    // What is left out is not taken: `--exclude=/home`, `--exclude /home`.
    let named = |at: &usize| {
        let behind_one = at
            .checked_sub(1)
            .is_some_and(|before| matches!(words[before], "--exclude" | "--exclude-dir"));
        !leaves_out(words[*at]) && !behind_one
    };
    if matches!(program, "mv" | "ln") {
        // Into a home (`mv a.txt ~/`) takes nothing out of it, and what
        // lands there is named.
        let plain: Vec<usize> = (0..count)
            .filter(|at| !words[*at].starts_with('-'))
            .collect();
        let target = plain
            .last()
            .copied()
            .filter(|last| plain.len() > 1 && last + 1 == count);
        return (
            (0..count)
                .filter(|at| Some(*at) != target && named(at))
                .collect(),
            false,
        );
    }
    let Some(reads) = READS_WHERE_IT_STANDS
        .iter()
        .find(|reads| reads.names.contains(&program))
    else {
        return ((0..count).filter(named).collect(), false);
    };
    let mut pattern_first = reads.pattern_first;
    // An option names where to look.
    let mut told = false;
    let mut plain = Vec::new();
    let mut by_option = Vec::new();
    let mut at = 0;
    while at < count {
        let word = words[at];
        at += 1;
        if word == "--" {
            plain.extend(at..count);
            break;
        }
        // What `fd` runs for each file it finds.
        if reads.names.contains(&"fd") && matches!(word, "-x" | "-X" | "--exec" | "--exec-batch") {
            break;
        }
        if word.starts_with("--") {
            let name = word.split('=').next().unwrap_or(word);
            let glued = name != word;
            let gives_pattern = matches!(
                name,
                "--reg" | "--rege" | "--regex" | "--regexp" | "--file" | "--files"
            );
            let gives_place = LONG_WITH_PLACE.contains(&name);
            let has_value = LONG_WITH_VALUE.contains(&name);
            if gives_pattern {
                pattern_first = false;
            }
            if gives_place {
                told = true;
                by_option.push(if glued { at - 1 } else { at });
            } else if glued && !gives_pattern && !has_value && !leaves_out(word) {
                by_option.push(at - 1);
            }
            if !glued && (has_value || gives_place || (gives_pattern && name != "--files")) {
                at += 1;
            }
        } else if word.len() > 1 && word.starts_with('-') {
            for (offset, option) in word.char_indices().skip(1) {
                if reads.patterns.contains(option) {
                    pattern_first = false;
                }
                if reads.values.contains(option) {
                    if offset + option.len_utf8() == word.len() {
                        at += 1;
                    }
                    break;
                }
            }
        } else {
            plain.push(at - 1);
        }
    }
    // A pattern is no place: `rg /home` looks for a text.
    let pattern = usize::from(pattern_first);
    let alone = !told && plain.len() <= pattern;
    by_option.extend(plain.into_iter().skip(pattern));
    by_option.retain(|at| *at < count);
    (by_option, alone)
}

/// Whether a word is an option that leaves something out, with its value or
/// in front of it.
fn leaves_out(word: &str) -> bool {
    word.starts_with("--exclude")
}

/// A path whose last part stands for whatever is there (`~/*`, `/.*`), as
/// the directory it stands in: to `rm` one is as good as the other. The
/// scripts: `al`.
fn what_holds_it_all(path: &str) -> String {
    let (directory, last) = match path.rsplit_once('/') {
        Some((directory, last)) => (Some(directory), last),
        None => (None, path),
    };
    let is_all = last.contains('*')
        && last
            .chars()
            .all(|character| matches!(character, '*' | '?' | '.' | '[' | ']' | '!' | '^'));
    match (is_all, directory) {
        (true, Some(directory)) => format!("{directory}/."),
        (true, None) => ".".to_owned(),
        (false, _) => path.to_owned(),
    }
}

/// The directories a word names, read from each of these. The scripts:
/// `gt`.
fn named_from(word: &str, directories: &[String], homes: &[&str]) -> Vec<String> {
    named_by(word, directories, homes, false)
}

/// [`named_from`]; `removes`: for `rm`, to which everything in a directory
/// is the directory.
fn named_by(word: &str, directories: &[String], homes: &[&str], removes: bool) -> Vec<String> {
    let word = place::at_home(&place::with_pwd_as_variable(word), homes);
    let mut named = Vec::new();
    for path in written_out(&word).unwrap_or_default() {
        let path = if removes {
            what_holds_it_all(&path)
        } else {
            path
        };
        match place::relative_of(&path) {
            Some(relative) => named.extend(
                directories
                    .iter()
                    .map(|directory| normal(&format!("{directory}/{relative}"))),
            ),
            None => named.push(normal(&path)),
        }
    }
    named
}

/// Whether a word names a home itself or a directory above one, as it stands or behind its `=`. A
/// quoted `~` is no home for any shell. The scripts: `hr`.
fn names_a_home(word: &Word, directories: &[String], homes: &[&str], removes: bool) -> bool {
    if word.text().starts_with('~') && !word.raw().starts_with('~') {
        return false;
    }
    with_value(word.text()).into_iter().any(|path| {
        named_by(path, directories, homes, removes)
            .iter()
            .any(|path| holds_a_home(path, homes))
    })
}

/// Each directory once, and no more than are kept anywhere; the homes among
/// them stay. The scripts: `dj`.
fn each_once(directories: impl IntoIterator<Item = String>, homes: &[&str]) -> Vec<String> {
    let mut once: Vec<String> = Vec::new();
    for directory in directories {
        if !once.contains(&directory) {
            once.push(directory);
        }
    }
    if once.len() > MAX_BASES {
        once.sort_by_key(|directory| !holds_a_home(directory, homes));
        once.truncate(MAX_BASES);
    }
    once
}

/// Where this one command runs: in the directory an option of it names
/// (`tar -C x`, `env --chdir=x`), else where it stands. The scripts: `od`.
fn runs_in(words: &[&str], directories: &[String], homes: &[&str]) -> Vec<String> {
    let mut named = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let next = words.get(at + 1).copied();
        let directory = if (*word == "-C" || DIRECTORY_OPTIONS.contains(word)) && next.is_some() {
            next
        } else if let Some(glued) = word.strip_prefix("-C") {
            Some(glued)
        } else {
            word.split_once('=')
                .filter(|(option, _)| DIRECTORY_OPTIONS.contains(option))
                .map(|(_, directory)| directory)
        };
        let directory = directory.filter(|directory| {
            !directory.is_empty() && !directory.starts_with('-') && !is_a_number(directory)
        });
        if let Some(directory) = directory {
            named.extend(named_from(directory, directories, homes));
        }
    }
    if named.is_empty() {
        directories.to_vec()
    } else {
        each_once(named, homes)
    }
}

/// Whether one command takes a home: a program of it that walks a tree is
/// given one, or stands in one and is given no place. The scripts: `wt`.
fn takes_a_home(
    words: &[Word],
    programs: &[usize],
    piped: bool,
    directories: &[String],
    homes: &[&str],
) -> bool {
    let texts: Vec<&str> = words.iter().map(CommandWord::text).collect();
    let directories = runs_in(&texts, directories, homes);
    // Behind `xargs` the places come from the pipe.
    let mut handed = false;
    for at in programs.iter().copied() {
        let program = base_name(texts[at]);
        let behind = &texts[at + 1..];
        let mut options = Behind::default();
        for word in behind {
            options.option(word);
        }
        // The owner's rule for `rm` holds without `-r` too: `rm -f ~/*`.
        let removes = program == "rm";
        if removes || recurses(program, &options) {
            let (places, alone) = operands(program, behind);
            if places
                .iter()
                .any(|place| names_a_home(&words[at + 1 + place], &directories, homes, removes))
            {
                return true;
            }
            // These three read a pipe instead of the directory.
            let reads_the_pipe = piped && matches!(program, "rg" | "ag" | "ack");
            if alone
                && !handed
                && !reads_the_pipe
                && directories.iter().any(|path| holds_a_home(path, homes))
            {
                return true;
            }
        }
        handed |= matches!(program, "xargs" | "parallel");
    }
    false
}

/// The directories a command goes to, if it is a `cd`; `seen` is every one
/// the line has known, for a way back (`cd -`, `popd`). The scripts: `cg`.
fn goes_to(
    words: &[Word],
    programs: &[usize],
    directories: &[String],
    seen: &[String],
    homes: &[&str],
) -> Vec<String> {
    let Some(at) = programs.last().copied() else {
        return Vec::new();
    };
    let program = base_name(words[at].text());
    match program {
        "popd" => return seen.to_vec(),
        "cd" | "pushd" | "chdir" => {}
        _ => return Vec::new(),
    }
    for word in &words[at + 1..] {
        let word = word.text();
        if word == "-" || word.starts_with('+') {
            return seen.to_vec();
        }
        if !word.starts_with('-') {
            return named_from(word, directories, homes);
        }
    }
    if program == "pushd" {
        seen.to_vec()
    } else {
        vec!["~".to_owned()]
    }
}

/// Where the next command stands, behind one that goes to `gone`: there
/// alone behind `&&`, else there or where this one stood.
fn stands_after(directories: &[String], gone: &[String], end: End, homes: &[&str]) -> Vec<String> {
    if end == End::And {
        each_once(gone.iter().cloned(), homes)
    } else {
        each_once(directories.iter().chain(gone).cloned(), homes)
    }
}

/// Whether some command of this line, or of a line inside it, takes a home.
/// The scripts: `sj`.
fn taken_in(
    text: &str,
    start: &[String],
    homes: &[&str],
    depth: usize,
    followed: &mut usize,
) -> bool {
    // Beyond the bounds the command is unreadable, and asked about as that.
    if depth > MAX_DEPTH {
        return false;
    }
    let (commands, substitutions) = read(text);
    let mut seen = start.to_vec();
    // Where a command stands, by the parentheses that are open: how many
    // there are, and the directories in them.
    let mut open: Vec<(usize, Vec<String>)> = vec![(0, start.to_vec())];
    let mut lines: Vec<(String, Vec<String>)> = Vec::new();
    for command in &commands {
        while open.last().is_some_and(|(depth, _)| *depth > command.floor) {
            open.pop();
        }
        if command.pattern {
            continue;
        }
        let (outer, directories) = match open.last() {
            Some((depth, directories)) => (*depth, directories.clone()),
            None => (0, start.to_vec()),
        };
        if command.depth > outer {
            open.push((command.depth, directories.clone()));
        }
        let mut found = Walk::default();
        walk(&command.words, 0, &mut found);
        if takes_a_home(
            &command.words,
            &found.programs,
            command.piped,
            &directories,
            homes,
        ) {
            return true;
        }
        if !found.lines.is_empty() {
            let texts: Vec<&str> = command.words.iter().map(CommandWord::text).collect();
            let from = runs_in(&texts, &directories, homes);
            lines.extend(found.lines.into_iter().map(|line| (line, from.clone())));
        }
        // In a pipe or in the background it changes only its own directory.
        if command.piped || matches!(command.end, End::Pipe | End::Background) {
            continue;
        }
        let gone = goes_to(&command.words, &found.programs, &directories, &seen, homes);
        if gone.is_empty() {
            continue;
        }
        if let Some((_, stands)) = open.last_mut() {
            *stands = stands_after(&directories, &gone, command.end, homes);
        }
        seen = each_once(seen.into_iter().chain(gone), homes);
    }
    *followed += commands.len() + substitutions.len() + lines.len();
    if *followed > MAX_COMMANDS {
        return false;
    }
    // Where in the line a substitution stands is not known: anywhere.
    lines.extend(substitutions.into_iter().map(|line| (line, seen.clone())));
    lines
        .iter()
        .any(|(line, from)| taken_in(line, from, homes, depth + 1, followed))
}

/// Whether a command takes a whole home (the module says when).
pub(super) fn is_taken(command: &str, place: &Place) -> bool {
    let start: Vec<String> = place
        .directory
        .map(|directory| normal(&place::at_home(directory, place.homes)))
        .into_iter()
        .collect();
    taken_in(command, &start, place.homes, 0, &mut 0)
}

#[cfg(test)]
mod tests;
