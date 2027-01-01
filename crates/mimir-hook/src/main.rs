//! The small program that Claude Code runs as a hook, and that tells the
//! Mimir of its pane what the agent does.
//!
//! With the word `check` it is the checking hook of `PreToolUse` instead
//! ([`check`]): it judges a tool call, asks Mimir about it and hands Claude
//! Code the stricter verdict. With the word `record` and a level it is the recording hook
//! ([`record`]): it tells Mimir what a call was about, for the record of
//! the agents. Everything below is about the reporting hook.
//!
//! Claude Code starts it for an event of its session (a prompt, a tool call,
//! a question to the user, the end of a turn) and hands it the event as a
//! JSON object on standard input. The program passes on a handful of plain
//! fields of it, and never anything an agent or the user said: the prompt,
//! the message of a notice, the input of a tool and the last answer of the
//! agent stay here.
//!
//! # Where it sends
//!
//! Mimir puts two variables into the environment of every pane on this
//! machine, and Claude Code hands its environment on to its hooks:
//! `MIMIR_HOOK_SOCKET`, the socket of the Mimir that runs, and
//! `MIMIR_PANE_MARK`, the mark of the pane (32 digits of `0-9a-f`). Without
//! both the program ends at once and reads nothing: in a terminal that is
//! not Mimir's, and on an SSH host, where there is no such socket.
//!
//! The socket is used only if it is the user's own, in a directory that is
//! the user's and closed to everybody else.
//!
//! # What it sends
//!
//! One line of JSON: `{"v":1,"mark":"<mark>","event":{...}}`, at most 4096
//! bytes. In `event` stand only these fields, each only if it has the form
//! given here; a field of any other form is left out:
//!
//! - `hook_event_name`: one of the events in [`EVENTS`]; for any other the
//!   program sends nothing.
//! - `session_id`: 1 to 64 of `A-Z a-z 0-9 -`.
//! - `transcript_path`: an absolute path of at most 1024 bytes without a
//!   control character.
//! - `tool_name`: 1 to 48 of ASCII letters, digits, `_ - .`.
//! - `tool_use_id`, `agent_id`: 1 to 64 of `A-Z a-z 0-9 _ -`.
//! - `notification_type`, `source`, `reason`: 1 to 32 of `a-z _`.
//!
//! For two events Claude Code gives no reason, and the program puts a word of
//! its own there, made of a field that stays here ([`own_word`]): `at_rest`
//! for a `Stop` after which nothing runs on that could ask the user, and
//! `self_made` for a prompt that Claude Code sent itself.
//!
//! Mimir checks all of it again: it does not take this program at its word.
//!
//! `--instance <name>` in front of everything says which instance of Mimir
//! wrote the entry (`docs/SPEC.md`, "Instanzen"). Reporting and recording
//! are silent in a pane of another instance.
//!
//! # It never stands in the agent's way
//!
//! The program always ends with code 0 and never writes to standard output
//! or standard error: Claude Code would read either as a decision. It reads
//! at most 1 MiB of its input (an event that is larger is dropped), and
//! whatever it does, it is over within about two seconds: a Mimir that does
//! not answer, an input that does not end and a panic end it all the same.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use mimir_judge::names::DIRECTORY;
use serde::Deserialize;
use serde_json::{Map, Value};

mod answerer;
mod asked;
mod check;
mod hold;
mod home;
mod record;

/// The variable with the path of the socket of Mimir.
const SOCKET_VARIABLE: &str = "MIMIR_HOOK_SOCKET";
/// The variable with the mark of the pane.
const MARK_VARIABLE: &str = "MIMIR_PANE_MARK";
/// The switch with the name of the instance whose entry runs this program,
/// and what the runtime directory of the user's own Mimir is called: as in
/// `mimir_core::instance`, which this small program does not carry.
const INSTANCE_SWITCH: &str = "--instance";
/// How many digits a mark has.
const MARK_LENGTH: usize = 32;
/// The most bytes of input that are read. An event that is larger is
/// dropped.
const MAX_INPUT: u64 = 1 << 20;
/// The most bytes of the line to Mimir, with its line break.
const MAX_LINE: usize = 4096;
/// How long the whole run may take, at most.
const PATIENCE: Duration = Duration::from_millis(1800);

/// The events that are passed on. Any other is not.
const EVENTS: [&str; 12] = [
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

fn main() -> ExitCode {
    // A panic prints nothing: Claude Code would read it.
    std::panic::set_hook(Box::new(|_| {}));
    let mut words = std::env::args_os()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned())
        .peekable();
    // The instance whose entry in the settings file this is.
    let mut instance = None;
    if words.next_if(|word| word == INSTANCE_SWITCH).is_some() {
        instance = Some(words.next().unwrap_or_default());
    }
    let word = words.next();
    // The check asks the Mimir of its pane, whichever instance set the
    // hook up: a verdict too many costs nothing, a missing one would.
    if word.as_deref() == Some("check") {
        check::main(words);
        return ExitCode::SUCCESS;
    }
    // The other two only tell. In a pane of another instance that one's
    // own hook does, and nothing is told twice.
    if is_of_another_instance(std::env::var_os(SOCKET_VARIABLE), instance.as_deref()) {
        return ExitCode::SUCCESS;
    }
    if word.as_deref() == Some("record") {
        record::main(words.next().as_deref());
        return ExitCode::SUCCESS;
    }
    let (done, finished) = mpsc::channel::<()>();
    let started = Instant::now();
    let worker = std::thread::Builder::new().spawn(move || {
        let _ = std::panic::catch_unwind(move || run(started));
        let _ = done.send(());
    });
    // Whatever the work waits for, the program ends in time. Returning
    // from here ends the worker with it.
    if worker.is_ok() {
        let _ = finished.recv_timeout(PATIENCE);
    }
    ExitCode::SUCCESS
}

/// Whether the socket of the pane is that of another instance of Mimir
/// than `own` (`None` for the user's own Mimir), by the name of its
/// directory (`mimir_core::instance`). A directory of any other name says
/// nothing of an instance.
fn is_of_another_instance(socket: Option<OsString>, own: Option<&str>) -> bool {
    let Some(socket) = socket else {
        return false;
    };
    let directory = Path::new(&socket)
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    let Some(rest) = directory.and_then(|name| name.strip_prefix(DIRECTORY)) else {
        return false;
    };
    match rest.strip_prefix('-') {
        Some(name) => own != Some(name),
        None => rest.is_empty() && own.is_some(),
    }
}

/// The work of one run. Every way out is silent.
fn run(started: Instant) {
    let Some(socket) = std::env::var_os(SOCKET_VARIABLE) else {
        return;
    };
    let Some(mark) = std::env::var(MARK_VARIABLE)
        .ok()
        .filter(|mark| is_mark(mark))
    else {
        return;
    };
    let socket = Path::new(&socket);
    if !is_private_socket(socket) {
        return;
    }
    let Some(input) = read_input() else {
        return;
    };
    let Some(line) = line_for(&input, &mark) else {
        return;
    };
    let Some(left) = PATIENCE.checked_sub(started.elapsed()) else {
        return;
    };
    let _ = send(socket, &line, left);
}

/// Whether this is a mark: exactly 32 digits of `0-9a-f`.
fn is_mark(text: &str) -> bool {
    text.len() == MARK_LENGTH
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether `path` is a socket of this user, in a directory of this user
/// that nobody else may enter or read.
fn is_private_socket(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let me = rustix::process::getuid().as_raw();
    let Some(directory) = path.parent() else {
        return false;
    };
    let private_directory = std::fs::metadata(directory)
        .is_ok_and(|found| found.is_dir() && found.uid() == me && found.mode() & 0o077 == 0);
    if !private_directory {
        return false;
    }
    std::fs::symlink_metadata(path)
        .is_ok_and(|found| found.file_type().is_socket() && found.uid() == me)
}

/// Standard input, at most [`MAX_INPUT`] bytes. `None` if there is more,
/// or if it cannot be read.
fn read_input() -> Option<Vec<u8>> {
    let mut input = Vec::new();
    std::io::stdin()
        .lock()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut input)
        .ok()?;
    (input.len() as u64 <= MAX_INPUT).then_some(input)
}

/// The fields of an event that are looked at. Every other field is skipped
/// unread, however large it is.
#[derive(Deserialize)]
struct Input {
    hook_event_name: Option<Value>,
    session_id: Option<Value>,
    transcript_path: Option<Value>,
    tool_name: Option<Value>,
    tool_use_id: Option<Value>,
    agent_id: Option<Value>,
    notification_type: Option<Value>,
    source: Option<Value>,
    reason: Option<Value>,
    background_tasks: Option<Value>,
    prompt: Option<Value>,
}

/// With what a prompt begins that Claude Code sends itself when something it
/// ran in the background is over (seen with 2.1.358). Not every prompt nobody
/// typed has it: one that was scheduled looks like a typed one.
const SELF_MADE: &str = "<task-notification>";

/// The one kind of task in the background that never asks the user.
const SHELL: &str = "shell";

/// What the hook says itself in the place of a reason, for the events that
/// have none.
fn own_word(event: &str, input: &Input) -> Option<&'static str> {
    match event {
        // What it does not say, or what is no shell, may ask.
        "Stop" => match &input.background_tasks {
            Some(Value::Array(tasks)) => tasks
                .iter()
                .all(|task| task.get("type").and_then(Value::as_str) == Some(SHELL))
                .then_some("at_rest"),
            _ => None,
        },
        "UserPromptSubmit" => match &input.prompt {
            Some(Value::String(text)) => text
                .trim_start()
                .starts_with(SELF_MADE)
                .then_some("self_made"),
            _ => None,
        },
        _ => None,
    }
}

/// The line for Mimir, with its line break. `None` if the input is no
/// event of the list, or the line would be too long.
fn line_for(input: &[u8], mark: &str) -> Option<Vec<u8>> {
    // An event is an object. (serde would also read the fields from a
    // list, in their order.)
    let first = input.iter().find(|byte| !byte.is_ascii_whitespace());
    if first != Some(&b'{') {
        return None;
    }
    let mut input: Input = serde_json::from_slice(input).ok()?;
    let name = text(input.hook_event_name.take()).filter(|name| EVENTS.contains(&name.as_str()))?;
    if matches!(name.as_str(), "Stop" | "UserPromptSubmit") {
        input.reason = own_word(&name, &input).map(Value::from);
    }
    let mut event = Map::new();
    event.insert("hook_event_name".to_owned(), Value::String(name));
    let fields: [Field; 8] = [
        ("session_id", input.session_id, is_session_id),
        ("transcript_path", input.transcript_path, is_transcript_path),
        ("tool_name", input.tool_name, is_tool_name),
        ("tool_use_id", input.tool_use_id, is_id),
        ("agent_id", input.agent_id, is_id),
        ("notification_type", input.notification_type, is_word),
        ("source", input.source, is_word),
        ("reason", input.reason, is_word),
    ];
    for (key, value, fits) in fields {
        if let Some(value) = text(value).filter(|value| fits(value)) {
            event.insert(key.to_owned(), Value::String(value));
        }
    }
    let mut message = Map::new();
    message.insert("v".to_owned(), Value::from(1_u8));
    message.insert("mark".to_owned(), Value::String(mark.to_owned()));
    message.insert("event".to_owned(), Value::Object(event));
    let mut line = serde_json::to_vec(&Value::Object(message)).ok()?;
    line.push(b'\n');
    (line.len() <= MAX_LINE).then_some(line)
}

/// A field of the input: its key, its value, and the rule of its form.
type Field = (&'static str, Option<Value>, fn(&str) -> bool);

/// The text of a value that is a string.
fn text(value: Option<Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) => Some(text),
        _ => None,
    }
}

/// 1 to `most` bytes, each one that `allowed` takes.
fn made_of(text: &str, most: usize, allowed: impl Fn(u8) -> bool) -> bool {
    (1..=most).contains(&text.len()) && text.bytes().all(allowed)
}

fn is_session_id(text: &str) -> bool {
    made_of(text, 64, |byte| {
        byte.is_ascii_alphanumeric() || byte == b'-'
    })
}

fn is_transcript_path(text: &str) -> bool {
    text.starts_with('/') && text.len() <= 1024 && !text.chars().any(char::is_control)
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

fn is_word(text: &str) -> bool {
    made_of(text, 32, |byte| byte.is_ascii_lowercase() || byte == b'_')
}

/// Sends the line, says that nothing more comes, and waits for Mimir to
/// take it (one byte) for as long as is `left`.
fn send(socket: &Path, line: &[u8], left: Duration) -> std::io::Result<()> {
    let mut stream = UnixStream::connect(socket)?;
    let patience = Some(left.max(Duration::from_millis(1)));
    stream.set_write_timeout(patience)?;
    stream.set_read_timeout(patience)?;
    stream.write_all(line)?;
    stream.shutdown(std::net::Shutdown::Write)?;
    // The answer is one byte. Whether it came or the time ran out, the
    // line is on its way or lost: either way the work is over.
    let mut ack = [0_u8; 1];
    let _ = stream.read_exact(&mut ack);
    Ok(())
}
