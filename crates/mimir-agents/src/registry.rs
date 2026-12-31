//! Which agent a program name stands for.
//!
//! Of the agents of the Go version only Claude Code and OpenCode are known;
//! the others are not supported (see `CLAUDE.md`, "Nicht bauen"). How the
//! program in a pane is found is not here either: this only asks the
//! adapters ([`crate::adapter`]) whose program a name is.

use crate::adapter::adapters;

pub use mimir_proto::AgentKind;

/// What a program that is a script can have after its name.
const SCRIPT_ENDINGS: [&str; 2] = [".js", ".mjs"];

/// The agent that a program is, by its name: the name of the file without
/// its directory, in any case, with or without the ending of a script.
/// `None` for every other program. The whole name counts: a program whose
/// name only starts like that of an agent is none.
pub fn agent_for_program(program: &str) -> Option<AgentKind> {
    let name = bare_name(program);
    adapters()
        .into_iter()
        .find(|adapter| adapter.programs().contains(&name.as_str()))
        .map(|adapter| adapter.kind())
}

/// The name of a program as the adapters name theirs: in small letters,
/// without its directory and without the ending of a script.
pub(crate) fn bare_name(program: &str) -> String {
    let program = program.trim();
    let file = program.rsplit('/').next().unwrap_or(program);
    let lowercase = file.to_ascii_lowercase();
    let mut name = lowercase.as_str();
    for ending in SCRIPT_ENDINGS {
        name = name.strip_suffix(ending).unwrap_or(name);
    }
    name.to_owned()
}
