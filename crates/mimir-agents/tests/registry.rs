//! The agents Mimir knows and the names of their programs. Of the agents of
//! the Go version (`agents/registry.go`) only Claude Code and OpenCode are
//! taken over.

use mimir_agents::{adapter, agent_for_program, AgentKind};

#[test]
fn the_programs_of_claude_code_and_of_opencode_are_agents() {
    assert_eq!(agent_for_program("claude"), Some(AgentKind::ClaudeCode));
    assert_eq!(agent_for_program("opencode"), Some(AgentKind::OpenCode));
}

#[test]
fn a_program_is_known_by_its_name_whatever_its_path_its_case_and_its_script_ending() {
    let claude = [
        "/usr/local/bin/claude",
        "./claude",
        " claude \n",
        "Claude",
        "claude.js",
        "/opt/tools/claude.mjs",
    ];
    for program in claude {
        assert_eq!(
            agent_for_program(program),
            Some(AgentKind::ClaudeCode),
            "{program:?}"
        );
    }
    assert_eq!(
        agent_for_program("/home/u/.local/bin/OPENCODE"),
        Some(AgentKind::OpenCode)
    );
}

#[test]
fn other_programs_are_no_agents() {
    let others = [
        "",
        " ",
        "bash",
        "node",
        // Agents of the Go version that this version does not support.
        "codex",
        "gemini",
        "aider",
        "hermes",
        // The whole name counts, not a part of it.
        "claudex",
        "notclaude",
        "claude-helper",
        "opencode2",
        // A directory, a bare ending, an ending of another system.
        "claude/",
        ".js",
        "claude.exe",
        "claude.js.js.js",
    ];

    for program in others {
        assert_eq!(agent_for_program(program), None, "{program:?}");
    }
}

#[test]
fn every_kind_has_its_programs_and_its_name_in_data() {
    // The names in data are those the Go version wrote, so that what it
    // wrote stays readable.
    assert_eq!(AgentKind::ClaudeCode.id(), "claude");
    assert_eq!(AgentKind::OpenCode.id(), "opencode");
    assert_eq!(AgentKind::ALL, [AgentKind::ClaudeCode, AgentKind::OpenCode]);
    for kind in AgentKind::ALL {
        assert!(!adapter(kind).programs().is_empty(), "{kind:?}");
        for program in adapter(kind).programs() {
            assert_eq!(agent_for_program(program), Some(kind), "{program}");
        }
    }
}

#[test]
fn only_claude_code_keeps_its_sessions_in_files() {
    // OpenCode keeps them in a database, which this crate does not read yet.
    assert!(adapter(AgentKind::ClaudeCode).abilities().session_files);
    assert!(!adapter(AgentKind::OpenCode).abilities().session_files);
}
