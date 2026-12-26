//! Named sets of approvals (`docs/SPEC.md`, "Freigabe-Sets"): which commands
//! an AI may run in a pane without a question, bundled under a name, so that
//! the user can switch the bundle on for a pane.
//!
//! A set is a list of allow rules for the judge of commands and nothing else.
//! It holds no command that Mimir would run, no sequence and no template. It
//! is asked last and only for a command that is simple, has no danger and
//! names nothing barred ([`crate::command::Judgment::may_be_ruled`]); it can
//! never say more than "this one needs no question".
//!
//! # Two forms of a rule
//!
//! - **By its beginning**, as an approval rule: the words the command begins
//!   with, whatever follows ([`SetRule::only`] is `None`). That is what the
//!   answer "into the set" to a question writes.
//! - **Closed** ([`Shape`]): beside those words nothing but the options
//!   written in the rule, and names below the directory the pane works in. A
//!   program that would run another one, or write, does it by an option that
//!   is not in the list, and then the command is asked about.
//!
//! # The set that comes with Mimir
//!
//! [`review`] has closed rules only. It is part of the program and no entry
//! of the store: nobody can change it from outside. It holds no `git`, and
//! that is on purpose: `git status`, `git diff`, `git show`, `git log` and
//! `git blame` can run programs that the configuration of the repository
//! names (`core.fsmonitor`, `filter.<name>.clean`, `gpg.program`, the
//! transport of a partial clone), whatever the arguments say. A repository
//! under review is just the one not to trust with that. Who wants them
//! unasked puts them into a set of their own.
//!
//! Nothing here starts a program; [`read_file`] and [`write_file`] are the
//! only ones that open a file, one the user named.

use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::audit::is_profile_id;
use crate::command;

/// The kind of the entries of the user's sets, one entry each.
pub const SET_KIND: &str = "approval_set";
/// The kind of the entries that say which sets the user chose for the pane
/// that shows a session.
pub const PANE_SETS_KIND: &str = "pane_sets";
/// The id of the set that comes with Mimir, in the place of the id of an
/// entry.
pub const REVIEW: &str = "review_read_only";

/// The most rules a set may have, and the most sets the user may keep.
pub const MAX_RULES: usize = 64;
pub const MAX_SETS: usize = 32;
/// The most sets that may be on in one pane.
pub const MAX_PANE_SETS: usize = 8;
/// The most characters of the name and of the description of a set.
pub const MAX_NAME: usize = 48;
pub const MAX_DESCRIPTION: usize = 300;
/// The most bytes of a file with a set.
pub const MAX_FILE: usize = 64 << 10;
/// The most bytes of one argument a closed rule takes.
const MAX_ARGUMENT: usize = 1024;
/// The most options a closed rule may list, and how long the id of a rule may
/// be.
const MAX_OPTIONS: usize = 48;
const MAX_RULE_ID: usize = 40;
/// The version of the form of a file with a set.
const FILE_VERSION: u32 = 1;

/// One rule of a set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetRule {
    /// What the audit log calls the rule: a word of its own in the set.
    pub id: String,
    /// The words the command begins with, compared as whole words.
    pub words: Vec<String>,
    /// What may stand behind them; `None`: anything the judge lets a rule
    /// cover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Shape>,
}

/// What a closed rule lets stand behind its words.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    /// The options, each as it is written: `-n`, `--color`. One that ends in
    /// `=` takes any plain value behind it (`--color=`); `-#` stands for a
    /// number (`-20`). Short ones may stand together (`-la`) where each of
    /// them is listed. An abbreviated long option is not the option.
    pub options: Vec<String>,
    /// Whether words that are no options may follow: names below the
    /// directory of the pane, numbers, the text `grep` looks for
    /// ([`is_plain_argument`]).
    pub paths: bool,
}

impl Shape {
    /// Whether these words may stand behind those of the rule.
    fn takes(&self, rest: &[String]) -> bool {
        rest.iter().all(|word| {
            if word.starts_with('-') {
                self.takes_option(word)
            } else {
                self.paths && is_plain_argument(word)
            }
        })
    }

    fn has(&self, option: &str) -> bool {
        self.options.iter().any(|known| known == option)
    }

    fn takes_option(&self, word: &str) -> bool {
        if self.has(word) && !word.ends_with('=') {
            return true;
        }
        if word.starts_with("--") {
            return word.split_once('=').is_some_and(|(name, value)| {
                self.has(&format!("{name}=")) && is_plain_argument(value)
            });
        }
        let letters = &word[1..];
        if letters.is_empty() {
            return false;
        }
        if letters.chars().all(|character| character.is_ascii_digit()) {
            return self.has("-#");
        }
        letters
            .chars()
            .all(|letter| self.has(&format!("-{letter}")))
    }

    fn is_sound(&self) -> bool {
        self.options.len() <= MAX_OPTIONS
            && self.options.iter().all(|option| {
                (2..=64).contains(&option.len())
                    && option.starts_with('-')
                    && option.chars().all(|character| {
                        character.is_ascii_alphanumeric() || matches!(character, '-' | '=' | '#')
                    })
                    // `=` only behind the name of a long option.
                    && option.find('=').is_none_or(|at| {
                        at + 1 == option.len() && option.starts_with("--") && at > 2
                    })
                    && (!option.contains('#') || option == "-#")
            })
    }
}

/// Whether a word behind a closed rule is a plain one: no option, and no name
/// that leads out of the directory of the pane or to a hidden file. Letters,
/// digits and a few signs only, so that no shell writes it out into other
/// words: a `*` could stand for a file that is named like an option. A blank
/// can only come out of quotes. What is not such a word is asked about.
fn is_plain_argument(word: &str) -> bool {
    (1..=MAX_ARGUMENT).contains(&word.len())
        && !word.starts_with('-')
        && word.chars().all(|character| {
            character.is_ascii_alphanumeric()
                || matches!(
                    character,
                    ' ' | '-' | '_' | '.' | '/' | ':' | '@' | '%' | '+' | ',' | '='
                )
        })
        // `/etc`, `HEAD:/x`, `if=/dev/sda`.
        && !word
            .split([':', '=', ',', ' '])
            .any(|part| part.starts_with('/'))
        // `..`, `.env`, `src/.git/config`; `.` itself is the directory.
        && !word
            .split(['/', ':', '=', ',', ' '])
            .any(|name| name.starts_with('.') && name != ".")
}

impl SetRule {
    /// Whether the rule covers the words of a simple command. That the
    /// command is one a rule may cover at all the caller has made sure of.
    pub fn covers(&self, words: &[String]) -> bool {
        command::covers(&self.words, words)
            && self
                .only
                .as_ref()
                .is_none_or(|shape| shape.takes(&words[self.words.len()..]))
    }

    /// The rule in one line: its words, then `…` where anything may follow,
    /// or else the options in brackets and `.` where names below the
    /// directory may.
    pub fn text(&self) -> String {
        let mut text = self.words.join(" ");
        match &self.only {
            None => text.push_str(" \u{2026}"),
            Some(shape) => {
                if !shape.options.is_empty() {
                    text.push_str(&format!(" [{}]", shape.options.join(" ")));
                }
                if shape.paths {
                    text.push_str(" .");
                }
            }
        }
        text
    }

    /// Whether it is a rule that can be: words that make a simple command
    /// without a danger today, whatever was so when it was written.
    fn is_sound(&self) -> bool {
        is_rule_id(&self.id)
            && command::is_rule_words(&self.words)
            // A shell runs whatever it is handed: a set names programs.
            && self.words.first().is_some_and(|program| {
                let name = program.rsplit('/').next().unwrap_or(program);
                !command::SHELLS.contains(&name)
            })
            && self.only.as_ref().is_none_or(Shape::is_sound)
    }
}

/// Whether a text can be the id of a rule: a word of small letters, digits
/// and `_`.
fn is_rule_id(id: &str) -> bool {
    (1..=MAX_RULE_ID).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// Whether a text names a set: the one that comes with Mimir, or the id of an
/// entry.
pub fn is_set_id(id: &str) -> bool {
    id == REVIEW || is_profile_id(id)
}

/// What the audit log says of a command a set let through: the set and the
/// rule, by their ids.
pub fn allowed_by(set: &str, rule: &str) -> String {
    format!("set:{set}:{rule}")
}

/// What the audit log says beside the user switching a set, or saving one:
/// which.
pub fn named_in_log(set: &str) -> String {
    format!("set:{set}")
}

/// Whether a text is one of [`allowed_by`] or [`named_in_log`], and which set
/// and rule it names.
pub fn read_allowed_by(by: &str) -> Option<(&str, Option<&str>)> {
    let named = by.strip_prefix("set:")?;
    let (set, rule) = match named.split_once(':') {
        Some((set, rule)) => (set, Some(rule)),
        None => (named, None),
    };
    (is_set_id(set) && rule.is_none_or(is_rule_id)).then_some((set, rule))
}

/// What an entry of kind [`SET_KIND`] holds. No secret.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetValue {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub rules: Vec<SetRule>,
    /// It came from a file and the user has not said yes to it yet: it
    /// allows nothing and cannot be switched on. Left out otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unconfirmed: bool,
}

impl SetValue {
    /// A set of this name without a rule, or `None` for a name that is none.
    pub fn named(name: &str) -> Option<Self> {
        let set = Self {
            name: one_line(name, MAX_NAME),
            ..Self::default()
        };
        set.is_sound().then_some(set)
    }

    /// Whether it is one Mimir could have written. One rule that is none
    /// makes the whole set one that is not used.
    pub fn is_sound(&self) -> bool {
        let mut ids: Vec<&str> = self.rules.iter().map(|rule| rule.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        !self.name.is_empty()
            && self.name == one_line(&self.name, MAX_NAME)
            && self.description == one_line(&self.description, MAX_DESCRIPTION)
            && self.rules.len() <= MAX_RULES
            && ids.len() == self.rules.len()
            && self.rules.iter().all(SetRule::is_sound)
    }

    /// Adds a rule by its beginning, as the user answered a question.
    /// `false` if these words can be no rule or the set is full; `true` if
    /// it is in the set afterwards.
    pub fn add_beginning(&mut self, words: &[String]) -> bool {
        if self
            .rules
            .iter()
            .any(|rule| rule.words == words && rule.only.is_none())
        {
            return true;
        }
        if !command::is_rule_words(words) || self.rules.len() >= MAX_RULES {
            return false;
        }
        let id = self.free_rule_id(words);
        self.rules.push(SetRule {
            id,
            words: words.to_vec(),
            only: None,
        });
        true
    }

    /// A word for a rule of these words that the set does not have yet:
    /// `git_diff`, `git_diff_2`.
    fn free_rule_id(&self, words: &[String]) -> String {
        let mut plain: String = words
            .join("_")
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() {
                    character.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        // Room for the number behind it.
        plain.truncate(MAX_RULE_ID - 4);
        let taken = |id: &str| self.rules.iter().any(|rule| rule.id == id);
        if !taken(&plain) {
            return plain;
        }
        (2..=MAX_RULES + 1)
            .map(|number| format!("{plain}_{number}"))
            .find(|id| !taken(id))
            .unwrap_or(plain)
    }

    /// The set as the content of a file, to be read by a person as well.
    pub fn to_file(&self) -> Vec<u8> {
        let file = SetFile {
            mimir_approval_set: FILE_VERSION,
            name: self.name.clone(),
            description: self.description.clone(),
            rules: self.rules.clone(),
        };
        let mut bytes = serde_json::to_vec_pretty(&file).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }

    /// A set from the content of a file: not confirmed, whatever the file
    /// says. `None` for a file that is too large, is none of this form, or
    /// has a rule that could not be one: nothing is left out silently.
    pub fn from_file(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_FILE {
            return None;
        }
        let file: SetFile = serde_json::from_slice(bytes).ok()?;
        let set = Self {
            name: file.name,
            description: file.description,
            rules: file.rules,
            unconfirmed: true,
        };
        (file.mimir_approval_set == FILE_VERSION && set.is_sound()).then_some(set)
    }
}

/// A file with a set. No secret, no id and nothing of this device in it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetFile {
    mimir_approval_set: u32,
    name: String,
    #[serde(default)]
    description: String,
    rules: Vec<SetRule>,
}

/// Reads a file the user named: a plain file of at most [`MAX_FILE`] bytes.
/// `None` for everything else, a link too. Opened without waiting, and what
/// was opened is asked what it is: a pipe put in the place of the file after
/// a look at it would keep the window waiting for good (finding L6 of the
/// review of 24 December 2026 of what had landed).
pub fn read_file(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    crate::plain_file::open(path, false)
        .ok()?
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_FILE).then_some(bytes)
}

/// Writes a set into a new file for the user alone. Nothing that is there is
/// replaced.
pub fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    crate::writing::file(|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(bytes)?;
        file.sync_all()
    })
}

/// A text as one line without what does not show, cut to so many characters.
pub(crate) fn one_line(text: &str, most: usize) -> String {
    let line: String = text
        .chars()
        .filter(|character| !character.is_control() && !mimir_proto::hidden::is_hidden(*character))
        .take(most)
        .collect();
    line.trim().to_owned()
}

/// A set as the gate knows it, under its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalSet {
    /// [`REVIEW`] or the id of its entry.
    pub id: String,
    pub set: SetValue,
}

impl ApprovalSet {
    /// Whether it comes with Mimir: its name and description are then the
    /// window's to say, in the language of the interface.
    pub fn is_built_in(&self) -> bool {
        self.id == REVIEW
    }

    /// The rule that covers these words of a simple command. None of a set
    /// that waits for the user's yes.
    pub fn rule_for(&self, words: &[String]) -> Option<&SetRule> {
        if self.set.unconfirmed {
            return None;
        }
        self.set.rules.iter().find(|rule| rule.covers(words))
    }
}

/// The set "Review, read only" that comes with Mimir: reading below the
/// directory of the pane with programs that, with these options, neither
/// write nor start another program. Each line was looked at for that:
///
/// - `ls`, `pwd`, `cat`, `wc`: no option starts anything; `--files0-from` of
///   `wc` reads names from a file and is not in the list.
/// - `head`, `tail`: `tail -f` waits, and a pane can be ended.
/// - `grep`: without `-f` (reads any file as patterns) and without `-r`, which
///   would read hidden files below as well.
/// - `rg --no-config`: only so, because the file `RIPGREP_CONFIG_PATH` names
///   can hold `--pre`, which runs a program for every file. `--pre`,
///   `--hostname-bin` and `-z` (starts unpackers) are not in the list; hidden
///   files are left out by `rg` itself.
/// - `diff`: without `-l` (starts `pr`) and without `-r`.
pub fn review() -> ApprovalSet {
    let rule = |id: &str, words: &[&str], options: &str, paths: bool| SetRule {
        id: id.to_owned(),
        words: words.iter().map(|word| (*word).to_owned()).collect(),
        only: Some(Shape {
            options: options.split_whitespace().map(str::to_owned).collect(),
            paths,
        }),
    };
    ApprovalSet {
        id: REVIEW.to_owned(),
        set: SetValue {
            // For a client; the window has its own words.
            name: "Review, read only".to_owned(),
            description: String::new(),
            rules: vec![
                rule(
                    "ls",
                    &["ls"],
                    "-l -a -A -h -t -r -S -s -i -1 -R -d -F --all --color --color=",
                    true,
                ),
                rule("pwd", &["pwd"], "-P -L", false),
                rule("cat", &["cat"], "-n -b -s -A -E -T", true),
                rule("head", &["head"], "-n -c -q -v -#", true),
                rule("tail", &["tail"], "-n -c -q -v -f -#", true),
                rule("wc", &["wc"], "-l -w -c -m -L", true),
                rule(
                    "grep",
                    &["grep"],
                    "-n -i -w -x -v -c -l -L -o -H -h -s -q -E -F -A -B -C -e -# --color --color=",
                    true,
                ),
                rule(
                    "rg",
                    &["rg", "--no-config"],
                    "-n -i -w -x -v -c -l -o -H -S -s -q -F -A -B -C -e -t -T --color=",
                    true,
                ),
                rule(
                    "diff",
                    &["diff"],
                    "-u -U -c -C -q -s -w -b -B -i -N -y --color --color=",
                    true,
                ),
            ],
            unconfirmed: false,
        },
    }
}
