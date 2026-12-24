//! The reading of a command line for its programs ([`super`]): every word
//! as it was written, redirections left out, and the command lines inside
//! substitutions handed back. The scripts of the checking hook on a host
//! read the same way (`sx`, `me`, `ar`, `ns`).

use super::{is_descriptor, plain_program, Command, End, Word};

/// The characters from `from` up to `to`, both bounded by the end.
fn slice(chars: &[char], from: usize, to: usize) -> String {
    let to = to.min(chars.len());
    if from >= to {
        String::new()
    } else {
        chars[from..to].iter().collect()
    }
}

/// Where a character stands next, from `from` on.
fn find(chars: &[char], from: usize, wanted: char) -> Option<usize> {
    chars
        .get(from..)?
        .iter()
        .position(|one| *one == wanted)
        .map(|place| place + from)
}

/// Where what follows the bracket at `at` and its partner begins; the end
/// of the text where it has none. Quotes and backslashes are stepped over.
/// The scripts: `me`.
fn closing(chars: &[char], mut at: usize, open: char) -> usize {
    let close = if open == '(' { ')' } else { '}' };
    let count = chars.len();
    let mut depth = 0_usize;
    while at < count {
        match chars[at] {
            '\\' => {
                at += 2;
                continue;
            }
            '\'' => {
                at = find(chars, at + 1, '\'').map_or(count, |end| end + 1);
                continue;
            }
            '"' => {
                at += 1;
                while at < count && chars[at] != '"' {
                    at += if chars[at] == '\\' { 2 } else { 1 };
                }
            }
            one if one == open => depth += 1,
            one if one == close => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
        at += 1;
    }
    count
}

/// Where what follows the arithmetic `$((…))` at `at` begins; `None` where
/// what stands there is a substitution of commands. It is arithmetic only
/// where its two brackets close together and nothing inside closes more
/// than it opened: `$((a); (b))` runs two commands. The scripts: `ar`.
fn arithmetic(chars: &[char], at: usize) -> Option<usize> {
    let end = closing(chars, at + 1, '(');
    let opens = chars.get(at..at + 3) == Some(&['$', '(', '('][..]);
    if !(opens && end >= at + 5 && chars[end - 2] == ')' && chars[end - 1] == ')') {
        return None;
    }
    let mut depth = 0_i32;
    for one in &chars[at + 3..end - 2] {
        match one {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(end)
}

/// What stands between a bracket and its partner at `end`, or up to the
/// end of the text where it has none.
fn inside_of(chars: &[char], from: usize, end: usize) -> String {
    if end > 0 && chars.get(end - 1) == Some(&')') {
        slice(chars, from, end - 1)
    } else {
        slice(chars, from, end)
    }
}

/// The command lines of the substitutions in a text that a shell expands:
/// `$(…)` and backticks. The scripts: `ns`.
fn substitutions(chars: &[char], nested: &mut Vec<String>) {
    let count = chars.len();
    let mut at = 0;
    while at < count {
        match chars[at] {
            '\\' => at += 2,
            '`' => {
                let mut end = at + 1;
                while end < count && chars[end] != '`' {
                    end += if chars[end] == '\\' { 2 } else { 1 };
                }
                nested.push(slice(chars, at + 1, end));
                at = end + 1;
            }
            '$' if chars.get(at + 1) == Some(&'(') => match arithmetic(chars, at) {
                Some(end) => {
                    substitutions(&chars[at + 3..end - 2], nested);
                    at = end;
                }
                None => {
                    let end = closing(chars, at + 1, '(');
                    nested.push(inside_of(chars, at + 2, end));
                    at = end;
                }
            },
            _ => at += 1,
        }
    }
}

/// The operators of a redirection, the longer in front of its beginning.
const REDIRECTIONS: [&str; 12] = [
    "&>>", "&>", "<<<", "<<-", "<<", "<>", "<&", ">>", ">&", ">|", "<", ">",
];

/// The word of a here-document from `at` on, as it was written, and where
/// it ends.
fn heredoc_word(chars: &[char], mut at: usize) -> (String, usize) {
    while matches!(chars.get(at), Some(' ' | '\t')) {
        at += 1;
    }
    let start = at;
    loop {
        match chars.get(at) {
            Some('\\') => {
                if chars.get(at + 1).is_some_and(|next| *next != '\n') {
                    at += 2;
                } else {
                    break;
                }
            }
            Some(quote @ ('\'' | '"')) => match find(chars, at + 1, *quote) {
                Some(end) => at = end + 1,
                None => break,
            },
            Some(one)
                if !one.is_whitespace()
                    && !matches!(one, ';' | '|' | '&' | '<' | '>' | '(' | ')') =>
            {
                at += 1;
            }
            _ => break,
        }
    }
    (slice(chars, start, at), at)
}

/// What a reading is at.
#[derive(Default)]
struct Reader {
    commands: Vec<Command>,
    nested: Vec<String>,
    words: Vec<Word>,
    text: String,
    raw: String,
    /// A word is being read.
    has: bool,
    /// The next word is the target of a redirection.
    target: bool,
    /// The command that is being read is piped into.
    piped: bool,
    /// How many parentheses are open, and the fewest since the last command.
    depth: usize,
    floor: usize,
}

impl Reader {
    fn add(&mut self, text: &str, raw: &str) {
        self.text.push_str(text);
        self.raw.push_str(raw);
        self.has = true;
    }

    fn end_word(&mut self) {
        if self.has {
            if !self.target {
                let raw = std::mem::take(&mut self.raw);
                self.words.push(Word {
                    text: std::mem::take(&mut self.text),
                    plain: plain_program(&raw),
                    raw,
                });
            }
            self.target = false;
        }
        self.text.clear();
        self.raw.clear();
        self.has = false;
    }

    fn end_command(&mut self, pattern: bool, end: End) {
        self.end_word();
        self.target = false;
        let piped = std::mem::take(&mut self.piped);
        if !self.words.is_empty() {
            self.commands.push(Command {
                words: std::mem::take(&mut self.words),
                pattern,
                end,
                piped,
                depth: self.depth,
                floor: self.floor,
            });
            self.floor = self.depth;
        }
    }
}

/// Reads a line into its commands, each word as it was written, and the
/// command lines that stand inside it (the module says how). The scripts:
/// `sx`.
pub(in crate::command) fn read(text: &str) -> (Vec<Command>, Vec<String>) {
    let chars: Vec<char> = text.chars().collect();
    let count = chars.len();
    let mut reader = Reader::default();
    // The here-documents whose text begins behind the next line break: the
    // word that ends each, whether tabs in front of it count, and whether it
    // was quoted (then nothing in the text is expanded).
    let mut heredocs: Vec<(String, bool, bool)> = Vec::new();
    let mut at = 0;
    while at < count {
        let one = chars[at];
        let next = chars.get(at + 1).copied();
        match one {
            '\'' => {
                let end = find(&chars, at + 1, '\'').unwrap_or(count);
                reader.add(&slice(&chars, at + 1, end), &slice(&chars, at, end + 1));
                at = end + 1;
            }
            '"' => {
                let mut end = at + 1;
                let mut value = String::new();
                while end < count && chars[end] != '"' {
                    if chars[end] == '\\' && end + 1 < count {
                        let escaped = chars[end + 1];
                        if matches!(escaped, '$' | '`' | '"' | '\\') {
                            value.push(escaped);
                        } else if escaped != '\n' {
                            value.push('\\');
                            value.push(escaped);
                        }
                        end += 2;
                    } else if chars[end] == '$' && chars.get(end + 1) == Some(&'(') {
                        let close = closing(&chars, end + 1, '(');
                        value.push_str(&slice(&chars, end, close));
                        end = close;
                    } else {
                        value.push(chars[end]);
                        end += 1;
                    }
                }
                let end = end.min(count);
                substitutions(&chars[at + 1..end], &mut reader.nested);
                reader.add(&value, &slice(&chars, at, end + 1));
                at = end + 1;
            }
            '\\' => {
                // A backslash in front of a line break joins two lines.
                if next != Some('\n') {
                    let value: String = next.into_iter().collect();
                    reader.add(&value, &slice(&chars, at, at + 2));
                }
                at += 2;
            }
            '$' if next == Some('\'') => {
                let mut end = at + 2;
                while end < count && chars[end] != '\'' {
                    end += if chars[end] == '\\' { 2 } else { 1 };
                }
                reader.add(&slice(&chars, at + 2, end), &slice(&chars, at, end + 1));
                at = end + 1;
            }
            '$' if matches!(next, Some('(' | '{')) => {
                let open = if next == Some('(') { '(' } else { '{' };
                let end = closing(&chars, at + 1, open);
                let from = if open == '(' { at } else { at + 2 };
                substitutions(&chars[from.min(end)..end], &mut reader.nested);
                let whole = slice(&chars, at, end);
                reader.add(&whole, &whole);
                at = end;
            }
            '`' => {
                let mut end = at + 1;
                while end < count && chars[end] != '`' {
                    end += if chars[end] == '\\' { 2 } else { 1 };
                }
                reader.nested.push(slice(&chars, at + 1, end));
                let whole = slice(&chars, at, end + 1);
                reader.add(&whole, &whole);
                at = end + 1;
            }
            '<' | '>' if next == Some('(') => {
                let end = closing(&chars, at + 1, '(');
                reader.nested.push(inside_of(&chars, at + 2, end));
                let whole = slice(&chars, at, end);
                reader.add(&whole, &whole);
                at = end;
            }
            '<' | '>' | '&' if one != '&' || next == Some('>') => {
                // A redirection, wherever it stands, is no word of the
                // command, and neither is the descriptor in front of it.
                if reader.has && is_descriptor(&reader.raw) {
                    reader.has = false;
                }
                reader.end_word();
                let operator = REDIRECTIONS
                    .iter()
                    .find(|operator| {
                        operator
                            .chars()
                            .enumerate()
                            .all(|(offset, wanted)| chars.get(at + offset) == Some(&wanted))
                    })
                    .copied()
                    .unwrap_or("<");
                at += operator.len();
                if matches!(operator, "<<" | "<<-") {
                    let (word, end) = heredoc_word(&chars, at);
                    at = end;
                    let plain: String = word
                        .chars()
                        .filter(|quote| !matches!(quote, '\'' | '"' | '\\'))
                        .collect();
                    let quoted = plain != word;
                    heredocs.push((plain, operator == "<<-", quoted));
                } else {
                    reader.target = true;
                }
            }
            '#' if !reader.has => {
                at = find(&chars, at, '\n').unwrap_or(count);
            }
            ' ' | '\t' => {
                reader.end_word();
                at += 1;
            }
            '\n' | '\r' | ';' => {
                reader.end_command(false, End::Other);
                at += 1;
                if one == '\n' {
                    for (word, tabs, quoted) in heredocs.drain(..) {
                        let begin = at;
                        while at < count {
                            let end = find(&chars, at, '\n').unwrap_or(count);
                            let line = slice(&chars, at, end);
                            at = (end + 1).min(count);
                            let line = if tabs {
                                line.trim_start_matches('\t')
                            } else {
                                line.as_str()
                            };
                            if line == word {
                                break;
                            }
                        }
                        if !quoted {
                            substitutions(&chars[begin..at], &mut reader.nested);
                        }
                    }
                }
            }
            '&' => {
                let and = next == Some('&');
                reader.end_command(false, if and { End::And } else { End::Background });
                at += if and { 2 } else { 1 };
            }
            '|' => {
                let pipe = next != Some('|');
                reader.end_command(false, if pipe { End::Pipe } else { End::Other });
                reader.piped = pipe;
                at += if matches!(next, Some('|' | '&')) {
                    2
                } else {
                    1
                };
            }
            '(' => {
                if reader.has && reader.raw.ends_with('=') {
                    // The list of an array: no command.
                    let end = closing(&chars, at, '(');
                    substitutions(&chars[at..end], &mut reader.nested);
                    let whole = slice(&chars, at, end);
                    reader.add(&whole, &whole);
                    at = end;
                } else {
                    reader.end_command(false, End::Other);
                    reader.depth += 1;
                    at += 1;
                }
            }
            ')' => {
                if reader.depth > 0 {
                    reader.end_command(false, End::Other);
                    reader.depth -= 1;
                    reader.floor = reader.floor.min(reader.depth);
                } else {
                    // Nothing opened it: the pattern of a `case`, with the
                    // alternatives in front of it.
                    reader.end_command(true, End::Other);
                    for command in reader.commands.iter_mut().rev() {
                        if !(command.pattern || command.end == End::Pipe) {
                            break;
                        }
                        command.pattern = true;
                    }
                }
                at += 1;
            }
            other => {
                let mut buffer = [0_u8; 4];
                let written: &str = other.encode_utf8(&mut buffer);
                reader.add(written, written);
                at += 1;
            }
        }
    }
    reader.end_command(false, End::Other);
    (reader.commands, reader.nested)
}
