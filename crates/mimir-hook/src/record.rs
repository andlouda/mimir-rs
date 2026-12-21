//! `mimir-hook record <level>`: the recording hook on this machine
//! ("Aufzeichnung der Agenten" in `docs/SPEC.md`).
//!
//! Claude Code starts it for the events of the record. It sends one line
//! `{"v":1,"mark":"<mark>","record":{...}}` to the socket of the Mimir of
//! its pane with what the call was about, and nothing else:
//!
//! - `event`: one of the events of the level ([`ACTION_EVENTS`], and at the
//!   level `prompts` also [`PROMPT_EVENTS`]); for any other it sends
//!   nothing.
//! - `tool_name`, and the one field of the input of the tool that says
//!   what the call was about ([`SUBJECT_FIELDS`]), at most
//!   [`SUBJECT_CHARS`] characters. Never the output of a tool, never the
//!   content of a file that is written, never the environment.
//! - `tool_use_id`, `agent_id`, `agent_type`, `session_id`, `source`,
//!   `reason`, `duration_ms`, each only in the form Mimir takes.
//! - only at the level `prompts`: the prompt (`UserPromptSubmit`) or the
//!   last answer (`Stop`, `SubagentStop`), at most [`TEXT_CHARS`]
//!   characters.
//!
//! Mimir checks all of it again and keeps nothing its level does not let
//! it keep. Like the reporting hook it never stands in the agent's way:
//! no output, code 0, within about two seconds, nothing without a socket
//! and a mark.

use std::io::Read;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

/// The most bytes of input that are read.
const MAX_INPUT: u64 = 8 << 20;
/// The most bytes of the line to Mimir, with its line break.
const MAX_LINE: usize = 32 * 1024;
/// How many characters of a subject and of a text are sent.
pub(crate) const SUBJECT_CHARS: usize = 1024;
pub(crate) const TEXT_CHARS: usize = 4096;
/// How long the whole run may take.
const PATIENCE: Duration = Duration::from_millis(1800);

/// The events of the level `actions`.
pub(crate) const ACTION_EVENTS: [&str; 7] = [
    "SessionStart",
    "SessionEnd",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "SubagentStart",
    "SubagentStop",
];
/// The events only the level `prompts` adds.
pub(crate) const PROMPT_EVENTS: [&str; 2] = ["UserPromptSubmit", "Stop"];

/// The tools whose subject is sent, each with its field: the same table
/// as `mimir_core::record::SUBJECT_FIELDS`.
pub(crate) const SUBJECT_FIELDS: [(&str, &str); 12] = [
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

/// Runs the hook with its level (`actions` or `prompts`; anything else is
/// `actions`). Every way out is silent.
pub(crate) fn main(level: Option<&str>) {
    let prompts = level == Some("prompts");
    let (done, finished) = mpsc::channel::<()>();
    let started = Instant::now();
    let worker = std::thread::Builder::new().spawn(move || {
        let _ = std::panic::catch_unwind(move || run(prompts, started));
        let _ = done.send(());
    });
    if worker.is_ok() {
        let _ = finished.recv_timeout(PATIENCE);
    }
}

fn run(prompts: bool, started: Instant) {
    let Some(socket) = std::env::var_os(super::SOCKET_VARIABLE) else {
        return;
    };
    let Some(mark) = std::env::var(super::MARK_VARIABLE)
        .ok()
        .filter(|mark| super::is_mark(mark))
    else {
        return;
    };
    let socket = Path::new(&socket);
    if !super::is_private_socket(socket) {
        return;
    }
    let mut input = Vec::new();
    if std::io::stdin()
        .lock()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut input)
        .is_err()
        || input.len() as u64 > MAX_INPUT
    {
        return;
    }
    let Some(line) = record_line(&input, &mark, prompts) else {
        return;
    };
    let Some(left) = PATIENCE.checked_sub(started.elapsed()) else {
        return;
    };
    let _ = super::send(socket, &line, left);
}

/// A text of 1 to `most` bytes, each one `allowed` takes.
fn fits(value: Option<&Value>, most: usize, allowed: impl Fn(u8) -> bool) -> Option<String> {
    let text = value?.as_str()?;
    ((1..=most).contains(&text.len()) && text.bytes().all(allowed)).then(|| text.to_owned())
}

/// At most `most` characters of a text that is not empty.
fn first_chars(value: Option<&Value>, most: usize) -> Option<String> {
    let text = value?.as_str()?;
    (!text.is_empty()).then(|| text.chars().take(most).collect())
}

/// The line for Mimir, with its line break. `None` if the input is no
/// event of the level, or the line would be too long.
pub(crate) fn record_line(input: &[u8], mark: &str, prompts: bool) -> Option<Vec<u8>> {
    let first = input.iter().find(|byte| !byte.is_ascii_whitespace());
    if first != Some(&b'{') {
        return None;
    }
    let Ok(Value::Object(event)) = serde_json::from_slice::<Value>(input) else {
        return None;
    };
    let name = event.get("hook_event_name")?.as_str()?;
    let taken = ACTION_EVENTS.contains(&name) || (prompts && PROMPT_EVENTS.contains(&name));
    if !taken {
        return None;
    }
    let mut record = Map::new();
    record.insert("event".to_owned(), Value::from(name));
    let tool = fits(event.get("tool_name"), 48, |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')
    });
    if let Some(tool) = &tool {
        let field = SUBJECT_FIELDS
            .iter()
            .find(|(name, _)| *name == tool.as_str())
            .map(|(_, field)| *field);
        let subject = field.and_then(|field| {
            first_chars(
                event.get("tool_input")?.as_object()?.get(field),
                SUBJECT_CHARS,
            )
        });
        record.insert("tool_name".to_owned(), Value::from(tool.as_str()));
        if let Some(subject) = subject {
            record.insert("subject".to_owned(), Value::from(subject));
        }
    }
    let id = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
    let word = |byte: u8| byte.is_ascii_lowercase() || byte == b'_';
    let fields: [(&str, Option<String>); 6] = [
        ("tool_use_id", fits(event.get("tool_use_id"), 64, id)),
        ("agent_id", fits(event.get("agent_id"), 64, id)),
        (
            "agent_type",
            fits(event.get("agent_type"), 64, |byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.')
            }),
        ),
        (
            "session_id",
            fits(event.get("session_id"), 64, |byte| {
                byte.is_ascii_alphanumeric() || byte == b'-'
            }),
        ),
        ("source", fits(event.get("source"), 32, word)),
        ("reason", fits(event.get("reason"), 32, word)),
    ];
    for (key, value) in fields {
        if let Some(value) = value {
            record.insert(key.to_owned(), Value::from(value));
        }
    }
    if let Some(ms) = event
        .get("duration_ms")
        .and_then(Value::as_u64)
        .filter(|ms| *ms <= 1_000_000_000_000)
    {
        record.insert("duration_ms".to_owned(), Value::from(ms));
    }
    if prompts {
        let text = match name {
            "UserPromptSubmit" => event.get("prompt"),
            "Stop" | "SubagentStop" => event.get("last_assistant_message"),
            _ => None,
        };
        if let Some(text) = first_chars(text, TEXT_CHARS) {
            record.insert("text".to_owned(), Value::from(text));
        }
    }
    let mut message = Map::new();
    message.insert("v".to_owned(), Value::from(1_u8));
    message.insert("mark".to_owned(), Value::String(mark.to_owned()));
    message.insert("record".to_owned(), Value::Object(record));
    let mut line = serde_json::to_vec(&Value::Object(message)).ok()?;
    line.push(b'\n');
    (line.len() <= MAX_LINE).then_some(line)
}
