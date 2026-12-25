//! What an earlier session of Claude Code says of itself, for the list of
//! sessions that can be resumed (docs/SPEC.md, "Seite Sitzungen: frühere
//! Sitzungen fortsetzen").
//!
//! Three things are told of a session beyond what the listing of its file
//! says: its id (the name of the file), the directory it ran in, and what
//! the user typed last. The last two are read from the end of the file,
//! which the caller hands over as bytes, like everything else in this
//! crate.
//!
//! All of it is data from a file that an agent wrote, on a host that may
//! be hostile, and two of the three become part of a command line
//! (`cd '<directory>' && claude --resume <id>`). So:
//!
//! - an id counts only in the narrow form [`mimir_proto::is_agent_session_id`]
//!   takes, in which no character means anything to a shell;
//! - a directory counts only as an absolute path of clean text
//!   ([`is_resumable_directory`]) **and** only if it is the directory the
//!   file lies in the project directory of: the name Claude Code derives
//!   from it ([`crate::project_directory_name`]) has to be the name of that
//!   directory. A file cannot send anybody to a place that does not fit
//!   where the file is;
//! - the prompt is cut to one clean line.
//!
//! Nothing here fails or panics on what a file holds, and nothing is
//! followed. The Go version read the title, the first prompt and the cost
//! of a session too (`agentsvc/offline.go`); none of that is here yet.

use mimir_proto::hidden::misleads;
use mimir_proto::{is_agent_session_id, MAX_PAST_PROMPT_CHARS};
use serde::Deserialize;
use serde_json::Value;

use crate::claude::{is_session_name, project_directory_name, SESSION_ENDING};
use crate::line::one_line;
use crate::time::rfc3339_ms;
use crate::transcript::{read_bytes, Part, Role, MAX_LINE_BYTES};

/// The longest directory a session is resumed in, in bytes: what Linux
/// takes for a path.
pub const MAX_RESUME_DIRECTORY_BYTES: usize = 4096;

/// What the end of a session file says of the session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PastSummary {
    /// The directory the session ran in, if the file names one that fits
    /// its place ([`summary`]).
    pub directory: Option<String>,
    /// What the user typed last: one line of at most
    /// [`MAX_PAST_PROMPT_CHARS`] characters, never empty.
    pub last_prompt: Option<String>,
    /// The earliest time any line of what was read names (`timestamp`), in
    /// milliseconds since the Unix epoch, by the clock of the machine the
    /// agent ran on. It says when the session began only if what was read
    /// is the whole file; that is the caller's to know. `None` if no line
    /// names a time, or if any line of what was read could hide an earlier
    /// one: a line that cannot be read, or a turn without a time.
    pub earliest_ms: Option<u64>,
}

/// The id of the session a file of this name holds: the name without its
/// ending. `None` if the name is no session ([`is_session_name`]) or the
/// id has not the form of one ([`is_agent_session_id`]).
pub fn session_id(file_name: &str) -> Option<&str> {
    if !is_session_name(file_name) {
        return None;
    }
    file_name
        .strip_suffix(SESSION_ENDING)
        .filter(|id| is_agent_session_id(id))
}

/// The name of the file that holds the session of this id. `None` if the
/// id has not the form of one.
pub fn session_file_name(id: &str) -> Option<String> {
    let name = format!("{id}{SESSION_ENDING}");
    // Asked through the name, so that both directions keep one rule.
    (session_id(&name) == Some(id)).then_some(name)
}

/// Whether a directory is one a session is resumed in: an absolute path of
/// at most [`MAX_RESUME_DIRECTORY_BYTES`] bytes without a character that
/// misleads whoever reads it ([`mimir_proto::hidden::misleads`]): no
/// control character (a line break typed into a shell is Enter), none
/// that hides or turns the writing around, no blank that is not the plain
/// one, no letter written from right to left. The user reads the line
/// before sending it, and it has to be what it looks like (finding RS-9
/// of the review of the earlier sessions). A directory with such a name
/// is not resumed by Mimir; the user types that line themselves.
pub fn is_resumable_directory(directory: &str) -> bool {
    directory.starts_with('/')
        && directory.len() <= MAX_RESUME_DIRECTORY_BYTES
        && !directory.chars().any(misleads)
}

/// The one field of a line that names where the session ran. A field may
/// hold anything: what is no text counts as not there.
#[derive(Deserialize)]
struct Where {
    #[serde(default)]
    cwd: Value,
}

/// What the end of a session file says of its session. `end` is the last
/// bytes of the file (or all of it); it may start in the middle of a line
/// and of a character. `project` is the name of the directory the file
/// lies in, below the projects of Claude Code.
///
/// The directory is the `cwd` of the last line that names one that is
/// resumable ([`is_resumable_directory`]) and belongs to `project`. A line
/// that names another directory (the agent changed it, or the file lies)
/// is passed over: the search goes on towards the start. Lines that are no
/// JSON object, and lines longer than [`MAX_LINE_BYTES`], are passed over
/// too.
///
/// The prompt is that of the last turn of the user in what was read
/// ([`crate::transcript`]: what the user typed, without what Claude Code
/// wrote in their name).
pub fn summary(end: &[u8], project: &str) -> PastSummary {
    PastSummary {
        directory: resume_directory(end, project),
        last_prompt: last_prompt_in(end),
        earliest_ms: earliest_in(end),
    }
}

/// The fields of a line that say when it was written and whether it is a
/// turn. A field may hold anything: what is no text counts as not there.
#[derive(Deserialize)]
struct When {
    #[serde(default)]
    timestamp: Value,
    #[serde(rename = "type", default)]
    kind: Value,
}

/// See [`PastSummary::earliest_ms`]: the earliest of the times the lines
/// name, not the time of the first line, so that lines in any order say
/// the same.
///
/// `None` as soon as one line could hide an earlier time (finding R5-L5 of
/// the review of the earlier sessions): a line that is no JSON object, one
/// longer than [`MAX_LINE_BYTES`], one whose time does not read, or a turn
/// of the user or the agent that names none. Such a line may have been
/// written before every time that was read, and "the session did not
/// begin before" would be a guess. Lines of other kinds without a time
/// (what Claude Code notes for itself: the mode, a summary) say nothing
/// anybody typed or answered and are passed over.
fn earliest_in(end: &[u8]) -> Option<u64> {
    let mut earliest: Option<u64> = None;
    for line in end.split(|byte| *byte == b'\n') {
        let line = line.trim_ascii();
        if line.is_empty() {
            continue;
        }
        if line.len() > MAX_LINE_BYTES || line.first() != Some(&b'{') {
            return None;
        }
        let named: When = serde_json::from_slice(line).ok()?;
        let turn = matches!(named.kind.as_str(), Some("user" | "assistant"));
        match &named.timestamp {
            Value::Null if !turn => {}
            Value::String(time) => {
                let time = rfc3339_ms(time)?;
                earliest = Some(earliest.map_or(time, |so_far| so_far.min(time)));
            }
            _ => return None,
        }
    }
    earliest
}

/// The directory alone, as [`summary`] finds it: for the moment a session
/// is resumed, when nothing else of the file is wanted.
pub fn resume_directory(end: &[u8], project: &str) -> Option<String> {
    end.rsplit(|byte| *byte == b'\n').find_map(|line| {
        let line = line.trim_ascii();
        // An entry is an object; a list would be read as the fields of
        // `Where` in their order.
        if line.len() > MAX_LINE_BYTES || line.first() != Some(&b'{') {
            return None;
        }
        let named: Where = serde_json::from_slice(line).ok()?;
        let directory = named.cwd.as_str()?;
        (is_resumable_directory(directory) && project_directory_name(directory) == project)
            .then(|| directory.to_owned())
    })
}

/// See [`summary`].
fn last_prompt_in(end: &[u8]) -> Option<String> {
    let (transcript, _) = read_bytes(end);
    transcript
        .turns
        .iter()
        .rev()
        .filter(|turn| turn.role == Role::User)
        .find_map(|turn| {
            turn.parts.iter().find_map(|part| match part {
                // One less than the most: the mark of a cut counts too.
                Part::Text(text) => Some(one_line(text, MAX_PAST_PROMPT_CHARS - 1)),
                Part::Tool { .. } => None,
            })
        })
        .filter(|line| !line.is_empty())
}
