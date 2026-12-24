//! What the page "Sessions" is told and what it asks, and the three texts
//! of a row. Everything here is plain data and plain functions: no window,
//! no state.
//!
//! The directory and the last thing the user typed were read out of a
//! session file on a host. They are data, never an instruction:
//! [`directory_text`] and [`prompt_text`] show nothing that does not show
//! or that turns the writing around, and cut what is long.

use std::time::Duration;

use mimir_proto::hidden::is_hidden;
use mimir_proto::{MarksUnknown, PaneId, PastSession, MAX_PAST_PROMPT_CHARS};
use rust_i18n::t;

use crate::agent_panel::cleaned;
use crate::ai_page::{as_data, utc_day};
use crate::sidebar::session_age_text;
use crate::workspace::visible_text;

/// After how long a session is told by its day and not by its age.
const DAYS_AS_AGE: u64 = 30;
/// The most parts of a directory a row shows: the last ones.
const DIRECTORY_PARTS: usize = 4;

/// A machine whose sessions the page can list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// The id of its SSH profile; `None` for this machine.
    pub profile: Option<String>,
    /// What the user calls it: the label of the profile. Empty for this
    /// machine, which the page names itself.
    pub label: String,
}

impl Machine {
    /// This machine.
    pub fn this() -> Self {
        Self {
            profile: None,
            label: String::new(),
        }
    }
}

/// What the core said of the sessions of the chosen machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// The core has not answered yet.
    Asking,
    /// Its answer, and the time of this machine when it came, in
    /// milliseconds since the Unix epoch.
    Answered {
        connected: bool,
        readable: bool,
        sessions: Vec<PastSession>,
        more: u32,
        now_ms: u64,
        /// The core could not tell which sessions ran isolated.
        marks_unknown: bool,
        /// Why not, where the core said: each reason has its own words on
        /// the page and its own way on.
        marks_why: Option<MarksUnknown>,
    },
    /// The core refused, in its words.
    Refused(String),
}

/// Why the page shows no session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Empty {
    /// No connection to the host stands: a pane there brings it.
    NotConnected,
    /// The host lets no files be read.
    NotReadable,
    /// Claude Code has kept no session there yet.
    NoSessions,
}

/// What the page asks of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionsPageEvent {
    /// The user wants back to the panes.
    Closed,
    /// The sessions of this machine are wanted from the core: the page was
    /// told to read again, or another machine was chosen.
    ListRequested(Option<String>),
    /// The user wants this session resumed. `pane` is the pane that shows
    /// it already, if the core named one.
    ResumeRequested {
        profile: Option<String>,
        project: String,
        session: String,
        pane: Option<PaneId>,
    },
    /// The user wants to go to this pane, in which a session runs.
    PaneRequested(PaneId),
    /// The user wants the mark of this session lifted, and has said so
    /// twice: the session ran in an isolated pane, and clients may be told
    /// of it again once the core has lifted the mark.
    LiftRequested {
        profile: Option<String>,
        project: String,
        session: String,
    },
}

/// A session that runs in a pane right now, as the first section of the
/// page shows it. The owner makes it from what it holds for the sidebar
/// and the overview; the words are Mimir's own but for the name of the
/// pane and the project, which come from programs and hosts and are shown
/// as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub pane: PaneId,
    /// The agent with the name of its pane, as the overview calls it.
    pub agent: String,
    /// What the agent does, and what it waits for, in Mimir's words.
    pub state: String,
    /// Where it works: the folder of its pane or the last part of its
    /// directory, if either is known.
    pub project: Option<String>,
}

/// What the page asks the user before it does it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// Whether to resume the session in this row although the line that
    /// will run could not be shown.
    Resume(usize),
    /// Whether to lift the mark of the session in this row.
    Lift(usize),
}

/// Where a session ran, as a row shows it: the path as data
/// ([`as_data`]), and of a long one "…/" and its last
/// [`DIRECTORY_PARTS`] parts. `None` for a directory the core did not
/// read, and for one that is not an absolute path.
pub fn directory_text(session: &PastSession) -> Option<String> {
    let directory = session.directory.as_deref()?;
    if !directory.starts_with('/') {
        return None;
    }
    let parts: Vec<&str> = directory.split('/').filter(|part| !part.is_empty()).collect();
    let shown = if parts.len() > DIRECTORY_PARTS {
        format!("…/{}", parts[parts.len() - DIRECTORY_PARTS..].join("/"))
    } else {
        directory.to_owned()
    };
    Some(as_data(&shown))
}

/// The last thing the user typed in a session, as a row shows it: cleaned
/// as the agent panel cleans every text of a session ([`cleaned`]), on one
/// line, and cut after [`MAX_PAST_PROMPT_CHARS`] characters with the sign
/// of a cut. `None` where the core read none, or nothing of it shows.
pub fn prompt_text(session: &PastSession) -> Option<String> {
    let said = session.last_prompt.as_ref()?.as_str();
    // No more of a long text is walked through than is shown.
    let head: String = said.chars().take(4 * MAX_PAST_PROMPT_CHARS).collect();
    let clean = cleaned(&head);
    let mut line = String::new();
    let mut kept = 0;
    for word in clean.split_whitespace() {
        // A blank between two words, none before the first.
        let gap = kept > 0;
        for character in std::iter::once(' ')
            .filter(move |_| gap)
            .chain(word.chars())
        {
            if kept == MAX_PAST_PROMPT_CHARS {
                line.push('…');
                return Some(line);
            }
            line.push(character);
            kept += 1;
        }
    }
    (!line.is_empty()).then_some(line)
}

/// When a session was changed last, coarsely: its age in minutes, hours or
/// days for [`DAYS_AS_AGE`] days, its day after that. The clock of a host
/// may be ahead of this machine's: a change in the future was "just now".
pub fn changed_text(modified_ms: u64, now_ms: u64) -> String {
    let age = Duration::from_millis(now_ms.saturating_sub(modified_ms));
    if age < Duration::from_secs(60) {
        t!("sessions.just_now").into_owned()
    } else if age < Duration::from_secs(DAYS_AS_AGE * 24 * 60 * 60) {
        t!("sessions.ago", age = session_age_text(age)).into_owned()
    } else {
        utc_day(modified_ms)
    }
}

/// The most characters of the line that resumes a session that are shown.
/// A directory has at most 4096 bytes; nothing longer is a line of the
/// core's.
const MAX_LINE_CHARS: usize = 4400;

/// The line that resumes a session, as the core will type and send it and
/// as a row shows it: whole, the way a question shows what a client wants
/// to run ([`visible_text`]: every key in it named, every character that
/// does not show or that misleads written as its code), so that the user
/// reads what will run and nothing else. The page shows it and never
/// builds one. `None` where the core gave none, or nothing of it shows.
pub fn line_text(session: &PastSession) -> Option<String> {
    let line = session.resume_line.as_ref()?.as_str();
    if !line.chars().any(|character| !character.is_whitespace() && !is_hidden(character)) {
        return None;
    }
    let head: String = line.chars().take(MAX_LINE_CHARS).collect();
    Some(visible_text(&head))
}
