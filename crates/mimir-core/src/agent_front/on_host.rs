//! Which agent sits at the terminal of a pane on an SSH host, as the host
//! says it now (`docs/SPEC.md`, "Text und Enter an einen Agenten"; the
//! owner's word of 31 December 2026: "also wenn claude code oder opencode in
//! dem pane laeuft wo enter gesetzt werden soll, dann soll das auf jeden
//! fall gemacht werden").
//!
//! The rule is that of [`super`], over what a host can say (findings M1 and
//! M2 of the review of `w-open`):
//!
//! - the first process of the pane, from tmux on the host or by the mark of
//!   the shell ([`crate::agent::first_of`]);
//! - who **leads** the foreground group of its terminal, and that the
//!   terminal hands on keys ([`crate::host::Front`]);
//! - which file that one process executes, as the system of the host says it
//!   ([`crate::host::RunsFile`]), held against the places an agent is
//!   installed at. Never its name, its title or its command line: a copy of
//!   a shell can be called `claude`.
//!
//! It is no proof as the one here: the host tells it itself, and nobody can
//! see who else has the terminal open. All of it is asked anew each time.
//!
//! Whatever the host does not say (no answer, a cut one, a stopped agent, no
//! `/proc`, a terminal nobody can read) is [`InFront::Unknown`]. There is no
//! weaker rule for that case; the gate asks the user, or takes the text for
//! a command where a shell provably waits.

use mimir_agents::front::agent_installed;
use mimir_proto::{AgentEvidence, AgentInFront, InFront, Response};
use tokio::time::timeout;

use super::is_scratch;
use crate::agent::{first_of, Root, REMOTE_PATIENCE};
use crate::host::{Front, Host, RunsFile};

/// Programs that read what is typed themselves, also where an agent started
/// them in its own group: a question for a password, an editor. By the name
/// the system has for them, which is no proof: it only makes Mimir ask.
const READS_ITSELF: [&str; 15] = [
    "ssh", "sudo", "su", "doas", "gpg", "gpg2", "pinentry", "passwd", "vi", "vim", "nvim", "nano",
    "emacs", "less", "more",
];

/// The rule, over what the host said.
pub(crate) fn who(front: Option<&Front>, runs: Option<&RunsFile>) -> InFront {
    let (Some(front), Some(runs)) = (front, runs) else {
        return InFront::Unknown;
    };
    let Some((program, path)) = agent_installed(&runs.executable, runs.script.as_deref()) else {
        return InFront::Other;
    };
    let reads_itself = |name: &String| READS_ITSELF.contains(&name.as_str());
    if is_scratch(path)
        || is_scratch(&runs.executable)
        || !front.reads_keys
        || front.others.iter().any(reads_itself)
    {
        return InFront::Unknown;
    }
    let (process, started) = front.leader;
    InFront::Agent(AgentInFront {
        program,
        process,
        started,
        evidence: AgentEvidence::HostSays,
        // What a host names is not passed on.
        path: None,
    })
}

/// Answers [`mimir_proto::Request::AgentInFront`] for a pane on an SSH host.
/// A host that fails or does not answer in time: unknown.
pub(crate) async fn answer(host: &dyn Host, root: Root) -> Response {
    let asked = async {
        let first = first_of(host, root).await.ok().flatten()?;
        let front = host.in_front(first).await.ok().flatten()?;
        // Last: what that process executes at this moment.
        let runs = host.runs_file(front.leader.0).await.ok().flatten();
        Some(who(Some(&front), runs.as_ref()))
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
