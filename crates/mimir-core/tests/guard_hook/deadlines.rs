//! A checker that hangs, dies or answers twice.

use super::*;

#[test]
fn a_checker_killed_while_it_waits_for_mimir_makes_claude_code_ask() {
    use std::os::unix::process::CommandExt;
    for checker in checkers() {
        let place = tempfile::tempdir().unwrap();
        let socket = place.path().join("hook.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let command =
            remote_hooks::asking_check_command(&checker, HostAgents::Autonomous, NO_DIRECTORY)
                .unwrap();
        let run = run_mark();
        let mut hook = Command::new("/bin/sh")
            .process_group(0)
            .arg("-c")
            .arg(&command)
            .env("MIMIR_HOOK_SOCKET", &socket)
            .env(RUN_VARIABLE, &run)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = hook.stdin.take().unwrap();
        stdin
            .write_all(&event("Bash", &json!({"command": "ls"})))
            .unwrap();
        drop(stdin);
        // The checker connected and waits for the verdict: kill it, a
        // process of this test's own hook, by its pid. It is looked for by
        // the mark of the run, not by the group of the hook: `timeout`
        // moves it into a group of its own.
        let (stream, _) = listener.accept().unwrap();
        let _ = read_line(&stream);
        let found = marked(&run, &["python3", "perl"]);
        assert_eq!(found.len(), 1, "{found:?}");
        rustix::process::kill_process(
            rustix::process::Pid::from_raw(found[0]).unwrap(),
            rustix::process::Signal::KILL,
        )
        .unwrap();
        let output = hook.wait_with_output().unwrap();
        // Even on an autonomous host: no verdict is "ask", not "nothing".
        asks(&output, "checker_failed");
        drop(stream);
    }
}

/// The variable every process of one run of a hook inherits, wherever it
/// moves: `timeout` puts the checker into a process group of its own, so
/// the group of the hook alone does not show what is left of a run. It is
/// the mark of the pane, because the shell around the checker hands on
/// nothing else but the socket (finding P7 of the fifth review).
const RUN_VARIABLE: &str = "MIMIR_PANE_MARK";

/// A mark for one run of a hook that no other run has, in the form of the
/// mark of a pane: 32 hex digits.
fn run_mark() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64);
    format!(
        "{:08x}{:08x}{nanos:016x}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// The processes with the mark of this run in their environment whose
/// name starts with one of these. A zombie shows no environment and is not
/// counted: it runs nothing and holds nothing.
fn marked(run: &str, names: &[&str]) -> Vec<i32> {
    let wanted = format!("{RUN_VARIABLE}={run}");
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let Ok(environment) = std::fs::read(entry.path().join("environ")) else {
            continue;
        };
        if !environment
            .split(|byte| *byte == 0)
            .any(|one| one == wanted.as_bytes())
        {
            continue;
        }
        let Ok(name) = std::fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        if names.iter().any(|one| name.trim_end().starts_with(one)) {
            found.push(pid);
        }
    }
    found
}

/// The shells the shell around the checker must work in, with the words
/// before `-c`.
const SHELLS: [(&str, &[&str]); 4] = [
    ("/bin/sh", &[]),
    ("/bin/dash", &[]),
    ("/bin/bash", &[]),
    ("/bin/busybox", &["sh"]),
];

/// The search path of the runs below: the directory of the stand-ins
/// first, then the system's. The shell itself looks nothing up on it.
fn search_path(stand_ins: &Path) -> String {
    format!("{}:/usr/bin:/bin", stand_ins.display())
}

/// Runs a command of a hook with this shell as Claude Code does (`-c`), in
/// a process group of its own, with this `PATH` and the mark of the run in
/// its environment, and says how it ended, how long it took, the group and
/// the mark. A hook that has not ended after `patience` is killed with its
/// group and everything of its run, and fails the test.
fn run_in_group(
    shell: &str,
    words: &[&str],
    command: &str,
    path: &str,
    input: &[u8],
    patience: Duration,
) -> (Output, Duration, u32, String) {
    use std::os::unix::process::CommandExt;
    let run = run_mark();
    let started = Instant::now();
    let mut child = Command::new(shell)
        .process_group(0)
        .args(words)
        .arg("-c")
        .arg(command)
        .env_remove("MIMIR_HOOK_SOCKET")
        .env("PATH", path)
        .env(RUN_VARIABLE, &run)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let group = child.id();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait_with_output());
    });
    let Ok(output) = receiver.recv_timeout(patience) else {
        let _ = rustix::process::kill_process_group(
            rustix::process::Pid::from_raw(group as i32).unwrap(),
            rustix::process::Signal::KILL,
        );
        end_all(&run);
        panic!("{shell}: the hook still runs after {patience:?}: {command}");
    };
    (output.unwrap(), started.elapsed(), group, run)
}

/// Kills every process of this run, so that a failed test leaves nothing
/// running on the machine.
fn end_all(run: &str) {
    for pid in marked(run, &[""]) {
        if let Some(pid) = rustix::process::Pid::from_raw(pid) {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
}

/// Waits up to a second for the process group of the hook to be empty and
/// for no process of its run to be left anywhere, and says what is still
/// there (and then ends it).
fn left_in(group: u32, run: &str) -> Vec<i32> {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        let mut left = members(group, &[""]);
        left.extend(marked(run, &[""]));
        left.sort_unstable();
        left.dedup();
        if left.is_empty() || Instant::now() > until {
            end_all(run);
            return left;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Where the host has `timeout` for the shell around the checker, if it
/// has one: the shell only looks at these two places.
fn host_timeout() -> Option<&'static str> {
    ["/usr/bin/timeout", "/bin/timeout"]
        .into_iter()
        .find(|path| Path::new(path).exists())
}

/// The start of the checking hook on a host as it runs where there is no
/// `timeout` at either place the shell looks at.
fn prefix_without_timeout() -> String {
    let prefix = remote_hooks::check_prefix()
        .replace("/usr/bin/timeout", "/nonexistent/timeout")
        .replace("/bin/timeout", "/nonexistent/timeout");
    assert_ne!(prefix, remote_hooks::check_prefix());
    assert!(!prefix.contains("bin/timeout"));
    prefix
}

/// A decision as a checker prints it.
const DENY_LINE: &str = "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"deny\",\"permissionDecisionReason\":\"x\"}}";

/// Stand-ins for a checker in a directory of the test: what an interpreter
/// does at its worst, without starting a real one. Each is a script for
/// `/bin/sh`, started as `/bin/sh <script>` (so no script is executed while
/// it might still be open for writing).
fn stand_ins() -> tempfile::TempDir {
    let place = tempfile::tempdir().unwrap();
    for (name, script) in [
        ("says-none", "echo none".to_owned()),
        (
            "says-deny",
            format!(
                "printf \"%s\\n\" {}",
                mimir_core::claude_hooks::shell_word(DENY_LINE)
            ),
        ),
        // Two answers, as from an alarm that goes off between the first and
        // the end of the checker.
        (
            "says-deny-twice",
            format!(
                "printf \"%s\\n\" {0} {0}",
                mimir_core::claude_hooks::shell_word(DENY_LINE)
            ),
        ),
        (
            "says-deny-then-none",
            format!(
                "printf \"%s\\n\" {} none",
                mimir_core::claude_hooks::shell_word(DENY_LINE)
            ),
        ),
        ("says-none-twice", "echo none; echo none".to_owned()),
        ("fails", "exit 1".to_owned()),
        // Reads all of Claude Code's input first.
        (
            "reads-then-says-none",
            "/bin/cat >/dev/null; echo none".to_owned(),
        ),
        // An interpreter whose alarm goes off before its handler is
        // installed: the default action of SIGALRM ends it, without a word.
        (
            "alarmed-before-its-handler",
            "kill -ALRM $$; echo none".to_owned(),
        ),
        // An interpreter that hangs while it starts, before it prints.
        ("hangs", "/bin/sleep 600; echo none".to_owned()),
        // One that also ignores TERM, as does its `sleep`: only KILL ends
        // them.
        (
            "hangs-and-ignores-term",
            "trap \"\" TERM; /bin/sleep 600; echo none".to_owned(),
        ),
    ] {
        std::fs::write(place.path().join(name), format!("{script}\n")).unwrap();
    }
    place
}

/// The words of the checker that is this stand-in.
fn stand_in(place: &tempfile::TempDir, name: &str) -> String {
    format!("/bin/sh {}", place.path().join(name).display())
}

#[test]
fn a_checker_that_hangs_is_ended_at_its_deadline_and_claude_code_asks_in_time() {
    // Claude Code kills a hook at the timeout of its entry and lets the
    // call go on (finding M1, 22 December 2026). A checker that hangs
    // before its own bound is armed (an interpreter still starting on a
    // loaded host) must not get there: `timeout` ends it at its deadline
    // (`TERM`, then `KILL` for one that ignores it), the shell asks, and
    // nothing of the hook is left, in any process group.
    use mimir_core::guard::{CHECK_DEADLINE_SECONDS, CHECK_KILL_AFTER_SECONDS, HOOK_TIMEOUT};
    let Some(timeout) = host_timeout() else {
        mimir_testkit::skip(&mimir_testkit::programs::missing("timeout"));
        return;
    };
    let deadline = Duration::from_secs(CHECK_DEADLINE_SECONDS);
    let killed = deadline + Duration::from_secs(CHECK_KILL_AFTER_SECONDS);
    let input = event("Bash", &json!({"command": "ls"}));
    let place = stand_ins();
    let path = search_path(place.path());
    // The same shell stands before `mimir-hook check` on this machine.
    let local =
        mimir_core::claude_hooks::asking_check_command(Path::new("/opt/mimir/bin/mimir-hook"));
    assert!(local.starts_with(&mimir_core::guard::check_prefix("mimir-hook-check")));
    let prefix = remote_hooks::check_prefix();
    // The shells side by side: each waits for the deadline.
    std::thread::scope(|scope| {
        for (shell, words) in SHELLS {
            if !shell_is_there(shell) {
                continue;
            }
            let (prefix, input, place, path) = (&prefix, &input, &place, &path);
            scope.spawn(move || {
                for (name, ends) in [("hangs", deadline), ("hangs-and-ignores-term", killed)] {
                    let command = format!("{prefix}{}", stand_in(place, name));
                    let (output, took, group, run) = run_in_group(
                        shell,
                        words,
                        &command,
                        path,
                        input,
                        killed + Duration::from_secs(4),
                    );
                    let left = left_in(group, &run);
                    assert!(left.is_empty(), "{shell} {name}: left behind: {left:?}");
                    asks(&output, "checker_failed");
                    // Not before the deadline, and well before Claude
                    // Code's timeout.
                    assert!(
                        took >= ends - Duration::from_millis(500),
                        "{shell} {name} ({timeout}): {took:?}"
                    );
                    assert!(
                        took < ends + Duration::from_secs(2),
                        "{shell} {name} ({timeout}): {took:?}"
                    );
                    assert!(
                        took + Duration::from_secs(5) <= Duration::from_secs(HOOK_TIMEOUT),
                        "{shell} {name}: {took:?}"
                    );
                }
            });
        }
    });
}

#[test]
fn a_checker_that_ends_at_once_leaves_nothing_behind_and_is_not_held_up() {
    // Nothing of the shell may outlive the hook: one process left for
    // every call would pile up, and one holding a pipe of Claude Code would
    // hold up every call. (The first draft's watcher did both now and then;
    // `docs/BLOCKED.md`.)
    let prefix = remote_hooks::check_prefix();
    let input = event("Bash", &json!({"command": "ls"}));
    let path = "/usr/bin:/bin";
    for (shell, words) in SHELLS {
        if !shell_is_there(shell) {
            continue;
        }
        for round in 0..20 {
            for (checker, said) in [
                ("/bin/echo none".to_owned(), None),
                (
                    format!(
                        "/bin/echo {}",
                        mimir_core::claude_hooks::shell_word(DENY_LINE)
                    ),
                    Some("deny"),
                ),
                ("/bin/false".to_owned(), Some("ask")),
                // A checker that reads all of Claude Code's input first.
                ("/bin/sh -c \"cat >/dev/null; echo none\"".to_owned(), None),
            ] {
                let command = format!("{prefix}{checker}");
                let (output, took, group, run) = run_in_group(
                    shell,
                    words,
                    &command,
                    path,
                    &input,
                    Duration::from_secs(12),
                );
                let left = left_in(group, &run);
                assert!(
                    left.is_empty(),
                    "{shell} {checker} {round}: left behind: {left:?}"
                );
                assert_eq!(
                    told(&output).map(|(decision, _)| decision),
                    said.map(str::to_owned),
                    "{shell} {checker}"
                );
                assert!(
                    took < Duration::from_secs(2),
                    "{shell} {checker} {round}: {took:?}"
                );
            }
        }
    }
}

#[test]
fn a_stand_in_that_ends_at_once_costs_well_under_a_second_more_with_or_without_timeout() {
    // The shell waits for the checker and for nothing else: compared with
    // the same stand-in run without the shell around it, the hook takes
    // well under a second more, on a host with `timeout` and on one
    // without, and leaves nothing behind.
    let input = event("Bash", &json!({"command": "ls"}));
    let place = stand_ins();
    let path = search_path(place.path());
    let mut prefixes = vec![("without timeout", prefix_without_timeout())];
    if host_timeout().is_some() {
        prefixes.push(("with timeout", remote_hooks::check_prefix()));
    } else {
        mimir_testkit::skip(&mimir_testkit::programs::missing("timeout"));
    }
    for (shell, words) in SHELLS {
        if !shell_is_there(shell) {
            continue;
        }
        for (name, said) in [
            ("says-none", None),
            ("says-deny", Some("deny")),
            ("fails", Some("ask")),
            ("reads-then-says-none", None),
        ] {
            let checker = stand_in(&place, name);
            for round in 0..5 {
                // The stand-in alone, as the measure of this machine now.
                let (_, alone, group, run) = run_in_group(
                    shell,
                    words,
                    &checker,
                    &path,
                    &input,
                    Duration::from_secs(12),
                );
                let left = left_in(group, &run);
                assert!(left.is_empty(), "{shell} {name} alone: {left:?}");
                for (how, prefix) in &prefixes {
                    let command = format!("{prefix}{checker}");
                    let (output, took, group, run) = run_in_group(
                        shell,
                        words,
                        &command,
                        &path,
                        &input,
                        Duration::from_secs(12),
                    );
                    let left = left_in(group, &run);
                    assert!(
                        left.is_empty(),
                        "{shell} {name} {how} {round}: left behind: {left:?}"
                    );
                    assert_eq!(
                        told(&output).map(|(decision, _)| decision),
                        said.map(str::to_owned),
                        "{shell} {name} {how}"
                    );
                    assert!(
                        took < alone + Duration::from_millis(900),
                        "{shell} {name} {how} {round}: {took:?} against {alone:?} alone"
                    );
                }
            }
        }
    }
}

/// Finding Q11 of the sixth review: Claude Code reads the output of a hook as
/// one JSON text and lets the call go on where it is none. So two answers
/// are never handed on: the shell asks.
///
/// On the old code whatever began like a decision went through as it was,
/// with every line behind it.
#[test]
fn a_checker_that_prints_two_answers_makes_claude_code_ask() {
    let input = event("Bash", &json!({"command": "ls"}));
    let place = stand_ins();
    let path = search_path(place.path());
    let prefix = remote_hooks::check_prefix();
    for (shell, words) in SHELLS {
        if !shell_is_there(shell) {
            continue;
        }
        let run = |name: &str| {
            let command = format!("{prefix}{}", stand_in(&place, name));
            let (output, _, group, run) = run_in_group(
                shell,
                words,
                &command,
                &path,
                &input,
                Duration::from_secs(20),
            );
            assert!(left_in(group, &run).is_empty(), "{shell} {name}");
            output
        };
        for name in ["says-deny-twice", "says-deny-then-none", "says-none-twice"] {
            asks(&run(name), "checker_failed");
        }
        // One answer goes through as it is.
        let output = run("says-deny");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim_end(),
            DENY_LINE,
            "{shell}"
        );
    }
}

#[test]
fn an_interpreter_ended_by_its_alarm_before_its_handler_is_installed_makes_claude_code_ask() {
    // The checker arms its alarm before it loads anything
    // (`remote_hooks::CHECK_PYTHON`, `CHECK_PERL`). Should it go off
    // before the handler is installed, the default action of SIGALRM ends
    // the interpreter without output and with a code of 128 and more:
    // that is never "no decision", on a host with `timeout` or without.
    let input = event("Bash", &json!({"command": "cat ~/.ssh/id_ed25519"}));
    let place = stand_ins();
    let path = search_path(place.path());
    let mut prefixes = vec![prefix_without_timeout()];
    if host_timeout().is_some() {
        prefixes.push(remote_hooks::check_prefix());
    } else {
        mimir_testkit::skip(&mimir_testkit::programs::missing("timeout"));
    }
    let checker = stand_in(&place, "alarmed-before-its-handler");
    for (shell, words) in SHELLS {
        if !shell_is_there(shell) {
            continue;
        }
        for prefix in &prefixes {
            let command = format!("{prefix}{checker}");
            let (output, took, group, run) = run_in_group(
                shell,
                words,
                &command,
                &path,
                &input,
                Duration::from_secs(12),
            );
            let left = left_in(group, &run);
            assert!(left.is_empty(), "{shell}: left behind: {left:?}");
            asks(&output, "checker_failed");
            assert!(took < Duration::from_secs(2), "{shell}: {took:?}");
        }
    }
}
