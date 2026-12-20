//! The agents Mimir knows, and the names of their programs.
//!
//! Of the agents of the Go version only Claude Code and OpenCode are here;
//! the others are not supported (see `CLAUDE.md`, "Nicht bauen"). How the
//! program in a pane is found is not here either: this only says which
//! agent a program name stands for.

/// A coding agent that Mimir knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentKind {
    ClaudeCode,
    OpenCode,
}

/// What a program that is a script can have after its name.
const SCRIPT_ENDINGS: [&str; 2] = [".js", ".mjs"];

impl AgentKind {
    /// Every kind.
    pub const ALL: [AgentKind; 2] = [AgentKind::ClaudeCode, AgentKind::OpenCode];

    /// The name of the kind in data, as the Go version wrote it. Not a text
    /// for the user: those are in the files of the user interface.
    pub fn id(self) -> &'static str {
        match self {
            AgentKind::ClaudeCode => "claude",
            AgentKind::OpenCode => "opencode",
        }
    }

    /// The names of the programs that are this agent, in small letters.
    pub fn programs(self) -> &'static [&'static str] {
        match self {
            AgentKind::ClaudeCode => &["claude"],
            AgentKind::OpenCode => &["opencode"],
        }
    }

    /// Whether the agent keeps its sessions in files that this crate reads.
    /// OpenCode keeps them in a database.
    pub fn has_session_files(self) -> bool {
        matches!(self, AgentKind::ClaudeCode)
    }
}

/// The agent that a program is, by its name: the name of the file without
/// its directory, in any case, with or without the ending of a script.
/// `None` for every other program. The whole name counts: a program whose
/// name only starts like that of an agent is none.
pub fn agent_for_program(program: &str) -> Option<AgentKind> {
    let program = program.trim();
    let file = program.rsplit('/').next().unwrap_or(program);
    let lowercase = file.to_ascii_lowercase();
    let mut name = lowercase.as_str();
    for ending in SCRIPT_ENDINGS {
        name = name.strip_suffix(ending).unwrap_or(name);
    }
    AgentKind::ALL
        .into_iter()
        .find(|kind| kind.programs().contains(&name))
}
