// What the tests of the user's one switch and of text for an agent share
// (`docs/SPEC.md`, "Zwei Arten von Panes: offen und geschlossen", "Text und
// Enter an einen Agenten"). Shared by `#[path]` beside
// `support/swept_gate.rs`; not every program uses every item.
#![allow(dead_code)]

use std::sync::atomic::Ordering;

use mimir_core::access::PaneSite;
use mimir_proto::control::{NamedKey, Tool};
use mimir_proto::{AgentEvidence, AgentInFront, AgentProgram, InFront};

use super::swept_gate::Swept;

pub const PANE: u64 = 1;
pub const OTHER: u64 = 2;
pub const PROJECT: &str = "/home/dev/project";

/// An agent at the terminal, proven on this machine.
pub const CODEX: AgentInFront = AgentInFront {
    program: AgentProgram::Codex,
    process: 41,
    started: 9,
    evidence: AgentEvidence::Proof,
    path: None,
};

/// One an SSH host names.
pub const ON_A_HOST: AgentInFront = AgentInFront {
    program: AgentProgram::ClaudeCode,
    process: 50,
    started: 7,
    evidence: AgentEvidence::HostSays,
    path: None,
};

pub fn questions(swept: &Swept) -> usize {
    swept.window.asked.lock().unwrap().len()
}

pub fn carried(swept: &Swept) -> usize {
    swept.window.carried.lock().unwrap().len()
}

pub fn text(pane: u64, text: &str) -> Tool {
    Tool::WriteText {
        pane,
        text: text.to_owned(),
    }
}

pub fn enter(pane: u64) -> Tool {
    Tool::SendEnter { pane }
}

pub fn key(pane: u64, key: NamedKey) -> Tool {
    Tool::SendKey { pane, key }
}

/// Who sits at the terminal of every pane. The shell does not wait at its
/// prompt then, whoever it is: that is all the old question says.
pub fn in_front(swept: &Swept, front: InFront) {
    *swept.window.in_front.lock().unwrap() = front;
    swept.window.shell_is_busy.store(true, Ordering::SeqCst);
}

/// The shell of every pane is back at its prompt.
pub fn at_the_prompt(swept: &Swept) {
    in_front(swept, InFront::Other);
    swept.window.shell_is_busy.store(false, Ordering::SeqCst);
}

/// The pane of the tests in auto mode by its own switch, the agent at its
/// terminal: the user's one switch is off.
pub fn auto(swept: &Swept) {
    *swept.window.stands.lock().unwrap() = Some(PROJECT.to_owned());
    assert!(swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Local, true));
    in_front(swept, InFront::Agent(CODEX));
}

/// The user's one switch is on, the pane of the tests is an open one by it,
/// and an agent sits at its terminal.
pub fn open(swept: &Swept) {
    *swept.window.stands.lock().unwrap() = Some(PROJECT.to_owned());
    assert!(swept.gate.set_open_unticketed(true));
    assert!(swept.gate.open_takes(PANE, PaneSite::Local));
    assert!(swept.gate.auto_mode(PANE));
    in_front(swept, InFront::Agent(CODEX));
}

/// The call is put to the user, once.
pub async fn asks(swept: &Swept, tool: Tool, why: &str) {
    let before = questions(swept);
    swept.call(tool.clone()).await;
    assert_eq!(questions(swept), before + 1, "{why}: {tool:?}");
}

/// The call is carried out and nobody is asked.
pub async fn goes_unasked(swept: &Swept, tool: Tool) {
    let (asked, done) = (questions(swept), carried(swept));
    let answer = swept.call(tool.clone()).await;
    assert_eq!(questions(swept), asked, "{tool:?}");
    assert_eq!(carried(swept), done + 1, "{tool:?}: {answer:?}");
}
