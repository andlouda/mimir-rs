//! Paths that are put together ([`super::Pattern::VariableInPath`]): a word
//! with a variable or a substitution in a path, so that what it names is
//! not written down and no other rule can say.
//!
//! The words are shell words (finding R4 of the seventh review). Before,
//! the text was cut at every blank, so a substitution with a blank inside
//! it fell into pieces of which none had both a `/` and a `$`
//! (`cat "$(printf %s ~/.ss)h/config"`), and everything from `$((` to the
//! first `))` was dropped, a command inside it included
//! (`$(( $(cat ~/.ss${x}/id) ))`). Now a line is read in its levels
//! ([`levels`]): each `$(…)` and each pair of backticks is a command line of
//! its own, read by the same rule, and in the line around it one mark
//! stands for it, so that the word it belongs to stays one word.
//!
//! What asks is what a variable can hide (findings J12 and J13 of the
//! review of 24 December 2026; `docs/SPEC.md`, "Was eine Variable
//! verbirgt"). Before, any variable behind the first part of a path asked,
//! and so did the commonest lines of a shell:
//! `PATH="$HOME/.cargo/bin:$PATH"`, `"${f##*/}"`, `sed "s/$old/$new/"`,
//! `cp "$f" "$out/$f"`. The rule is for a protected name that is not
//! written down, so it asks where one can stand ([`piece_is_built`]):
//!
//! - a part of a path that glues written characters to a variable and can
//!   so be `.ssh`, a key or one of Mimir's directories (`.ss$x`,
//!   `$(printf .ss)h`, `id_ed$y`): the variable is read as a wildcard, and
//!   what a wildcard would be refused or asked for is asked about;
//! - a part that is a variable alone directly below a directory in which
//!   those names lie ([`lies_where_names_lie`]): a home, `.local` in it, a
//!   directory of the user's data, `/etc` (`"$HOME/$d/config"`,
//!   `~/.config/$app`, `/etc/$d/x.conf`). A relative path is read from
//!   where the command runs for that ([`Bases`]): `cat .config/$m/x` from
//!   a home asks. Deeper down a variable hides none of them, and an
//!   agent that writes absolute paths is not held up at each
//!   (`wc -l /home/dev/proj/crates/$c/src/lib.rs`; finding K7 of the
//!   review of the second pass, 24 December 2026);
//! - two variables glued to each other, anywhere (`~/$a$b/x`).
//!
//! A `/` or `:` inside `${…}` cuts nothing, the pieces of a list between
//! `:` are judged one by one, and what stands in single quotes is text
//! unless the command hands its words to another reader
//! ([`SECOND_READERS`]).

use super::named::stands_for;
use super::own_directory::{is_home, is_user_directory_at};
use super::place::Bases;
use super::reach::plain_components;
use super::{is_glob_of_own, is_host_directory, names_key, Glob, SHELLS};
use crate::names;

/// What stands for a command substitution in the line around it.
const SUBSTITUTED: &str = "$()";
/// What stands for a calculation `$((…))`: a number, whatever is in it.
const NUMBER: &str = "$N";

/// One level of a command line.
struct Level {
    /// Its text, with every substitution inside it replaced by its mark.
    text: String,
    /// It is the inside of a calculation: numbers and names, no words of a
    /// command.
    calculation: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

/// What a level that is being read was opened by.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Opened {
    /// Nothing: the line itself.
    Line,
    /// `$(`, or `$((` as long as it can still be a calculation.
    Dollar,
    /// A backtick.
    Backtick,
}

/// A level that is being read.
struct Frame {
    opened: Opened,
    text: String,
    quote: Quote,
    /// How many `(` are open inside it.
    parentheses: usize,
    /// It began with `$((` and its inner parenthesis is still open: it is
    /// a calculation if that one closes with `))`. Otherwise it is a
    /// substitution that begins with a subshell, as bash reads it.
    may_calculate: bool,
    /// The word that is being read, and how many `case` in this level
    /// have no `esac` yet: inside one a `)` ends a pattern, and which `)`
    /// ends the substitution cannot be told from here.
    word: String,
    cases: usize,
}

impl Frame {
    fn new(opened: Opened) -> Self {
        Self {
            opened,
            text: String::new(),
            quote: Quote::None,
            parentheses: 0,
            may_calculate: false,
            word: String::new(),
            cases: 0,
        }
    }
}

/// What stands for a character that has a meaning for a shell, where it
/// stands in single quotes and has none.
const QUOTED: char = '_';

/// Programs that read a word of their command as a command line once
/// more: for them what stands in single quotes is not mere text. `trap`
/// and `alias` keep such a word and run it later in the same shell
/// (`trap 'cat ~/.ss$x/config' 0`; finding K14 of the review of the
/// second pass, 24 December 2026).
const SECOND_READERS: [&str; 12] = [
    "eval", "ssh", "slogin", "autossh", "mosh", "su", "xargs", "watch", "parallel", "script",
    "trap", "alias",
];

/// A line as it was read in its levels.
struct Read {
    /// The innermost level first and the line itself last.
    levels: Vec<Level>,
    /// Where a substitution ends could not be told (a `case` inside it):
    /// the words around it may be cut wrongly.
    unsure: bool,
}

/// The levels of a command line. One pass, with the open levels on a stack
/// of its own: nesting of any depth costs no more than the length of the
/// text, and there is no bound to run over.
///
/// With `quoted`, quotes are followed on the line as in a substitution:
/// what stands in single quotes opens no level and holds no variable
/// (finding J13: read without its quotes, a backtick in single quotes
/// paired with a real one, and the path between them fell apart). Without,
/// the line is read as if its quotes were not there: what stands in them
/// may be read once more by a shell (`bash -c '…'`). A substitution that
/// is not closed ends with the text.
fn levels(command: &str, quoted: bool) -> Read {
    let joined = command.replace("\\\n", "");
    let characters: Vec<char> = joined.chars().collect();
    let mut done: Vec<Level> = Vec::new();
    let mut open = vec![Frame::new(Opened::Line)];
    let mut unsure = false;
    let mut at = 0;

    // Ends the innermost level and leaves its mark in the one around it.
    fn close(open: &mut Vec<Frame>, done: &mut Vec<Level>, calculation: bool) {
        if open.len() < 2 {
            return;
        }
        if let Some(frame) = open.pop() {
            done.push(Level {
                text: frame.text,
                calculation,
            });
        }
        if let Some(around) = open.last_mut() {
            around
                .text
                .push_str(if calculation { NUMBER } else { SUBSTITUTED });
        }
    }

    while at < characters.len() {
        let character = characters[at];
        let next = characters.get(at + 1).copied();
        let Some(frame) = open.last_mut() else {
            break;
        };
        at += 1;
        let substitution = frame.opened == Opened::Dollar;
        // Where quotes are followed: in a substitution always, on the
        // line itself if asked.
        let follows = substitution || (frame.opened == Opened::Line && quoted);
        // Inside single quotes nothing has a meaning.
        if follows && frame.quote == Quote::Single {
            if character == '\'' {
                frame.quote = Quote::None;
            }
            let means_something = matches!(character, '$' | '`');
            frame.text.push(if quoted && means_something {
                QUOTED
            } else {
                character
            });
            continue;
        }
        let plain = !substitution || frame.quote == Quote::None;
        if substitution && plain {
            // The words `case` and `esac`, to know of a pattern's `)`.
            if character.is_ascii_alphanumeric() || character == '_' {
                frame.word.push(character);
            } else {
                match frame.word.as_str() {
                    "case" => frame.cases += 1,
                    "esac" => frame.cases = frame.cases.saturating_sub(1),
                    _ => {}
                }
                frame.word.clear();
            }
        }
        match character {
            '\\' => {
                // The next character stands for itself.
                frame.text.push(character);
                if let Some(next) = next {
                    frame.text.push(next);
                    at += 1;
                }
            }
            '$' if next == Some('(') => {
                at += 1;
                let mut inner = Frame::new(Opened::Dollar);
                if characters.get(at) == Some(&'(') {
                    at += 1;
                    inner.parentheses = 1;
                    inner.may_calculate = true;
                }
                open.push(inner);
            }
            '`' => {
                if frame.opened == Opened::Backtick {
                    close(&mut open, &mut done, false);
                } else {
                    open.push(Frame::new(Opened::Backtick));
                }
            }
            '\'' if follows && frame.quote == Quote::None => {
                frame.quote = Quote::Single;
                frame.text.push(character);
            }
            '"' if follows => {
                frame.quote = if frame.quote == Quote::Double {
                    Quote::None
                } else {
                    Quote::Double
                };
                frame.text.push(character);
            }
            '(' if substitution && plain => {
                frame.parentheses += 1;
                frame.text.push(character);
            }
            ')' if substitution && plain => {
                if frame.parentheses == 0 {
                    // Inside a `case` this may be the end of a pattern.
                    unsure |= frame.cases > 0;
                    close(&mut open, &mut done, false);
                } else if frame.parentheses == 1 && frame.may_calculate && next == Some(')') {
                    at += 1;
                    close(&mut open, &mut done, true);
                } else {
                    frame.parentheses -= 1;
                    if frame.parentheses == 0 {
                        // The inner parenthesis closed alone: a subshell.
                        frame.may_calculate = false;
                    }
                    frame.text.push(character);
                }
            }
            other => frame.text.push(other),
        }
    }
    while open.len() > 1 {
        close(&mut open, &mut done, false);
    }
    if let Some(line) = open.pop() {
        done.push(Level {
            text: line.text,
            calculation: false,
        });
    }
    Read {
        levels: done,
        unsure,
    }
}

/// Whether some word of a command is a program that reads a word of its
/// own as a command line: a shell, or one of [`SECOND_READERS`].
fn has_second_reader(command: &str) -> bool {
    command
        .split(|character: char| {
            character.is_whitespace()
                || matches!(
                    character,
                    ';' | '|' | '&' | '<' | '>' | '(' | ')' | '`' | '\'' | '"' | '$' | '='
                )
        })
        .map(|word| word.rsplit('/').next().unwrap_or(word))
        .any(|name| SHELLS.contains(&name) || SECOND_READERS.contains(&name))
}

/// Whether a word of a command is a path that is put together
/// ([`super::Pattern::VariableInPath`]), on any level of the line. Single
/// quotes are honoured; where the command hands its words to a second
/// reader, the line is also read without regard to them, and either
/// reading asks. A substitution whose end cannot be told asks.
/// `directory` is where the call runs, if that is known: a relative word
/// is read from there, and from each directory the command changes to
/// before the word ([`Bases`]).
pub(super) fn builds_a_path(command: &str, directory: Option<&str>) -> bool {
    let finds = |quoted: bool| {
        let read = levels(command, quoted);
        read.unsure
            || read.levels.iter().any(|level| {
                let mut bases = Bases::of(directory);
                level
                    .text
                    .split(|character: char| {
                        character.is_whitespace()
                            || matches!(character, ';' | '|' | '&' | '<' | '>')
                    })
                    .filter(|word| !word.is_empty())
                    .any(|word| {
                        let built = word.contains('/') && is_built(word, level.calculation, &bases);
                        bases.read(&word.replace(['"', '\''], ""));
                        built
                    })
            })
    };
    finds(true) || (has_second_reader(command) && finds(false))
}

/// What stands for a variable or a substitution in a word that is judged.
/// It can stand for any text, as a wildcard does ([`as_a_glob`]), but it is
/// none: a `*` that is written in a path is a wildcard of the shell, which
/// other rules read, and no variable.
const ANYTHING: char = '\u{1}';

/// A part of a path with each variable in it as the wildcard `*`.
fn as_a_glob(part: &str) -> String {
    part.replace(ANYTHING, "*")
}

/// A word with its quotes taken off and each variable and substitution
/// written as [`ANYTHING`]: `$name`, `${…}` (whatever stands in it, a `/`
/// and a `:` too), the marks of the levels, a backtick, and the special
/// parameters. `$HOME` and `${HOME}` are written as `~`: that variable
/// says what it is. A `$` before anything else (the end of a regular
/// expression, the `$` of `$'…'`) stays or goes without a mark.
fn with_wildcards(word: &str) -> String {
    let characters: Vec<char> = word.chars().collect();
    let mut out = String::with_capacity(word.len());
    let mut at = 0;
    while let Some(&character) = characters.get(at) {
        at += 1;
        match character {
            '"' | '\'' => {}
            // What a backslash stands in front of is that character.
            '\\' => {
                if let Some(&escaped) = characters.get(at) {
                    out.push(escaped);
                    at += 1;
                }
            }
            '`' => out.push(ANYTHING),
            '$' => match characters.get(at) {
                Some('{') => {
                    let mut depth = 0_usize;
                    let from = at;
                    while let Some(&inner) = characters.get(at) {
                        at += 1;
                        match inner {
                            '{' => depth += 1,
                            '}' => depth = depth.saturating_sub(1),
                            _ => {}
                        }
                        if depth == 0 {
                            break;
                        }
                    }
                    let name: String = characters[from..at].iter().collect();
                    out.push(if name == "{HOME}" { '~' } else { ANYTHING });
                }
                Some('(') => {
                    // The mark of a substitution.
                    while let Some(&inner) = characters.get(at) {
                        at += 1;
                        if inner == ')' {
                            break;
                        }
                    }
                    out.push(ANYTHING);
                }
                Some(first) if first.is_ascii_alphanumeric() || *first == '_' => {
                    let from = at;
                    while characters
                        .get(at)
                        .is_some_and(|next| next.is_ascii_alphanumeric() || *next == '_')
                    {
                        at += 1;
                    }
                    let name: String = characters[from..at].iter().collect();
                    out.push(if name == "HOME" { '~' } else { ANYTHING });
                }
                Some('$' | '?' | '#' | '@' | '*' | '-') => {
                    at += 1;
                    out.push(ANYTHING);
                }
                Some('"' | '\'') => {}
                _ => out.push('$'),
            },
            other => out.push(other),
        }
    }
    out
}

/// Whether one word with a `/` in it is a path that is put together.
/// What stands in front of the path in the word (`--directory=`, `OUT=`)
/// is cut off, an address is none, and the pieces between `:` (a list of
/// directories, a mount, `host:path`) are judged one by one
/// ([`piece_is_built`]). `bases` are the directories the command can run
/// in where the word stands.
fn is_built(word: &str, calculation: bool, bases: &Bases) -> bool {
    let written = with_wildcards(word);
    if !written.contains('/') || written.contains("://") {
        return false;
    }
    // Behind the name of an option or a variable that gets a value.
    let first = written.find('/').unwrap_or(written.len());
    let start = written[..first]
        .rfind('=')
        .filter(|at| !written[..*at].contains(ANYTHING))
        .map_or(0, |at| at + 1);
    written[start..]
        .split(':')
        .any(|piece| piece_is_built(piece, calculation, bases))
}

/// Whether the part at this place of a path stands directly below a
/// directory in which protected names lie: a home (`.ssh`, `.mimir-rs`),
/// `.local` in a home and a directory of the user's data (Mimir's
/// directories), or `/etc` (`ssh`). A variable alone there can be one of
/// them; four parts down in a project it cannot.
fn lies_where_names_lie(parts: &[&str], at: usize) -> bool {
    let Some(above) = at.checked_sub(1) else {
        return false;
    };
    is_home(parts, Some(above))
        || (stands_for(parts[above], ".local") && is_home(parts, above.checked_sub(1)))
        || is_user_directory_at(parts, above)
        || (above == 1 && parts[0].is_empty() && parts[1] == "etc")
}

/// Whether a path holds a part that is one variable alone where
/// protected names lie ([`lies_where_names_lie`]), read as it stands with
/// `.` and `..` taken out.
fn hides_a_whole_name(path: &str) -> bool {
    let parts = plain_components(path);
    parts.iter().enumerate().any(|(at, part)| {
        let mut characters = part.chars();
        characters.next() == Some(ANYTHING)
            && characters.next().is_none()
            && lies_where_names_lie(&parts, at)
    })
}

/// Whether a part of a path that glues written characters to a variable
/// (`.ss*`, `*h`, `id_ed*`) can be a protected name, with the variable
/// read as a wildcard: what such a wildcard would be refused or asked
/// for. A variable can also stand for the dot a hidden name begins with,
/// which a wildcard of a shell cannot: a part that is nothing but an end
/// of `.ssh` behind a variable counts (`$(printf .ss)h`). `$name.$ext`
/// does not: the dot stands between two variables.
fn can_hide(part: &str, below_etc: bool) -> bool {
    let glob = as_a_glob(part);
    let fits = |name: &str| Glob::of(&glob).and_then(|glob| glob.names_of(name));
    let only_an_end = {
        let end = part.trim_start_matches(ANYTHING);
        !end.is_empty() && !end.contains(ANYTHING)
    };
    (fits(".ssh").is_some() && (part.starts_with('.') || only_an_end))
        || (below_etc && fits("ssh").is_some_and(|named| named >= 2))
        || names_key(&glob)
        || is_glob_of_own(&glob, names::DIRECTORY)
        || is_host_directory(&glob)
}

/// Whether one piece of a word is a path that is put together: a part of
/// it can hide a protected name behind a variable ([`can_hide`]), or a
/// part is a variable alone directly below a directory in which such
/// names lie ([`lies_where_names_lie`]), or a part is two variables glued
/// to each other, which make a name of their pieces anywhere. The
/// variable a path begins with stands for a whole directory (`$dir/x`,
/// `"$out"/$f`) and is an everyday one, and so is the name of a user
/// (`/home/$USER/x`). A relative piece is read from each directory the
/// command can run in (`bases`): `.config/$m/x` from a home is
/// `~/.config/$m/x`. In a calculation a `/` divides; only what begins
/// like a path counts there (bash reads `$((cmd) )` as a command, and so
/// must this).
fn piece_is_built(piece: &str, calculation: bool, bases: &Bases) -> bool {
    if !piece.contains('/') || !piece.contains(ANYTHING) {
        return false;
    }
    let begins_like_a_path = piece.starts_with('/')
        || piece.starts_with('~')
        || piece.starts_with("./")
        || piece.starts_with("../");
    if calculation && !begins_like_a_path {
        return false;
    }
    let parts: Vec<&str> = piece.split('/').collect();
    let at_root = |name: &str| parts[0].is_empty() && parts.get(1) == Some(&name);
    let glued = parts.iter().enumerate().any(|(at, part)| {
        if !part.contains(ANYTHING) {
            return false;
        }
        if part.chars().all(|character| character == ANYTHING) {
            // Two variables glued to each other make a name of their
            // pieces, wherever they stand (`$a$b/x`). One alone is read
            // below.
            part.chars().count() > 1
        } else {
            can_hide(part, at == 2 && at_root("etc"))
        }
    });
    if glued {
        return true;
    }
    // A variable alone: as the piece stands, and a relative one from
    // every directory the command can run in. What begins with a
    // variable or a dash is no relative path.
    let relative = !piece.starts_with(['/', '~', '-', ANYTHING]);
    hides_a_whole_name(piece)
        || (relative
            && bases
                .each()
                .any(|(base, _)| hides_a_whole_name(&format!("{}/{piece}", with_wildcards(base)))))
}

#[cfg(test)]
mod tests;
