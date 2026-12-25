//! A pane opens, is resized, ends and is forgotten.

use super::*;

#[tokio::test]
async fn a_pane_reports_that_it_opened_then_its_output_then_its_exit() {
    let (core, mut events) = start();

    let pane = open(&core, "printf hello").await;

    assert_eq!(
        next(&mut events).await,
        Event::PaneOpened {
            pane,
            columns: 80,
            rows: 24
        }
    );
    let (output, exit) = output_until_exit(&mut events, pane).await;
    assert_eq!(output, "hello");
    assert_eq!(exit, Exit::Code(0));
}

#[tokio::test]
async fn panes_get_different_ids() {
    let (core, _events) = start();

    let first = open(&core, "sleep 60").await;
    let second = open(&core, "sleep 60").await;

    assert_ne!(first, second);
}

#[tokio::test]
async fn the_content_of_a_pane_can_be_read() {
    let (core, mut events) = start();
    let pane = open(&core, "seq 1 30; printf 'last line'; read x").await;
    output_until(&mut events, pane, "last line").await;

    let screen = read(&core, pane, ReadScope::Screen).await;
    let all = read(&core, pane, ReadScope::All).await;

    let expected_screen: Vec<String> = (8..=30).map(|n| n.to_string()).collect();
    assert_eq!(screen, format!("{}\nlast line", expected_screen.join("\n")));
    let expected_all: Vec<String> = (1..=30).map(|n| n.to_string()).collect();
    assert_eq!(all, format!("{}\nlast line", expected_all.join("\n")));
}

#[tokio::test]
async fn a_resize_reaches_the_program_the_grid_and_the_clients() {
    let (core, mut events) = start();
    let script = "stty -echo; printf ready; read line; stty size; read line";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    let response = core
        .request(Request::Resize {
            pane,
            columns: 100,
            rows: 30,
            cell_width: 9,
            cell_height: 18,
        })
        .await;
    assert_eq!(response, Response::Done);

    let mut resized = false;
    while !resized {
        resized = next(&mut events).await
            == Event::Resized {
                pane,
                columns: 100,
                rows: 30,
            };
    }
    core.request(Request::Input {
        pane,
        bytes: b"\n".to_vec(),
    })
    .await;
    output_until(&mut events, pane, "30 100").await;
    match core
        .request(Request::ReadPane {
            pane,
            scope: ReadScope::Screen,
            lines: None,
            since: None,
        })
        .await
    {
        Response::PaneContent { columns, rows, .. } => assert_eq!((columns, rows), (100, 30)),
        other => panic!("no content: {other:?}"),
    }
}

#[tokio::test]
async fn closing_a_pane_ends_its_program_and_forgets_the_pane() {
    let (core, mut events) = start();
    let pane = open(&core, "echo pid:$$.; exec sleep 600").await;
    let output = output_until(&mut events, pane, ".").await;
    let pid = output
        .trim()
        .trim_start_matches("pid:")
        .trim_end_matches('.')
        .to_owned();

    let response = core.request(Request::ClosePane { pane }).await;

    assert_eq!(response, Response::Done);
    loop {
        match next(&mut events).await {
            Event::PaneExited { pane: from, exit } if from == pane => {
                assert_eq!(exit, Exit::Signal(1))
            }
            Event::PaneClosed { pane: from } if from == pane => break,
            _ => {}
        }
    }
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    let again = core
        .request(Request::ReadPane {
            pane,
            scope: ReadScope::Screen,
            lines: None,
            since: None,
        })
        .await;
    assert!(is_error(&again, ErrorCode::UnknownPane), "{again:?}");
}

#[tokio::test]
async fn an_unknown_pane_is_an_error() {
    let (core, _events) = start();
    let pane = PaneId(4711);

    for request in [
        Request::ClosePane { pane },
        Request::Input {
            pane,
            bytes: vec![b'x'],
        },
        Request::Paste {
            pane,
            text: "x".into(),
            confirmed: false,
        },
        Request::Resize {
            pane,
            columns: 80,
            rows: 24,
            cell_width: 0,
            cell_height: 0,
        },
        Request::ReadPane {
            pane,
            scope: ReadScope::All,
            lines: None,
            since: None,
        },
    ] {
        let response = core.request(request.clone()).await;
        assert!(
            is_error(&response, ErrorCode::UnknownPane),
            "{request:?} got {response:?}"
        );
    }
}

#[tokio::test]
async fn input_for_an_ended_program_is_an_error() {
    let (core, mut events) = start();
    let pane = open(&core, "true").await;
    output_until_exit(&mut events, pane).await;

    let response = core
        .request(Request::Input {
            pane,
            bytes: vec![b'x'],
        })
        .await;

    assert!(is_error(&response, ErrorCode::Exited), "{response:?}");
}

/// Fails if a pane is told of before its program has started (`open_pane`
/// in `src/core.rs` starting the pane, which says `PaneOpened`, above the
/// spawn that can fail): the first event is then one of the pane that
/// never was.
///
/// That no event comes for it is not waited out with a clock (finding
/// TQ-4). A second pane is opened behind the failed one and read to its
/// end: the events of a core come in the order they were sent, so
/// everything the failed pane could have said by then stands before the
/// end of the second, and none of it may name another pane.
#[tokio::test]
async fn a_program_that_cannot_start_is_an_error_and_leaves_no_pane() {
    let (core, mut events) = start();

    let response = core
        .request(Request::OpenPane {
            command: Some(vec!["/nonexistent/mimir-test-program".into()]),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;

    assert!(is_error(&response, ErrorCode::Spawn), "{response:?}");
    let second = open(&core, "echo behind-$((40 + 2))").await;
    let mut printed = Vec::new();
    loop {
        match next(&mut events).await {
            Event::PaneOpened { pane, .. } => {
                assert_eq!(pane, second, "a pane that never was is opened");
            }
            Event::Output { pane, bytes } => {
                assert_eq!(pane, second, "a pane that never was prints");
                printed.extend_from_slice(&bytes);
            }
            Event::PaneClosed { pane } => {
                assert_eq!(pane, second, "a pane that never was is closed");
            }
            Event::PaneExited { pane, .. } => {
                assert_eq!(pane, second, "a pane that never was ends");
                break;
            }
            // Every other event as well (finding TH-9 of the review): one
            // that names a pane names the second, whatever kind it is,
            // also a kind that does not exist yet. Told by the field
            // `pane` of its wire form.
            other => {
                let wire = serde_json::to_value(&other).expect("an event has a wire form");
                if let Some(pane) = wire.get("pane").filter(|pane| !pane.is_null()) {
                    assert_eq!(
                        pane.as_u64(),
                        Some(second.0),
                        "an event for a pane that never was: {other:?}"
                    );
                }
            }
        }
    }
    assert!(
        String::from_utf8_lossy(&printed).contains("behind-42"),
        "the second pane was read to its end"
    );
    assert_eq!(
        core.request(Request::ListPanes {}).await,
        Response::Panes {
            panes: vec![second]
        }
    );
}

#[tokio::test]
async fn sizes_out_of_range_are_refused() {
    let (core, _events) = start();
    let pane = open(&core, "sleep 60").await;

    for (columns, rows) in [(0, 24), (80, 0), (60000, 24), (80, 60000)] {
        let open = core
            .request(Request::OpenPane {
                command: None,
                directory: None,
                session: None,
                columns,
                rows,
            })
            .await;
        assert!(
            is_error(&open, ErrorCode::Invalid),
            "{columns}x{rows}: {open:?}"
        );
        let resize = core
            .request(Request::Resize {
                pane,
                columns,
                rows,
                cell_width: 0,
                cell_height: 0,
            })
            .await;
        assert!(
            is_error(&resize, ErrorCode::Invalid),
            "{columns}x{rows}: {resize:?}"
        );
    }
}

#[tokio::test]
async fn an_empty_command_is_refused() {
    let (core, _events) = start();

    let response = core
        .request(Request::OpenPane {
            command: Some(Vec::new()),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;

    assert!(is_error(&response, ErrorCode::Invalid), "{response:?}");
}

#[tokio::test]
async fn without_a_command_the_shell_starts_in_the_given_directory() {
    let (core, mut events) = start();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().canonicalize().unwrap();
    let response = core
        .request(Request::OpenPane {
            command: None,
            directory: Some(path.to_str().unwrap().to_owned()),
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;
    let Response::PaneOpened { pane } = response else {
        panic!("the pane did not open: {response:?}");
    };

    core.request(Request::Input {
        pane,
        bytes: b"printf '%s|%s.\\n' \"$(pwd -P)\" \"$TERM\"; exit\n".to_vec(),
    })
    .await;

    let (output, _) = output_until_exit(&mut events, pane).await;
    assert!(
        output.contains(&format!("{}|xterm-256color.", path.display())),
        "output: {output:?}"
    );
}

#[tokio::test]
async fn the_environment_of_the_panes_can_differ_from_the_one_of_the_core() {
    // The interface sets variables for itself that programs in the panes
    // must not inherit, such as the choice of the graphics driver.
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        environment: vec![
            ("MIMIR_TEST_SET".into(), Some("yes".into())),
            // Cargo sets this one for every test program.
            ("CARGO_MANIFEST_DIR".into(), None),
        ],
        ..CoreOptions::default()
    });
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    let script = r#"printf '%s|%s|%s.' "$MIMIR_TEST_SET" "${CARGO_MANIFEST_DIR-unset}" "$TERM""#;
    let pane = open(&core, script).await;

    let (output, _) = output_until_exit(&mut events, pane).await;

    assert_eq!(output, "yes|unset|xterm-256color.");
}

#[tokio::test]
async fn a_synchronized_update_that_never_ends_is_shown_after_its_deadline() {
    let (core, mut events) = start();
    let pane = open(&core, r"printf '\033[?2026hstuck'; sleep 60").await;
    output_until(&mut events, pane, "stuck").await;

    tokio::time::sleep(Duration::from_millis(400)).await;

    assert_eq!(read(&core, pane, ReadScope::Screen).await, "stuck");
}

#[tokio::test]
async fn a_pane_stays_usable_while_nobody_takes_its_events() {
    let (core, _events) = start();
    // Far more output than the event queue holds; nobody reads `_events`.
    let pane = open(&core, "seq 1 2000000").await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let read = timeout(
        Duration::from_secs(5),
        core.request(Request::ReadPane {
            pane,
            scope: ReadScope::Screen,
            lines: None,
            since: None,
        }),
    )
    .await
    .expect("the pane still answers");
    assert!(matches!(read, Response::PaneContent { .. }), "{read:?}");

    let closed = timeout(
        Duration::from_secs(10),
        core.request(Request::ClosePane { pane }),
    )
    .await
    .expect("the pane can still be closed");
    assert_eq!(closed, Response::Done);
}

#[tokio::test]
async fn stopping_the_core_ends_all_programs() {
    let (core, mut events) = start();
    let mut pids = Vec::new();
    for _ in 0..3 {
        let pane = open(&core, "echo pid:$$.; exec sleep 600").await;
        let output = output_until(&mut events, pane, ".").await;
        pids.push(
            output
                .trim()
                .trim_start_matches("pid:")
                .trim_end_matches('.')
                .to_owned(),
        );
    }
    // Events must keep flowing while the core stops.
    let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });

    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    for pid in pids {
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    }
    timeout(PATIENCE, drain)
        .await
        .expect("the events end")
        .unwrap();
}
