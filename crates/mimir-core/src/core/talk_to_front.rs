//! Who sits at the terminal in the tests of [`super`], and whose hooks speak.

use super::*;

/// This machine, which says of every pane that Claude Code is in front.
pub(super) struct WithAnAgent {
    pub(super) machine: LocalHost,
}

/// The Claude Code of the pane: a process that runs as long as the test does.
pub(super) fn agent() -> Option<ProcessId> {
    ProcessId::of(std::process::id())
}

/// What a hook of that one says of itself, where one checking entry stands.
pub(super) fn speaker() -> Speaker {
    Speaker {
        agent: agent(),
        entries: Some(1),
    }
}

pub(super) fn claude() -> InFront {
    let agent = agent().expect("this process");
    let started = crate::lineage::seen_in_proc(agent.number).expect("its start");
    InFront::Agent(AgentInFront {
        program: AgentProgram::ClaudeCode,
        process: agent.number,
        started: started.started,
        evidence: AgentEvidence::HostSays,
        path: None,
    })
}

impl Host for WithAnAgent {
    fn name(&self) -> String {
        "with an agent".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        self.machine.capabilities()
    }

    fn open(&self, spec: SessionSpec) -> Result<Session, HostError> {
        self.machine.open(spec)
    }

    fn open_with_hooks(&self, spec: SessionSpec, hooks: &PaneHooks) -> Result<Session, HostError> {
        self.machine.open_with_hooks(spec, hooks)
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn end_session<'a>(&'a self, name: &'a str) -> Answer<'a, Result<(), HostError>> {
        self.machine.end_session(name)
    }

    fn agent_in_front(&self, _process: u32) -> Answer<'_, Result<InFront, HostError>> {
        Box::pin(async { Ok(claude()) })
    }
}
