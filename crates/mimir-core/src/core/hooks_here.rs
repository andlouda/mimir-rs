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
//! a file Mimir sets its hooks up in that changed since the agent started
//! counts as one with hooks, and an agent whose hook was heard in this run is one
//! that reports.

use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use mimir_proto::AgentKind;
use serde_json::Value;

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
        let in_tmux = matches!(self.root, Root::Session(_));
        let Ok(Some(first)) = first_of(self.host.as_ref(), self.root).await else {
            return false;
        };
        let look = move || {
            // The other panes of a session hang below its server as well.
            let top = match in_tmux {
                true => lineage::seen_in_proc(first)?.parent,
                false => first,
            };
            let agents = agents_below(top)?;
            Some(!may_report(&self.set_up, &agents, &self.heard))
        };
        // A path that a program named may lead to a file that never answers.
        let look = move || lineage::bounded(look);
        let found = tokio::task::spawn_blocking(look).await;
        found.ok().flatten().unwrap_or(false)
    }
}

/// A Claude Code that runs, and the places it takes its settings from.
#[derive(Debug)]
struct Agent {
    #[cfg(test)]
    process: u32,
    /// For how long it runs; `None` where nobody can say.
    runs_for: Option<Duration>,
    /// The file of the user as this agent finds it.
    user: PathBuf,
    /// Those of its project, and what its command line names.
    others: Vec<PathBuf>,
    /// Settings written out in its command line.
    written_out: bool,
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

fn agent_of(process: ProcessId) -> Option<Agent> {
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
/// files, and whether the name of the hook stands in what is written out there.
fn settings_named(words: &[std::ffi::OsString], directory: &Path) -> (Vec<PathBuf>, bool) {
    let (mut files, mut written_out) = (Vec::new(), false);
    let mut words = words.iter().map(|word| word.to_string_lossy());
    while let Some(word) = words.next() {
        let named = match word.strip_prefix("--settings") {
            Some("") => words.next().map(std::borrow::Cow::into_owned),
            Some(rest) => rest.strip_prefix('=').map(str::to_owned),
            None => None,
        };
        match named {
            Some(text) if text.trim_start().starts_with('{') => {
                written_out |= text.contains(claude_hooks::HOOK_PROGRAM);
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
    let has_changed = |agent: &Agent| {
        let files = set_up.iter().chain(std::iter::once(&agent.user));
        agent.runs_for.is_none_or(|runs_for| {
            files
                .into_iter()
                .any(|file| has_changed_within(file, runs_for))
        })
    };
    let own = agents
        .iter()
        .flat_map(|agent| std::iter::once(&agent.user).chain(&agent.others));
    heard.may_still_speak()
        || agents.iter().any(|agent| agent.written_out)
        || set_up
            .iter()
            .chain(own)
            .any(|file| holds_a_reporting_hook(file))
        || managed().is_none_or(|files| files.iter().any(|file| holds_a_reporting_hook(file)))
        || agents.iter().any(has_changed)
}

/// Whether this file was written or put in its place within this time. `true`
/// where nobody can say; a file that is not there was not.
fn has_changed_within(file: &Path, time: Duration) -> bool {
    let about = match std::fs::metadata(file) {
        Ok(about) => about,
        Err(error) => return error.kind() != std::io::ErrorKind::NotFound,
    };
    let (Ok(seconds), Ok(nanos)) = (
        u64::try_from(about.ctime()),
        u32::try_from(about.ctime_nsec()),
    ) else {
        return true;
    };
    let changed = SystemTime::UNIX_EPOCH + Duration::new(seconds, nanos);
    // One that lies ahead of the clock says nothing.
    changed.elapsed().map_or(true, |since| since <= time)
}

/// The managed settings of this machine. `None` where nobody can say.
fn managed() -> Option<Vec<PathBuf>> {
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
mod tests {
    use super::*;

    fn entry(event: &str, command: &str) -> String {
        format!(
            r#"{{"hooks":{{"{event}":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]}}}}"#
        )
    }

    /// The production change this fails for: a file nobody can read passing
    /// for one without hooks, a checking hook alone for one that reports, or
    /// an entry in the second file not counting.
    #[test]
    fn hooks_are_expected_unless_the_files_say_that_there_are_none() {
        let place = tempfile::tempdir().unwrap();
        let (user, own) = (place.path().join("user"), place.path().join("own"));
        let files = [user.clone(), own.clone()];
        let may_report = |files: &[PathBuf]| may_report(files, &[], &Heard::default());
        assert!(!may_report(&files), "no file");
        for (text, reports) in [
            (entry("PreToolUse", "/opt/mimir-hook check"), false),
            (entry("Stop", "/opt/another"), false),
            (entry("Stop", "/opt/mimir-hook"), true),
            (entry("UserPromptSubmit", "/opt/mimir-hook"), true),
            ("no settings".to_owned(), true),
        ] {
            for file in [&user, &own] {
                std::fs::write(file, &text).unwrap();
                assert_eq!(may_report(&files), reports, "{text}");
                std::fs::remove_file(file).unwrap();
            }
        }
    }

    /// A program called `claude` that does nothing, and its end with the test.
    struct Running(std::process::Child);

    impl Running {
        fn start(place: &Path, project: &Path, configured: Option<&Path>) -> Self {
            let program = place.join("claude");
            if !program.exists() {
                std::os::unix::fs::symlink("/bin/sleep", &program).unwrap();
            }
            let mut command = std::process::Command::new("/bin/sh");
            // A shell that stays above it, as in a pane.
            command.args(["-c", r#""$1" 300; :"#, "sh"]).arg(program);
            command.env("HOME", place.join("home")).current_dir(project);
            if let Some(configured) = configured {
                command.env("CLAUDE_CONFIG_DIR", configured);
            }
            let running = Self(command.spawn().unwrap());
            for _ in 0..500 {
                if agents_below(running.0.id()).is_some_and(|agents| !agents.is_empty()) {
                    return running;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the agent was never found");
        }

        /// Whether a hook may report in its pane, if this was heard before.
        fn reports(&self, set_up: &[PathBuf], heard: &[Option<u32>]) -> bool {
            let mut all = Heard::default();
            heard.iter().for_each(|sender| all.note(*sender));
            let agents = agents_below(self.0.id()).expect("they can be looked at");
            assert_eq!(agents.len(), 1, "{agents:?}");
            may_report(set_up, &agents, &all)
        }

        fn agent(&self) -> u32 {
            agents_below(self.0.id()).expect("looked at")[0].process
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            let agent = agents_below(self.0.id()).unwrap_or_default();
            for one in agent {
                if let Some(process) = rustix::process::Pid::from_raw(one.process.cast_signed()) {
                    let _ = rustix::process::kill_process(process, rustix::process::Signal::KILL);
                }
            }
            let _ = self.0.wait();
        }
    }

    fn write(file: &Path, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// Finding L1. The production change this fails for: one of the places a
    /// running Claude Code takes its hooks from not being looked at.
    #[test]
    fn each_place_the_running_agent_reads_is_looked_at() {
        let reporting = entry("Stop", "/opt/mimir-hook");
        for at in [
            "home/.claude/settings.json",
            "configured/settings.json",
            "work/project/.claude/settings.json",
            "work/project/.claude/settings.local.json",
            "work/.claude/settings.json",
        ] {
            for holds in [false, true] {
                let place = tempfile::tempdir().unwrap();
                let place = place.path().canonicalize().unwrap();
                let project = place.join("work/project");
                std::fs::create_dir_all(&project).unwrap();
                write(&place.join(at), if holds { &reporting } else { "{}" });
                let configured = place.join("configured");
                let is_configured = at.starts_with("configured");
                // What was written before it started is no change.
                std::thread::sleep(Duration::from_millis(50));
                let configured = is_configured.then_some(configured.as_path());
                let running = Running::start(&place, &project, configured);
                assert_eq!(running.reports(&[], &[]), holds, "{at}");
            }
        }
    }

    /// Claude Code follows its settings while it runs: an entry that was taken
    /// out asked before, and tells nothing any more. The production change this
    /// fails for: the file of this moment being all that counts; or an agent
    /// whose hook was heard passing for one that never reports.
    #[test]
    fn a_file_that_changed_under_the_agent_and_a_hook_that_was_heard_count() {
        let place = tempfile::tempdir().unwrap();
        let place = place.path().canonicalize().unwrap();
        let (own, user) = (
            place.join("own.json"),
            place.join("home/.claude/settings.json"),
        );
        write(&own, "{}");
        write(&user, "{}");
        std::thread::sleep(Duration::from_millis(50));
        let running = Running::start(&place, &place, None);
        let set_up = [own.clone()];
        assert!(!running.reports(&set_up, &[]));
        let mut gone = std::process::Command::new("/bin/true").spawn().unwrap();
        gone.wait().unwrap();
        assert!(running.reports(&set_up, &[None]), "by whom is not known");
        assert!(running.reports(&set_up, &[Some(running.agent()), Some(gone.id())]));
        assert!(!running.reports(&set_up, &[Some(gone.id())]), "it is gone");
        for file in [own, user] {
            std::thread::sleep(Duration::from_millis(20));
            write(&file, "{}");
            assert!(running.reports(&set_up, &[]), "{}", file.display());
            let past = std::process::Command::new("touch")
                .args(["-d", "2020-01-01"])
                .arg(&file)
                .status();
            assert!(past.unwrap().success());
            assert!(running.reports(&set_up, &[]), "a time anybody can set");
            // As it was before it began, for the other file.
            std::fs::remove_file(&file).unwrap();
        }
    }

    /// The production change this fails for: a form of the option not being
    /// read, or the settings in the command line itself.
    #[test]
    fn the_settings_of_the_command_line_are_read_in_each_form() {
        let here = Path::new("/work");
        let named = |words: &[&str]| {
            let words: Vec<_> = words.iter().map(std::ffi::OsString::from).collect();
            settings_named(&words, here)
        };
        let file = |file: &str| (vec![PathBuf::from(file)], false);
        assert_eq!(
            named(&["claude", "--settings", "a.json"]),
            file("/work/a.json")
        );
        assert_eq!(named(&["claude", "--settings=/b.json"]), file("/b.json"));
        assert_eq!(named(&["claude", "--settings-x", "c"]), (Vec::new(), false));
        let hook = entry("Stop", "/opt/mimir-hook");
        assert_eq!(named(&["claude", "--settings", &hook]), (Vec::new(), true));
        assert_eq!(named(&["claude", "--settings={}"]), (Vec::new(), false));
    }

    /// The production change this fails for: more processes than are kept being
    /// forgotten in silence.
    #[test]
    fn more_processes_than_are_kept_may_still_speak() {
        let mut heard = Heard::default();
        // No process has such a number.
        for number in 0..=MOST_HEARD as u32 {
            assert!(!heard.may_still_speak());
            heard.note(Some(u32::MAX - number));
        }
        assert!(heard.may_still_speak());
    }
}
