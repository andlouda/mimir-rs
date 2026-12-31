//! The agents of the panes: which one runs in a pane and what its session
//! says.
//!
//! Everything here is asked of the host through its one interface
//! ([`Host`]): the first process of the pane, the processes of the host,
//! the directory the agent works in, and the session file below the home
//! directory of the user. Nothing here knows a path on a machine, `ps`,
//! `tmux` or `ssh`. What the host answers is data: it is read by
//! `mimir-agents`, which neither fails nor follows anything in it.
//!
//! Two questions are answered here, and both find the agent and its
//! session file the same way. [`report`] is about one pane, with what the
//! agent said. [`round`] is about all panes at once, with what each agent
//! does right now and without a word of what it said.
//!
//! Nothing is kept here: every question is answered from the host as it is
//! now. A round is handed what the round before read ([`Remembered`]: the
//! stamp of a session file, the state found in it and the name of the tool
//! that runs) and reads a file again only when its stamp differs. Nothing
//! of a session is written anywhere or printed; the answer about one pane
//! carries its texts in [`Said`], which prints as a length, and the answer
//! about all panes has no place for a text: the tool that runs is named by
//! a plain name alone, never by what it was called on.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use mimir_agents::process::agent_runs_below;
use mimir_agents::{
    adapter, current_session, find_agent, foreground, parse_ps, program_name,
    project_directory_name, read_end_bytes, running_call, state, AgentKind, AgentState, Ending,
    FoundAgent, Part, Role, RunningCall, SessionFile, Transcript, PROJECTS_DIRECTORY,
};
use mimir_proto::{
    AgentPart, AgentReport, AgentSession, AgentStamp, AgentTurn, ErrorCode, GitHead, PaneAgent,
    PaneBranch, PaneForeground, PaneId, Response, RunningTool, Said, WaitsFor,
};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::host::{FileInfo, HomePath, Host, HostError};
use crate::pane_mark::PaneMark;

pub(crate) mod appended;
pub(crate) mod rounds;
mod settle;

/// How much of the end of a session file is read for one answer, at least.
/// A session of a long day is larger; what the user reads is at its end.
pub(crate) const SESSION_END_BYTES: u64 = 4 << 20;
/// In which steps the place moves on from which a long session is read.
const SESSION_STEP_BYTES: u64 = 1 << 20;
/// How much of the end of a session file a round reads to tell what the
/// agent does. The state stands at the very end; a round asks about every
/// agent again and again, and over SSH every byte of it travels.
const STATE_END_BYTES: u64 = 256 << 10;
/// The directory of Claude Code below the home of the user.
pub(crate) const CLAUDE_DIRECTORY: &str = ".claude";

/// Where the first process of a pane is found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Root {
    /// A program the core started itself: its number.
    Process(u32),
    /// A session on the host: the host says what runs in it.
    Session(String),
    /// A pane on a host that may have a session or a shell without one:
    /// the session if the host has it, else the shell that carries the
    /// mark of the pane ([`crate::pane_mark`]).
    Marked {
        session: Option<String>,
        mark: PaneMark,
    },
}

/// The panes of one host that a round asks about.
pub(crate) struct OnHost {
    pub(crate) host: Arc<dyn Host>,
    pub(crate) panes: Vec<Asked>,
}

/// A pane that a round asks about.
pub(crate) struct Asked {
    pub(crate) pane: PaneId,
    pub(crate) root: Root,
    /// What the round before read of the session of this pane's agent.
    pub(crate) known: Option<Remembered>,
    /// What the hooks of Claude Code in this pane said it does
    /// ([`crate::hooks`]). If the round finds Claude Code in the pane, this
    /// is what it does, and its session file is not read.
    pub(crate) hooked: Option<Hooked>,
}

/// What the hooks of the agent of a pane said it does: the state, and the
/// tool that runs while it works. Nothing that was said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hooked {
    /// Whose hooks they are.
    pub(crate) agent: AgentKind,
    pub(crate) state: mimir_proto::AgentState,
    pub(crate) running: Option<RunningTool>,
    /// How many subagents run, at most 64.
    pub(crate) subagents: u32,
    /// What the agent waits for, if anything.
    pub(crate) waits_for: Option<WaitsFor>,
    /// The hooks named no tool (an agent on an SSH host, whose hooks send
    /// only fixed words): the tool that runs comes from the session file,
    /// as far as it says. The state stays the hooks'.
    pub(crate) tool_from_file: bool,
    /// A line of the hooks of this pane was lost: what they said may be
    /// wrong ([`crate::hooks::reconcile`]).
    pub(crate) doubt: bool,
}

/// What is kept of a session from one round to the next: which state of
/// which file was read, and what the agent was doing by it. Nothing that
/// was said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Remembered {
    pub(crate) stamp: AgentStamp,
    pub(crate) state: mimir_proto::AgentState,
    /// The tool call that runs, while the agent works: its name and when
    /// it was called.
    pub(crate) running: Option<RunningTool>,
    /// How many subagents the agent runs: its open calls of `Agent` or
    /// `Task`, at most 64.
    pub(crate) subagents: u32,
    /// The file ended with an entry of the agent that names no reason for
    /// stopping, and no round has found it unchanged yet: whether the
    /// turn is over is not settled ([`settle`]).
    pub(crate) unsettled: bool,
    /// For how many rounds in a row the file has stayed as it is.
    pub(crate) quiet: u32,
}

/// The agent that a round found in a pane.
pub(crate) struct InPane {
    pub(crate) agent: PaneAgent,
    /// What to keep of its session for the next round; `None` if no
    /// session was read.
    pub(crate) remembered: Option<Remembered>,
    /// The number of the agent's process, and whether it is the only
    /// agent below the first process of the pane: what the hook state of
    /// the pane is bound to ([`crate::hooks::bound`]).
    pub(crate) seen: crate::hooks::bound::SeenAgent,
    /// When the host was asked the question this is the answer to, in
    /// milliseconds since the Unix epoch ([`rounds`]): the answer of a
    /// slow host is older than the round that takes it in.
    pub(crate) asked_ms: u64,
}

/// What the last round over all panes found in a pane, for the question
/// about that pane alone ([`report`]): asked right after it, the host is
/// not asked again for the first process, its processes and where the
/// agent works.
#[derive(Debug, Clone)]
pub(crate) struct RoundSaw {
    pub(crate) kind: mimir_proto::AgentKind,
    pub(crate) directory: Option<String>,
    /// What that round read of the session.
    pub(crate) remembered: Option<Remembered>,
}

/// Answers [`mimir_proto::Request::Agent`] for a pane whose first process
/// is `root`. `hooked` is the session file a hook of Claude Code in the
/// pane named ([`crate::hooks`]): if Claude Code runs there, that file is
/// read and not the newest of its directory, as long as it is there.
#[cfg(test)]
pub(crate) async fn report(
    host: &dyn Host,
    root: Root,
    known: Option<AgentStamp>,
    hooked: Option<HomePath>,
) -> Response {
    report_with(host, root, known, hooked, About::default()).await
}

/// What the core knows beside the question about one pane.
#[derive(Default)]
pub(crate) struct About {
    /// The pane and where the ends of session files are kept, so that
    /// only what was appended is read again ([`appended`]).
    pub(crate) ends: Option<(PaneId, appended::Ends)>,
    /// What the last round over all panes found in the pane, if one
    /// looked at it: the host is not asked for it again.
    pub(crate) saw: Option<RoundSaw>,
}

/// [`report`] with what the core knows beside it.
pub(crate) async fn report_with(
    host: &dyn Host,
    root: Root,
    known: Option<AgentStamp>,
    hooked: Option<HomePath>,
    about: About,
) -> Response {
    match find(host, root, known, hooked, about).await {
        Ok(Found::Unchanged) => Response::AgentUnchanged,
        Ok(Found::Agent(agent)) => Response::Agent { agent },
        Err(refusal) => Response::Error {
            code: ErrorCode::Unavailable,
            message: refusal.to_string(),
        },
    }
}

/// The answer about one pane with what the hooks of its agent told it
/// does, in place of what its session file says: the hooks come first, on
/// this machine and over SSH (the head of the agent panel shows this
/// state). Only for the agent whose hooks they are, and only where the
/// session file was read; any other answer stays as it is. `told` is the
/// state the hooks of the pane told last, if they told one.
pub(crate) fn with_hook_state(
    response: Response,
    told: Option<(AgentKind, mimir_proto::AgentState)>,
) -> Response {
    let Some((whose, told)) = told else {
        return response;
    };
    match response {
        Response::Agent {
            agent: Some(mut agent),
        } if agent.kind == whose => {
            if let Some(session) = agent.session.as_mut() {
                session.state = told;
            }
            Response::Agent { agent: Some(agent) }
        }
        other => other,
    }
}

/// How long the whole question for the remote of a pane may take, over
/// every process and Git. A host that does not answer in that time makes
/// nothing known.
pub(crate) const REMOTE_PATIENCE: Duration = Duration::from_secs(8);

/// Answers [`mimir_proto::Request::PaneRemote`] for a pane whose first
/// process is `root`: the Git remote `origin` of the directory the pane
/// works in, as an address on the web without a user or a password. No
/// answer (no host that tells, no Git, no repository, no remote, a remote
/// of a form that is not read, a host that is too slow) is
/// `remote: None`, never a failure.
pub(crate) async fn remote(host: &dyn Host, root: Root) -> Response {
    let told = timeout(REMOTE_PATIENCE, remote_of(host, root))
        .await
        .ok()
        .flatten();
    // What the host printed may hold a user and a password. Only the
    // address without them leaves here.
    let remote = told
        .and_then(|text| crate::forge::parse_remote(&text))
        .map(|remote| remote.canonical());
    Response::PaneRemote { remote }
}

/// Whether the shell of a pane waits at its prompt, as the host says it
/// within [`REMOTE_PATIENCE`]. A host that does not answer in time, or
/// cannot say, says no.
pub(crate) async fn shell_waits(host: &dyn Host, root: Root) -> Response {
    let asked = async {
        let first = first_of(host, root).await.ok().flatten()?;
        Some(
            host.shell_waits(first)
                .await
                .ok()
                .flatten()
                .unwrap_or(false),
        )
    };
    let waits = timeout(REMOTE_PATIENCE, asked).await.unwrap_or(Some(false));
    Response::ShellWaits { waits }
}

/// The remote as the host printed it. The directory is where the agent of
/// the pane works if one runs there, else where the first process works.
async fn remote_of(host: &dyn Host, root: Root) -> Option<String> {
    let first = first_of(host, root).await.ok().flatten()?;
    let agent_directory = async {
        let listing = host.processes().await.ok()?;
        let agent = find_agent(&parse_ps(&listing), first)?;
        host.working_directory(agent.pid).await.ok().flatten()
    }
    .await;
    let directory = match agent_directory {
        Some(directory) => directory,
        None => host.working_directory(first).await.ok().flatten()?,
    };
    host.remote_origin(&directory).await.ok().flatten()
}

/// Finds what [`mimir_proto::Request::PaneBranches`] asks for: where in Git
/// each pane works. The hosts are asked side by side, each within
/// `patience` for all of its panes; one that does not get through in time
/// is left out with all of its panes, and what is still being asked of it
/// is dropped. On each host one listing of its processes serves all of its
/// panes, and Git is asked once for each directory. The answer comes in
/// the order of the panes.
pub(crate) async fn branches(hosts: Vec<OnHost>, patience: Duration) -> Vec<PaneBranch> {
    let mut asking = JoinSet::new();
    for OnHost { host, panes } in hosts {
        asking
            .spawn(async move { timeout(patience, branches_on_host(host.as_ref(), panes)).await });
    }
    let mut found = Vec::new();
    while let Some(answered) = asking.join_next().await {
        // In time, and without the task dying.
        if let Ok(Ok(branches)) = answered {
            found.extend(branches);
        }
    }
    found.sort_by_key(|branch| branch.pane);
    found
}

/// Where in Git the panes of one host work, with the top of the worktree
/// of each ([`top_shown`]). A pane whose first process or directory the
/// host does not tell, or whose directory is nowhere in Git, is left out;
/// that is no failure. The top is asked only of a directory Git said
/// something of, and like the branch once a directory.
async fn branches_on_host(host: &dyn Host, panes: Vec<Asked>) -> Vec<PaneBranch> {
    let mut firsts = Vec::with_capacity(panes.len());
    for Asked { pane, root, .. } in panes {
        if let Ok(Some(first)) = first_of(host, root).await {
            firsts.push((pane, first));
        }
    }
    if firsts.is_empty() {
        return Vec::new();
    }
    // Without a listing every pane is asked about where its first process
    // works.
    let processes = host
        .processes()
        .await
        .map(|listing| parse_ps(&listing))
        .unwrap_or_default();
    let mut heads: HashMap<String, Option<(GitHead, Option<String>)>> = HashMap::new();
    let mut found = Vec::new();
    for (pane, first) in firsts {
        // Where the agent works if one runs in the pane, as for the
        // remote; else where the first process works.
        let worker = find_agent(&processes, first).map_or(first, |agent| agent.pid);
        let Some(directory) = host.working_directory(worker).await.ok().flatten() else {
            continue;
        };
        let known = heads.get(&directory).cloned();
        let place = match known {
            Some(place) => place,
            None => {
                let place = match host.git_head(&directory).await.ok().flatten() {
                    Some(head) => {
                        let top = host.git_top(&directory).await.ok().flatten();
                        let top = top.and_then(|top| top_shown(&top, host.home_directory()));
                        Some((head, top))
                    }
                    None => None,
                };
                heads.insert(directory, place.clone());
                place
            }
        };
        if let Some((head, top)) = place {
            found.push(PaneBranch { pane, head, top });
        }
    }
    found
}

/// The top of a worktree as a host told it, as the window may show it
/// ([`shown_path`]): only an absolute path of plain text
/// ([`crate::host::directory_text`]) every part of which [`last_part`]
/// lets through. A host that is held to that already is held to it here
/// once more, so that no host is taken at its word.
fn top_shown(top: &str, home: Option<&Path>) -> Option<String> {
    let top = crate::host::directory_text(top.as_bytes())?;
    shown_path(&top, home)
}

/// The most characters of the last part of a directory a header shows.
pub(crate) const MAX_DIRECTORY_PART_CHARS: usize = 64;

/// Finds what [`mimir_proto::Request::PaneForegrounds`] asks for: what runs
/// in the foreground of each pane and the end of where it works
/// ([`shown_path`]). The
/// hosts are asked side by side, each within `patience` for all of its
/// panes, as for the branches; one that does not get through in time is
/// left out with all of its panes. The answer comes in the order of the
/// panes.
pub(crate) async fn foregrounds(hosts: Vec<OnHost>, patience: Duration) -> Vec<PaneForeground> {
    let mut asking = JoinSet::new();
    for OnHost { host, panes } in hosts {
        asking.spawn(
            async move { timeout(patience, foregrounds_on_host(host.as_ref(), panes)).await },
        );
    }
    let mut found = Vec::new();
    while let Some(answered) = asking.join_next().await {
        if let Ok(Ok(foregrounds)) = answered {
            found.extend(foregrounds);
        }
    }
    found.sort_by_key(|foreground| foreground.pane);
    found
}

/// What runs in the foreground of the panes of one host. A pane whose
/// first process the host does not tell is left out; one whose program or
/// directory it cannot say is in the answer without it.
async fn foregrounds_on_host(host: &dyn Host, panes: Vec<Asked>) -> Vec<PaneForeground> {
    let mut firsts = Vec::with_capacity(panes.len());
    for Asked { pane, root, .. } in panes {
        if let Ok(Some(first)) = first_of(host, root).await {
            firsts.push((pane, first));
        }
    }
    if firsts.is_empty() {
        return Vec::new();
    }
    let Ok(listing) = host.processes().await else {
        return Vec::new();
    };
    let processes = parse_ps(&listing);
    let mut found = Vec::new();
    for (pane, first) in firsts {
        let Some(front) = foreground(&processes, first) else {
            continue;
        };
        let directory = host
            .working_directory(front.pid)
            .await
            .ok()
            .flatten()
            .and_then(|directory| shown_path(&directory, host.home_directory()));
        found.push(PaneForeground {
            pane,
            program: program_name(&front.command),
            directory,
        });
    }
    found
}

/// The most parts of a path the end of a directory keeps, below the home
/// directory or not.
pub(crate) const MAX_DIRECTORY_PARTS: usize = 4;

/// The end of a directory as the window may show it, so that it can tell
/// panes apart by more than the last part: the home directory as "~" and
/// what is below it ("~/src/mimir"), a short path whole ("/srv/work"), and
/// of a longer one the last [`MAX_DIRECTORY_PARTS`] parts after "…/". The
/// home directory is the one the host reports ([`Host::home_directory`]),
/// never one guessed from the path: on a host that does not report one
/// (a host over SSH) nothing is shown as "~". Every part has to be as
/// [`last_part`] lets it through; otherwise none.
pub(crate) fn shown_path(directory: &str, home: Option<&Path>) -> Option<String> {
    let last = last_part(directory)?;
    if last == "/" {
        return Some(last);
    }
    let parts: Vec<&str> = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if parts
        .iter()
        .any(|part| last_part(part).as_deref() != Some(*part))
    {
        return None;
    }
    let home_parts = home.and_then(home_parts);
    let below_home = match &home_parts {
        Some(home) if directory.starts_with('/') && parts.starts_with(home) => {
            Some(&parts[home.len()..])
        }
        _ => None,
    };
    let (start, rest): (&str, &[&str]) = match below_home {
        Some(rest) => ("~", rest),
        None => ("", parts.as_slice()),
    };
    let kept = rest.len().min(MAX_DIRECTORY_PARTS);
    let end = rest[rest.len() - kept..].join("/");
    Some(match (start, kept < rest.len()) {
        (_, true) => format!("\u{2026}/{end}"),
        ("~", false) if end.is_empty() => "~".to_owned(),
        ("~", false) => format!("~/{end}"),
        (_, false) => format!("/{end}"),
    })
}

/// The parts of a home directory as a host reported it, if it is one that
/// can be shown as "~": absolute, not the root, every part plain.
fn home_parts(home: &Path) -> Option<Vec<&str>> {
    let home = home.to_str()?;
    if !home.starts_with('/') {
        return None;
    }
    let parts: Vec<&str> = home.split('/').filter(|part| !part.is_empty()).collect();
    let plain = !parts.is_empty()
        && parts
            .iter()
            .all(|part| *part != "." && *part != ".." && last_part(part).as_deref() == Some(*part));
    plain.then_some(parts)
}

/// The last part of a directory as a header may show it: one line without
/// control or invisible characters, of at most
/// [`MAX_DIRECTORY_PART_CHARS`] characters; "/" for the root. Anything
/// else is none: it comes from a host.
pub(crate) fn last_part(directory: &str) -> Option<String> {
    let part = match directory.rsplit('/').find(|part| !part.is_empty()) {
        Some(part) => part,
        None if directory.starts_with('/') => "/",
        None => return None,
    };
    let plain = part.chars().count() <= MAX_DIRECTORY_PART_CHARS
        && !part.chars().any(crate::pane_name::is_refused);
    plain.then(|| part.to_owned())
}

/// What a round over the agents of all panes found, and of which panes it
/// asked about it can tell nothing.
pub(crate) struct Round {
    /// The agents that were found, in no order.
    pub(crate) found: Vec<InPane>,
    /// The panes whose host did not answer: it did not get through in
    /// time, it failed otherwise, or the question to it died. Of these
    /// panes the round says nothing, neither that an agent runs there nor
    /// that none does. A host that said it is not connected has answered:
    /// the connection of its panes has ended.
    pub(crate) unanswered: Vec<PaneId>,
    /// The panes that were answered about, each with when its host was
    /// asked the question this is the answer to, in milliseconds since
    /// the Unix epoch: an answer says nothing of what began after its
    /// question, also not that no agent runs there (review finding
    /// AS2-3).
    pub(crate) answered: Vec<(PaneId, u64)>,
    /// The panes in a box that names no sender any more
    /// ([`Host::boxes_without_hand`]).
    pub(crate) without_hand: Vec<PaneId>,
}

/// What one host says in a round.
#[derive(Default)]
pub(crate) struct ToldByHost {
    pub(crate) found: Vec<InPane>,
    pub(crate) without_hand: Vec<PaneId>,
}

/// Finds what [`mimir_proto::Request::Agents`] asks for: every host is
/// asked about its panes, the hosts side by side.
///
/// A host gets `patience` for all of its panes. One that cannot say what
/// runs on it, or does not get through in time, is left out with all of
/// its panes, which the answer names as unanswered: half an answer would
/// show panes as if no agent ran in them, and no answer must not be taken
/// for one that says no agent runs there. What is still being asked of
/// such a host is dropped with the round, not left running. A slow host
/// holds up the answer by its patience at most, and never the questions to
/// the other hosts.
///
/// This is one round by itself, which lets go of every question with its
/// end. The core keeps the questions from round to round
/// ([`rounds::asked`]), so that a host that hangs costs its patience once
/// and not in every round.
#[cfg(test)]
pub(crate) async fn asked_round(hosts: Vec<OnHost>, patience: Duration) -> Round {
    rounds::asked(hosts, patience, &rounds::Turns::default()).await
}

/// The agents a round finds, without the panes it could not tell of.
#[cfg(test)]
pub(crate) async fn round(hosts: Vec<OnHost>, patience: Duration) -> Vec<InPane> {
    asked_round(hosts, patience).await.found
}

/// The part of one host in a round: the first process of each pane, one
/// listing of the processes for all of them, and for each agent in it
/// where it works and what its session says.
async fn on_host(host: &dyn Host, panes: Vec<Asked>) -> Result<ToldByHost, HostError> {
    let mut firsts = Vec::with_capacity(panes.len());
    for Asked {
        pane,
        root,
        known,
        hooked,
    } in panes
    {
        if let Some(first) = first_of(host, root).await? {
            firsts.push((pane, first, known, hooked));
        }
    }
    // No pane has a process to look below: there is nothing to list for.
    if firsts.is_empty() {
        return Ok(ToldByHost::default());
    }
    let without = firsts.iter().map(|(_, first, ..)| *first).collect();
    let without = host.boxes_without_hand(without).await;
    let without_hand = firsts
        .iter()
        .filter(|(_, first, ..)| without.contains(first))
        .map(|(pane, ..)| *pane)
        .collect();
    let processes = parse_ps(&host.processes().await?);
    let mut found = Vec::new();
    for (pane, first, known, hooked) in firsts {
        if let Some(agent) = find_agent(&processes, first) {
            let seen = crate::hooks::bound::SeenAgent {
                process: agent.pid,
                alone: agent_runs_below(&processes, first) <= 1,
            };
            found.push(in_pane(host, pane, agent, known, hooked, seen).await);
        }
    }
    Ok(ToldByHost {
        found,
        without_hand,
    })
}

/// What a round says of the agent of a pane. The agent runs, so the pane
/// is in the answer whatever the host says from here on or fails to say:
/// without a directory if the host does not tell it, and with a state that
/// is not known if the session is not found or cannot be read.
///
/// What the hooks of Claude Code said comes first: for Claude Code with
/// hook state the session file is not read.
async fn in_pane(
    host: &dyn Host,
    pane: PaneId,
    agent: FoundAgent,
    known: Option<Remembered>,
    hooked: Option<Hooked>,
    seen: crate::hooks::bound::SeenAgent,
) -> InPane {
    let directory = host.working_directory(agent.pid).await.ok().flatten();
    // The hooks of another agent say nothing of this one.
    if let Some(hooked) = hooked.filter(|hooked| hooked.agent == agent.kind) {
        let tool_from_file = hooked.tool_from_file;
        let subagents = hooked.subagents;
        let running = hooked.running.clone();
        // Over SSH the hooks name no tool: the session file names it, and
        // what was read of it is kept for the next round as without hooks.
        let (running, remembered) = if tool_from_file {
            let remembered = session_state(host, agent.kind, directory.as_deref(), known)
                .await
                .ok()
                .flatten();
            let running = remembered
                .as_ref()
                .and_then(|session| session.running.clone());
            (running, remembered)
        } else {
            (running, None)
        };
        // Where the file was read anyway, what the hooks said is checked
        // against it: a `Stop` that was lost must not leave the agent
        // "working" for ever ([`crate::hooks::reconcile`]).
        let file = remembered
            .as_ref()
            .map(|session| crate::hooks::reconcile::FileSays {
                state: session.state,
                quiet_rounds: session.quiet,
            });
        let (state, waits_for) = crate::hooks::reconcile::against_file(&hooked, file);
        // Only while it works does a tool run, as for the session file.
        let running = running.filter(|_| state == mimir_proto::AgentState::Working);
        return InPane {
            agent: PaneAgent {
                pane,
                kind: agent.kind,
                directory,
                state,
                running,
                from_hooks: true,
                subagents: subagents.min(MAX_SUBAGENTS),
                waits_for,
            },
            remembered,
            seen,
            asked_ms: 0,
        };
    }
    let remembered = session_state(host, agent.kind, directory.as_deref(), known)
        .await
        .ok()
        .flatten();
    let doing = remembered
        .as_ref()
        .map_or(mimir_proto::AgentState::Unknown, |session| session.state);
    let running = remembered
        .as_ref()
        .and_then(|session| session.running.clone());
    let subagents = remembered.as_ref().map_or(0, |session| session.subagents);
    // A file never says that the agent waits for its subagents, nor for a
    // permission: it cannot tell either.
    let waits_for = None;
    InPane {
        agent: PaneAgent {
            pane,
            kind: agent.kind,
            directory,
            state: doing,
            running,
            from_hooks: false,
            subagents,
            waits_for,
        },
        remembered,
        seen,
        asked_ms: 0,
    }
}

/// What the current session of an agent says it does, with the stamp of
/// the file it was read from. `None` if there is no session to read.
async fn session_state(
    host: &dyn Host,
    kind: AgentKind,
    directory: Option<&str>,
    known: Option<Remembered>,
) -> Result<Option<Remembered>, HostError> {
    let Some(current) = current_of(host, kind, directory).await? else {
        return Ok(None);
    };
    // The file is as it was when it was read: it is not read again. An
    // end that was not settled is now.
    let before = match known {
        Some(known) if known.stamp == current.stamp => {
            return Ok(Some(settle::same_again(known)));
        }
        other => other,
    };
    let grown = before
        .as_ref()
        .filter(|before| before.stamp.file == current.stamp.file)
        .and_then(|before| current.stamp.size.checked_sub(before.stamp.size));
    let Some(StateRead {
        state: doing,
        running,
        subagents,
        unclosed,
    }) = state_in(host, &current, grown).await?
    else {
        return Ok(None);
    };
    // "Done" from an end without a reason for stopping is held back for a
    // round ([`settle`]).
    let (doing, unsettled) = if unclosed {
        settle::first_look(before.as_ref())
    } else {
        (doing, false)
    };
    Ok(Some(Remembered {
        stamp: current.stamp,
        state: doing,
        running,
        subagents,
        unsettled,
        quiet: 0,
    }))
}

/// What a round reads of the end of a session file.
struct StateRead {
    state: mimir_proto::AgentState,
    running: Option<RunningTool>,
    subagents: u32,
    /// The file ends with an entry of the agent that names no reason for
    /// stopping.
    unclosed: bool,
}

/// How much of the end of a session file a round reads at least.
const STATE_LEAST_BYTES: u64 = 16 << 10;

/// How many bytes of the end of a session file a round reads first, for a
/// file that has grown by `grown` bytes since the round before read it
/// (`None`: not read before, or another file): twice what was appended,
/// at least [`STATE_LEAST_BYTES`], at most [`STATE_END_BYTES`]. The state
/// stands at the very end, and over SSH every byte of it travels.
fn first_state_bytes(grown: Option<u64>) -> u64 {
    match grown {
        Some(grown) => grown
            .saturating_mul(2)
            .clamp(STATE_LEAST_BYTES, STATE_END_BYTES),
        None => STATE_END_BYTES,
    }
}

/// The most subagents a round says an agent runs.
const MAX_SUBAGENTS: u32 = 64;

/// How many subagents the agent of a transcript runs, at most
/// [`MAX_SUBAGENTS`].
fn subagents_in(transcript: &Transcript) -> u32 {
    u32::try_from(transcript.open_subagents)
        .unwrap_or(MAX_SUBAGENTS)
        .min(MAX_SUBAGENTS)
}

/// What the agent does, read from the end of its session file, the tool
/// call that runs while it works, and how many subagents it runs. `None`
/// if the file went away between the listing and now.
///
/// Little of the file is read: first about what was appended since the
/// round before ([`first_state_bytes`]), then [`STATE_END_BYTES`]. Only if
/// that end says nothing and the file is longer (its last entry is larger
/// than what was read, as the result of a tool can be) is as much read as
/// for the answer about one pane. What was read is let go of here: only
/// the state and the plain name of the tool that runs leave.
async fn state_in(
    host: &dyn Host,
    current: &Current,
    grown: Option<u64>,
) -> Result<Option<StateRead>, HostError> {
    let first = first_state_bytes(grown);
    let steps = [
        Some(first),
        (first < STATE_END_BYTES).then_some(STATE_END_BYTES),
        Some(end_bytes_for(current.stamp.size)),
    ];
    let mut read = None;
    for most in steps.into_iter().flatten() {
        let Some((transcript, ending)) = read_end(host, current, most).await? else {
            return Ok(None);
        };
        let told = state(&transcript, ending);
        read = Some(StateRead {
            state: state_of(told),
            running: running_call(&transcript, ending).map(running_of),
            subagents: subagents_in(&transcript),
            unclosed: ending == Ending::Unclosed,
        });
        // The end said something, or all of the file was read.
        if told != AgentState::Unknown || current.stamp.size <= most {
            break;
        }
    }
    Ok(read)
}

enum Found {
    Agent(Option<AgentReport>),
    Unchanged,
}

/// The kind of agent in a pane and where it works, as the host says it
/// now. `None` if no agent runs there.
async fn agent_now(
    host: &dyn Host,
    root: Root,
) -> Result<Option<(AgentKind, Option<String>)>, HostError> {
    let Some(first) = first_of(host, root).await? else {
        return Ok(None);
    };
    let listing = host.processes().await?;
    let Some(agent) = find_agent(&parse_ps(&listing), first) else {
        return Ok(None);
    };
    // The directory of the agent itself, not that of the shell it was
    // started from: the agent names its sessions after its own.
    let directory = host.working_directory(agent.pid).await?;
    Ok(Some((agent.kind, directory)))
}

async fn find(
    host: &dyn Host,
    root: Root,
    known: Option<AgentStamp>,
    hooked: Option<HomePath>,
    about: About,
) -> Result<Found, HostError> {
    let About { ends, saw } = about;
    // What the round over all panes has just found is not asked again:
    // one listing of the processes of a host serves the round, the panel
    // and the inbox.
    let settled = saw.as_ref().and_then(|saw| saw.remembered.clone());
    let now = match saw {
        Some(saw) => Some((saw.kind, saw.directory)),
        None => agent_now(host, root).await?,
    };
    let Some((agent_kind, directory)) = now else {
        return Ok(Found::Agent(None));
    };
    let kind = agent_kind;
    let without_session = |directory: Option<String>| {
        Found::Agent(Some(AgentReport {
            kind,
            directory,
            session: None,
        }))
    };
    // The file a hook of Claude Code named, while it is there; else the
    // newest of the directory.
    let named = match (hooked, agent_kind) {
        (Some(file), AgentKind::ClaudeCode) => current_at(host, file).await?,
        _ => None,
    };
    let current = match named {
        Some(current) => Some(current),
        None => current_of(host, agent_kind, directory.as_deref()).await?,
    };
    let Some(current) = current else {
        return Ok(without_session(directory));
    };
    if known.as_ref() == Some(&current.stamp) {
        return Ok(Found::Unchanged);
    }
    // Gone between the listing and now: the agent is there, its session is
    // not.
    let most = end_bytes_for(current.stamp.size);
    let read = match &ends {
        // Only what was appended since the last reading for this pane.
        Some((pane, ends)) => {
            let bounds = (
                most,
                usize::try_from(SESSION_END_BYTES).unwrap_or(usize::MAX),
                usize::try_from(SESSION_STEP_BYTES).unwrap_or(usize::MAX),
            );
            let file = &current.file;
            appended::read(host, ends, *pane, file, current.stamp.size, bounds)
                .await?
                .map(|(end, inside)| read_end_bytes(&end, inside))
        }
        None => read_end(host, &current, most).await?,
    };
    let Some((transcript, ending)) = read else {
        return Ok(without_session(directory));
    };
    // "Done" from an end without a reason for stopping is the round's to
    // settle ([`settle`]): where a round read this very state of the
    // file, the panel says what the round says.
    let doing = match settled {
        Some(settled) if ending == Ending::Unclosed && settled.stamp == current.stamp => {
            settled.state
        }
        _ => state_of(state(&transcript, ending)),
    };
    let session = AgentSession {
        stamp: current.stamp,
        state: doing,
        damaged: u32::try_from(transcript.damaged).unwrap_or(u32::MAX),
        turns: transcript.turns.into_iter().map(turn).collect(),
    };
    Ok(Found::Agent(Some(AgentReport {
        kind,
        directory,
        session: Some(session),
    })))
}

/// The first process of a pane: the program the core started, or what the
/// host says runs in the session of the pane. `None` if the host knows no
/// such session.
pub(crate) async fn first_of(host: &dyn Host, root: Root) -> Result<Option<u32>, HostError> {
    match root {
        Root::Process(process) => Ok(Some(process)),
        Root::Session(session) => host.first_process(&session).await,
        Root::Marked { session, mark } => {
            if let Some(session) = session {
                match host.first_process(&session).await {
                    Ok(Some(first)) => return Ok(Some(first)),
                    // No such session, or a host that keeps none: the
                    // shell was started without one, with the mark.
                    Ok(None) | Err(HostError::NotSupported(_)) => {}
                    Err(other) => return Err(other),
                }
            }
            // Only a shell started without a session carries the mark: a
            // session that is gone finds nothing here.
            match host.marked_shell(&mark).await {
                Err(HostError::NotSupported(_)) => Ok(None),
                other => other,
            }
        }
    }
}

/// The session file an agent writes into right now, and its state as the
/// listing showed it.
struct Current {
    file: HomePath,
    stamp: AgentStamp,
}

/// The current session of an agent that works in `directory`: of the
/// sessions Claude Code keeps for that directory, the one changed last.
/// `None` if Mimir cannot read the sessions of this kind of agent, if the
/// host did not tell where the agent works, or if no session is there.
async fn current_of(
    host: &dyn Host,
    kind: AgentKind,
    directory: Option<&str>,
) -> Result<Option<Current>, HostError> {
    if !adapter(kind).abilities().session_files {
        return Ok(None);
    }
    let Some(place) = directory.and_then(sessions_of) else {
        return Ok(None);
    };
    let files: Vec<SessionFile> = host
        .list_files(&place)
        .await?
        .into_iter()
        .map(session_file)
        .collect();
    let Some(current) = current_session(&files) else {
        return Ok(None);
    };
    let Some(file) = file_in(&place, &current.name) else {
        return Ok(None);
    };
    Ok(Some(Current {
        file,
        stamp: AgentStamp {
            file: current.name.clone(),
            size: current.size,
            modified_ms: current.modified_ms,
        },
    }))
}

/// A session file named by its place, with its state as the listing of its
/// directory shows it. `None` if it is not there.
async fn current_at(host: &dyn Host, file: HomePath) -> Result<Option<Current>, HostError> {
    let Some((name, place)) = file.names().split_last() else {
        return Ok(None);
    };
    let Some(place) = HomePath::new(place.iter().cloned()) else {
        return Ok(None);
    };
    let found = host
        .list_files(&place)
        .await?
        .into_iter()
        .find(|listed| listed.name == *name);
    Ok(found.map(|listed| Current {
        stamp: AgentStamp {
            file: listed.name,
            size: listed.size,
            modified_ms: listed.modified_ms,
        },
        file,
    }))
}

/// Reads at most the last `most` bytes of a session file and what they
/// say. `None` if the file is not there any more.
async fn read_end(
    host: &dyn Host,
    current: &Current,
    most: u64,
) -> Result<Option<(Transcript, Ending)>, HostError> {
    let Some(end) = host.read_file_end(&current.file, most).await? else {
        return Ok(None);
    };
    // As many bytes as were asked for of a longer file: they start inside
    // it, and the rest of a line at their start is no damage.
    let inside = current.stamp.size > most && end.len() as u64 >= most;
    Ok(Some(read_end_bytes(&end, inside)))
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

fn state_of(state: AgentState) -> mimir_proto::AgentState {
    match state {
        AgentState::Working => mimir_proto::AgentState::Working,
        AgentState::Waiting => mimir_proto::AgentState::Waiting,
        AgentState::Done => mimir_proto::AgentState::Done,
        AgentState::Unknown => mimir_proto::AgentState::Unknown,
    }
}

fn running_of(call: RunningCall) -> RunningTool {
    RunningTool {
        name: call.name,
        since_ms: call.since_ms,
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use super::*;
    use crate::host::{Answer, Capabilities, Session, SessionSpec, MAX_FILE_END_BYTES};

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

    /// The session file of the tests, in the place Claude Code keeps the
    /// sessions of `/srv/work`.
    const SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl";

    /// A host on which a shell (40) started Claude Code (41) in
    /// `/srv/work`, with one session file. It counts how much of that file
    /// it was asked for each time, and it may never get around to listing
    /// its processes.
    struct Told {
        silent: bool,
        session: Vec<u8>,
        /// How many bytes each reading of the session asked for.
        asked_for: Mutex<Vec<u64>>,
        listed: AtomicUsize,
    }

    impl Told {
        fn with(session: Vec<u8>) -> Arc<Self> {
            Arc::new(Self {
                silent: false,
                session,
                asked_for: Mutex::new(Vec::new()),
                listed: AtomicUsize::new(0),
            })
        }

        fn silent() -> Arc<Self> {
            Arc::new(Self {
                silent: true,
                session: Vec::new(),
                asked_for: Mutex::new(Vec::new()),
                listed: AtomicUsize::new(0),
            })
        }
    }

    impl Host for Told {
        fn name(&self) -> String {
            "told".to_owned()
        }

        fn capabilities(&self) -> Answer<'_, Capabilities> {
            Box::pin(async { Capabilities::default() })
        }

        fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
            Err(HostError::NotSupported("start programs"))
        }

        fn sessions(&self) -> Answer<'_, Vec<String>> {
            Box::pin(async { Vec::new() })
        }

        fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
            Box::pin(async { Ok(()) })
        }

        fn processes(&self) -> Answer<'_, Result<String, HostError>> {
            Box::pin(async move {
                self.listed.fetch_add(1, Ordering::SeqCst);
                if self.silent {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                }
                Ok("40 1 -bash\n41 40 claude\n".to_owned())
            })
        }

        fn working_directory(
            &self,
            _process: u32,
        ) -> Answer<'_, Result<Option<String>, HostError>> {
            Box::pin(async { Ok(Some("/srv/work".to_owned())) })
        }

        fn list_files<'a>(
            &'a self,
            _directory: &'a HomePath,
        ) -> Answer<'a, Result<Vec<FileInfo>, HostError>> {
            Box::pin(async move {
                Ok(vec![FileInfo {
                    name: SESSION.to_owned(),
                    modified_ms: 5_000,
                    size: self.session.len() as u64,
                }])
            })
        }

        fn read_file_end<'a>(
            &'a self,
            _file: &'a HomePath,
            most: u64,
        ) -> Answer<'a, Result<Option<Vec<u8>>, HostError>> {
            Box::pin(async move {
                self.asked_for.lock().unwrap().push(most);
                let most = usize::try_from(most).unwrap_or(usize::MAX);
                let from = self.session.len().saturating_sub(most);
                Ok(Some(self.session[from..].to_vec()))
            })
        }
    }

    /// A host with or without tmux, on which a shell (40) may carry the
    /// mark of a pane. Only that shell waits at its prompt.
    struct Marks {
        /// What tmux says runs in a session; `None` on a host without tmux.
        session: Option<Option<u32>>,
        /// The one shell with the mark, if there is one.
        marked: Option<u32>,
        asked_for_mark: AtomicUsize,
    }

    impl Marks {
        fn new(session: Option<Option<u32>>, marked: Option<u32>) -> Self {
            Self {
                session,
                marked,
                asked_for_mark: AtomicUsize::new(0),
            }
        }
    }

    impl Host for Marks {
        fn name(&self) -> String {
            "marks".to_owned()
        }

        fn capabilities(&self) -> Answer<'_, Capabilities> {
            Box::pin(async { Capabilities::default() })
        }

        fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
            Err(HostError::NotSupported("start programs"))
        }

        fn sessions(&self) -> Answer<'_, Vec<String>> {
            Box::pin(async { Vec::new() })
        }

        fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
            Box::pin(async { Ok(()) })
        }

        fn first_process<'a>(
            &'a self,
            _session: &'a str,
        ) -> Answer<'a, Result<Option<u32>, HostError>> {
            Box::pin(async move {
                match self.session {
                    Some(first) => Ok(first),
                    None => Err(HostError::NotSupported("say what runs in a session")),
                }
            })
        }

        fn shell_waits(&self, process: u32) -> Answer<'_, Result<Option<bool>, HostError>> {
            Box::pin(async move { Ok(Some(process == 40)) })
        }

        fn marked_shell<'a>(
            &'a self,
            _mark: &'a PaneMark,
        ) -> Answer<'a, Result<Option<u32>, HostError>> {
            Box::pin(async move {
                self.asked_for_mark.fetch_add(1, Ordering::SeqCst);
                Ok(self.marked)
            })
        }
    }

    #[tokio::test]
    async fn the_shell_of_a_pane_on_a_host_is_in_its_session_or_found_by_its_mark() {
        let mark = PaneMark::parse("0123456789abcdef0123456789abcdef").unwrap();
        let marked = |session: Option<&str>| Root::Marked {
            session: session.map(str::to_owned),
            mark: mark.clone(),
        };
        // A session that runs: its first process, and no mark is looked
        // for.
        let host = Marks::new(Some(Some(70)), Some(40));
        assert_eq!(first_of(&host, marked(Some("s"))).await.unwrap(), Some(70));
        assert_eq!(host.asked_for_mark.load(Ordering::SeqCst), 0);
        // A host without tmux keeps no session: the shell with the mark.
        let host = Marks::new(None, Some(40));
        assert_eq!(first_of(&host, marked(Some("s"))).await.unwrap(), Some(40));
        // No such session on the host: the same.
        let host = Marks::new(Some(None), Some(40));
        assert_eq!(first_of(&host, marked(Some("s"))).await.unwrap(), Some(40));
        // A pane of a profile that asks for no session.
        assert_eq!(first_of(&host, marked(None)).await.unwrap(), Some(40));
        assert_eq!(
            shell_waits(&host, marked(None)).await,
            Response::ShellWaits { waits: Some(true) }
        );

        // No shell that is the one with the mark: nothing, and so it
        // cannot be told whether a shell waits.
        let host = Marks::new(None, None);
        assert_eq!(first_of(&host, marked(Some("s"))).await.unwrap(), None);
        assert_eq!(
            shell_waits(&host, marked(None)).await,
            Response::ShellWaits { waits: None }
        );
        // A host that cannot look for a mark: nothing, and no failure.
        let told = Told::with(Vec::new());
        assert_eq!(first_of(told.as_ref(), marked(None)).await.unwrap(), None);
    }

    /// A pane whose first process is the shell of [`Told`].
    fn asked(pane: u64) -> Asked {
        Asked {
            pane: PaneId(pane),
            root: Root::Process(40),
            known: None,
            hooked: None,
        }
    }

    /// A prompt of the user as a line of a session file, with this many
    /// bytes of text in it.
    fn prompt(bytes: usize) -> Vec<u8> {
        let text = "x".repeat(bytes);
        format!("{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"{text}\"}}}}\n")
            .into_bytes()
    }

    #[tokio::test]
    async fn a_host_that_stays_silent_keeps_only_its_own_panes_out_of_a_round() {
        let silent = Told::silent();
        let answering = Told::with(prompt(10));
        let hosts = vec![
            OnHost {
                host: silent.clone(),
                panes: vec![asked(1), asked(2)],
            },
            OnHost {
                host: answering.clone(),
                panes: vec![asked(3)],
            },
        ];

        // The silent host would answer in an hour. The round takes as long
        // as its patience with a host, and what the other host said is in
        // it.
        let patience = Duration::from_millis(200);
        let waited = timeout(Duration::from_secs(60), round(hosts, patience)).await;
        let found = waited.expect("a round does not wait for a host beyond its patience");

        let panes: Vec<PaneId> = found.iter().map(|one| one.agent.pane).collect();
        assert_eq!(panes, [PaneId(3)]);
        assert_eq!(found[0].agent.kind, mimir_proto::AgentKind::ClaudeCode);
        assert_eq!(found[0].agent.directory.as_deref(), Some("/srv/work"));
        // The last entry is a prompt: the agent has the word.
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Working);
        // The silent host was asked, too, and at the same time.
        assert_eq!(silent.listed.load(Ordering::SeqCst), 1);
        assert_eq!(answering.listed.load(Ordering::SeqCst), 1);
    }

    /// A host on which a shell (40) started Claude Code (41) in
    /// `/srv/work`, a repository on the branch `main`, and another shell
    /// (50) works in `/srv/plain`, which is no repository. It counts how
    /// often Git was asked.
    struct InGit {
        asked_git: Mutex<Vec<String>>,
        home: Option<std::path::PathBuf>,
    }

    impl Host for InGit {
        fn name(&self) -> String {
            "in-git".to_owned()
        }

        fn home_directory(&self) -> Option<&Path> {
            self.home.as_deref()
        }

        fn capabilities(&self) -> Answer<'_, Capabilities> {
            Box::pin(async { Capabilities::default() })
        }

        fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
            Err(HostError::NotSupported("start programs"))
        }

        fn sessions(&self) -> Answer<'_, Vec<String>> {
            Box::pin(async { Vec::new() })
        }

        fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
            Box::pin(async { Ok(()) })
        }

        fn processes(&self) -> Answer<'_, Result<String, HostError>> {
            Box::pin(async { Ok("40 1 -bash\n41 40 claude\n50 1 -bash\n".to_owned()) })
        }

        fn working_directory(&self, process: u32) -> Answer<'_, Result<Option<String>, HostError>> {
            Box::pin(async move {
                Ok(match process {
                    40 => Some("/srv/shell".to_owned()),
                    41 => Some("/srv/work".to_owned()),
                    50 => Some("/srv/plain".to_owned()),
                    _ => None,
                })
            })
        }

        fn git_head<'a>(
            &'a self,
            directory: &'a str,
        ) -> Answer<'a, Result<Option<GitHead>, HostError>> {
            Box::pin(async move {
                self.asked_git.lock().unwrap().push(directory.to_owned());
                Ok((directory == "/srv/work").then(|| GitHead {
                    at: mimir_proto::GitAt::Branch {
                        name: "main".to_owned(),
                    },
                    worktree: None,
                }))
            })
        }
    }

    #[tokio::test]
    async fn the_branch_of_a_pane_is_that_of_its_agent_and_git_is_asked_once_a_directory() {
        let host = Arc::new(InGit {
            asked_git: Mutex::new(Vec::new()),
            home: None,
        });
        let pane = |pane: u64, first: u32| Asked {
            pane: PaneId(pane),
            root: Root::Process(first),
            known: None,
            hooked: None,
        };
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![pane(3, 50), pane(1, 40), pane(2, 40)],
        }];

        let found = branches(hosts, Duration::from_secs(60)).await;

        // Panes 1 and 2 run the agent in `/srv/work`, not where their shell
        // works; pane 3 works outside a repository and is left out.
        let panes: Vec<PaneId> = found.iter().map(|branch| branch.pane).collect();
        assert_eq!(panes, [PaneId(1), PaneId(2)]);
        assert_eq!(
            found[0].head.at,
            mimir_proto::GitAt::Branch {
                name: "main".to_owned()
            }
        );
        let mut asked = host.asked_git.lock().unwrap().clone();
        asked.sort();
        assert_eq!(asked, ["/srv/plain", "/srv/work"]);
    }

    /// A host on which three shells work: 40 in `/srv/work/src`, inside
    /// the worktree `/srv/work`; 50 in `/srv/plain`, no repository; 60 in
    /// `/srv/odd`, a repository whose top Git names with a character that
    /// turns the direction of writing. It writes down for which
    /// directories the top was asked.
    struct WithTops {
        asked_top: Mutex<Vec<String>>,
        home: Option<std::path::PathBuf>,
    }

    impl Host for WithTops {
        fn name(&self) -> String {
            "with-tops".to_owned()
        }

        fn home_directory(&self) -> Option<&Path> {
            self.home.as_deref()
        }

        fn capabilities(&self) -> Answer<'_, Capabilities> {
            Box::pin(async { Capabilities::default() })
        }

        fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
            Err(HostError::NotSupported("start programs"))
        }

        fn sessions(&self) -> Answer<'_, Vec<String>> {
            Box::pin(async { Vec::new() })
        }

        fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
            Box::pin(async { Ok(()) })
        }

        fn processes(&self) -> Answer<'_, Result<String, HostError>> {
            Box::pin(async { Ok("40 1 -bash\n50 1 -bash\n60 1 -bash\n".to_owned()) })
        }

        fn working_directory(&self, process: u32) -> Answer<'_, Result<Option<String>, HostError>> {
            Box::pin(async move {
                Ok(match process {
                    40 => Some("/srv/work/src".to_owned()),
                    50 => Some("/srv/plain".to_owned()),
                    60 => Some("/srv/odd".to_owned()),
                    _ => None,
                })
            })
        }

        fn git_head<'a>(
            &'a self,
            directory: &'a str,
        ) -> Answer<'a, Result<Option<GitHead>, HostError>> {
            Box::pin(async move {
                Ok((directory != "/srv/plain").then(|| GitHead {
                    at: mimir_proto::GitAt::Branch {
                        name: "main".to_owned(),
                    },
                    worktree: None,
                }))
            })
        }

        fn git_top<'a>(
            &'a self,
            directory: &'a str,
        ) -> Answer<'a, Result<Option<String>, HostError>> {
            Box::pin(async move {
                self.asked_top.lock().unwrap().push(directory.to_owned());
                Ok(match directory {
                    "/srv/work/src" => Some("/srv/work".to_owned()),
                    "/srv/odd" => Some("/srv/o\u{202e}dd".to_owned()),
                    _ => None,
                })
            })
        }
    }

    #[tokio::test]
    async fn the_top_of_its_worktree_comes_with_the_branch_of_a_pane_as_a_window_shows_it() {
        let pane = |pane: u64, first: u32| Asked {
            pane: PaneId(pane),
            root: Root::Process(first),
            known: None,
            hooked: None,
        };
        for (home, shown) in [(None, "/srv/work"), (Some("/srv"), "~/work")] {
            let host = Arc::new(WithTops {
                asked_top: Mutex::new(Vec::new()),
                home: home.map(Into::into),
            });
            let hosts = vec![OnHost {
                host: host.clone(),
                panes: vec![pane(1, 40), pane(2, 50), pane(3, 60), pane(4, 40)],
            }];

            let found = branches(hosts, Duration::from_secs(60)).await;

            // Pane 2 works outside a repository and is left out. Pane 3
            // keeps its branch, but a top that hides something is none.
            let tops: Vec<(PaneId, Option<&str>)> = found
                .iter()
                .map(|branch| (branch.pane, branch.top.as_deref()))
                .collect();
            assert_eq!(
                tops,
                [
                    (PaneId(1), Some(shown)),
                    (PaneId(3), None),
                    (PaneId(4), Some(shown)),
                ]
            );
            // Asked only where Git said something, once a directory.
            let mut asked = host.asked_top.lock().unwrap().clone();
            asked.sort();
            assert_eq!(asked, ["/srv/odd", "/srv/work/src"]);
        }
    }

    #[tokio::test]
    async fn the_foreground_of_a_pane_is_its_youngest_process_with_the_last_part_of_its_directory()
    {
        let host = Arc::new(InGit {
            asked_git: Mutex::new(Vec::new()),
            home: None,
        });
        let pane = |pane: u64, first: u32| Asked {
            pane: PaneId(pane),
            root: Root::Process(first),
            known: None,
            hooked: None,
        };
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![pane(3, 50), pane(1, 40), pane(2, 77)],
        }];

        let found = foregrounds(hosts, Duration::from_secs(60)).await;

        // Pane 1 runs Claude Code in `/srv/work`; pane 3 only its shell, a
        // login shell without its "-"; pane 2 has no process the listing
        // knows and is left out.
        assert_eq!(
            found,
            [
                PaneForeground {
                    pane: PaneId(1),
                    program: Some("claude".to_owned()),
                    directory: Some("/srv/work".to_owned()),
                },
                PaneForeground {
                    pane: PaneId(3),
                    program: Some("bash".to_owned()),
                    directory: Some("/srv/plain".to_owned()),
                },
            ]
        );
        // Git is not asked for this.
        assert!(host.asked_git.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_directory_of_a_foreground_is_told_below_the_home_the_host_reports() {
        let host = Arc::new(InGit {
            asked_git: Mutex::new(Vec::new()),
            home: Some("/srv".into()),
        });
        let pane = |pane: u64, first: u32| Asked {
            pane: PaneId(pane),
            root: Root::Process(first),
            known: None,
            hooked: None,
        };
        let hosts = vec![OnHost {
            host,
            panes: vec![pane(1, 40), pane(3, 50)],
        }];

        let found = foregrounds(hosts, Duration::from_secs(60)).await;

        let directories: Vec<Option<&str>> = found
            .iter()
            .map(|foreground| foreground.directory.as_deref())
            .collect();
        assert_eq!(directories, [Some("~/work"), Some("~/plain")]);
    }

    #[test]
    fn the_end_of_a_directory_shows_home_as_a_tilde_and_at_most_four_parts() {
        let home = Some(Path::new("/home/ada"));
        assert_eq!(shown_path("/home/ada", home).as_deref(), Some("~"));
        assert_eq!(shown_path("/home/ada/", home).as_deref(), Some("~"));
        assert_eq!(
            shown_path("/home/ada/src/mimir", home).as_deref(),
            Some("~/src/mimir")
        );
        assert_eq!(
            shown_path("/root", Some(Path::new("/root"))).as_deref(),
            Some("~")
        );
        assert_eq!(shown_path("/srv/work", home).as_deref(), Some("/srv/work"));
        assert_eq!(shown_path("/home", home).as_deref(), Some("/home"));
        assert_eq!(shown_path("/", home).as_deref(), Some("/"));
        assert_eq!(
            shown_path("/srv/work/mimir/mimir-rs/crates/ui", home).as_deref(),
            Some("\u{2026}/mimir/mimir-rs/crates/ui")
        );
        assert_eq!(
            shown_path("/home/ada/a/b/c/d/e", home).as_deref(),
            Some("\u{2026}/b/c/d/e")
        );
        // A part that is not plain makes the whole none.
        assert_eq!(shown_path("/srv/a\u{202e}b/c", home), None);
        assert_eq!(shown_path("", home), None);
    }

    #[test]
    fn the_home_is_the_one_the_host_reports_not_one_guessed_from_the_path() {
        // A home outside /home: shown as "~" all the same.
        let home = Some(Path::new("/srv/users/ada"));
        assert_eq!(shown_path("/srv/users/ada", home).as_deref(), Some("~"));
        assert_eq!(
            shown_path("/srv/users/ada/src/mimir", home).as_deref(),
            Some("~/src/mimir")
        );
        // Another user's home, and /root for a user who is not root, are
        // no "~".
        assert_eq!(
            shown_path("/home/other", home).as_deref(),
            Some("/home/other")
        );
        assert_eq!(shown_path("/root", home).as_deref(), Some("/root"));
        // A directory that only begins with the name of the home.
        assert_eq!(
            shown_path("/srv/users/adax", home).as_deref(),
            Some("/srv/users/adax")
        );
        // A home that is not known (a host over SSH): never a "~", rather
        // the path as it is than a wrong one.
        assert_eq!(shown_path("/home/ada", None).as_deref(), Some("/home/ada"));
        assert_eq!(shown_path("/root/src", None).as_deref(), Some("/root/src"));
        // A home that is not plain, relative or the root makes no "~".
        assert_eq!(
            shown_path("/x", Some(Path::new("/"))).as_deref(),
            Some("/x")
        );
        assert_eq!(
            shown_path("/home/ada", Some(Path::new("home/ada"))).as_deref(),
            Some("/home/ada")
        );
    }

    #[test]
    fn the_last_part_of_a_directory_is_plain_or_none() {
        assert_eq!(last_part("/srv/work/mimir-rs").as_deref(), Some("mimir-rs"));
        assert_eq!(last_part("/home/u/").as_deref(), Some("u"));
        assert_eq!(last_part("/").as_deref(), Some("/"));
        assert_eq!(last_part(""), None);
        assert_eq!(last_part("/srv/a\u{202e}b"), None);
        assert_eq!(last_part("/srv/a\u{1b}[2Jb"), None);
        assert_eq!(last_part(&format!("/srv/{}", "x".repeat(65))), None);
        assert_eq!(
            last_part(&format!("/srv/{}", "ä".repeat(64))),
            Some("ä".repeat(64))
        );
    }

    #[tokio::test]
    async fn a_round_reads_little_of_a_session_and_more_only_if_that_says_nothing() {
        // A session of a long day whose last entry is short: the state is
        // told from a short end of the file, in one reading.
        let mut long = prompt(2 * STATE_END_BYTES as usize);
        long.extend(prompt(10));
        let host = Told::with(long);
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![asked(1)],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Working);
        assert_eq!(*host.asked_for.lock().unwrap(), [STATE_END_BYTES]);

        // The last entry alone is longer than that end: the end of it says
        // nothing, so the file is read once more, as far as for the answer
        // about one pane, and then it tells.
        let size = prompt(2 * STATE_END_BYTES as usize).len() as u64;
        let host = Told::with(prompt(2 * STATE_END_BYTES as usize));
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![asked(1)],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Working);
        assert_eq!(
            *host.asked_for.lock().unwrap(),
            [STATE_END_BYTES, end_bytes_for(size)]
        );

        // What is kept of it for the next round is the stamp of the file
        // and the state, and with them the file is not read again.
        let kept = found[0].remembered.clone().expect("the session was read");
        assert_eq!(kept.stamp.file, SESSION);
        assert_eq!(kept.state, mimir_proto::AgentState::Working);
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![Asked {
                known: Some(kept.clone()),
                ..asked(1)
            }],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        // One more round has found the file as it is.
        let again = Remembered {
            quiet: kept.quiet + 1,
            ..kept
        };
        assert_eq!(found[0].remembered.as_ref(), Some(&again));
        assert_eq!(host.asked_for.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_round_names_the_tool_that_runs_and_keeps_it_with_the_stamp() {
        let mut session = prompt(10);
        session.extend_from_slice(
            br#"{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{"id":"m1","content":[{"type":"tool_use","id":"x","name":"Bash","input":{"command":"cargo test"}}]}}"#,
        );
        session.push(b'\n');
        let host = Told::with(session);
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![asked(1)],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        let bash = RunningTool {
            name: "Bash".to_owned(),
            since_ms: Some(1_791_367_205_000),
        };
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Working);
        assert_eq!(found[0].agent.running.as_ref(), Some(&bash));
        // Its name and start, never on what it was called.
        let kept = found[0].remembered.clone().expect("the session was read");
        assert_eq!(kept.running.as_ref(), Some(&bash));

        // The file is as it was: the next round names it from what it
        // kept, without reading.
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![Asked {
                known: Some(kept),
                ..asked(1)
            }],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found[0].agent.running.as_ref(), Some(&bash));
        assert_eq!(host.asked_for.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_agent_that_waits_runs_no_tool_in_a_round() {
        let mut session = prompt(10);
        session.extend_from_slice(
            br#"{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{"id":"m1","content":[{"type":"tool_use","id":"q","name":"AskUserQuestion","input":{}}]}}"#,
        );
        session.push(b'\n');
        let hosts = vec![OnHost {
            host: Told::with(session),
            panes: vec![asked(1)],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Waiting);
        assert_eq!(found[0].agent.running, None);
    }
    #[tokio::test]
    async fn what_the_hooks_said_comes_before_the_session_file_in_a_round() {
        // The file says the agent works; its hooks say it waits.
        let host = Told::with(prompt(10));
        let waits = Hooked {
            agent: AgentKind::ClaudeCode,
            state: mimir_proto::AgentState::Waiting,
            running: Some(RunningTool {
                name: "Bash".to_owned(),
                since_ms: Some(7),
            }),
            subagents: 0,
            waits_for: Some(WaitsFor::Permission),
            tool_from_file: false,
            doubt: false,
        };
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![Asked {
                hooked: Some(waits),
                ..asked(1)
            }],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Waiting);
        assert!(found[0].agent.from_hooks);
        // A tool runs only while the agent works.
        assert_eq!(found[0].agent.running, None);
        assert_eq!(found[0].agent.directory.as_deref(), Some("/srv/work"));
        // The file was not read, and nothing of it is kept.
        assert!(host.asked_for.lock().unwrap().is_empty());
        assert_eq!(found[0].remembered, None);

        // While it works, the tool the hooks named runs.
        let works = Hooked {
            agent: AgentKind::ClaudeCode,
            state: mimir_proto::AgentState::Working,
            running: Some(RunningTool {
                name: "Edit".to_owned(),
                since_ms: Some(9),
            }),
            subagents: 0,
            waits_for: None,
            tool_from_file: false,
            doubt: false,
        };
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![Asked {
                hooked: Some(works),
                ..asked(1)
            }],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Working);
        assert_eq!(
            found[0]
                .agent
                .running
                .as_ref()
                .map(|tool| tool.name.as_str()),
            Some("Edit")
        );

        // Without hook state the file is read, as before.
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![asked(1)],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Working);
        assert!(!found[0].agent.from_hooks);
        assert_eq!(host.asked_for.lock().unwrap().len(), 1);
    }

    /// A session file in which the agent started three subagents in one
    /// message and one of them is over.
    fn three_subagents_one_over() -> Vec<u8> {
        let mut session = prompt(10);
        session.extend_from_slice(
            br#"{"type":"assistant","timestamp":"2026-10-07T10:00:05Z","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"tool_use","id":"a1","name":"Agent","input":{}},{"type":"tool_use","id":"a2","name":"Agent","input":{}},{"type":"tool_use","id":"a3","name":"Task","input":{}}]}}"#,
        );
        session.push(b'\n');
        session.extend_from_slice(
            br#"{"type":"user","timestamp":"2026-10-07T10:00:09Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"a2","content":"x"}]}}"#,
        );
        session.push(b'\n');
        session
    }

    #[tokio::test]
    async fn subagents_come_from_the_hooks_first_and_from_the_session_file_otherwise() {
        let host = Told::with(three_subagents_one_over());

        // Without hooks: the open calls of `Agent` and `Task` in the file,
        // and never what the agent waits for.
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![asked(1)],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert!(!found[0].agent.from_hooks);
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Working);
        assert_eq!(found[0].agent.subagents, 2);
        assert_eq!(found[0].agent.waits_for, None);
        let kept = found[0].remembered.clone().expect("the session was read");
        assert_eq!(kept.subagents, 2);
        assert_eq!(host.asked_for.lock().unwrap().len(), 1);

        // The file has not changed: what was kept is said again, unread.
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![Asked {
                known: Some(kept),
                ..asked(1)
            }],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found[0].agent.subagents, 2);
        assert_eq!(host.asked_for.lock().unwrap().len(), 1);

        // With hooks: what they counted, and what the agent waits for; the
        // file is not read.
        let manager = Hooked {
            agent: AgentKind::ClaudeCode,
            state: mimir_proto::AgentState::Working,
            running: None,
            subagents: 5,
            waits_for: Some(WaitsFor::Subagents),
            tool_from_file: false,
            doubt: false,
        };
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![Asked {
                hooked: Some(manager.clone()),
                ..asked(1)
            }],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert!(found[0].agent.from_hooks);
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Working);
        assert_eq!(found[0].agent.subagents, 5);
        assert_eq!(found[0].agent.waits_for, Some(WaitsFor::Subagents));
        assert_eq!(host.asked_for.lock().unwrap().len(), 1);

        // Hooks that count none: none, even though the file has two.
        let none = Hooked {
            agent: AgentKind::ClaudeCode,
            subagents: 0,
            waits_for: None,
            ..manager.clone()
        };
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![Asked {
                hooked: Some(none),
                ..asked(1)
            }],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found[0].agent.subagents, 0);

        // Never more than 64.
        let too_many = Hooked {
            agent: AgentKind::ClaudeCode,
            subagents: 1000,
            ..manager
        };
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![Asked {
                hooked: Some(too_many),
                ..asked(1)
            }],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found[0].agent.subagents, 64);
    }

    #[tokio::test]
    async fn over_ssh_the_state_is_the_hooks_and_the_tool_the_session_file_s() {
        // The file says the agent works with a tool whose result is there;
        // the hooks (of a host, naming no tool) say it waits.
        let host = Told::with(prompt(10));
        let waits = Hooked {
            agent: AgentKind::ClaudeCode,
            state: mimir_proto::AgentState::Waiting,
            running: None,
            subagents: 2,
            waits_for: Some(WaitsFor::Permission),
            tool_from_file: true,
            doubt: false,
        };
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![Asked {
                hooked: Some(waits.clone()),
                ..asked(1)
            }],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found.len(), 1);
        assert!(found[0].agent.from_hooks);
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Waiting);
        assert_eq!(found[0].agent.subagents, 2);
        assert_eq!(found[0].agent.waits_for, Some(WaitsFor::Permission));
        // The file was read for the tool, and is kept for the next round.
        assert_eq!(host.asked_for.lock().unwrap().len(), 1);
        let kept = found[0].remembered.clone().expect("the session was read");
        // A tool shows only while the hooks say the agent works.
        assert_eq!(found[0].agent.running, None);

        // The file has not changed: it is not read again.
        let hosts = vec![OnHost {
            host: host.clone(),
            panes: vec![Asked {
                hooked: Some(Hooked {
                    agent: AgentKind::ClaudeCode,
                    state: mimir_proto::AgentState::Working,
                    waits_for: None,
                    ..waits
                }),
                known: Some(kept.clone()),
                ..asked(1)
            }],
        }];
        let found = round(hosts, Duration::from_secs(60)).await;
        assert_eq!(found[0].agent.state, mimir_proto::AgentState::Working);
        assert_eq!(found[0].agent.running, kept.running);
        assert_eq!(host.asked_for.lock().unwrap().len(), 1);
    }

    /// A host whose listing of its processes fails: it is not connected,
    /// its command fails, or the question to it dies with a panic.
    enum Failing {
        NotConnected,
        Fails,
        Dies,
    }

    impl Host for Failing {
        fn name(&self) -> String {
            "failing".to_owned()
        }

        fn capabilities(&self) -> Answer<'_, Capabilities> {
            Box::pin(async { Capabilities::default() })
        }

        fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
            Err(HostError::NotSupported("start programs"))
        }

        fn sessions(&self) -> Answer<'_, Vec<String>> {
            Box::pin(async { Vec::new() })
        }

        fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
            Box::pin(async { Ok(()) })
        }

        fn processes(&self) -> Answer<'_, Result<String, HostError>> {
            Box::pin(async move {
                match self {
                    Failing::NotConnected => Err(HostError::NotConnected),
                    Failing::Fails => Err(HostError::Failed(1)),
                    Failing::Dies => panic!("the question to this host dies"),
                }
            })
        }
    }

    #[tokio::test]
    async fn a_round_names_the_panes_whose_host_did_not_answer() {
        let hosts = vec![
            // Too slow.
            OnHost {
                host: Told::silent(),
                panes: vec![asked(1), asked(2)],
            },
            // Answers.
            OnHost {
                host: Told::with(prompt(10)),
                panes: vec![asked(3)],
            },
            // Says that it is not connected: that is an answer, the end of
            // the connection.
            OnHost {
                host: Arc::new(Failing::NotConnected),
                panes: vec![asked(4)],
            },
            // Fails otherwise, or its question dies: no answer.
            OnHost {
                host: Arc::new(Failing::Fails),
                panes: vec![asked(5)],
            },
            OnHost {
                host: Arc::new(Failing::Dies),
                panes: vec![asked(6)],
            },
        ];
        let patience = Duration::from_millis(200);
        let told = timeout(Duration::from_secs(60), asked_round(hosts, patience))
            .await
            .expect("a round does not wait for a host beyond its patience");

        let found: Vec<PaneId> = told.found.iter().map(|one| one.agent.pane).collect();
        assert_eq!(found, [PaneId(3)]);
        let mut unanswered = told.unanswered.clone();
        unanswered.sort_unstable();
        assert_eq!(unanswered, [PaneId(1), PaneId(2), PaneId(5), PaneId(6)]);
    }

    #[tokio::test]
    async fn the_panel_reads_the_session_file_the_hooks_named() {
        let host = Told::with(prompt(10));
        let place = [".claude", "projects", "-srv-work"];
        let named = HomePath::new(place.iter().copied().chain([SESSION])).unwrap();
        let answer = report(host.as_ref(), Root::Process(40), None, Some(named)).await;
        let Response::Agent { agent: Some(agent) } = answer else {
            panic!("{answer:?}");
        };
        assert_eq!(
            agent.session.map(|session| session.stamp.file),
            Some(SESSION.to_owned())
        );

        // A file the directory does not have: the newest of it, as before.
        let gone = HomePath::new(place.iter().copied().chain(["gone.jsonl"])).unwrap();
        let answer = report(host.as_ref(), Root::Process(40), None, Some(gone)).await;
        let Response::Agent { agent: Some(agent) } = answer else {
            panic!("{answer:?}");
        };
        assert_eq!(
            agent.session.map(|session| session.stamp.file),
            Some(SESSION.to_owned())
        );
    }
}
