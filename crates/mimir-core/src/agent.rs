//! The agent of a pane: which one runs in it and what its session says.
//!
//! Everything here is asked of the host through its one interface
//! ([`Host`]): the first process of the pane, the processes of the host,
//! the directory the agent works in, and the session file below the home
//! directory of the user. Nothing here knows a path on a machine, `ps`,
//! `tmux` or `ssh`. What the host answers is data: it is read by
//! `mimir-agents`, which neither fails nor follows anything in it.
//!
//! Nothing is kept: every question is answered from the host as it is now.
//! Nothing of a session is written anywhere or printed; the answer carries
//! its texts in [`Said`], which prints as a length.

use mimir_agents::{
    current_session, find_agent, parse_ps, project_directory_name, read_bytes, state, AgentKind,
    AgentState, Part, Role, SessionFile, PROJECTS_DIRECTORY,
};
use mimir_proto::{
    AgentPart, AgentReport, AgentSession, AgentStamp, AgentTurn, ErrorCode, Response, Said,
};

use crate::host::{FileInfo, HomePath, Host, HostError};

/// How much of the end of a session file is read for one answer, at least.
/// A session of a long day is larger; what the user reads is at its end.
pub(crate) const SESSION_END_BYTES: u64 = 4 << 20;
/// In which steps the place moves on from which a long session is read.
const SESSION_STEP_BYTES: u64 = 1 << 20;
/// The directory of Claude Code below the home of the user.
const CLAUDE_DIRECTORY: &str = ".claude";

/// Where the first process of a pane is found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Root {
    /// A program the core started itself: its number.
    Process(u32),
    /// A session on the host: the host says what runs in it.
    Session(String),
}

/// Answers [`mimir_proto::Request::Agent`] for a pane whose first process
/// is `root`.
pub(crate) async fn report(host: &dyn Host, root: Root, known: Option<AgentStamp>) -> Response {
    match find(host, root, known).await {
        Ok(Found::Unchanged) => Response::AgentUnchanged,
        Ok(Found::Agent(agent)) => Response::Agent { agent },
        Err(refusal) => Response::Error {
            code: ErrorCode::Unavailable,
            message: refusal.to_string(),
        },
    }
}

enum Found {
    Agent(Option<AgentReport>),
    Unchanged,
}

async fn find(host: &dyn Host, root: Root, known: Option<AgentStamp>) -> Result<Found, HostError> {
    let first = match root {
        Root::Process(process) => Some(process),
        Root::Session(session) => host.first_process(&session).await?,
    };
    let Some(first) = first else {
        return Ok(Found::Agent(None));
    };
    let listing = host.processes().await?;
    let Some(agent) = find_agent(&parse_ps(&listing), first) else {
        return Ok(Found::Agent(None));
    };
    let kind = kind_of(agent.kind);
    // The directory of the agent itself, not that of the shell it was
    // started from: the agent names its sessions after its own.
    let directory = host.working_directory(agent.pid).await?;
    let without_session = |directory: Option<String>| {
        Found::Agent(Some(AgentReport {
            kind,
            directory,
            session: None,
        }))
    };
    if !agent.kind.has_session_files() {
        return Ok(without_session(directory));
    }
    let Some(place) = directory.as_deref().and_then(sessions_of) else {
        return Ok(without_session(directory));
    };
    let files: Vec<SessionFile> = host
        .list_files(&place)
        .await?
        .into_iter()
        .map(session_file)
        .collect();
    let Some(current) = current_session(&files) else {
        return Ok(without_session(directory));
    };
    let stamp = AgentStamp {
        file: current.name.clone(),
        size: current.size,
        modified_ms: current.modified_ms,
    };
    if known.as_ref() == Some(&stamp) {
        return Ok(Found::Unchanged);
    }
    let Some(file) = file_in(&place, &current.name) else {
        return Ok(without_session(directory));
    };
    // Gone between the listing and now: the agent is there, its session is
    // not.
    let Some(end) = host.read_file_end(&file, end_bytes_for(stamp.size)).await? else {
        return Ok(without_session(directory));
    };
    let (transcript, ending) = read_bytes(&end);
    let session = AgentSession {
        stamp,
        state: state_of(state(&transcript, ending)),
        damaged: u32::try_from(transcript.damaged).unwrap_or(u32::MAX),
        turns: transcript.turns.into_iter().map(turn).collect(),
    };
    Ok(Found::Agent(Some(AgentReport {
        kind,
        directory,
        session: Some(session),
    })))
}

/// How many bytes of the end of a session file of this size are read.
///
/// A file that fits is read whole, with room for what was written since it
/// was listed. Of a longer one the reading starts at a multiple of
/// [`SESSION_STEP_BYTES`], so that it starts at the same place while the
/// file grows: the first turn that is shown then stays the first for a
/// long while and does not move on with every line the agent writes. (Who
/// shows the turns takes a new first turn for a new session.)
fn end_bytes_for(size: u64) -> u64 {
    let start = size.saturating_sub(SESSION_END_BYTES) / SESSION_STEP_BYTES * SESSION_STEP_BYTES;
    if start == 0 {
        SESSION_END_BYTES + SESSION_STEP_BYTES
    } else {
        size - start
    }
}

/// Where Claude Code keeps the sessions of a working directory, below the
/// home of the user. `None` for a directory whose name there would be no
/// plain name (too long).
fn sessions_of(directory: &str) -> Option<HomePath> {
    HomePath::new([
        CLAUDE_DIRECTORY.to_owned(),
        PROJECTS_DIRECTORY.to_owned(),
        project_directory_name(directory),
    ])
}

/// A file in a place.
fn file_in(place: &HomePath, name: &str) -> Option<HomePath> {
    HomePath::new(
        place
            .names()
            .iter()
            .cloned()
            .chain(std::iter::once(name.to_owned())),
    )
}

fn session_file(file: FileInfo) -> SessionFile {
    SessionFile {
        name: file.name,
        modified_ms: file.modified_ms,
        size: file.size,
    }
}

fn kind_of(kind: AgentKind) -> mimir_proto::AgentKind {
    match kind {
        AgentKind::ClaudeCode => mimir_proto::AgentKind::ClaudeCode,
        AgentKind::OpenCode => mimir_proto::AgentKind::OpenCode,
    }
}

fn state_of(state: AgentState) -> mimir_proto::AgentState {
    match state {
        AgentState::Working => mimir_proto::AgentState::Working,
        AgentState::Waiting => mimir_proto::AgentState::Waiting,
        AgentState::Done => mimir_proto::AgentState::Done,
        AgentState::Unknown => mimir_proto::AgentState::Unknown,
    }
}

fn turn(turn: mimir_agents::Turn) -> AgentTurn {
    AgentTurn {
        from_user: turn.role == Role::User,
        time_ms: turn.time_ms,
        parts: turn
            .parts
            .into_iter()
            .map(|part| match part {
                Part::Text(text) => AgentPart::Text {
                    text: Said::new(text),
                },
                Part::Tool { name, on } => AgentPart::Tool {
                    name,
                    on: Said::new(on),
                },
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::MAX_FILE_END_BYTES;

    #[test]
    fn a_session_that_fits_is_read_whole_with_room_for_what_was_just_written() {
        for size in [
            0,
            1,
            SESSION_END_BYTES,
            SESSION_END_BYTES + SESSION_STEP_BYTES - 1,
        ] {
            let most = end_bytes_for(size);
            assert!(most > size, "{size}");
            assert!(most <= MAX_FILE_END_BYTES, "{size}");
        }
    }

    #[test]
    fn a_long_session_is_read_from_the_same_place_while_it_grows() {
        let step = SESSION_STEP_BYTES;
        let size = 9 * step + 17;
        let start = size - end_bytes_for(size);
        // From a multiple of the step, with at least the least behind it,
        assert_eq!(start % step, 0);
        assert!(end_bytes_for(size) >= SESSION_END_BYTES);
        assert!(end_bytes_for(size) < SESSION_END_BYTES + step);
        // from the same place for as long as the file grows within a step,
        for grown in [size + 1, size + 4096, 10 * step - 1] {
            assert_eq!(grown - end_bytes_for(grown), start, "{grown}");
        }
        // and from one step further once it has grown past it.
        assert_eq!(10 * step - end_bytes_for(10 * step), start + step);
        // However long: never more than a host hands over at once.
        assert!(end_bytes_for(u64::MAX) <= MAX_FILE_END_BYTES);
    }
}
