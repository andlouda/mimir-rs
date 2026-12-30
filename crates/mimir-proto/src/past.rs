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
/// instruction. No client of the control interface is told of an earlier
/// session at all: the core refuses its request.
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
    /// Resuming this session opens its pane isolated (`docs/SPEC.md`,
    /// "Fortsetzen, isoliert"): a pane of its machine ran isolated while
    /// the session may have been written, as far as the records of
    /// isolated panes and the listing tell, or that cannot be decided. The
    /// core decides it; the window isolates the new pane before it asks
    /// for the line. A message without the field reads as `true`: what is
    /// not said is not known.
    #[serde(default = "undecided")]
    pub resume_isolated: bool,
}

/// What a session's row reads where nothing says whether its pane must
/// open isolated: it must.
fn undecided() -> bool {
    true
}

/// How a pane came to run isolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolatedBy {
    /// The user isolated it in the window. In an entry of before 30 December
    /// 2026 also where Mimir did so for a session it resumed isolated.
    User,
    /// It began isolated: it shows a session that was isolated when its
    /// last pane went, or its profile is one of a server.
    Began,
    /// Mimir isolated it because it could not rule out that its session ran
    /// isolated ([`crate::IsolatedHow::Unproven`]).
    Unproven,
}

/// How the isolation of a pane ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationEnd {
    /// The user lifted it.
    Lifted,
    /// The pane went while it was isolated.
    PaneGone,
}

/// The record that a pane runs or ran isolated, as the user reads it on
/// the page of sessions ([`crate::Request::IsolatedPaneRecords`]): which
/// pane, where, from when to when, how it began and ended. Nothing from the
/// pane: no session, no directory, no title, no text. It documents; it
/// decides nothing about what a client of the control interface may see.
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
    /// How it came to run isolated.
    pub by: IsolatedBy,
    /// How the isolation ended; left out while it runs, and where an
    /// earlier run of Mimir ended without saying (then `until_ms` is
    /// missing too, and the page says that the end is not known).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<IsolationEnd>,
}
