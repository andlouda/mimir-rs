//! Which agent an SSH host says is in front, for each kind of pane there
//! (`docs/SPEC.md`, "Text und Enter an einen Agenten", the table).

use std::time::Duration;

use mimir_proto::{AgentEvidence, AgentInFront, AgentProgram, InFront, Response};

use super::{answer, who};
use crate::agent::Root;
use crate::host::{Answer, Capabilities, Front, Host, HostError, RunsFile, Session, SessionSpec};
use crate::pane_mark::PaneMark;

const CLAUDE: &str = "/home/u/.local/share/claude/versions/2.1.358";
const NODE: &str = "/usr/bin/node";
const CODEX_SCRIPT: &str = "/usr/lib/node_modules/@openai/codex/bin/codex.js";

/// Process 50 leads, and the terminal hands on keys.
fn front(others: &[&str]) -> Front {
    Front {
        leader: (50, 7),
        others: others.iter().map(|name| (*name).to_owned()).collect(),
        reads_keys: true,
    }
}

fn runs(executable: &str, script: Option<&str>) -> RunsFile {
    RunsFile {
        executable: executable.to_owned(),
        script: script.map(str::to_owned),
    }
}

fn says(program: AgentProgram) -> InFront {
    InFront::Agent(AgentInFront {
        program,
        process: 50,
        started: 7,
        evidence: AgentEvidence::HostSays,
        path: None,
    })
}

/// The production change this fails for: an agent the host names not being
/// one, so that every text for it asks.
#[test]
fn an_agent_that_leads_from_where_it_is_installed_is_one() {
    let claude = says(AgentProgram::ClaudeCode);
    assert_eq!(who(Some(&front(&[])), Some(&runs(CLAUDE, None))), claude);
    // Its tools in the same group change nothing.
    let with_tools = front(&["git", "bash", "mimir"]);
    assert_eq!(who(Some(&with_tools), Some(&runs(CLAUDE, None))), claude);
    let codex = runs(NODE, Some(CODEX_SCRIPT));
    assert_eq!(
        who(Some(&front(&[])), Some(&codex)),
        says(AgentProgram::Codex)
    );
}

/// Finding M1 of the review of `w-open`, as a client made it: `cp /bin/bash
/// ./claude`, then `./claude`. The production change this fails for: a
/// process counting by its name, wherever its file lies.
#[test]
fn a_shell_called_claude_is_no_agent() {
    for file in [
        runs("/home/u/project/claude", None),
        runs("/bin/bash", None),
        // `bash /home/u/project/claude`, and the script of an agent run by a
        // shell.
        runs("/bin/bash", Some("/home/u/project/claude")),
        runs("/bin/bash", Some(CODEX_SCRIPT)),
        runs(NODE, Some("/home/u/project/claude")),
        runs(NODE, None),
    ] {
        assert_eq!(
            who(Some(&front(&[])), Some(&file)),
            InFront::Other,
            "{file:?}"
        );
    }
    // Installed where every program may write.
    let scratch = runs("/tmp/x/.local/share/claude/versions/1", None);
    assert_eq!(who(Some(&front(&[])), Some(&scratch)), InFront::Unknown);
}

/// Finding M1, by accident: the agent started a program in its own group
/// that reads what is typed. The production change this fails for: text and
/// Enter going to a question for a password or into an editor.
#[test]
fn a_program_that_reads_for_itself_beside_the_agent_makes_it_unknown() {
    for name in ["ssh", "sudo", "vim", "gpg"] {
        assert_eq!(
            who(Some(&front(&["git", name])), Some(&runs(CLAUDE, None))),
            InFront::Unknown,
            "{name}"
        );
    }
}

/// Finding M2. Before, this file held that an agent counts where the host
/// cannot read its terminal, and that the list of processes with the hooks
/// is enough where it does not say who is in front. The production change
/// this fails for: anything the host does not say standing for a yes.
#[test]
fn what_the_host_does_not_say_is_unknown_and_nothing_weaker_counts() {
    let claude = runs(CLAUDE, None);
    let no_keys = Front {
        reads_keys: false,
        ..front(&[])
    };
    assert_eq!(who(Some(&no_keys), Some(&claude)), InFront::Unknown);
    assert_eq!(who(None, Some(&claude)), InFront::Unknown);
    assert_eq!(who(Some(&front(&[])), None), InFront::Unknown);
    assert_eq!(who(None, None), InFront::Unknown);
}

/// A host over SSH: with tmux or without, and what it can say. `Err`: the
/// side channel failed.
struct Remote {
    tmux: Option<u32>,
    marked: Option<u32>,
    front: Result<Option<Front>, ()>,
    runs: Result<Option<RunsFile>, ()>,
    slow: bool,
}

impl Remote {
    /// Claude Code leads, in a session of tmux.
    fn with_tmux() -> Self {
        Self {
            tmux: Some(40),
            marked: None,
            front: Ok(Some(front(&[]))),
            runs: Ok(Some(runs(CLAUDE, None))),
            slow: false,
        }
    }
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

    /// The list still names an agent below the pane: it is not to count.
    fn processes(&self) -> Answer<'_, Result<String, HostError>> {
        Box::pin(async { Ok("40 1 -bash\n50 40 claude --resume\n".to_owned()) })
    }

    fn in_front(&self, process: u32) -> Answer<'_, Result<Option<Front>, HostError>> {
        Box::pin(async move {
            assert_eq!(process, 40, "asked of the first process of the pane");
            if self.slow {
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
            self.front.clone().map_err(|()| HostError::NotConnected)
        })
    }

    fn runs_file(&self, process: u32) -> Answer<'_, Result<Option<RunsFile>, HostError>> {
        Box::pin(async move {
            assert_eq!(process, 50, "asked of the leader alone");
            self.runs.clone().map_err(|()| HostError::NotConnected)
        })
    }
}

fn told(front: InFront) -> Response {
    Response::AgentInFront { front }
}

/// Each kind of pane on a host. The production change this fails for: one of
/// them never naming an agent, a pane of which nothing is known naming one,
/// or a question that failed (finding M2: the user suspended the agent, the
/// side channel dropped) being taken for "the host cannot say", with less
/// asked for.
#[tokio::test(start_paused = true)]
async fn each_kind_of_pane_on_a_host_is_asked_its_own_way() {
    let root = || Root::Marked {
        session: Some("pane-1".to_owned()),
        mark: PaneMark::new().expect("a mark"),
    };
    let claude = || told(says(AgentProgram::ClaudeCode));
    assert_eq!(answer(&Remote::with_tmux(), root()).await, claude());
    let bare_with_mark = Remote {
        tmux: None,
        marked: Some(40),
        ..Remote::with_tmux()
    };
    assert_eq!(answer(&bare_with_mark, root()).await, claude());

    let unknown = [
        (
            "a bare pane without a mark",
            Remote {
                tmux: None,
                ..Remote::with_tmux()
            },
        ),
        (
            "the host cannot say who is in front",
            Remote {
                front: Ok(None),
                ..Remote::with_tmux()
            },
        ),
        (
            "the question who is in front failed",
            Remote {
                front: Err(()),
                ..Remote::with_tmux()
            },
        ),
        (
            "the host does not tell the file",
            Remote {
                runs: Ok(None),
                ..Remote::with_tmux()
            },
        ),
        (
            "the question for the file failed",
            Remote {
                runs: Err(()),
                ..Remote::with_tmux()
            },
        ),
        (
            "a slow host",
            Remote {
                slow: true,
                ..Remote::with_tmux()
            },
        ),
    ];
    for (what, host) in unknown {
        assert_eq!(
            answer(&host, root()).await,
            told(InFront::Unknown),
            "{what}"
        );
    }
}
