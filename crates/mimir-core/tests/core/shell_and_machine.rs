//! The shell at its prompt, and what the machine says of its panes.

use super::*;

/// What the core says about the shell of a pane, asked until it says
/// `expected` or the time is up.
async fn shell_waits_becomes(core: &Core, pane: PaneId, expected: Option<bool>) {
    let mut last = None;
    for _ in 0..100 {
        match core.request(Request::ShellWaits { pane }).await {
            Response::ShellWaits { waits } if waits == expected => return,
            other => last = Some(other),
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the core did not say {expected:?} about the shell: {last:?}");
}

/// Opens a pane with bash in it, interactive, with readline and none of
/// the user's settings, and writing no history: `exec` keeps the number of
/// the first process, so the pane's first process is bash itself.
async fn open_bash(core: &Core, options: &str) -> PaneId {
    let script = format!("HISTFILE= INPUTRC=/dev/null exec bash --norc --noprofile {options} -i");
    let request = Request::OpenPane {
        command: Some(vec!["/bin/sh".into(), "-c".into(), script]),
        directory: None,
        session: None,
        columns: 80,
        rows: 24,
    };
    match core.request(request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    }
}

/// What the core says about the shell of a pane, once.
async fn shell_waits_now(core: &Core, pane: PaneId) -> Option<bool> {
    match core.request(Request::ShellWaits { pane }).await {
        Response::ShellWaits { waits } => waits,
        other => panic!("no answer about the shell: {other:?}"),
    }
}

/// The core says no about the shell of a pane, and keeps saying it for a
/// while: not a moment between two commands.
async fn shell_waits_not(core: &Core, pane: PaneId) {
    tokio::time::sleep(Duration::from_millis(500)).await;
    for _ in 0..5 {
        assert_eq!(shell_waits_now(core, pane).await, Some(false));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn the_core_says_whether_the_shell_of_a_pane_waits_at_its_prompt() {
    let (core, mut events) = start();
    // An interactive shell with a line editor in the terminal of the pane.
    let pane = open_bash(&core, "").await;
    shell_waits_becomes(&core, pane, Some(true)).await;

    // A program it started holds the terminal.
    let input = Request::Input {
        pane,
        bytes: b"sleep 30\n".to_vec(),
    };
    assert_eq!(core.request(input).await, Response::Done);
    shell_waits_becomes(&core, pane, Some(false)).await;

    // A pane whose first process is no shell.
    let other = open(&core, "exec sleep 30").await;
    shell_waits_becomes(&core, other, Some(false)).await;

    // A pane that is not there.
    let unknown = core
        .request(Request::ShellWaits { pane: PaneId(9999) })
        .await;
    assert!(is_error(&unknown, ErrorCode::UnknownPane), "{unknown:?}");
    drop(events.try_recv());
    core.stop().await;
}

/// Finding N7 of the fourth review: the shell itself reads keys with its
/// builtin `read` (the y/n question of a script, a function or a sourced
/// file). It is the foreground process, with no child, as at its prompt;
/// before, the core said that it waits, and a "y" from a client went in
/// unasked. The terminal reads lines then, as no line editor at its prompt
/// leaves it.
#[tokio::test]
async fn a_shell_that_asks_with_its_builtin_read_does_not_wait_at_its_prompt() {
    let (core, mut events) = start();
    for script in [
        // sh, and bash, with a question of their own.
        "printf 'Continue? [y/n] '; read answer; echo \"answer-$answer\"; exec sleep 30",
        "exec bash --norc --noprofile -c 'printf \"Continue? [y/n] \"; read -r answer; \
         echo \"answer-$answer\"; exec sleep 30'",
    ] {
        let pane = open(&core, script).await;
        output_until(&mut events, pane, "Continue? [y/n]").await;
        shell_waits_not(&core, pane).await;
    }
    // bash without a line editor reads its commands as lines: what stands
    // at its prompt cannot be told from a `read`.
    let plain = open_bash(&core, "--noediting").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    shell_waits_not(&core, plain).await;
    drop(events.try_recv());
    core.stop().await;
}

/// Finding N7 of the fourth review: a process in the foreground group of
/// the terminal that is no child of the shell reads the terminal as well:
/// here one left behind by a subshell of a shell without job control.
/// Before, only the children of the shell were looked at.
#[tokio::test]
async fn a_process_left_in_the_foreground_group_holds_the_terminal_though_no_child() {
    let (core, mut events) = start();
    let pane = open_bash(&core, "").await;
    shell_waits_becomes(&core, pane, Some(true)).await;
    let place = tempfile::tempdir().unwrap();
    let number = place.path().join("reader.pid");
    let typed = format!(
        "set +m; (cat </dev/tty >/dev/null & echo $! >'{}'); echo left-$((40 + 2))\n",
        number.display()
    );
    let input = Request::Input {
        pane,
        bytes: typed.into_bytes(),
    };
    assert_eq!(core.request(input).await, Response::Done);
    output_until(&mut events, pane, "left-42").await;

    shell_waits_not(&core, pane).await;

    // Once it is gone, the shell waits again.
    let reader = std::fs::read_to_string(&number).expect("the reader's number");
    let ended = std::process::Command::new("kill")
        .arg("--")
        .arg(reader.trim())
        .status()
        .expect("kill runs");
    assert!(ended.success());
    shell_waits_becomes(&core, pane, Some(true)).await;
    drop(events.try_recv());
    core.stop().await;
}

#[tokio::test]
async fn a_program_on_this_machine_never_writes_to_the_clipboard() {
    let (core, mut events) = start();

    // OSC 52 with "hello" for the clipboard and the primary selection.
    let pane = open(
        &core,
        r"printf '\033]52;c;aGVsbG8=\007\033]52;p;aGVsbG8=\007'; printf done",
    )
    .await;

    loop {
        match next(&mut events).await {
            Event::ClipboardWrite { pane: from, .. } if from == pane => {
                panic!("a local pane wrote to the clipboard")
            }
            Event::PaneExited { pane: from, .. } if from == pane => break,
            _ => {}
        }
    }
}

/// For auto mode of a pane (`docs/SPEC.md`, "Automodus eines Panes"). The
/// production change this fails for: the directory being the one the pane was
/// opened in, or one the program in it says.
#[tokio::test]
async fn the_core_says_where_the_shell_of_a_pane_stands() {
    let place = tempfile::tempdir().unwrap();
    // The program says the home; a core that was told none says none, and then
    // nothing is "below" for the judge (`Ground::floor`).
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        home: Some(place.path().to_owned()),
        ..CoreOptions::default()
    });
    let directory = place.path().canonicalize().unwrap();
    let script = format!(
        "cd '{}'; printf '\\033]7;file:///etc\\007there'; exec sleep 30",
        directory.display()
    );
    let pane = open(&core, &script).await;
    output_until(&mut events, pane, "there").await;
    let Response::ShellPlace {
        directory: told,
        homes,
    } = core.request(Request::ShellPlace { pane }).await
    else {
        panic!("no answer");
    };
    assert_eq!(told.as_deref(), directory.to_str());
    assert!(!homes.is_empty(), "the home of the user is known");
    assert!(homes.iter().all(|home| home.starts_with('/')), "{homes:?}");

    let unknown = core
        .request(Request::ShellPlace { pane: PaneId(9999) })
        .await;
    assert!(is_error(&unknown, ErrorCode::UnknownPane), "{unknown:?}");
    core.stop().await;
}

/// The production change this fails for: a process of no pane, or of nobody,
/// being given one, or one of a pane being given another.
#[tokio::test]
async fn the_core_says_in_which_pane_a_process_runs() {
    let (core, mut events) = start();
    let _other = open(&core, "exec sleep 30").await;
    let place = tempfile::tempdir().unwrap();
    let number = place.path().join("inner.pid");
    // A child of a child of the first process.
    let script = format!(
        "sh -c 'sleep 30 & echo $! >{}; echo ready; wait'; true",
        number.display()
    );
    let pane = open(&core, &script).await;
    output_until(&mut events, pane, "ready").await;
    let inner: u32 = std::fs::read_to_string(&number)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    for (pid, expected) in [(inner, Some(pane)), (std::process::id(), None), (0, None)] {
        assert_eq!(
            core.request(Request::PaneOfProcess { pid }).await,
            Response::PaneOfProcess { pane: expected },
            "{pid}"
        );
    }
    core.stop().await;
}

#[tokio::test]
async fn the_load_of_this_machine_is_told_for_each_of_its_panes_and_none_without_panes() {
    let (core, _events) = start();
    // No pane: no host to ask.
    assert_eq!(
        timeout(PATIENCE, core.request(Request::PaneLoads {}))
            .await
            .expect("an answer in time"),
        Response::PaneLoads { loads: Vec::new() }
    );

    let first = open(&core, "sleep 30").await;
    let second = open(&core, "sleep 30").await;
    let answer = timeout(PATIENCE, core.request(Request::PaneLoads {}))
        .await
        .expect("an answer in time");

    let Response::PaneLoads { loads } = answer else {
        panic!("no answer about the load: {answer:?}");
    };
    // In the order of the panes; both on this machine, which was asked
    // once, so both have the same answer.
    let panes: Vec<PaneId> = loads.iter().map(|load| load.pane).collect();
    assert_eq!(panes, [first, second]);
    assert_eq!(loads[0].load, loads[1].load);
    let cpu = loads[0].load.cpu.expect("the load on the processors");
    assert!(cpu.cpus >= 1);
    assert!(loads[0]
        .load
        .memory_percent
        .is_some_and(|share| share <= 100));
}
