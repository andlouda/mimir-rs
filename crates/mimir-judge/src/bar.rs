//! The bar list of the checking hook (`docs/SPEC.md`, "Was der prüfende Hook
//! auf einem Host tut"): the commands that are denied on a host whose user
//! otherwise trusts the rules of Claude Code itself.
//!
//! A bar only ever takes away. It is read like the user's own patterns: one
//! too many denies too much, one too few is what must not happen.
//!
//! # The form of a rule
//!
//! The first word is the name of a program, compared without its directory;
//! `*` at its end stands for any ending (`mkfs*`). Every other word has to be
//! somewhere among the arguments, in any order ([`has`]); the second word of a
//! rule for `git` is its subcommand: `git reset --hard` is also `git -C x
//! reset --hard y`, and not a commit whose message says so. One rule is no
//! program: [`PIPE`], text handed to a shell.
//!
//! The same rules go to the scripts on a host as one word of the hook entry
//! ([`to_word`]), so that the bar holds while Mimir is away; the scripts
//! compare them the same way (`remote_hooks/check.py`, `check.pl`), and
//! `tests/data/bar_cases.json` of `mimir-core` holds the two against each
//! other.
//!
//! # A net, not a wall
//!
//! A script that is written into a file and then run, an alias, a program that
//! deletes under another name (`python -c`, `make clean`): none of these is
//! caught. The page says so.

use crate::command;

/// The rule for text handed to a shell (`curl … | sh`, `bash <(…)`).
pub const PIPE: &str = "@pipe_to_shell";
/// The word of a rule for an argument that begins with a colon: what `git
/// push` deletes on the remote (`git push origin :branch`). Written out,
/// because the colon separates the words of a rule ([`to_word`]).
pub const DELETED_REF: &str = "@deleted_ref";
/// The most rules of a bar list, and the most words of one.
pub const MAX_BARS: usize = 64;
pub const MAX_BAR_WORDS: usize = 4;
/// The most bytes of one word of a rule.
const MAX_BAR_WORD: usize = 48;
/// What the word of the hook entry with the bar list begins with.
pub const WORD_START: &str = "bar=";

/// The bar list that comes with Mimir, one rule a line: what destroys, and
/// what would get around the rest. Each with its reason.
///
/// - Files that are gone: `rm`, `rmdir`, `unlink`, `shred`, `truncate`,
///   `find -delete`.
/// - Whole disks: `dd`, `mkfs*`, `wipefs`, `fdisk`, `sfdisk`, `parted`,
///   `mkswap`, `cfdisk`, `sgdisk`.
/// - Work that was not committed, or commits on a remote: `git reset --hard`,
///   `git clean`, `git push` with force, `--mirror` or a deletion.
/// - Another user, for whom nothing here holds: `sudo`, `su`, `doas`,
///   `pkexec`, `run0`, `runuser`, `sg`.
/// - Rights and owners of a whole tree: `chmod -R`, `chown -R`, `chgrp -R`.
/// - The machine itself: `shutdown`, `reboot`, `poweroff`, `halt`,
///   `systemctl` with one of these, `init` and `telinit` with `0` or `6`.
/// - Commands nobody has read: text piped into a shell.
pub const DESTRUCTIVE: &[&str] = &[
    "rm",
    "rmdir",
    "unlink",
    "shred",
    "truncate",
    "find -delete",
    "dd",
    "mkfs*",
    "wipefs",
    "fdisk",
    "sfdisk",
    "parted",
    "mkswap",
    "cfdisk",
    "sgdisk",
    "git reset --hard",
    "git clean",
    "git push --force",
    "git push --force-with-lease",
    "git push -f",
    "git push --mirror",
    "git push --delete",
    "git push -d",
    "git push +*",
    "git push @deleted_ref",
    "sudo",
    "su",
    "doas",
    "pkexec",
    "run0",
    "runuser",
    "sg",
    "chmod -R",
    "chmod --recursive",
    "chown -R",
    "chown --recursive",
    "chgrp -R",
    "chgrp --recursive",
    "shutdown",
    "reboot",
    "poweroff",
    "halt",
    "systemctl poweroff",
    "systemctl reboot",
    "systemctl halt",
    "systemctl kexec",
    "init 0",
    "init 6",
    "telinit 0",
    "telinit 6",
    PIPE,
];

/// The rules of [`DESTRUCTIVE`] as lists of words.
pub fn destructive() -> Vec<Vec<String>> {
    DESTRUCTIVE
        .iter()
        .map(|rule| rule.split(' ').map(str::to_owned).collect())
        .collect()
}

/// Whether these words can be a rule: 1 to [`MAX_BAR_WORDS`] words of plain
/// characters, of which none has a meaning for a shell or for [`to_word`].
pub fn is_bar_words(words: &[String]) -> bool {
    if words.len() == 1 && words[0] == PIPE {
        return true;
    }
    (1..=MAX_BAR_WORDS).contains(&words.len())
        && words.iter().enumerate().all(|(at, word)| {
            if at > 0 && word == DELETED_REF {
                return true;
            }
            (1..=MAX_BAR_WORD).contains(&word.len())
                && word.chars().all(|character| {
                    character.is_ascii_alphanumeric()
                        || matches!(character, '-' | '_' | '.' | '+' | '*' | '=')
                })
                // A `*` only at the end, and never alone: that would be all.
                && word
                    .find('*')
                    .is_none_or(|at| at > 0 && at + 1 == word.len())
        })
        && !words[0].starts_with('-')
}

/// The rules as one word of the hook entry: `bar=rm,git:push:-f`. `None`
/// where the word could not say all of them: no rule, more than [`MAX_BARS`],
/// or one that can be none. Never a shorter list than the one that was given:
/// what an entry does not name is not barred while Mimir is away (finding H2
/// of the review of 25 December 2026).
pub fn to_word(bar: &[Vec<String>]) -> Option<String> {
    let whole = (1..=MAX_BARS).contains(&bar.len()) && bar.iter().all(|rule| is_bar_words(rule));
    whole.then(|| {
        let rules: Vec<String> = bar.iter().map(|rule| rule.join(":")).collect();
        format!("{WORD_START}{}", rules.join(","))
    })
}

/// The rules of such a word; `None` for one that is not exactly as
/// [`to_word`] writes it.
pub fn from_word(word: &str) -> Option<Vec<Vec<String>>> {
    let rules: Vec<Vec<String>> = word
        .strip_prefix(WORD_START)?
        .split(',')
        .map(|rule| rule.split(':').map(str::to_owned).collect())
        .collect();
    (to_word(&rules).as_deref() == Some(word)).then_some(rules)
}

/// Whether a rule names a command: its program and its arguments.
pub fn names(rule: &[String], program: &str, arguments: &[String]) -> bool {
    let Some((wanted, needs)) = rule.split_first() else {
        return false;
    };
    let is_program = match wanted.strip_suffix('*') {
        Some(start) => program.starts_with(start),
        None => program == wanted,
    };
    if !is_program {
        return false;
    }
    match needs.split_first() {
        // The subcommand of git, and what stands behind it: "clean" in the
        // message of a commit is none.
        Some((subcommand, needs)) if program == "git" => {
            let Some(at) = git_subcommand(arguments) else {
                return false;
            };
            arguments[at] == *subcommand && needs.iter().all(|need| has(need, &arguments[at + 1..]))
        }
        _ => needs.iter().all(|need| has(need, arguments)),
    }
}

/// Options of git in front of the subcommand that take the next word.
const GIT_VALUES: [&str; 8] = [
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--super-prefix",
    "--config-env",
    "--attr-source",
];

/// Where the subcommand of a git command stands.
fn git_subcommand(arguments: &[String]) -> Option<usize> {
    let mut at = 0;
    while let Some(argument) = arguments.get(at) {
        if GIT_VALUES.contains(&argument.as_str()) {
            at += 2;
        } else if argument.starts_with('-') {
            at += 1;
        } else {
            return Some(at);
        }
    }
    None
}

/// Whether a word of a rule is among the arguments: as it stands; a long
/// option also with a value behind `=` or shortened, as programs take it
/// (`--forc`, `--m`); a short one in a cluster (`-fd`); one that ends in `*` as the
/// beginning of an argument; [`DELETED_REF`] as an argument that begins with
/// a colon and names something behind it.
fn has(need: &str, arguments: &[String]) -> bool {
    let short = need
        .strip_prefix('-')
        .filter(|letter| letter.len() == 1 && *letter != "-");
    arguments.iter().any(|argument| {
        if need == DELETED_REF {
            return argument.len() > 1 && argument.starts_with(':');
        }
        if argument == need {
            return true;
        }
        if let Some(start) = need.strip_suffix('*') {
            return argument.starts_with(start);
        }
        if let Some(letter) = short {
            return argument.starts_with('-')
                && !argument.starts_with("--")
                && argument.contains(letter);
        }
        // By any beginning: `--m` is `--mirror` for git, and a beginning
        // that two options share is an error there, so barring it costs
        // nothing (finding S9 of the second review of what landed, 24
        // December 2026: more than three characters were wanted).
        need.starts_with("--")
            && argument.starts_with("--")
            && argument.len() > 2
            && (need.starts_with(argument.split('=').next().unwrap_or(argument))
                || argument
                    .strip_prefix(need)
                    .is_some_and(|rest| rest.starts_with('=')))
    })
}

/// Whether the arguments of a `git` command are those of a push that forces
/// or deletes, in any spelling the rules of [`DESTRUCTIVE`] for `git push`
/// name: the question of the judge for it and the bar are one notion.
pub fn forces_or_deletes(arguments: &[String]) -> bool {
    DESTRUCTIVE
        .iter()
        .filter(|rule| rule.starts_with("git push "))
        .any(|rule| {
            let rule: Vec<String> = rule.split(' ').map(str::to_owned).collect();
            names(&rule, "git", arguments)
        })
}

/// Whether a command is on the bar list, by the reading of
/// [`command::judge`]: through wrappers, chains, nested shells and quotes.
pub fn bars(text: &str, bar: &[Vec<String>]) -> bool {
    command::is_barred(text, bar)
}

/// Whether the name of a barred program stands anywhere in a text as a word of
/// its own: for a command that cannot be read to its end.
pub fn spells_a_bar(text: &str, bar: &[Vec<String>]) -> bool {
    let plain: String = text
        .chars()
        .filter(|character| !matches!(character, '\'' | '"' | '\\'))
        .collect();
    plain
        .split(|character: char| {
            character.is_whitespace()
                || matches!(
                    character,
                    ';' | '|'
                        | '&'
                        | '<'
                        | '>'
                        | '('
                        | ')'
                        | '`'
                        | '$'
                        | '{'
                        | '}'
                        | ','
                        | '/'
                        | '='
                )
        })
        .filter(|word| !word.is_empty())
        .any(|word| {
            bar.iter()
                .filter_map(|rule| rule.first())
                .any(|program| names(std::slice::from_ref(program), word, &[]))
        })
}
