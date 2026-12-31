//! Whether a process is an agent program, for whoever lets something
//! through because of it (`docs/SPEC.md`, "Text und Enter an einen
//! Agenten").
//!
//! On this machine this is stricter than [`agent_for_command`], which finds
//! an agent to show it. A process writes its command line and its title
//! itself, so what counts here is the file the system says it executes. And
//! the name of that file proves nothing either: a copy of a shell can be
//! called `codex` (finding M3 of the review of `w-auto6`). The whole path
//! has to be one an agent is installed at, as its adapter lists them
//! ([`Recognised::installed_as`]). Only for a script is there nothing but
//! the command line: there it is the script that has to be installed so, the
//! first word behind the interpreter ([`script_of`]; `node -e … claude`
//! runs something else), with its links followed by whoever can.
//!
//! Of a host over SSH there is only what it lists, and [`agent_named`] takes
//! that: weaker, and called so wherever it counts.
//!
//! [`Recognised::installed_as`]: crate::adapter::Recognised::installed_as

use mimir_proto::AgentProgram;

use crate::adapter::{adapter, recognised};
use crate::process::agent_for_command;
use crate::registry::bare_name;

/// The interpreters an agent is a script of. No shell: what a shell runs is
/// not what sits at the terminal alone.
const INTERPRETERS: [&str; 4] = ["node", "nodejs", "bun", "deno"];

fn is_interpreter(program: &str) -> bool {
    program
        .rsplit('/')
        .next()
        .is_some_and(|name| INTERPRETERS.contains(&name))
}

/// The script a process runs, as its command line names it: the first word
/// behind the interpreter. `None` where it runs none, where an option stands
/// in between, and for a path that begins nowhere: nobody can say which file
/// that is. A link still has to be followed before it counts.
pub fn script_of<'a>(executable: &str, words: &'a [String]) -> Option<&'a str> {
    if !is_interpreter(executable) {
        return None;
    }
    let script = words.get(1).map(String::as_str)?;
    script.starts_with('/').then_some(script)
}

/// The agent program that a process of this machine is, and the path that
/// says so: `executable` is the whole path of the file it executes, as the
/// system says it, `script` that of the script it runs, with its links
/// followed. `None` for everything that is not certain.
pub fn agent_installed<'a>(
    executable: &'a str,
    script: Option<&'a str>,
) -> Option<(AgentProgram, &'a str)> {
    let path = if is_interpreter(executable) {
        script?
    } else {
        executable
    };
    let known = recognised();
    let agent = known.iter().find(|agent| {
        let mut shapes = agent.installed_as().iter();
        shapes.any(|shape| is_installed_as(path, shape))
    })?;
    Some((agent.program(), path))
}

/// The agent program a command line names, as a host lists it: what Mimir
/// shows as an agent, and Codex by the name of its program or script. The
/// process chose these words itself.
pub fn agent_named(command: &str) -> Option<AgentProgram> {
    if let Some(kind) = agent_for_command(command) {
        return Some(adapter(kind).program());
    }
    let mut words = command.split_whitespace();
    let program = words.next()?;
    let named = |word: &str| {
        let name = bare_name(word);
        let known = recognised();
        let agent = known
            .iter()
            .find(|agent| agent.programs().contains(&name.as_str()))?;
        Some(agent.program())
    };
    if is_interpreter(program) {
        // An option in between is a script of another name.
        return named(words.next()?);
    }
    named(program)
}

/// Whether a path has this shape, name by name (`Recognised::installed_as`
/// says how one is written).
fn is_installed_as(path: &str, shape: &str) -> bool {
    let Some(names) = path.strip_prefix('/') else {
        return false;
    };
    let names: Vec<&str> = names.split('/').collect();
    // Nothing that could lead elsewhere than it reads.
    if names.iter().any(|name| matches!(*name, "" | "." | "..")) {
        return false;
    }
    let (parts, whole): (Vec<&str>, bool) = match shape.strip_prefix('/') {
        Some(from_the_root) => (from_the_root.split('/').collect(), true),
        None => (shape.split('/').collect(), false),
    };
    if names.len() < parts.len() || (whole && names.len() != parts.len()) {
        return false;
    }
    let end = &names[names.len() - parts.len()..];
    end.iter().zip(&parts).all(|(name, part)| fits(name, part))
}

/// Whether one name of a path is what the shape has in its place.
fn fits(name: &str, part: &str) -> bool {
    if part == "#" {
        return is_version(name);
    }
    match part.strip_suffix('*') {
        Some(begins) => name.starts_with(begins),
        None => name == part,
    }
}

/// A digit first, then digits, letters, `.`, `-` and `+`.
fn is_version(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
}
