//! The program of a command: the one notion of it that every rule of the
//! judge asks (finding L1 of the third review of the judge and findings S1
//! to S3 of the second review of what landed, 24 December 2026;
//! `docs/SPEC.md`, "Das Programm eines Befehls").
//!
//! Before, each rule found the program in its own way, and each way had
//! spellings that went around it: `2>/dev/null rm x` (the descriptor was the
//! program), `time -p rm x` (the option was), `/bin/r[m] x`, `env -S'rm x'`,
//! `$X x`. The rule now, in the judge and in both scripts of the checking
//! hook on a host (`remote_hooks/check.py` and `check.pl`: `sx`, `pw`, `po`,
//! `wk`, `sj`), which the shared list `tests/data/bar_cases.json` of
//! `mimir-core` holds against each other:
//!
//! 1. **One routine skips what stands in front of a program** ([`walk`]):
//!    assignments (`A=1`, `a[0]=1`, `A+=x`), keywords, and the programs that
//!    run another one, each with the options it really has ([`TABLE`]:
//!    `time -p`, `env -i -u NAME A=1`, `sudo -u user`, `timeout -k 2 5`,
//!    `xargs -n 1`, …). `env -S` hands on a command line of its own. A
//!    wrapper that is in no table keeps the reading of before: every word
//!    behind it that can be the program is tried.
//! 2. **A program that is not written out cannot be read**
//!    ([`plain_program`]): a word in its place that holds a wildcard, a
//!    brace, any `$`, a backtick, `$'…'`, a backslash, or anything else that
//!    is no plain character. Such a command is [`is_unreadable`]: never
//!    simple, covered by no rule and no set, asked about, and denied on a
//!    host whose hook decides only its bar list. Only two forms that every
//!    shell resolves to one known name stay readable: a leading `~`, and a
//!    whole word in double quotes that is one variable with a plain path
//!    below it (`"$HOME/bin/tool"`: whatever the variable holds, the program
//!    is `tool`; without the quotes a shell would split the value).
//!
//! [`read()`] is a reading of its own, beside `lex` of [`super`]: it keeps
//! every word as it was written, takes comments, here-documents, arithmetic,
//! the lists of arrays and the patterns of `case` for what they are (none of
//! them is a program), and hands back the command lines that stand inside
//! substitutions. Redirections are no words of a command in it, wherever
//! they stand.

use super::{base_name, MAX_DEPTH, SHELLS, WRAPPERS, WRAPPERS_WITH_A_VALUE};

mod read;
mod table;

pub(super) use read::read;
use table::{Options, TABLE};

/// Words in front of a command that are not its program. `time` is none of
/// them: it takes options, and stands in [`TABLE`].
const KEYWORDS: [&str; 11] = [
    "{", "}", "!", "if", "then", "else", "elif", "do", "while", "until", "coproc",
];

/// How many programs one command is followed through, wrappers and the
/// words tried behind them counted. Beyond it the command is unreadable.
const MAX_WALK: usize = 64;

/// How many commands and nested command lines one reading follows.
const MAX_COMMANDS: usize = 4096;

/// A word of a command as something that can stand in the place of a
/// program.
pub(super) trait CommandWord {
    /// Its value, quotes taken off.
    fn text(&self) -> &str;
    /// The word as it was written; its value where only that is known.
    fn raw(&self) -> &str;
    /// The program it names where it stands in the place of one; `None`
    /// where that cannot be read.
    fn program(&self) -> Option<&str>;
}

/// A word of which only the value is known (the words `lex` gives): it is
/// taken as it stands.
impl CommandWord for String {
    fn text(&self) -> &str {
        self
    }
    fn raw(&self) -> &str {
        self
    }
    fn program(&self) -> Option<&str> {
        Some(self)
    }
}

/// A word with the way it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Word {
    text: String,
    raw: String,
    plain: Option<String>,
}

impl CommandWord for Word {
    fn text(&self) -> &str {
        &self.text
    }
    fn raw(&self) -> &str {
        &self.raw
    }
    fn program(&self) -> Option<&str> {
        self.plain.as_deref()
    }
}

/// One command of a line, redirections left out.
#[derive(Debug, Default)]
pub(super) struct Command {
    pub(super) words: Vec<Word>,
    /// It ended at a `)` nothing had opened: the pattern of a `case`, which
    /// runs nothing.
    pub(super) pattern: bool,
    /// What it ended at.
    pub(super) end: End,
    /// What the command in front of it writes is piped into it.
    pub(super) piped: bool,
    /// In how many parentheses it stands: a directory changed to inside of
    /// them holds only there.
    pub(super) depth: usize,
    /// The fewest there were since the command in front of it.
    pub(super) floor: usize,
}

/// What a command ends at, as far as it says where the next one runs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// A single `|`: it runs in a process of its own.
    Pipe,
    /// `&&`: the next one runs only if this one did what it was to do.
    And,
    /// `&`: it runs in a process of its own.
    Background,
    /// Anything else: `;`, `||`, a line break, a parenthesis, the end.
    #[default]
    Other,
}

/// Whether a word gives a variable its value: `NAME=value`, `NAME+=value`,
/// `name[index]=value`.
pub(super) fn is_assignment(word: &str) -> bool {
    if word.starts_with(|first: char| first.is_ascii_digit()) {
        return false;
    }
    let rest = word.trim_start_matches(|one: char| one.is_ascii_alphanumeric() || one == '_');
    if rest.len() == word.len() {
        return false;
    }
    let rest = match rest.strip_prefix('[') {
        Some(inside) => match inside.split_once(']') {
            Some((_, after)) => after,
            None => return false,
        },
        None => rest,
    };
    rest.strip_prefix('+').unwrap_or(rest).starts_with('=')
}

/// Whether a word directly in front of `<` or `>` belongs to the
/// redirection: the number of a descriptor (`2>`), or a name for one
/// (`{fd}>`).
pub(super) fn is_descriptor(word: &str) -> bool {
    if !word.is_empty() && word.chars().all(|digit| digit.is_ascii_digit()) {
        return true;
    }
    word.strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .is_some_and(is_name)
}

/// Whether a text is the name of a variable.
fn is_name(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// A character a program can be written with plainly, beside `/`.
fn is_plain(character: char) -> bool {
    character.is_ascii_alphanumeric()
        || matches!(character, '_' | '.' | '+' | ':' | ',' | '@' | '-')
}

/// The program a word names as it was written, or `None` where that cannot
/// be read (the module says which forms can). The scripts: `pw`.
pub(super) fn plain_program(raw: &str) -> Option<String> {
    // `[` and `[[` are programs of every shell, and a `$` alone is one.
    if matches!(raw, "[" | "[[" | "$") {
        return Some(raw.to_owned());
    }
    if let Some(path) = below_a_variable(raw) {
        return Some(path.to_owned());
    }
    // Plain quotes around plain characters are taken off.
    let mut plain = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(first) = rest.chars().next() {
        if matches!(first, '\'' | '"') {
            let inside = &rest[1..];
            let end = inside.find(first)?;
            if !inside[..end]
                .chars()
                .all(|character| is_plain(character) || character == '/')
            {
                return None;
            }
            plain.push_str(&inside[..end]);
            rest = &inside[end + 1..];
        } else {
            plain.push(first);
            rest = &rest[first.len_utf8()..];
        }
    }
    let name = plain.strip_prefix('~').unwrap_or(&plain);
    let readable = !name.is_empty()
        && name
            .chars()
            .all(|character| is_plain(character) || character == '/');
    readable.then_some(plain)
}

/// The path below the variable of a word that is, whole and in double
/// quotes, one variable with a plain path below it: `"$HOME/bin/tool"`,
/// `"${dir}/run"`.
fn below_a_variable(raw: &str) -> Option<&str> {
    let inside = raw.strip_prefix("\"$")?.strip_suffix('"')?;
    let path = match inside.strip_prefix('{') {
        Some(braced) => {
            let (name, path) = braced.split_once('}')?;
            is_name(name).then_some(path)?
        }
        None => {
            let end = inside
                .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
                .unwrap_or(inside.len());
            is_name(&inside[..end]).then_some(&inside[end..])?
        }
    };
    let plain = path.starts_with('/')
        && path
            .split('/')
            .skip(1)
            .all(|part| !part.is_empty() && part.chars().all(is_plain));
    plain.then_some(path)
}

/// What stands behind the options of a program of [`TABLE`].
enum Behind {
    /// The program it runs stands at this place.
    Program(usize),
    /// It runs none here.
    Nothing,
    /// An option that is in no table: what follows cannot be told.
    Unreadable,
    /// It runs this command line (`env -S`).
    Line(String),
}

/// The command line `env -S` runs: its value, and the words behind it.
fn line_of<W: CommandWord>(first: Option<&str>, rest: &[W]) -> Behind {
    let mut parts: Vec<&str> = first.into_iter().collect();
    parts.extend(rest.iter().map(|word| word.text()));
    Behind::Line(parts.join(" "))
}

/// Reads the options of the program at `at`. The scripts: `po`.
fn behind<W: CommandWord>(words: &[W], at: usize, options: &Options) -> Behind {
    let mut next = at + 1;
    while let Some(word) = words.get(next) {
        let text = word.text();
        if text == "--" {
            next += 1;
            break;
        }
        // `env -` is `env -i`.
        if options.name == "env" && text == "-" {
            next += 1;
            continue;
        }
        if let Some(long) = text.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (long, None),
            };
            if options.name == "env" && "split-string".starts_with(name) {
                return line_of(value, words.get(next + 1..).unwrap_or(&[]));
            }
            let known = || {
                options
                    .long_flags
                    .iter()
                    .chain(options.long_values)
                    .copied()
            };
            // A long option by any beginning that only one has, as getopt
            // takes it.
            let meant: Vec<&str> = if known().any(|option| option == name) {
                vec![name]
            } else {
                known().filter(|option| option.starts_with(name)).collect()
            };
            let [meant] = meant.as_slice() else {
                return Behind::Unreadable;
            };
            let alone = value.is_some() || options.long_flags.iter().any(|flag| flag == meant);
            next += if alone { 1 } else { 2 };
        } else if text.len() > 1 && text.starts_with('-') {
            let mut step = 1;
            for (offset, option) in text.char_indices().skip(1) {
                let after = &text[offset + option.len_utf8()..];
                // `-e`, `-i` and `-l` of xargs take a value only glued.
                if options.name == "xargs" && "eil".contains(option) {
                    break;
                }
                if options.ends.contains(option) {
                    return Behind::Nothing;
                }
                if options.name == "env" && option == 'S' {
                    let glued = (!after.is_empty()).then_some(after);
                    return line_of(glued, words.get(next + 1..).unwrap_or(&[]));
                }
                if options.values.contains(option) {
                    step = if after.is_empty() { 2 } else { 1 };
                    break;
                }
                if !options.flags.contains(option) {
                    return Behind::Unreadable;
                }
            }
            next += step;
        } else {
            break;
        }
    }
    if matches!(options.name, "env" | "sudo") {
        while words
            .get(next)
            .is_some_and(|word| is_assignment(word.text()))
        {
            next += 1;
        }
    }
    next += options.own_words;
    if next < words.len() {
        Behind::Program(next)
    } else {
        Behind::Nothing
    }
}

/// What following a command to its programs found.
#[derive(Debug, Default)]
pub(super) struct Walk {
    /// Where a program stands: each wrapper, and what it runs.
    pub(super) programs: Vec<usize>,
    /// Command lines the command runs: the script of `sh -c`, the words of
    /// `eval`, the value of `env -S`.
    pub(super) lines: Vec<String>,
    /// A word in the place of a program cannot be read.
    pub(super) unreadable: bool,
    /// More programs than are followed ([`MAX_WALK`]).
    pub(super) over: bool,
    steps: usize,
}

/// Follows the words of one command from `at` to its programs: the one
/// routine that says what a command runs. The scripts: `wk`.
pub(super) fn walk<W: CommandWord>(words: &[W], mut at: usize, found: &mut Walk) {
    while at < words.len() {
        found.steps += 1;
        if found.steps > MAX_WALK {
            found.unreadable = true;
            found.over = true;
            return;
        }
        while words
            .get(at)
            .is_some_and(|word| KEYWORDS.contains(&word.raw()) || is_assignment(word.raw()))
        {
            at += 1;
        }
        let Some(word) = words.get(at) else {
            return;
        };
        let Some(program) = word.program() else {
            found.unreadable = true;
            return;
        };
        let name = base_name(program);
        found.programs.push(at);
        if let Some(options) = TABLE.iter().find(|options| options.name == name) {
            match behind(words, at, options) {
                Behind::Program(next) => at = next,
                Behind::Nothing => return,
                Behind::Line(line) => {
                    found.lines.push(line);
                    return;
                }
                Behind::Unreadable => {
                    found.unreadable = true;
                    // Every later word that can be the program is still
                    // looked at for what it is (the scripts do that in
                    // their second reading, `ps`).
                    tried_behind(words, at, false, found);
                    return;
                }
            }
        } else if matches!(name, "busybox" | "toybox")
            && words
                .get(at + 1)
                .is_some_and(|applet| !applet.text().starts_with('-'))
        {
            at += 1;
        } else if name == "eval" {
            let line: Vec<&str> = words[at + 1..].iter().map(CommandWord::text).collect();
            found.lines.push(line.join(" "));
            return;
        } else if name == "su" || SHELLS.contains(&name) {
            if let Some(script) = script_of(&words[at + 1..], name == "su") {
                found.lines.push(script);
            }
            return;
        } else if name == "find" {
            for place in at + 1..words.len().saturating_sub(1) {
                if matches!(
                    words[place].text(),
                    "-exec" | "-execdir" | "-ok" | "-okdir"
                ) {
                    walk(words, place + 1, found);
                }
            }
            return;
        } else if WRAPPERS.contains(&name) {
            tried_behind(words, at, WRAPPERS_WITH_A_VALUE.contains(&name), found);
            return;
        } else {
            return;
        }
    }
}

/// Behind a wrapper whose options are in no table: the program is the first
/// word that is no option and no value. A word right behind an option, and
/// a number, may be a value or the program: each is followed as a program,
/// and the reading goes on behind it.
fn tried_behind<W: CommandWord>(words: &[W], wrapper: usize, value: bool, found: &mut Walk) {
    let mut values = usize::from(value);
    let mut behind_option = false;
    for place in wrapper + 1..words.len() {
        let text = words[place].text();
        if text.starts_with('-') {
            behind_option = true;
            continue;
        }
        let may_be_a_value = std::mem::take(&mut behind_option)
            || text
                .chars()
                .next()
                .is_none_or(|first| first.is_ascii_digit());
        if may_be_a_value {
            walk(words, place, found);
            continue;
        }
        if values > 0 {
            values -= 1;
            continue;
        }
        walk(words, place, found);
        return;
    }
}

/// The script a shell (or `su`) is handed behind its option `-c`: the first
/// word behind that option that is no option itself.
fn script_of<W: CommandWord>(arguments: &[W], su: bool) -> Option<String> {
    let mut has_c = false;
    let mut at = 0;
    while let Some(word) = arguments.get(at) {
        let text = word.text();
        at += 1;
        if has_c && matches!(text, "-o" | "+o" | "-O" | "+O") {
            at += 1;
        } else if has_c && !(text.len() > 1 && text.starts_with(['-', '+'])) {
            return Some(text.to_owned());
        } else if is_c_cluster(text) || (su && text == "--command") {
            has_c = true;
        } else if su {
            if let Some(script) = text.strip_prefix("--command=") {
                return Some(script.to_owned());
            }
        }
    }
    None
}

/// Whether a word is a cluster of short options with `c` among them.
fn is_c_cluster(text: &str) -> bool {
    text.strip_prefix('-').is_some_and(|letters| {
        letters.contains('c') && letters.chars().all(|letter| letter.is_ascii_alphabetic())
    })
}

/// Whether the program of some command of this line cannot be read: the
/// line itself, and every command line that stands inside it. The scripts:
/// `sj`.
pub(super) fn is_unreadable(command: &str) -> bool {
    let mut seen = 0;
    unreadable_in(command, 0, &mut seen)
}

fn unreadable_in(text: &str, depth: usize, seen: &mut usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    let (commands, mut nested) = read(text);
    for command in commands.iter().filter(|command| !command.pattern) {
        let mut found = Walk::default();
        walk(&command.words, 0, &mut found);
        if found.unreadable {
            return true;
        }
        nested.append(&mut found.lines);
    }
    *seen += nested.len() + commands.len();
    if *seen > MAX_COMMANDS {
        return true;
    }
    nested
        .iter()
        .any(|line| unreadable_in(line, depth + 1, seen))
}

#[cfg(test)]
mod tests;
