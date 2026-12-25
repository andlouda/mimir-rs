//! Mimir's own directories reached without their name (finding R3 of the
//! seventh review; `docs/SPEC.md`, "Mimirs Verzeichnisse ohne ihren
//! Namen").
//!
//! A path that names `mimir-rs` below a directory of the user's data is
//! refused. Three ways led there without writing that:
//!
//! - **Across two calls.** Claude Code keeps the working directory between
//!   calls: `cd ~/.local/share`, and in the next call `cat mimir-rs/…`. An
//!   event names its working directory, so a relative word is read from
//!   there ([`from_directory`]): joined, it is the path, and is judged as
//!   the path. A call from inside one of the protected directories is
//!   refused whatever it says.
//! - **By a short wildcard.** `~/.local/share/*/ssh_profile/*.json` names
//!   four characters of nothing. A wildcard directly below a directory of
//!   the user's data that can stand for `mimir-rs` or `mimir-rs-…` is asked
//!   about ([`wildcard_can_be_own`]).
//! - **Through the directory above.** `cp -r stage/. ~/.local/share/`,
//!   `tar -C ~/.local/share -x`, `grep -r x ~/.local/share`: a program that
//!   walks or unpacks a tree, given such a directory itself, is asked about
//!   ([`recurses_into_user_directory`]).
//!
//! "A directory of the user's data" is read narrowly here
//! ([`is_user_directory_at`]): these rules ask about everyday commands, so
//! they must know the directory for what it is. The rule that refuses the
//! name written out stays as generous as it was.

use super::fallback::names_fallback;
use super::named::{named_of, stands_for, stands_for_a_number, stands_for_any};
use super::place::{self, Bases, Place};
use super::reach::{self, plain_components};
use super::{
    base_name, decode_escapes, expand_braces, extglob_as_braces, first_names, flatten,
    is_glob_of_own, is_host_directory, is_short_cluster, lex, names_in, ranges_as_wildcards,
    without_variables, Danger, Found, Glob, Pattern, Piece,
};
use crate::names;

/// The variables that name a directory of the user's data, settings, state
/// or sockets.
const XDG_DIRECTORIES: [&str; 4] = [
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_RUNTIME_DIR",
];

/// Programs that walk a tree, or unpack or move one, whatever their
/// options say.
const ALWAYS_RECURSIVE: [&str; 21] = [
    "rsync", "tar", "bsdtar", "find", "fd", "fdfind", "rg", "ag", "ack", "rgrep", "unzip", "cpio",
    "pax", "7z", "7za", "7zr", "zip", "tree", "du", "mv", "ln",
];

/// The part of a path that stands `back` places before this one.
fn part<'a>(components: &[&'a str], at: usize, back: usize) -> Option<&'a str> {
    at.checked_sub(back)
        .and_then(|place| components.get(place).copied())
}

/// Whether the part at this place is the home of a user: `~`, `~name`,
/// `$HOME`, `${HOME}` (also as the end of a default,
/// `${XDG_DATA_HOME:-$HOME`), `/home/<name>` or `/root`. (A home that lies
/// elsewhere is known from the account database and written as `~` before
/// this is asked: [`super::place`].)
pub(super) fn is_home(components: &[&str], at: Option<usize>) -> bool {
    let Some(at) = at else {
        return false;
    };
    let Some(name) = components.get(at) else {
        return false;
    };
    let name = name.trim_matches(['"', '\'']);
    // `~+` and `~-` are the directories a shell stands and stood in.
    let of_a_user = name.strip_prefix('~').is_some_and(|user| {
        user.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.'))
    });
    of_a_user
        || name.ends_with("$HOME")
        || name.ends_with("${HOME}")
        || name.ends_with(":-~")
        || (part(components, at, 1).is_some_and(|above| stands_for(above, "home"))
            && part(components, at, 2) == Some(""))
        || (stands_for(name, "root") && at == 1 && components[0].is_empty())
}

/// Whether the part at this place is a directory of the user's data,
/// settings, state, cache or sockets, known for certain: one of the
/// `XDG_…` variables, `.config` or `.cache` in a home, `.local/share` or
/// `.local/state` in a home, or `/run/user/<uid>`. Each name also as a
/// glob that can stand for it ([`stands_for`]; finding J1 of the review of
/// 24 December 2026).
pub(super) fn is_user_directory_at(components: &[&str], at: usize) -> bool {
    let Some(name) = components.get(at) else {
        return false;
    };
    let name = name.trim_matches(['$', '{', '}', '"', '\'']);
    if XDG_DIRECTORIES.contains(&name) {
        return true;
    }
    let above = |back: usize, wanted: &str| {
        part(components, at, back).is_some_and(|part| stands_for(part, wanted))
    };
    (stands_for_any(name, &[".config", ".cache"]) && is_home(components, at.checked_sub(1)))
        || (stands_for_any(name, &["share", "state"])
            && above(1, ".local")
            && is_home(components, at.checked_sub(2)))
        || (is_number(name) && above(1, "user") && above(2, "run"))
        // A glob for the number only at the root: `*/*/*` in a directory of
        // projects is not `/run/user/1000`.
        || (stands_for_a_number(name)
            && above(1, "user")
            && above(2, "run")
            && part(components, at, 3)
                .is_some_and(|before| before.is_empty() || before.ends_with(['=', ':', ','])))
}

/// Whether a name is a number written out.
fn is_number(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether a path is such a directory itself (not something below it), or
/// `.local` in a home, which holds two of them.
pub(super) fn is_user_directory_itself(path: &str) -> bool {
    let components = plain_components(path);
    let Some(last) = components.len().checked_sub(1) else {
        return false;
    };
    is_user_directory_at(&components, last)
        || (stands_for(components[last], ".local") && is_home(&components, last.checked_sub(1)))
}

/// Whether a path is a home itself or a directory above one, and not
/// something below it: `~`, `~/.`, `$HOME`, `~name`, `/home/<name>`,
/// `~/x/..`; `/`, `/home`, `~/..`, and every directory above one of `homes`
/// (the home as the account database has it). Each name also as a glob that
/// can stand for it (`/*`, `/h*`). A home stands at the beginning of a path
/// or at its root; `src/~` is a file. The scripts: `ho`.
pub(super) fn holds_a_home(path: &str, homes: &[&str]) -> bool {
    let path = above_a_home_written_out(&place::normal(path), homes);
    let components = plain_components(&path);
    let Some(last) = components.len().checked_sub(1) else {
        return false;
    };
    let leads_to = |home: &str| {
        let home: Vec<&str> = home.trim_end_matches('/').split('/').collect();
        components.len() <= home.len()
            && components
                .iter()
                .zip(&home)
                .skip(1)
                .all(|(part, wanted)| stands_for(part, wanted))
    };
    if path.starts_with('/') && (leads_to("/home") || homes.iter().any(|home| leads_to(home))) {
        return true;
    }
    (last == 0 || components[0].is_empty()) && is_home(&components, Some(last))
}

/// A path that goes up from a home (`~/..`, `$HOME/../x`, `~name/..`), with
/// the home written out: as the account database has it, else where homes
/// usually lie. Any other path as it is. `path` is [`place::normal`], so a
/// `..` stands right behind the home or nowhere.
fn above_a_home_written_out(path: &str, homes: &[&str]) -> String {
    let Some((home, up)) = path.split_once('/') else {
        return path.to_owned();
    };
    if up != ".." && !up.starts_with("../") {
        return path.to_owned();
    }
    let written = match home.strip_prefix('~') {
        None if matches!(home, "$HOME" | "${HOME}") => None,
        Some("") => None,
        Some(name)
            if name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.')) =>
        {
            Some(format!("/home/{name}"))
        }
        _ => return path.to_owned(),
    };
    let own = homes.first().copied().unwrap_or("/home/x");
    let written = written.unwrap_or_else(|| own.to_owned());
    place::at_home(&place::normal(&format!("{written}/{up}")), homes)
}

/// Whether a name is a glob that can stand for the directory of production
/// or of an instance with a name (`a-z`, `0-9` and dashes behind
/// `mimir-rs-`), however little of it the glob names: `*`, `m*`, `*-dev`,
/// `mi*`. `*.json` cannot.
fn can_be_own(name: &str) -> bool {
    let Some(glob) = Glob::of(name) else {
        return false;
    };
    let fits_an_instance = glob.0.iter().all(|piece| match piece {
        Piece::Plain(character) => {
            character.is_ascii_lowercase() || character.is_ascii_digit() || *character == '-'
        }
        _ => true,
    });
    glob.names_of(names::DIRECTORY).is_some()
        || (fits_an_instance
            && glob
                .names_of_start(&format!("{}-", names::DIRECTORY))
                .is_some())
}

/// Whether, among the parts of a path, a wildcard that can stand for one of
/// Mimir's directories stands directly below a directory of the user's
/// data. (One that names enough of it is refused before this is asked.)
pub(super) fn wildcard_can_be_own(components: &[&str]) -> bool {
    (0..components.len().saturating_sub(1)).any(|at| {
        is_user_directory_at(components, at)
            && first_names(components[at + 1]).into_iter().any(can_be_own)
    })
}

/// What stands behind a word of a command, as far as these rules ask: the
/// options that make a program walk a tree, and a directory of the user's
/// data among the words.
#[derive(Default)]
pub(super) struct Behind {
    /// `r` or `R` in a short cluster, each.
    lower_r: bool,
    upper_r: bool,
    /// `a` in a short cluster (`cp -a`).
    a: bool,
    /// `--recursive` or `--dereference-recursive`.
    recursive: bool,
    /// `--archive`.
    archive: bool,
    /// A directory of the user's data itself.
    user_directory: bool,
}

impl Behind {
    /// Takes one more word in.
    fn take(&mut self, word: &str, bases: &Bases) {
        self.option(word);
        self.user_directory |= names_user_directory_itself(word, bases);
    }

    /// Takes in what a word says as an option. The scripts: `fs`.
    pub(super) fn option(&mut self, word: &str) {
        if is_short_cluster(word) {
            self.lower_r |= word[1..].contains('r');
            self.upper_r |= word[1..].contains('R');
            self.a |= word[1..].contains('a');
        }
        match word {
            "--recursive" | "--dereference-recursive" => self.recursive = true,
            "--archive" => self.archive = true,
            _ => {}
        }
    }
}

/// Whether a program walks, unpacks or moves a tree, with the options that
/// stand behind it.
pub(super) fn recurses(program: &str, behind: &Behind) -> bool {
    if ALWAYS_RECURSIVE.contains(&program) {
        return true;
    }
    let by_letter = behind.lower_r || behind.upper_r || behind.recursive;
    match program {
        "cp" => by_letter || behind.a || behind.archive,
        "grep" | "egrep" | "fgrep" | "zgrep" | "scp" | "diff" | "rm" => by_letter,
        "ls" | "dir" | "vdir" | "chmod" | "chown" | "chgrp" => behind.upper_r || behind.recursive,
        _ => false,
    }
}

/// A word with its extended globs, ranges and braces written out; `None`
/// for more words than are looked at (asked about as that).
pub(super) fn written_out(word: &str) -> Option<Vec<String>> {
    expand_braces(&ranges_as_wildcards(&extglob_as_braces(word)))
}

/// The word itself and what stands behind its last `=` (`--directory=x`).
pub(super) fn with_value(word: &str) -> [&str; 2] {
    [word, word.rsplit('=').next().unwrap_or(word)]
}

/// Whether a word names a directory of the user's data itself: as it
/// stands, behind its `=`, with braces written out, and read from every
/// directory the command can run in if it is relative
/// ([`place::relative_of`]).
fn names_user_directory_itself(word: &str, bases: &Bases) -> bool {
    with_value(word).into_iter().any(|path| {
        written_out(path).is_some_and(|written| {
            written.iter().any(|path| {
                is_user_directory_itself(path)
                    || place::relative_of(path).is_some_and(|relative| {
                        bases
                            .joined(relative)
                            .any(|joined| is_user_directory_itself(&joined))
                    })
            })
        })
    })
}

/// Whether, among the words of one command, a program that walks or
/// unpacks a tree ([`recurses`]) is given a directory of the user's data
/// itself, or runs in one (`bases`: every directory the command can run
/// in, [`place`]). Read from the words alone: every word is tried as the
/// program, with the words behind it as its options and arguments, so that
/// wrappers need not be followed. One pass from the end, so that a long
/// command costs no more than its length. The scripts of the checking hook
/// on a host read it the same way (`rc`).
fn recurses_into_user_directory(words: &[String], bases: &Bases) -> bool {
    let runs_in_one = bases
        .each()
        .any(|(directory, _)| is_user_directory_itself(directory));
    let mut behind = Behind::default();
    for word in words.iter().rev() {
        if !word.starts_with('-')
            && recurses(base_name(word), &behind)
            && (runs_in_one || behind.user_directory)
        {
            return true;
        }
        behind.take(word, bases);
    }
    false
}

/// The commands of a text as the scripts of a host cut it: quotes and
/// backslashes dropped, a cut at every operator, parenthesis, backtick and
/// line break, words at blanks. A third reading beside the two of the
/// judge, so that the core finds whatever a script finds.
fn plain_commands(text: &str) -> Vec<Vec<String>> {
    let plain: String = text
        .replace("\\\n", "")
        .chars()
        .filter(|character| !matches!(character, '\'' | '"' | '\\'))
        .collect();
    plain
        .split(|character: char| {
            matches!(
                character,
                ';' | '|' | '&' | '<' | '>' | '(' | ')' | '`' | '\n' | '\r'
            )
        })
        .map(|command| {
            command
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<String>>()
        })
        .filter(|words| !words.is_empty())
        .collect()
}

/// Whether a working directory lies in an SSH directory or in one of
/// Mimir's: every relative word of a call from there names a file in it,
/// and so does a call with no word at all (`ls`). Read narrowly, as
/// [`is_user_directory_at`] is: a call from a directory that merely looks
/// like one is not locked out.
pub(super) fn directory_is_protected(directory: &str) -> bool {
    let components = plain_components(directory);
    let ssh =
        components.contains(&".ssh") || components.windows(2).any(|pair| pair == ["etc", "ssh"]);
    let own = (0..components.len().saturating_sub(1)).any(|at| {
        let below = components[at + 1];
        (is_user_directory_at(&components, at) && names::is_a_directory(below))
            || (is_home(&components, Some(at)) && names::is_a_host_directory(below))
    });
    ssh || own || names_fallback(&components)
}

/// What a path comes to that is read from a working directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Below {
    /// Nothing more than the path says by itself.
    Nothing,
    /// It is asked about, for this pattern.
    Asks(Pattern),
    /// It names an SSH directory or one of Mimir's.
    Refused,
}

/// Whether the parts of a path that was joined from a directory and a
/// relative word name one of Mimir's directories, read narrowly: directly
/// below a directory that is known to be one of the user's data
/// ([`is_user_directory_at`]), the directory of a host directly in a home,
/// or a record by its name. The rule for a path written in one piece
/// ([`names_own_directory`]) takes any `share`, `config` or number for the
/// directory above; joined to every directory a call runs in, that refused
/// `ls mimir-rs/crates` from `/builds/1234` and from `/srv/app/config`
/// (finding J20 of the review of 24 December 2026).
fn names_own_below(components: &[&str]) -> bool {
    names_fallback(components)
        || components
            .iter()
            .flat_map(|component| names_in(component))
            .any(names::is_a_record)
        || (0..components.len().saturating_sub(1)).any(|at| {
            let below = first_names(components[at + 1]);
            (is_user_directory_at(components, at)
                && below.into_iter().any(|name| {
                    names::is_a_directory(name) || is_glob_of_own(name, names::DIRECTORY)
                }))
                || (is_home(components, Some(at)) && below.into_iter().any(is_host_directory))
        })
}

/// Whether the parts of a joined path name `/etc/ssh`, at the root only:
/// a directory `etc` of a project is not meant.
fn names_etc_ssh_at_root(components: &[&str]) -> bool {
    match components {
        ["", etc, ssh, ..] => {
            stands_for(etc, "etc")
                && first_names(ssh).into_iter().any(|name| {
                    named_of(name, "ssh").is_some_and(|named| name == "ssh" || named >= 2)
                })
        }
        _ => false,
    }
}

/// A relative path as it reads from this working directory: joined, it is
/// the path, and is judged by where its parts come to stand (the names of
/// keys in it are judged where the word is judged by itself). The one word
/// `ssh` is not taken for `/etc/ssh` from a directory `etc`: every word of
/// a command is read here, the program too, and `ssh host` run in `/etc`
/// names no directory.
pub(super) fn below(directory: &str, relative: &str) -> Below {
    let joined = format!("{directory}/{relative}");
    let components = plain_components(&joined);
    if names_own_below(&components) || (relative != "ssh" && names_etc_ssh_at_root(&components)) {
        Below::Refused
    } else if wildcard_can_be_own(&components) {
        Below::Asks(Pattern::OwnDirectory)
    } else if reach::components_reach(&components) {
        Below::Asks(Pattern::OtherTerminal)
    } else {
        Below::Nothing
    }
}

/// One command of a reading, with the words that are no targets of a
/// redirection first.
type Command<'a> = (&'a [String], &'a [String]);
/// The targets of a command of a reading that knows none.
const NO_TARGETS: &[String] = &[];

/// Judges the commands of one reading of a line, in their order, from
/// every directory they can run in ([`Bases`]): the directory of the event
/// first, and each one a command before changed to. A word read from the
/// directory of the event is refused where it names a protected directory;
/// read from a directory the command itself changed to it is asked about
/// (the `cd` may have been in a subshell that ended, and a project may
/// have a directory of the same name).
fn judge_reading<'a>(
    commands: impl Iterator<Item = Command<'a>>,
    directory: Option<&str>,
    found: &mut Found,
) {
    let mut bases = Bases::of(directory);
    for (words, targets) in commands {
        for word in words.iter().chain(targets) {
            for candidate in with_value(word) {
                let Some(relative) = place::relative_of(candidate) else {
                    continue;
                };
                let Some(written) = written_out(relative) else {
                    continue;
                };
                for path in &written {
                    for (base, certain) in bases.each() {
                        match below(base, path) {
                            Below::Refused if certain => found.refused = true,
                            Below::Refused => {
                                found.dangers.push(Danger::Pattern(Pattern::OwnDirectory));
                            }
                            Below::Asks(pattern) => found.dangers.push(Danger::Pattern(pattern)),
                            Below::Nothing => {}
                        }
                    }
                }
            }
            bases.read(word);
        }
        // Behind its words: a directory the command names for itself
        // (`git -C x grep -r …`) is one it runs in.
        if recurses_into_user_directory(words, &bases) {
            found.dangers.push(Danger::Pattern(Pattern::OwnDirectory));
        }
        bases.end_of_command();
    }
    if bases.overflow {
        // More directories than are kept: from the others nothing was
        // read, and what was not read is never "nothing".
        found.dangers.push(Danger::Pattern(Pattern::ManyBraces));
    }
}

/// Judges a command for Mimir's directories reached without their name:
/// a program that walks a tree and is given a directory of the user's data
/// ([`recurses_into_user_directory`]), the call from inside a protected
/// directory (refused), from inside the terminals or processes of others
/// (asked about), and every relative word of it read from where the
/// command runs ([`judge_reading`]). In every reading: as it stands, with
/// escapes decoded and without its variables, and in the words of the
/// judge and of the scripts. `command` and the directory of `place` are
/// read with the home written as `~` ([`place::at_home`]).
pub(super) fn judge_readings(command: &str, place: &Place, found: &mut Found) {
    let directory = place
        .directory
        .map(|directory| place::at_home(directory, place.homes));
    let directory = directory.as_deref();
    if let Some(directory) = directory {
        if directory_is_protected(directory) {
            found.refused = true;
            return;
        }
        if reach::path_reaches(directory) {
            found.dangers.push(Danger::Pattern(Pattern::OtherTerminal));
        }
    }
    let command = place::with_pwd_as_variable(&place::at_home(command, place.homes));
    let decoded = decode_escapes(&command);
    let bare = without_variables(&command);
    let both = without_variables(&decoded);
    let mut forms = vec![command.as_str()];
    for form in [decoded.as_str(), bare.as_str(), both.as_str()] {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    for form in forms {
        let strict = lex(form);
        let flat = flatten(form);
        let plain = plain_commands(form);
        judge_reading(
            strict
                .segments
                .iter()
                .map(|segment| (segment.words.as_slice(), segment.targets.as_slice())),
            directory,
            found,
        );
        judge_reading(
            flat.iter()
                .map(|segment| (segment.words.as_slice(), segment.targets.as_slice())),
            directory,
            found,
        );
        judge_reading(
            plain.iter().map(|words| (words.as_slice(), NO_TARGETS)),
            directory,
            found,
        );
    }
}
