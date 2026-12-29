//! The earlier sessions of Claude Code on a host, and the line that
//! resumes one (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen
//! fortsetzen").
//!
//! Everything here asks the host through the one interface
//! ([`crate::host::Host`]): the files one directory below
//! `~/.claude/projects`, the end of a session file, whether a directory is
//! there. Nothing is written on a host, and nothing here makes a
//! connection.
//!
//! What a host and a session file say is data:
//!
//! - How much is asked for is bounded: one listing (the bounds of the host
//!   interface), the ends of the newest [`MAX_SUMMARIES`] files, each at
//!   most [`SUMMARY_END_BYTES`], all of them within [`SUMMARIES_PATIENCE`].
//!   A directory tree of any size, or a host that answers slowly or never,
//!   costs a bounded while and bounded memory; what was not read in time
//!   is listed without what its file says.
//! - A file is a session only by the narrow form of its name
//!   ([`mimir_agents::session_id`]). The id becomes a word of a command
//!   line, and that form has no character a shell reads as more.
//! - The directory a session is resumed in is the one its file names, and
//!   only if it fits the place of the file
//!   ([`mimir_agents::resume_directory`]). It is typed as one quoted word
//!   ([`crate::ssh::quoted`]).
//! - Nothing out of a file is logged: the texts travel in
//!   [`mimir_proto::Said`], which prints its length, and no failure here
//!   names what a file holds.

use std::cmp::Reverse;
use std::time::Duration;

use mimir_agents::{resume_directory, session_file_name, session_id, summary, PROJECTS_DIRECTORY};
use mimir_proto::{PaneId, PastSession, Said, MAX_PAST_SESSIONS};
use tokio::time::{timeout, timeout_at, Instant};

use crate::agent::CLAUDE_DIRECTORY;
use crate::host::{plain_name, FileBelow, HomePath, Host, HostError};
use crate::isolation_read::FileTimes;
use crate::ssh::quoted;

/// The agent whose sessions this module lists (`docs/SPEC.md`, "Agenten über
/// Adapter"): where its files lie and how they are read is its own way.
const AGENT: mimir_agents::AgentKind = mimir_agents::AgentKind::ClaudeCode;
/// How much of the end of a session file is read for its line in the list.
/// Where it ran and what was typed last stand at the very end; over SSH
/// every byte of it travels, for every session listed.
pub(crate) const SUMMARY_END_BYTES: u64 = 256 << 10;
/// Of how many sessions of one answer the end is read: the newest.
pub(crate) const MAX_SUMMARIES: usize = 40;
/// How long reading those ends may take in all. What is not read by then
/// is listed without what its file says.
pub(crate) const SUMMARIES_PATIENCE: Duration = Duration::from_secs(8);
/// How long a host gets to list its sessions.
pub(crate) const LISTING_PATIENCE: Duration = Duration::from_secs(30);
/// How much of the end of a session file is read to find the directory it
/// is resumed in, at the moment it is resumed: as much as the agent panel
/// reads of a session.
pub(crate) const RESUME_END_BYTES: u64 = crate::agent::SESSION_END_BYTES;
/// How long a host gets to hand over that end.
pub(crate) const RESUME_PATIENCE: Duration = Duration::from_secs(20);
/// How long a host gets to say whether the directory of a session is
/// still there. The path comes out of a session file; on a mount that
/// does not answer, looking at it would hold everything up (finding RS-11
/// of the review of the earlier sessions). No answer in time is "cannot
/// tell", and the shell says it at the `cd`.
pub(crate) const DIRECTORY_PATIENCE: Duration = Duration::from_secs(2);

/// The session a pane shows right now: the file its agent writes into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) pane: PaneId,
    /// The directory of the file below the projects, where the core knows
    /// it; `None` where it knows the name of the file alone.
    pub(crate) project: Option<String>,
    /// The name of the file.
    pub(crate) file: String,
}

/// What a host said of its earlier sessions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Listed {
    /// Whether the host lets files be read. Without it there is no list.
    pub(crate) readable: bool,
    /// The sessions, the one changed last first, at most
    /// [`MAX_PAST_SESSIONS`].
    pub(crate) sessions: Vec<PastSession>,
    /// How many older ones the listing of the host had beyond them.
    pub(crate) more: u32,
    /// For each of `sessions`, in their order: the earliest time a line of
    /// its file names, where the whole file was read for its row (it is
    /// shorter than [`SUMMARY_END_BYTES`]): then the session did not begin
    /// before it. `None` where the start of the file was not read, no line
    /// names a time, or nothing was read at all. Empty where no end was
    /// read (`with_content` off).
    pub(crate) began_ms: Vec<Option<u64>>,
    /// For each of them that has such a time: when the host says its file was
    /// made ([`Host::file_born_ms`]).
    pub(crate) born_ms: Vec<Option<u64>>,
}

/// Where Claude Code keeps the sessions of all working directories, below
/// the home of the user.
fn projects() -> Option<HomePath> {
    HomePath::new([CLAUDE_DIRECTORY, PROJECTS_DIRECTORY])
}

/// The file of a session below the home of the user. `None` unless the
/// project is a plain name and the id has the form of one.
fn file_of(project: &str, session: &str) -> Option<HomePath> {
    let name = session_file_name(session)?;
    HomePath::new([CLAUDE_DIRECTORY, PROJECTS_DIRECTORY, project, name.as_str()])
}

/// The earlier sessions of Claude Code on a host, the one changed last
/// first. `shown` are the sessions that panes on this host show right now.
/// With `with_content` the ends of the newest files are read for where
/// each session ran and what was typed last; without it nothing out of a
/// file is in the answer (for a client of the control interface).
///
/// `Err` only where the host could not be asked at all: it is not
/// connected, it did not answer in time, or its answer was a failure. A
/// host that lets no files be read is an answer ([`Listed::readable`]).
pub(crate) async fn list(
    host: &dyn Host,
    shown: &[Shown],
    with_content: bool,
) -> Result<Listed, HostError> {
    // Asked, not assumed.
    if !host.capabilities().await.read_files {
        return Ok(Listed::default());
    }
    let Some(place) = projects() else {
        return Ok(Listed::default());
    };
    let files = match timeout(LISTING_PATIENCE, host.list_files_one_below(&place)).await {
        Ok(Ok(files)) => files,
        Ok(Err(HostError::NotSupported(_))) => return Ok(Listed::default()),
        Ok(Err(other)) => return Err(other),
        Err(_) => {
            return Err(HostError::Spawn(
                "the host did not list its sessions in time".to_owned(),
            ))
        }
    };
    let (mut sessions, more) = newest(files, shown);
    let began_ms = if with_content {
        read_ends(host, &mut sessions).await
    } else {
        Vec::new()
    };
    let born_ms = births(host, &sessions, &began_ms).await;
    Ok(Listed {
        readable: true,
        sessions,
        more,
        began_ms,
        born_ms,
    })
}

/// When the files of these sessions were made, for those whose lines say when
/// they began: the others resume isolated whatever this says. All of it
/// within [`SUMMARIES_PATIENCE`]. `None` only where the host says that it does
/// not know: a question that failed counts as "before everything"
/// ([`NOT_TOLD`]).
async fn births(
    host: &dyn Host,
    sessions: &[PastSession],
    began_ms: &[Option<u64>],
) -> Vec<Option<u64>> {
    let until = Instant::now() + SUMMARIES_PATIENCE;
    let mut born_ms = vec![None; began_ms.len()];
    for ((session, began), born) in sessions.iter().zip(began_ms).zip(&mut born_ms) {
        let file = file_of(&session.project, &session.session);
        let (Some(_), Some(file)) = (began, file) else {
            continue;
        };
        let told = timeout_at(until, host.file_born_ms(&file)).await;
        *born = told.unwrap_or(Ok(NOT_TOLD)).unwrap_or(NOT_TOLD);
    }
    born_ms
}

/// When a file was made whose host failed to say it, or did not in time: at
/// the beginning of time, so that its session resumes isolated.
const NOT_TOLD: Option<u64> = Some(0);

/// The sessions among the files of a listing, the one changed last first,
/// at most [`MAX_PAST_SESSIONS`], and how many more there were. Sessions
/// changed at the same time stand in the order of their projects and ids,
/// so that the list stays the same from one look to the next.
fn newest(files: Vec<FileBelow>, shown: &[Shown]) -> (Vec<PastSession>, u32) {
    let mut sessions: Vec<PastSession> = files
        .into_iter()
        .filter_map(|found| {
            let session = session_id(&found.file.name)?.to_owned();
            // A host is not taken at its word: the name of the directory
            // becomes part of a path that is asked for.
            if !plain_name(&found.directory) {
                return None;
            }
            let pane = shown
                .iter()
                .find(|one| {
                    one.file == found.file.name
                        && one
                            .project
                            .as_ref()
                            .is_none_or(|project| *project == found.directory)
                })
                .map(|one| one.pane);
            Some(PastSession {
                project: found.directory,
                session,
                modified_ms: found.file.modified_ms,
                size: found.file.size,
                directory: None,
                last_prompt: None,
                pane,
                resume_line: None,
                // Not decided here: what is not decided resumes isolated.
                resume_isolated: true,
            })
        })
        .collect();
    sessions.sort_by(|one, other| {
        (Reverse(one.modified_ms), &one.project, &one.session).cmp(&(
            Reverse(other.modified_ms),
            &other.project,
            &other.session,
        ))
    });
    let more = sessions.len().saturating_sub(MAX_PAST_SESSIONS);
    sessions.truncate(MAX_PAST_SESSIONS);
    (sessions, u32::try_from(more).unwrap_or(u32::MAX))
}

/// Reads the ends of the newest [`MAX_SUMMARIES`] of the sessions and
/// writes into each where it ran and what was typed last, all within
/// [`SUMMARIES_PATIENCE`]. A file that is gone, cannot be read or says
/// nothing costs only its own line; a host that is not connected any more
/// is not asked again.
///
/// Gives back, for each session in their order, when it began at the
/// earliest, where that can be told ([`Listed::began_ms`]).
async fn read_ends(host: &dyn Host, sessions: &mut [PastSession]) -> Vec<Option<u64>> {
    let until = Instant::now() + SUMMARIES_PATIENCE;
    let mut began_ms = vec![None; sessions.len()];
    for (at, session) in sessions.iter_mut().enumerate().take(MAX_SUMMARIES) {
        let Some(file) = file_of(&session.project, &session.session) else {
            continue;
        };
        let end = match timeout_at(until, host.read_file_end(&file, SUMMARY_END_BYTES)).await {
            Ok(Ok(Some(end))) => end,
            Ok(Ok(None)) => continue,
            Ok(Err(HostError::NotConnected)) | Err(_) => return began_ms,
            Ok(Err(_)) => continue,
        };
        let told = summary(&end, &session.project);
        // Only a file that was read whole says when its session began.
        if (end.len() as u64) < SUMMARY_END_BYTES {
            began_ms[at] = told.earliest_ms;
        }
        // The line the user reads before choosing: what would be typed.
        let line = told
            .directory
            .as_deref()
            .and_then(|directory| line_for(directory, &session.session));
        session.resume_line = line.map(Said::new);
        session.directory = told.directory;
        session.last_prompt = told.last_prompt.map(Said::new);
    }
    began_ms
}

/// Why there is no line to type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoLine {
    /// The session cannot be resumed this way, now or later: it is not
    /// there, it is named wrongly, it names no directory, its directory is
    /// gone. Asking again changes nothing.
    Never(&'static str),
    /// The host could not be asked right now. Asking again later may do.
    NotYet(&'static str),
}

/// What resuming a session needs to know of it: the line to send, and
/// the times of its file for the rule that says whether its pane has to
/// be isolated ([`crate::isolation_read::resume_isolated`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resumed {
    /// `cd '<directory>' && claude --resume <id>`, without a line break.
    pub(crate) line: String,
    /// When the file was changed last, as the listing of its directory
    /// says, and when the session began at the earliest, where the whole
    /// file was read. `None` where the directory could not be listed or
    /// does not list the file: then nothing is known of its times.
    pub(crate) times: Option<FileTimes>,
}

/// The line alone ([`resume`]).
#[cfg(test)]
pub(crate) async fn resume_line(
    host: &dyn Host,
    project: &str,
    session: &str,
) -> Result<String, NoLine> {
    resume(host, project, session)
        .await
        .map(|resumed| resumed.line)
}

/// What is known of the times of a session file: its time of change from
/// the listing of its directory, when it was made, and `began_ms` as the
/// read of its end gave it. `None` where the host does not list the file.
async fn times_of(
    host: &dyn Host,
    project: &str,
    name: &str,
    began_ms: Option<u64>,
) -> Option<FileTimes> {
    let directory = HomePath::new([CLAUDE_DIRECTORY, PROJECTS_DIRECTORY, project])?;
    let listed = host.list_files(&directory).await.ok()?;
    let file = listed.into_iter().find(|file| file.name == name)?;
    let place = HomePath::new([CLAUDE_DIRECTORY, PROJECTS_DIRECTORY, project, name])?;
    Some(FileTimes {
        modified_ms: file.modified_ms,
        began_ms,
        born_ms: host.file_born_ms(&place).await.unwrap_or(NOT_TOLD),
    })
}

/// The line that resumes a session of Claude Code on a host, for the shell
/// of a pane there: `cd '<directory>' && claude --resume <id>`, without a
/// line break, and what is known of the times of its file. The session is
/// named by the directory of its file below the projects and by its id;
/// the directory to start in is read from the file now
/// ([`resume_directory`]), and the host is asked whether it is still
/// there.
///
/// Nothing of the names or of the file reaches the line as anything but a
/// word: the id has the form of one ([`session_file_name`]) and the
/// directory stands in the quotes of [`quoted`]. It is an absolute path,
/// so it is no option to `cd` either.
pub(crate) async fn resume(
    host: &dyn Host,
    project: &str,
    session: &str,
) -> Result<Resumed, NoLine> {
    const NO_SESSION: NoLine = NoLine::Never("there is no such session on the host of this pane");
    let (Some(file), Some(name)) = (file_of(project, session), session_file_name(session)) else {
        return Err(NoLine::Never("this names no session of an agent"));
    };
    // First the very end the list read, so that the directory typed is the
    // one the row showed as long as the file is what it was (finding
    // RS-9); more of the file only where that end names none and the file
    // is longer.
    let asked = async {
        let Some(end) = host.read_file_end(&file, SUMMARY_END_BYTES).await? else {
            return Ok(None);
        };
        let mut directory = resume_directory(&end, project);
        let whole = (end.len() as u64) < SUMMARY_END_BYTES;
        // Only a file that was read whole says when its session began.
        let began_ms = whole.then(|| summary(&end, project).earliest_ms).flatten();
        if directory.is_none() && !whole {
            let Some(more) = host.read_file_end(&file, RESUME_END_BYTES).await? else {
                return Ok(None);
            };
            directory = resume_directory(&more, project);
        }
        let times = times_of(host, project, &name, began_ms).await;
        Ok::<_, HostError>(Some((directory, times)))
    };
    let (directory, times) = match timeout(RESUME_PATIENCE, asked).await {
        Ok(Ok(Some((Some(directory), times)))) => (directory, times),
        Ok(Ok(Some((None, _)))) => {
            return Err(NoLine::Never(
                "the session names no directory that Mimir starts it in",
            ))
        }
        Ok(Ok(None)) => return Err(NO_SESSION),
        Ok(Err(HostError::NotSupported(_))) => {
            return Err(NoLine::Never("this host lets no files be read"))
        }
        Ok(Err(_)) => {
            return Err(NoLine::NotYet(
                "the host could not be asked for the session",
            ))
        }
        Err(_) => {
            return Err(NoLine::NotYet(
                "the host did not hand over the session in time",
            ))
        }
    };
    // A host that cannot tell, or does not in time, is not asked twice:
    // the shell will say.
    let there = timeout(DIRECTORY_PATIENCE, host.is_directory(&directory)).await;
    if matches!(there, Ok(Some(false))) {
        return Err(NoLine::Never(
            "the directory of the session is not there any more",
        ));
    }
    let line = line_for(&directory, session).ok_or(NoLine::Never(
        "the session names no directory that Mimir starts it in",
    ))?;
    Ok(Resumed { line, times })
}

/// The line itself, from a directory and an id that were checked each by
/// its own rule: `cd '<directory>' && claude --resume <id>`, and nothing
/// else. The one place that writes it, for what is typed and for what the
/// page shows the user before (`PastSession::resume_line`), so that the
/// two cannot differ. No word of it ever comes from a session file but
/// the directory: no switch, no mode, no model; Claude Code itself
/// restores what belongs to the session.
///
/// `None` if the id has not the form of one, or the whole has a control
/// character in it, which would be a key: Enter, or what steers a
/// terminal.
pub(crate) fn line_for(directory: &str, session: &str) -> Option<String> {
    let command = mimir_agents::adapter(AGENT).resume(session)?;
    // The words of the adapter stand in the line as they are: a word that a
    // shell could read as more than a word gives no line.
    let plain = |word: &String| {
        !word.is_empty()
            && word
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    if !command.iter().all(plain) {
        return None;
    }
    let word = quoted(directory).ok()?;
    let line = format!("cd {word} && {}", command.join(" "));
    (!line.chars().any(char::is_control)).then_some(line)
}

#[cfg(test)]
mod births_tests;

#[cfg(test)]
#[path = "past_sessions_tests.rs"]
mod tests;
