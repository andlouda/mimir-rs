//! Where Claude Code keeps its sessions, and which of them is the current
//! one of a working directory.
//!
//! Claude Code writes every session into a file of its own:
//!
//! ```text
//! <its directory>/projects/<name of the working directory>/<session id>.jsonl
//! ```
//!
//! Its directory is `.claude` in the home directory of the user, unless the
//! user gave it another one. Nothing here looks for that directory or reads
//! a file: the caller lists and reads, on the local machine or over the
//! side channel of an SSH host, and hands over names and bytes. What a
//! listing gives is data like everything else from a host.
//!
//! How the Go version found the session of a working directory, and what
//! of it is here:
//!
//! 1. The directory with the name derived from the working directory
//!    ([`project_directory_name`]); in it the session changed last
//!    ([`current_session`], or all of them with [`sessions_newest_first`]).
//! 2. If there is no such directory or no session in it (the path went
//!    through a link, or Claude Code named the directory another way): the
//!    sessions of all projects that were changed in the last seven days
//!    ([`is_recent`]) and whose start names the working directory
//!    ([`names_working_directory`], on the first [`HEAD_PROBE_BYTES`] of
//!    the file), newest first.
//! 3. If the working directory is not known: the recent sessions of all
//!    projects, newest first.
//!
//! The Go version also compared the newest sessions with the text on the
//! screen to tell two sessions in one directory apart. That is not here.

mod hook_event;
mod past;

use mimir_proto::{AgentEvent, AgentKind, AgentProgram};
use serde_json::{Map, Value};

use crate::adapter::{Abilities, Adapter, AnswerKeys, Recognised};
use std::cmp::Reverse;

/// The directory of the projects below the directory of Claude Code.
pub const PROJECTS_DIRECTORY: &str = "projects";
/// The ending of a session file.
pub const SESSION_ENDING: &str = ".jsonl";
/// How much of the start of a session file is looked at to find the working
/// directory of the session.
pub const HEAD_PROBE_BYTES: usize = 64 * 1024;
/// How long ago a session may have been changed last to be looked at when
/// the sessions of all projects are searched: seven days.
pub const CANDIDATE_MAX_AGE_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// The longest name a file can have on the file systems of Linux, in bytes.
const MAX_NAME_BYTES: usize = 255;
/// With what the name of a file starts in which some versions of Claude
/// Code keep what a subagent said, beside the sessions. Such a file is no
/// session: it is not what the agent told the user.
const SUBAGENT_START: &str = "agent-";

/// A file in the directory of a project, as a listing gives it. The caller
/// lists files only: this crate cannot tell a directory by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFile {
    /// The name of the file, without the directory.
    pub name: String,
    /// When the file was last changed, in milliseconds since the Unix epoch.
    pub modified_ms: u64,
    /// The size of the file in bytes.
    pub size: u64,
}

/// The directory in which Claude Code keeps the sessions of a working
/// directory, below its own directory (`<home>/.claude`) and
/// [`PROJECTS_DIRECTORY`]: the name Claude Code derives from the path.
///
/// Every character that is no ASCII letter and no digit becomes a dash.
/// Claude Code is written in JavaScript, whose texts are UTF-16, so a
/// character that takes two units there (an emoji) is taken to become two
/// dashes. The Go version wrote one. Neither was compared with what Claude
/// Code does for such a path.
///
/// Where Claude Code names a directory another way than this (a path too
/// long for a name, for example), the name is wrong and the session is
/// found by the search across all projects; see the top of this file.
pub fn project_directory_name(working_directory: &str) -> String {
    let mut name = String::with_capacity(working_directory.len());
    for character in working_directory.chars() {
        if character.is_ascii_alphanumeric() {
            name.push(character);
        } else {
            for _ in 0..character.len_utf16() {
                name.push('-');
            }
        }
    }
    name
}

/// Whether a file with this name can be a session: a plain name of ASCII
/// letters, digits, `-`, `_` and `.` that ends in [`SESSION_ENDING`], does
/// not start with a dot and is no longer than a file name can be.
///
/// Claude Code names a session by its id, which fits. The rule is narrower
/// than that of the Go version, which took every name with the ending: the
/// name becomes part of a path, and over SSH part of a command, so a name
/// that could lead out of the directory or mean something to a shell is no
/// session.
///
/// A name that starts with `agent-` is no session either: in such a file
/// some versions of Claude Code keep what a subagent said.
pub fn is_session_name(name: &str) -> bool {
    let plain =
        |character: char| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.');
    name.strip_suffix(SESSION_ENDING)
        .is_some_and(|stem| !stem.is_empty())
        && name.len() <= MAX_NAME_BYTES
        && !name.starts_with('.')
        && !name.starts_with(SUBAGENT_START)
        && name.chars().all(plain)
}

/// Of the files in the directory of a project, the session that is the
/// current one: by the rule the Go version uses, the session file that was
/// changed last. Of two changed at the same time it is the one listed
/// first, so that the answer stays the same from one look to the next.
/// `None` if no file is a session ([`is_session_name`]).
pub fn current_session(files: &[SessionFile]) -> Option<&SessionFile> {
    files
        .iter()
        .filter(|file| is_session_name(&file.name))
        .min_by_key(|file| Reverse(file.modified_ms))
}

/// The sessions among the files of a directory, the one changed last
/// first; sessions changed at the same time stay in the order of the
/// listing. The first is the [`current_session`].
pub fn sessions_newest_first(files: &[SessionFile]) -> Vec<&SessionFile> {
    let mut sessions: Vec<&SessionFile> = files
        .iter()
        .filter(|file| is_session_name(&file.name))
        .collect();
    sessions.sort_by_key(|file| Reverse(file.modified_ms));
    sessions
}

/// Whether a session was changed in the last seven days before `now_ms`
/// ([`CANDIDATE_MAX_AGE_MS`]). Only such sessions are looked at when the
/// sessions of all projects are searched. A file from the future is recent:
/// the clock of a host may be ahead.
pub fn is_recent(file: &SessionFile, now_ms: u64) -> bool {
    now_ms.saturating_sub(file.modified_ms) <= CANDIDATE_MAX_AGE_MS
}

/// Whether the start of a session file names `working_directory` as the
/// directory the session runs in. `head` is the first bytes of the file;
/// they need not end at the end of a line or of a character. No more than
/// the first [`HEAD_PROBE_BYTES`] of them are looked at.
///
/// Claude Code writes the directory into its entries as the field `cwd`.
/// As in the Go version the field is looked for as text, not by reading
/// the entries, so that a first entry longer than the head does not hide
/// it. A path inside a text is not taken for the field: there its quotes
/// have a backslash before them. An empty working directory names no
/// session.
pub fn names_working_directory(head: &[u8], working_directory: &str) -> bool {
    if working_directory.trim().is_empty() {
        return false;
    }
    let Ok(written) = serde_json::to_string(working_directory) else {
        return false;
    };
    let field = format!("\"cwd\":{written}");
    let head = &head[..head.len().min(HEAD_PROBE_BYTES)];
    head.windows(field.len())
        .any(|window| window == field.as_bytes())
}

pub use hook_event::{event_from, is_session_id, HookEvent, HookEventName};
pub use past::{
    is_resumable_directory, resume_directory, session_file_name, session_id, summary, PastSummary,
    MAX_RESUME_DIRECTORY_BYTES,
};

/// What a host sends of an event, put together by a program every host has:
/// the sender in perl and in Python that Mimir's reporting command starts
/// there. The core says how it is started and what it is held to.
pub const REPORT_PERL: &str = include_str!("claude/report.pl");
pub const REPORT_PYTHON: &str = include_str!("claude/report.py");

/// The adapter of Claude Code.
#[derive(Debug)]
pub struct ClaudeCode;

impl Recognised for ClaudeCode {
    fn program(&self) -> AgentProgram {
        AgentProgram::ClaudeCode
    }

    fn programs(&self) -> &'static [&'static str] {
        &["claude"]
    }

    fn packages(&self) -> &'static [&'static str] {
        &["claude-code"]
    }

    /// Seen on 31 December 2026: `~/.local/bin/claude` leads to
    /// `~/.local/share/claude/versions/2.1.358`, and that file is what the
    /// system names as the program of the process. The others: its npm
    /// package, as a script and with a program for each system, and what a
    /// package of the distribution puts in place.
    fn installed_as(&self) -> &'static [&'static str] {
        &[
            ".local/share/claude/versions/#",
            "node_modules/@anthropic-ai/claude-code/cli.js",
            "node_modules/@anthropic-ai/claude-code-*/claude",
            "/usr/bin/claude",
            "/usr/local/bin/claude",
        ]
    }
}

impl Adapter for ClaudeCode {
    fn kind(&self) -> AgentKind {
        AgentKind::ClaudeCode
    }

    fn abilities(&self) -> Abilities {
        Abilities {
            hooks: true,
            checks: true,
            records: true,
            session_files: true,
            resumes: true,
        }
    }

    fn event(&self, fields: Map<String, Value>) -> Option<AgentEvent> {
        event_from(fields).map(HookEvent::neutral)
    }

    /// The member `disableAllHooks` of a settings file
    /// (`docs/PROBE-RESULTS.md`, "Hooks prüfen"). Only `false` and none at
    /// all leave the hooks on: what Claude Code makes of any other value
    /// than `true` was not tried, and a page must not claim that they run.
    /// The settings of a project and the words Claude Code is started with
    /// can switch them off as well; those are not in this file.
    fn hooks_switched_off(&self, hook_file: &[u8]) -> bool {
        match serde_json::from_slice::<Value>(hook_file) {
            Ok(Value::Object(members)) => members
                .get("disableAllHooks")
                .is_some_and(|value| *value != Value::Bool(false)),
            _ => false,
        }
    }

    /// Only an id in the narrow form of [`session_file_name`]: no character
    /// of it means anything to a shell, and it is never read as an option.
    fn resume(&self, session: &str) -> Option<Vec<String>> {
        session_file_name(session)?;
        Some(["claude", "--resume", session].map(str::to_owned).to_vec())
    }

    /// Narrow on purpose (review finding AS-5): a key counts only if it
    /// ends the dialog whatever the dialog shows. A dialog that asks for a
    /// permission is ended by Enter (the choice that is marked) and by
    /// Escape alone (no). A digit chooses at once where the dialog has that
    /// choice, and only marks one where it has not (seen with 2.1.358 on
    /// 1 January 2027): it is told as what it is, and the wait stays. Arrow keys, Tab and text answer
    /// nothing. Not seen at all: Escape in the form of the kitty keyboard
    /// protocol, and a paste.
    fn answer_keys(&self, bytes: &[u8]) -> AnswerKeys {
        AnswerKeys {
            ends_a_permission: bytes.iter().any(|byte| matches!(byte, b'\r' | b'\n'))
                || matches!(bytes, [0x1b]),
            may_end_a_permission: matches!(bytes, [b'1'..=b'9']),
        }
    }

    /// Enter takes the marked choice of a dialog for a permission, which is
    /// "yes" when the dialog comes; Escape alone is no (the same two keys
    /// [`Adapter::answer_keys`] reads).
    fn permission_keys(&self) -> Option<crate::adapter::PermissionKeys> {
        Some(crate::adapter::PermissionKeys {
            yes: b"\r",
            no: b"\x1b",
        })
    }
}
