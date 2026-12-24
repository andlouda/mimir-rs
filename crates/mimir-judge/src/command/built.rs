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
}

impl Frame {
    fn new(opened: Opened) -> Self {
        Self {
            opened,
            text: String::new(),
            quote: Quote::None,
            parentheses: 0,
            may_calculate: false,
        }
    }
}

/// The levels of a command line, the innermost first and the line itself
/// last. One pass, with the open levels on a stack of its own: nesting of
/// any depth costs no more than the length of the text, and there is no
/// bound to run over.
///
/// The line itself is read without regard to its quotes: what stands in
/// single quotes may be read once more by a shell (`bash -c '…'`). Inside a
/// substitution quotes are followed, so that a `)` in them does not end it.
/// A substitution that is not closed ends with the text.
fn levels(command: &str) -> Vec<Level> {
    let joined = command.replace("\\\n", "");
    let characters: Vec<char> = joined.chars().collect();
    let mut done: Vec<Level> = Vec::new();
    let mut open = vec![Frame::new(Opened::Line)];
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
        // Inside single quotes of a substitution nothing has a meaning.
        if frame.opened == Opened::Dollar && frame.quote == Quote::Single {
            if character == '\'' {
                frame.quote = Quote::None;
            }
            frame.text.push(character);
            continue;
        }
        let plain = frame.opened != Opened::Dollar || frame.quote == Quote::None;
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
            '\'' if frame.opened == Opened::Dollar && plain => {
                frame.quote = Quote::Single;
                frame.text.push(character);
            }
            '"' if frame.opened == Opened::Dollar => {
                frame.quote = if frame.quote == Quote::Double {
                    Quote::None
                } else {
                    Quote::Double
                };
                frame.text.push(character);
            }
            '(' if frame.opened == Opened::Dollar && plain => {
                frame.parentheses += 1;
                frame.text.push(character);
            }
            ')' if frame.opened == Opened::Dollar && plain => {
                if frame.parentheses == 0 {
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
    done
}

/// Whether a word of a command is a path that is put together
/// ([`super::Pattern::VariableInPath`]), on any level of the line.
pub(super) fn builds_a_path(command: &str) -> bool {
    levels(command).iter().any(|level| {
        level
            .text
            .split(|character: char| {
                character.is_whitespace() || matches!(character, ';' | '|' | '&' | '<' | '>')
            })
            .filter(|word| word.contains('/'))
            .any(|word| is_built(word, level.calculation))
    })
}

/// Whether one word with a `/` in it is a path that is put together. Read
/// from the text as it stands, also in quotes: a shell may read them once
/// more.
///
/// A path below a variable that stands for a whole directory (`$HOME/notes`,
/// `"$dir"/x`, `${dir:-/tmp/a}/x`) is an everyday one and is none. A path
/// with a substitution in it is one wherever the substitution stands
/// (`$(pwd)/x` too): what a command prints is not written down. In a
/// calculation a `/` divides; only what begins like a path counts there
/// (bash reads `$((cmd) )` as a command, and so must this).
fn is_built(word: &str, calculation: bool) -> bool {
    let quote = |character| matches!(character, '"' | '\'');
    // Behind the name of an option or a variable that gets a value.
    let first = word.find('/').unwrap_or(word.len());
    let start = word[..first]
        .rfind('=')
        .filter(|at| !word[..*at].contains('$'))
        .map_or(0, |at| at + 1);
    let path = word[start..].trim_start_matches(quote);
    if path.starts_with("http://") || path.starts_with("https://") {
        return false;
    }
    let begins_like_a_path = path.starts_with('/')
        || path.starts_with('~')
        || path.starts_with("./")
        || path.starts_with("../");
    if calculation && !begins_like_a_path {
        return false;
    }
    let below = after_variable(path)
        .map(|rest| rest.trim_start_matches(quote))
        .filter(|rest| rest.starts_with('/'))
        .unwrap_or(path);
    has_variable(below)
}

/// What stands behind the variable a text begins with (`$name`, `${…}` with
/// everything up to its closing brace). `None` if it begins with none.
fn after_variable(text: &str) -> Option<&str> {
    let behind = text.strip_prefix('$')?;
    if !behind.starts_with('{') {
        let name = |character: char| character.is_ascii_alphanumeric() || character == '_';
        let rest = behind.trim_start_matches(name);
        return (rest.len() < behind.len()).then_some(rest);
    }
    let mut depth = 0_usize;
    for (at, byte) in behind.bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&behind[at + 1..]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether a text holds a variable or a substitution: `$name`, `${…}`,
/// `$(…)` or a backtick. A `$` before anything else (the end of a regular
/// expression) is none.
fn has_variable(text: &str) -> bool {
    text.contains('`')
        || text.match_indices('$').any(|(at, _)| {
            text[at + 1..].starts_with(|next: char| {
                next.is_ascii_alphanumeric() || matches!(next, '_' | '{' | '(')
            })
        })
}

#[cfg(test)]
mod tests;
