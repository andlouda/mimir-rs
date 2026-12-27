//! The turns in a session file of Claude Code.
//!
//! Claude Code wraps what it prints to the width of the pane, so the text on
//! the screen is cut into pieces. The unbroken messages are in the session
//! file: one JSON object per line, among them the entries of the user
//! (`"type":"user"`) and of the agent (`"type":"assistant"`). This module
//! reads those two kinds and nothing else:
//!
//! ```text
//! {"type":"user","timestamp":"…","message":{"content":"a prompt"}}
//! {"type":"assistant","timestamp":"…","message":{"id":"m1","stop_reason":"tool_use","content":[
//!     {"type":"thinking","thinking":"…"},
//!     {"type":"text","text":"Markdown"},
//!     {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}
//! {"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"…"}]}}
//! ```
//!
//! Everything in such a file is data. A file may be half written, cut at
//! its start, damaged, or made by someone who wants to mislead: nothing in
//! it makes reading fail or panic, and nothing in it is followed.
//!
//! - Text is passed on exactly as it was written. It is Markdown, and who
//!   shows it also cleans it.
//! - The name of a tool is shown as it is, so it is cleaned here: one line,
//!   no control characters, limited length.
//! - On what a tool was called (for the shell: the command) is passed on
//!   exactly as it was written, up to [`MAX_TOOL_BYTES`]: the user reads it
//!   before deciding, and a line break or a character that does not show is
//!   part of what would run. Who shows it also cleans it, and makes visible
//!   what does not show. A text that was cut says so ([`TOOL_CUT_MARK`],
//!   [`tool_text_was_cut`]).
//! - What is not read is counted ([`Transcript::skipped`]), and how much is
//!   read at all is limited ([`MAX_READ_BYTES`], [`MAX_LINE_BYTES`],
//!   [`MAX_TURNS`]).
//!
//! The Go version read more out of the same file: the commands and their
//! exit codes, the files the agent touched, its list of tasks, the title of
//! the session, its cost. None of that is here yet.

use std::borrow::Cow;
use std::collections::VecDeque;

use mimir_proto::cut::part;
use serde::Deserialize;
use serde_json::Value;

use crate::line::{one_line, unchanged_up_to};
use crate::state::{Ending, RunningCall};
use crate::time::rfc3339_ms;

/// How much of what it is given [`read`] looks at: the last 16 MiB.
pub const MAX_READ_BYTES: usize = 16 << 20;
/// The longest line that is read: 4 MiB. A longer one is skipped.
pub const MAX_LINE_BYTES: usize = 4 << 20;
/// How many turns are kept: the newest.
pub const MAX_TURNS: usize = 2000;
/// The most characters of the name of a tool.
pub const MAX_TOOL_NAME: usize = 100;
/// The most bytes of the text that says on what a tool was called: room for
/// the 4096 characters of a command that the inbox shows, whatever the
/// characters are (a character takes at most four bytes).
pub const MAX_TOOL_BYTES: usize = 4 * 4096;
/// What stands at the end of such a text where it was cut. It is four bytes
/// long, so that a cut text is always longer than [`MAX_TOOL_BYTES`] and a
/// whole one never is ([`tool_text_was_cut`]): the cut leaves more than
/// `MAX_TOOL_BYTES - 4` bytes, because no character is longer than four.
pub const TOOL_CUT_MARK: &str = " \u{2026}";
/// The most characters of the name of a tool that runs. A longer name is
/// not plain ([`Transcript::last_open_call`]).
pub const MAX_RUNNING_NAME: usize = 48;
/// How many tool calls without their result are kept while reading: the
/// newest.
pub const MAX_OPEN_CALLS: usize = 64;
/// The tools of Claude Code with which an agent starts a subagent. Older
/// versions name it `Task`, newer ones `Agent`.
pub const SUBAGENT_TOOLS: [&str; 2] = ["Agent", "Task"];

/// With what an entry in the name of the user starts that the user did not
/// type: the echo of a command of Claude Code and its output, a reminder, a
/// note about a task in the background, a message of another agent, the
/// note that the user broke off. The list of the Go version.
const NOT_TYPED: [&str; 9] = [
    "<command-name>",
    "<command-message>",
    "<local-command-",
    "<system-reminder>",
    "<task-notification>",
    "<agent-message",
    "[SYSTEM NOTIFICATION",
    "[Request interrupted",
    "Caveat: The messages below were generated",
];
/// With what the note starts that Claude Code writes in the name of the
/// user when the user breaks a turn off.
const BROKEN_OFF: &str = "[Request interrupted";
/// With what a reminder starts that Claude Code adds after a prompt.
const REMINDER: &str = "<system-reminder>";
/// With what the tags start that Claude Code puts around pasted text; the
/// closing one first, because the other is the start of it.
const PASTE_TAGS: [&str; 2] = ["</pasted_content", "<pasted_content"];

/// What was read of a session file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transcript {
    /// The turns in the order of the file, at most [`MAX_TURNS`].
    pub turns: Vec<Turn>,
    /// How many lines are not in the turns although they are not empty:
    /// lines of a kind this crate does not read, lines that are no JSON
    /// object, lines longer than [`MAX_LINE_BYTES`], the lines of turns that
    /// were not kept, what the agent and a subagent said to each other,
    /// and one for everything before the last
    /// [`MAX_READ_BYTES`]. A real session always has some: Claude Code
    /// writes more kinds of lines than the two that are read. Entries of
    /// the user or the agent that are no turn (the result of a tool,
    /// thoughts, what Claude Code wrote itself) are read and not counted.
    pub skipped: usize,
    /// How many of the skipped lines are damaged: no JSON object, or longer
    /// than [`MAX_LINE_BYTES`]. This is what there is to say to the user;
    /// the rest of `skipped` is as it should be. Half a line at the very
    /// end of what was read is not damage: the file is being written.
    pub damaged: usize,
    /// The newest tool call of the agent whose result is not in what was
    /// read, whatever the agent is doing; [`crate::state::running_call`]
    /// says whether it runs. A call counts with its `id` alone: one without
    /// an id can never get its result. A prompt, the note that the user
    /// broke the turn off, the summary of a shortened session and a message
    /// of the agent that closes without a tool call end every open call.
    ///
    /// `None` also if the newest open call has a name that is not plain:
    /// longer than [`MAX_RUNNING_NAME`], or anything but ASCII letters,
    /// digits, `_`, `-` and `.`. Such a name is not cleaned and shown; it
    /// is not shown at all.
    pub last_open_call: Option<RunningCall>,
    /// How many of the open tool calls of the agent start a subagent (a
    /// tool of [`SUBAGENT_TOOLS`]), by the same rules as
    /// [`Transcript::last_open_call`]: a call with its `id` and without a
    /// result yet, ended by a prompt, the note that the user broke the turn
    /// off, the summary of a shortened session and a message of the agent
    /// that closes without a tool call. What the agent and a subagent said
    /// to each other does not count. At most [`MAX_OPEN_CALLS`].
    pub open_subagents: usize,
}

/// What one side said before the other did: a prompt of the user, or one
/// message of the agent, which Claude Code writes as several entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub role: Role,
    /// When the first entry of the turn was written, in milliseconds since
    /// the Unix epoch; `None` if the entry names no time that can be read.
    pub time_ms: Option<u64>,
    /// What was said, in its order. Never empty.
    pub parts: Vec<Part>,
}

/// Who speaks in a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Agent,
}

/// A piece of a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Text as the agent wrote it: Markdown, byte for byte. For the user:
    /// what the user typed, without what Claude Code added to it and
    /// without spaces around it.
    Text(String),
    /// A tool the agent called: its name, and on what it was called.
    ///
    /// The name is cleaned to one line and cut ([`MAX_TOOL_NAME`]). `on` is
    /// not cleaned: it is the text as it was written, line breaks, control
    /// characters and characters without width included, cut only past
    /// [`MAX_TOOL_BYTES`] (then it ends with [`TOOL_CUT_MARK`]). Who shows
    /// it makes it fit to be shown; it is never put on a screen or into a
    /// log as it is. Empty for a tool this crate does not know.
    Tool { name: String, on: String },
}

/// Reads a session file, or the end of one. Lines that are no entries of a
/// kind this crate knows are left out and counted; nothing in a file makes
/// this fail or panic. See the top of this file.
pub fn read(jsonl: &str) -> Transcript {
    read_with_ending(jsonl).0
}

/// Like [`read`], and also tells how the file ends, which is what
/// [`crate::state::state`] needs beside the turns.
pub fn read_with_ending(jsonl: &str) -> (Transcript, Ending) {
    read_bytes(jsonl.as_bytes())
}

/// Like [`read_with_ending`], for the bytes of a file as they are: bytes
/// that are no UTF-8 are replaced by U+FFFD and the line is read all the
/// same. The end of a file may start in the middle of a character.
pub fn read_bytes(jsonl: &[u8]) -> (Transcript, Ending) {
    read_end_bytes(jsonl, false)
}

/// Like [`read_bytes`], for the end of a file. `starts_inside` says that
/// the bytes do not start where the file starts: then the first piece, up
/// to the first line break, is the rest of a line whose start was not
/// read. It is left out and counted as skipped, never as damaged: nothing
/// is wrong with the file.
pub fn read_end_bytes(jsonl: &[u8], starts_inside: bool) -> (Transcript, Ending) {
    let mut reader = Reader::default();
    let (newest, cut) = newest_part(jsonl);
    if cut {
        reader.skipped += 1;
    }
    let mut lines = newest.split(|byte| *byte == b'\n').peekable();
    // What `newest_part` cut starts at a whole line already.
    if starts_inside && !cut && lines.next().is_some() {
        reader.skipped += 1;
    }
    while let Some(line) = lines.next() {
        // The last piece has no line break after it: if it cannot be read,
        // it may be a line that is still being written.
        let open = lines.peek().is_none();
        reader.line(line, open);
    }
    reader.finish()
}

/// The last answer of the agent as one text, for "copy the last answer":
/// the texts of the last message in which the agent wrote any text, with an
/// empty line between them. Empty lines before a text and spaces after it
/// are left out; inside, every text is as it was written. `None` if the
/// agent wrote no text.
///
/// While the agent works this is what it said last, not yet its closing
/// answer; [`crate::state::state`] tells the two apart.
pub fn last_answer(transcript: &Transcript) -> Option<String> {
    transcript
        .turns
        .iter()
        .rev()
        .filter(|turn| turn.role == Role::Agent)
        .find_map(|turn| {
            let texts: Vec<&str> = turn
                .parts
                .iter()
                .filter_map(|part| match part {
                    Part::Text(text) => Some(without_empty_lines_around(text)),
                    Part::Tool { .. } => None,
                })
                .filter(|text| !text.is_empty())
                .collect();
            (!texts.is_empty()).then(|| texts.join("\n\n"))
        })
}

/// `text` without the lines of nothing but spaces at its start and without
/// the spaces at its end. The indentation of its first line stays: in
/// Markdown it can mean a code block.
fn without_empty_lines_around(text: &str) -> &str {
    let text = text.trim_end();
    let spaces_before = text.len() - text.trim_start().len();
    match part(text, ..spaces_before).rfind('\n') {
        Some(line_break) => part(text, line_break + 1..),
        None => text,
    }
}

/// The part of `jsonl` that is read, and whether something before it was
/// left out: at most the last [`MAX_READ_BYTES`], from the start of the
/// first whole line in them.
fn newest_part(jsonl: &[u8]) -> (&[u8], bool) {
    if jsonl.len() <= MAX_READ_BYTES {
        return (jsonl, false);
    }
    let start = jsonl.len() - MAX_READ_BYTES;
    let end = &jsonl[start..];
    if jsonl[start - 1] == b'\n' {
        return (end, true);
    }
    // The cut goes through a line: what is left of it is not read either.
    let first_whole_line = end
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(end.len(), |line_break| line_break + 1);
    (&end[first_whole_line..], true)
}

/// The fields of a line that are read. Every other field is passed over
/// without being kept. A field may hold anything: what is not of the
/// expected type counts as not there, it does not cost the line.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type", default)]
    kind: Value,
    /// Claude Code marks what it wrote itself in the name of the user.
    #[serde(rename = "isMeta", default)]
    is_meta: Value,
    /// The summary Claude Code writes when it shortens a long session.
    #[serde(rename = "isCompactSummary", default)]
    is_compact_summary: Value,
    /// Claude Code marks what was said between the agent and a subagent it
    /// started.
    #[serde(rename = "isSidechain", default)]
    is_sidechain: Value,
    #[serde(default)]
    timestamp: Value,
    #[serde(default)]
    message: Value,
}

/// A turn, and how many lines of the file it was made of.
struct Kept {
    turn: Turn,
    lines: usize,
}

#[derive(Default)]
struct Reader {
    turns: VecDeque<Kept>,
    skipped: usize,
    damaged: usize,
    ending: Ending,
    /// The id of the message of the agent that the last turn was made of.
    /// Empty if that turn is of the user or the message has no id: an entry
    /// with the same id then continues the turn.
    open_message: String,
    /// The tool calls of the agent without their result, the newest last.
    open_calls: VecDeque<OpenCall>,
}

/// A tool call whose result is not read yet.
struct OpenCall {
    /// Its id, which the result names. Never empty.
    id: String,
    /// What is shown of it; `None` if its name is not plain.
    call: Option<RunningCall>,
    /// Whether it starts a subagent: its tool is one of [`SUBAGENT_TOOLS`].
    starts_subagent: bool,
}

impl Reader {
    /// Reads one line. `open` says that no line break follows it in what
    /// was read.
    fn line(&mut self, line: &[u8], open: bool) {
        let line = line.trim_ascii();
        if line.is_empty() {
            return;
        }
        // An entry is an object. Without this check a list would be read as
        // the fields of `Line` in their order.
        if line.len() > MAX_LINE_BYTES || line.first() != Some(&b'{') {
            self.unreadable(open);
            return;
        }
        let Ok(entry) = serde_json::from_str::<Line>(&String::from_utf8_lossy(line)) else {
            self.unreadable(open);
            return;
        };
        // What the agent and a subagent said to each other is not what the
        // agent told the user, and it says nothing about how the turn of
        // the agent stands: the agent waits for its tool all the while.
        if is_true(&entry.is_sidechain) {
            self.skipped += 1;
            return;
        }
        match entry.kind.as_str() {
            Some("user") => self.user(&entry),
            Some("assistant") => self.agent(&entry),
            _ => self.skipped += 1,
        }
    }

    /// A line that is no entry. It is damage, unless it is the line at the
    /// very end without a line break: that one may still be on its way.
    fn unreadable(&mut self, open: bool) {
        self.skipped += 1;
        if !open {
            self.damaged += 1;
        }
    }

    /// An entry in the name of the user: a prompt, the result of a tool, or
    /// something Claude Code wrote itself.
    fn user(&mut self, entry: &Line) {
        if is_true(&entry.is_meta) {
            return;
        }
        let content = entry.message.get("content");
        self.close_calls(content);
        let texts = texts_of(content);
        let broken_off = texts
            .iter()
            .any(|text| text.trim_start().starts_with(BROKEN_OFF));
        self.ending = if broken_off {
            // A call the user broke off has no result, and runs no more.
            self.open_calls.clear();
            Ending::BrokenOff
        } else {
            Ending::ForAgent
        };
        if is_true(&entry.is_compact_summary) {
            self.open_calls.clear();
            return;
        }
        let typed: Vec<String> = texts
            .iter()
            .copied()
            .map(typed_by_the_user)
            .filter(|text| !text.is_empty())
            .collect();
        if typed.is_empty() {
            return;
        }
        // A new prompt: what was called before it is over.
        self.open_calls.clear();
        self.open_message.clear();
        self.push(Turn {
            role: Role::User,
            time_ms: time_of(&entry.timestamp),
            parts: vec![Part::Text(typed.join("\n\n"))],
        });
    }

    /// An entry of the agent: one or more blocks of one message.
    fn agent(&mut self, entry: &Line) {
        let content = entry.message.get("content");
        let mut parts = Vec::new();
        let mut calls_tool = false;
        match content {
            Some(Value::String(text)) if !text.trim().is_empty() => {
                parts.push(Part::Text(text.clone()));
            }
            Some(Value::Array(blocks)) => {
                for block in blocks {
                    match kind_of(block) {
                        Some("text") => {
                            let text = block.get("text").and_then(Value::as_str);
                            if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
                                parts.push(Part::Text(text.to_owned()));
                            }
                        }
                        Some("tool_use") => {
                            calls_tool = true;
                            parts.push(tool_part(block));
                            self.open_call(block, &entry.timestamp);
                        }
                        // Thoughts, and whatever else a message may hold.
                        _ => {}
                    }
                }
            }
            _ => {}
        }

        // The rules of the Go version; see `crate::state::state`.
        let stop_reason = entry
            .message
            .get("stop_reason")
            .and_then(Value::as_str)
            .unwrap_or("");
        if calls_tool {
            self.ending = Ending::ToolCall;
        } else if stop_reason == "tool_use" {
            self.ending = Ending::ToolAnnounced;
        } else if !stop_reason.is_empty() {
            self.ending = Ending::Answer;
            // The turn is over: no call of it runs on.
            self.open_calls.clear();
        } else if content.is_some_and(|content| !content.is_null()) {
            // No reason for stopping: the end of a turn in an older file,
            // or a block in the middle of a message. Whoever reads the
            // file again and again tells the two apart
            // ([`Ending::Unclosed`]). The calls are closed as at the end
            // of a turn, as they always were here.
            self.ending = Ending::Unclosed;
            self.open_calls.clear();
        }

        if parts.is_empty() {
            return;
        }
        let id = entry
            .message
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("");
        let continues = !id.is_empty()
            && id == self.open_message
            && self
                .turns
                .back()
                .is_some_and(|last| last.turn.role == Role::Agent);
        if continues {
            if let Some(last) = self.turns.back_mut() {
                last.turn.parts.append(&mut parts);
                last.lines += 1;
            }
            return;
        }
        self.open_message.clear();
        self.open_message.push_str(id);
        self.push(Turn {
            role: Role::Agent,
            time_ms: time_of(&entry.timestamp),
            parts,
        });
    }

    /// Keeps a tool call of the agent as open until its result comes. A
    /// call without an id is not kept: no result could ever close it.
    fn open_call(&mut self, block: &Value, timestamp: &Value) {
        let id = block.get("id").and_then(Value::as_str).unwrap_or("");
        if id.is_empty() {
            return;
        }
        let name = block.get("name").and_then(Value::as_str);
        let starts_subagent = name.is_some_and(|name| SUBAGENT_TOOLS.contains(&name));
        let call = name
            .filter(|name| is_plain_name(name))
            .map(|name| RunningCall {
                name: name.to_owned(),
                since_ms: time_of(timestamp),
            });
        self.open_calls.push_back(OpenCall {
            id: id.to_owned(),
            call,
            starts_subagent,
        });
        if self.open_calls.len() > MAX_OPEN_CALLS {
            self.open_calls.pop_front();
        }
    }

    /// Takes every call whose result is in `content` off the open calls.
    fn close_calls(&mut self, content: Option<&Value>) {
        let Some(Value::Array(blocks)) = content else {
            return;
        };
        let results = blocks
            .iter()
            .filter(|block| kind_of(block) == Some("tool_result"))
            .filter_map(|block| block.get("tool_use_id").and_then(Value::as_str));
        for id in results {
            self.open_calls.retain(|open| open.id != id);
        }
    }

    /// Adds a turn. Of more than [`MAX_TURNS`] the oldest goes, and its
    /// lines are counted as skipped.
    fn push(&mut self, turn: Turn) {
        self.turns.push_back(Kept { turn, lines: 1 });
        if self.turns.len() > MAX_TURNS {
            if let Some(oldest) = self.turns.pop_front() {
                self.skipped += oldest.lines;
            }
        }
    }

    fn finish(self) -> (Transcript, Ending) {
        let open_subagents = self
            .open_calls
            .iter()
            .filter(|open| open.starts_subagent)
            .count();
        let transcript = Transcript {
            turns: self.turns.into_iter().map(|kept| kept.turn).collect(),
            skipped: self.skipped,
            damaged: self.damaged,
            last_open_call: self
                .open_calls
                .into_iter()
                .next_back()
                .and_then(|open| open.call),
            open_subagents,
        };
        (transcript, self.ending)
    }
}

/// Whether a field is the JSON value `true`.
fn is_true(field: &Value) -> bool {
    field.as_bool() == Some(true)
}

/// The time an entry names, if it can be read.
fn time_of(timestamp: &Value) -> Option<u64> {
    timestamp.as_str().and_then(rfc3339_ms)
}

/// Whether the name of a tool can be shown as it is: at most
/// [`MAX_RUNNING_NAME`] characters, and nothing but ASCII letters, digits,
/// `_`, `-` and `.`. The tools of Claude Code and of MCP servers are named
/// so; a name with anything else in it is shown nowhere.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_RUNNING_NAME
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// The kind of a block of a message.
fn kind_of(block: &Value) -> Option<&str> {
    block.get("type").and_then(Value::as_str)
}

/// The texts in what a message holds: its one text, or the text of every
/// block of text in it, in their order.
fn texts_of(content: Option<&Value>) -> Vec<&str> {
    match content {
        Some(Value::String(text)) => vec![text.as_str()],
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|block| kind_of(block) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect(),
        _ => Vec::new(),
    }
}

/// What the user typed, out of a text that Claude Code stored in the name
/// of the user; empty if the user typed none of it. The rules of the Go
/// version:
///
/// - A text that starts like something Claude Code or its surroundings
///   wrote ([`NOT_TYPED`]) is not of the user at all.
/// - Of pasted text the text stays and the tags around it go.
/// - A reminder that Claude Code added after the prompt goes, with all that
///   follows it.
/// - No spaces stay around the rest.
fn typed_by_the_user(text: &str) -> String {
    let text = text.trim();
    if NOT_TYPED.iter().any(|start| text.starts_with(*start)) {
        return String::new();
    }
    let text = without_paste_tags(text);
    let prompt = match text.find(REMINDER) {
        Some(reminder) if reminder > 0 => part(&text, ..reminder),
        _ => text.as_str(),
    };
    prompt.trim().to_owned()
}

/// `text` without the tags that Claude Code puts around pasted text: from
/// `<pasted_content` or `</pasted_content` to the next `>`. Without that
/// `>` it is no tag and stays.
fn without_paste_tags(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(bracket) = rest.find('<') {
        let (before, from_bracket) = rest.split_at(bracket);
        kept.push_str(before);
        let after_tag = PASTE_TAGS
            .iter()
            .find_map(|tag| from_bracket.strip_prefix(*tag))
            .and_then(|inside| inside.split_once('>'))
            .map(|(_, after)| after);
        match after_tag {
            Some(after) => rest = after,
            None => {
                kept.push('<');
                rest = part(from_bracket, 1..);
            }
        }
    }
    kept.push_str(rest);
    kept
}

/// A tool call as a part: the name of the tool, cleaned to one line of
/// limited length, and on what it was called, unchanged up to
/// [`MAX_TOOL_BYTES`]. See [`Part::Tool`].
fn tool_part(block: &Value) -> Part {
    let name = block.get("name").and_then(Value::as_str).unwrap_or("");
    let on = called_on(name, block.get("input"));
    Part::Tool {
        name: one_line(name, MAX_TOOL_NAME),
        on: unchanged_up_to(&on, MAX_TOOL_BYTES, TOOL_CUT_MARK),
    }
}

/// Whether the text of a [`Part::Tool`] that says on what the tool was
/// called is only the beginning of what was written: it was longer than
/// [`MAX_TOOL_BYTES`] and ends with [`TOOL_CUT_MARK`].
pub fn tool_text_was_cut(on: &str) -> bool {
    on.len() > MAX_TOOL_BYTES
}

/// On what a tool of Claude Code was called: the field of its input that
/// says the most. Empty for a tool this crate does not know and for input
/// of another shape. The name counts as it is written.
///
/// The fields are those of the Go version, with these differences: a shell
/// command is named by the command itself and only without one by the
/// description the agent gave (the description is what the agent claims,
/// the command is what runs); a file is named by its whole path, not by
/// its name alone; and a question to the user is named by the question.
fn called_on<'a>(name: &str, input: Option<&'a Value>) -> Cow<'a, str> {
    let on = match name {
        "Bash" => {
            let command = field_of(input, "command");
            if command.trim().is_empty() {
                field_of(input, "description")
            } else {
                command
            }
        }
        "Read" | "Write" | "Edit" | "MultiEdit" => field_of(input, "file_path"),
        "NotebookEdit" => field_of(input, "notebook_path"),
        "Grep" | "Glob" => field_of(input, "pattern"),
        "WebFetch" => field_of(input, "url"),
        "WebSearch" => field_of(input, "query"),
        "Skill" => field_of(input, "skill"),
        "Task" | "Agent" => {
            let agent = field_of(input, "subagent_type");
            let task = field_of(input, "description");
            if !agent.is_empty() && !task.is_empty() {
                return Cow::Owned(format!("{agent}: {task}"));
            }
            if agent.is_empty() {
                task
            } else {
                agent
            }
        }
        "AskUserQuestion" => input
            .and_then(|input| input.get("questions"))
            .and_then(Value::as_array)
            .and_then(|questions| questions.first())
            .and_then(|question| question.get("question"))
            .and_then(Value::as_str)
            .unwrap_or(""),
        _ => "",
    };
    Cow::Borrowed(on)
}

/// A field of the input of a tool, if it is a text; empty otherwise.
fn field_of<'a>(input: Option<&'a Value>, key: &str) -> &'a str {
    input
        .and_then(|input| input.get(key))
        .and_then(Value::as_str)
        .unwrap_or("")
}
