//! Which agent sits at the terminal of a pane on an SSH host, as the host
//! says it now (`docs/SPEC.md`, "Text und Enter an einen Agenten"; the
//! owner's word of 31 December 2026: "also wenn claude code oder opencode in
//! dem pane laeuft wo enter gesetzt werden soll, dann soll das auf jeden
//! fall gemacht werden").
//!
//! It is no proof as the one in [`super`]: nobody here can see which file a
//! process of another machine executes, nor who has the terminal open. What
//! there is, the strongest first:
//!
//! - the first process of the pane, from tmux on the host or by the mark of
//!   the shell ([`crate::agent::first_of`]);
//! - the foreground group of its terminal and whether that reads lines, with
//!   the script that is asked before a command as well
//!   ([`crate::host::Front`]);
//! - the list of processes of the host, which says what the members of that
//!   group are, by the words they are shown by as agents anywhere in Mimir;
//! - and where the host cannot say who is in front, the hooks of the pane:
//!   the agent the list names has to be the one whose session they told and
//!   have not told the end of.
//!
//! All of it is asked anew each time; nothing of an earlier round counts.
//! Where nothing names an agent it is not guessed: [`InFront::Other`] where
//! the host names somebody else in front, [`InFront::Unknown`] elsewhere.

use mimir_agents::front::agent_named;
use mimir_agents::process::{find_agent, parse_ps, Process};
use mimir_agents::AgentKind;
use mimir_proto::{AgentEvidence, AgentInFront, AgentProgram, InFront, Response};
use tokio::time::timeout;

use crate::agent::{first_of, Root, REMOTE_PATIENCE};
use crate::host::{Front, Host};

/// The rule, over what the host said. `hooks`: whose session the hooks of
/// the pane told, while they have not told its end.
pub(crate) fn who(
    first: u32,
    front: Option<&Front>,
    processes: &[Process],
    hooks: Option<AgentKind>,
) -> InFront {
    let agent = |program: AgentProgram, process: u32, started: u64| {
        InFront::Agent(AgentInFront {
            program,
            process,
            started,
            evidence: AgentEvidence::HostSays,
            path: None,
        })
    };
    let Some(front) = front else {
        // Nobody says who is in front: the list and the hooks have to name
        // the same agent.
        let found = find_agent(processes, first).filter(|found| hooks == Some(found.kind));
        return found.map_or(InFront::Unknown, |found| {
            let program = mimir_agents::adapter(found.kind).program();
            agent(program, found.pid, 0)
        });
    };
    if front.members.is_empty() {
        return InFront::Unknown;
    }
    let named = front.members.iter().find_map(|(process, started)| {
        let listed = processes.iter().find(|listed| listed.pid == *process)?;
        Some((agent_named(&listed.command)?, *process, *started))
    });
    match named {
        None => InFront::Other,
        // It reads lines: what is typed waits for whoever comes next.
        Some(_) if front.reads_lines == Some(true) => InFront::Unknown,
        Some((program, process, started)) => agent(program, process, started),
    }
}

/// Answers [`mimir_proto::Request::AgentInFront`] for a pane on an SSH host.
/// A host that fails or does not answer in time: unknown.
pub(crate) async fn answer(host: &dyn Host, root: Root, hooks: Option<AgentKind>) -> Response {
    let asked = async {
        let first = first_of(host, root).await.ok().flatten()?;
        let listing = host.processes().await.ok()?;
        // Last: who is in front changes faster than what runs.
        let front = host.in_front(first).await.ok().flatten();
        Some(who(first, front.as_ref(), &parse_ps(&listing), hooks))
    };
    let front = timeout(REMOTE_PATIENCE, asked)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    Response::AgentInFront { front }
}

#[cfg(test)]
#[path = "on_host_tests.rs"]
mod tests;
