//! Which process is an agent program, for whoever lets something through
//! because of it: on this machine by the whole path of the file it executes,
//! never by what it calls itself and never by the name of the file alone; on
//! a host by what the host lists.

use mimir_agents::front::{agent_installed, agent_named, script_of};
use mimir_agents::{adapter, agent_for_program, recognised, AgentKind};
use mimir_proto::AgentProgram;

fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|word| (*word).to_owned()).collect()
}

fn program(executable: &str, script: Option<&str>) -> Option<AgentProgram> {
    agent_installed(executable, script).map(|(program, _)| program)
}

// The first two are what the system named on 31 December 2026 for Claude
// Code 2.1.358 and Codex 0.180.0.
#[test]
fn an_agent_is_known_by_the_path_it_is_installed_at() {
    for (executable, agent) in [
        (
            "/home/u/.local/share/claude/versions/2.1.358",
            AgentProgram::ClaudeCode,
        ),
        (
            "/home/u/.codex/packages/standalone/releases/0.180.0-aarch64-unknown-linux-musl/bin/codex",
            AgentProgram::Codex,
        ),
        ("/usr/local/bin/claude", AgentProgram::ClaudeCode),
        ("/home/u/.opencode/bin/opencode", AgentProgram::OpenCode),
        (
            "/usr/lib/node_modules/opencode-linux-arm64/bin/opencode",
            AgentProgram::OpenCode,
        ),
        (
            "/usr/lib/node_modules/@openai/codex/vendor/aarch64-unknown-linux-musl/codex/codex",
            AgentProgram::Codex,
        ),
    ] {
        // The path that was matched is what the user is shown.
        assert_eq!(
            agent_installed(executable, None),
            Some((agent, executable)),
            "{executable}"
        );
    }
}

// Finding M3 of the review of `w-auto6`. Fails if the name of the file is
// enough, wherever it lies.
#[test]
fn the_name_of_a_file_proves_nothing() {
    for executable in [
        "/home/u/project/codex",
        "/home/u/project/claude",
        "/home/u/bin/opencode",
        "/home/u/usr/bin/codex",
        "/usr/bin/codex/codex",
        "/home/u/.codex/packages/standalone/releases/evil/bin/codex",
        "/home/u/.opencode/bin/../../project/opencode",
        "/home/u/node_modules/@openai/codex/vendor/x/y/codex/codex",
        "/home/u/claude/versions/2.1.358",
        "/home/u/share/claude/versions/run.sh",
        "/home/u/share/claude/versions/2.1.358/bash",
        // Near misses.
        "/usr/bin/codex-code-mode-host",
        "/usr/bin/Codex",
        "codex",
        "",
        "/",
        "/bin/bash",
        "/usr/bin/ssh",
        "/usr/bin/sudo",
    ] {
        assert_eq!(program(executable, None), None, "{executable}");
        // What it calls itself, or is given to run, adds nothing.
        let script = "/usr/lib/node_modules/@openai/codex/bin/codex.js";
        assert_eq!(program(executable, Some(script)), None, "{executable}");
    }
}

// Fails if an option of the interpreter is stepped over (`-e` and `-r` run
// something else than the script that is named behind them), or if a script
// counts by its own name.
#[test]
fn a_script_counts_as_the_first_word_behind_its_interpreter_and_where_it_is_installed() {
    let node = "/usr/bin/node";
    for (script, agent) in [
        (
            "/usr/lib/node_modules/@openai/codex/bin/codex.js",
            AgentProgram::Codex,
        ),
        (
            "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
            AgentProgram::ClaudeCode,
        ),
    ] {
        let line = words(&["node", script]);
        assert_eq!(script_of(node, &line), Some(script));
        assert_eq!(agent_installed(node, Some(script)), Some((agent, script)));
        for option in ["-e", "-r", "--inspect", "-"] {
            assert_eq!(script_of(node, &words(&["node", option, script])), None);
        }
        // A shell that runs the same script is a shell.
        assert_eq!(script_of("/bin/sh", &words(&["sh", script])), None);
    }
    for line in [&["node"][..], &["claude"], &["node", "codex.js"]] {
        assert_eq!(script_of(node, &words(line)), None, "{line:?}");
    }
    for script in ["/srv/app/cli.js", "/home/u/project/codex", "/x/codex.js"] {
        assert_eq!(program(node, Some(script)), None, "{script}");
    }
    assert_eq!(program(node, None), None);
}

// What a host lists of its processes. Fails if Codex is not known there, or
// if a word further behind counts.
#[test]
fn a_host_names_an_agent_by_its_command_line() {
    for (command, agent) in [
        ("claude --resume", AgentProgram::ClaudeCode),
        (
            "node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
            AgentProgram::ClaudeCode,
        ),
        ("/home/u/.opencode/bin/opencode", AgentProgram::OpenCode),
        ("codex", AgentProgram::Codex),
        ("node /usr/bin/codex", AgentProgram::Codex),
    ] {
        assert_eq!(agent_named(command), Some(agent), "{command}");
    }
    for command in [
        "bash",
        "-bash",
        "ssh codex",
        "less codex.md",
        "vim codex",
        "node -e codex",
        "tail -f /var/log/claude",
        "",
    ] {
        assert_eq!(agent_named(command), None, "{command}");
    }
}

// Fails if Codex becomes an agent Mimir shows and supports: it is known
// for this one question.
#[test]
fn codex_is_recognised_and_is_no_agent_of_mimirs() {
    assert_eq!(agent_for_program("codex"), None);
    assert_eq!(
        recognised().map(|agent| agent.program()),
        AgentProgram::ALL,
        "one for each, in the same order"
    );
    for kind in AgentKind::ALL {
        assert_ne!(adapter(kind).program(), AgentProgram::Codex);
    }
}
