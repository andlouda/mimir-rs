//! Which agent an SSH host says is in front, for each kind of pane there
//! (`docs/SPEC.md`, "Text und Enter an einen Agenten", the table).

use std::time::Duration;

use mimir_agents::process::Process;
use mimir_agents::AgentKind;
use mimir_proto::{AgentEvidence, AgentInFront, AgentProgram, InFront, Response};

use super::{answer, who};
use crate::agent::Root;
use crate::host::{Answer, Capabilities, Front, Host, HostError, Session, SessionSpec};
use crate::pane_mark::PaneMark;

/// The first process of the pane, a shell, and the agent it started.
const LISTING: &str = "40 1 -bash\n50 40 claude --resume\n60 1 vim notes\n";

fn processes(listing: &str) -> Vec<Process> {
    mimir_agents::process::parse_ps(listing)
}

fn front(members: &[(u32, u64)], reads_lines: Option<bool>) -> Front {
    Front {
        members: members.to_vec(),
        reads_lines,
    }
}

fn says(program: AgentProgram, process: u32, started: u64) -> InFront {
    InFront::Agent(AgentInFront {
        program,
        process,
        started,
        evidence: AgentEvidence::HostSays,
        path: None,
    })
}

/// The production change this fails for: an agent that only runs somewhere
/// below the pane counting although another program or the shell is in front,
/// or a terminal that reads lines taken for one an agent reads keys from.
#[test]
fn the_agent_has_to_be_in_the_foreground() {
    let all = processes(LISTING);
    let keys = Some(false);
    let claude = says(AgentProgram::ClaudeCode, 50, 7);
    assert_eq!(who(40, Some(&front(&[(50, 7)], keys)), &all, None), claude);
    // Its tools in the same group change nothing.
    let with_tool = front(&[(49, 1), (50, 7)], keys);
    assert_eq!(who(40, Some(&with_tool), &all, None), claude);
    // The host cannot read the terminal: it still says who is in front.
    assert_eq!(who(40, Some(&front(&[(50, 7)], None)), &all, None), claude);

    for hooks in [None, Some(AgentKind::ClaudeCode)] {
        // The agent is stopped or in the background: the shell is in front.
        let shell = front(&[(40, 1)], keys);
        assert_eq!(who(40, Some(&shell), &all, hooks), InFront::Other);
        let editor = front(&[(60, 1)], keys);
        assert_eq!(who(40, Some(&editor), &all, hooks), InFront::Other);
        let lines = front(&[(50, 7)], Some(true));
        assert_eq!(who(40, Some(&lines), &all, hooks), InFront::Unknown);
        let nobody = front(&[], keys);
        assert_eq!(who(40, Some(&nobody), &all, hooks), InFront::Unknown);
    }
    let codex = processes("40 1 bash\n50 40 node /usr/bin/codex\n");
    assert_eq!(
        who(40, Some(&front(&[(50, 7)], keys)), &codex, None),
        says(AgentProgram::Codex, 50, 7)
    );
}

/// The production change this fails for: a host that cannot say who is in
/// front being guessed about from the list alone, or from the hooks alone.
#[test]
fn without_a_foreground_the_list_and_the_hooks_have_to_agree() {
    let all = processes(LISTING);
    let claude = Some(AgentKind::ClaudeCode);
    assert_eq!(
        who(40, None, &all, claude),
        says(AgentProgram::ClaudeCode, 50, 0)
    );
    assert_eq!(who(40, None, &all, None), InFront::Unknown);
    assert_eq!(
        who(40, None, &all, Some(AgentKind::OpenCode)),
        InFront::Unknown
    );
    let gone = processes("40 1 -bash\n");
    assert_eq!(who(40, None, &gone, claude), InFront::Unknown);
}

/// A host over SSH: with tmux or without, and what it can say.
struct Remote {
    tmux: Option<u32>,
    marked: Option<u32>,
    front: Option<Front>,
    slow: bool,
}

impl Host for Remote {
    fn name(&self) -> String {
        "remote".to_owned()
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
        Box::pin(async move { Ok(self.tmux) })
    }

    fn marked_shell<'a>(
        &'a self,
        _mark: &'a PaneMark,
    ) -> Answer<'a, Result<Option<u32>, HostError>> {
        Box::pin(async move { Ok(self.marked) })
    }

    fn processes(&self) -> Answer<'_, Result<String, HostError>> {
        Box::pin(async { Ok(LISTING.to_owned()) })
    }

    fn in_front(&self, _process: u32) -> Answer<'_, Result<Option<Front>, HostError>> {
        Box::pin(async move {
            if self.slow {
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
            Ok(self.front.clone())
        })
    }
}

fn told(front: InFront) -> Response {
    Response::AgentInFront { front }
}

/// Each kind of pane on a host. The production change this fails for: one of
/// them never naming an agent, a pane of which nothing is known naming one,
/// or a slow host being waited for without end.
#[tokio::test(start_paused = true)]
async fn each_kind_of_pane_on_a_host_is_asked_its_own_way() {
    let in_front = || Some(front(&[(50, 7)], Some(false)));
    let marked = || Root::Marked {
        session: Some("pane-1".to_owned()),
        mark: PaneMark::new().expect("a mark"),
    };
    let claude = says(AgentProgram::ClaudeCode, 50, 7);
    let tmux = Remote {
        tmux: Some(40),
        marked: None,
        front: in_front(),
        slow: false,
    };
    assert_eq!(answer(&tmux, marked(), None).await, told(claude.clone()));
    let bare_with_mark = Remote {
        tmux: None,
        marked: Some(40),
        front: in_front(),
        slow: false,
    };
    assert_eq!(answer(&bare_with_mark, marked(), None).await, told(claude));
    // Hooks help only where the host cannot say who is in front.
    let cannot_say = Remote {
        tmux: Some(40),
        marked: None,
        front: None,
        slow: false,
    };
    assert_eq!(
        answer(&cannot_say, marked(), Some(AgentKind::ClaudeCode)).await,
        told(says(AgentProgram::ClaudeCode, 50, 0))
    );
    assert_eq!(
        answer(&cannot_say, marked(), None).await,
        told(InFront::Unknown)
    );
    let bare = Remote {
        tmux: None,
        marked: None,
        front: in_front(),
        slow: false,
    };
    assert_eq!(
        answer(&bare, marked(), Some(AgentKind::ClaudeCode)).await,
        told(InFront::Unknown)
    );
    let slow = Remote {
        slow: true,
        ..tmux
    };
    assert_eq!(answer(&slow, marked(), None).await, told(InFront::Unknown));
}
