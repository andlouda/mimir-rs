//! Whether a process is an agent program, for whoever lets something
//! through because of it (`docs/SPEC.md`, "Mit dem Programm im Pane
//! sprechen").
//!
//! Stricter than [`crate::process::agent_for_command`], which finds an
//! agent to show it: a process writes its command line and its title
//! itself, so what counts here is the file the system says it executes.
//! Only for a script is there nothing but the command line; then it has to
//! be the first word behind the interpreter, with no option in between
//! (`node -e … claude` runs something else).

use mimir_proto::AgentProgram;

use crate::adapter::{recognised, Recognised};
use crate::process::is_generic_script;
use crate::registry::bare_name;

/// The interpreters an agent is a script of. No shell: what a shell runs is
/// not what sits at the terminal alone.
const INTERPRETERS: [&str; 4] = ["node", "nodejs", "bun", "deno"];

/// The agent program that a process is: `executable` is the whole path of
/// the file it executes, as the system says it, `words` its command line.
/// `None` for everything that is not certain.
pub fn agent_executed(executable: &str, words: &[String]) -> Option<AgentProgram> {
    if !executable.starts_with('/') {
        return None;
    }
    let name = executable.rsplit('/').next()?;
    let known = recognised();
    let by_file = known
        .iter()
        .find(|agent| agent.programs().contains(&name) || is_a_version_of(**agent, executable));
    if let Some(agent) = by_file {
        return Some(agent.program());
    }
    if !INTERPRETERS.contains(&name) {
        return None;
    }
    let script = words.get(1).filter(|word| !word.starts_with('-'))?;
    let bare = bare_name(script);
    let path = script.to_ascii_lowercase();
    known
        .iter()
        .find(|agent| {
            agent.programs().contains(&bare.as_str())
                || (is_generic_script(&path)
                    && path
                        .split('/')
                        .any(|directory| agent.packages().contains(&directory)))
        })
        .map(|agent| agent.program())
}

/// Whether the file lies where the installer of the agent keeps its
/// versions, and is named like one: a digit first, then digits, letters,
/// `.`, `-` and `+`.
fn is_a_version_of(agent: &dyn Recognised, executable: &str) -> bool {
    let mut parts: Vec<&str> = executable.split('/').collect();
    let Some(file) = parts.pop() else {
        return false;
    };
    let is_version = file.starts_with(|first: char| first.is_ascii_digit())
        && file
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    is_version
        && agent
            .directories_of_versions()
            .iter()
            .any(|directory| parts.ends_with(directory))
}
