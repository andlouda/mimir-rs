//! Whether a hook of Mimir's on this machine will tell the core what the agent
//! of a pane does (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas";
//! findings M1 of the review of `c481c9e0..9d07e04f` and L1 of that of
//! `9d07e04f..0f95595d`).
//!
//! What was heard so far says nothing about that right after a start: the core
//! has heard of no pane then. So every place is looked at that a Claude Code in
//! the pane takes hooks from, and where one cannot be looked at, or says too
//! little, hooks are expected:
//!
//! - the settings of the user, Mimir's own file and the managed settings of the
//!   machine;
//! - of each Claude Code that runs in the pane, or in any pane of the same
//!   server of tmux: the directory its environment names for its settings, those
//!   of the project it was started in and of the directories above, and the
//!   file its command line names.
//!
//! Claude Code follows its settings while it runs (seen with 2.1.358 on
//! 1 January 2027): an entry that is taken out reports no more, from that moment
//! on. The dialog it asked before stands on, and nobody will tell of its end. So
//! every one of these files counts as one with hooks if it changed since the
//! agent started: written anew, put in its place, a link that was pointed
//! elsewhere, or something put into or taken out of the directory it lies in
//! (finding L4 of the review of `0f95595d..bd596304`; a file that was deleted
//! leaves no other trace). And an agent whose hook was heard in this run is one
//! that reports.
//!
//! The times of files are those of the clock of the machine, and the age of a
//! process is not. By as much as that clock was set since Mimir started, a
//! change may be younger than it looks ([`note_the_clock`]).

use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use mimir_proto::AgentKind;
use serde_json::Value;

use super::checking_entries::Entries;
use crate::agent::{first_of, Root};
use crate::claude_hooks::{self, FileState};
use crate::core::CoreOptions;
use crate::hooks::bound::{command_in_proc, is_program_of};
use crate::host::Host;
use crate::lineage::{self, ProcessId};

/// The events without which no doubt about a question ends
/// (`super::question_doubt`).
const NEEDED: [&str; 2] = ["UserPromptSubmit", "Stop"];

/// The settings files of a project, below its directory.
const OF_A_PROJECT: [&str; 2] = [".claude/settings.json", ".claude/settings.local.json"];
/// The settings of the machine, which belong to root, and the directory with
/// more of them.
const MANAGED: &str = "/etc/claude-code/managed-settings.json";
const MANAGED_MORE: &str = "/etc/claude-code/managed-settings.d";
/// The most directories above a project that are looked at, and the most files
/// of [`MANAGED_MORE`].
const MOST: usize = 64;
/// The most bytes of the environment or the command line of a process.
const MOST_BYTES: u64 = 4 << 20;

/// The most processes that are kept of a pane.
const MOST_HEARD: usize = 32;

/// Whose hooks were heard of a pane in this run. All of them: one that is over
/// in a second (`claude -p`) says nothing about the one beside it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Heard {
    processes: Vec<u32>,
    /// One spoke whose process is not known, or more did than are kept.
    others: bool,
}

impl Heard {
    /// A hook of this process was heard, where that is known.
    pub(super) fn note(&mut self, sender: Option<u32>) {
        match sender {
            Some(process) if self.processes.contains(&process) => {}
            Some(process) if self.processes.len() < MOST_HEARD => self.processes.push(process),
            _ => self.others = true,
        }
    }

    /// Whether one of them may run still: whoever is not known may.
    fn may_still_speak(&self) -> bool {
        let runs = |process: &u32| lineage::seen_in_proc(*process).is_some();
        self.others || self.processes.iter().any(runs)
    }
}

/// What to look at for one pane.
pub(super) struct Look {
    /// Where Mimir sets its hooks up: the file of the user and its own.
    set_up: Vec<PathBuf>,
    host: Arc<dyn Host>,
    root: Root,
    heard: Heard,
}

impl Look {
    /// `None` where nobody can say which files those are.
    pub(super) fn at(
        options: &CoreOptions,
        (host, root): (Arc<dyn Host>, Root),
        heard: Heard,
    ) -> Option<Self> {
        let user = claude_hooks::user_settings_path(options.home.as_deref()?);
        let own = options
            .data
            .as_deref()
            .map(claude_hooks::mimir_settings_path);
        Some(Self {
            set_up: std::iter::once(user).chain(own).collect(),
            host,
            root,
            heard,
        })
    }

    /// Whether nothing was found that could report. Not on the thread of the
    /// core: it reads files and processes.
    pub(super) async fn finds_none(self) -> bool {
        let (set_up, heard) = (self.set_up, self.heard);
        let found = with_agents_of(self.host.as_ref(), self.root, move |agents| {
            !may_report(&set_up, agents, &heard)
        });
        found.await.unwrap_or(false)
    }
}

/// Whether a checking entry of Mimir's may have had a Claude Code ask without a
/// word to anybody: its program was not there ([`super::checking_entries`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Silence {
    Never,
    /// So long ago at the last; zero: it may do so now.
    Ago(Duration),
    /// It could not be looked at this time.
    Unknown,
}

/// The same for the agents of one pane.
pub(super) async fn silence_of(host: &dyn Host, root: Root) -> Silence {
    let silent = |agents: &[Agent]| {
        let each = agents
            .iter()
            .filter_map(|agent| Entries::of(agent).silent_ago(agent.runs_for));
        each.min()
    };
    match with_agents_of(host, root, silent).await {
        Some(Some(ago)) => Silence::Ago(ago),
        Some(None) => Silence::Never,
        None => Silence::Unknown,
    }
}

/// Asks `look` about every Claude Code of a pane, away from the runtime. `None`
/// where one of them cannot be looked at, or not in time.
async fn with_agents_of<T: Send + 'static>(
    host: &dyn Host,
    root: Root,
    look: impl FnOnce(&[Agent]) -> T + Send + 'static,
) -> Option<T> {
    let in_tmux = matches!(root, Root::Session(_));
    let first = first_of(host, root).await.ok().flatten()?;
    let look = move || {
        // The other panes of a session hang below its server as well.
        let top = match in_tmux {
            true => lineage::seen_in_proc(first)?.parent,
            false => first,
        };
        Some(look(&agents_below(top)?))
    };
    // A path that a program named may lead to a file that never answers.
    let look = move || lineage::bounded(look);
    tokio::task::spawn_blocking(look).await.ok().flatten()
}

/// By how much the clock of the machine was ahead of the time since its start
/// when Mimir began.
static CLOCK_WAS: OnceLock<Duration> = OnceLock::new();

fn clock_is_ahead() -> Option<Duration> {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.ok()?.checked_sub(crate::vault_lock::boot_time()?)
}

/// Keeps how the clock of the machine stands, once: a machine without a battery
/// for it gets the time from the network some time after its start.
pub(super) fn note_the_clock() {
    if let Some(ahead) = clock_is_ahead() {
        let _ = CLOCK_WAS.set(ahead);
    }
}

/// By how much the clock was set since then. `None` where nobody can say.
fn clock_was_set_by() -> Option<Duration> {
    Some(CLOCK_WAS.get()?.abs_diff(clock_is_ahead()?))
}

/// A Claude Code that runs, and the places it takes its settings from.
#[derive(Debug)]
pub(super) struct Agent {
    #[cfg(test)]
    process: u32,
    /// For how long it runs; `None` where nobody can say.
    runs_for: Option<Duration>,
    /// The file of the user as this agent finds it.
    pub(super) user: PathBuf,
    /// Those of its project, and what its command line names.
    pub(super) others: Vec<PathBuf>,
    /// Settings written out in its command line.
    pub(super) written_out: Vec<String>,
}

#[cfg(test)]
impl Agent {
    /// One that reads these files, and has this in its command line.
    pub(super) fn made(user: PathBuf, others: Vec<PathBuf>, written_out: Vec<String>) -> Self {
        Self {
            process: 0,
            runs_for: None,
            user,
            others,
            written_out,
        }
    }
}

/// Every Claude Code of this machine at or below this process. `None` where
/// one of them cannot be looked at.
fn agents_below(top: u32) -> Option<Vec<Agent>> {
    let mut agents = Vec::new();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let Some(number) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        if !is_program_of(AgentKind::ClaudeCode, command_in_proc(number)) {
            continue;
        }
        let Some(process) = ProcessId::of(number) else {
            // Gone meanwhile.
            continue;
        };
        let Some(above) = lineage::ancestry(process, lineage::seen_in_proc) else {
            if process.still_runs() {
                return None;
            }
            continue;
        };
        if !above.iter().any(|one| one.number == top) {
            continue;
        }
        match agent_of(process) {
            Some(agent) => agents.push(agent),
            None if process.still_runs() => return None,
            None => {}
        }
    }
    Some(agents)
}

/// The words of a file of `/proc` that ends each with a zero byte. `None` where
/// it cannot be read, or is longer than what is read of it.
fn words_in_proc(process: ProcessId, file: &str) -> Option<Vec<std::ffi::OsString>> {
    use std::io::Read as _;
    let file = std::fs::File::open(format!("/proc/{}/{file}", process.number)).ok()?;
    let mut bytes = Vec::new();
    file.take(MOST_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MOST_BYTES {
        return None;
    }
    let words = bytes.split(|byte| *byte == 0);
    Some(
        words
            .map(|word| std::ffi::OsString::from_vec(word.to_vec()))
            .collect(),
    )
}

pub(super) fn agent_of(process: ProcessId) -> Option<Agent> {
    let directory = std::fs::read_link(format!("/proc/{}/cwd", process.number)).ok()?;
    let environment = words_in_proc(process, "environ")?;
    let words = words_in_proc(process, "cmdline")?;
    if !process.still_runs() {
        return None;
    }
    let variable = |name: &str| {
        environment.iter().find_map(|word| {
            let value = word.to_str()?.strip_prefix(name)?.strip_prefix('=')?;
            (!value.is_empty()).then(|| PathBuf::from(value))
        })
    };
    let configured = variable("CLAUDE_CONFIG_DIR");
    let own =
        configured.or_else(|| Some(variable("HOME")?.join(crate::agent::CLAUDE_DIRECTORY)))?;
    let mut others: Vec<PathBuf> = directory
        .ancestors()
        .take(MOST)
        .flat_map(|above| OF_A_PROJECT.map(|file| above.join(file)))
        .collect();
    let (named, written_out) = settings_named(&words, &directory);
    others.extend(named);
    Some(Agent {
        #[cfg(test)]
        process: process.number,
        runs_for: process.runs_for(),
        user: directory.join(own).join("settings.json"),
        others,
        written_out,
    })
}

/// What a command line gives as settings (`--settings <file or JSON>`): the
/// files, and what is written out there.
fn settings_named(words: &[std::ffi::OsString], directory: &Path) -> (Vec<PathBuf>, Vec<String>) {
    let (mut files, mut written_out) = (Vec::new(), Vec::new());
    let mut words = words.iter().map(|word| word.to_string_lossy());
    while let Some(word) = words.next() {
        let named = match word.strip_prefix("--settings") {
            Some("") => words.next().map(std::borrow::Cow::into_owned),
            Some(rest) => rest.strip_prefix('=').map(str::to_owned),
            None => None,
        };
        match named {
            Some(text) if text.trim_start().starts_with('{') => {
                written_out.push(text);
            }
            Some(file) => files.push(directory.join(file)),
            None => {}
        }
    }
    (files, written_out)
}

/// Whether a hook of Mimir's may report the end of a turn or a prompt by one of
/// the places these agents take their hooks from.
fn may_report(set_up: &[PathBuf], agents: &[Agent], heard: &Heard) -> bool {
    let Some(managed) = managed() else {
        return true;
    };
    let has_changed = |agent: &Agent| {
        let Some((runs_for, set_by)) = agent.runs_for.zip(clock_was_set_by()) else {
            return true;
        };
        let within = runs_for + set_by;
        let its = std::iter::once(&agent.user).chain(&agent.others);
        its.chain(set_up)
            .chain(&managed)
            .any(|file| has_changed_within(file, within) || was_moved_within(file, within))
    };
    let names_it = |text: &String| text.contains(claude_hooks::HOOK_PROGRAM);
    let own = agents
        .iter()
        .flat_map(|agent| std::iter::once(&agent.user).chain(&agent.others));
    heard.may_still_speak()
        || agents
            .iter()
            .any(|agent| agent.written_out.iter().any(names_it))
        || set_up
            .iter()
            .chain(own)
            .any(|file| holds_a_reporting_hook(file))
        || managed.iter().any(|file| holds_a_reporting_hook(file))
        || agents.iter().any(has_changed)
}

/// Whether the directory of this file had something put into it, taken out of
/// it or renamed within this time, or was put in its place itself: the file may
/// have been another one, or there at all.
fn was_moved_within(file: &Path, time: Duration) -> bool {
    file.parent()
        .is_some_and(|directory| has_changed_within(directory, time))
}

/// Whether this file was written or put in its place within this time, or the
/// link of this name. `true` where nobody can say; a file that is not there was
/// not.
fn has_changed_within(file: &Path, time: Duration) -> bool {
    [std::fs::symlink_metadata(file), std::fs::metadata(file)]
        .into_iter()
        .any(|about| is_younger_than(about, time))
}

/// How long ago this file was written or put in its place, at the least: as much
/// less as the clock was set since Mimir started. `None` where nobody can say.
pub(super) fn changed_ago(file: &Path) -> Option<Duration> {
    let about = std::fs::metadata(file).ok()?;
    let ago = changed_at(&about)?.elapsed().ok()?;
    Some(ago.saturating_sub(clock_was_set_by()?))
}

fn changed_at(about: &std::fs::Metadata) -> Option<SystemTime> {
    let seconds = u64::try_from(about.ctime()).ok()?;
    let nanos = u32::try_from(about.ctime_nsec()).ok()?;
    Some(SystemTime::UNIX_EPOCH + Duration::new(seconds, nanos))
}

fn is_younger_than(about: std::io::Result<std::fs::Metadata>, time: Duration) -> bool {
    let about = match about {
        Ok(about) => about,
        Err(error) => return error.kind() != std::io::ErrorKind::NotFound,
    };
    let Some(changed) = changed_at(&about) else {
        return true;
    };
    // One that lies ahead of the clock says nothing.
    changed.elapsed().map_or(true, |since| since <= time)
}

/// The managed settings of this machine. `None` where nobody can say.
pub(super) fn managed() -> Option<Vec<PathBuf>> {
    let mut files = vec![PathBuf::from(MANAGED)];
    match std::fs::read_dir(MANAGED_MORE) {
        Ok(more) => {
            for file in more {
                files.push(file.ok()?.path());
                if files.len() > MOST {
                    return None;
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    Some(files)
}

/// Whether a hook of Mimir's reports the end of a turn or a prompt by this
/// file, of whatever instance and time; also where it cannot be read.
fn holds_a_reporting_hook(file: &Path) -> bool {
    let loaded = claude_hooks::load(file);
    matches!(loaded.state, FileState::Invalid(_))
        || NEEDED
            .iter()
            .filter_map(|event| loaded.hooks.get(event))
            .any(names_the_hook)
}

/// Whether the name of the hook stands anywhere in here: how an entry is
/// written does not matter.
fn names_the_hook(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains(claude_hooks::HOOK_PROGRAM),
        Value::Array(values) => values.iter().any(names_the_hook),
        Value::Object(fields) => fields.values().any(names_the_hook),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

#[cfg(test)]
#[path = "hooks_here_tests.rs"]
mod tests;
