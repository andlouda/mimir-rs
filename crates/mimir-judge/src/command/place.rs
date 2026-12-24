//! Where a command runs: the one notion of "the directory a word is read
//! from" for every rule that reads a relative word (findings J2, J3 and J4
//! of the review of 24 December 2026; `docs/SPEC.md`, "Wo ein Befehl
//! steht").
//!
//! A relative word names a file only together with the directory the
//! command stands in. Three things say which that is, and each rule used
//! to know a different part of them:
//!
//! - **The event.** Claude Code names the working directory of every call
//!   (`cwd`). That one is certain.
//! - **The command itself.** `cd x && …`, `pushd x`, `(cd x; …)`, `tar -C
//!   x`, `git -C x`, `make --directory=x`: every directory a command
//!   changes to is one more it can run in ([`Bases`]). Which of them holds
//!   for which word cannot be told without running the shell (a subshell
//!   ends, a `cd` fails), so they are all kept, and what a word names from
//!   one of these is asked about, not refused.
//! - **The spelling.** `$PWD/x`, `${PWD}/x`, `~+/x`, `$(pwd)/x` and
//!   `./x` are relative words in other clothes ([`relative_of`]).
//!
//! And the home: a rule that knows a directory of the user's data "in a
//! home" knew a home by its spelling only (`~`, `$HOME`, `/home/<name>`,
//! `/root`). The hook knows it as a fact, from the account database, and
//! hands it on ([`Place::homes`]); here that prefix is written as `~`
//! before anything is read ([`at_home`]), so no rule has to learn it.

use crate::limits::Limit;

use super::own_directory::written_out;

/// Where a call runs, as far as whoever judges it was told.
#[derive(Debug, Clone, Copy, Default)]
pub struct Place<'a> {
    /// The working directory of the call: an absolute path.
    pub directory: Option<&'a str>,
    /// The home of the user the call runs as, as the account database has
    /// it and as it resolves (the two can differ by a link): absolute
    /// paths. Empty where nobody said.
    pub homes: &'a [&'a str],
    /// The path the program of the checking hook runs from, where the hook
    /// itself judges: the one file of that name that is the hook
    /// ([`super::hook_files`]).
    pub hook: Option<&'a str>,
}

/// The most directories one command is read from. A command that changes
/// to more is asked about ([`Limit::Directories`]).
pub(super) const MAX_BASES: usize = Limit::Directories.bound();

/// The options that name the directory a program is to run in, with the
/// directory as the next word or behind `=`.
pub(super) const DIRECTORY_OPTIONS: [&str; 5] =
    ["--directory", "--chdir", "--cd", "--cwd", "--work-tree"];

/// Whether a character can be part of a name in a path.
fn in_a_name(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '.' | '-')
}

/// A text with each home written as `~`, wherever it stands as the
/// beginning of a path: at the start of a word, and behind what a path can
/// follow in one (`=`, `:`, a quote). `/var/home/dev2` is not the home
/// `/var/home/dev`. The text comes back as it is where it names no home.
pub(super) fn at_home(text: &str, homes: &[&str]) -> String {
    let mut written = text.to_owned();
    for home in homes {
        let home = home.trim_end_matches('/');
        // The root is nobody's home here: every path would begin in it.
        if !home.starts_with('/') || home.len() < 2 {
            continue;
        }
        let mut out = String::with_capacity(written.len());
        let mut rest = written.as_str();
        while let Some(at) = rest.find(home) {
            let before = rest[..at].chars().next_back();
            let behind = rest[at + home.len()..].chars().next();
            let begins = before.is_none_or(|before| !in_a_name(before) && before != '/');
            let ends = behind.is_none_or(|behind| !in_a_name(behind));
            out.push_str(&rest[..at]);
            out.push_str(if begins && ends { "~" } else { home });
            rest = &rest[at + home.len()..];
        }
        out.push_str(rest);
        written = out;
    }
    written
}

/// A command with what stands for "the directory I am in" as a command of
/// its own written as the variable of the same meaning, so that one
/// reading knows both.
pub(super) fn with_pwd_as_variable(command: &str) -> String {
    command.replace("$(pwd)", "$PWD").replace("`pwd`", "$PWD")
}

/// A word as a path from where the command runs, if it is one: a relative
/// word as it stands, and behind `$PWD`, `${PWD}` and `~+` what follows
/// them (`.` for the directory itself). `None` for a path that begins at
/// the root, in a home or behind another variable, for an option and for
/// an address.
pub(super) fn relative_of(word: &str) -> Option<&str> {
    for here in ["$PWD", "${PWD}", "~+"] {
        if let Some(rest) = word.strip_prefix(here) {
            let rest = match rest.strip_prefix('/') {
                Some(rest) => rest.trim_start_matches('/'),
                None if rest.is_empty() => rest,
                // `$PWDX`, `~+x`: another name.
                None => continue,
            };
            return Some(if rest.is_empty() { "." } else { rest });
        }
    }
    let relative =
        !word.is_empty() && !word.starts_with(['/', '~', '$', '-']) && !word.contains("://");
    relative.then_some(word)
}

/// A path with `.` and empty parts left out and each `..` taking the part
/// before it away, as a shell's `cd` reads it: `/a/b/../c` is `/a/c`.
/// Above the root is the root; above a home or a variable nothing is
/// known, so `~/..` stays as it is written. Two spellings of one
/// directory are one directory ([`Bases`]; finding K9 of the review of
/// the second pass, 24 December 2026: `cd a && … && cd ../b && … && cd
/// ../c` counted a new directory for every spelling and ran over the
/// bound).
pub(super) fn normal(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for (index, part) in path.split('/').enumerate() {
        match part {
            ".." => {
                let anchor = parts.len() == 1 && parts[0].starts_with(['~', '$']);
                match parts.last().copied() {
                    Some(last) if !last.is_empty() && last != ".." && !anchor => {
                        parts.pop();
                    }
                    // Above the root is the root.
                    Some("") => {}
                    _ => parts.push(part),
                }
            }
            "." => {}
            "" if index > 0 => {}
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if !joined.is_empty() {
        joined
    } else if path.starts_with('/') {
        "/".to_owned()
    } else {
        ".".to_owned()
    }
}

/// Whether a word is a number: behind `-C` it is the lines of context of
/// `grep -C 3`, not a directory.
pub(super) fn is_a_number(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit())
}

/// The directories a command can run in, in the order they were learned.
#[derive(Debug, Default)]
pub(super) struct Bases {
    /// Each with whether it is certain: the working directory of the
    /// event is, one the command itself changes to is not.
    known: Vec<(String, bool)>,
    /// The command changes to more directories than are kept.
    pub(super) overflow: bool,
    /// The next word that is no option names a directory to change to
    /// (behind `cd` and `pushd`).
    changes: bool,
    /// The next word names a directory (behind `-C` and its like).
    option: bool,
    /// The directories of [`Self::known`] that an option of the command
    /// that is being read named (`git -C x`, `tar --directory=x`): they
    /// hold for that command only, and go at its end. A `cd` holds for
    /// what follows.
    of_this_command: Vec<String>,
}

impl Bases {
    /// What is known before the command is read: the directory of the
    /// event, if there is one.
    pub(super) fn of(directory: Option<&str>) -> Self {
        Self {
            known: directory
                .map(|directory| (normal(directory), true))
                .into_iter()
                .collect(),
            ..Self::default()
        }
    }

    /// Every directory, with whether it is certain.
    pub(super) fn each(&self) -> impl Iterator<Item = (&str, bool)> {
        self.known
            .iter()
            .map(|(directory, certain)| (directory.as_str(), *certain))
    }

    /// A relative path as it reads from each directory.
    pub(super) fn joined<'a>(&'a self, relative: &'a str) -> impl Iterator<Item = String> + 'a {
        self.known
            .iter()
            .map(move |(directory, _)| format!("{directory}/{relative}"))
    }

    /// Takes one more directory in, as the command names it: a relative
    /// one from every directory known so far. `for_this_command`: an
    /// option of the command named it, and it goes at the end of the
    /// command.
    fn enter(&mut self, word: &str, for_this_command: bool) {
        let Some(written) = written_out(word) else {
            self.overflow = true;
            return;
        };
        for path in written {
            let entered: Vec<String> = match relative_of(&path) {
                Some(relative) => self.joined(relative).collect(),
                None => vec![path.clone()],
            };
            for directory in entered {
                let directory = normal(&directory);
                if self.known.iter().any(|(known, _)| *known == directory) {
                    continue;
                }
                if self.known.len() >= MAX_BASES {
                    self.overflow = true;
                    return;
                }
                if for_this_command {
                    self.of_this_command.push(directory.clone());
                }
                self.known.push((directory, false));
            }
        }
    }

    /// Reads one word of a command, after it was judged from the
    /// directories known so far: `cd` and `pushd` (the next word that is
    /// no option), `-C x`, `-Cx`, `--directory x` and `--directory=x`.
    /// Every word is tried, wherever it stands: behind a wrapper the
    /// program is not the first word.
    pub(super) fn read(&mut self, word: &str) {
        if std::mem::take(&mut self.option) {
            if !is_a_number(word) {
                self.enter(word, true);
            }
            return;
        }
        if self.changes && !word.starts_with('-') {
            self.changes = false;
            self.enter(word, false);
            return;
        }
        // `chdir` is `cd` in zsh (finding L12 of the third review of the
        // judge, 24 December 2026).
        if matches!(super::base_name(word), "cd" | "pushd" | "chdir") {
            self.changes = true;
        } else if word == "-C" || DIRECTORY_OPTIONS.contains(&word) {
            self.option = true;
        } else if let Some(directory) = word.strip_prefix("-C").filter(|rest| !rest.is_empty()) {
            if !is_a_number(directory) {
                self.enter(directory, true);
            }
        } else if let Some((option, directory)) = word.split_once('=') {
            if DIRECTORY_OPTIONS.contains(&option) {
                self.enter(directory, true);
            }
        }
    }

    /// The end of one command: a `cd` with no word behind it goes home,
    /// and a directory an option named for this command holds no longer
    /// (finding K9: `git -C a status; git -C b status; …` kept every one
    /// of them, each joined to every other, and four ran over the bound).
    pub(super) fn end_of_command(&mut self) {
        self.option = false;
        if std::mem::take(&mut self.changes) {
            self.enter("~", false);
        }
        let gone = std::mem::take(&mut self.of_this_command);
        self.known
            .retain(|(directory, certain)| *certain || !gone.contains(directory));
    }
}

#[cfg(test)]
mod tests;
