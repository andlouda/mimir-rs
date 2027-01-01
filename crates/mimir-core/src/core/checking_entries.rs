//! How many checking hooks of Mimir's the settings of a Claude Code hold, and
//! whether the program of each can be started (`docs/SPEC.md`, "Der Agent fragt
//! gerade selbst etwas"; finding M1 of the review of `0f95595d..bd596304`).
//!
//! The shell around a checking hook has Claude Code ask where the program is
//! gone, cannot be started or is ended, and tells the core nothing of it. Two
//! Mimirs on one machine (an installed one and `--instance dev`) have an entry
//! each. So the core looks at the entries themselves:
//!
//! - **how many last words a call takes** ([`count_for`]), asked with every line
//!   of a hook of this machine that says something of a call
//!   ([`super::checked_calls`]);
//! - **whether one of them may ask without a word**, its program not being there
//!   ([`super::hooks_here::silence_of`]): then the Enter in that pane is the
//!   user's, as on a host whose hooks nobody hears, and stays so until the agent
//!   was at rest: a dialog outlives the return of the program.
//!
//! The same places are looked at as for the question whether a hook reports
//! ([`super::hooks_here`]). Where one cannot be read, or an entry cannot be
//! told, nobody can say. Entries with the same text are one: Claude Code runs
//! such a command once.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::hooks_here::{agent_of, changed_ago, managed, Agent};
use crate::claude_hooks::{self, FileState, ProgramState, HOOK_PROGRAM};
use crate::lineage::{self, ProcessId};

/// The event a hook checks calls by.
const CHECKED_BY: &str = "PreToolUse";
/// The word behind the program that has it check.
const CHECKS: &str = "check";

/// The checking entries one Claude Code runs.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Entries {
    commands: BTreeSet<String>,
    /// A place could not be read, or an entry names the hook in a way nobody
    /// here can read.
    unclear: bool,
    /// The program of one cannot be started.
    lacks_a_program: bool,
    /// How long ago one of the programs was put in its place or changed, the
    /// last of them: before that it may not have been there.
    changed: Option<Duration>,
}

impl Entries {
    /// How many there are, where that can be said.
    pub(super) fn count(&self) -> Option<u32> {
        (!self.unclear)
            .then(|| u32::try_from(self.commands.len()).ok())
            .flatten()
    }

    /// Whether one of them may have Claude Code ask without a word to anybody.
    pub(super) fn may_ask_in_silence(&self) -> bool {
        self.unclear || self.lacks_a_program
    }

    /// How long ago one of them may last have done so, for an agent that runs
    /// for so long (`None`: nobody can say). A dialog from then stands on when
    /// the program is back.
    pub(super) fn silent_ago(&self, runs_for: Option<Duration>) -> Option<Duration> {
        if self.may_ask_in_silence() {
            return Some(Duration::ZERO);
        }
        let under_the_agent = |ago: &Duration| runs_for.is_none_or(|runs_for| *ago <= runs_for);
        self.changed.filter(under_the_agent)
    }

    pub(super) fn of(agent: &Agent) -> Self {
        let mut entries = Self::default();
        let Some(managed) = managed() else {
            entries.unclear = true;
            return entries;
        };
        for file in std::iter::once(&agent.user)
            .chain(&agent.others)
            .chain(&managed)
        {
            entries.take_file(file);
        }
        for text in &agent.written_out {
            match serde_json::from_str::<Value>(text) {
                Ok(settings) => entries.take(settings.get(claude_hooks::HOOKS)),
                Err(_) => entries.unclear |= text.contains(HOOK_PROGRAM),
            }
        }
        entries
    }

    fn take_file(&mut self, file: &Path) {
        let loaded = claude_hooks::load(file);
        self.unclear |= matches!(loaded.state, FileState::Invalid(_));
        self.take(Some(&loaded.hooks));
    }

    /// Takes the checking entries of this value of `hooks`.
    fn take(&mut self, hooks: Option<&Value>) {
        let Some(groups) = hooks.and_then(|hooks| hooks.get(CHECKED_BY)) else {
            return;
        };
        let handlers = groups
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|group| group.get(claude_hooks::HOOKS)?.as_array())
            .flatten();
        for command in handlers.filter_map(|handler| handler.get("command")?.as_str()) {
            if !command.contains(HOOK_PROGRAM) {
                continue;
            }
            match program_of(command) {
                Named::Checker(program) => {
                    let state = claude_hooks::program_state(&program);
                    self.lacks_a_program |= state != ProgramState::Ready;
                    // Where nobody can say when, it was just now.
                    let changed = changed_ago(&program).unwrap_or_default();
                    self.changed = Some(self.changed.map_or(changed, |last| last.min(changed)));
                    self.commands.insert(command.to_owned());
                }
                Named::Other => {}
                Named::Unclear => self.unclear = true,
            }
        }
    }
}

/// How many checking entries the Claude Code that runs as this process has,
/// read away from the runtime. `None` where nobody can say.
pub(crate) async fn count_for(agent: ProcessId) -> Option<u32> {
    let look = move || Entries::of(&agent_of(agent)?).count();
    // A path that a program named may lead to a file that never answers.
    let look = move || lineage::bounded(look);
    tokio::task::spawn_blocking(look).await.ok().flatten()
}

/// What a command that holds the name of the hook starts.
#[derive(Debug, PartialEq, Eq)]
enum Named {
    /// The hook as a checker, by this program.
    Checker(PathBuf),
    /// The hook with another task, or none.
    Other,
    Unclear,
}

fn program_of(command: &str) -> Named {
    let Some(words) = words_of(command) else {
        return Named::Unclear;
    };
    let is_hook = |word: &Word| {
        let name = Path::new(&word.text).file_name();
        name.is_some_and(|name| name == HOOK_PROGRAM)
    };
    let Some(at) = words.iter().position(is_hook) else {
        // In the middle of a word: a script of somebody's own.
        return Named::Unclear;
    };
    if words.get(at + 1).is_none_or(|next| next.text != CHECKS) {
        return Named::Other;
    }
    let program = PathBuf::from(&words[at].text);
    if words[at].is_plain && program.is_absolute() {
        Named::Checker(program)
    } else {
        Named::Unclear
    }
}

/// A word of a command, without its quotes.
#[derive(Debug, Default)]
struct Word {
    text: String,
    /// The shell reads nothing else into it.
    is_plain: bool,
}

/// The words of a command as a shell splits them. `None` where a quote does not
/// end.
fn words_of(command: &str) -> Option<Vec<Word>> {
    let mut words = Vec::new();
    let mut word: Option<Word> = None;
    let mut letters = command.chars();
    while let Some(letter) = letters.next() {
        if letter.is_ascii_whitespace() {
            words.extend(word.take());
            continue;
        }
        let word = word.get_or_insert_with(|| Word {
            text: String::new(),
            is_plain: true,
        });
        match letter {
            '\'' => loop {
                match letters.next()? {
                    '\'' => break,
                    letter => word.text.push(letter),
                }
            },
            '"' => loop {
                match letters.next()? {
                    '"' => break,
                    '\\' => word.text.push(letters.next()?),
                    letter => {
                        word.is_plain &= !matches!(letter, '$' | '`');
                        word.text.push(letter);
                    }
                }
            },
            '\\' => word.text.push(letters.next()?),
            letter => {
                let is_read = matches!(
                    letter,
                    '$' | '`'
                        | '~'
                        | '*'
                        | '?'
                        | '['
                        | '{'
                        | ';'
                        | '&'
                        | '|'
                        | '<'
                        | '>'
                        | '('
                        | ')'
                );
                word.is_plain &= !is_read;
                word.text.push(letter);
            }
        }
    }
    words.extend(word);
    Some(words)
}

#[cfg(test)]
#[path = "checking_entries_tests.rs"]
mod tests;
