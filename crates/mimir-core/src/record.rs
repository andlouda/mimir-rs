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
//! prompt and no answer below [`RecordLevel::Prompts`]. Every text goes
//! through [`crate::command::hide_private_keys`] before it is kept, and
//! through [`cleaned`] whenever it is shown ([`shown`]).
//!
//! # Where it is kept
//!
//! A directory of its own ([`RecordStore`]), beside the data of the entries
//! and the vault and never in either, for its owner alone (0700, files
//! 0600), never followed through a link.
//!
//! **With a vault** (set up, open or locked; the owner's choice of 22
//! December 2026, "Mit dem Vault verschlüsseln"), sealed per line to a
//! public key ([`crate::record_seal`]):
//!
//! ```text
//! <record>/record.pub                 the public key every line is sealed to
//! <record>/sealed/<32 hex>.rec        the entries of one pane, one file of many
//! <record>/isolation/<32 hex>.rec     when panes were isolated and lifted
//! ```
//!
//! The vault keeps what those files say of each pane besides
//! ([`ISOLATION_MARKS`], one of Mimir's own secrets): up to when its
//! record is kept from clients, and whether it was isolated last. Whoever
//! deletes the files of isolation does not give clients the record of
//! the time a pane was isolated: what the vault keeps counts as well (the
//! third review of 22 December 2026, M6). Marks of a run in which the
//! vault was never opened reach it at the next opening of that run only.
//!
//! Every line of a file is sealed on its own and bound to the id of its
//! file (its name) and its number in it; the first line says whose the
//! file is (a pane, by its number and its host). The names are random, so
//! that whoever has the files and not the vault learns how many there are,
//! how large, and when they changed, and nothing of panes, hosts or what
//! was done. The private key is a secret of the vault ([`RECORD_KEY`]),
//! read without counting as a use of it ([`RecordVault::record_key`]).
//!
//! Writing needs no open vault once the vault vouched for the key in this
//! run: the store keeps the public key in memory. Before that (from the
//! start of a run until the vault is first opened in it) lines wait in
//! memory, at most [`MAX_WAITING_BYTES`] (a seal of an isolated pane is
//! never dropped), and are sealed when the vault is opened
//! ([`RecordStore::unlocked`]). `record.pub` is never sealed to on its own
//! word (finding H4): it is a file of the user's like every other, and
//! nothing that could vouch for it can be checked without the vault (a
//! fingerprint beside it could be written by whoever wrote the key; one
//! in the vault or under a seal needs the vault open). What waits is lost
//! if Mimir ends before the vault is opened; the page "History" counts it,
//! and a small open file `waiting/<32 hex>` says how many and since when, so
//! that the next run can say it ([`waiting_note`]).
//!
//! At every opening the public key beside the record is checked against
//! the one of the private key in the vault ([`KeyCheck`]). Another one is
//! named, set right, written into the audit log by the core
//! ([`RecordStore::take_key_finding`]), and never used: nothing of the run
//! was sealed to it.
//!
//! **Once a vault was seen, the record is never plain again in the run**
//! (finding H2; [`VaultSeen`]): a vault set up at any moment of the run,
//! or at the start `record.pub` or a sealed file of entries, latches it.
//! A vault that is gone afterwards (its head renamed, say) is taken as
//! locked: lines are sealed to the key the vault vouched for, or wait;
//! reads are refused ([`RecordError::NoVault`]); every pane counts as
//! isolated for clients. Only the user's ending of the vault in the window
//! ([`RecordStore::vault_ended`]) makes it plain again.
//!
//! Reading needs the open vault: [`RecordError::Locked`] while it is
//! locked, to the window and to a client alike, never an empty answer.
//!
//! **Without a vault** (none in this run, or none set up and none seen)
//! the record is plain, as it was before the seal, and the window says so:
//!
//! ```text
//! <record>/local/pane-<n>.jsonl          a pane on this machine
//! <record>/local/pane-<n>.1.jsonl        the file before it (`.2` the one
//!                                        before that, and so on)
//! <record>/host-<profile>/pane-<n>.jsonl a pane on the host of a profile
//! <record>/seals/pane-<n>                up to when clients may not read
//! ```
//!
//! Plain files that are there while there is a vault (written before the
//! update, or before the vault was set up) are left as they are until the
//! owner chooses to seal them ([`RecordStore::seal_plain`]) or to remove
//! them ([`RecordStore::remove_plain`]); they are not read while there is
//! a vault, neither for the window nor for a client. Their seals still
//! count for clients.
//!
//! One entry is one line of JSON with `"v":1` and `"kind":"agent"` before
//! the fields of [`RecordEntry`], plain or before it is sealed. A line of
//! another kind (a later recording of the terminal) is passed over and
//! counted, never called damaged.
//!
//! Limits: [`MAX_FILE_BYTES`] per file, a sealed file takes lines for at
//! most [`FILE_SPAN_MS`], [`MAX_STORE_BYTES`] for all, [`MAX_AGE_MS`] (a
//! day at least). Deleting removes the files.
//!
//! What is kept never depends on how much is sent ([`budget`], finding M5
//! of the audit of the hooks on hosts): a pane adds at most
//! [`budget::PANE_HOUR_BYTES`] in an hour, and a line beyond that is
//! counted and not stored. A pane keeps [`budget::PANE_BYTES`] (in one
//! run, for the sealed record), and its oldest file goes only when its
//! older files hold more: by bytes, never by a number of files, and so
//! never an entry of the last day. Lines that wait for a key make no room
//! for each other either: one that does not fit is counted. Whatever a
//! size pushes out (of a pane, or of the whole record) is told to the log
//! of hooks before it goes ([`DropLog`], [`DROPPED_WORD`]), and stays if
//! it cannot be told.
//!
//! # What a client gets
//!
//! Only through `Tool::ReadRecord`, for a pane the gate lets it see, and
//! only what came after the last moment that pane was isolated
//! ([`RecordStore::seal`]): isolation is about the reach of AI, not about
//! recording, so isolated panes are recorded and their record is kept from
//! every client, also once the isolation is lifted.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use mimir_proto::{PermissionMode, RecordEntry, RecordLevel, RecordScope};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use zeroize::Zeroizing;

use crate::guard::{Call, Decision, Verdict};
use crate::line_file::{self, Held};
use crate::pane_mark::PaneMark;
use crate::patience::Deadline;
use crate::record_seal::{self, LinePlace, PrivateKey, PublicKey, SealError, FILE_ID_LENGTH};
use crate::secrets::{Secret, SecretError, SecretId, Vault, VaultState};
use crate::vault_seen::VaultSeen;

pub use crate::record_seal::RECORD_KEY;

pub mod budget;
pub mod drop_log;
pub mod kept_notes;
mod plain;
mod room;
pub mod too_many;
pub mod waiting_note;

pub use budget::{DropLog, Limited, PaneNote, DROPPED_WORD};
pub use drop_log::AuditDrops;
pub use too_many::TOO_MANY_EVENT;
pub use waiting_note::NeverKept;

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
/// The most bytes of one file before a new one is begun.
pub const MAX_FILE_BYTES: u64 = 2 << 20;
/// The most bytes of all records together; beyond, the oldest files go.
pub const MAX_STORE_BYTES: u64 = 256 << 20;
/// How long an entry is kept: 30 days.
pub const MAX_AGE_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// How long one file takes lines: a day. Files go whole when they are too
/// old, so an entry is kept at most this much longer than [`MAX_AGE_MS`].
pub const FILE_SPAN_MS: u64 = 24 * 60 * 60 * 1000;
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
/// The most bytes of lines that wait in memory for a key to be sealed to.
pub const MAX_WAITING_BYTES: usize = 4 << 20;
/// The file of the public key, beside the record.
pub const PUBLIC_FILE: &str = "record.pub";
/// The largest file that is read at all; a larger one is no record.
const MAX_READ_FILE: u64 = 4 * MAX_FILE_BYTES;
/// The directories of the sealed record: the entries, and the seals of
/// isolated panes.
const SEALED: &str = "sealed";
const ISOLATION: &str = "isolation";
/// Where sealed files of isolation lie that no key of the vault opens, once
/// the user made the key of the record anew: kept as they are, and read by
/// nothing ([`RecordStore::make_key_anew`]).
pub const ISOLATION_ASIDE: &str = "isolation-unread";
const SEALED_ENDING: &str = ".rec";
/// The kinds of the sealed lines that are no entries.
const FILE_KIND: &str = "file";
const SEALS_KIND: &str = "seals";
const SEAL_KIND: &str = "seal";
/// The directories of the plain record (a run without a vault, and the
/// record of before the seal): of the panes of this machine, the start of
/// that of a host, and the seals.
const LOCAL_DIRECTORY: &str = "local";
const HOST_PREFIX: &str = "host-";
const SEALS: &str = "seals";
/// What a plain seal says while the pane is isolated.
const SEALED_NOW: &str = "isolated";
/// The event of an entry for a verdict of the checking hook.
pub const CHECK_EVENT: &str = "Check";
/// The event of an entry that says in which permission mode the agent runs
/// from now on (`docs/SPEC.md`, "Der Modus des Agenten").
pub const MODE_EVENT: &str = "PermissionMode";
/// The word of a line of the record in the log of hooks
/// (`crate::audit::HOOK_EVENTS`): which pane, which profile, taken or not;
/// nothing of what it said.
pub const AUDIT_WORD: &str = "hook_record";
/// The words in the audit log for the owner's choice about the plain record
/// while there is a vault: sealed, or removed.
pub const PLAIN_SEALED_WORD: &str = "record_plain_sealed";
pub const PLAIN_REMOVED_WORD: &str = "record_plain_removed";
/// The words in the audit log for what the check of the public key found
/// at an opening of the vault: another key than the vault's beside the
/// record, or a key beside it that the vault has no private half for, in
/// which case none is made (one of `crate::audit::VAULT_ACTIONS`).
pub const KEY_SWAPPED_WORD: &str = "vault_record_key_swapped";
pub const KEY_ORPHANED_WORD: &str = "vault_record_key_orphaned";
/// The word in the audit log for the user's act that makes the key of an
/// orphaned record anew ([`RecordStore::make_key_anew`]; one of
/// `crate::audit::VAULT_ACTIONS`).
pub const KEY_ANEW_WORD: &str = "vault_record_key_anew";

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

/// The entry for a permission mode that begins: its word as `source`.
pub fn mode_entry(
    mode: PermissionMode,
    level: RecordLevel,
    pane: u64,
    site: &RecordSite,
    time: u64,
) -> Option<RecordEntry> {
    (level != RecordLevel::Off).then(|| RecordEntry {
        time,
        pane,
        profile: site.profile(),
        event: MODE_EVENT.to_owned(),
        source: Some(mode.word().to_owned()),
        from_host: matches!(site, RecordSite::Host(_)),
        ..RecordEntry::default()
    })
}

/// Takes private keys and the keys of AI clients out of the texts of an entry
/// and marks it if any went.
fn redact(entry: &mut RecordEntry) {
    for text in [&mut entry.subject, &mut entry.text].into_iter().flatten() {
        let (hidden, any) = crate::command::hide_private_keys(text);
        let without = crate::client_keys::hide_keys(&hidden);
        if any || matches!(without, std::borrow::Cow::Owned(_)) {
            *text = without.into_owned();
            entry.redacted = true;
        }
    }
}

/// A text of the record as it is shown, to the window and to a client
/// alike (finding V7: text from a host may carry escape sequences, marks
/// of direction or characters without width): every character that
/// [`crate::pane_name::is_refused`] refuses (control characters of C0 and
/// C1 and DEL, and with them the escape of every escape sequence, the
/// marks and isolates of direction, characters without width and other
/// invisible formatting) is written as its code, `\u{1b}`, as
/// [`char::escape_unicode`] writes it and the page "Protokoll" shows it.
/// Nothing is dropped, so what was sent can still be told; nothing hidden
/// is shown.
pub fn cleaned(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    for character in text.chars() {
        if crate::pane_name::is_refused(character) {
            kept.extend(character.escape_unicode());
        } else {
            kept.push(character);
        }
    }
    kept
}

/// An entry as it leaves the store: every text in it [`cleaned`]. The one
/// place for it: [`RecordStore::read`] and [`RecordStore::read_for_client`]
/// both end here, whatever file, plain or sealed, old or new, the entry
/// came from. What is kept on disk is what arrived (with private keys
/// taken out), so that nothing of it is lost.
pub fn shown(entry: &mut RecordEntry) {
    if let Some(text) = entry.profile.as_mut() {
        clean_in_place(text);
    }
    clean_in_place(&mut entry.event);
    for text in [
        &mut entry.tool,
        &mut entry.subject,
        &mut entry.tool_use_id,
        &mut entry.agent_id,
        &mut entry.agent_type,
        &mut entry.session_id,
        &mut entry.source,
        &mut entry.reason,
        &mut entry.verdict,
        &mut entry.rule,
        &mut entry.text,
    ]
    .into_iter()
    .flatten()
    {
        clean_in_place(text);
    }
}

fn clean_in_place(text: &mut String) {
    if text.chars().any(crate::pane_name::is_refused) {
        *text = cleaned(text);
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
/// What the call was about and the text are free text from the sender:
/// they are kept as they are and [`cleaned`] whenever they are shown
/// ([`shown`]).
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
    /// The record is sealed with the vault, and the vault is locked.
    #[error("the record is sealed with the vault, and the vault is locked")]
    Locked,
    /// What was asked needs a vault, and there is none.
    #[error("this needs the vault, and there is none")]
    NoVault,
    #[error("the vault did not give the key of the record: {0}")]
    Vault(SecretError),
    #[error("a line of the record could not be sealed: {0}")]
    Seal(SealError),
}

fn vault_error(error: SecretError) -> RecordError {
    match error {
        SecretError::Locked => RecordError::Locked,
        SecretError::NotSetUp => RecordError::NoVault,
        other => RecordError::Vault(other),
    }
}

/// Whether a failure of the store is that the vault is not open (locked,
/// or not there): what the window and the gate tell as such.
pub fn needs_the_vault(failure: &RecordError) -> bool {
    matches!(failure, RecordError::Locked | RecordError::NoVault)
}

/// The vault as the record uses it. [`Vault`] is the one of a run; tests
/// have their own.
pub trait RecordVault: Send + Sync {
    /// Whether a vault is set up, open or locked. Only looks; never a use
    /// of the vault.
    fn is_set_up(&self) -> bool;
    /// The private key of the record, `None` if the vault has none yet.
    /// Never counts as a use of the vault: a client that reads the record
    /// now and then must not keep it from locking itself.
    fn record_key(&self) -> Result<Option<Secret>, SecretError>;
    /// Hands `change` the private key of the record as the vault has it now
    /// and keeps what it makes of it, in one turn: no other window writes in
    /// between. `Ok(false)` if it made nothing. `change` takes no turn
    /// itself ([`crate::turns`]).
    fn change_record_key(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError>;
    /// Keeps `key` as the private key of the record in the place of one
    /// that was lost, for the user's act that makes it anew
    /// ([`RecordStore::make_key_anew`]). `Ok(false)` if there is a key that
    /// reads, and then nothing is written: another window may have made one
    /// a moment before. Unlike for [`RecordVault::change_record_key`], a key
    /// the vault lists and that is gone or does not open is no error here
    /// but what is replaced.
    fn replace_lost_record_key(&self, key: &Secret) -> Result<bool, SecretError> {
        self.change_record_key(&mut |before| {
            (!before.is_some_and(is_a_record_key)).then(|| Secret::new(key.expose().to_vec()))
        })
    }
    /// The private keys the record had before the vault got a new key (a
    /// new key of the vault retires the key of the record, so that a new
    /// one is made: `crate::secrets::OWN`), the newest last; for reading
    /// what was sealed to them, and as the vault's word that the key of the
    /// record is to be made anew. None for a vault that never retired one.
    /// Each with the number the vault retired it under, the oldest first.
    /// Never counts as a use of the vault. Nothing ever removes one by
    /// itself: neither the vault nor the record (review of 25 December
    /// 2026, VH2-H1).
    fn retired_record_keys(&self) -> Result<Vec<(u64, Secret)>, SecretError> {
        Ok(Vec::new())
    }
    /// The marks of isolation the vault keeps ([`ISOLATION_MARKS`]),
    /// `None` if it keeps none yet. Never counts as a use of the vault.
    fn isolation_marks(&self) -> Result<Option<Secret>, SecretError>;
    /// The same as [`RecordVault::change_record_key`] for the marks.
    fn change_isolation_marks(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError>;
}

/// Makes the next value of a secret of the vault from the one there; `None`
/// to leave it.
pub type ChangeSecret<'a> = dyn FnMut(Option<&Secret>) -> Option<Secret> + 'a;

/// The name of the marks of isolation in the vault: one of Mimir's own
/// secrets (`crate::secrets::OWN_SECRETS`), so that one deleted is
/// damaged, never "none yet".
pub const ISOLATION_MARKS: &str = "record/isolation";
/// The most panes the marks keep one by one. Beyond, the pane whose last
/// mark is oldest and lifted goes, and its mark becomes the floor for all
/// ([`Marks::bound`]): kept from clients longer, never shorter.
pub const MAX_MARKED_PANES: usize = 512;
/// The version of the marks as they are written. Another is not read.
const MARKS_VERSION: u32 = 1;

/// What the vault keeps of the isolation of the panes: for each, the
/// fold of every mark ever written for it, as [`RecordStore::sealed_through`]
/// folds the files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Marks {
    version: u32,
    /// Up to when the record of every pane is kept from clients: the
    /// marks of panes that had to go ([`MAX_MARKED_PANES`]).
    floor: u64,
    panes: BTreeMap<u64, Mark>,
}

/// The fold of the marks of one pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    /// The latest time its isolation was lifted: what came before is kept
    /// from clients.
    through: u64,
    /// When the latest mark was written, and whether it isolated.
    last: u64,
    isolated: bool,
}

/// The marks that say: the record of every pane up to `now_ms` is kept
/// from clients, and nothing else. What takes the place of marks that are
/// gone when the vault gets a new key (`crate::secrets::WhenGone`): what
/// they said is lost, and "no marks" would read as "never isolated".
pub(crate) fn marks_closed_through(now_ms: u64) -> Vec<u8> {
    let mut marks = Marks::new();
    marks.floor = now_ms;
    serde_json::to_vec(&marks).unwrap_or_default()
}

impl Marks {
    fn new() -> Self {
        Self {
            version: MARKS_VERSION,
            ..Self::default()
        }
    }

    /// The marks as the vault keeps them; `None` for what is no marks of
    /// this version.
    fn read(bytes: &[u8]) -> Option<Self> {
        let marks: Self = serde_json::from_slice(bytes).ok()?;
        (marks.version == MARKS_VERSION).then_some(marks)
    }

    /// Adds one mark: the pane was isolated (or lifted) at `time`.
    fn note(&mut self, pane: u64, isolated: bool, time: u64) {
        let mark = self.panes.entry(pane).or_insert(Mark {
            through: 0,
            last: time,
            isolated,
        });
        if !isolated {
            mark.through = mark.through.max(time);
        }
        // On a tie the isolation wins: the reading that keeps more back.
        if time > mark.last || (time == mark.last && isolated) {
            mark.last = time;
            mark.isolated = isolated;
        }
    }

    /// What these marks say of a pane, added to what the files say: the
    /// later of the two last marks (the isolation on a tie), and the later
    /// of the two times up to which its record is kept back.
    fn apply(&self, pane: u64, last: &mut Option<(u64, bool)>, through: &mut u64) {
        *through = (*through).max(self.floor);
        let Some(mark) = self.panes.get(&pane) else {
            return;
        };
        *through = (*through).max(mark.through);
        let later = match *last {
            None => true,
            Some((at, isolated)) => {
                mark.last > at || (mark.last == at && mark.isolated && !isolated)
            }
        };
        if later {
            *last = Some((mark.last, mark.isolated));
        }
    }

    /// At most [`MAX_MARKED_PANES`] panes: the lifted pane whose last mark
    /// is oldest goes first, and the floor takes its time. A pane isolated
    /// now never goes.
    fn bound(&mut self) {
        while self.panes.len() > MAX_MARKED_PANES {
            let oldest = self
                .panes
                .iter()
                .filter(|(_, mark)| !mark.isolated)
                .min_by_key(|(pane, mark)| (mark.last, **pane))
                .map(|(pane, _)| *pane);
            let Some(pane) = oldest else {
                break;
            };
            if let Some(gone) = self.panes.remove(&pane) {
                self.floor = self.floor.max(gone.through).max(gone.last);
            }
        }
    }
}

fn isolation_marks_id() -> Result<SecretId, SecretError> {
    SecretId::new(ISOLATION_MARKS).ok_or(SecretError::Damaged)
}

/// The name of the key of the record in the vault.
fn record_key_id() -> Result<SecretId, SecretError> {
    SecretId::new(RECORD_KEY).ok_or(SecretError::Damaged)
}

/// Whether this is a private key of the record: not what a new key of the
/// vault leaves in the place of one that was gone (`crate::secrets::GONE`).
fn is_a_record_key(kept: &Secret) -> bool {
    PrivateKey::from_bytes(kept.expose()).is_some()
}

impl RecordVault for Vault {
    fn is_set_up(&self) -> bool {
        self.state() != VaultState::NotSetUp
    }

    fn record_key(&self) -> Result<Option<Secret>, SecretError> {
        self.get_quietly(&record_key_id()?)
    }

    fn change_record_key(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError> {
        // Never a use of the vault: the key is made when the record is
        // first written, which an agent sets off.
        self.change_quietly(&record_key_id()?, change)
    }

    fn replace_lost_record_key(&self, key: &Secret) -> Result<bool, SecretError> {
        self.replace_lost_quietly(&record_key_id()?, key, is_a_record_key)
    }

    fn retired_record_keys(&self) -> Result<Vec<(u64, Secret)>, SecretError> {
        // Named by the sealed index of the vault, never by the names of
        // files (finding VH-M4 of the review of 25 December 2026).
        self.retired_under(crate::secrets::RECORD_KEY_RETIRED)
    }

    fn isolation_marks(&self) -> Result<Option<Secret>, SecretError> {
        self.get_quietly(&isolation_marks_id()?)
    }

    fn change_isolation_marks(&self, change: &mut ChangeSecret<'_>) -> Result<bool, SecretError> {
        // Never a use of the vault: a pane isolated or lifted (which a
        // client can set off) writes them (finding M8 of the third review).
        self.change_quietly(&isolation_marks_id()?, change)
    }
}

/// What a read gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordRead {
    /// The newest last.
    pub entries: Vec<RecordEntry>,
    /// False if older entries were left out.
    pub complete: bool,
    /// Lines that are no entries: changed, cut, moved, or sealed to
    /// another key.
    pub damaged: u32,
    /// Lines of another kind, passed over.
    pub other: u32,
    /// Sealed files whose first line does not open: of nobody that can be
    /// told (changed, or sealed to a key that is not the vault's).
    pub unopened: u32,
}

/// What the check of the public key beside the record found when the vault
/// was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCheck {
    /// It is the one of the key in the vault.
    Fine,
    /// The vault got a new key and retired the key of the record
    /// (`crate::secrets::OWN`): a new one was made, and its public half put
    /// beside the record. What was sealed to the earlier ones still opens,
    /// with the retired keys the vault keeps.
    Renewed,
    /// The vault had no key for the record yet: one was made, and its
    /// public half put beside the record.
    Made,
    /// The public key there was another one than the vault's (changed by
    /// somebody, or damaged). Nothing of this run was sealed to it: lines
    /// wait for the vault to vouch for a key. Files sealed to it by an
    /// earlier version of Mimir do not open, and whoever put it there may
    /// read them. It was set right.
    Swapped,
    /// A public key is there (beside the record, or vouched for earlier in
    /// this run), and the vault has no key for the record. Nothing is made:
    /// a new key would orphan everything sealed so far, and "the vault has
    /// none" is also what a vault says whose head was put aside or that is
    /// not the vault of this record (finding V-H1 of the audit of the vault,
    /// 25 December 2026). Lines wait in memory and nothing is read until
    /// the vault of the record is back, or the user ends the vault in the
    /// window ([`RecordStore::vault_ended`]).
    Orphaned,
}

/// How the seal of the record stands, for the page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SealState {
    /// There is a vault (open or locked): what comes is sealed, or waits
    /// for a key. Without one the record is plain.
    pub vault: bool,
    /// There is a public key to seal to now.
    pub sealing: bool,
    /// What the check at the last opening of the vault in this run found.
    pub check: Option<KeyCheck>,
    /// Entries waiting in memory for a key.
    pub waiting: u32,
    /// Entries that did not fit into memory while waiting.
    pub lost: u64,
    /// The plain files of entries there are: how many, how many bytes,
    /// and the times of the oldest and the newest change (milliseconds
    /// since the Unix epoch).
    pub plain_files: u32,
    pub plain_bytes: u64,
    pub plain_oldest: Option<u64>,
    pub plain_newest: Option<u64>,
}

/// A stream of lines that has sealed files of its own: the entries of one
/// pane, or the seals of isolated panes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Stream {
    Pane { profile: Option<String>, pane: u64 },
    Isolation,
}

impl Stream {
    /// The first line of a file of this stream, before it is sealed.
    fn header(&self) -> Value {
        match self {
            Stream::Pane { profile, pane } => {
                json!({"v": RECORD_VERSION, "kind": FILE_KIND, "pane": pane, "profile": profile})
            }
            Stream::Isolation => json!({"v": RECORD_VERSION, "kind": SEALS_KIND}),
        }
    }

    fn directory(&self) -> &'static str {
        match self {
            Stream::Pane { .. } => SEALED,
            Stream::Isolation => ISOLATION,
        }
    }
}

/// The stream the first line of a file names, opened. Blanks after it (the
/// padding) are no part of it.
fn header_from(bytes: &[u8]) -> Option<Stream> {
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(bytes) else {
        return None;
    };
    if fields.remove("v")?.as_u64()? != RECORD_VERSION {
        return None;
    }
    let kind = match fields.remove("kind")? {
        Value::String(kind) => kind,
        _ => return None,
    };
    let stream = match kind.as_str() {
        FILE_KIND => {
            let pane = fields.remove("pane")?.as_u64()?;
            let profile = match fields.remove("profile")? {
                Value::Null => None,
                Value::String(profile) if is_profile_id(&profile) => Some(profile),
                _ => return None,
            };
            Stream::Pane { profile, pane }
        }
        SEALS_KIND => Stream::Isolation,
        _ => return None,
    };
    fields.is_empty().then_some(stream)
}

/// A seal of a pane, opened: the pane, whether it was isolated (or the
/// isolation lifted), and when.
fn seal_from(bytes: &[u8]) -> Option<(u64, bool, u64)> {
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(bytes) else {
        return None;
    };
    if fields.remove("v")?.as_u64()? != RECORD_VERSION || fields.remove("kind")? != SEAL_KIND {
        return None;
    }
    let pane = fields.remove("pane")?.as_u64()?;
    let isolated = fields.remove("isolated")?.as_bool()?;
    let time = fields.remove("time")?.as_u64()?;
    fields.is_empty().then_some((pane, isolated, time))
}

/// The line of a seal, before it is sealed.
fn seal_value(pane: u64, isolated: bool, time: u64) -> Value {
    json!({
        "v": RECORD_VERSION,
        "kind": SEAL_KIND,
        "pane": pane,
        "isolated": isolated,
        "time": time,
    })
}

/// What a read or a deletion is for.
enum Want {
    Pane(u64),
    Host(Option<String>),
}

impl Want {
    fn of(scope: &RecordScope) -> Result<Self, RecordError> {
        match scope {
            RecordScope::Pane { pane } => Ok(Want::Pane(pane.0)),
            RecordScope::Host { profile } => {
                if profile.as_deref().is_some_and(|id| !is_profile_id(id)) {
                    return Err(RecordError::Invalid("the profile is no id"));
                }
                Ok(Want::Host(profile.clone()))
            }
            RecordScope::All {} => Err(RecordError::Invalid("read one pane or one host")),
        }
    }

    fn takes_stream(&self, stream: &Stream) -> bool {
        match (self, stream) {
            (Want::Pane(want), Stream::Pane { pane, .. }) => want == pane,
            (Want::Host(want), Stream::Pane { profile, .. }) => want == profile,
            _ => false,
        }
    }

    /// An entry is judged by what it says itself, not only by the file it
    /// stands in.
    fn takes(&self, entry: &RecordEntry) -> bool {
        match self {
            Want::Pane(want) => entry.pane == *want,
            Want::Host(want) => entry.profile == *want,
        }
    }
}

/// The sealed file a stream writes to in this run.
struct Writing {
    path: PathBuf,
    /// The id of the file: its name, and what every line is bound to.
    file: [u8; FILE_ID_LENGTH],
    /// The number of the next line (the first, 0, says whose it is).
    next: u64,
    /// When its first line was written, by the clock of the entries.
    started: u64,
    bytes: u64,
    /// The files of this stream that came before in this run, the oldest
    /// first.
    earlier: VecDeque<PathBuf>,
}

/// A line that waits in memory for a key: its stream, its plain text
/// (wiped when it goes) and when it came.
struct Waiting {
    stream: Stream,
    plain: Zeroizing<Vec<u8>>,
    time: u64,
}

/// What the store holds in memory, behind one lock: writing, rotating,
/// tidying, reading and deleting go one after the other.
#[derive(Default)]
struct Turn {
    tidied: Option<u64>,
    /// What every line is sealed to; `None` until there is a key.
    public: Option<PublicKey>,
    check: Option<KeyCheck>,
    writing: HashMap<Stream, Writing>,
    /// The sealed files of this run that are there, or were when this run
    /// last had to do with them.
    last_written: HashMap<PathBuf, room::Written>,
    /// The names of the files this run removed: what the vault remembers of
    /// them says nothing any more ([`crate::log_ends`]).
    removed: HashSet<String>,
    waiting: VecDeque<Waiting>,
    waiting_bytes: usize,
    /// Entries there was no room for in memory, and when the first came.
    lost: u64,
    lost_since: Option<u64>,
    /// What says on the disk that entries wait, if this store keeps that, and
    /// what earlier runs left there ([`waiting_note`]).
    waiting_note: Option<waiting_note::Note>,
    left: waiting_note::Left,
    /// A swapped or orphaned key found and not yet written into the audit
    /// log ([`RecordStore::take_key_finding`]).
    finding: Option<KeyCheck>,
    /// The marks of isolation of this run not yet kept in the vault
    /// (pane, isolated, time): they count beside it until they are.
    marks_waiting: Vec<(u64, bool, u64)>,
    /// What each pane added in its hour, and what the limits did.
    budget: budget::Budget,
    /// The same for Mimir's own entries (verdicts), apart from the lines
    /// of the host.
    own_budget: budget::Refilling,
    notes: budget::Notes,
    /// What the limits did in earlier runs, of all panes together, and
    /// whether this store keeps such notes beside the record
    /// ([`kept_notes`]).
    earlier: budget::PaneNote,
    keeps_notes: bool,
    /// What stood in the notes beside the record when they were last read or
    /// written, and how much of this run's own was in them
    /// ([`RecordStore::keep_notes`]).
    notes_there: budget::PaneNote,
    notes_told: budget::PaneNote,
    /// As `gave_up`, for the lock on the notes.
    notes_gave_up: Option<std::time::Instant>,
    /// When the notes last could not be written, until they are.
    notes_failed: Option<std::time::Instant>,
    /// What was written and is not on the disk for certain yet, by its path
    /// ([`Turn::sync_written`]).
    unsynced: HashMap<PathBuf, File>,
    /// When another program last kept the lock on the record for a whole
    /// patience ([`crate::line_file::alone`]).
    gave_up: Option<std::time::Instant>,
}

impl Turn {
    /// A sealed file is gone at this run's hands.
    fn is_removed(&mut self, path: &Path) {
        self.last_written.remove(path);
        if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
            self.removed.insert(name.to_owned());
        }
    }

    /// Brings what was written to the disk. Whoever is told that an entry is
    /// recorded, or removes what it was carried from, waits for this.
    fn sync_written(&mut self) -> Result<(), RecordError> {
        let mut failed = None;
        for (path, file) in self.unsynced.drain() {
            if let Err(source) = file.sync_data() {
                failed.get_or_insert(RecordError::Io { path, source });
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Keeps a line in memory until there is a key. An entry that does
    /// not fit into [`MAX_WAITING_BYTES`] does not get in and is counted
    /// (`false`): what waits never makes room for what comes, so that a
    /// flood pushes nothing out (finding M5). A seal always gets in, so
    /// that an isolation is never lost.
    fn wait(&mut self, line: Waiting) -> bool {
        let fits = self.waiting_bytes.saturating_add(line.plain.len()) <= MAX_WAITING_BYTES;
        if !fits && line.stream != Stream::Isolation {
            self.lost = self.lost.saturating_add(1);
            self.lost_since.get_or_insert(line.time);
            return false;
        }
        self.waiting_bytes += line.plain.len();
        self.waiting.push_back(line);
        true
    }

    /// Lets go of the waiting lines `drop` takes.
    fn drop_waiting(&mut self, drop: impl Fn(&Stream) -> bool) {
        let waiting = std::mem::take(&mut self.waiting);
        self.waiting_bytes = 0;
        for line in waiting {
            if !drop(&line.stream) {
                self.waiting_bytes += line.plain.len();
                self.waiting.push_back(line);
            }
        }
    }
}

/// What is at the place of the public key.
enum OnDisk {
    Missing,
    Key(PublicKey),
    Other,
}

fn read_public(directory: &Path) -> OnDisk {
    let path = directory.join(PUBLIC_FILE);
    match regular_file(&path) {
        Ok(None) => OnDisk::Missing,
        Ok(Some(seen)) if seen.len() <= 256 => std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| PublicKey::from_text(&text))
            .map_or(OnDisk::Other, OnDisk::Key),
        _ => OnDisk::Other,
    }
}

/// The record on disk. See the description of this module.
pub struct RecordStore {
    directory: PathBuf,
    limits: RecordLimits,
    /// The vault of the run; `None` for a run without one.
    vault: Option<Arc<dyn RecordVault>>,
    /// Whether a vault was seen in this run: then the record is never
    /// plain, whatever the vault says now.
    seen: VaultSeen,
    /// Where what a size pushes out is said before it goes
    /// ([`RecordStore::with_drop_log`]).
    drop_log: Option<Arc<dyn DropLog>>,
    turn: Mutex<Turn>,
}

impl std::fmt::Debug for RecordStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RecordStore")
            .field("directory", &self.directory)
            .field("limits", &self.limits)
            .field("vault", &self.vault.is_some())
            .finish_non_exhaustive()
    }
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
    /// Opens the store at `directory` with the limits of this module, for a
    /// run without a vault (the record is plain), and makes it (0700) if it
    /// is not there.
    pub fn open(directory: &Path) -> Result<Self, RecordError> {
        Self::with_vault(directory, RecordLimits::default(), None)
    }

    /// The same with other limits.
    pub fn with_limits(directory: &Path, limits: RecordLimits) -> Result<Self, RecordError> {
        Self::with_vault(directory, limits, None)
    }

    /// The store of a run with the vault `vault`, with a latch of its own
    /// ([`RecordStore::with_vault_seen`]).
    pub fn with_vault(
        directory: &Path,
        limits: RecordLimits,
        vault: Option<Arc<dyn RecordVault>>,
    ) -> Result<Self, RecordError> {
        Self::with_vault_seen(directory, limits, vault, VaultSeen::new())
    }

    /// The store of a run with the vault `vault`: sealed whenever a vault
    /// is set up or was seen in the run (`seen`, the one latch of the run,
    /// shared with the seals). With a vault, `record.pub` or a sealed file
    /// of entries already there counts as a vault seen. Nothing is sealed
    /// to `record.pub` until the vault was opened in this run and vouched
    /// for it: lines wait in memory until then.
    pub fn with_vault_seen(
        directory: &Path,
        limits: RecordLimits,
        vault: Option<Arc<dyn RecordVault>>,
        seen: VaultSeen,
    ) -> Result<Self, RecordError> {
        if !directory.is_absolute() {
            return Err(RecordError::NotAbsolute);
        }
        private_directory(directory, true)?;
        if let Some(vault) = vault.as_deref() {
            // What only a vault leaves behind: whoever hid the vault
            // before this start does not make the record plain by it. The
            // marker of a vault beside the record is the second witness
            // (finding H5, `crate::vault_marker`): it stays when the key
            // and the sealed files are gone too.
            let left_behind = !matches!(read_public(directory), OnDisk::Missing)
                || sealed_there(&directory.join(SEALED)).unwrap_or(true)
                || crate::vault_marker::present_in(directory);
            if left_behind || vault.is_set_up() {
                seen.saw();
            }
        }
        Ok(Self {
            directory: directory.to_owned(),
            // Never below a day: what the age limit takes is then never an
            // entry of the last day, and needs no word in the log.
            limits: RecordLimits {
                age_ms: limits.age_ms.max(budget::DAY_MS),
                ..limits
            },
            vault,
            seen,
            drop_log: None,
            // No key until the vault vouches for one (finding H4).
            turn: Mutex::new(Turn::default()),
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

    /// The directory of the record, open for the lock on it.
    fn handle(&self) -> Result<File, RecordError> {
        File::open(&self.directory).map_err(|source| self.at_directory(source))
    }

    fn at_directory(&self, source: io::Error) -> RecordError {
        RecordError::Io {
            path: self.directory.clone(),
            source,
        }
    }

    /// The lock on the record over all programs, for whoever adds to a plain
    /// file or moves, rewrites or removes files: another window writes to the
    /// same ones. The files of a sealed record are of one run each, and what
    /// is only added to them needs no lock.
    fn alone<'a>(&self, handle: &'a File, turn: &mut Turn) -> Result<Held<'a>, RecordError> {
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        line_file::alone(handle, deadline, &mut turn.gave_up)
            .map_err(|source| self.at_directory(source))
    }

    /// The first of the turns ([`crate::turns`]): the vault may be asked
    /// with it, and it is never taken while the vault is.
    fn turn(&self) -> MutexGuard<'_, Turn> {
        crate::turns::taking("the turn of the record");
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The vault, if one is set up or was seen in this run: then the
    /// record is sealed. Asked through the latch, never on what the vault
    /// says now alone.
    fn sealed_vault(&self) -> Option<&dyn RecordVault> {
        self.vault
            .as_deref()
            .filter(|vault| self.seen.counts_set_up(vault.is_set_up()))
    }

    /// Whether what comes now is sealed (or waits for a key): there is a
    /// vault, or there was one in this run.
    pub fn is_sealed(&self) -> bool {
        self.sealed_vault().is_some()
    }

    /// How the seal stands now.
    pub fn seal_state(&self) -> SealState {
        let plain: Vec<std::fs::Metadata> = self
            .plain_entry_files()
            .iter()
            .filter_map(|path| regular_file(path).ok().flatten())
            .collect();
        let times = || plain.iter().map(modified_ms);
        let vault = self.is_sealed();
        let turn = self.turn();
        SealState {
            vault,
            sealing: vault && turn.public.is_some(),
            check: turn.check,
            waiting: u32::try_from(turn.waiting.len()).unwrap_or(u32::MAX),
            lost: turn.lost,
            plain_files: u32::try_from(plain.len()).unwrap_or(u32::MAX),
            plain_bytes: plain.iter().map(std::fs::Metadata::len).sum(),
            plain_oldest: times().min(),
            plain_newest: times().max(),
        }
    }

    /// Writes one entry into the record of its pane: sealed (or waiting for
    /// a key) while there is a vault, plain without one. An entry beyond
    /// the budget of the hour of its pane, and one there is no room for,
    /// is counted and not written ([`RecordStore::limited`]); that is no
    /// error. One that could not be written is an error and is counted as
    /// well, apart from those: nobody has to be told for the page to say it.
    /// Private keys were taken out of its texts by whoever made it ([`AgentRecord::entry`],
    /// [`check_entry`]); they are taken out once more here.
    pub fn append(&self, entry: &RecordEntry, now_ms: u64) -> Result<(), RecordError> {
        let done = self.append_or_fail(entry, now_ms);
        if done.is_err() {
            let mut turn = self.turn();
            let first = turn.notes.unwritten(entry.pane, now_ms);
            self.keep_notes_soon(&mut turn, first);
        }
        done
    }

    fn append_or_fail(&self, entry: &RecordEntry, now_ms: u64) -> Result<(), RecordError> {
        let mut entry = entry.clone();
        redact(&mut entry);
        if entry
            .profile
            .as_deref()
            .is_some_and(|id| !is_profile_id(id))
        {
            return Err(RecordError::Invalid("the profile is no id"));
        }
        let mut turn = self.turn();
        // An entry of Mimir's own making, which no line of a host can be:
        // a host's line with a verdict is refused where it is read.
        // And so is one that says how many came too fast.
        let own = (entry.event == CHECK_EVENT && entry.verdict.is_some())
            || entry.event == TOO_MANY_EVENT;
        // Within the budget of the hour of its pane, by the bytes it takes
        // on disk: beyond it the line is counted and not stored.
        if self.is_sealed() {
            let plain = plain_line(&entry_value(&entry)?)?;
            let length = record_seal::sealed_length(plain.len()) as u64 + 1;
            let stream = Stream::Pane {
                profile: entry.profile.clone(),
                pane: entry.pane,
            };
            if self.charged(&mut turn, entry.pane, length, now_ms, own) {
                self.put(&mut turn, stream, plain, now_ms)?;
            }
        } else {
            let line = encode(&entry)?;
            if self.charged(&mut turn, entry.pane, line.len() as u64, now_ms, own) {
                let handle = self.handle()?;
                let _alone = self.alone(&handle, &mut turn)?;
                plain::append(self, &mut turn, &entry, &line, now_ms)?;
            }
        }
        turn.sync_written()?;
        let due = turn
            .tidied
            .is_none_or(|last| now_ms.saturating_sub(last) >= TIDY_EVERY_MS);
        if due {
            turn.tidied = Some(now_ms);
            self.tidy_alone(&mut turn, now_ms);
        }
        Ok(())
    }

    /// Notes that the window isolated a pane (`isolated`) or lifted its
    /// isolation at `now_ms`. While it is isolated, and for everything up
    /// to the moment it was lifted, no client gets the record of the pane.
    /// Sealed like an entry while there is a vault, and never dropped
    /// while it waits for a key; plain without one.
    pub fn seal(&self, pane: u64, isolated: bool, now_ms: u64) -> Result<(), RecordError> {
        let mut turn = self.turn();
        if self.is_sealed() {
            let plain = plain_line(&seal_value(pane, isolated, now_ms))?;
            turn.marks_waiting.push((pane, isolated, now_ms));
            let put = self.put(&mut turn, Stream::Isolation, plain, now_ms);
            // Into the vault at once where the vault vouched for the key in
            // this run and is open; else at the next opening.
            if turn.public.is_some() {
                self.keep_marks(&mut turn, None);
            }
            put?;
            turn.sync_written()
        } else {
            self.seal_plainly(pane, isolated, now_ms)
        }
    }

    /// `false` if the line was counted and not kept: no room in memory
    /// while it waits, or no room on disk that could be made.
    fn put(
        &self,
        turn: &mut Turn,
        stream: Stream,
        plain: Zeroizing<Vec<u8>>,
        now_ms: u64,
    ) -> Result<bool, RecordError> {
        let public = turn.public;
        match public {
            Some(public) => self.write_sealed(turn, &public, stream, &plain, now_ms, true),
            None => {
                let waits = turn.wait(Waiting {
                    stream,
                    plain,
                    time: now_ms,
                });
                // On the disk as a number, so that a run that ends before the
                // vault is opened does not lose it without a word.
                self.note_waiting(turn, true);
                Ok(waits)
            }
        }
    }

    /// Seals a line and adds it to the file of its stream, beginning a new
    /// file where there is none in this run, it is gone, full or a day old.
    /// With `prune`, the older files of this run of a pane make room first
    /// ([`RecordStore::make_room`]); `false` if they could not, and then
    /// nothing is written.
    fn write_sealed(
        &self,
        turn: &mut Turn,
        public: &PublicKey,
        stream: Stream,
        plain: &[u8],
        now_ms: u64,
        prune: bool,
    ) -> Result<bool, RecordError> {
        crate::writing::file(|| {
            self.write_sealed_uncounted(turn, public, stream, plain, now_ms, prune)
        })
    }

    fn write_sealed_uncounted(
        &self,
        turn: &mut Turn,
        public: &PublicKey,
        stream: Stream,
        plain: &[u8],
        now_ms: u64,
        prune: bool,
    ) -> Result<bool, RecordError> {
        let length = record_seal::sealed_length(plain.len()) as u64 + 1;
        let directory = self.directory.join(stream.directory());
        private_directory(&directory, true)?;
        let goes_on = match turn.writing.get(&stream) {
            Some(writing) => {
                regular_file(&writing.path)?.is_some()
                    && writing.bytes.saturating_add(length) <= self.limits.file_bytes
                    && now_ms.saturating_sub(writing.started) < FILE_SPAN_MS
                    && now_ms >= writing.started
            }
            None => false,
        };
        if !goes_on {
            if prune && !self.make_room(turn, &stream, now_ms) {
                return Ok(false);
            }
            let file = record_seal::new_file_id().map_err(RecordError::Seal)?;
            let path = directory.join(format!("{}{SEALED_ENDING}", record_seal::file_stem(&file)));
            let header = plain_line(&stream.header())?;
            let mut first = record_seal::seal(public, &LinePlace { file, number: 0 }, &header)
                .map_err(RecordError::Seal)?
                .into_bytes();
            first.push(b'\n');
            let handle = create_private(&path)?;
            add_line(&handle, &path, &first)?;
            line_file::sync_directory(&directory);
            let mut earlier = VecDeque::new();
            if let Some(before) = turn.writing.remove(&stream) {
                earlier = before.earlier;
                if regular_file(&before.path).ok().flatten().is_some() {
                    earlier.push_back(before.path);
                }
            }
            turn.writing.insert(
                stream.clone(),
                Writing {
                    path,
                    file,
                    next: 1,
                    started: now_ms,
                    bytes: first.len() as u64,
                    earlier,
                },
            );
        }
        let Some(writing) = turn.writing.get_mut(&stream) else {
            return Err(RecordError::Invalid("no file to write to"));
        };
        let place = LinePlace {
            file: writing.file,
            number: writing.next,
        };
        let mut line = record_seal::seal(public, &place, plain)
            .map_err(RecordError::Seal)?
            .into_bytes();
        line.push(b'\n');
        let path = writing.path.clone();
        let added =
            open_append(&path).and_then(|handle| add_line(&handle, &path, &line).map(|()| handle));
        let handle = match added {
            Ok(handle) => handle,
            Err(error) => {
                // A part of the line may be there. A sealed line is bound to
                // its place in the file, so nothing readable can follow: what
                // comes next goes into a file of its own.
                writing.bytes = u64::MAX;
                return Err(error);
            }
        };
        writing.next += 1;
        let lines = writing.next;
        writing.bytes += line.len() as u64;
        turn.unsynced.insert(path.clone(), handle);
        let written = turn.last_written.entry(path).or_default();
        written.wrote(now_ms, lines);
        Ok(true)
    }

    /// The private key of the record from the vault, with the public key
    /// beside the record checked against it, and what waited in memory
    /// sealed. A vault without a key for the record gets one, unless a
    /// public key says that there was one ([`KeyCheck::Orphaned`]).
    fn key(&self, turn: &mut Turn) -> Result<ReadKeys<'_>, RecordError> {
        let vault = self.sealed_vault().ok_or(RecordError::NoVault)?;
        let Some((private, check)) = self.key_of(turn, vault)? else {
            // Told to the log once, and said for the run.
            if turn.check != Some(KeyCheck::Orphaned) {
                turn.finding = Some(KeyCheck::Orphaned);
            }
            turn.check = Some(KeyCheck::Orphaned);
            return Err(RecordError::Vault(SecretError::Damaged));
        };
        let public = private.public();
        if turn.public != Some(public) {
            // The files begun under another key say whose they are only
            // to that key: what comes goes into new ones.
            turn.writing.clear();
        }
        turn.public = Some(public);
        if matches!(check, KeyCheck::Swapped | KeyCheck::Orphaned) {
            turn.finding = Some(check);
        }
        // What went wrong in this run stays said for the run.
        turn.check = Some(match (turn.check, check) {
            (Some(earlier @ (KeyCheck::Swapped | KeyCheck::Orphaned)), KeyCheck::Fine) => earlier,
            _ => check,
        });
        while let Some(line) = turn.waiting.pop_front() {
            turn.waiting_bytes = turn.waiting_bytes.saturating_sub(line.plain.len());
            let written = self.write_sealed(
                turn,
                &public,
                line.stream.clone(),
                &line.plain,
                line.time,
                true,
            );
            if let Err(error) = written {
                turn.waiting_bytes += line.plain.len();
                turn.waiting.push_front(line);
                return Err(error);
            }
        }
        self.keep_marks(turn, Some(&private));
        turn.sync_written()?;
        // Only now, with all of it on the disk.
        self.note_waiting(turn, false);
        Ok(private)
    }

    /// Keeps the marks of isolation of this run in the vault, beside those
    /// it keeps; where it keeps none yet, first what the files of
    /// isolation say (which needs `private`). Marks that do not read are
    /// never written over, and nothing is lost by a write that fails: the
    /// marks wait in memory and count there.
    fn keep_marks(&self, turn: &mut Turn, private: Option<&ReadKeys<'_>>) {
        let Some(vault) = self.sealed_vault() else {
            return;
        };
        // Read before the turn of the vault: these are files.
        let of_files = match vault.isolation_marks() {
            Ok(Some(_)) if turn.marks_waiting.is_empty() => return,
            Ok(Some(_)) => None,
            Ok(None) => match private.and_then(|private| self.marks_of_files(private)) {
                Some(marks) => Some(marks),
                None => return,
            },
            Err(_) => return,
        };
        let waiting = &turn.marks_waiting;
        // Added to what the vault has in the turn of the write: the marks of
        // another window stay.
        let kept = vault.change_isolation_marks(&mut |before| {
            let mut marks = match before {
                Some(before) => Marks::read(before.expose())?,
                None => of_files.clone()?,
            };
            for (pane, isolated, time) in waiting {
                marks.note(*pane, *isolated, *time);
            }
            marks.bound();
            serde_json::to_vec(&marks).ok().map(Secret::new)
        });
        if kept == Ok(true) {
            turn.marks_waiting.clear();
        }
    }

    /// What the files of isolation say of every pane, for the vault that
    /// keeps no marks yet; `None` if one of them does not read.
    fn marks_of_files(&self, private: &ReadKeys<'_>) -> Option<Marks> {
        let mut marks = Marks::new();
        for path in sealed_files(&self.directory.join(ISOLATION)) {
            if header_of(private, &path) != Some(Stream::Isolation) {
                return None;
            }
            let (lines, damaged) = lines_of(private, &path);
            if damaged > 0 {
                return None;
            }
            for plain in lines {
                let (pane, isolated, time) = seal_from(&plain)?;
                marks.note(pane, isolated, time);
            }
        }
        Some(marks)
    }

    /// `Ok(None)` where the vault has no key and something says that it
    /// had one: nothing is made then, and nothing written.
    fn key_of<'a>(
        &self,
        turn: &Turn,
        vault: &'a dyn RecordVault,
    ) -> Result<Option<(ReadKeys<'a>, KeyCheck)>, RecordError> {
        match vault.record_key().map_err(vault_error)? {
            Some(secret) => self.key_kept(turn, vault, &secret).map(Some),
            None => self.key_made(turn, vault),
        }
    }

    /// The key of the record as the vault keeps it, checked against the
    /// public key beside the record and the one this run sealed to; the one
    /// beside the record is put right.
    fn key_kept<'a>(
        &self,
        turn: &Turn,
        vault: &'a dyn RecordVault,
        secret: &Secret,
    ) -> Result<(ReadKeys<'a>, KeyCheck), RecordError> {
        let on_disk = read_public(&self.directory);
        let path = self.directory.join(PUBLIC_FILE);
        let private = PrivateKey::from_bytes(secret.expose())
            .ok_or(RecordError::Vault(SecretError::Damaged))?;
        let public = private.public();
        // A renewal that broke off between the new key in the vault and its
        // public half beside the record leaves the public key of the newest
        // retired key there: that is no swap. In memory any key the vault
        // retired is none either: this run was locked while another window
        // gave the vault a new key, once or more often. Asked of the vault
        // only where something does not fit.
        let differs = |key: PublicKey| key != public;
        let something_differs =
            matches!(on_disk, OnDisk::Key(key) if differs(key)) || turn.public.is_some_and(differs);
        let retired: Vec<PublicKey> = if something_differs {
            retired_keys(vault)
                .unwrap_or_default()
                .iter()
                .map(|old| old.key.public())
                .collect()
        } else {
            Vec::new()
        };
        let on_disk_fits = match on_disk {
            OnDisk::Key(key) => key == public || retired.last() == Some(&key),
            OnDisk::Missing => true,
            OnDisk::Other => false,
        };
        let in_memory_fits = turn
            .public
            .is_none_or(|key| key == public || retired.contains(&key));
        if !matches!(on_disk, OnDisk::Key(key) if key == public) {
            write_whole(&path, format!("{}\n", public.to_text()).as_bytes())?;
        }
        let check = if on_disk_fits && in_memory_fits {
            KeyCheck::Fine
        } else {
            KeyCheck::Swapped
        };
        Ok((ReadKeys::of(private, vault), check))
    }

    /// The vault has no key for the record: one is made, unless something
    /// says that there was one (`Ok(None)`, [`KeyCheck::Orphaned`]).
    ///
    /// Another window may make it at the same moment. It is made only where
    /// there is still none in the turn of the write (lines sealed to a key
    /// that is not kept never open again); and what another window wrote
    /// since this one found none is no witness of a key that is lost, so the
    /// vault is asked once more before the record is called orphaned.
    fn key_made<'a>(
        &self,
        turn: &Turn,
        vault: &'a dyn RecordVault,
    ) -> Result<Option<(ReadKeys<'a>, KeyCheck)>, RecordError> {
        let on_disk = read_public(&self.directory);
        let (renewal, retired) = match self.without_key(turn, vault, &on_disk)? {
            WithoutKey::Make { renewal, retired } => (renewal, retired),
            WithoutKey::Orphaned => {
                return match vault.record_key().map_err(vault_error)? {
                    Some(secret) => self.key_kept(turn, vault, &secret).map(Some),
                    None => Ok(None),
                };
            }
        };
        let private = PrivateKey::generate().map_err(RecordError::Seal)?;
        let made = vault
            .change_record_key(&mut |before| {
                before
                    .is_none()
                    .then(|| Secret::new(private.expose().to_vec()))
            })
            .map_err(vault_error)?;
        if !made {
            // Another window was first. None now: made there and gone again.
            let secret = vault
                .record_key()
                .map_err(vault_error)?
                .ok_or(RecordError::Vault(SecretError::Damaged))?;
            return self.key_kept(turn, vault, &secret).map(Some);
        }
        let public = private.public();
        let path = self.directory.join(PUBLIC_FILE);
        write_whole(&path, format!("{}\n", public.to_text()).as_bytes())?;
        let check = if renewal {
            KeyCheck::Renewed
        } else {
            KeyCheck::Made
        };
        let keys = ReadKeys {
            now: private,
            retired: std::cell::OnceCell::from(retired),
            vault,
        };
        Ok(Some((keys, check)))
    }

    /// How a vault that hands out no key for the record stands: may a key
    /// be made, or is the record orphaned. Only looks: nothing is made and
    /// nothing is written (second review of 25 December 2026, VH2-L3: the
    /// question "is it orphaned" went through the code that makes a key).
    fn without_key(
        &self,
        turn: &Turn,
        vault: &dyn RecordVault,
        on_disk: &OnDisk,
    ) -> Result<WithoutKey, RecordError> {
        // A vault that is gone (seen in the run, its head away now) never
        // gets a new key: that would orphan the record for good.
        if !vault.is_set_up() {
            return Err(RecordError::NoVault);
        }
        // The keys the record had before the vault got a new key.
        let retired = retired_keys(vault).map_err(vault_error)?;
        // "An own secret is absent" never means "make it anew" while a
        // witness says it existed: the public key beside the record
        // (whatever stands in its place), the key the vault vouched for
        // earlier in this run, or a sealed file of entries. (Not the sealed
        // files of isolation: they stay when the user ends a vault in the
        // window, and a vault set up afterwards has to get its key.)
        // A listing that fails is not "none": then nothing can be told, and
        // nothing is made (review of 25 December 2026, VH2-H1).
        let sealed = self.directory.join(SEALED);
        let sealed_before = sealed_there(&sealed).map_err(|source| RecordError::Io {
            path: sealed.clone(),
            source,
        })?;
        let witnessed =
            !matches!(on_disk, OnDisk::Missing) || turn.public.is_some() || sealed_before;
        // Unless the vault itself says that this key is to be made anew: the
        // public key beside the record is the public half of the newest key
        // the vault retired (and the one of this run, if any, of one it
        // retired), which only a new key of the vault leaves behind
        // (`crate::secrets::OWN`). A retired key from some earlier new key of
        // the vault is no such word: with any other public key beside the
        // record, or none, the witnesses hold (review of 25 December 2026,
        // VH-M3).
        let newest = retired.last().map(|old| old.key.public());
        let renewal = newest.is_some_and(|newest| {
            matches!(on_disk, OnDisk::Key(key) if *key == newest)
                && turn
                    .public
                    .is_none_or(|key| retired.iter().any(|old| old.key.public() == key))
        });
        if witnessed && !renewal {
            return Ok(WithoutKey::Orphaned);
        }
        Ok(WithoutKey::Make { renewal, retired })
    }

    /// The vault was opened (or set up): the key of the record is checked
    /// (or made), and what waited in memory is sealed. The core calls this
    /// after every opening; every read does the same first.
    pub fn unlocked(&self) -> Result<KeyCheck, RecordError> {
        let mut turn = self.turn();
        self.key(&mut turn)?;
        Ok(turn.check.unwrap_or(KeyCheck::Fine))
    }

    /// Whether the record is orphaned right now: the open vault has no key
    /// for it, and something says that there was one
    /// ([`KeyCheck::Orphaned`]). False while the vault is locked or gone,
    /// and where nothing is sealed. Looked at anew each time; nothing is
    /// made or written.
    pub fn key_is_orphaned(&self) -> bool {
        let turn = self.turn();
        self.orphaned(&turn)
    }

    fn orphaned(&self, turn: &Turn) -> bool {
        let Some(vault) = self.sealed_vault() else {
            return false;
        };
        match vault.record_key() {
            // What a new key of the vault leaves in the place of a key that
            // was gone (`crate::secrets::GONE`), or anything else that is
            // no key: there was one, and it is no more.
            Ok(Some(kept)) => PrivateKey::from_bytes(kept.expose()).is_none(),
            // The vault never kept one (it is not the vault of this record):
            // orphaned where a witness says that there was one.
            Ok(None) => {
                let on_disk = read_public(&self.directory);
                matches!(
                    self.without_key(turn, vault, &on_disk),
                    Ok(WithoutKey::Orphaned)
                )
            }
            // The vault lists one and its file is gone or does not open:
            // "the key was taken from it". The record is as dead as with no
            // key, and the same act is the way out (second review of 25
            // December 2026, VH2-M2; before, this case was offered nothing).
            Err(SecretError::Damaged) => true,
            // Locked, or no vault: nothing can be told.
            Err(_) => false,
        }
    }

    /// Makes the key of an orphaned record anew: the user's deliberate act
    /// in the window, with a proof of the vault and after the entry in the
    /// log ([`KEY_ANEW_WORD`]; the core sees to both). Only while the record
    /// is orphaned ([`RecordStore::key_is_orphaned`]); anything else is
    /// refused, so that a key that is there is never replaced this way.
    ///
    /// The new public key takes the place of the one beside the record, and
    /// what waited in memory is sealed to it. The sealed files of entries
    /// of before stay where they are and are not touched: no key of this
    /// vault opens them, so they count as "not opened" until their age
    /// removes them (or until the vault they belong to is back with its
    /// key, which this does not prevent).
    ///
    /// **The sealed files of isolation that no key opens are set aside**
    /// (second review of 25 December 2026, VH2-M3). While one of them lay
    /// among the live ones, every pane counted as isolated for clients, and
    /// nothing ever removed such a file: the way out of "orphaned" left the
    /// clients shut out for good. They are moved, as they are, into
    /// [`ISOLATION_ASIDE`] beside the record, which nothing reads as a
    /// state any more; [`RecordStore::isolation_set_aside`] counts them for
    /// the page. What they said is lost, so the strictest reading of it is
    /// kept in the vault first: the record of **every** pane up to `now_ms`
    /// is kept from clients (the floor of the marks). What is recorded
    /// after that is judged as always. If the marks cannot be kept, no file
    /// is moved, and every pane stays closed to clients as before.
    ///
    /// Without this act the only way out of an orphaned record was to
    /// delete the vault, with every password in it (review of 25 December
    /// 2026, "ways this could lock a user out", 2).
    ///
    /// **In this order** (third review of 25 December 2026, VH3-M2; before,
    /// the key was made first, and a failure after it left the record "not
    /// orphaned" with the unreadable files still among the live ones, for
    /// good): the files no key opens are known before a key is made (there
    /// is no key of today, so: every file no retired key opens). First the
    /// vault keeps the floor and the place for the files is made; if that
    /// fails, nothing is changed and the record is still orphaned
    /// ([`AnewStep::Closing`]). Then the key ([`AnewStep::Key`]). Then the
    /// files are moved ([`AnewStep::Aside`]: the key is made, the move is
    /// not finished). A move that broke off is finished by this act again
    /// ([`RecordStore::anew_unfinished`]) and at the next opening of the
    /// vault ([`RecordStore::finish_aside`]).
    pub fn make_key_anew(&self, now_ms: u64) -> Result<(), (AnewStep, RecordError)> {
        let mut turn = self.turn();
        let vault = self
            .sealed_vault()
            .ok_or((AnewStep::NotNeeded, RecordError::NoVault))?;
        if !self.orphaned(&turn) {
            // The key is there: what is left to do is a move that broke
            // off, if any.
            if !self.unfinished(&mut turn) {
                let not_needed = RecordError::Invalid("the record is not orphaned");
                return Err((AnewStep::NotNeeded, not_needed));
            }
            return self
                .finish_with(&mut turn, vault, now_ms)
                .map_err(|failure| (AnewStep::Aside, failure));
        }
        let private = PrivateKey::generate()
            .map_err(|failure| (AnewStep::Key, RecordError::Seal(failure)))?;
        let to_keep = Secret::new(private.expose().to_vec());
        let public = private.public();
        // Known before the key is kept: a key nothing was sealed to opens
        // nothing, so these are the files no retired key opens.
        let unread = self
            .unread_isolation(&ReadKeys::of(private, vault))
            .map_err(|failure| (AnewStep::Closing, failure))?;
        if !unread.is_empty() {
            self.close_before_aside(vault, now_ms)
                .map_err(|failure| (AnewStep::Closing, failure))?;
        }
        let kept = vault
            .replace_lost_record_key(&to_keep)
            .map_err(|failure| (AnewStep::Key, vault_error(failure)))?;
        if !kept {
            // Another window made it anew a moment before: it is there.
            let not_needed = RecordError::Invalid("the record is not orphaned");
            return Err((AnewStep::NotNeeded, not_needed));
        }
        drop(to_keep);
        // From here on the vault has the key: whatever fails now is "made,
        // and not finished".
        let path = self.directory.join(PUBLIC_FILE);
        write_whole(&path, format!("{}\n", public.to_text()).as_bytes())
            .map_err(|failure| (AnewStep::Aside, failure))?;
        // It is the key the vault vouches for: what the run sealed to
        // before (if anything) is of another key.
        turn.public = Some(public);
        turn.writing.clear();
        turn.check = None;
        turn.finding = None;
        // Read as every opening reads it, and what waited is sealed.
        self.key(&mut turn)
            .map_err(|failure| (AnewStep::Aside, failure))?;
        self.move_aside(unread)
            .map_err(|failure| (AnewStep::Aside, failure))
    }

    /// The sealed files of isolation among the live ones that none of
    /// these keys opens. An error where that cannot be told: a retired key
    /// the vault did not hand out just now, or a file that cannot be read,
    /// is not "no key opens it" (third review of 25 December 2026, VH3-L1).
    fn unread_isolation(&self, keys: &ReadKeys<'_>) -> Result<Vec<PathBuf>, RecordError> {
        let unread: Vec<PathBuf> = sealed_files(&self.directory.join(ISOLATION))
            .into_iter()
            .filter(|path| opened_header(keys, path).is_none())
            .collect();
        if unread.is_empty() {
            return Ok(unread);
        }
        let retired = retired_keys(keys.vault).map_err(vault_error)?;
        if retired.len() != keys.retired().len() {
            return Err(RecordError::Vault(SecretError::Busy));
        }
        for path in &unread {
            File::open(path)
                .and_then(|file| BufReader::new(file).fill_buf().map(|_| ()))
                .map_err(|source| RecordError::Io {
                    path: path.clone(),
                    source,
                })?;
        }
        Ok(unread)
    }

    /// Before a file is set aside: the vault keeps that the record of every
    /// pane up to `now_ms` is closed to clients (what the files said is
    /// lost with them), and the place for the files is there. Marks in the
    /// vault that do not read are an error: nothing is written over them
    /// here, and nothing is moved. Added to what the vault has in the turn
    /// of the write: the marks of another window stay.
    fn close_before_aside(&self, vault: &dyn RecordVault, now_ms: u64) -> Result<(), RecordError> {
        let closed = vault
            .change_isolation_marks(&mut |before| {
                let mut marks = match before {
                    Some(kept) => Marks::read(kept.expose())?,
                    None => Marks::new(),
                };
                marks.floor = marks.floor.max(now_ms);
                serde_json::to_vec(&marks).ok().map(Secret::new)
            })
            .map_err(vault_error)?;
        if !closed {
            return Err(RecordError::Vault(SecretError::Damaged));
        }
        private_directory(&self.directory.join(ISOLATION_ASIDE), true)
    }

    /// Moves these files, as they are, to where nothing reads them.
    fn move_aside(&self, files: Vec<PathBuf>) -> Result<(), RecordError> {
        let aside = self.directory.join(ISOLATION_ASIDE);
        for path in files {
            let Some(name) = path.file_name() else {
                continue;
            };
            let target = aside.join(name);
            std::fs::rename(&path, &target).map_err(|source| RecordError::Io {
                path: path.clone(),
                source,
            })?;
        }
        Ok(())
    }

    /// Whether a move of [`RecordStore::make_key_anew`] broke off: the
    /// record has its key, the place for the files was made, and files no
    /// key opens are still among the live ones. Cheap where there is no
    /// such place.
    fn unfinished(&self, turn: &mut Turn) -> bool {
        let aside = self.directory.join(ISOLATION_ASIDE);
        if !std::fs::symlink_metadata(&aside).is_ok_and(|seen| seen.is_dir()) {
            return false;
        }
        if sealed_files(&self.directory.join(ISOLATION)).is_empty() {
            return false;
        }
        match self.key(turn) {
            Ok(keys) => self
                .unread_isolation(&keys)
                .is_ok_and(|unread| !unread.is_empty()),
            Err(_) => false,
        }
    }

    /// Finishes such a move: the floor once more (it is what makes the
    /// move safe, whatever became of the first one), then the files.
    fn finish_with(
        &self,
        turn: &mut Turn,
        vault: &dyn RecordVault,
        now_ms: u64,
    ) -> Result<(), RecordError> {
        let unread = {
            let keys = self.key(turn)?;
            self.unread_isolation(&keys)?
        };
        self.close_before_aside(vault, now_ms)?;
        self.move_aside(unread)
    }

    /// Whether the act "make the key of the record anew" was begun and its
    /// last step did not get done: the page goes on offering the act until
    /// it is complete. False while the vault is locked.
    pub fn anew_unfinished(&self) -> bool {
        let mut turn = self.turn();
        self.sealed_vault().is_some() && self.unfinished(&mut turn)
    }

    /// After an opening of the vault: finishes a move that broke off, if
    /// there is one. Nothing otherwise; a failure leaves it for the next
    /// opening or for the user's act.
    pub fn finish_aside(&self, now_ms: u64) {
        let mut turn = self.turn();
        let Some(vault) = self.sealed_vault() else {
            return;
        };
        if self.unfinished(&mut turn) {
            let _ = self.finish_with(&mut turn, vault, now_ms);
        }
    }

    /// How many sealed files of isolation were set aside as history that
    /// no key of this vault reads ([`RecordStore::make_key_anew`]): kept,
    /// named on the page "Vault", read as nothing.
    pub fn isolation_set_aside(&self) -> u32 {
        let count = sealed_files(&self.directory.join(ISOLATION_ASIDE)).len();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// A swapped or orphaned key found by a check since the last call, once:
    /// what the core writes into the audit log after an opening of the
    /// vault. `None` when nothing was found or it was taken already.
    pub fn take_key_finding(&self) -> Option<KeyCheck> {
        self.turn().finding.take()
    }

    /// The finding could not be written into the log: it is found again at
    /// the next look.
    pub fn give_back_finding(&self, finding: KeyCheck) {
        self.turn().finding.get_or_insert(finding);
    }

    /// The user ended the vault in the window (deleted it, with a proof):
    /// from now on there is none, and the record is plain, as at a start
    /// without one. The private key went with the vault, so the public key
    /// beside the record and the sealed files of entries can never be
    /// opened again: they go, so that the next start does not take them
    /// for a vault. What waited in memory for a key is written plain, the
    /// seals of isolated panes first. The sealed seals stay (no key reads
    /// them now): while they are there, every pane counts as isolated for
    /// clients. The latch is lowered for the whole run (the seals too).
    ///
    /// The vault is gone whatever becomes of the files. An entry that could
    /// not be written plain is counted ([`RecordStore::limited`]). Where
    /// another program holds the record none is, and the sealed files stay:
    /// the next start then asks after the vault.
    pub fn vault_ended(&self) -> Result<(), RecordError> {
        let mut turn = self.turn();
        self.seen.ended();
        turn.public = None;
        turn.writing.clear();
        turn.check = None;
        turn.finding = None;
        // The marks went with the vault; the plain seals written below say
        // what waited.
        turn.marks_waiting.clear();
        let waiting = std::mem::take(&mut turn.waiting);
        turn.waiting_bytes = 0;
        let (seals, entries): (Vec<Waiting>, Vec<Waiting>) = waiting
            .into_iter()
            .partition(|line| line.stream == Stream::Isolation);
        let mut failed = None;
        // A file of its own for each pane: this needs no lock.
        for line in &seals {
            if let Some((pane, isolated, time)) = seal_from(&line.plain) {
                if let Err(error) = self.seal_plainly(pane, isolated, time) {
                    failed.get_or_insert(error);
                }
            }
        }
        let mut or_failed = |error| {
            failed.get_or_insert(error);
        };
        let handle = self.handle().map_err(&mut or_failed).ok();
        let alone = handle
            .as_ref()
            .and_then(|handle| self.alone(handle, &mut turn).map_err(&mut or_failed).ok());
        for line in &entries {
            let Stream::Pane { pane, .. } = line.stream else {
                continue;
            };
            let written = match decode(&line.plain) {
                _ if alone.is_none() => false,
                // Counted against the budget when it came.
                Stored::Entry(entry) => {
                    let written = encode(&entry).and_then(|bytes| {
                        plain::append(self, &mut turn, &entry, &bytes, line.time)
                    });
                    match written {
                        Ok(_) => true,
                        Err(error) => {
                            failed.get_or_insert(error);
                            false
                        }
                    }
                }
                Stored::Other | Stored::Damaged => false,
            };
            if !written {
                turn.notes.unwritten(pane, line.time);
            }
        }
        self.keep_notes(&mut turn);
        // Nothing waits any more: it is written, or counted just now.
        self.note_waiting(&mut turn, false);
        if alone.is_none() {
            return failed.map_or(Ok(()), Err);
        }
        for path in sealed_files(&self.directory.join(SEALED)) {
            if let Err(error) = remove(&path) {
                failed.get_or_insert(error);
            }
            turn.is_removed(&path);
        }
        let public = self.directory.join(PUBLIC_FILE);
        if !matches!(read_public(&self.directory), OnDisk::Missing) {
            if let Err(error) = remove(&public) {
                failed.get_or_insert(error);
            }
        }
        match failed {
            Some(error) => Err(error),
            None => turn.sync_written(),
        }
    }

    /// Tidies the store: files older than the age limit go, plain files
    /// whose first entries are older are cut to the newer ones, and while
    /// the store is larger than its limit the oldest files go, each one
    /// told to the log of hooks first (finding M5). Needs no
    /// key: a sealed file goes by its time, and by the time of its last
    /// entry for the files of this run. The seals of isolated panes are
    /// never tidied.
    pub fn tidy(&self, now_ms: u64) {
        let mut turn = self.turn();
        turn.tidied = Some(now_ms);
        self.tidy_alone(&mut turn, now_ms);
    }

    /// [`RecordStore::tidy_now`] with the lock on the record. Where another
    /// program has it nothing is tidied: the next time does it.
    fn tidy_alone(&self, turn: &mut Turn, now_ms: u64) {
        if let Ok(handle) = self.handle() {
            if let Ok(_alone) = self.alone(&handle, turn) {
                self.tidy_now(turn, now_ms);
            }
        }
    }

    /// The run ends. The lines that waited in memory for the vault go with
    /// it: they are never written plain. How many stays on the disk
    /// ([`waiting_note`]), or where that cannot be, beside the record
    /// ([`RecordStore::earlier`]), so that the next run says it.
    pub fn ends(&self, now_ms: u64) {
        let mut turn = self.turn();
        let waited: Vec<u64> = turn
            .waiting
            .iter()
            .filter_map(|line| match line.stream {
                Stream::Pane { pane, .. } => Some(pane),
                Stream::Isolation => None,
            })
            .collect();
        // And those there was no room for in memory, which wait nowhere.
        if !waited.is_empty() || turn.lost > 0 {
            let noted = self.leave_note(&mut turn);
            let lost = std::mem::take(&mut turn.lost);
            // Said by one of the two, not by both.
            if !noted {
                for pane in &waited {
                    turn.notes.counted(*pane, now_ms);
                }
                turn.notes.lost(lost, now_ms);
            }
            turn.drop_waiting(|stream| *stream != Stream::Isolation);
        }
        // Whatever was counted since they were last written goes in.
        self.keep_notes(&mut turn);
        let _ = turn.sync_written();
    }

    fn tidy_now(&self, turn: &mut Turn, now_ms: u64) {
        let cutoff = now_ms.saturating_sub(self.limits.age_ms);
        let mut files: Vec<(u64, u64, PathBuf)> = Vec::new();
        for path in self.plain_entry_files() {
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
        for path in sealed_files(&self.directory.join(SEALED)) {
            let Ok(Some(seen)) = regular_file(&path) else {
                continue;
            };
            let modified = turn
                .last_written
                .get(&path)
                .map_or_else(|| modified_ms(&seen), |written| written.at);
            if modified < cutoff {
                if remove(&path).is_ok() {
                    turn.is_removed(&path);
                }
                continue;
            }
            files.push((modified, seen.len(), path));
        }
        let mut total: u64 =
            files.iter().map(|(_, size, _)| size).sum::<u64>() + self.isolation_bytes();
        files.sort();
        for (_, size, path) in files {
            if total <= self.limits.store_bytes {
                break;
            }
            // Pushed out by the size of the record, not by its age: told
            // to the log of hooks first, or it stays.
            if !self.tell_file(turn, &path, now_ms) {
                break;
            }
            if remove(&path).is_ok() {
                turn.is_removed(&path);
                total = total.saturating_sub(size);
            }
        }
    }

    fn isolation_bytes(&self) -> u64 {
        sealed_files(&self.directory.join(ISOLATION))
            .iter()
            .filter_map(|path| regular_file(path).ok().flatten())
            .map(|seen| seen.len())
            .sum()
    }

    /// The bytes of all records now, plain and sealed.
    pub fn bytes(&self) -> u64 {
        self.plain_entry_files()
            .into_iter()
            .chain(sealed_files(&self.directory.join(SEALED)))
            .filter_map(|path| regular_file(&path).ok().flatten())
            .map(|seen| seen.len())
            .sum::<u64>()
            + self.isolation_bytes()
    }

    /// The newest `most` entries of a pane or a host, the newest last,
    /// none older than the age limit, each one [`shown`]. While there is a
    /// vault only with the open vault ([`RecordError::Locked`]), and only
    /// the sealed record; without one, the plain record.
    pub fn read(
        &self,
        scope: &RecordScope,
        now_ms: u64,
        most: usize,
    ) -> Result<RecordRead, RecordError> {
        let want = Want::of(scope)?;
        let read = if self.is_sealed() {
            let mut turn = self.turn();
            let private = self.key(&mut turn)?;
            self.gather_sealed(&private, &want, now_ms)
        } else {
            self.gather_plain(&want, now_ms)?
        };
        Ok(finish(read, most))
    }

    /// Every entry of a pane or host in the sealed record that is not
    /// older than the age limit, in no order.
    fn gather_sealed(&self, private: &ReadKeys<'_>, want: &Want, now_ms: u64) -> RecordRead {
        let cutoff = now_ms.saturating_sub(self.limits.age_ms);
        let mut read = RecordRead {
            complete: true,
            ..RecordRead::default()
        };
        for path in sealed_files(&self.directory.join(SEALED)) {
            let Some(stream) = header_of(private, &path) else {
                read.unopened += 1;
                continue;
            };
            if !want.takes_stream(&stream) {
                continue;
            }
            let (lines, damaged) = lines_of(private, &path);
            read.damaged += damaged;
            for plain in lines {
                match decode(&plain) {
                    Stored::Entry(entry) => {
                        if entry.time >= cutoff && want.takes(&entry) {
                            read.entries.push(*entry);
                        }
                    }
                    Stored::Other => read.other += 1,
                    Stored::Damaged => read.damaged += 1,
                }
            }
        }
        read
    }

    /// Every entry of a pane or host in the plain record that is not older
    /// than the age limit, in no order.
    fn gather_plain(&self, want: &Want, now_ms: u64) -> Result<RecordRead, RecordError> {
        // No other window moves or rewrites a file while they are read.
        let handle = self.handle()?;
        let deadline = Deadline::after(crate::audit::RECORD_PATIENCE);
        let _among_readers = line_file::among_readers(&handle, deadline)
            .map_err(|source| self.at_directory(source))?;
        let files = match want {
            Want::Pane(pane) => self.pane_files(*pane),
            Want::Host(profile) => {
                let directory = self.host_directory(profile.as_deref())?;
                let mut files = record_files(&directory);
                // The older files of a pane before the newer ones.
                plain::oldest_first(&mut files);
                files
            }
        };
        let cutoff = now_ms.saturating_sub(self.limits.age_ms);
        let mut read = RecordRead {
            complete: true,
            ..RecordRead::default()
        };
        for path in files {
            read_file(&path, cutoff, &mut read);
        }
        Ok(read)
    }

    /// What a client may read of the record of a pane: only what came
    /// after the last moment the pane was isolated, the newest `most` (at
    /// most [`MAX_CLIENT_ENTRIES`]) and at most [`MAX_CLIENT_BYTES`], each
    /// entry [`shown`]. A pane that is isolated now gives nothing. While
    /// there is a vault only with the open vault: [`RecordError::Locked`]
    /// otherwise, never an empty list.
    pub fn read_for_client(
        &self,
        pane: u64,
        now_ms: u64,
        most: usize,
    ) -> Result<RecordRead, RecordError> {
        let want = Want::Pane(pane);
        let (read, sealed) = if self.is_sealed() {
            let mut turn = self.turn();
            let private = self.key(&mut turn)?;
            let sealed = self.sealed_through_with(Some(&private), &turn.marks_waiting, pane);
            (self.gather_sealed(&private, &want, now_ms), sealed)
        } else {
            (
                self.gather_plain(&want, now_ms)?,
                self.sealed_through_with(None, &[], pane),
            )
        };
        if sealed == u64::MAX {
            return Ok(RecordRead {
                complete: true,
                ..RecordRead::default()
            });
        }
        let mut read = finish(read, MAX_READ);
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
        // A client is told nothing of the files of others.
        read.unopened = 0;
        Ok(read)
    }

    /// Up to when the record of a pane is kept from clients: `0` for a pane
    /// that was never isolated, `u64::MAX` while it is. A seal that cannot
    /// be read counts as isolated, and so does every pane while there are
    /// sealed seals and the vault is locked or gone.
    pub fn sealed_through(&self, pane: u64) -> u64 {
        if self.is_sealed() {
            let mut turn = self.turn();
            match self.key(&mut turn) {
                Ok(private) => self.sealed_through_with(Some(&private), &turn.marks_waiting, pane),
                Err(_) => u64::MAX,
            }
        } else {
            self.sealed_through_with(None, &[], pane)
        }
    }

    /// The seals of a pane: the plain one (of a run without a vault, or of
    /// before the seal) and the sealed ones, read with the key, the latest
    /// deciding whether it is isolated now. A file or a line of sealed
    /// seals that does not open, or sealed seals and no key, could be the
    /// seal of any pane: then every pane counts as isolated.
    ///
    /// With the key (the record is sealed) the marks the vault keeps count
    /// as well, and those of this run that wait for it (`waiting`): files
    /// of isolation that are gone give clients nothing they kept back.
    /// Marks in the vault that do not read count as an isolation of every
    /// pane.
    fn sealed_through_with(
        &self,
        private: Option<&ReadKeys<'_>>,
        waiting: &[(u64, bool, u64)],
        pane: u64,
    ) -> u64 {
        let mut last: Option<(u64, bool)> = None;
        let mut through = 0;
        match self.read_seal(pane) {
            None => {}
            // Isolated since ever, so that any lifting after it wins.
            Some(u64::MAX) => last = Some((0, true)),
            Some(time) => {
                through = time;
                last = Some((time, false));
            }
        }
        let files = sealed_files(&self.directory.join(ISOLATION));
        if !files.is_empty() {
            let Some(private) = private else {
                return u64::MAX;
            };
            for path in files {
                if header_of(private, &path) != Some(Stream::Isolation) {
                    return u64::MAX;
                }
                let (lines, damaged) = lines_of(private, &path);
                if damaged > 0 {
                    return u64::MAX;
                }
                for plain in lines {
                    let Some((of, isolated, time)) = seal_from(&plain) else {
                        return u64::MAX;
                    };
                    if of != pane {
                        continue;
                    }
                    if !isolated {
                        through = through.max(time);
                    }
                    if last.is_none_or(|(at, _)| time >= at) {
                        last = Some((time, isolated));
                    }
                }
            }
        }
        if private.is_some() {
            match self.sealed_vault().map(|vault| vault.isolation_marks()) {
                Some(Ok(Some(secret))) => match Marks::read(secret.expose()) {
                    Some(marks) => marks.apply(pane, &mut last, &mut through),
                    None => return u64::MAX,
                },
                Some(Ok(None)) | None => {}
                Some(Err(_)) => return u64::MAX,
            }
            let mut this_run = Marks::new();
            for (of, isolated, time) in waiting {
                this_run.note(*of, *isolated, *time);
            }
            this_run.apply(pane, &mut last, &mut through);
        }
        match last {
            Some((_, true)) => u64::MAX,
            _ => through,
        }
    }

    /// Removes the record of a pane, a host or all of it, plain and
    /// sealed: the files go, cut to nothing first. While there is a vault
    /// a pane or a host needs it open, to know which sealed files are
    /// theirs; all of it needs no key. The seals stay: they keep what may
    /// come from clients. Returns how many files went.
    pub fn delete(&self, scope: &RecordScope) -> Result<u32, RecordError> {
        let mut turn = self.turn();
        let want = match scope {
            RecordScope::All {} => None,
            scope => Some(Want::of(scope)?),
        };
        // Asked first, so that nothing goes while the vault is locked.
        let private = match &want {
            Some(_) if self.is_sealed() => Some(self.key(&mut turn)?),
            _ => None,
        };
        let handle = self.handle()?;
        let _alone = self.alone(&handle, &mut turn)?;
        let mut gone = self.delete_plain(scope)?;
        for path in sealed_files(&self.directory.join(SEALED)) {
            let takes = match (&want, &private) {
                (None, _) => true,
                (Some(want), Some(private)) => {
                    header_of(private, &path).is_some_and(|stream| want.takes_stream(&stream))
                }
                // No vault: whose a sealed file is cannot be told.
                (Some(_), None) => false,
            };
            if takes {
                remove(&path)?;
                turn.is_removed(&path);
                gone += 1;
            }
        }
        match &want {
            None => {
                turn.writing
                    .retain(|stream, _| *stream == Stream::Isolation);
                turn.drop_waiting(|stream| *stream != Stream::Isolation);
            }
            Some(want) => {
                turn.writing.retain(|stream, _| !want.takes_stream(stream));
                turn.drop_waiting(|stream| want.takes_stream(stream));
            }
        }
        self.note_waiting(&mut turn, false);
        Ok(gone)
    }

    /// Seals the plain record, on the owner's word, while there is a vault:
    /// every entry not older than the age limit and every plain seal is
    /// written sealed, and only once all of it is written do the plain
    /// files go. If anything fails, what was written of it goes again and
    /// the plain files stay, so that a second try makes no doubles.
    /// Returns how many entries were sealed. Needs the open vault.
    pub fn seal_plain(&self, now_ms: u64) -> Result<u32, RecordError> {
        let mut turn = self.turn();
        let public = self.key(&mut turn)?.public();
        // From the first line that is read to the last file that goes: what
        // another window adds in between would go unread.
        let handle = self.handle()?;
        let _alone = self.alone(&handle, &mut turn)?;
        let before: HashSet<PathBuf> = sealed_files(&self.directory.join(SEALED))
            .into_iter()
            .chain(sealed_files(&self.directory.join(ISOLATION)))
            .collect();
        // What is carried goes into files of its own.
        turn.writing.clear();
        let carried = self
            .carry_plain(&mut turn, &public, now_ms)
            .and_then(|sealed| turn.sync_written().map(|()| sealed));
        turn.writing.clear();
        match carried {
            Ok(sealed) => {
                self.remove_plain_files()?;
                Ok(sealed)
            }
            Err(error) => {
                for path in sealed_files(&self.directory.join(SEALED))
                    .into_iter()
                    .chain(sealed_files(&self.directory.join(ISOLATION)))
                {
                    if !before.contains(&path) {
                        let _ = remove(&path);
                        turn.is_removed(&path);
                    }
                }
                Err(error)
            }
        }
    }

    fn carry_plain(
        &self,
        turn: &mut Turn,
        public: &PublicKey,
        now_ms: u64,
    ) -> Result<u32, RecordError> {
        let cutoff = now_ms.saturating_sub(self.limits.age_ms);
        let mut sealed = 0;
        for path in self.plain_entry_files() {
            let mut read = RecordRead::default();
            read_file(&path, cutoff, &mut read);
            read.entries.sort_by_key(|entry| entry.time);
            for mut entry in read.entries {
                redact(&mut entry);
                if entry
                    .profile
                    .as_deref()
                    .is_some_and(|id| !is_profile_id(id))
                {
                    continue;
                }
                let plain = plain_line(&entry_value(&entry)?)?;
                let stream = Stream::Pane {
                    profile: entry.profile.clone(),
                    pane: entry.pane,
                };
                self.write_sealed(turn, public, stream, &plain, now_ms, false)?;
                sealed += 1;
            }
        }
        for path in plain_seals(&self.directory.join(SEALS)) {
            let Some(pane) = plain_seal_pane(&path) else {
                continue;
            };
            // Isolated (or unreadable): isolated since ever, so that any
            // lifting after it wins. Lifted at a time: up to that time.
            let (isolated, time) = match read_plain_seal(&path) {
                u64::MAX => (true, 0),
                through => (false, through),
            };
            let plain = plain_line(&seal_value(pane, isolated, time))?;
            self.write_sealed(turn, public, Stream::Isolation, &plain, now_ms, false)?;
        }
        Ok(sealed)
    }

    /// Removes the plain record, entries and seals, on the owner's word,
    /// while there is a vault. Returns how many files of entries went.
    pub fn remove_plain(&self) -> Result<u32, RecordError> {
        let mut turn = self.turn();
        if !self.is_sealed() {
            // Without a vault the plain record is the record: deleting it
            // is "Alle Aufzeichnungen löschen", and its seals stay.
            return Err(RecordError::NoVault);
        }
        let handle = self.handle()?;
        let _alone = self.alone(&handle, &mut turn)?;
        self.remove_plain_files()
    }

    fn remove_plain_files(&self) -> Result<u32, RecordError> {
        let mut gone = 0;
        for path in self.plain_entry_files() {
            remove(&path)?;
            gone += 1;
        }
        for path in plain_seals(&self.directory.join(SEALS)) {
            remove(&path)?;
        }
        for directory in self.host_directories() {
            // Only if nothing is left in it: what is not Mimir's stays.
            let _ = std::fs::remove_dir(&directory);
        }
        let _ = std::fs::remove_dir(self.directory.join(SEALS));
        Ok(gone)
    }

    // The plain record.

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

    /// Every plain file of entries, of every host.
    fn plain_entry_files(&self) -> Vec<PathBuf> {
        self.host_directories()
            .iter()
            .flat_map(|directory| record_files(directory))
            .collect()
    }

    /// The plain files of a pane, wherever its host is, the oldest first.
    fn pane_files(&self, pane: u64) -> Vec<PathBuf> {
        plain::pane_files(&self.host_directories(), pane)
    }

    /// Removes the plain files of a pane, a host or all of them. Returns
    /// how many went.
    fn delete_plain(&self, scope: &RecordScope) -> Result<u32, RecordError> {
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

    /// The plain seal of a pane, in a run without a vault.
    fn seal_plainly(&self, pane: u64, isolated: bool, now_ms: u64) -> Result<(), RecordError> {
        let directory = self.directory.join(SEALS);
        private_directory(&directory, true)?;
        let path = directory.join(format!("pane-{pane}"));
        let text = if isolated {
            SEALED_NOW.to_owned()
        } else {
            // Lifted: up to now. Never earlier than a seal there is, and
            // never earlier than the newest entry of the pane, whatever
            // the clock says now: an entry of the isolated time is never
            // later than the mark that closes it (finding I3 of the audit
            // of the isolation). The age limit does not count here.
            let newest = self
                .gather_plain(&Want::Pane(pane), 0)?
                .entries
                .iter()
                .map(|entry| entry.time)
                .max()
                .unwrap_or(0);
            let through = match self.read_seal(pane) {
                Some(u64::MAX) | None => now_ms,
                Some(earlier) => earlier.max(now_ms),
            };
            through.max(newest).to_string()
        };
        write_whole(&path, text.as_bytes())
    }

    /// The plain seal of a pane: `None` without one, `u64::MAX` for one
    /// that is isolated now or that cannot be read.
    fn read_seal(&self, pane: u64) -> Option<u64> {
        let path = self.directory.join(SEALS).join(format!("pane-{pane}"));
        match regular_file(&path) {
            Ok(None) => None,
            Ok(Some(_)) => Some(read_plain_seal(&path)),
            // Something else at its place: fail closed.
            Err(_) => Some(u64::MAX),
        }
    }
}

/// The newest `most` (at most [`MAX_READ`]) of what was gathered, the
/// newest last, each one [`shown`].
fn finish(mut read: RecordRead, most: usize) -> RecordRead {
    read.entries.sort_by_key(|entry| entry.time);
    let most = most.min(MAX_READ);
    if read.entries.len() > most {
        read.entries.drain(..read.entries.len() - most);
        read.complete = false;
    }
    read.entries.iter_mut().for_each(shown);
    read
}

/// The plain text of a line, wiped when it goes.
fn plain_line(value: &Value) -> Result<Zeroizing<Vec<u8>>, RecordError> {
    serde_json::to_vec(value)
        .map(Zeroizing::new)
        .map_err(|_| RecordError::Invalid("not JSON"))
}

/// An entry as a line: `"v":1` and `"kind":"agent"` before its fields.
fn entry_value(entry: &RecordEntry) -> Result<Value, RecordError> {
    let value = serde_json::to_value(entry).map_err(|_| RecordError::Invalid("not JSON"))?;
    let Value::Object(fields) = value else {
        return Err(RecordError::Invalid("not an object"));
    };
    let mut line = Map::new();
    line.insert("v".to_owned(), Value::from(RECORD_VERSION));
    line.insert("kind".to_owned(), Value::from(AGENT_KIND));
    line.extend(fields);
    Ok(Value::Object(line))
}

/// The plain line of an entry on disk, with its line break.
fn encode(entry: &RecordEntry) -> Result<Vec<u8>, RecordError> {
    let mut bytes =
        serde_json::to_vec(&entry_value(entry)?).map_err(|_| RecordError::Invalid("not JSON"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// What one line is.
enum Stored {
    Entry(Box<RecordEntry>),
    Other,
    Damaged,
}

/// Reads a line, opened or plain. Blanks after it (the padding of a sealed
/// line) are no part of it.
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

/// The id of a sealed file, from its name.
fn file_of(path: &Path) -> Option<[u8; FILE_ID_LENGTH]> {
    let name = path.file_name()?.to_str()?;
    record_seal::file_id(name.strip_suffix(SEALED_ENDING)?)
}

/// Which step of [`RecordStore::make_key_anew`] did not get done, so that
/// what the user is told is true at each of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnewStep {
    /// Nothing was to do: the record has its key, and no move broke off.
    NotNeeded,
    /// The vault did not take that every pane is closed to clients up to
    /// now. Nothing was changed; the record is still orphaned.
    Closing,
    /// No key was made or kept. The record is still orphaned.
    Key,
    /// The key is made and kept. Setting the old files of isolation aside
    /// did not finish: the act stays offered, and the next opening of the
    /// vault tries again.
    Aside,
}

/// How a vault that hands out no key for the record stands
/// ([`RecordStore::without_key`]).
enum WithoutKey {
    /// Something says that there was a key: none is made.
    Orphaned,
    /// A key may be made: the first one, or (`renewal`) the one after a new
    /// key of the vault retired the last.
    Make {
        renewal: bool,
        retired: Vec<Retired>,
    },
}

/// The private key of the record as the vault keeps it now, and those the
/// record had before the vault got a new key (the newest last). Only the
/// first is ever sealed to; the others read what was sealed to them, and
/// are asked of the vault only when a file does not open with today's key.
/// Each is wiped when this is dropped; it lives for as long as a read
/// takes.
struct ReadKeys<'a> {
    now: PrivateKey,
    retired: std::cell::OnceCell<Vec<Retired>>,
    vault: &'a dyn RecordVault,
}

/// A key the record had before the vault got a new key.
struct Retired {
    key: PrivateKey,
}

impl<'a> ReadKeys<'a> {
    fn of(now: PrivateKey, vault: &'a dyn RecordVault) -> Self {
        Self {
            now,
            retired: std::cell::OnceCell::new(),
            vault,
        }
    }

    /// The public key every new line is sealed to.
    fn public(&self) -> PublicKey {
        self.now.public()
    }

    /// The retired keys, the newest last. A vault that does not hand them
    /// out (locked in the meantime) gives none: what was sealed to them
    /// then counts as not opened.
    fn retired(&self) -> &[Retired] {
        self.retired
            .get_or_init(|| retired_keys(self.vault).unwrap_or_default())
    }
}

/// The retired keys of the record as the vault keeps them, the newest
/// last. One that is no key is passed over.
fn retired_keys(vault: &dyn RecordVault) -> Result<Vec<Retired>, SecretError> {
    Ok(vault
        .retired_record_keys()?
        .iter()
        .filter_map(|(_number, key)| {
            Some(Retired {
                key: PrivateKey::from_bytes(key.expose())?,
            })
        })
        .collect())
}

/// The stream the first line of a sealed file names, if it opens there.
fn header_of(keys: &ReadKeys<'_>, path: &Path) -> Option<Stream> {
    opened_header(keys, path).map(|(_, stream)| stream)
}

/// The key a sealed file opens with, by its first line, and the stream
/// that line names. A file is sealed to one key from its first line to its
/// last: a new key begins new files.
fn opened_header<'k>(keys: &'k ReadKeys<'_>, path: &Path) -> Option<(&'k PrivateKey, Stream)> {
    let file = file_of(path)?;
    if regular_file(path).ok()??.len() > MAX_READ_FILE {
        return None;
    }
    let handle = File::open(path).ok()?;
    let mut first = Vec::new();
    BufReader::new(handle.take(MAX_RECORD_LINE as u64 * 4))
        .read_until(b'\n', &mut first)
        .ok()?;
    let line = first.strip_suffix(b"\n")?;
    let place = LinePlace { file, number: 0 };
    let named = |key: &'k PrivateKey| {
        let plain = record_seal::open(key, &place, line).ok()?;
        Some((key, header_from(&plain)?))
    };
    // Today's key first; the retired ones, from the newest, only for a
    // file that it does not open.
    named(&keys.now).or_else(|| keys.retired().iter().rev().find_map(|old| named(&old.key)))
}

/// Every line of a sealed file after the first, opened, each at the place
/// it stands; and how many did not open.
fn lines_of(keys: &ReadKeys<'_>, path: &Path) -> (Vec<Zeroizing<Vec<u8>>>, u32) {
    // The key the file opens with; today's where its first line opens with
    // none, so that every line of it counts as one that did not open.
    let private = opened_header(keys, path).map_or(&keys.now, |(key, _)| key);
    let mut lines = Vec::new();
    let mut damaged = 0;
    let Some(file) = file_of(path) else {
        return (lines, 1);
    };
    let Ok(Some(seen)) = regular_file(path) else {
        return (lines, 1);
    };
    if seen.len() > MAX_READ_FILE {
        return (lines, 1);
    }
    let mut bytes = Zeroizing::new(Vec::new());
    let read =
        File::open(path).and_then(|handle| handle.take(MAX_READ_FILE).read_to_end(&mut bytes));
    if read.is_err() {
        return (lines, 1);
    }
    // The number of a line is where it stands, counted from 0 for the
    // first: a line moved within its file, or into another, does not open.
    for (number, line) in bytes.split(|byte| *byte == b'\n').enumerate().skip(1) {
        if line.is_empty() {
            continue;
        }
        let place = LinePlace {
            file,
            number: number as u64,
        };
        match record_seal::open(private, &place, line) {
            Ok(plain) => lines.push(plain),
            Err(_) => damaged += 1,
        }
    }
    (lines, damaged)
}

/// The sealed files in a directory: names of 32 hex digits and `.rec`,
/// regular files of this user. Nothing else is looked at.
fn sealed_files(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(listing) = std::fs::read_dir(directory) else {
        return files;
    };
    for item in listing.flatten() {
        let path = item.path();
        if file_of(&path).is_some() && regular_file(&path).ok().flatten().is_some() {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// Whether a sealed file is in `directory`, for whoever decides something
/// by it: an error is an error, never "none" (only a directory that is not
/// there has none), and whatever stands under the name of a sealed file
/// counts, whatever it is. [`sealed_files`] is for reading: there a file
/// that cannot be listed is one that is not read.
fn sealed_there(directory: &Path) -> io::Result<bool> {
    let listing = match std::fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    for item in listing {
        if file_of(&item?.path()).is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Adds the entries of one plain file that are not older than `cutoff`.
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

/// The time of the first entry of a plain file, if it has one.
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

/// Rewrites a plain file with only the entries from `cutoff` on (and every
/// line of another kind), beside it first and then over it.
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

/// The plain seals: `pane-<n>` in their directory, regular files only.
fn plain_seals(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(listing) = std::fs::read_dir(directory) else {
        return files;
    };
    for item in listing.flatten() {
        let path = item.path();
        if plain_seal_pane(&path).is_some() && regular_file(&path).ok().flatten().is_some() {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn plain_seal_pane(path: &Path) -> Option<u64> {
    let number = path.file_name()?.to_str()?.strip_prefix("pane-")?;
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}

/// What a plain seal says: `u64::MAX` for isolated, and for one that
/// cannot be read.
fn read_plain_seal(path: &Path) -> u64 {
    match regular_file(path) {
        Ok(Some(seen)) if seen.len() <= 32 => std::fs::read_to_string(path)
            .ok()
            .as_deref()
            .map(str::trim)
            .and_then(|text| {
                if text == SEALED_NOW {
                    Some(u64::MAX)
                } else {
                    text.parse::<u64>().ok()
                }
            })
            .unwrap_or(u64::MAX),
        _ => u64::MAX,
    }
}

/// Writes a whole file beside its place and then over it, for its owner
/// alone ([`crate::whole_file`]).
fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), RecordError> {
    crate::whole_file::write(path, bytes).map_err(|source| RecordError::Io {
        path: path.to_owned(),
        source,
    })
}

/// The plain files of entries in one directory of a host, of every pane
/// and every age ([`plain::parse`]).
fn record_files(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(listing) = std::fs::read_dir(directory) else {
        return files;
    };
    for item in listing.flatten() {
        let name = item.file_name();
        if name.to_str().and_then(plain::parse).is_some() {
            files.push(item.path());
        }
    }
    files.sort();
    files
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

/// Makes a new file for its owner alone; never over anything there.
fn create_private(path: &Path) -> Result<File, RecordError> {
    OpenOptions::new()
        .read(true)
        .append(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|source| RecordError::Io {
            path: path.to_owned(),
            source,
        })
}

/// Opens a file of the record to add to it, making it for its owner alone
/// if it is not there. Nothing that is not a regular file of this user is
/// opened.
fn open_append(path: &Path) -> Result<File, RecordError> {
    if regular_file(path)?.is_none() {
        return create_private(path);
    }
    OpenOptions::new()
        .read(true)
        .append(true)
        .open(path)
        .map_err(|source| RecordError::Io {
            path: path.to_owned(),
            source,
        })
}

/// Adds a whole line to a file opened by [`open_append`], and closes one
/// before it that a writer was cut off in.
fn add_line(file: &File, path: &Path, line: &[u8]) -> Result<(), RecordError> {
    line_file::End::of(file)
        .and_then(|end| end.add(file, line))
        .map_err(|source| RecordError::Io {
            path: path.to_owned(),
            source,
        })
}

/// Removes a file for good: cut to nothing first, so that its bytes are
/// not found under another name, then its name.
fn remove(path: &Path) -> Result<(), RecordError> {
    crate::writing::file(|| remove_uncounted(path))
}

fn remove_uncounted(path: &Path) -> Result<(), RecordError> {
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
///
/// The store alone, with no look at a seal: what holds where there is no
/// vault. The core does not decide by this any more (finding SF-3 of the
/// audit of 25 December 2026): it reads the level with its seal
/// (`crate::record_level::standing_in`) and keeps the user's choice with
/// one (`crate::record_level::save`). No production code outside this file
/// names this function: the source test in `crate::data_place` holds that
/// (finding SO-5 of the review of 25 December 2026).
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
    crate::instance::current().record(variable)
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

    #[test]
    fn a_header_and_a_seal_are_read_strictly() {
        let stream = Stream::Pane {
            profile: Some("a".repeat(32)),
            pane: 7,
        };
        let header = serde_json::to_vec(&stream.header()).unwrap();
        assert_eq!(header_from(&header), Some(stream));
        let isolation = serde_json::to_vec(&Stream::Isolation.header()).unwrap();
        assert_eq!(header_from(&isolation), Some(Stream::Isolation));
        for strange in [
            json!({"v": 1, "kind": "file", "pane": 1, "profile": "../x"}),
            json!({"v": 1, "kind": "file", "pane": 1, "profile": null, "more": 1}),
            json!({"v": 2, "kind": "seals"}),
            json!({"v": 1, "kind": "agent"}),
        ] {
            assert_eq!(header_from(&serde_json::to_vec(&strange).unwrap()), None);
        }
        let seal = br#"{"v":1,"kind":"seal","pane":3,"isolated":true,"time":5}   "#;
        assert_eq!(seal_from(seal), Some((3, true, 5)));
        assert_eq!(
            seal_from(br#"{"v":1,"kind":"seal","pane":3,"isolated":true}"#),
            None
        );
    }

    #[test]
    fn what_a_host_sends_is_cleaned_of_what_does_not_show() {
        assert_eq!(cleaned("ls -la"), "ls -la");
        assert_eq!(cleaned("a\u{1b}[31mred"), "a\\u{1b}[31mred");
        assert_eq!(cleaned("x\u{202e}y\u{2066}z"), "x\\u{202e}y\\u{2066}z");
        assert_eq!(cleaned("\u{7f}\u{9b}\u{200b}"), "\\u{7f}\\u{9b}\\u{200b}");
        assert_eq!(cleaned("a\nb\tc"), "a\\u{a}b\\u{9}c");
        assert_eq!(cleaned("ü € 日本"), "ü € 日本");
    }
}
