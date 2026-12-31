//! Codex, by the name of its program and nothing else. Mimir does not
//! support it (`CLAUDE.md`, "Nicht bauen"): it is no
//! [`mimir_proto::AgentKind`], has no [`crate::Adapter`] and is shown
//! nowhere as an agent. It is recognised for the one question which agent
//! sits at the terminal of a pane ([`crate::front`]), because the owner lets
//! one AI instruct it there (`docs/SPEC.md`, "Mit dem Programm im Pane
//! sprechen").

use mimir_proto::AgentProgram;

use crate::adapter::Recognised;

#[derive(Debug)]
pub struct Codex;

impl Recognised for Codex {
    fn program(&self) -> AgentProgram {
        AgentProgram::Codex
    }

    fn programs(&self) -> &'static [&'static str] {
        &["codex"]
    }

    fn packages(&self) -> &'static [&'static str] {
        &[]
    }

    /// Seen on 31 December 2026: the program of the process is
    /// `~/.codex/packages/standalone/releases/<version>/bin/codex`. The
    /// others: its npm package (a start script, and the program it runs, in
    /// it or in a package for each system), and a package of the
    /// distribution.
    fn installed_as(&self) -> &'static [&'static str] {
        &[
            ".codex/packages/standalone/releases/#/bin/codex",
            "node_modules/@openai/codex/bin/codex.js",
            "node_modules/@openai/codex/vendor/*/codex/codex",
            "node_modules/@openai/codex-*/vendor/*/codex/codex",
            "/usr/bin/codex",
            "/usr/local/bin/codex",
        ]
    }
}
