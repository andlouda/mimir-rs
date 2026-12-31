//! The rule which agent sits at the terminal of a pane, over what was seen,
//! and what becomes of a host that cannot say it. The same over real
//! processes: `tests/core/agent_in_front.rs`.

use std::time::Duration;

use mimir_proto::{AgentEvidence, AgentInFront, AgentProgram, InFront, Response};

use crate::agent::Root;
use crate::agent_front::{answer, who, Holds, Member, Seen};
use crate::host::{Answer, Capabilities, Host, HostError, Session, SessionSpec, TerminalModes};

const CODEX: &str = "/home/u/.codex/packages/standalone/releases/0.180.0/bin/codex";
const CLAUDE: &str = "/home/u/.local/share/claude/versions/2.1.358";

/// What an agent sets while it reads keys.
const KEYS: TerminalModes = TerminalModes {
    reads_lines: false,
    echoes: false,
    signals: false,
};

fn member(number: u32, executable: &str, holds: Holds) -> Member {
    Member {
        number,
        started: 9,
        executable: Some(executable.to_owned()),
        script: None,
        holds,
    }
}

/// The members of the foreground group 40, the first one its leader.
fn seen(members: Vec<Member>) -> InFront {
    who(&Seen {
        group: 40,
        members,
        modes: Some(KEYS),
    })
}

fn agent(program: AgentProgram) -> InFront {
    let path = match program {
        AgentProgram::ClaudeCode => CLAUDE,
        _ => CODEX,
    };
    agent_at(program, path)
}

fn agent_at(program: AgentProgram, path: &str) -> InFront {
    InFront::Agent(AgentInFront {
        program,
        process: 40,
        started: 9,
        evidence: AgentEvidence::Proof,
        path: Some(path.to_owned()),
    })
}

#[test]
fn an_agent_alone_at_a_terminal_that_hands_on_keys_is_proven() {
    assert_eq!(
        seen(vec![member(40, CODEX, Holds::Yes)]),
        agent(AgentProgram::Codex)
    );
    // Its servers run in its group and have pipes, not the terminal.
    let with_servers = vec![
        member(40, CLAUDE, Holds::Yes),
        member(41, "/usr/bin/node", Holds::No),
        member(42, "/bin/bash", Holds::No),
    ];
    assert_eq!(seen(with_servers), agent(AgentProgram::ClaudeCode));
    // A start script and the program it runs are one.
    let mut script = member(40, "/usr/bin/node", Holds::Yes);
    let package = "/usr/lib/node_modules/@openai/codex/bin/codex.js";
    script.script = Some(package.to_owned());
    assert_eq!(
        seen(vec![script, member(41, CODEX, Holds::Yes)]),
        agent_at(AgentProgram::Codex, package)
    );
}

// Findings H2 and H3: a build, an editor with a shell escape, an inner
// shell, a login elsewhere, and a shell Mimir does not know, in whatever
// state the terminal is.
#[test]
fn any_other_program_in_front_is_no_agent() {
    for executable in [
        "/usr/bin/sleep",
        "/home/u/.cargo/bin/cargo",
        "/usr/bin/vim.basic",
        "/bin/bash",
        "/bin/dash",
        "/usr/bin/nu",
        "/usr/bin/xonsh",
        "/usr/bin/ssh",
        "/usr/bin/docker",
        "/usr/bin/gpg",
        "/usr/bin/pinentry-curses",
        "/usr/bin/tmux",
        "/usr/bin/node",
    ] {
        assert_eq!(
            seen(vec![member(40, executable, Holds::Yes)]),
            InFront::Other,
            "{executable}"
        );
        // Nor where an agent waits behind it in the same group.
        assert_eq!(
            seen(vec![
                member(40, executable, Holds::Yes),
                member(41, CODEX, Holds::Yes)
            ]),
            InFront::Other,
            "{executable}"
        );
    }
}

// `sudo` and `ssh` an agent started, an editor, a shell: whoever else has
// the terminal may read what was meant for the agent. Fails if only the
// leader is looked at.
#[test]
fn a_second_program_at_the_terminal_of_an_agent_ends_the_proof() {
    for (executable, holds) in [
        ("/bin/bash", Holds::Yes),
        ("/usr/bin/vim.basic", Holds::Yes),
        ("/usr/bin/sudo", Holds::Unreadable),
        // Another agent is another reader.
        (CLAUDE, Holds::Yes),
        (CODEX, Holds::Unreadable),
    ] {
        let mut second = member(41, executable, holds);
        assert_eq!(
            seen(vec![member(40, CODEX, Holds::Yes), second.clone()]),
            InFront::Unknown,
            "{executable} {holds:?}"
        );
        second.executable = None;
        assert_eq!(
            seen(vec![member(40, CODEX, Holds::Yes), second]),
            InFront::Unknown
        );
    }
}

#[test]
fn what_could_not_be_seen_is_unknown() {
    // No leader: it has ended, or the system hides it.
    assert_eq!(seen(Vec::new()), InFront::Unknown);
    assert_eq!(
        seen(vec![member(41, CODEX, Holds::Yes)]),
        InFront::Unknown
    );
    // A leader nobody may look into, like `sudo -i`.
    let mut hidden = member(40, "", Holds::Unreadable);
    hidden.executable = None;
    assert_eq!(seen(vec![hidden]), InFront::Unknown);
    for holds in [Holds::No, Holds::Unreadable] {
        assert_eq!(seen(vec![member(40, CODEX, holds)]), InFront::Unknown);
    }
}

// Finding H2: whoever reads no keys leaves the text to the shell behind it.
#[test]
fn an_agent_whose_terminal_reads_lines_echoes_or_makes_signals_is_not_proven() {
    let with = |modes| {
        who(&Seen {
            group: 40,
            members: vec![member(40, CODEX, Holds::Yes)],
            modes,
        })
    };
    assert_eq!(with(Some(KEYS)), agent(AgentProgram::Codex));
    assert_eq!(with(None), InFront::Unknown);
    for modes in [
        TerminalModes {
            reads_lines: true,
            ..KEYS
        },
        TerminalModes {
            echoes: true,
            ..KEYS
        },
        // What a line editor of a shell leaves.
        TerminalModes {
            signals: true,
            ..KEYS
        },
    ] {
        assert_eq!(with(Some(modes)), InFront::Unknown, "{modes:?}");
    }
}

/// A host that says of the first process of a pane what it is told to.
struct Says {
    first: Result<Option<u32>, ()>,
    front: Option<Result<InFront, HostError>>,
    slow: bool,
}

impl Host for Says {
    fn name(&self) -> String {
        "says".to_owned()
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
        Box::pin(async move { self.first.map_err(|()| HostError::NotConnected) })
    }

    fn agent_in_front(&self, _process: u32) -> Answer<'_, Result<InFront, HostError>> {
        Box::pin(async move {
            if self.slow {
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
            match &self.front {
                Some(Ok(front)) => Ok(front.clone()),
                Some(Err(_)) => Err(HostError::Spawn("no".to_owned())),
                None => Err(HostError::NotConnected),
            }
        })
    }
}

/// A host that has not learned the question: every host over SSH.
struct Plain;

impl Host for Plain {
    fn name(&self) -> String {
        "plain".to_owned()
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
}

fn session() -> Root {
    Root::Session("pane-1".to_owned())
}

fn told(front: InFront) -> Response {
    Response::AgentInFront { front }
}

// Finding H1: every failure was the word that let text through. Fails if any
// of them is told as anything but "unknown".
#[tokio::test(start_paused = true)]
async fn a_host_that_fails_is_slow_or_cannot_tell_says_unknown() {
    let proven = || agent(AgentProgram::Codex);
    let good = Says {
        first: Ok(Some(40)),
        front: Some(Ok(proven())),
        slow: false,
    };
    assert_eq!(answer(&good, session()).await, told(proven()));
    for host in [
        // tmux does not say what runs in the session, or there is none.
        Says {
            first: Err(()),
            front: Some(Ok(proven())),
            slow: false,
        },
        Says {
            first: Ok(None),
            front: Some(Ok(proven())),
            slow: false,
        },
        Says {
            first: Ok(Some(40)),
            front: Some(Err(HostError::NotConnected)),
            slow: false,
        },
        Says {
            first: Ok(Some(40)),
            front: None,
            slow: false,
        },
        Says {
            first: Ok(Some(40)),
            front: Some(Ok(proven())),
            slow: true,
        },
    ] {
        assert_eq!(answer(&host, session()).await, told(InFront::Unknown));
    }
    assert_eq!(
        answer(&Plain, Root::Process(40)).await,
        told(InFront::Unknown)
    );
}
