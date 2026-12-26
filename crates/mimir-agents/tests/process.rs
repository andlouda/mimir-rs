//! Which process of a pane is an agent: the rows of a process listing, the
//! command line of a process, and the walk through the processes below the
//! first one of a pane. The rules are those of the Go version
//! (`agents/process.go`); where a test goes beyond them it says so.
//!
//! A process listing comes from a host and is data: whatever is in it,
//! reading it neither fails nor goes on without end.

use mimir_agents::{
    agent_for_command, find_agent, parse_ps, AgentKind, FoundAgent, Process, MAX_PROCESSES,
    MAX_PS_BYTES, PS_COMMAND,
};

fn process(pid: u32, parent: u32, command: &str) -> Process {
    Process {
        pid,
        parent,
        command: command.to_owned(),
    }
}

#[test]
fn the_listing_is_asked_for_without_a_head_line() {
    // The `=` after each column takes the head line away, with procps as
    // with the ps of other systems.
    assert_eq!(PS_COMMAND, ["ps", "-eo", "pid=,ppid=,args="]);
}

#[test]
fn a_listing_is_read_row_by_row() {
    let listing = "    1     0 /sbin/init splash\n  812     1 /usr/sbin/sshd -D\n 4301   812 -bash\n 4410  4301 claude --resume\n";
    assert_eq!(
        parse_ps(listing),
        vec![
            process(1, 0, "/sbin/init splash"),
            process(812, 1, "/usr/sbin/sshd -D"),
            process(4301, 812, "-bash"),
            process(4410, 4301, "claude --resume"),
        ]
    );
}

#[test]
fn rows_that_are_no_rows_are_left_out() {
    let listing = [
        "",
        "   ",
        "PID PPID COMMAND",
        "12",
        "12 1",
        "x 1 claude",
        "12 y claude",
        "-4 1 claude",
        "99999999999999999999 1 claude",
        "0 0 swapper",
        "13\t1\tclaude",
    ]
    .join("\n");
    // A row needs a pid, a parent and a command. Pid 0 is no process.
    assert_eq!(parse_ps(&listing), vec![process(13, 1, "claude")]);
}

/// A listing as the `ps` of busybox prints it (Alpine, most containers):
/// taken on the development machine with `busybox ps -eo pid=,ppid=,args=`
/// (BusyBox of Debian 12) and filled with the rows of an agent. Where the
/// kernel's name of a process is not the first word of its command line,
/// busybox puts it in braces before the line.
const BUSYBOX_LISTING: &str = "\
    1     0 {systemd} /sbin/init splash
    2     0 [kthreadd]
    3     2 [pool_workqueue_]
  640     1 /usr/sbin/sshd -D
 2290   640 -ash
 2301  2290 {claude} node /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js --resume
 2302  2301 {long.sh} /bin/sh ./long.sh one two
 2310   640 {tmux: server} tmux -L mimir new-session -d
 2311  2310 -ash
 2320  2311 {opencode} /usr/bin/node /usr/lib/node_modules/opencode-ai/bin.js
";

/// Finding P6 of the audit of 25 December 2026: on a host whose `ps` is
/// busybox, an agent installed as a script showed as `{claude} node …`.
/// Its first word was neither an agent nor an interpreter, so the pane had
/// no agent, no header and no inbox.
///
/// Fails without `without_kernel_name` in `row`
/// (`crates/mimir-agents/src/process.rs`).
#[test]
fn the_listing_of_busybox_is_read_without_the_names_it_puts_in_braces() {
    let processes = parse_ps(BUSYBOX_LISTING);
    assert_eq!(
        processes,
        vec![
            process(1, 0, "/sbin/init splash"),
            process(2, 0, "[kthreadd]"),
            process(3, 2, "[pool_workqueue_]"),
            process(640, 1, "/usr/sbin/sshd -D"),
            process(2290, 640, "-ash"),
            process(
                2301,
                2290,
                "node /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js --resume"
            ),
            process(2302, 2301, "/bin/sh ./long.sh one two"),
            process(2310, 640, "tmux -L mimir new-session -d"),
            process(2311, 2310, "-ash"),
            process(
                2320,
                2311,
                "/usr/bin/node /usr/lib/node_modules/opencode-ai/bin.js"
            ),
        ]
    );
    // The agents of both panes are found, as with procps.
    assert_eq!(
        find_agent(&processes, 2290),
        Some(FoundAgent {
            kind: AgentKind::ClaudeCode,
            pid: 2301
        })
    );
    assert_eq!(
        find_agent(&processes, 2311),
        Some(FoundAgent {
            kind: AgentKind::OpenCode,
            pid: 2320
        })
    );
    // And the header has a program to show for a script.
    assert_eq!(
        mimir_agents::program_name(&processes[6].command).as_deref(),
        Some("sh")
    );
}

/// The name in braces is chosen by the process: it is dropped, never
/// taken for the program, and only what has the kernel's form is dropped.
#[test]
fn a_name_in_braces_is_never_the_program_and_only_the_kernels_form_is_dropped() {
    let command = |line: &str| parse_ps(line).pop().map(|process| process.command);
    // A process that calls itself an agent is none by that.
    assert_eq!(
        agent_for_command(&command("7 1 {claude} sleep 60").unwrap()),
        None
    );
    assert_eq!(
        command("7 1 {claude} sleep 60").as_deref(),
        Some("sleep 60")
    );
    // Not the kernel's form: left as it stands.
    for kept in [
        "{} sleep 60",
        "{claude}",
        "{claude}sleep 60",
        "{a-name-longer-than-the-kernel-keeps} sleep 60",
        "{unclosed sleep 60",
        "sleep {x} 60",
    ] {
        assert_eq!(
            command(&format!("7 1 {kept}")).as_deref(),
            Some(kept),
            "{kept}"
        );
    }
    // Finding NT-L5 of the review: a kernel name may hold `}` and blanks.
    // The name ends at its last `} `, so nothing of it is left to be read
    // as the program. Fails if `without_kernel_name` takes the first one
    // again: `claude } sleep 60` would then be an agent.
    let hostile = command("7 1 {x} claude } sleep 60").unwrap();
    assert_eq!(hostile, "sleep 60");
    assert_eq!(agent_for_command(&hostile), None);
    assert_eq!(
        command("7 1 {a} b} c} node /x/y.js").as_deref(),
        Some("node /x/y.js")
    );
    // The longest name the kernel keeps, and one with a blank in it.
    assert_eq!(
        command("7 1 {123456789012345} sleep 60").as_deref(),
        Some("sleep 60")
    );
    assert_eq!(
        command("7 1 {Web Content} firefox -contentproc").as_deref(),
        Some("firefox -contentproc")
    );
}

#[test]
fn the_spaces_inside_a_command_stay_as_they_are() {
    // Go joined the words with one blank. The command is only ever split
    // into words again, so this changes nothing; it saves the copy.
    assert_eq!(
        parse_ps(" 7 1 node   /x/cli.js  --flag\r\n"),
        vec![process(7, 1, "node   /x/cli.js  --flag")]
    );
}

#[test]
fn a_listing_longer_than_any_real_one_is_cut_and_not_read_without_end() {
    // Beyond the Go version. Rows after the limit are not read.
    let mut listing = String::new();
    for pid in 1..=MAX_PROCESSES + 50 {
        listing.push_str(&format!("{pid} 1 sleep 1\n"));
    }
    assert_eq!(parse_ps(&listing).len(), MAX_PROCESSES);
}

#[test]
fn a_listing_of_more_bytes_than_the_limit_is_read_up_to_the_limit() {
    // Beyond the Go version. Long rows, so that the limit on the number of
    // processes is not what ends the reading: the rows before the limit
    // are read, and the row the limit goes through is not.
    let command = "x".repeat(1000);
    let row = format!("5 1 {command}\n");
    let whole_rows = MAX_PS_BYTES / row.len();
    assert!(whole_rows + 10 < MAX_PROCESSES);
    let listing = row.repeat(whole_rows + 10);
    assert!(listing.len() > MAX_PS_BYTES);
    let read = parse_ps(&listing);
    assert_eq!(read.len(), whole_rows);
    assert!(read.iter().all(|one| *one == process(5, 1, &command)));
}

#[test]
fn a_command_is_an_agent_by_its_program() {
    for command in [
        "claude",
        "claude --resume",
        "/home/u/.local/bin/claude",
        "/usr/local/bin/claude -p hello",
        "CLAUDE",
    ] {
        assert_eq!(
            agent_for_command(command),
            Some(AgentKind::ClaudeCode),
            "{command}"
        );
    }
    for command in ["opencode", "/usr/bin/opencode run", "opencode   "] {
        assert_eq!(
            agent_for_command(command),
            Some(AgentKind::OpenCode),
            "{command}"
        );
    }
}

#[test]
fn a_command_is_an_agent_by_the_script_an_interpreter_runs() {
    for command in [
        "node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
        "node --max-old-space-size=4096 /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js --resume",
        "/usr/bin/node /home/u/.npm/lib/node_modules/@anthropic-ai/claude-code/cli.mjs",
        "bun /opt/claude-code/index.js",
        "node /home/u/bin/claude",
        "node /home/u/bin/claude.js",
        "bash /home/u/bin/claude",
        "bash --norc -e /home/u/bin/claude",
    ] {
        assert_eq!(agent_for_command(command), Some(AgentKind::ClaudeCode), "{command}");
    }
    assert_eq!(
        agent_for_command("node /usr/lib/node_modules/opencode-ai/bin.js"),
        Some(AgentKind::OpenCode)
    );
}

#[test]
fn a_command_that_only_mentions_an_agent_is_none() {
    // Only the program counts, or the script right after an interpreter.
    // Whatever stands later in the line is an argument of something else.
    for command in [
        "",
        "   ",
        "ssh claude",
        "less claude.md",
        "vim /home/u/claude",
        "grep -r claude .",
        "tail -f /var/log/claude/cli.js",
        "node /srv/app/server.js claude",
        "node /srv/app/cli.js",
        // A script of the agent's package that is not its entry point: a
        // helper the agent started, not the agent.
        "node /usr/lib/node_modules/@anthropic-ai/claude-code/vendor/helper.js",
        "node /usr/lib/node_modules/opencode-ai/postinstall.mjs",
        "node --inspect",
        "node",
        "python3 /opt/claude-code/cli.js",
        "claudette",
        "myclaude",
        "claude-code-router",
        "-bash",
        "tmux new -s claude",
        // A command line, not a script (the shell of an agent's own tool).
        "/bin/bash -c claude -p hello",
        "sh -lc claude",
    ] {
        assert_eq!(agent_for_command(command), None, "{command:?}");
    }
}

#[test]
fn the_first_process_of_a_pane_can_be_the_agent_itself() {
    // A pane started with the agent as its command, or a shell that
    // replaced itself with it.
    let processes = [process(1, 0, "init"), process(40, 1, "claude")];
    assert_eq!(
        find_agent(&processes, 40),
        Some(FoundAgent {
            kind: AgentKind::ClaudeCode,
            pid: 40
        })
    );
}

#[test]
fn the_agent_is_looked_for_below_the_first_process_of_the_pane_and_nowhere_else() {
    let processes = [
        process(1, 0, "init"),
        process(40, 1, "-bash"),
        process(41, 40, "claude"),
        // Another pane with another agent: not this pane's.
        process(50, 1, "-bash"),
        process(51, 50, "opencode"),
    ];
    assert_eq!(
        find_agent(&processes, 40),
        Some(FoundAgent {
            kind: AgentKind::ClaudeCode,
            pid: 41
        })
    );
    assert_eq!(
        find_agent(&processes, 50),
        Some(FoundAgent {
            kind: AgentKind::OpenCode,
            pid: 51
        })
    );
    // A pane with a shell and nothing else.
    assert_eq!(find_agent(&[process(60, 1, "-bash")], 60), None);
    // A first process that is not in the listing, and no process at all.
    assert_eq!(find_agent(&processes, 999), None);
    assert_eq!(find_agent(&processes, 0), None);
    assert_eq!(find_agent(&[], 40), None);
}

#[test]
fn the_agent_nearest_to_the_shell_wins_over_what_it_started_itself() {
    // Layer by layer: the agent's own process is found before a helper
    // that the agent started and that looks like an agent too.
    let processes = [
        process(40, 1, "-bash"),
        process(
            41,
            40,
            "node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
        ),
        process(42, 41, "bash -c opencode run"),
        process(43, 42, "opencode run"),
    ];
    assert_eq!(
        find_agent(&processes, 40),
        Some(FoundAgent {
            kind: AgentKind::ClaudeCode,
            pid: 41
        })
    );
    // Deeper down it is found too, through processes that are none.
    let processes = [
        process(40, 1, "-bash"),
        process(41, 40, "sudo -u dev -i"),
        process(42, 41, "-bash"),
        process(43, 42, "claude"),
    ];
    assert_eq!(find_agent(&processes, 40).map(|found| found.pid), Some(43));
}

#[test]
fn of_two_agents_in_the_same_layer_the_one_with_the_lower_pid_wins() {
    // Beyond the Go version, which took the one that stood first in the
    // listing: the answer must not depend on the order of the rows.
    let one = [
        process(40, 1, "-bash"),
        process(45, 40, "opencode"),
        process(44, 40, "claude"),
    ];
    let other = [one[0].clone(), one[2].clone(), one[1].clone()];
    assert_eq!(find_agent(&one, 40).map(|found| found.pid), Some(44));
    assert_eq!(find_agent(&other, 40).map(|found| found.pid), Some(44));
}

#[test]
fn a_listing_that_runs_in_circles_ends_the_search() {
    // No real listing has a process that is its own ancestor. One that
    // was made up, or two listings glued together, may.
    let processes = [
        process(40, 42, "-bash"),
        process(41, 40, "sleep 1"),
        process(42, 41, "sleep 1"),
        process(7, 7, "sleep 1"),
    ];
    assert_eq!(find_agent(&processes, 40), None);
    assert_eq!(find_agent(&processes, 7), None);
}
