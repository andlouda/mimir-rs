//! The record of what the agents did ("Aufzeichnung der Agenten" in
//! `docs/SPEC.md`): what the hooks of Claude Code say about the tools an
//! agent ran, its subagents, its sessions and the permissions it asked
//! for, and what Mimir's checking hook decided, kept on this device only.
//!
//! # Where it comes from
//!
//! The same socket as the reporting and the checking hook (locally
//! `hook.sock`, for an SSH host the forwarded socket of this device): a
//! line `{"v":1,"mark":"<mark>","record":{"event":"PostToolUse", ...}}` of
//! at most [`MAX_RECORD_LINE`] bytes ([`read_record_line`]). The sender is
//! `mimir-hook record` on this machine and a fixed script on a host
//! (`crate::remote_hooks::record_command`); neither is taken at its word.
//! Every field has a strict form, and a field too many, a field of another
//! form or an unknown event drops the whole line.
//!
//! The level of the record decides what is kept, here and not in the
//! sender ([`AgentRecord::entry`]): nothing at [`RecordLevel::Off`], no
//! prompt and no answer below [`RecordLevel::Prompts`].
//!
//! # Where it is kept
//!
//! A directory of its own ([`RecordStore`]), beside the data of the entries
//! and the vault and never in either, for its owner alone (0700, files
//! 0600), never followed through a link:
//!
//! ```text
//! <record>/local/pane-<n>.jsonl          a pane on this machine
//! <record>/local/pane-<n>.1.jsonl        its older half
//! <record>/host-<profile>/pane-<n>.jsonl a pane on the host of a profile
//! <record>/seals/pane-<n>                up to when clients may not read
//! ```
//!
//! One entry is one line of JSON with `"v":1` and `"kind":"agent"` before
//! the fields of [`RecordEntry`]. A line of another kind (a later
//! recording of the terminal) is passed over and counted, never called
//! damaged, so that another kind can come without breaking this one.
//!
//! The record is not encrypted (`docs/BLOCKED.md`, "Aufzeichnung der
//! Agenten: Entscheidungen beim Bau", point 4); the window says so. Every
//! text goes through [`crate::command::hide_private_keys`] before it is
//! written. Limits: [`MAX_FILE_BYTES`] per file (two per pane),
//! [`MAX_STORE_BYTES`] for all, [`MAX_AGE_MS`]. Deleting removes the
//! files.
//!
//! # What a client gets
//!
//! Only through `Tool::ReadRecord`, for a pane the gate lets it see, and
//! only what came after the last moment that pane was isolated
//! ([`RecordStore::seal`]): isolation is about the reach of AI, not about
//! recording, so isolated panes are recorded and their record is kept from
//! every client, also once the isolation is lifted.

use std::collections::HashMap;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use mimir_proto::{RecordEntry, RecordLevel, RecordScope};
use serde_json::{Map, Value};

use crate::guard::{Call, Decision, Verdict};
use crate::pane_mark::PaneMark;

/// The version of a line, on the socket and on disk.
pub const RECORD_VERSION: u64 = 1;
/// The kind of the entries of this module, on disk.
pub const AGENT_KIND: &str = "agent";
/// The most bytes of a line on the socket, without its line break.
pub const MAX_RECORD_LINE: usize = 32 * 1024;
/// The most bytes of what a call was about (a command, a path).
pub const MAX_SUBJECT: usize = 4096;
/// The most bytes of a prompt or an answer.
pub const MAX_TEXT: usize = 16 * 1024;
/// How many characters the senders keep of a subject and of a text: at
/// most four bytes each, so the bytes above are never passed.
pub const SENT_SUBJECT_CHARS: usize = MAX_SUBJECT / 4;
pub const SENT_TEXT_CHARS: usize = MAX_TEXT / 4;
/// The most bytes of one file of a pane before it becomes the older half.
pub const MAX_FILE_BYTES: u64 = 2 << 20;
/// The most bytes of all records together; beyond, the oldest files go.
pub const MAX_STORE_BYTES: u64 = 256 << 20;
/// How long an entry is kept: 30 days.
pub const MAX_AGE_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// How often the store is tidied while it is written, at most.
pub const TIDY_EVERY_MS: u64 = 10 * 60 * 1000;
/// The most entries of one pane taken in a second; more are dropped.
pub const MAX_PER_SECOND: u32 = 50;
/// The most entries one read for the window returns.
pub const MAX_READ: usize = 5000;
/// The most entries, and bytes, `Tool::ReadRecord` gives a client.
pub const MAX_CLIENT_ENTRIES: u32 = 200;
pub const DEFAULT_CLIENT_ENTRIES: u32 = 50;
pub const MAX_CLIENT_BYTES: usize = 64 * 1024;
/// The largest file that is read at all; a larger one is no record.
const MAX_READ_FILE: u64 = 4 * MAX_FILE_BYTES;
/// The directory of the panes of this machine, and the start of that of a
/// host.
const LOCAL_DIRECTORY: &str = "local";
const HOST_PREFIX: &str = "host-";
const SEALS: &str = "seals";
/// What a seal says while the pane is isolated.
const SEALED_NOW: &str = "isolated";
/// The event of an entry for a verdict of the checking hook.
pub const CHECK_EVENT: &str = "Check";
/// The word of a line of the record in the log of hooks
/// (`crate::audit::HOOK_EVENTS`): which pane, which profile, taken or not;
/// nothing of what it said.
pub const AUDIT_WORD: &str = "hook_record";

/// The events the record takes from a hook.
pub const RECORD_EVENTS: [&str; 9] = [
    "SessionStart",
    "SessionEnd",
    "UserPromptSubmit",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "SubagentStart",
    "SubagentStop",
    "Stop",
];
/// The events that are recorded only at [`RecordLevel::Prompts`].
pub const PROMPT_EVENTS: [&str; 2] = ["UserPromptSubmit", "Stop"];
/// The events that may carry a text (a prompt or the last answer).
pub const TEXT_EVENTS: [&str; 3] = ["UserPromptSubmit", "Stop", "SubagentStop"];

/// The events whose entries a setup writes for this level, in the order of
/// [`RECORD_EVENTS`]. None at `Off`.
pub fn events_for(level: RecordLevel) -> Vec<&'static str> {
    match level {
        RecordLevel::Off => Vec::new(),
        RecordLevel::Actions => RECORD_EVENTS
            .into_iter()
            .filter(|event| !PROMPT_EVENTS.contains(event))
            .collect(),
        RecordLevel::Prompts => RECORD_EVENTS.to_vec(),
    }
}

/// Which field of the input of a tool says what the call was about. The
/// senders use the same table ([`SUBJECT_FIELDS`]).
pub fn subject_field(tool: &str) -> Option<&'static str> {
    SUBJECT_FIELDS
        .iter()
        .find(|(name, _)| *name == tool)
        .map(|(_, field)| *field)
}

/// The tools whose subject is recorded, each with its field.
pub const SUBJECT_FIELDS: [(&str, &str); 12] = [
    ("Bash", "command"),
    ("Read", "file_path"),
    ("Edit", "file_path"),
    ("Write", "file_path"),
    ("MultiEdit", "file_path"),
    ("NotebookEdit", "notebook_path"),
    ("Glob", "pattern"),
    ("Grep", "pattern"),
    ("WebFetch", "url"),
    ("WebSearch", "query"),
    ("Task", "description"),
    ("Agent", "description"),
];

/// A line of the record as a hook sent it, every field of the form its
/// rule asks for. Its [`std::fmt::Debug`] shows no text.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct AgentRecord {
    /// One of [`RECORD_EVENTS`].
    pub event: &'static str,
    /// 1 to 48 of ASCII letters, digits, `_ - .`.
    pub tool_name: Option<String>,
    /// At most [`MAX_SUBJECT`] bytes.
    pub subject: Option<String>,
    pub duration_ms: Option<u64>,
    /// 1 to 64 of `A-Z a-z 0-9 _ -`.
    pub tool_use_id: Option<String>,
    pub agent_id: Option<String>,
    /// 1 to 64 of `A-Z a-z 0-9 _ - : .`.
    pub agent_type: Option<String>,
    /// 1 to 64 of `A-Z a-z 0-9 -`.
    pub session_id: Option<String>,
    /// 1 to 32 of `a-z _`.
    pub source: Option<String>,
    pub reason: Option<String>,
    /// At most [`MAX_TEXT`] bytes, only on one of [`TEXT_EVENTS`].
    pub text: Option<String>,
}

impl std::fmt::Debug for AgentRecord {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AgentRecord")
            .field("event", &self.event)
            .field("tool_name", &self.tool_name)
            .field("subject_bytes", &self.subject.as_ref().map(String::len))
            .field("text_bytes", &self.text.as_ref().map(String::len))
            .finish_non_exhaustive()
    }
}

/// Where a record entry came from: this machine, or the host of a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordSite {
    Local,
    Host(String),
}

impl RecordSite {
    fn profile(&self) -> Option<String> {
        match self {
            RecordSite::Local => None,
            RecordSite::Host(profile) => Some(profile.clone()),
        }
    }
}

impl AgentRecord {
    /// The entry the store keeps of this line at this level, for this pane,
    /// taken at `time`; `None` if the level keeps nothing of it. Below
    /// [`RecordLevel::Prompts`] no text is kept and the events of prompts
    /// are not kept at all, whatever the sender sent. Private keys are
    /// taken out of every text.
    pub fn entry(
        self,
        level: RecordLevel,
        pane: u64,
        site: &RecordSite,
        time: u64,
    ) -> Option<RecordEntry> {
        let text = match level {
            RecordLevel::Off => return None,
            RecordLevel::Actions if PROMPT_EVENTS.contains(&self.event) => return None,
            RecordLevel::Actions => None,
            RecordLevel::Prompts => self.text,
        };
        let ok = match self.event {
            "PostToolUse" => Some(true),
            "PostToolUseFailure" => Some(false),
            _ => None,
        };
        let mut entry = RecordEntry {
            time,
            pane,
            profile: site.profile(),
            event: self.event.to_owned(),
            tool: self.tool_name,
            subject: self.subject,
            ok,
            duration_ms: self.duration_ms,
            tool_use_id: self.tool_use_id,
            agent_id: self.agent_id,
            agent_type: self.agent_type,
            session_id: self.session_id,
            source: self.source,
            reason: self.reason,
            verdict: None,
            rule: None,
            text,
            from_host: matches!(site, RecordSite::Host(_)),
            redacted: false,
        };
        redact(&mut entry);
        Some(entry)
    }
}

/// The entry of a verdict of the checking hook: only `deny` and `ask` are
/// kept (after `none` the tool runs, and `PostToolUse` says so). The
/// subject is the judged fields of the call, one after the other.
pub fn check_entry(
    call: &Call,
    verdict: &Verdict,
    level: RecordLevel,
    pane: u64,
    site: &RecordSite,
    time: u64,
) -> Option<RecordEntry> {
    if level == RecordLevel::Off || verdict.decision == Decision::None {
        return None;
    }
    let subject: Vec<&str> = call
        .fields
        .iter()
        .map(|(_, value)| value.as_str())
        .collect();
    let subject = subject.join(" ");
    let mut entry = RecordEntry {
        time,
        pane,
        profile: site.profile(),
        event: CHECK_EVENT.to_owned(),
        tool: (!call.tool.is_empty()).then(|| call.tool.to_owned()),
        subject: (!subject.is_empty()).then(|| cut(subject, MAX_SUBJECT)),
        verdict: Some(verdict.decision.word().to_owned()),
        rule: Some(verdict.rule.to_owned()),
        from_host: matches!(site, RecordSite::Host(_)),
        ..RecordEntry::default()
    };
    redact(&mut entry);
    Some(entry)
}

/// Takes private keys out of the texts of an entry and marks it if any
/// went.
fn redact(entry: &mut RecordEntry) {
    for text in [&mut entry.subject, &mut entry.text].into_iter().flatten() {
        let (hidden, any) = crate::command::hide_private_keys(text);
        if any {
            *text = hidden;
            entry.redacted = true;
        }
    }
}

/// At most `most` bytes of a text, cut at a character.
fn cut(mut text: String, most: usize) -> String {
    if text.len() > most {
        let mut at = most;
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        text.truncate(at);
    }
    text
}

/// How reading a line of the socket as a record ended.
#[derive(Debug)]
pub enum RecordLine {
    /// The line is no record line (an event or a check): read it as such.
    NotARecord,
    /// A line with a member `record` that is not one: dropped.
    Unreadable,
    Record {
        mark: PaneMark,
        // Boxed: a record is large and most lines are none.
        record: Box<AgentRecord>,
    },
}

/// Reads a line of the socket: `{"v":1,"mark":"<mark>","record":{...}}` and
/// nothing else, at most [`MAX_RECORD_LINE`] bytes. A line without the
/// member `record` is [`RecordLine::NotARecord`].
pub fn read_record_line(line: &[u8]) -> RecordLine {
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(line) else {
        return RecordLine::NotARecord;
    };
    let Some(record) = fields.remove("record") else {
        return RecordLine::NotARecord;
    };
    if line.len() > MAX_RECORD_LINE {
        return RecordLine::Unreadable;
    }
    let read = || -> Option<(PaneMark, AgentRecord)> {
        if fields.remove("v")?.as_u64()? != RECORD_VERSION {
            return None;
        }
        let mark = match fields.remove("mark")? {
            Value::String(mark) => PaneMark::parse(&mark)?,
            _ => return None,
        };
        if !fields.is_empty() {
            return None;
        }
        let Value::Object(record) = record else {
            return None;
        };
        Some((mark, record_from(record)?))
    };
    match read() {
        Some((mark, record)) => RecordLine::Record {
            mark,
            record: Box::new(record),
        },
        None => RecordLine::Unreadable,
    }
}

/// 1 to `most` bytes, each one that `allowed` takes.
fn made_of(text: &str, most: usize, allowed: impl Fn(u8) -> bool) -> bool {
    (1..=most).contains(&text.len()) && text.bytes().all(allowed)
}

fn is_tool_name(text: &str) -> bool {
    made_of(text, 48, |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')
    })
}

fn is_id(text: &str) -> bool {
    made_of(text, 64, |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
    })
}

fn is_agent_type(text: &str) -> bool {
    made_of(text, 64, |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.')
    })
}

fn is_session_id(text: &str) -> bool {
    made_of(text, 64, |byte| {
        byte.is_ascii_alphanumeric() || byte == b'-'
    })
}

fn is_word(text: &str) -> bool {
    made_of(text, 32, |byte| byte.is_ascii_lowercase() || byte == b'_')
}

/// The record in the object of a line, by the rules of [`AgentRecord`].
fn record_from(mut fields: Map<String, Value>) -> Option<AgentRecord> {
    let mut take = |key: &str, fits: &dyn Fn(&str) -> bool| -> Result<Option<String>, ()> {
        match fields.remove(key) {
            None => Ok(None),
            Some(Value::String(text)) if fits(&text) => Ok(Some(text)),
            Some(_) => Err(()),
        }
    };
    let event = take("event", &|event: &str| RECORD_EVENTS.contains(&event)).ok()??;
    let event = RECORD_EVENTS.into_iter().find(|known| *known == event)?;
    let subject_fits = |text: &str| text.len() <= MAX_SUBJECT;
    let text_fits = |text: &str| text.len() <= MAX_TEXT;
    let mut record = AgentRecord {
        event,
        tool_name: take("tool_name", &is_tool_name).ok()?,
        subject: take("subject", &subject_fits).ok()?,
        duration_ms: None,
        tool_use_id: take("tool_use_id", &is_id).ok()?,
        agent_id: take("agent_id", &is_id).ok()?,
        agent_type: take("agent_type", &is_agent_type).ok()?,
        session_id: take("session_id", &is_session_id).ok()?,
        source: take("source", &is_word).ok()?,
        reason: take("reason", &is_word).ok()?,
        text: take("text", &text_fits).ok()?,
    };
    record.duration_ms = match fields.remove("duration_ms") {
        None => None,
        Some(value) => Some(value.as_u64().filter(|ms| *ms <= 1_000_000_000_000)?),
    };
    // A text only where an event carries one.
    if record.text.is_some() && !TEXT_EVENTS.contains(&event) {
        return None;
    }
    // A key of no field: none of the environment, no output, nothing else.
    fields.is_empty().then_some(record)
}

/// Counts the entries of each pane in the current second.
#[derive(Debug, Default)]
pub struct RecordRate {
    seen: HashMap<u64, (Instant, u32)>,
}

impl RecordRate {
    /// Whether one more entry of this pane may be taken now.
    pub fn take(&mut self, pane: u64, now: Instant) -> bool {
        // Seconds long past say nothing any more.
        if self.seen.len() > 1024 {
            self.seen
                .retain(|_, (since, _)| now.duration_since(*since) < Duration::from_secs(1));
        }
        let (since, taken) = self.seen.entry(pane).or_insert((now, 0));
        if now.duration_since(*since) >= Duration::from_secs(1) {
            *since = now;
            *taken = 0;
        }
        if *taken >= MAX_PER_SECOND {
            return false;
        }
        *taken += 1;
        true
    }
}

/// The limits of a store; [`RecordLimits::default`] holds the constants of
/// this module, tests make them small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordLimits {
    pub file_bytes: u64,
    pub store_bytes: u64,
    pub age_ms: u64,
}

impl Default for RecordLimits {
    fn default() -> Self {
        Self {
            file_bytes: MAX_FILE_BYTES,
            store_bytes: MAX_STORE_BYTES,
            age_ms: MAX_AGE_MS,
        }
    }
}

/// Why the store could not do what it was asked.
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("the place of the record is not absolute")]
    NotAbsolute,
    #[error("the place of the record is not a private directory of this user: {0}")]
    NotPrivate(PathBuf),
    #[error("the record cannot hold this entry: {0}")]
    Invalid(&'static str),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// What a read gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordRead {
    /// The newest last.
    pub entries: Vec<RecordEntry>,
    /// False if older entries were left out.
    pub complete: bool,
    /// Lines that are no entries.
    pub damaged: u32,
    /// Lines of another kind, passed over.
    pub other: u32,
}

/// The record on disk. See the description of this module.
#[derive(Debug)]
pub struct RecordStore {
    directory: PathBuf,
    limits: RecordLimits,
    /// Puts writing, rotating, tidying and deleting in a row, and when the
    /// store was last tidied.
    turn: Mutex<Option<u64>>,
}

/// Whether a text is the id of a profile: 32 of `0-9 a-f`.
pub fn is_profile_id(text: &str) -> bool {
    text.len() == 32
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn me() -> u32 {
    rustix::process::getuid().as_raw()
}

impl RecordStore {
    /// Opens the store at `directory` with the limits of this module, and
    /// makes it (0700) if it is not there.
    pub fn open(directory: &Path) -> Result<Self, RecordError> {
        Self::with_limits(directory, RecordLimits::default())
    }

    /// The same with other limits.
    pub fn with_limits(directory: &Path, limits: RecordLimits) -> Result<Self, RecordError> {
        if !directory.is_absolute() {
            return Err(RecordError::NotAbsolute);
        }
        private_directory(directory, true)?;
        Ok(Self {
            directory: directory.to_owned(),
            limits,
            turn: Mutex::new(None),
        })
    }

    /// Where the store is.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The limits it keeps.
    pub fn limits(&self) -> RecordLimits {
        self.limits
    }

    /// The directory of the panes of one host.
    fn host_directory(&self, profile: Option<&str>) -> Result<PathBuf, RecordError> {
        match profile {
            None => Ok(self.directory.join(LOCAL_DIRECTORY)),
            Some(id) if is_profile_id(id) => Ok(self.directory.join(format!("{HOST_PREFIX}{id}"))),
            Some(_) => Err(RecordError::Invalid("the profile is no id")),
        }
    }

    /// The directories of all hosts there are, this machine first.
    fn host_directories(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let Ok(listing) = std::fs::read_dir(&self.directory) else {
            return found;
        };
        for item in listing.flatten() {
            let name = item.file_name();
            let Some(name) = name.to_str() else { continue };
            let is_host = name == LOCAL_DIRECTORY
                || name.strip_prefix(HOST_PREFIX).is_some_and(is_profile_id);
            let path = item.path();
            // A link or anything else that is no directory is never
            // followed.
            let plain = std::fs::symlink_metadata(&path)
                .is_ok_and(|seen| seen.is_dir() && seen.uid() == me());
            if is_host && plain {
                found.push(path);
            }
        }
        found.sort();
        found
    }

    /// Writes one entry into the file of its pane. The texts in it were
    /// cleaned of private keys by whoever made it ([`AgentRecord::entry`],
    /// [`check_entry`]); they are cleaned once more here.
    pub fn append(&self, entry: &RecordEntry, now_ms: u64) -> Result<(), RecordError> {
        let mut entry = entry.clone();
        redact(&mut entry);
        let line = encode(&entry)?;
        let mut turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let directory = self.host_directory(entry.profile.as_deref())?;
        private_directory(&directory, true)?;
        let path = directory.join(format!("pane-{}.jsonl", entry.pane));
        let older = directory.join(format!("pane-{}.1.jsonl", entry.pane));
        let size = match regular_file(&path)? {
            Some(seen) => seen.len(),
            None => 0,
        };
        if size > 0 && size + line.len() as u64 > self.limits.file_bytes {
            // The older half goes, this file becomes it.
            if regular_file(&older)?.is_some() {
                remove(&older)?;
            }
            std::fs::rename(&path, &older).map_err(|source| RecordError::Io {
                path: path.clone(),
                source,
            })?;
        }
        let mut file = open_append(&path)?;
        file.write_all(&line).map_err(|source| RecordError::Io {
            path: path.clone(),
            source,
        })?;
        let due = turn.is_none_or(|last| now_ms.saturating_sub(last) >= TIDY_EVERY_MS);
        if due {
            *turn = Some(now_ms);
            self.tidy_now(now_ms);
        }
        Ok(())
    }

    /// Tidies the store: files older than the age limit go, files whose
    /// first entries are older are cut to the newer ones, and while the
    /// store is larger than its limit the oldest files go.
    pub fn tidy(&self, now_ms: u64) {
        let mut turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        *turn = Some(now_ms);
        self.tidy_now(now_ms);
    }

    fn tidy_now(&self, now_ms: u64) {
        let cutoff = now_ms.saturating_sub(self.limits.age_ms);
        let mut files: Vec<(u64, u64, PathBuf)> = Vec::new();
        for directory in self.host_directories() {
            for path in record_files(&directory) {
                let Ok(Some(seen)) = regular_file(&path) else {
                    continue;
                };
                let modified = modified_ms(&seen);
                if modified < cutoff {
                    let _ = remove(&path);
                    continue;
                }
                if first_time(&path).is_some_and(|first| first < cutoff) {
                    let _ = keep_from(&path, cutoff);
                }
                let size = regular_file(&path)
                    .ok()
                    .flatten()
                    .map_or(0, |seen| seen.len());
                files.push((modified, size, path));
            }
        }
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        files.sort();
        for (_, size, path) in files {
            if total <= self.limits.store_bytes {
                break;
            }
            if remove(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }

    /// The bytes of all records now.
    pub fn bytes(&self) -> u64 {
        self.host_directories()
            .iter()
            .flat_map(|directory| record_files(directory))
            .filter_map(|path| regular_file(&path).ok().flatten())
            .map(|seen| seen.len())
            .sum()
    }

    /// The newest `most` entries of a pane or a host, the newest last,
    /// none older than the age limit.
    pub fn read(
        &self,
        scope: &RecordScope,
        now_ms: u64,
        most: usize,
    ) -> Result<RecordRead, RecordError> {
        let files = match scope {
            RecordScope::Pane { pane } => self.pane_files(pane.0),
            RecordScope::Host { profile } => {
                let directory = self.host_directory(profile.as_deref())?;
                let mut files = record_files(&directory);
                // The older half of a pane before the newer one.
                files.sort_by_key(|path| !is_older_half(path));
                files
            }
            RecordScope::All {} => return Err(RecordError::Invalid("read one pane or one host")),
        };
        let cutoff = now_ms.saturating_sub(self.limits.age_ms);
        let mut read = RecordRead {
            complete: true,
            ..RecordRead::default()
        };
        for path in files {
            read_file(&path, cutoff, &mut read);
        }
        read.entries.sort_by_key(|entry| entry.time);
        let most = most.min(MAX_READ);
        if read.entries.len() > most {
            read.entries.drain(..read.entries.len() - most);
            read.complete = false;
        }
        Ok(read)
    }

    /// What a client may read of the record of a pane: only what came
    /// after the last moment the pane was isolated, the newest `most` (at
    /// most [`MAX_CLIENT_ENTRIES`]) and at most [`MAX_CLIENT_BYTES`]. A
    /// pane that is isolated now gives nothing.
    pub fn read_for_client(
        &self,
        pane: u64,
        now_ms: u64,
        most: usize,
    ) -> Result<RecordRead, RecordError> {
        let sealed = self.sealed_through(pane);
        if sealed == u64::MAX {
            return Ok(RecordRead {
                complete: true,
                ..RecordRead::default()
            });
        }
        let mut read = self.read(
            &RecordScope::Pane {
                pane: mimir_proto::PaneId(pane),
            },
            now_ms,
            MAX_READ,
        )?;
        let before = read.entries.len();
        read.entries.retain(|entry| entry.time > sealed);
        if read.entries.len() != before {
            read.complete = false;
        }
        let most = most.min(MAX_CLIENT_ENTRIES as usize);
        if read.entries.len() > most {
            read.entries.drain(..read.entries.len() - most);
            read.complete = false;
        }
        // The newest first into the room there is.
        let mut room = MAX_CLIENT_BYTES;
        let mut kept = 0;
        for entry in read.entries.iter().rev() {
            let size = serde_json::to_vec(entry).map_or(usize::MAX, |bytes| bytes.len());
            if size > room {
                break;
            }
            room -= size;
            kept += 1;
        }
        if kept < read.entries.len() {
            let gone = read.entries.len() - kept;
            read.entries.drain(..gone);
            read.complete = false;
        }
        Ok(read)
    }

    /// The files of a pane, wherever its host is, the older half first.
    fn pane_files(&self, pane: u64) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for directory in self.host_directories() {
            for name in [format!("pane-{pane}.1.jsonl"), format!("pane-{pane}.jsonl")] {
                let path = directory.join(name);
                if regular_file(&path).ok().flatten().is_some() {
                    files.push(path);
                }
            }
        }
        files
    }

    /// Removes the record of a pane, a host or all of it: the files go,
    /// cut to nothing first. The seals stay; they hold a time and nothing
    /// else. Returns how many files went.
    pub fn delete(&self, scope: &RecordScope) -> Result<u32, RecordError> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let (files, directories) = match scope {
            RecordScope::Pane { pane } => (self.pane_files(pane.0), Vec::new()),
            RecordScope::Host { profile } => {
                let directory = self.host_directory(profile.as_deref())?;
                (record_files(&directory), vec![directory])
            }
            RecordScope::All {} => {
                let directories = self.host_directories();
                let files = directories
                    .iter()
                    .flat_map(|directory| record_files(directory))
                    .collect();
                (files, directories)
            }
        };
        let mut gone = 0;
        for path in files {
            remove(&path)?;
            gone += 1;
        }
        for directory in directories {
            // Only if nothing is left in it: what is not Mimir's stays.
            let _ = std::fs::remove_dir(&directory);
        }
        Ok(gone)
    }

    /// Notes that the window isolated a pane (`isolated`) or lifted its
    /// isolation at `now_ms`. While it is isolated, and for everything up
    /// to the moment it was lifted, no client gets the record of the pane.
    pub fn seal(&self, pane: u64, isolated: bool, now_ms: u64) -> Result<(), RecordError> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let directory = self.directory.join(SEALS);
        private_directory(&directory, true)?;
        let path = directory.join(format!("pane-{pane}"));
        let text = if isolated {
            SEALED_NOW.to_owned()
        } else {
            // Lifted: up to now. Never earlier than a seal there is.
            let through = match self.read_seal(pane) {
                Some(u64::MAX) | None => now_ms,
                Some(earlier) => earlier.max(now_ms),
            };
            through.to_string()
        };
        write_whole(&path, text.as_bytes())
    }

    /// Up to when the record of a pane is kept from clients: `0` for a pane
    /// that was never isolated, `u64::MAX` while it is. A seal that cannot
    /// be read counts as isolated.
    pub fn sealed_through(&self, pane: u64) -> u64 {
        self.read_seal(pane).unwrap_or(0)
    }

    /// The seal of a pane: `None` without one, `u64::MAX` for one that is
    /// isolated now or that cannot be read.
    fn read_seal(&self, pane: u64) -> Option<u64> {
        let path = self.directory.join(SEALS).join(format!("pane-{pane}"));
        match regular_file(&path) {
            Ok(None) => None,
            Ok(Some(seen)) if seen.len() <= 32 => {
                let text = std::fs::read_to_string(&path).ok();
                let through = text.as_deref().map(str::trim).and_then(|text| {
                    if text == SEALED_NOW {
                        Some(u64::MAX)
                    } else {
                        text.parse::<u64>().ok()
                    }
                });
                Some(through.unwrap_or(u64::MAX))
            }
            // Something else at its place: fail closed.
            _ => Some(u64::MAX),
        }
    }
}

/// The line of an entry on disk, with its line break.
fn encode(entry: &RecordEntry) -> Result<Vec<u8>, RecordError> {
    let value = serde_json::to_value(entry).map_err(|_| RecordError::Invalid("not JSON"))?;
    let Value::Object(fields) = value else {
        return Err(RecordError::Invalid("not an object"));
    };
    let mut line = Map::new();
    line.insert("v".to_owned(), Value::from(RECORD_VERSION));
    line.insert("kind".to_owned(), Value::from(AGENT_KIND));
    line.extend(fields);
    let mut bytes =
        serde_json::to_vec(&Value::Object(line)).map_err(|_| RecordError::Invalid("not JSON"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// What one line on disk is.
enum Stored {
    Entry(Box<RecordEntry>),
    Other,
    Damaged,
}

fn decode(line: &[u8]) -> Stored {
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(line) else {
        return Stored::Damaged;
    };
    if fields.remove("v").and_then(|v| v.as_u64()) != Some(RECORD_VERSION) {
        return Stored::Damaged;
    }
    match fields.remove("kind") {
        Some(Value::String(kind)) if kind == AGENT_KIND => {}
        Some(Value::String(_)) => return Stored::Other,
        _ => return Stored::Damaged,
    }
    match serde_json::from_value::<RecordEntry>(Value::Object(fields)) {
        Ok(entry) => Stored::Entry(Box::new(entry)),
        Err(_) => Stored::Damaged,
    }
}

/// Adds the entries of one file that are not older than `cutoff`.
fn read_file(path: &Path, cutoff: u64, read: &mut RecordRead) {
    let Ok(Some(seen)) = regular_file(path) else {
        return;
    };
    if seen.len() > MAX_READ_FILE {
        read.damaged += 1;
        return;
    }
    let Ok(file) = File::open(path) else {
        return;
    };
    let mut bytes = Vec::new();
    if file.take(MAX_READ_FILE).read_to_end(&mut bytes).is_err() {
        read.damaged += 1;
        return;
    }
    for line in bytes.split(|byte| *byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        match decode(line) {
            Stored::Entry(entry) if entry.time >= cutoff => read.entries.push(*entry),
            Stored::Entry(_) => {}
            Stored::Other => read.other += 1,
            Stored::Damaged => read.damaged += 1,
        }
    }
}

/// The time of the first entry of a file, if it has one.
fn first_time(path: &Path) -> Option<u64> {
    let file = File::open(path).ok()?;
    let mut first = Vec::new();
    BufReader::new(file.take(MAX_RECORD_LINE as u64 * 4))
        .read_until(b'\n', &mut first)
        .ok()?;
    match decode(first.strip_suffix(b"\n").unwrap_or(&first)) {
        Stored::Entry(entry) => Some(entry.time),
        _ => None,
    }
}

/// Rewrites a file with only the entries from `cutoff` on (and every line
/// of another kind), beside it first and then over it.
fn keep_from(path: &Path, cutoff: u64) -> Result<(), RecordError> {
    let io = |source| RecordError::Io {
        path: path.to_owned(),
        source,
    };
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_READ_FILE).read_to_end(&mut bytes))
        .map_err(io)?;
    let mut kept = Vec::with_capacity(bytes.len());
    for line in bytes.split(|byte| *byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        let old = matches!(decode(line), Stored::Entry(entry) if entry.time < cutoff);
        if !old {
            kept.extend_from_slice(line);
            kept.push(b'\n');
        }
    }
    write_whole(path, &kept)
}

/// Writes a whole file beside its place and then over it, for its owner
/// alone.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), RecordError> {
    let io = |source| RecordError::Io {
        path: path.to_owned(),
        source,
    };
    let mut beside = path.as_os_str().to_owned();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    if std::fs::symlink_metadata(&beside).is_ok() {
        std::fs::remove_file(&beside).map_err(io)?;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&beside)
        .map_err(io)?;
    file.write_all(bytes).map_err(io)?;
    file.sync_all().map_err(io)?;
    std::fs::rename(&beside, path).map_err(io)
}

/// The files of the record in one directory of a host.
fn record_files(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(listing) = std::fs::read_dir(directory) else {
        return files;
    };
    for item in listing.flatten() {
        let name = item.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(rest) = name.strip_prefix("pane-") else {
            continue;
        };
        let number = rest
            .strip_suffix(".1.jsonl")
            .or_else(|| rest.strip_suffix(".jsonl"));
        if number
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
        {
            files.push(item.path());
        }
    }
    files.sort();
    files
}

fn is_older_half(path: &Path) -> bool {
    path.to_str().is_some_and(|path| path.ends_with(".1.jsonl"))
}

/// Milliseconds since the Unix epoch of the last change of a file.
fn modified_ms(seen: &std::fs::Metadata) -> u64 {
    let seconds = u64::try_from(seen.mtime()).unwrap_or(0);
    let nanos = u64::try_from(seen.mtime_nsec()).unwrap_or(0);
    seconds
        .saturating_mul(1000)
        .saturating_add(nanos / 1_000_000)
}

/// What is at `path`: `None` for nothing, the metadata of a regular file of
/// this user, an error for anything else (a link, a directory, a file of
/// another user): never followed, never used.
fn regular_file(path: &Path) -> Result<Option<std::fs::Metadata>, RecordError> {
    match std::fs::symlink_metadata(path) {
        Ok(seen) if seen.is_file() && seen.uid() == me() => Ok(Some(seen)),
        Ok(_) => Err(RecordError::NotPrivate(path.to_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(RecordError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Opens the file of a pane to add to it, making it for its owner alone
/// if it is not there. Nothing that is not a regular file of this user is
/// opened.
fn open_append(path: &Path) -> Result<File, RecordError> {
    let io = |source| RecordError::Io {
        path: path.to_owned(),
        source,
    };
    if regular_file(path)?.is_some() {
        return OpenOptions::new().append(true).open(path).map_err(io);
    }
    OpenOptions::new()
        .append(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(io)
}

/// Removes a file for good: cut to nothing first, so that its bytes are
/// not found under another name, then its name.
fn remove(path: &Path) -> Result<(), RecordError> {
    let io = |source| RecordError::Io {
        path: path.to_owned(),
        source,
    };
    if regular_file(path)?.is_none() {
        return Ok(());
    }
    OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| {
            file.set_len(0)?;
            file.sync_all()
        })
        .map_err(io)?;
    std::fs::remove_file(path).map_err(io)
}

/// Makes a directory for its owner alone if `make` and it is not there,
/// and checks that it is one: no link, this user's, closed to everyone
/// else.
fn private_directory(directory: &Path, make: bool) -> Result<(), RecordError> {
    if make {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .map_err(|source| RecordError::Io {
                path: directory.to_owned(),
                source,
            })?;
    }
    match std::fs::symlink_metadata(directory) {
        Ok(seen) if seen.is_dir() && seen.uid() == me() && seen.mode() & 0o077 == 0 => Ok(()),
        Ok(_) => Err(RecordError::NotPrivate(directory.to_owned())),
        Err(source) => Err(RecordError::Io {
            path: directory.to_owned(),
            source,
        }),
    }
}

/// The kind of the entry in the store of entries that holds the level of
/// the record for the panes on this machine.
pub const LEVEL_KIND: &str = "record_local";

/// The value of that entry.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LevelValue {
    level: RecordLevel,
}

/// The level of the record for the panes on this machine, as the store
/// holds it: the newest live entry of [`LEVEL_KIND`], what was done
/// ([`RecordLevel::Actions`]) where there is none or it cannot be read.
pub fn local_level_in(store: &crate::store::Store) -> RecordLevel {
    let Ok(listing) = store.list::<LevelValue>(LEVEL_KIND) else {
        return RecordLevel::default();
    };
    listing
        .live()
        .max_by_key(|entry| entry.modified)
        .and_then(|entry| entry.value.as_ref())
        .map_or(RecordLevel::default(), |value| value.level)
}

/// Keeps the level of the record for the panes on this machine: in the
/// entry there is, or a new one.
pub fn set_local_level_in(
    store: &crate::store::Store,
    level: RecordLevel,
) -> Result<(), crate::store::StoreError> {
    let id = match store.list::<LevelValue>(LEVEL_KIND) {
        Ok(listing) => listing
            .live()
            .max_by_key(|entry| entry.modified)
            .map(|entry| entry.id.clone()),
        Err(_) => None,
    };
    let id = match id {
        Some(id) => id,
        None => crate::store::Store::new_id()?,
    };
    store.put(LEVEL_KIND, &id, &LevelValue { level })?;
    Ok(())
}

/// Where the record of the user is: `mimir-rs-record` beside the
/// directory of the entries (`<data>/mimir-rs`) and the vault, never in
/// either. `variable` looks up an environment variable.
pub fn record_path(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let absolute = |name: &str| {
        variable(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let data = absolute("XDG_DATA_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".local").join("share")))?;
    Some(data.join("mimir-rs-record"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_is_beside_the_data_and_never_in_it() {
        let variable = |name: &str| (name == "XDG_DATA_HOME").then(|| "/d".to_owned());
        assert_eq!(
            record_path(variable),
            Some(PathBuf::from("/d/mimir-rs-record"))
        );
        let home = |name: &str| (name == "HOME").then(|| "/h".to_owned());
        assert_eq!(
            record_path(home),
            Some(PathBuf::from("/h/.local/share/mimir-rs-record"))
        );
        assert_eq!(record_path(|_| Some("relative".to_owned())), None);
    }

    #[test]
    fn the_events_of_each_level() {
        assert!(events_for(RecordLevel::Off).is_empty());
        let actions = events_for(RecordLevel::Actions);
        assert!(!actions.contains(&"UserPromptSubmit"));
        assert!(!actions.contains(&"Stop"));
        assert!(actions.contains(&"PostToolUse"));
        assert_eq!(events_for(RecordLevel::Prompts), RECORD_EVENTS.to_vec());
    }
}
