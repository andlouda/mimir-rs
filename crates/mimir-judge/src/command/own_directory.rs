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

use super::named::{stands_for, stands_for_a_number, stands_for_any};
use super::reach::{self, plain_components};
use super::{
    base_name, decode_escapes, expand_braces, extglob_as_braces, first_names, flatten,
    is_short_cluster, lex, names_etc_ssh, names_own_directory, ranges_as_wildcards,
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
struct Behind {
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
    fn take(&mut self, word: &str, directory: Option<&str>) {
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
        self.user_directory |= names_user_directory_itself(word, directory);
    }
}

/// Whether a program walks, unpacks or moves a tree, with the options that
/// stand behind it.
fn recurses(program: &str, behind: &Behind) -> bool {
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

/// Whether a word is a path that begins where the command runs: not at the
/// root, not in a home, not behind a variable, and no option.
fn is_relative(word: &str) -> bool {
    !word.is_empty() && !word.starts_with(['/', '~', '$', '-']) && !word.contains("://")
}

/// The word itself and what stands behind its last `=` (`--directory=x`).
fn with_value(word: &str) -> [&str; 2] {
    [word, word.rsplit('=').next().unwrap_or(word)]
}

/// Whether a word names a directory of the user's data itself: as it
/// stands, behind its `=`, with braces written out, and, where the working
/// directory is known, read from there if it is relative.
fn names_user_directory_itself(word: &str, directory: Option<&str>) -> bool {
    with_value(word).into_iter().any(|path| {
        written_out(path).is_some_and(|written| {
            written.iter().any(|path| {
                is_user_directory_itself(path)
                    || directory.is_some_and(|directory| {
                        is_relative(path)
                            && is_user_directory_itself(&format!("{directory}/{path}"))
                    })
            })
        })
    })
}

/// Whether, among the words of one command, a program that walks or
/// unpacks a tree ([`recurses`]) is given a directory of the user's data
/// itself, or runs in one (`directory`: where the call runs, if that is
/// known). Read from the words alone: every word is tried as the program,
/// with the words behind it as its options and arguments, so that wrappers
/// need not be followed. One pass from the end, so that a long command
/// costs no more than its length. The scripts of the checking hook on a
/// host read it the same way (`rc`).
pub(super) fn recurses_into_user_directory(words: &[String], directory: Option<&str>) -> bool {
    let runs_in_one = directory.is_some_and(is_user_directory_itself);
    let mut behind = Behind::default();
    for word in words.iter().rev() {
        if !word.starts_with('-')
            && recurses(base_name(word), &behind)
            && (runs_in_one || behind.user_directory)
        {
            return true;
        }
        behind.take(word, directory);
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
    let ssh = components.iter().any(|component| *component == ".ssh")
        || components.windows(2).any(|pair| pair == ["etc", "ssh"]);
    let own = (0..components.len().saturating_sub(1)).any(|at| {
        let below = components[at + 1];
        (is_user_directory_at(&components, at) && names::is_a_directory(below))
            || (is_home(&components, Some(at)) && names::is_a_host_directory(below))
    });
    ssh || own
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

/// A relative path as it reads from this working directory: joined, it is
/// the path, and is judged by where its parts come to stand (the names of
/// keys in it are judged where the word is judged by itself). The one word
/// `ssh` is not taken for `/etc/ssh` from a directory `etc`: every word of
/// a command is read here, the program too, and `ssh host` run in `/etc`
/// names no directory.
pub(super) fn below(directory: &str, relative: &str) -> Below {
    let joined = format!("{directory}/{relative}");
    let components = plain_components(&joined);
    if names_own_directory(&components) || (relative != "ssh" && names_etc_ssh(&components)) {
        Below::Refused
    } else if wildcard_can_be_own(&components) {
        Below::Asks(Pattern::OwnDirectory)
    } else if reach::components_reach(&components) {
        Below::Asks(Pattern::OtherTerminal)
    } else {
        Below::Nothing
    }
}

/// Judges a command for Mimir's directories reached without their name:
/// a program that walks a tree and is given a directory of the user's data
/// ([`recurses_into_user_directory`]), and, where the working directory of
/// the call is known, the call from inside a protected directory (refused),
/// from inside the terminals or processes of others (asked about), and
/// every relative word of it read from there ([`below`]). In every reading:
/// as it stands, with escapes decoded and without its variables, and in
/// the words of the judge and of the scripts.
pub(super) fn judge_readings(command: &str, directory: Option<&str>, found: &mut Found) {
    if let Some(directory) = directory {
        if directory_is_protected(directory) {
            found.refused = true;
            return;
        }
        if reach::path_reaches(directory) {
            found.dangers.push(Danger::Pattern(Pattern::OtherTerminal));
        }
    }
    let decoded = decode_escapes(command);
    let bare = without_variables(command);
    let both = without_variables(&decoded);
    let mut forms = vec![command];
    for form in [decoded.as_str(), bare.as_str(), both.as_str()] {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    for form in forms {
        let strict = lex(form);
        let flat = flatten(form);
        let plain = plain_commands(form);
        let walks = strict
            .segments
            .iter()
            .chain(flat.iter())
            .map(|segment| &segment.words)
            .chain(plain.iter())
            .any(|words| recurses_into_user_directory(words, directory));
        if walks {
            found.dangers.push(Danger::Pattern(Pattern::OwnDirectory));
        }
        let Some(directory) = directory else {
            continue;
        };
        let words = strict
            .segments
            .iter()
            .chain(flat.iter())
            .flat_map(|segment| segment.words.iter().chain(segment.targets.iter()))
            .chain(plain.iter().flatten());
        for word in words {
            for candidate in with_value(word) {
                if !is_relative(candidate) {
                    continue;
                }
                let Some(written) = written_out(candidate) else {
                    continue;
                };
                for path in &written {
                    match below(directory, path) {
                        Below::Refused => found.refused = true,
                        Below::Asks(pattern) => found.dangers.push(Danger::Pattern(pattern)),
                        Below::Nothing => {}
                    }
                }
            }
        }
    }
}
