//! Which process is an agent program, for whoever lets something through
//! because of it: by the file it executes, never by what it calls itself.

use mimir_agents::front::agent_executed;
use mimir_agents::{adapter, agent_for_program, recognised, AgentKind};
use mimir_proto::AgentProgram;

fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|word| (*word).to_owned()).collect()
}

// The paths are the ones the system named on 31 December 2026 for Claude
// Code 2.1.358 and Codex 0.180.0.
#[test]
fn an_agent_is_known_by_the_file_it_executes() {
    for (executable, program) in [
        (
            "/home/u/.local/share/claude/versions/2.1.358",
            AgentProgram::ClaudeCode,
        ),
        ("/usr/local/bin/claude", AgentProgram::ClaudeCode),
        (
            "/home/u/.codex/packages/standalone/releases/0.180.0-aarch64-unknown-linux-musl/bin/codex",
            AgentProgram::Codex,
        ),
        ("/home/u/.opencode/bin/opencode", AgentProgram::OpenCode),
    ] {
        assert_eq!(agent_executed(executable, &[]), Some(program), "{executable}");
    }
}

// Fails if the name a process gives itself counts.
#[test]
fn what_a_process_calls_itself_proves_nothing() {
    for executable in [
        "/bin/bash",
        "/usr/bin/sleep",
        "/usr/bin/ssh",
        "/usr/bin/sudo",
        "/usr/bin/vim",
        "/usr/bin/nu",
        // Near misses.
        "/usr/bin/codex-code-mode-host",
        "/usr/bin/Codex",
        "/home/u/claude/versions/run.sh",
        "/home/u/versions/2.1.358",
        "/home/u/claude/versions/2.1.358/bash",
        "/home/u/notclaude/versions/2.1.358",
        "claude",
        "",
    ] {
        for line in [&["claude"][..], &["codex", "claude"], &["bash", "/x/codex"]] {
            assert_eq!(agent_executed(executable, &words(line)), None, "{executable}");
        }
    }
}

// Fails if an option of the interpreter is stepped over: `-e` and `-r` run
// something else than the script that is named behind them.
#[test]
fn a_script_counts_as_the_first_word_behind_its_interpreter_alone() {
    let node = "/usr/bin/node";
    for (script, program) in [
        ("/usr/bin/codex", AgentProgram::Codex),
        ("/usr/lib/node_modules/@openai/codex/bin/codex.js", AgentProgram::Codex),
        (
            "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
            AgentProgram::ClaudeCode,
        ),
    ] {
        assert_eq!(
            agent_executed(node, &words(&["node", script])),
            Some(program),
            "{script}"
        );
        for option in ["-e", "-r", "--inspect", "-"] {
            assert_eq!(agent_executed(node, &words(&["node", option, script])), None);
        }
        // A shell that runs the same script is a shell.
        assert_eq!(agent_executed("/bin/sh", &words(&["sh", script])), None);
    }
    for line in [
        &["node"][..],
        &["claude"],
        &["node", "server.js"],
        &["node", "/srv/app/cli.js"],
    ] {
        assert_eq!(agent_executed(node, &words(line)), None, "{line:?}");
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
