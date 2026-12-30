//! Code that is handed to an interpreter on the line, and what it names of
//! what [`super::reach`] looks for: `python3 -c "…run(['tmux', …])"`,
//! `perl -e`, `awk 'BEGIN { system("tmux …") }'`, a here-string or a
//! here-document into `python3` (`docs/SPEC.md`, "Was Stufen und isolierte Panes begrenzen").
//!
//! The readings of a command line find a program where a shell would run
//! one. In such code a program is a word in a string of another language, and
//! only where it happened to stand first behind a `(` was it found
//! (`os.system('tmux ls')` yes, `run(['tmux', 'ls'])` no).
//!
//! No language is read here: the code is cut at everything that cannot be
//! part of a name or a path. **A net, not a wall**: a word that is put
//! together (`'tm' + 'ux'`) and a script in a file are not seen.

use std::collections::BTreeSet;

use super::program::{walk, Walk};
use super::reach::{
    drives_a_terminal, is_named_plainly, path_reaches, PROCESS_FILES, PROSE_PROGRAMS,
};
use super::{base_name, flatten, lex, SHELLS};

/// Interpreters that take code in an argument or as their input, without the
/// number of their version.
const INTERPRETERS: [&str; 13] = [
    "python", "pypy", "perl", "ruby", "lua", "luajit", "php", "node", "nodejs", "deno", "bun",
    "expect", "tclsh",
];

/// What code says that starts other programs. Asked only of a here-document:
/// one is often a text that is edited, and a name in it is prose.
const STARTS: [&str; 9] = [
    "subprocess",
    "child_process",
    "popen",
    "Popen",
    "system(",
    "os.exec",
    "spawn",
    "pty.",
    "Open3",
];

/// How many here-documents of one line are looked for one by one.
const MAX_DOCUMENTS: usize = 16;
/// How many lines inside each other are followed in a here-string.
const MAX_NESTED: usize = 3;

/// How far a value in braces is looked for its end.
const MAX_VALUE: usize = 64;

/// Whether a program is an interpreter of [`INTERPRETERS`], with the number
/// of its version or without (`python3.11`).
fn is_interpreter(program: &str) -> bool {
    let name = program.trim_end_matches(|one: char| one.is_ascii_digit() || one == '.');
    INTERPRETERS.contains(&name)
}

/// Whether the arguments of a program that is handed code in them name a
/// terminal program, the terminal of another session, or the inside of
/// another process. `awk` counts only where its program starts something:
/// everywhere else the name is what is looked for (`awk '/tmux/'`). `sed` is
/// none of these.
pub(super) fn reaches_a_terminal(program: &str, arguments: &[String]) -> bool {
    let is_awk = matches!(program, "awk" | "gawk" | "mawk" | "nawk");
    let starts = |code: &str| code.contains("system") || code.replace("||", "").contains('|');
    arguments.iter().any(|code| {
        (is_interpreter(program) || (is_awk && starts(code)))
            && (names_a_program(code) || names_a_path(code) || joins_a_path(code))
    })
}

/// The same for a script an interpreter or a shell reads from its input on
/// the line: a here-string (`python3 <<< "…"`, `bash <<< 'tmux ls'`), looked
/// through like the code behind `-c`, and a here-document into an
/// interpreter. (The lines of one into a shell are read as commands anyway.)
pub(super) fn script_reaches_a_terminal(command: &str) -> bool {
    if !command.contains("<<") {
        return false;
    }
    let has_strings = command.contains("<<<");
    let mut ends: BTreeSet<String> = BTreeSet::new();
    for segment in lex(command).segments {
        if segment.targets.is_empty() {
            continue;
        }
        let mut read = Walk::default();
        walk(&segment.words, 0, &mut read);
        let runs = |is_it: fn(&str) -> bool| {
            let mut programs = read.programs.iter();
            programs.any(|at| is_it(base_name(&segment.words[*at])))
        };
        let drives = |line: &String| drives_one(line, MAX_NESTED);
        if has_strings && runs(is_shell) && segment.targets.iter().any(drives) {
            return true;
        }
        if runs(is_interpreter) {
            let names = |code: &String| {
                names_a_program(code) || names_a_path(code) || joins_a_path(code)
            };
            if has_strings && segment.targets.iter().any(names) {
                return true;
            }
            ends.extend(segment.targets);
        }
    }
    let reaches = |code: &str| {
        let starts = STARTS.iter().any(|word| code.contains(word));
        names_a_path(code) || (starts && names_a_program(code))
    };
    if ends.len() > MAX_DOCUMENTS {
        // Each is looked for from the beginning: the whole line once instead.
        return reaches(command);
    }
    ends.iter()
        .any(|end| document(command, end).is_some_and(|code| reaches(&code)))
}

fn is_shell(program: &str) -> bool {
    SHELLS.contains(&program)
}

/// Whether some command of a line a shell reads is a terminal program, also in
/// the lines it hands on itself (`sh -c`), `deeper` levels of them.
fn drives_one(line: &str, deeper: usize) -> bool {
    let (strict, flat) = (lex(line).segments, flatten(line));
    strict.iter().chain(flat.iter()).any(|segment| {
        let mut read = Walk::default();
        walk(&segment.words, 0, &mut read);
        let drives = read.programs.iter().any(|at| {
            let program = base_name(&segment.words[*at]);
            drives_a_terminal(program, &segment.words[at + 1..], segment.flat)
        });
        drives || (deeper > 0 && read.lines.iter().any(|line| drives_one(line, deeper - 1)))
    })
}

/// The here-document that ends at this word, as a shell finds its end: a line
/// that is the word and nothing else, with tabs in front only behind `<<-`.
fn document(command: &str, target: &str) -> Option<String> {
    // The `-` of `<<-` is read as the beginning of the word.
    let (end, takes_tabs) = match target.strip_prefix('-') {
        Some(end) => (end, true),
        None => (target, false),
    };
    if end.is_empty() {
        return None;
    }
    let mut lines = command.split_inclusive('\n');
    lines.find(|line| {
        line.split_once("<<")
            .is_some_and(|(_, behind)| behind.contains(end))
    })?;
    let is_end = |line: &str| {
        let line = line.strip_suffix('\n').unwrap_or(line);
        end == if takes_tabs {
            line.trim_start_matches('\t')
        } else {
            line
        }
    };
    Some(lines.take_while(|line| !is_end(line)).collect())
}

/// Whether code names one of the terminal programs as a word of its own, or
/// by a path (`/usr/bin/tmux`). The ones that are everyday words count only
/// as [`starts_a_word_of_prose`] says.
fn names_a_program(code: &str) -> bool {
    let is_part = |one: char| one.is_ascii_alphanumeric() || "_./-".contains(one);
    let named = code
        .split(|one: char| !is_part(one))
        .any(|word| match word.rsplit_once('/') {
            None => is_named_plainly(word),
            Some((directory, name)) => {
                (directory == "." || directory.ends_with("bin")) && is_named_plainly(name)
            }
        });
    named || starts_a_word_of_prose(code)
}

/// Whether code starts one of [`PROSE_PROGRAMS`]: as the first of the words
/// of a call or a list (`['screen', '-ls']`), or in front of an option
/// (`"screen -ls"`).
fn starts_a_word_of_prose(code: &str) -> bool {
    PROSE_PROGRAMS.iter().any(|name| {
        code.match_indices(name).any(|(at, _)| {
            let quote = code[..at].chars().next_back();
            let Some(quote) = quote.filter(|one| matches!(one, '\'' | '"' | '`')) else {
                return false;
            };
            let behind = &code[at + name.len()..];
            let takes_an_option = behind
                .strip_prefix(" -")
                .is_some_and(|rest| rest.starts_with(|one: char| one.is_ascii_alphanumeric()));
            // The quote in front is one byte.
            let is_first = code[..at - 1].trim_end().ends_with(['[', '(']);
            let has_more = behind
                .strip_prefix(quote)
                .is_some_and(|rest| rest.trim_start().starts_with(','));
            takes_an_option || (is_first && has_more)
        })
    })
}

/// The words of code that can be paths, with every value that is put into
/// one taken for a wildcard.
fn path_words(code: &str) -> Vec<String> {
    let is_part = |one: char| one.is_ascii_alphanumeric() || "_./*-".contains(one);
    values_as_wildcards(code)
        .split(|one: char| !is_part(one))
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether a path in code is one of another terminal or another process, or
/// code connects to the socket `$TMUX` names.
fn names_a_path(code: &str) -> bool {
    let words = path_words(code);
    let connects = || code.contains("connect") && words.iter().any(|word| word == "TMUX");
    words
        .iter()
        .any(|word| word.starts_with('/') && path_reaches(word))
        || connects()
}

/// Whether code puts the path of a file of another process together
/// (`'/proc/' + pid + '/mem'`).
fn joins_a_path(code: &str) -> bool {
    let words = path_words(code);
    let is_file = |word: &String| {
        word == "environ"
            || word.strip_prefix('/').is_some_and(|rest| {
                let first = rest.split('/').next().unwrap_or(rest);
                !matches!(first, "root" | "task") && PROCESS_FILES.contains(&first)
            })
    };
    words.iter().any(|word| word == "/proc" || word == "/proc/") && words.iter().any(is_file)
}

/// Code in which every value that is put into a text stands as `*`:
/// `{pid}`, `${pid}`, `#{pid}`, `$pid`, `%d`.
fn values_as_wildcards(code: &str) -> String {
    let is_name = |one: char| one.is_ascii_alphanumeric() || one == '_';
    let mut written = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(one) = rest.chars().next() {
        let behind = &rest[one.len_utf8()..];
        let braced = match one {
            '{' => Some(behind),
            '$' | '#' => behind.strip_prefix('{'),
            _ => None,
        };
        if let Some(inside) = braced {
            let end = inside
                .bytes()
                .take(MAX_VALUE)
                .position(|byte| byte == b'}')
                .filter(|end| *end > 0);
            let value = end.map(|end| (&inside[..end], &inside[end + 1..]));
            if let Some((_, after)) = value.filter(|(value, _)| !value.contains([' ', '/', '\n'])) {
                written.push('*');
                rest = after;
                continue;
            }
        }
        if one == '$' && behind.starts_with(is_name) {
            written.push('*');
            rest = behind.trim_start_matches(is_name);
            continue;
        }
        if one == '%' && behind.starts_with(['d', 'i', 's', 'u']) {
            written.push('*');
            rest = &behind[1..];
            continue;
        }
        written.push(one);
        rest = behind;
    }
    written
}
