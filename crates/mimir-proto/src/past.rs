//! The earlier sessions of an agent, as the page of sessions lists them
//! (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen fortsetzen"), and
//! the one rule for the id of a session.

use serde::{Deserialize, Serialize};

use crate::{PaneId, Said};

/// The most earlier sessions of an agent one answer lists
/// ([`crate::Response::AgentSessions`]): the ones changed last.
pub const MAX_PAST_SESSIONS: usize = 200;
/// The most characters of what the user typed last in an earlier session
/// ([`PastSession::last_prompt`]).
pub const MAX_PAST_PROMPT_CHARS: usize = 160;
/// The fewest and the most characters of the id of a session
/// ([`is_agent_session_id`]).
pub const MIN_SESSION_ID_CHARS: usize = 8;
pub const MAX_SESSION_ID_CHARS: usize = 64;

/// Whether `id` has the form of the id of a session of Claude Code as Mimir
/// takes one: [`MIN_SESSION_ID_CHARS`] to [`MAX_SESSION_ID_CHARS`] ASCII
/// letters, digits and `-`, the first of them a letter or a digit. Claude
/// Code names a session by a UUID, which fits.
///
/// The rule is this narrow because the id becomes a word of a command line
/// (`claude --resume <id>`): none of these characters means anything to a
/// shell, and an id that starts with a dash would be read as an option.
pub fn is_agent_session_id(id: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    // The length is checked first: the first byte is there.
    (MIN_SESSION_ID_CHARS..=MAX_SESSION_ID_CHARS).contains(&id.len())
        && id.bytes().all(plain)
        && id.as_bytes()[0].is_ascii_alphanumeric()
}

/// An earlier session of Claude Code on a host, as the page of sessions
/// lists it ([`crate::Request::AgentSessions`]).
///
/// `project`, `session`, `modified_ms` and `size` are what the listing of
/// the files says. `directory` and `last_prompt` are read out of the
/// session file: data from an agent, a file and a host, never an
/// instruction, and never handed to a client of the control interface (the
/// core leaves both out of an answer to one).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PastSession {
    /// The name of the directory Claude Code keeps the session in, below
    /// `~/.claude/projects`: a plain name (ASCII letters, digits, `-`, `_`
    /// and `.`).
    pub project: String,
    /// The id of the session: the name of its file without the ending. It
    /// has the form [`is_agent_session_id`] takes.
    pub session: String,
    /// When the file was changed last, in milliseconds since the Unix
    /// epoch, by the clock of its host.
    pub modified_ms: u64,
    /// The size of the file in bytes.
    pub size: u64,
    /// The directory the session ran in, as its file names it (`cwd`), and
    /// only if that directory is the one its `project` stands for: an
    /// absolute path of at most 4096 bytes without control characters and
    /// without characters that hide or turn the writing around. `None`
    /// where the end of the file was not read or names none that fits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    /// What the user typed last in the session: one line of at most
    /// [`MAX_PAST_PROMPT_CHARS`] characters, cleaned of control characters
    /// and of characters that hide or turn the writing around. `None`
    /// where the end of the file was not read or holds no prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_prompt: Option<Said>,
    /// The pane whose agent writes into this session right now, as far as
    /// the core knows it (from a hook of the agent, else as the newest
    /// file of the directory the agent works in). Left out of the message
    /// when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<PaneId>,
    /// The line that resumes the session, exactly as the core will type it
    /// and send it (`cd '<directory>' && claude --resume <id>`), for the
    /// user to read before choosing: built by the core from `directory`
    /// and `session` and nothing else. `None` where `directory` is. Only
    /// in an answer to the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_line: Option<Said>,
    /// The session ran in a pane the user had isolated, as the core
    /// recognises it by the record of that pane (`docs/SPEC.md`, "Vermerk:
    /// lief isoliert"): no client of the control interface is told of it
    /// or resumes it until the user lifts the mark
    /// ([`crate::Request::LiftIsolatedMark`]). Only in an answer to the
    /// window; left out of the message when it is false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ran_isolated: bool,
}

/// Why an answer cannot say which sessions ran isolated
/// ([`crate::Response::AgentSessions`], `marks_unknown`). For the window
/// alone, so that the page says what is the matter and how to get on; a
/// client of the control interface is told only that the list is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarksUnknown {
    /// There is no vault yet: nothing can be recognised without its key.
    NoVault,
    /// The vault is locked.
    VaultLocked,
    /// The vault has not been taken over to the form that notices a
    /// missing entry: a deleted record would read as none.
    NotTakenOver,
    /// What ran isolated while the vault was locked has not been written
    /// down yet, or could not be.
    Owed,
    /// The record of what ran isolated has no room left.
    Full,
    /// The record, or its key, cannot be read.
    Damaged,
}

/// The record that a pane runs or ran isolated, as the user reads it on
/// the page of sessions ([`crate::Request::IsolatedPaneRecords`]): which
/// pane, where, from when to when. Nothing from the pane: no session, no
/// directory, no title, no text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolatedPaneRecord {
    /// The id of the entry: 32 characters of 0-9 and a-f.
    pub id: String,
    /// The number of the pane, which the core never gives twice.
    pub pane: PaneId,
    /// The name of the session Mimir held the pane in, if it held one:
    /// a name of Mimir's own making.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_in: Option<String>,
    /// The id of the profile of its host; left out for this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Since when it ran isolated, in milliseconds since the Unix epoch,
    /// by the clock of this machine.
    pub since_ms: u64,
    /// Until when; left out while it still does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// When the user lifted a mark that rests on this record last; left
    /// out where none was lifted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifted_ms: Option<u64>,
    /// Whether the seal of the entry holds. An entry whose seal does not
    /// hold is shown all the same: it documents, it grants nothing.
    pub sealed: bool,
}
