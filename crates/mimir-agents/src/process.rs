//! Which process of a pane is an agent.
//!
//! A pane has a first process, usually a shell. An agent runs somewhere
//! below it. The caller gets a process listing from the host
//! ([`PS_COMMAND`]) and the number of the pane's first process;
//! [`find_agent`] says whether one of the processes below it is an agent,
//! and which. The rules are those of the Go version (`agents/process.go`).
//!
//! The listing comes from a host and is data: it is read up to a limit,
//! rows that are no rows are left out, and a listing that runs in circles
//! ends the search.

use std::collections::{HashMap, HashSet};

use crate::registry::{agent_for_program, AgentKind};

/// The command that lists the processes of a host: number, parent and
/// command line of each, without a head line.
pub const PS_COMMAND: [&str; 3] = ["ps", "-eo", "pid=,ppid=,args="];
/// How many bytes of a listing are read.
pub const MAX_PS_BYTES: usize = 4 << 20;
/// How many processes of a listing are read.
pub const MAX_PROCESSES: usize = 65_536;

/// The programs that run another program named after their options
/// (`node …/claude-code/cli.js`).
const INTERPRETERS: [&str; 7] = ["node", "nodejs", "bun", "deno", "sh", "bash", "zsh"];
/// Scripts whose name says nothing; the directory of their package does.
const GENERIC_SCRIPTS: [&str; 6] = [
    "cli.js",
    "cli.mjs",
    "index.js",
    "index.mjs",
    "main.js",
    "bin.js",
];
/// The directories of the packages of the agents.
const PACKAGES: [(&str, AgentKind); 3] = [
    ("claude-code", AgentKind::ClaudeCode),
    ("opencode", AgentKind::OpenCode),
    ("opencode-ai", AgentKind::OpenCode),
];

/// A row of a process listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// The process that started it.
    pub parent: u32,
    /// Its command line as the listing shows it.
    pub command: String,
}

/// An agent among the processes of a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundAgent {
    pub kind: AgentKind,
    pub pid: u32,
}

/// Reads what [`PS_COMMAND`] printed. A row that has no number, no parent
/// or no command is left out; at most [`MAX_PS_BYTES`] and
/// [`MAX_PROCESSES`] are read.
pub fn parse_ps(output: &str) -> Vec<Process> {
    let output = whole_rows_within(output, MAX_PS_BYTES);
    output.lines().filter_map(row).take(MAX_PROCESSES).collect()
}

/// The start of `output` that is no longer than `most` bytes and ends with
/// a whole row.
fn whole_rows_within(output: &str, most: usize) -> &str {
    if output.len() <= most {
        return output;
    }
    let mut cut = most;
    while !output.is_char_boundary(cut) {
        cut -= 1;
    }
    match output[..cut].rfind('\n') {
        Some(line_break) => &output[..line_break],
        None => "",
    }
}

/// One row: a number, the number of the parent, and the rest.
fn row(line: &str) -> Option<Process> {
    let (pid, rest) = first_word(line)?;
    let (parent, rest) = first_word(rest)?;
    let command = rest.trim();
    let pid: u32 = pid.parse().ok()?;
    let parent: u32 = parent.parse().ok()?;
    if pid == 0 || command.is_empty() {
        return None;
    }
    Some(Process {
        pid,
        parent,
        command: command.to_owned(),
    })
}

/// The first word of a text and what follows it.
fn first_word(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    Some(text.split_at(end))
}

/// The name of the file a path leads to.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Which agent a command line starts, if any: its program itself, or the
/// script that an interpreter runs. Nothing later in the line is looked
/// at, so `ssh claude` and `less claude.md` are no agents.
pub fn agent_for_command(command: &str) -> Option<AgentKind> {
    let mut words = command.split_whitespace();
    let program = words.next()?;
    if let Some(kind) = agent_for_program(program) {
        return Some(kind);
    }
    let interpreter = file_name(program).to_ascii_lowercase();
    if !INTERPRETERS.contains(&interpreter.as_str()) {
        return None;
    }
    // The first word after the interpreter that is no option.
    let script = words.find(|word| !word.starts_with('-'))?;
    agent_for_program(script).or_else(|| agent_for_script(script))
}

/// Which agent a script with a name that says nothing belongs to: the one
/// whose package directory is on its path.
fn agent_for_script(script: &str) -> Option<AgentKind> {
    let path = script.to_ascii_lowercase();
    if !GENERIC_SCRIPTS.contains(&file_name(&path)) {
        return None;
    }
    path.split('/').find_map(|directory| {
        PACKAGES
            .iter()
            .find(|(package, _)| *package == directory)
            .map(|(_, kind)| *kind)
    })
}

/// The agent of a pane whose first process is `root`: that process itself,
/// or the nearest one below it that is an agent. Layer by layer, so that
/// the agent's own process is found before anything it started; within a
/// layer the lowest number wins, whatever the order of the listing.
pub fn find_agent(processes: &[Process], root: u32) -> Option<FoundAgent> {
    if root == 0 {
        return None;
    }
    let mut children: HashMap<u32, Vec<&Process>> = HashMap::new();
    let mut first = None;
    for process in processes {
        if process.pid == root {
            first = Some(process);
        }
        children.entry(process.parent).or_default().push(process);
    }
    let first = first?;
    if let Some(kind) = agent_for_command(&first.command) {
        return Some(FoundAgent { kind, pid: root });
    }
    let mut seen = HashSet::from([root]);
    let mut layer = vec![root];
    while !layer.is_empty() {
        let mut below: Vec<&Process> = layer
            .iter()
            .filter_map(|pid| children.get(pid))
            .flatten()
            .copied()
            .filter(|process| seen.insert(process.pid))
            .collect();
        below.sort_by_key(|process| process.pid);
        let found = below.iter().find_map(|process| {
            agent_for_command(&process.command).map(|kind| FoundAgent {
                kind,
                pid: process.pid,
            })
        });
        if found.is_some() {
            return found;
        }
        layer = below.iter().map(|process| process.pid).collect();
    }
    None
}
