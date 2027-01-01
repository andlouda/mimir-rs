//! The hooks of Claude Code in its settings files: read whole, checked
//! against the documented shape, changed only when the user asks for it,
//! and written back without touching anything but the `hooks` member.
//!
//! Claude Code keeps its hooks in a settings file as
//! `hooks.<Event>`, an array of groups `{ "matcher"?, "hooks": [handler] }`;
//! a handler is `{ "type": "command" | "http" | "prompt" | "agent", ... }`
//! (<https://code.claude.com/docs/en/hooks>). Two files matter to Mimir:
//!
//! - Mimir's own file, `<data>/claude/settings.json`. Mimir makes it (the
//!   directory for its owner alone, the file 0600) and the user starts an
//!   agent with `claude --settings <file>` ([`settings_command`]). Mimir
//!   starts no agent itself; `~/.claude` stays untouched that way.
//! - The user's file, `~/.claude/settings.json`.
//!
//! Both paths are handed in; nothing here looks at `$HOME`.
//!
//! # Reading
//!
//! [`load`] reads a file as it is. A file that is not there holds no
//! hooks. One that is no JSON object, larger than [`MAX_FILE_BYTES`] or no
//! regular file is invalid: it is shown and never written over. A link (a
//! dotfile manager's) and a file of another user are shown and never
//! written. [`validate`] checks the hooks against the documented shape;
//! names and fields Mimir does not know are kept and marked, wrong types
//! are errors. [`rows`] lays everything out for a table, also what is not
//! Mimir's and what Mimir does not understand.
//!
//! # Writing
//!
//! Only [`save`] writes, and only the window calls it, on a click of the
//! user's. No tool of the control interface reads or changes hooks: an AI
//! must not give itself hooks that run with the user's rights. `save`
//!
//! 1. checks the new hooks ([`validate`]) and refuses any error,
//! 2. reads the file again and refuses if it is not what the page read,
//! 3. puts the new value in the place of the `hooks` member and leaves
//!    every other byte of the file as it was ([`replace_hooks`]; this
//!    `serde_json` keeps no order of keys, so the file is never written
//!    from a parsed value), and checks that the result parses to the old
//!    object with only `hooks` changed,
//! 4. writes the new file and a backup of the old one beside it
//!    ([`BACKUP_SUFFIX`], 0600) to temporary files and brings them to the
//!    disk; a backup that is there stays if the old file has entries of
//!    Mimir's, so that it is the file from before Mimir,
//! 5. writes one entry to the audit log, and gives up without changing a
//!    file if that fails,
//! 6. renames the backup and then the file into place. The file keeps its
//!    mode; a new one gets 0600. If that fails, a second entry says so
//!    ([`crate::audit::change`]).

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use mimir_proto::RecordLevel;
use serde_json::{json, Map, Value};

use crate::audit::change::{Intent, UsersChange};
use crate::audit::AuditSink;

mod recording;

pub use recording::{recording_gap, RecordingGap};

/// The most bytes a settings file may have. Larger is no settings file
/// this page reads or writes.
pub const MAX_FILE_BYTES: u64 = 1 << 20;
/// What the backup of a file that was written is called: its name and
/// this behind it.
pub const BACKUP_SUFFIX: &str = ".mimir-backup";
/// The name of the program Claude Code runs as Mimir's hook. It stands
/// beside the program `mimir`.
pub const HOOK_PROGRAM: &str = "mimir-hook";
/// The events of hooks as the documentation of Claude Code names them.
/// Another name is kept and marked as unknown to Mimir, not refused: Claude
/// Code may know more of them than this list.
pub const KNOWN_EVENTS: [&str; 12] = [
    "SessionStart",
    "SessionEnd",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "Notification",
    "Stop",
    "SubagentStart",
    "SubagentStop",
    "PreCompact",
];
/// The events Mimir's hook observes: everything that says what an agent
/// does and whether it waits for the user.
pub const RECOMMENDED_EVENTS: [&str; 11] = [
    "SessionStart",
    "SessionEnd",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "Notification",
    "Stop",
    "SubagentStart",
    "SubagentStop",
];
/// How long Claude Code waits for Mimir's hook, in seconds. The hook only
/// observes: it must never hold an agent up.
pub const RECOMMENDED_TIMEOUT: u64 = 5;
/// The kinds of handlers the documentation names.
pub const HANDLER_TYPES: [&str; 4] = ["command", "http", "prompt", "agent"];

/// The member of a settings file that holds the hooks.
pub(crate) const HOOKS: &str = "hooks";
/// The fields of a handler Mimir knows. Others are kept and marked.
const KNOWN_HANDLER_FIELDS: [&str; 12] = [
    "type",
    "command",
    "url",
    "timeout",
    "onFailure",
    "prompt",
    "model",
    "headers",
    "allowedEnvVars",
    "async",
    "statusMessage",
    "once",
];
/// The fields of a group.
const GROUP_FIELDS: [&str; 2] = ["matcher", HOOKS];

/// Where Mimir's own settings file for Claude Code is, in Mimir's data
/// directory.
pub fn mimir_settings_path(data_directory: &Path) -> PathBuf {
    data_directory.join("claude").join("settings.json")
}

/// Where the user's settings file of Claude Code is, in a home directory.
pub fn user_settings_path(home: &Path) -> PathBuf {
    home.join(".claude").join("settings.json")
}

/// Where Mimir's hook is: beside the program that runs, whose path the
/// caller knows.
pub fn hook_program_path(executable: &Path) -> Option<PathBuf> {
    executable
        .parent()
        .map(|directory| directory.join(HOOK_PROGRAM))
}

/// Whether a program can be run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramState {
    /// A regular file that may be run.
    Ready,
    /// There, but no regular file or not to be run.
    NotExecutable,
    /// Nothing at the path.
    Missing,
}

/// Whether the program at a path is there and can be run.
pub fn program_state(path: &Path) -> ProgramState {
    match fs::metadata(path) {
        Ok(found) if found.is_file() && found.mode() & 0o111 != 0 => ProgramState::Ready,
        Ok(_) => ProgramState::NotExecutable,
        Err(_) => ProgramState::Missing,
    }
}

/// A text as one word of the shell: as it is if it holds nothing the shell
/// reads, else in single quotes.
pub fn shell_word(text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-+,:@%=".contains(&byte));
    if plain {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// The command of Mimir's hook as it stands in a settings file: the path
/// of the program as one word of the shell, which runs it. An instance with
/// a name puts it behind the program, so that its entries are told from
/// those of another instance with the same program, and neither removes the
/// other's.
pub fn hook_command(program: &Path) -> String {
    let program = shell_word(&program.to_string_lossy());
    match crate::instance::current().name() {
        None => program,
        Some(name) => format!("{program} {} {name}", crate::instance::SWITCH),
    }
}

/// The command line that starts Claude Code with a settings file of its
/// own in addition to the user's.
pub fn settings_command(file: &Path) -> String {
    format!("claude --settings {}", shell_word(&file.to_string_lossy()))
}

/// What a settings file is, as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileState {
    /// Nothing at the path: no hooks.
    Missing,
    /// A JSON object.
    Valid,
    /// Something that is no settings file: shown, never written.
    Invalid(Invalid),
}

/// Why a file is no settings file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    /// Larger than [`MAX_FILE_BYTES`].
    TooLarge,
    /// No JSON; where the parser gave up.
    NotJson { line: usize, column: usize },
    /// JSON, but not an object.
    NotObject,
    /// A directory or anything else that is no regular file.
    NotRegularFile,
    /// The system would not let it be read, with its reason.
    Unreadable(String),
}

/// Why a file is shown and not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnly {
    /// The name is a symbolic link, as dotfile managers make them. What it
    /// leads to is the manager's.
    Link,
    /// The file or its directory belongs to another user.
    Foreign,
    /// Others can change the file, its directory or the one above it: they
    /// could take the hooks out again, or put in their own. Which of the
    /// three, and how Mimir knows.
    OpenToOthers(mimir_proto::OpenPlace),
}

/// Whether the file, or one made in its place, is the user's alone to
/// change (`crate::only_mine`, the one rule, on a host too).
fn others_in(path: &Path) -> io::Result<Option<ReadOnly>> {
    use crate::only_mine::{only_mine, Refused};
    Ok(match only_mine(path)? {
        Ok(()) => None,
        Err(Refused::Foreign) => Some(ReadOnly::Foreign),
        Err(Refused::OpenToOthers(place)) => Some(ReadOnly::OpenToOthers(place)),
    })
}

/// The bytes of a file as the page read them, to tell whether the file has
/// changed since.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Seen(Option<Vec<u8>>);

impl Seen {
    /// A file that was not there.
    pub fn missing() -> Self {
        Self(None)
    }

    /// A file with these bytes.
    pub fn bytes_of(bytes: Vec<u8>) -> Self {
        Self(Some(bytes))
    }

    /// What was read; `None` if there was no file.
    pub fn bytes(&self) -> Option<&[u8]> {
        self.0.as_deref()
    }
}

/// A settings file as it was read.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub path: PathBuf,
    pub state: FileState,
    pub read_only: Option<ReadOnly>,
    /// The bytes that were read, for [`save`].
    pub seen: Seen,
    /// The value of the `hooks` member, `Null` if there is none or the file
    /// is invalid.
    pub hooks: Value,
}

impl Loaded {
    /// Whether the file says that no hook of it runs
    /// ([`mimir_agents::Adapter::hooks_switched_off`]).
    pub fn switched_off(&self) -> bool {
        self.seen.bytes().is_some_and(|bytes| {
            mimir_agents::adapter(crate::remote_hooks::AGENT).hooks_switched_off(bytes)
        })
    }
}

impl Loaded {
    /// Whether [`save`] may write this file.
    pub fn writable(&self) -> bool {
        self.read_only.is_none() && !matches!(self.state, FileState::Invalid(_))
    }
}

/// The user id of this program.
fn own_user() -> u32 {
    rustix::process::getuid().as_raw()
}

/// Reads a settings file. Never fails: what went wrong is in the state.
pub fn load(path: &Path) -> Loaded {
    let mut loaded = Loaded {
        path: path.to_owned(),
        state: FileState::Missing,
        read_only: None,
        seen: Seen::missing(),
        hooks: Value::Null,
    };
    let named = match fs::symlink_metadata(path) {
        Ok(named) => named,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // Where others write, no file is made either.
            loaded.read_only = others_in(path).ok().flatten();
            return loaded;
        }
        Err(error) => {
            loaded.state = FileState::Invalid(Invalid::Unreadable(error.to_string()));
            return loaded;
        }
    };
    if named.file_type().is_symlink() {
        loaded.read_only = Some(ReadOnly::Link);
    }
    let (bytes, owner) = match read_file(path) {
        // A link that leads nowhere: no hooks, and still a link.
        Ok(None) => return loaded,
        Ok(Some(found)) => found,
        Err(invalid) => {
            loaded.state = FileState::Invalid(invalid);
            return loaded;
        }
    };
    if owner != own_user() && loaded.read_only.is_none() {
        loaded.read_only = Some(ReadOnly::Foreign);
    }
    if loaded.read_only.is_none() {
        // What cannot be looked at says no more here; writing refuses.
        loaded.read_only = others_in(path).ok().flatten();
    }
    loaded.state = match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(members)) => {
            loaded.hooks = members.get(HOOKS).cloned().unwrap_or(Value::Null);
            FileState::Valid
        }
        Ok(_) => FileState::Invalid(Invalid::NotObject),
        Err(error) => FileState::Invalid(Invalid::NotJson {
            line: error.line(),
            column: error.column(),
        }),
    };
    loaded.seen = Seen::bytes_of(bytes);
    loaded
}

/// The bytes of a regular file and its owner, following a link. `None` if
/// nothing is there.
fn read_file(path: &Path) -> Result<Option<(Vec<u8>, u32)>, Invalid> {
    let unreadable = |error: io::Error| Invalid::Unreadable(error.to_string());
    // Looked at before it is opened: a pipe in the place of the file would
    // keep the reader waiting.
    match fs::metadata(path) {
        Ok(found) if !found.is_file() => return Err(Invalid::NotRegularFile),
        Ok(found) if found.len() > MAX_FILE_BYTES => return Err(Invalid::TooLarge),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unreadable(error)),
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unreadable(error)),
    };
    let open = file.metadata().map_err(unreadable)?;
    if !open.is_file() {
        return Err(Invalid::NotRegularFile);
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Invalid::TooLarge);
    }
    Ok(Some((bytes, open.uid())))
}

/// Something about the hooks that does not match the documented shape, and
/// where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The event, if the finding is inside one.
    pub event: Option<String>,
    /// The place of the group in the event.
    pub group: Option<usize>,
    /// The place of the handler in the group.
    pub handler: Option<usize>,
    pub problem: Problem,
}

/// What does not match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// `hooks` is no object.
    HooksNotObject,
    /// An event is no array of groups.
    EventNotArray,
    /// A group is no object.
    GroupNotObject,
    /// A matcher is no text.
    MatcherNotString,
    /// A group has no `hooks`.
    HandlersMissing,
    /// The `hooks` of a group are no array.
    HandlersNotArray,
    /// A handler is no object.
    HandlerNotObject,
    /// A handler has no `type` that is a text.
    TypeMissing,
    /// A handler of the type `command` has no command.
    CommandMissing,
    /// A handler of the type `http` has no address.
    UrlMissing,
    /// A timeout that is no positive number.
    TimeoutInvalid,
    /// An event Mimir does not know. Kept, not an error.
    UnknownEvent,
    /// A type of handler Mimir does not know. Kept, not an error.
    UnknownType(String),
    /// A field Mimir does not know, of a group or a handler. Kept, not an
    /// error.
    UnknownField(String),
}

impl Problem {
    /// Whether it keeps the hooks from being written. What Mimir only does
    /// not know is no error.
    pub fn is_error(&self) -> bool {
        !matches!(
            self,
            Problem::UnknownEvent | Problem::UnknownType(_) | Problem::UnknownField(_)
        )
    }
}

/// Checks hooks against the documented shape. `Null` (no hooks) is fine.
pub fn validate(hooks: &Value) -> Vec<Finding> {
    let mut found = Vec::new();
    let finding = |event: Option<&str>, group, handler, problem| Finding {
        event: event.map(str::to_owned),
        group,
        handler,
        problem,
    };
    if hooks.is_null() {
        return found;
    }
    let Some(events) = hooks.as_object() else {
        found.push(finding(None, None, None, Problem::HooksNotObject));
        return found;
    };
    for (event, groups) in events {
        let at = Some(event.as_str());
        if !KNOWN_EVENTS.contains(&event.as_str()) {
            found.push(finding(at, None, None, Problem::UnknownEvent));
        }
        let Some(groups) = groups.as_array() else {
            found.push(finding(at, None, None, Problem::EventNotArray));
            continue;
        };
        for (place, group) in groups.iter().enumerate() {
            let group_at = Some(place);
            let Some(fields) = group.as_object() else {
                found.push(finding(at, group_at, None, Problem::GroupNotObject));
                continue;
            };
            if fields
                .get("matcher")
                .is_some_and(|matcher| !matcher.is_string())
            {
                found.push(finding(at, group_at, None, Problem::MatcherNotString));
            }
            for name in fields.keys() {
                if !GROUP_FIELDS.contains(&name.as_str()) {
                    let problem = Problem::UnknownField(name.clone());
                    found.push(finding(at, group_at, None, problem));
                }
            }
            let handlers = match fields.get(HOOKS) {
                None => {
                    found.push(finding(at, group_at, None, Problem::HandlersMissing));
                    continue;
                }
                Some(Value::Array(handlers)) => handlers,
                Some(_) => {
                    found.push(finding(at, group_at, None, Problem::HandlersNotArray));
                    continue;
                }
            };
            for (number, handler) in handlers.iter().enumerate() {
                let handler_at = Some(number);
                for problem in handler_problems(handler) {
                    found.push(finding(at, group_at, handler_at, problem));
                }
            }
        }
    }
    found
}

/// What does not match in one handler.
fn handler_problems(handler: &Value) -> Vec<Problem> {
    let Some(fields) = handler.as_object() else {
        return vec![Problem::HandlerNotObject];
    };
    let mut problems = Vec::new();
    let is_text = |name: &str| {
        fields
            .get(name)
            .and_then(Value::as_str)
            .is_some_and(|text| !text.trim().is_empty())
    };
    match fields.get("type").and_then(Value::as_str) {
        None => problems.push(Problem::TypeMissing),
        Some("command") if !is_text("command") => problems.push(Problem::CommandMissing),
        Some("http") if !is_text("url") => problems.push(Problem::UrlMissing),
        Some(kind) if !HANDLER_TYPES.contains(&kind) => {
            problems.push(Problem::UnknownType(kind.to_owned()))
        }
        Some(_) => {}
    }
    if let Some(timeout) = fields.get("timeout") {
        if !timeout.as_f64().is_some_and(|seconds| seconds > 0.) {
            problems.push(Problem::TimeoutInvalid);
        }
    }
    for name in fields.keys() {
        if !KNOWN_HANDLER_FIELDS.contains(&name.as_str()) {
            problems.push(Problem::UnknownField(name.clone()));
        }
    }
    problems
}

/// Whether any finding keeps the hooks from being written.
pub fn has_errors(findings: &[Finding]) -> bool {
    findings.iter().any(|finding| finding.problem.is_error())
}

/// One line of the table of hooks: a handler with the matcher of its
/// group. What has no place in a column stands in `other`, as compact JSON,
/// so that nothing of the file is left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRow {
    pub event: String,
    /// The place of the group in the event; `None` for an event that is no
    /// array.
    pub group: Option<usize>,
    /// The place of the handler in its group; `None` for a group that has
    /// none to show.
    pub handler: Option<usize>,
    pub matcher: Option<String>,
    pub kind: Option<String>,
    /// The command, the address or the prompt, as the type says.
    pub target: Option<String>,
    /// The timeout in seconds, as written.
    pub timeout: Option<String>,
    /// Every other field, as compact JSON; empty if there is none.
    pub other: String,
}

impl HookRow {
    fn bare(event: &str, group: Option<usize>, other: &Value) -> Self {
        Self {
            event: event.to_owned(),
            group,
            handler: None,
            matcher: None,
            kind: None,
            target: None,
            timeout: None,
            other: compact(other),
        }
    }

    /// Whether the row is one handler that [`edit_handler`] and
    /// [`remove_handler`] can address.
    pub fn is_handler(&self) -> bool {
        self.group.is_some() && self.handler.is_some()
    }
}

/// A value as compact JSON.
pub fn compact(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// Which field holds what a handler of a type runs or calls.
pub fn target_field(kind: Option<&str>) -> Option<&'static str> {
    match kind {
        Some("command") => Some("command"),
        Some("http") => Some("url"),
        Some("prompt" | "agent") => Some("prompt"),
        _ => None,
    }
}

/// Every hook as a row of a table, in the order of the file as this
/// `serde_json` gives it (events by name), and everything that is no hook
/// as a row of its own.
pub fn rows(hooks: &Value) -> Vec<HookRow> {
    let mut rows = Vec::new();
    if hooks.is_null() {
        return rows;
    }
    let Some(events) = hooks.as_object() else {
        rows.push(HookRow::bare("", None, hooks));
        return rows;
    };
    for (event, groups) in events {
        let Some(groups) = groups.as_array() else {
            rows.push(HookRow::bare(event, None, groups));
            continue;
        };
        for (place, group) in groups.iter().enumerate() {
            let Some(fields) = group.as_object() else {
                rows.push(HookRow::bare(event, Some(place), group));
                continue;
            };
            let matcher = fields
                .get("matcher")
                .and_then(Value::as_str)
                .map(str::to_owned);
            // What the group has besides a matcher that is a text and its
            // handlers.
            let mut group_other = Map::new();
            for (name, value) in fields {
                let shown = (name == "matcher" && value.is_string())
                    || (name == HOOKS && value.as_array().is_some_and(|all| !all.is_empty()));
                if !shown {
                    group_other.insert(name.clone(), value.clone());
                }
            }
            let handlers = fields
                .get(HOOKS)
                .and_then(Value::as_array)
                .filter(|all| !all.is_empty());
            let Some(handlers) = handlers else {
                rows.push(HookRow {
                    matcher,
                    ..HookRow::bare(event, Some(place), &Value::Object(group_other))
                });
                continue;
            };
            for (number, handler) in handlers.iter().enumerate() {
                rows.push(handler_row(
                    event,
                    place,
                    number,
                    matcher.clone(),
                    &group_other,
                    handler,
                ));
            }
        }
    }
    rows
}

/// The row of one handler.
fn handler_row(
    event: &str,
    group: usize,
    handler: usize,
    matcher: Option<String>,
    group_other: &Map<String, Value>,
    value: &Value,
) -> HookRow {
    let mut row = HookRow {
        event: event.to_owned(),
        group: Some(group),
        handler: Some(handler),
        matcher,
        kind: None,
        target: None,
        timeout: None,
        other: String::new(),
    };
    let Some(fields) = value.as_object() else {
        row.other = compact(value);
        return row;
    };
    row.kind = fields
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let target = target_field(row.kind.as_deref());
    row.target = target
        .and_then(|name| fields.get(name))
        .and_then(Value::as_str)
        .map(str::to_owned);
    row.timeout = fields
        .get("timeout")
        .filter(|timeout| timeout.is_number())
        .map(Value::to_string);
    let mut other = group_other.clone();
    for (name, field) in fields {
        let shown = (name == "type" && field.is_string())
            || (Some(name.as_str()) == target && field.is_string())
            || (name == "timeout" && field.is_number());
        if !shown {
            other.insert(name.clone(), field.clone());
        }
    }
    if !other.is_empty() {
        row.other = compact(&Value::Object(other));
    }
    row
}

/// Why a change to the hooks could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditError {
    /// The hooks, the event or the group do not have the documented shape
    /// there, so Mimir does not change them.
    NotEditable,
    /// No such hook (any more).
    NoSuchHook,
    /// The command or the address is empty.
    TargetEmpty,
    /// The timeout is no positive number of seconds.
    TimeoutInvalid,
    /// An event without a name.
    EventEmpty,
}

/// What the user typed for a handler.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HandlerEdit {
    /// The matcher; empty for none.
    pub matcher: String,
    /// The command, the address or the prompt.
    pub target: String,
    /// The timeout in seconds; empty for none.
    pub timeout: String,
}

/// The kind of a new handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewKind {
    Command,
    Http,
}

impl NewKind {
    /// How the type is written.
    pub fn word(self) -> &'static str {
        match self {
            NewKind::Command => "command",
            NewKind::Http => "http",
        }
    }
}

/// A timeout as typed: none for an empty text, else a positive number.
fn parse_timeout(text: &str) -> Result<Option<Value>, EditError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if let Ok(seconds) = text.parse::<u64>() {
        return if seconds > 0 {
            Ok(Some(Value::from(seconds)))
        } else {
            Err(EditError::TimeoutInvalid)
        };
    }
    match text.parse::<f64>() {
        Ok(seconds) if seconds.is_finite() && seconds > 0. => serde_json::Number::from_f64(seconds)
            .map(|number| Some(Value::Number(number)))
            .ok_or(EditError::TimeoutInvalid),
        _ => Err(EditError::TimeoutInvalid),
    }
}

/// A matcher as typed: none for an empty text.
fn parse_matcher(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The events of hooks to change, made an object if there were no hooks.
fn events_mut(hooks: &mut Value) -> Result<&mut Map<String, Value>, EditError> {
    if hooks.is_null() {
        *hooks = Value::Object(Map::new());
    }
    hooks.as_object_mut().ok_or(EditError::NotEditable)
}

/// The groups of an event to change.
fn groups_mut<'a>(hooks: &'a mut Value, event: &str) -> Result<&'a mut Vec<Value>, EditError> {
    hooks
        .as_object_mut()
        .ok_or(EditError::NotEditable)?
        .get_mut(event)
        .ok_or(EditError::NoSuchHook)?
        .as_array_mut()
        .ok_or(EditError::NotEditable)
}

/// The hooks with one handler changed as the user typed it. The new
/// matcher is the group's: where the group holds more handlers than this
/// one, the handler moves to a new group of its own at the end of the
/// event, so that no other handler changes.
pub fn edit_handler(
    hooks: &Value,
    event: &str,
    group: usize,
    handler: usize,
    edit: &HandlerEdit,
) -> Result<Value, EditError> {
    let target = edit.target.trim();
    if target.is_empty() {
        return Err(EditError::TargetEmpty);
    }
    let timeout = parse_timeout(&edit.timeout)?;
    let matcher = parse_matcher(&edit.matcher);
    let mut new = hooks.clone();
    let groups = groups_mut(&mut new, event)?;
    let fields = groups
        .get_mut(group)
        .ok_or(EditError::NoSuchHook)?
        .as_object_mut()
        .ok_or(EditError::NotEditable)?;
    let old_matcher = fields.get("matcher").cloned();
    let handlers = fields
        .get_mut(HOOKS)
        .and_then(Value::as_array_mut)
        .ok_or(EditError::NotEditable)?;
    let count = handlers.len();
    let own = handlers
        .get_mut(handler)
        .ok_or(EditError::NoSuchHook)?
        .as_object_mut()
        .ok_or(EditError::NotEditable)?;
    let kind = own.get("type").and_then(Value::as_str).map(str::to_owned);
    let field = target_field(kind.as_deref()).ok_or(EditError::NotEditable)?;
    own.insert(field.to_owned(), Value::String(target.to_owned()));
    match timeout {
        Some(seconds) => {
            own.insert("timeout".to_owned(), seconds);
        }
        None => {
            own.remove("timeout");
        }
    }
    let unchanged = match (&old_matcher, &matcher) {
        (None, None) => true,
        (Some(Value::String(old)), Some(typed)) => old == typed,
        _ => false,
    };
    if unchanged {
        return Ok(new);
    }
    if count == 1 {
        match matcher {
            Some(matcher) => {
                fields.insert("matcher".to_owned(), Value::String(matcher));
            }
            None => {
                fields.remove("matcher");
            }
        }
        return Ok(new);
    }
    // The others keep their matcher: this one goes to a group of its own.
    let moved = handlers.remove(handler);
    let mut alone = Map::new();
    if let Some(matcher) = matcher {
        alone.insert("matcher".to_owned(), Value::String(matcher));
    }
    alone.insert(HOOKS.to_owned(), Value::Array(vec![moved]));
    groups.push(Value::Object(alone));
    Ok(new)
}

/// The hooks without one handler. A group that is left without handlers
/// goes, and an event that is left without groups.
pub fn remove_handler(
    hooks: &Value,
    event: &str,
    group: usize,
    handler: usize,
) -> Result<Value, EditError> {
    let mut new = hooks.clone();
    let groups = groups_mut(&mut new, event)?;
    let handlers = groups
        .get_mut(group)
        .ok_or(EditError::NoSuchHook)?
        .get_mut(HOOKS)
        .and_then(Value::as_array_mut)
        .ok_or(EditError::NotEditable)?;
    if handler >= handlers.len() {
        return Err(EditError::NoSuchHook);
    }
    handlers.remove(handler);
    if handlers.is_empty() {
        groups.remove(group);
    }
    if groups.is_empty() {
        if let Some(events) = new.as_object_mut() {
            events.remove(event);
        }
    }
    Ok(new)
}

/// The hooks with a new handler in a new group at the end of its event.
pub fn add_handler(
    hooks: &Value,
    event: &str,
    kind: NewKind,
    edit: &HandlerEdit,
) -> Result<Value, EditError> {
    let event = event.trim();
    if event.is_empty() {
        return Err(EditError::EventEmpty);
    }
    let target = edit.target.trim();
    if target.is_empty() {
        return Err(EditError::TargetEmpty);
    }
    let timeout = parse_timeout(&edit.timeout)?;
    let mut handler = Map::new();
    handler.insert("type".to_owned(), Value::from(kind.word()));
    let field = target_field(Some(kind.word())).ok_or(EditError::NotEditable)?;
    handler.insert(field.to_owned(), Value::from(target));
    if let Some(seconds) = timeout {
        handler.insert("timeout".to_owned(), seconds);
    }
    let mut group = Map::new();
    if let Some(matcher) = parse_matcher(&edit.matcher) {
        group.insert("matcher".to_owned(), Value::String(matcher));
    }
    group.insert(HOOKS.to_owned(), Value::Array(vec![Value::Object(handler)]));
    let mut new = hooks.clone();
    let groups = events_mut(&mut new)?
        .entry(event.to_owned())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or(EditError::NotEditable)?;
    groups.push(Value::Object(group));
    Ok(new)
}

/// Mimir's handler for an event: its hook, as a command, with a short
/// timeout. No `onFailure`: the hook observes and never blocks an agent.
pub fn recommended_handler(command: &str) -> Value {
    json!({
        "type": "command",
        "command": command,
        "timeout": RECOMMENDED_TIMEOUT,
    })
}

/// Whether a handler is Mimir's: a command with exactly this text.
fn is_own(handler: &Value, command: &str) -> bool {
    handler.get("type").and_then(Value::as_str) == Some("command")
        && handler.get("command").and_then(Value::as_str) == Some(command)
}

/// Whether a group runs for everything of its event: no matcher, an empty
/// one or `*`.
fn covers_all(group: &Value) -> bool {
    match group.get("matcher") {
        None => true,
        Some(Value::String(matcher)) => matcher.is_empty() || matcher == "*",
        Some(_) => false,
    }
}

/// Whether Mimir's hook runs for everything of an event.
pub fn is_on(hooks: &Value, event: &str, command: &str) -> bool {
    hooks
        .get(event)
        .and_then(Value::as_array)
        .is_some_and(|groups| {
            groups.iter().any(|group| {
                covers_all(group)
                    && group
                        .get(HOOKS)
                        .and_then(Value::as_array)
                        .is_some_and(|handlers| handlers.iter().any(|one| is_own(one, command)))
            })
        })
}

/// For every recommended event whether Mimir's hook is on there.
pub fn status(hooks: &Value, command: &str) -> Vec<(&'static str, bool)> {
    RECOMMENDED_EVENTS
        .iter()
        .map(|event| (*event, is_on(hooks, event, command)))
        .collect()
}

/// The hooks with Mimir's hook added where it is missing, in a group of
/// its own at the end of each such event. Nothing else changes, and what
/// is on already is not added again.
pub fn add_recommended(hooks: &Value, command: &str) -> Result<Value, EditError> {
    let mut new = hooks.clone();
    for event in RECOMMENDED_EVENTS {
        if is_on(&new, event, command) {
            continue;
        }
        let groups = events_mut(&mut new)?
            .entry(event.to_owned())
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or(EditError::NotEditable)?;
        groups.push(json!({ "hooks": [recommended_handler(command)] }));
    }
    Ok(new)
}

/// The hooks without Mimir's hook: every handler that is a command with
/// exactly this text goes, in every event. A group goes only if Mimir's
/// handlers were all it had, an event only if such groups were all it
/// had. Nothing else changes.
pub fn remove_recommended(hooks: &Value, command: &str) -> Value {
    remove_handlers(hooks, |handler| is_own(handler, command))
}

/// The hooks without every handler `is_own` says is Mimir's, in every
/// event. A group goes only if such handlers were all it had, an event only
/// if such groups were all it had. Nothing else changes.
pub(crate) fn remove_handlers(hooks: &Value, is_own: impl Fn(&Value) -> bool) -> Value {
    let mut new = hooks.clone();
    let Some(events) = new.as_object_mut() else {
        return new;
    };
    let mut emptied = Vec::new();
    for (event, groups) in events.iter_mut() {
        let Some(groups) = groups.as_array_mut() else {
            continue;
        };
        let mut removed_any = false;
        groups.retain_mut(|group| {
            let Some(handlers) = group.get_mut(HOOKS).and_then(Value::as_array_mut) else {
                return true;
            };
            let before = handlers.len();
            handlers.retain(|handler| !is_own(handler));
            let removed = handlers.len() != before;
            removed_any |= removed;
            !(removed && handlers.is_empty())
        });
        if removed_any && groups.is_empty() {
            emptied.push(event.clone());
        }
    }
    for event in emptied {
        events.remove(&event);
    }
    new
}

/// Whose file is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Which {
    /// Mimir's own file.
    Mimir,
    /// The user's `~/.claude/settings.json`.
    User,
}

/// What the user did that writes the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Saved hooks they edited.
    Written,
    /// Set up Mimir's recommended hooks.
    RecommendedOn,
    /// Removed Mimir's recommended hooks.
    RecommendedOff,
    /// Set up Mimir's checking hook and its rules for permissions.
    CheckingOn,
    /// Removed them.
    CheckingOff,
}

/// The word of the audit log for a write: one of
/// [`crate::audit::HOOK_ACTIONS`], or of [`crate::audit::CHECK_ACTIONS`]
/// for the checking hook.
pub fn action(which: Which, change: Change) -> &'static str {
    as_logged(which, change).word()
}

/// A write as the log tells of it: with a second entry if it fails.
fn as_logged(which: Which, change: Change) -> UsersChange {
    match (which, change) {
        (Which::User, Change::Written) => UsersChange::HooksUserWritten,
        (Which::Mimir, Change::Written) => UsersChange::HooksMimirWritten,
        (Which::User, Change::RecommendedOn) => UsersChange::HooksUserRecommendedOn,
        (Which::User, Change::RecommendedOff) => UsersChange::HooksUserRecommendedOff,
        (Which::Mimir, Change::RecommendedOn) => UsersChange::HooksMimirRecommendedOn,
        (Which::Mimir, Change::RecommendedOff) => UsersChange::HooksMimirRecommendedOff,
        (Which::User, Change::CheckingOn) => UsersChange::HooksUserCheckingOn,
        (Which::User, Change::CheckingOff) => UsersChange::HooksUserCheckingOff,
        (Which::Mimir, Change::CheckingOn) => UsersChange::HooksMimirCheckingOn,
        (Which::Mimir, Change::CheckingOff) => UsersChange::HooksMimirCheckingOff,
    }
}

/// The entry of the log for what the user asked for.
fn intent(request: Request) -> Intent {
    Intent::new(as_logged(request.which, request.change)).at(request.time)
}

/// The command of Mimir's recording hook on this machine ("Aufzeichnung
/// der Agenten"): `mimir-hook` with the word `record` and the level, by
/// its absolute path. `None` for `RecordLevel::Off`: nothing is written.
pub fn record_command(program: &Path, level: RecordLevel) -> Option<String> {
    (level != RecordLevel::Off)
        .then(|| format!("{} record {}", hook_command(program), level.word()))
}

/// Whether a handler is Mimir's recording hook for this program, at any
/// level.
fn is_own_record(handler: &Value, program: &Path) -> bool {
    let prefix = format!("{} record ", hook_command(program));
    handler.get("type").and_then(Value::as_str) == Some("command")
        && handler
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| command.starts_with(&prefix))
}

/// The level of Mimir's recording hook in the hooks: the level its entries
/// name, if every event of that level has one in a group for everything;
/// `None` if there is none or it is not whole.
pub fn recorded_level(hooks: &Value, program: &Path) -> Option<RecordLevel> {
    [RecordLevel::Prompts, RecordLevel::Actions]
        .into_iter()
        .find(|level| {
            let Some(command) = record_command(program, *level) else {
                return false;
            };
            crate::record::events_for(*level)
                .into_iter()
                .all(|event| is_on(hooks, event, &command))
        })
}

/// The hooks with Mimir's recording hook at this level: every recording
/// entry of Mimir's goes first (another level, say), then each event of the
/// level gets one in a group of its own at its end. At `RecordLevel::Off`
/// only the old entries go. Nothing else changes.
pub fn add_recording(
    hooks: &Value,
    program: &Path,
    level: RecordLevel,
) -> Result<Value, EditError> {
    let mut new = remove_recording(hooks, program);
    let Some(command) = record_command(program, level) else {
        return Ok(new);
    };
    if new.is_null() {
        new = Value::Object(Map::new());
    }
    for event in crate::record::events_for(level) {
        events_mut(&mut new)?
            .entry(event.to_owned())
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or(EditError::NotEditable)?
            .push(json!({ "hooks": [recommended_handler(&command)] }));
    }
    Ok(new)
}

/// The hooks without Mimir's recording hook, at any level, by the rules of
/// [`remove_recommended`].
pub fn remove_recording(hooks: &Value, program: &Path) -> Value {
    remove_handlers(hooks, |handler| is_own_record(handler, program))
}

/// The name `$0` of the shell of the checking hook on this machine.
const CHECK_NAME: &str = "mimir-hook-check";

/// The command of Mimir's checking hook on this machine: `mimir-hook`
/// with the word `check`, by its absolute path, behind the shell of an
/// entry that holds ([`crate::guard::hold_check_shell`]; `docs/SPEC.md`,
/// "Mimir fragt im eigenen Fenster: halten statt fragen"): in a pane of
/// Mimir a question of the hook goes to Mimir's window and never into the
/// terminal, and a `mimir-hook` that is gone or does not end as it must is a
/// denial there, and a question of Claude Code anywhere else.
///
/// Where the shell that holds cannot be made from the one that asks (its
/// places were changed without it), the command is the one that asks: never
/// one that holds with the deadline of one that asks.
pub fn check_command(program: &Path) -> String {
    let prefix = crate::guard::hold_check_prefix(CHECK_NAME)
        .unwrap_or_else(|| crate::guard::check_prefix(CHECK_NAME));
    format!("{prefix}{}", old_check_command(program))
}

/// The command of the checking hook on this machine until 1 January 2027,
/// behind the shell that asks ([`crate::guard::CHECK_SHELL`]): Claude Code
/// asked in the terminal of the pane. A removal still takes it; it does not
/// count as the checking hook of today, and a setup writes it anew.
pub fn asking_check_command(program: &Path) -> String {
    format!(
        "{}{}",
        crate::guard::check_prefix(CHECK_NAME),
        old_check_command(program)
    )
}

/// Whether a command of the checking hook is behind the shell of an entry
/// that holds, whatever checker follows: such an entry needs the longer
/// timeout ([`crate::guard::HOLD_HOOK_TIMEOUT`]).
pub fn holds(command: &str) -> bool {
    crate::guard::hold_check_shell()
        .is_some_and(|shell| command.starts_with(&format!("/bin/sh -c {} ", shell_word(&shell))))
}

/// [`check_command`] with the bar list behind it where the hook of this
/// machine decides nothing else ([`crate::bar_sets::LocalMode`]): one word
/// ([`mimir_judge::bar::to_word`]), as in the entry on a host, so that the
/// list holds while Mimir is away. `None` for a list the word cannot hold
/// whole: no entry is written for it, and never one with a shorter list.
pub fn check_command_with(program: &Path, bar: Option<&[Vec<String>]>) -> Option<String> {
    let command = check_command(program);
    Some(match bar {
        Some(bar) => format!("{command} {}", shell_word(&mimir_judge::bar::to_word(bar)?)),
        None => command,
    })
}

/// A command of the checking hook without the bar list behind it.
fn without_bar(command: &str) -> &str {
    match command.rsplit_once(' ') {
        Some((before, last))
            if last
                .trim_matches('\'')
                .starts_with(mimir_judge::bar::WORD_START) =>
        {
            before
        }
        _ => command,
    }
}

/// The command of the checking hook on this machine until 22 December
/// 2026, without the shell around it: a `mimir-hook` that was gone let the
/// call go on. A removal still takes it; it never counts as checking.
pub fn old_check_command(program: &Path) -> String {
    format!("{} check", hook_command(program))
}

/// The command of the checking hook on this machine behind the shell
/// without its deadline ([`crate::guard::PREVIOUS_CHECK_SHELL`]): a
/// `mimir-hook` that hung let the call go on once Claude Code killed it. A
/// removal still takes it; it never counts as checking.
pub fn previous_check_command(program: &Path) -> String {
    format!(
        "{}{}",
        crate::guard::previous_check_prefix(CHECK_NAME),
        old_check_command(program)
    )
}

/// Mimir's checking handler: its command with the timeout of
/// [`crate::guard::HOOK_TIMEOUT`], well above the deadline of the shell
/// around the checker. No `onFailure` (`docs/BLOCKED.md`, "Hooks prüfen
/// (PreToolUse)", point 4).
pub fn checking_handler(command: &str) -> Value {
    json!({
        "type": "command",
        "command": command,
        "timeout": checker_timeout(command),
    })
}

/// The timeout of a checking entry with this command, in seconds: that of an
/// entry that holds ([`crate::guard::HOLD_HOOK_TIMEOUT`]) where its shell is
/// the one that holds ([`holds`]), else [`crate::guard::HOOK_TIMEOUT`].
pub fn checker_timeout(command: &str) -> u64 {
    if holds(command) {
        crate::guard::HOLD_HOOK_TIMEOUT
    } else {
        crate::guard::HOOK_TIMEOUT
    }
}

/// Whether a checking handler gives the shell around the checker the time
/// to answer before Claude Code kills it (and lets the call go on): no
/// timeout (Claude Code's default of 600 seconds) or one of at least what
/// its command needs ([`checker_timeout`]). A handler with less does not
/// count as checking; a setup writes it anew.
pub fn gives_the_checker_time(handler: &Value) -> bool {
    let command = handler.get("command").and_then(Value::as_str);
    gives_time(handler, checker_timeout(command.unwrap_or_default()))
}

/// Whether a handler may run for at least so many seconds.
pub(crate) fn gives_time(handler: &Value, least: u64) -> bool {
    match handler.get("timeout") {
        None => true,
        Some(timeout) => timeout
            .as_f64()
            .is_some_and(|seconds| seconds >= least as f64),
    }
}

/// Whether Mimir's checking hook with this command is in the hooks, in a
/// group of `PreToolUse` with exactly the matcher of [`crate::guard`], with
/// a timeout that gives it time ([`gives_the_checker_time`]).
pub fn is_checking_on(hooks: &Value, command: &str) -> bool {
    is_checking_by(hooks, |handler| is_own(handler, command))
}

/// The same, whatever bar list the entry has behind the command: it is set
/// up, but maybe for another mode than the one that holds.
pub fn is_checking_on_with_any_bar(hooks: &Value, command: &str) -> bool {
    is_checking_by(hooks, |handler| is_own_with_any_bar(handler, command))
}

/// Whether a handler has this command, with any bar list behind it or none.
fn is_own_with_any_bar(handler: &Value, command: &str) -> bool {
    handler.get("type").and_then(Value::as_str) == Some("command")
        && handler
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|own| without_bar(own) == without_bar(command))
}

fn is_checking_by(hooks: &Value, own: impl Fn(&Value) -> bool) -> bool {
    hooks
        .get("PreToolUse")
        .and_then(Value::as_array)
        .is_some_and(|groups| {
            groups.iter().any(|group| {
                group.get("matcher").and_then(Value::as_str) == Some(crate::guard::MATCHER)
                    && group
                        .get(HOOKS)
                        .and_then(Value::as_array)
                        .is_some_and(|handlers| {
                            handlers.iter().any(|one| {
                                own(one)
                                    && gives_the_checker_time(one)
                                    && is_plain_checking_handler(one)
                            })
                        })
            })
        })
}

/// The hooks with Mimir's checking hook (this command) in a group of its
/// own at the end of `PreToolUse`, once; a handler with exactly this
/// command anywhere else goes first. Nothing else changes.
pub fn add_checking(hooks: &Value, command: &str) -> Result<Value, EditError> {
    let mut new = remove_checking(hooks, command);
    if new.is_null() {
        new = Value::Object(Map::new());
    }
    events_mut(&mut new)?
        .entry("PreToolUse".to_owned())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or(EditError::NotEditable)?
        .push(json!({
            "matcher": crate::guard::MATCHER,
            "hooks": [checking_handler(command)],
        }));
    Ok(new)
}

/// The hooks without Mimir's checking hook (every handler with exactly
/// this command, and with the same command in its older forms: without
/// the shell around it, and behind each shell of before
/// ([`crate::guard::former_check_prefixes`])), with any bar list behind it or
/// none, by the rules of [`remove_recommended`].
pub fn remove_checking(hooks: &Value, command: &str) -> Value {
    let command = without_bar(command);
    let mut forms = vec![command.to_owned()];
    // The checker behind whichever of today's two shells the command has:
    // the one that holds, or the one that asks.
    let asking = crate::guard::check_prefix(CHECK_NAME);
    let holding = crate::guard::hold_check_prefix(CHECK_NAME);
    let bare = holding
        .as_deref()
        .and_then(|prefix| command.strip_prefix(prefix))
        .or_else(|| command.strip_prefix(asking.as_str()));
    if let Some(bare) = bare {
        forms.push(bare.to_owned());
        forms.push(format!("{asking}{bare}"));
        forms.extend(holding.iter().map(|prefix| format!("{prefix}{bare}")));
        forms.extend(
            crate::guard::former_check_prefixes(CHECK_NAME)
                .iter()
                .map(|prefix| format!("{prefix}{bare}")),
        );
    }
    remove_handlers(hooks, |handler| {
        forms.iter().any(|form| is_own_with_any_bar(handler, form))
    })
}

/// Whether a checking handler has nothing but its type, its command and its
/// timeout, as Mimir writes it ([`checking_handler`]). Another member can
/// take its word away (a hook that runs in the background decides nothing),
/// so such an entry does not count as checking; a setup writes it anew.
pub fn is_plain_checking_handler(handler: &Value) -> bool {
    handler.as_object().is_some_and(|members| {
        members
            .keys()
            .all(|name| matches!(name.as_str(), "type" | "command" | "timeout"))
    })
}

/// Sets Mimir's checking hook up in the file at `path` (`on`), with the
/// rules of `permissions.deny` of [`crate::guard::DENY_RULES`], or takes
/// both out again; on the user's action, as [`save`] writes. `seen` is
/// what the page read of the file.
///
/// Taking out gives the file back byte for byte when the backup beside it
/// is exactly what the file is to be (the backup the setup left);
/// otherwise only the two members change.
pub fn save_checking(
    path: &Path,
    seen: &Seen,
    on: bool,
    command: &str,
    request: Request,
    audit: &dyn AuditSink,
) -> Result<Saved, SaveError> {
    let named = to_be_written(path)?;
    let current = read_file(path)
        .map_err(SaveError::FileInvalid)?
        .map(|(bytes, _)| bytes);
    if current.as_deref() != seen.bytes() {
        return Err(SaveError::Changed);
    }
    let object = match &current {
        Some(bytes) => match serde_json::from_slice::<Value>(bytes) {
            Ok(Value::Object(object)) => object,
            Ok(_) => return Err(SaveError::FileInvalid(Invalid::NotObject)),
            Err(error) => {
                return Err(SaveError::FileInvalid(Invalid::NotJson {
                    line: error.line(),
                    column: error.column(),
                }))
            }
        },
        None => Map::new(),
    };
    let hooks = object.get(HOOKS).cloned().unwrap_or(Value::Null);
    let permissions = object.get(PERMISSIONS).cloned().unwrap_or(Value::Null);
    let (new_hooks, new_permissions) = if on {
        let hooks = add_checking(&hooks, command).map_err(|_| SaveError::Ambiguous)?;
        let permissions =
            crate::guard::add_deny_rules(&permissions).map_err(|_| SaveError::Ambiguous)?;
        (hooks, permissions)
    } else {
        let without = remove_checking(&hooks, command);
        // The rules for permissions go only with Mimir's checking hook, so
        // that rules the user wrote before stay where Mimir never checked;
        // and of the rules that equal Mimir's, one that stood in the file
        // before Mimir (the backup beside it) stays as well, and where
        // nobody can say whose they are every one does (finding M1 of the
        // audit of 25 December 2026; `crate::guard::remove_own_deny_rules`).
        let permissions = if without != hooks {
            let backup = fs::read(backup_path(path));
            let made_here = || current.as_deref() == fresh_with(&hooks, &permissions).as_deref();
            // Mimir's rules come only with its checking entry: a backup
            // without one is from before them.
            let checks = |file: &[u8]| match serde_json::from_slice::<Value>(file) {
                Ok(Value::Object(old)) => {
                    let old = old.get(HOOKS).cloned().unwrap_or(Value::Null);
                    remove_checking(&old, command) != old
                }
                _ => false,
            };
            let before = match &backup {
                Ok(backup) if !checks(backup) => crate::guard::RulesBefore::File(backup),
                Ok(_) if made_here() => crate::guard::RulesBefore::NoFile,
                Err(failure) if failure.kind() == std::io::ErrorKind::NotFound && made_here() => {
                    crate::guard::RulesBefore::NoFile
                }
                _ => crate::guard::RulesBefore::NotKnown,
            };
            crate::guard::remove_own_deny_rules(&permissions, before).permissions
        } else {
            permissions.clone()
        };
        (without, permissions)
    };
    let errors: Vec<Finding> = validate(&new_hooks)
        .into_iter()
        .filter(|finding| finding.problem.is_error())
        .collect();
    if !errors.is_empty() {
        return Err(SaveError::Invalid(errors));
    }
    let mut expected = object.clone();
    for (key, value) in [(HOOKS, &new_hooks), (PERMISSIONS, &new_permissions)] {
        if is_empty(value) {
            expected.remove(key);
        } else {
            expected.insert(key.to_owned(), value.clone());
        }
    }
    if expected == object {
        return Ok(Saved::Unchanged);
    }
    // The backup the setup left, if it is exactly what is to be: given
    // back byte for byte.
    let restored = if on {
        None
    } else {
        fs::read(backup_path(path)).ok().filter(|backup| {
            matches!(
                serde_json::from_slice::<Value>(backup),
                Ok(Value::Object(ref old)) if *old == expected
            )
        })
    };
    // A file Mimir made for its entries alone goes again with them.
    let made_by_mimir = !on
        && expected.is_empty()
        && current.as_deref() == fresh_with(&hooks, &permissions).as_deref();
    let content = match (&restored, &current) {
        _ if made_by_mimir => None,
        (Some(backup), _) => Some(backup.clone()),
        (None, Some(bytes)) => replace_hooks_and_permissions(bytes, &new_hooks, &new_permissions)?,
        (None, None) => fresh_with(&new_hooks, &new_permissions),
    };
    if content.is_none() && !made_by_mimir {
        return Ok(Saved::Unchanged);
    }
    let mode = named.as_ref().map_or(0o600, |named| named.mode() & 0o777);
    let intent = intent(request);
    let Some(content) = content else {
        // Nothing is changed that the log does not know of.
        intent
            .carry_out(audit, || crate::writing::file(|| fs::remove_file(path)))
            .map_err(|_| SaveError::Audit)??;
        return Ok(Saved::Written);
    };
    write(path, current.as_deref(), &content, mode, intent, audit)?;
    Ok(Saved::Written)
}

/// What [`save`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    /// The file was written, its backup beside it.
    Written,
    /// The hooks were as they are to be: nothing was written and nothing
    /// was logged.
    Unchanged,
}

/// Why [`save`] wrote nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SaveError {
    /// The new hooks do not have the documented shape.
    #[error("the hooks do not have the documented shape")]
    Invalid(Vec<Finding>),
    /// The file is shown and never written.
    #[error("the file is not written by Mimir")]
    ReadOnly(ReadOnly),
    /// The file is no settings file.
    #[error("the file is no settings file")]
    FileInvalid(Invalid),
    /// The file changed since it was read.
    #[error("the file changed since it was read")]
    Changed,
    /// Mimir does not understand the file well enough to change only its
    /// hooks: several `hooks` members, or a result that would differ in
    /// more than the hooks.
    #[error("only the hooks of the file could not be changed")]
    Ambiguous,
    /// The entry of the audit log could not be written.
    #[error("the audit log cannot be written")]
    Audit,
    /// The system refused, with its reason.
    #[error("{0}")]
    Io(String),
}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        SaveError::Io(error.to_string())
    }
}

/// Whether hooks are none at all: no member, `null` or an empty object.
pub(crate) fn is_empty(hooks: &Value) -> bool {
    hooks.is_null() || hooks.as_object().is_some_and(Map::is_empty)
}

/// One member of the top level object, where its bytes are.
struct Member {
    key: String,
    key_start: usize,
    value_start: usize,
    value_end: usize,
}

/// Where the parts of the top level object are.
struct Layout {
    open: usize,
    close: usize,
    members: Vec<Member>,
}

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    while matches!(bytes.get(at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        at += 1;
    }
    at
}

/// The end of the string that starts at `at`, behind its closing quote.
fn skip_string(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at).copied() != Some(b'"') {
        return None;
    }
    let mut at = at + 1;
    loop {
        match bytes.get(at).copied()? {
            b'"' => return Some(at + 1),
            // The escaped character is skipped with its backslash: `\"`
            // does not end the string, `\\` is no escape for what follows.
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
}

/// The end of the value that starts at `at`.
fn skip_value(bytes: &[u8], at: usize) -> Option<usize> {
    match bytes.get(at).copied()? {
        b'"' => skip_string(bytes, at),
        b'{' | b'[' => {
            let mut depth: usize = 0;
            let mut at = at;
            loop {
                match bytes.get(at).copied()? {
                    // Braces in a string are text.
                    b'"' => {
                        at = skip_string(bytes, at)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth = depth.checked_sub(1)?;
                        if depth == 0 {
                            return Some(at + 1);
                        }
                    }
                    _ => {}
                }
                at += 1;
            }
        }
        _ => {
            let mut end = at;
            while let Some(byte) = bytes.get(end).copied() {
                if matches!(byte, b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r') {
                    break;
                }
                end += 1;
            }
            (end > at).then_some(end)
        }
    }
}

/// Finds the members of the top level object of a file that parses as
/// one. `None` for anything this scanner does not follow.
fn scan(bytes: &[u8]) -> Option<Layout> {
    let mut at = skip_space(bytes, 0);
    if bytes.get(at).copied() != Some(b'{') {
        return None;
    }
    let open = at;
    at = skip_space(bytes, at + 1);
    let mut members = Vec::new();
    let close = if bytes.get(at).copied() == Some(b'}') {
        at
    } else {
        loop {
            let key_start = at;
            let key_end = skip_string(bytes, at)?;
            // Read as JSON, so that an escape in the name counts as what
            // it stands for.
            let key: String = serde_json::from_slice(bytes.get(key_start..key_end)?).ok()?;
            at = skip_space(bytes, key_end);
            if bytes.get(at).copied() != Some(b':') {
                return None;
            }
            at = skip_space(bytes, at + 1);
            let value_start = at;
            let value_end = skip_value(bytes, at)?;
            members.push(Member {
                key,
                key_start,
                value_start,
                value_end,
            });
            at = skip_space(bytes, value_end);
            match bytes.get(at).copied()? {
                b',' => at = skip_space(bytes, at + 1),
                b'}' => break at,
                _ => return None,
            }
        }
    };
    (skip_space(bytes, close + 1) == bytes.len()).then_some(Layout {
        open,
        close,
        members,
    })
}

/// The blanks a member's line starts with, if the member starts its line.
fn indent_of(bytes: &[u8], key_start: usize) -> String {
    let line_start = bytes[..key_start]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    let lead = &bytes[line_start..key_start];
    if lead.iter().all(|byte| matches!(byte, b' ' | b'\t')) {
        String::from_utf8_lossy(lead).into_owned()
    } else {
        String::new()
    }
}

/// The hooks as JSON for a member that starts its line with `indent`.
fn hooks_text(hooks: &Value, indent: &str) -> Option<String> {
    let pretty = serde_json::to_string_pretty(hooks).ok()?;
    Some(pretty.replace('\n', &format!("\n{indent}")))
}

/// A file that holds nothing but these hooks; `None` for no hooks.
pub(crate) fn fresh(hooks: &Value) -> Option<Vec<u8>> {
    if is_empty(hooks) {
        return None;
    }
    let value = hooks_text(hooks, "  ")?;
    Some(format!("{{\n  \"{HOOKS}\": {value}\n}}\n").into_bytes())
}

/// The member that holds the permissions of Claude Code.
pub const PERMISSIONS: &str = "permissions";

/// A file that holds nothing but these hooks and these permissions, in
/// this order; `None` if both are empty. With no permissions it is
/// [`fresh`] byte for byte.
pub(crate) fn fresh_with(hooks: &Value, permissions: &Value) -> Option<Vec<u8>> {
    if is_empty(permissions) {
        return fresh(hooks);
    }
    let permissions_text = hooks_text(permissions, "  ")?;
    if is_empty(hooks) {
        return Some(format!("{{\n  \"{PERMISSIONS}\": {permissions_text}\n}}\n").into_bytes());
    }
    let hooks_text = hooks_text(hooks, "  ")?;
    Some(
        format!("{{\n  \"{HOOKS}\": {hooks_text},\n  \"{PERMISSIONS}\": {permissions_text}\n}}\n")
            .into_bytes(),
    )
}

/// The bytes of a settings file with `hooks` in the place of its `hooks`
/// member, and every other byte as it was: the member is replaced, added
/// before the closing brace, or removed when the new hooks are empty.
/// `Ok(None)` if the file holds these hooks already.
///
/// The result is parsed again and has to be the old object with only
/// `hooks` changed; anything else is [`SaveError::Ambiguous`].
pub fn replace_hooks(bytes: &[u8], hooks: &Value) -> Result<Option<Vec<u8>>, SaveError> {
    replace_member(bytes, HOOKS, hooks)
}

/// [`replace_hooks`] for the members `hooks` and `permissions` at once:
/// each is replaced, added or removed as [`replace_member`] does, and every
/// other byte stays. `Ok(None)` if the file holds both already.
pub fn replace_hooks_and_permissions(
    bytes: &[u8],
    hooks: &Value,
    permissions: &Value,
) -> Result<Option<Vec<u8>>, SaveError> {
    let first = replace_member(bytes, HOOKS, hooks)?;
    let between = first.as_deref().unwrap_or(bytes);
    match replace_member(between, PERMISSIONS, permissions)? {
        Some(both) => Ok(Some(both)),
        None => Ok(first),
    }
}

/// The bytes of a settings file with `value` in the place of its member
/// `key` (`hooks` or `permissions`), and every other byte as it was; see
/// [`replace_hooks`]. An empty value (`null`, `{}`) removes the member.
pub fn replace_member(
    bytes: &[u8],
    key: &str,
    hooks: &Value,
) -> Result<Option<Vec<u8>>, SaveError> {
    let old = match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(old)) => old,
        Ok(_) => return Err(SaveError::FileInvalid(Invalid::NotObject)),
        Err(error) => {
            return Err(SaveError::FileInvalid(Invalid::NotJson {
                line: error.line(),
                column: error.column(),
            }))
        }
    };
    let old_hooks = old.get(key).cloned().unwrap_or(Value::Null);
    if old_hooks == *hooks || (is_empty(&old_hooks) && is_empty(hooks)) {
        return Ok(None);
    }
    let layout = scan(bytes).ok_or(SaveError::Ambiguous)?;
    let found: Vec<usize> = layout
        .members
        .iter()
        .enumerate()
        .filter(|(_, member)| member.key == key)
        .map(|(place, _)| place)
        .collect();
    if found.len() > 1 {
        return Err(SaveError::Ambiguous);
    }
    let members = &layout.members;
    let mut out = Vec::with_capacity(bytes.len() + 256);
    match (found.first().copied(), is_empty(hooks)) {
        (Some(place), false) => {
            let member = &members[place];
            let value = hooks_text(hooks, &indent_of(bytes, member.key_start))
                .ok_or(SaveError::Ambiguous)?;
            out.extend_from_slice(&bytes[..member.value_start]);
            out.extend_from_slice(value.as_bytes());
            out.extend_from_slice(&bytes[member.value_end..]);
        }
        (Some(place), true) => {
            let (from, to) = if members.len() == 1 {
                // The only member: the object is left empty.
                (layout.open + 1, layout.close)
            } else if place + 1 < members.len() {
                // The member, its comma and the room up to the next one.
                (members[place].key_start, members[place + 1].key_start)
            } else {
                // The last member: from behind the one before it, which
                // takes its comma along.
                (members[place - 1].value_end, members[place].value_end)
            };
            out.extend_from_slice(&bytes[..from]);
            out.extend_from_slice(&bytes[to..]);
        }
        (None, false) => match members.last() {
            Some(last) => {
                let indent = indent_of(bytes, members[0].key_start);
                let value = hooks_text(hooks, &indent).ok_or(SaveError::Ambiguous)?;
                out.extend_from_slice(&bytes[..last.value_end]);
                out.extend_from_slice(format!(",\n{indent}\"{key}\": {value}").as_bytes());
                out.extend_from_slice(&bytes[last.value_end..]);
            }
            None => {
                let value = hooks_text(hooks, "  ").ok_or(SaveError::Ambiguous)?;
                out.extend_from_slice(&bytes[..=layout.open]);
                out.extend_from_slice(format!("\n  \"{key}\": {value}\n").as_bytes());
                out.extend_from_slice(&bytes[layout.close..]);
            }
        },
        (None, true) => return Ok(None),
    }
    let mut expected = old;
    if is_empty(hooks) {
        expected.remove(key);
    } else {
        expected.insert(key.to_owned(), hooks.clone());
    }
    match serde_json::from_slice::<Value>(&out) {
        Ok(parsed) if parsed == Value::Object(expected) => Ok(Some(out)),
        _ => Err(SaveError::Ambiguous),
    }
}

/// Whether Mimir may write the file at `path`: the one look before every
/// write. What stands there now; `None` for no file.
fn to_be_written(path: &Path) -> Result<Option<fs::Metadata>, SaveError> {
    let named = match fs::symlink_metadata(path) {
        Ok(named) => Some(named),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if let Some(named) = &named {
        if named.file_type().is_symlink() {
            return Err(SaveError::ReadOnly(ReadOnly::Link));
        }
        if !named.is_file() {
            return Err(SaveError::FileInvalid(Invalid::NotRegularFile));
        }
        if named.uid() != own_user() {
            return Err(SaveError::ReadOnly(ReadOnly::Foreign));
        }
    }
    match others_in(path)? {
        Some(others) => Err(SaveError::ReadOnly(others)),
        None => Ok(named),
    }
}

/// What the user asked for, for the audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    pub which: Which,
    pub change: Change,
    /// Milliseconds since the Unix epoch.
    pub time: u64,
}

/// Writes `hooks` into the file at `path` as the `hooks` member, on the
/// user's action: see the module documentation for every step. `seen` is
/// what the page read of the file.
pub fn save(
    path: &Path,
    seen: &Seen,
    hooks: &Value,
    request: Request,
    audit: &dyn AuditSink,
) -> Result<Saved, SaveError> {
    let errors: Vec<Finding> = validate(hooks)
        .into_iter()
        .filter(|finding| finding.problem.is_error())
        .collect();
    if !errors.is_empty() {
        return Err(SaveError::Invalid(errors));
    }
    let named = to_be_written(path)?;
    let current = read_file(path)
        .map_err(SaveError::FileInvalid)?
        .map(|(bytes, _)| bytes);
    if current.as_deref() != seen.bytes() {
        return Err(SaveError::Changed);
    }
    let content = match &current {
        Some(bytes) => replace_hooks(bytes, hooks)?,
        None => fresh(hooks),
    };
    let Some(content) = content else {
        return Ok(Saved::Unchanged);
    };
    let mode = named.as_ref().map_or(0o600, |named| named.mode() & 0o777);
    let intent = intent(request);
    write(path, current.as_deref(), &content, mode, intent, audit)?;
    Ok(Saved::Written)
}

/// The path of the backup of a file.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name: OsString = path.file_name().map(OsString::from).unwrap_or_default();
    name.push(BACKUP_SUFFIX);
    path.with_file_name(name)
}

/// Whether a settings file has a hook of Mimir's, of whatever instance,
/// kind and time: a command that names one of the words every such command
/// has. Then the file is not the user's from before Mimir, and does not
/// take the place of the backup that is ([`BACKUP_SUFFIX`]).
pub(crate) fn has_entries_of_mimir(file: &[u8]) -> bool {
    const WORDS: [&str; 3] = [HOOK_PROGRAM, "mimir-check", "mimir-record"];
    let Ok(Value::Object(object)) = serde_json::from_slice(file) else {
        return false;
    };
    let hooks = object.get(HOOKS).cloned().unwrap_or(Value::Null);
    remove_handlers(&hooks, |handler| {
        handler
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| WORDS.iter().any(|word| command.contains(word)))
    }) != hooks
}

/// A file written under another name, to be renamed into place.
struct Prepared {
    temporary: PathBuf,
    target: PathBuf,
}

impl Prepared {
    fn discard(&self) {
        let _ = fs::remove_file(&self.temporary);
    }
}

/// Writes bytes to a new temporary file beside `target` with this mode and
/// brings them to the disk.
fn prepare(target: &Path, bytes: &[u8], mode: u32) -> Result<Prepared, SaveError> {
    let temporary = crate::whole_file::beside(target)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let prepared = Prepared {
        temporary,
        target: target.to_owned(),
    };
    if let Err(error) = fill(&mut file, bytes, mode) {
        prepared.discard();
        return Err(error.into());
    }
    Ok(prepared)
}

/// Gives a new file its mode and its bytes, and brings them to the disk.
fn fill(file: &mut File, bytes: &[u8], mode: u32) -> io::Result<()> {
    file.set_permissions(Permissions::from_mode(mode))?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Writes the new file and the backup of the old one, with the entry of
/// the audit log between preparing and renaming.
fn write(
    path: &Path,
    previous: Option<&[u8]>,
    content: &[u8],
    mode: u32,
    intent: Intent,
    audit: &dyn AuditSink,
) -> Result<(), SaveError> {
    crate::writing::file(|| write_uncounted(path, previous, content, mode, intent, audit))
}

fn write_uncounted(
    path: &Path,
    previous: Option<&[u8]>,
    content: &[u8],
    mode: u32,
    intent: Intent,
    audit: &dyn AuditSink,
) -> Result<(), SaveError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| SaveError::Io("the file has no directory".to_owned()))?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    // The backup is the file as it was before Mimir: one with entries of
    // Mimir's does not take its place.
    let kept = fs::symlink_metadata(backup_path(path)).is_ok_and(|found| found.is_file());
    let backup = match previous {
        Some(bytes) if !(kept && has_entries_of_mimir(bytes)) => {
            Some(prepare(&backup_path(path), bytes, 0o600)?)
        }
        _ => None,
    };
    let discard_backup = |backup: &Option<Prepared>| {
        if let Some(backup) = backup {
            backup.discard();
        }
    };
    let file = match prepare(path, content, mode) {
        Ok(file) => file,
        Err(error) => {
            discard_backup(&backup);
            return Err(error);
        }
    };
    // Nothing is changed that the log does not know of, and it hears of it
    // if the change fails after that.
    let put = intent.carry_out(audit, || {
        put_in_place(path, previous, backup.as_ref(), &file)
    });
    match put {
        Ok(Ok(())) => {}
        Ok(Err(failed)) => {
            // What is in its place already has no temporary name any more.
            discard_backup(&backup);
            file.discard();
            return Err(failed);
        }
        Err(_) => {
            discard_backup(&backup);
            file.discard();
            return Err(SaveError::Audit);
        }
    }
    if let Ok(directory) = File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

/// Renames the backup and the file into place, if the file still is what it
/// was.
fn put_in_place(
    path: &Path,
    previous: Option<&[u8]>,
    backup: Option<&Prepared>,
    file: &Prepared,
) -> Result<(), SaveError> {
    // Preparing brought two files to the disk and an entry into the log,
    // which takes time: what Claude Code wrote into the file meanwhile is
    // not lost.
    let now = read_file(path).map(|found| found.map(|(bytes, _)| bytes));
    if now.as_ref().map(|found| found.as_deref()) != Ok(previous) {
        return Err(SaveError::Changed);
    }
    if let Some(backup) = backup {
        fs::rename(&backup.temporary, &backup.target)?;
    }
    fs::rename(&file.temporary, &file.target)?;
    Ok(())
}
