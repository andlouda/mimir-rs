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

use mimir_proto::cut::part;

use crate::adapter::adapters;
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
/// Those of them that take a command line behind `-c`.
const SHELLS: [&str; 3] = ["sh", "bash", "zsh"];
/// Scripts whose name says nothing; the directory of their package does.
const GENERIC_SCRIPTS: [&str; 6] = [
    "cli.js",
    "cli.mjs",
    "index.js",
    "index.mjs",
    "main.js",
    "bin.js",
];

/// The most characters of the name of a program in the foreground.
pub const MAX_PROGRAM_CHARS: usize = 32;
/// How deep below the first process the foreground is looked for.
const MAX_DEPTH: usize = 64;

/// The process in the foreground of a pane, as far as a listing can tell:
/// below the first process the youngest child (the highest number), and
/// below that again, down to a process without children. The first
/// process itself where it has none. `None` if the first process is not
/// in the listing. A listing that runs in circles ends the search where
/// it turns.
pub fn foreground(processes: &[Process], root: u32) -> Option<&Process> {
    let mut children: HashMap<u32, Vec<&Process>> = HashMap::new();
    let mut current = None;
    for process in processes {
        if process.pid == root {
            current = Some(process);
        }
        children.entry(process.parent).or_default().push(process);
    }
    let mut current = current?;
    let mut seen = HashSet::from([root]);
    for _ in 0..MAX_DEPTH {
        let youngest = children
            .get(&current.pid)
            .and_then(|below| {
                below
                    .iter()
                    .filter(|process| !seen.contains(&process.pid))
                    .max_by_key(|process| process.pid)
            })
            .copied();
        match youngest {
            Some(next) => {
                seen.insert(next.pid);
                current = next;
            }
            None => break,
        }
    }
    Some(current)
}

/// The name of the program of a command line, as a header may show it:
/// the last part of its first word, without the "-" of a login shell. At
/// most [`MAX_PROGRAM_CHARS`] characters of ASCII letters, digits, `.`,
/// `_`, `+` and `-`; anything else is no name. The listing is data from a host.
pub fn program_name(command: &str) -> Option<String> {
    let first = command.split_whitespace().next()?;
    let last = first.rsplit('/').next()?;
    let name = last.strip_prefix('-').unwrap_or(last);
    let plain = !name.is_empty()
        && name.chars().count() <= MAX_PROGRAM_CHARS
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'));
    plain.then(|| name.to_owned())
}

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
    match part(output, ..cut).rfind('\n') {
        Some(line_break) => part(output, ..line_break),
        None => "",
    }
}

/// One row: a number, the number of the parent, and the rest.
fn row(line: &str) -> Option<Process> {
    let (pid, rest) = first_word(line)?;
    let (parent, rest) = first_word(rest)?;
    let command = without_kernel_name(rest.trim());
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

/// The most bytes the kernel's name of a process has (`TASK_COMM_LEN`
/// less its end).
const MAX_KERNEL_NAME: usize = 15;

/// The command line of a row without what the `ps` of busybox puts before
/// it (finding P6 of the audit of 25 December 2026). Where the kernel's
/// name of a process is not the first word of its command line, busybox
/// prints that name in braces first: `{claude} node /usr/…/cli.js`,
/// `{tmux: server} tmux -L x`. An agent started through `#!/usr/bin/env
/// node` is such a process, on every Alpine host and in most containers.
///
/// The name in braces is dropped, never read: the process chose it. It is
/// only taken for one where it has the kernel's form (not empty, at most
/// [`MAX_KERNEL_NAME`] bytes, closed, and followed by a blank and a
/// command line). Everything else is the command line as it stands; a
/// program that is really called `{x}` and has arguments is the one case
/// this reads wrongly, and it then shows as its first argument.
///
/// A kernel name may itself hold `}` and blanks. The name ends at the
/// **last** `} ` within its greatest length, not at the first (finding
/// NT-L5 of the review of this branch): a process that names itself
/// `x} claude ` would otherwise leave `claude } sleep 60` behind, and what
/// it chose as its name would be read as its program after all.
fn without_kernel_name(command: &str) -> &str {
    let Some(inner) = command.strip_prefix('{') else {
        return command;
    };
    // Every `}` within reach that a blank follows; the last one ends the
    // name.
    let end = inner
        .char_indices()
        .take_while(|(at, _)| *at <= MAX_KERNEL_NAME)
        .filter(|(at, character)| {
            *character == '}' && part(inner, at + 1..).starts_with(char::is_whitespace)
        })
        .map(|(at, _)| at)
        .last();
    let Some(end) = end.filter(|end| *end > 0) else {
        return command;
    };
    let line = part(inner, end + 1..).trim_start();
    // A command line has to follow the blank.
    if line.is_empty() {
        command
    } else {
        line
    }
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
    // The first word after the interpreter that is no option. What stands
    // behind `-c` of a shell is a command line and no script: the shell is
    // not the agent, it starts one (a tool of an agent that runs `claude
    // -p`, say), which is a process of its own.
    let shell = SHELLS.contains(&interpreter.as_str());
    let mut script = None;
    for word in words {
        if !word.starts_with('-') {
            script = Some(word);
            break;
        }
        if shell && !word.starts_with("--") && word.contains('c') {
            return None;
        }
    }
    let script = script?;
    agent_for_program(script).or_else(|| agent_for_script(script))
}

/// Which agent a script with a name that says nothing belongs to: the one
/// whose package directory is on its path.
fn agent_for_script(script: &str) -> Option<AgentKind> {
    let path = script.to_ascii_lowercase();
    if !is_generic_script(&path) {
        return None;
    }
    path.split('/').find_map(|directory| {
        adapters()
            .into_iter()
            .find(|adapter| adapter.packages().contains(&directory))
            .map(|adapter| adapter.kind())
    })
}

/// Whether the name of this script, in small letters, says nothing about
/// whose it is.
pub(crate) fn is_generic_script(path: &str) -> bool {
    GENERIC_SCRIPTS.contains(&file_name(path))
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

/// How many agents run at or below `root`: the agent processes there
/// whose parent is not an agent itself, so that a start script and the
/// program it runs are one. More than one means that an agent started
/// another, or that two run side by side. Every process is looked at
/// once, whatever rings the listing has.
pub fn agent_runs_below(processes: &[Process], root: u32) -> usize {
    if root == 0 {
        return 0;
    }
    let mut children: HashMap<u32, Vec<&Process>> = HashMap::new();
    let mut first = None;
    for process in processes {
        if process.pid == root && first.is_none() {
            first = Some(process);
        }
        children.entry(process.parent).or_default().push(process);
    }
    let Some(first) = first else {
        return 0;
    };
    let first_is_one = agent_for_command(&first.command).is_some();
    let mut runs = usize::from(first_is_one);
    let mut seen = HashSet::from([root]);
    // A process and whether it is an agent.
    let mut open = vec![(root, first_is_one)];
    while let Some((pid, parent_is_one)) = open.pop() {
        for process in children.get(&pid).into_iter().flatten() {
            if !seen.insert(process.pid) {
                continue;
            }
            let is_one = agent_for_command(&process.command).is_some();
            if is_one && !parent_is_one {
                runs += 1;
            }
            open.push((process.pid, is_one));
        }
    }
    runs
}

#[cfg(test)]
mod foreground_tests {
    use super::*;

    fn process(pid: u32, parent: u32, command: &str) -> Process {
        Process {
            pid,
            parent,
            command: command.to_owned(),
        }
    }

    #[test]
    fn the_foreground_is_the_youngest_process_below_the_first() {
        let listing = vec![
            process(1, 0, "init"),
            process(10, 1, "-bash"),
            process(11, 10, "sleep 600"),
            process(14, 10, "vim notes.txt"),
            process(15, 14, "/usr/bin/python3 -m pyls"),
            process(20, 1, "other"),
        ];
        assert_eq!(foreground(&listing, 10).map(|p| p.pid), Some(15));
        assert_eq!(foreground(&listing, 20).map(|p| p.pid), Some(20));
        assert_eq!(foreground(&listing, 99), None);
        // A listing that runs in circles ends.
        let circle = vec![process(5, 6, "a"), process(6, 5, "b")];
        assert_eq!(foreground(&circle, 5).map(|p| p.pid), Some(6));
    }

    #[test]
    fn a_program_is_named_by_the_last_part_of_its_first_word_and_only_if_plain() {
        assert_eq!(program_name("-bash").as_deref(), Some("bash"));
        assert_eq!(
            program_name("/usr/bin/vim notes.txt").as_deref(),
            Some("vim")
        );
        assert_eq!(
            program_name("cargo-clippy x").as_deref(),
            Some("cargo-clippy")
        );
        assert_eq!(program_name("g++ a.c").as_deref(), Some("g++"));
        for none in [
            "",
            "   ",
            "/",
            "a\u{1b}[31m",
            "x\u{202e}y",
            "rm;ls",
            &"y".repeat(33),
        ] {
            assert_eq!(program_name(none), None, "{none:?}");
        }
    }

    // Fails without the `!parent_is_one` in `agent_runs_below` (a start
    // script and its program would be two), and without the walk below
    // the first agent (an agent started by an agent would be missed).
    #[test]
    fn agents_below_a_process_are_counted_once_a_start_script_and_its_program() {
        let alone = vec![
            process(10, 1, "-bash"),
            process(11, 10, "bash /usr/local/bin/claude"),
            process(12, 11, "claude --resume"),
            process(13, 12, "bash -c sleep 5"),
        ];
        assert_eq!(agent_runs_below(&alone, 10), 1);
        assert_eq!(agent_runs_below(&alone, 12), 1);
        assert_eq!(agent_runs_below(&alone, 13), 0);
        assert_eq!(agent_runs_below(&alone, 99), 0);
        assert_eq!(agent_runs_below(&alone, 0), 0);
        // The agent runs another Claude Code through its shell.
        let mut nested = alone.clone();
        nested.push(process(14, 13, "claude -p hello"));
        assert_eq!(agent_runs_below(&nested, 10), 2);
        // A listing that runs in circles ends.
        let circle = vec![process(5, 6, "claude"), process(6, 5, "sh")];
        assert_eq!(agent_runs_below(&circle, 5), 1);
    }
}
