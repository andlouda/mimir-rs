//! The adapter of OpenCode. Mimir recognises it in a pane and can say no
//! more: how it calls hooks, whether one can stop a call, and how its
//! sessions are read was never tried (`docs/BLOCKED.md`, "Agenten über
//! Adapter"). Until then every ability is "no", so that an agent that runs
//! unchecked never looks checked.

use mimir_proto::{AgentEvent, AgentKind, AgentProgram};
use serde_json::{Map, Value};

use crate::adapter::{Abilities, Adapter, AnswerKeys, Recognised};

#[derive(Debug)]
pub struct OpenCode;

impl Recognised for OpenCode {
    fn program(&self) -> AgentProgram {
        AgentProgram::OpenCode
    }

    fn programs(&self) -> &'static [&'static str] {
        &["opencode"]
    }

    fn packages(&self) -> &'static [&'static str] {
        &["opencode", "opencode-ai"]
    }

    /// Its own installer, its npm packages (one with the start script, one
    /// with the program for each system), and a package of the distribution.
    fn installed_as(&self) -> &'static [&'static str] {
        &[
            ".opencode/bin/opencode",
            "node_modules/opencode-ai/bin/opencode",
            "node_modules/opencode-*/bin/opencode",
            "/usr/bin/opencode",
            "/usr/local/bin/opencode",
        ]
    }
}

impl Adapter for OpenCode {
    fn kind(&self) -> AgentKind {
        AgentKind::OpenCode
    }

    fn abilities(&self) -> Abilities {
        Abilities::default()
    }

    fn event(&self, _: Map<String, Value>) -> Option<AgentEvent> {
        None
    }

    fn hooks_switched_off(&self, _: &[u8]) -> bool {
        // It has no hooks as far as Mimir knows: nothing of it runs.
        true
    }

    fn resume(&self, _: &str) -> Option<Vec<String>> {
        None
    }

    fn answer_keys(&self, _: &[u8]) -> AnswerKeys {
        AnswerKeys::default()
    }
}
