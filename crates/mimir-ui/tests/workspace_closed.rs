//! What the window keeps from clients beside the core (`docs/SPEC.md`,
//! "Isolation: was über ein Terminal hinaus gilt", findings I1, I6, I7 and
//! I8 of the audit of the isolation): its own copy of a terminal is closed
//! where the core says so, the title of a closed time is not told, and an
//! isolated pane reaches the gate with its number alone.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_proto::{ClosedWhy, IsolatedHow, RecordIncomplete};

/// The title a program set while its pane was isolated, as the gate is
/// told it.
fn title_for_the_gate(setup: &mut Setup, pane: u64) -> String {
    let told = panes_for_the_gate(setup);
    let info = told.iter().find(|info| info.pane == pane);
    info.expect("the pane is handed to the gate").title.clone()
}

/// The first row of pane 1 a client may read, by the window's own copy of
/// its terminal.
fn open_from(setup: &mut Setup) -> Option<u64> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let view = workspace.pane_view(PaneId(1)).expect("pane 1").read(cx);
        view.terminal().open_to_clients()
    })
}

/// Finding I6: the window blanked agent, tmux and folder of an isolated
/// pane and handed on its title, host and name. Fails if `pane_infos`
/// builds the entry of an isolated pane from the pane again.
#[gpui::test]
fn an_isolated_pane_reaches_the_gate_with_its_number_alone(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("ssh root@db".into()),
    });
    name_active_pane(&mut setup, "build");
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);

    let told = panes_for_the_gate(&mut setup);

    // Still two, so that the gate can count the one it leaves out.
    assert_eq!(told.len(), 2);
    let kept = told.iter().find(|info| info.pane == 2).expect("counted");
    assert_eq!(kept.title, "");
    assert_eq!(kept.host, "");
    assert_eq!(kept.name, None);
    assert!(!kept.active && !kept.minimized && !kept.zoomed && !kept.tmux);
    let all = serde_json::to_string(&told).unwrap();
    assert!(!all.contains("root@db"), "{all}");
}

/// Finding I7: the title set while a pane was isolated was told the moment
/// the isolation ended. Fails if `set_isolated` does not hold the title
/// when it lifts, if a title that arrives before the core has said every
/// place it closes is told (`title_was_set` without the count), or if a
/// title set afterwards stays held.
#[gpui::test]
fn a_title_of_the_isolated_time_is_not_told_until_the_program_sets_a_new_one(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let untitled = title_for_the_gate(&mut setup, 1);
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("ssh root@db".into()),
    });

    setup.cx.dispatch_action(ToggleIsolation);
    confirm_lift(&mut setup);
    assert_eq!(isolated(&mut setup), [0u64; 0]);

    // What a pane without a title is called, as for pane 1.
    assert_eq!(title_for_the_gate(&mut setup, 2), untitled);
    // The core closes at the lifting. Output that was on its way sets the
    // title once more: still one of the isolated time.
    setup.event(Event::PaneClosedToClients {
        pane: PaneId(2),
        why: ClosedWhy::Lifted,
    });
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("ssh root@db".into()),
    });
    assert_eq!(title_for_the_gate(&mut setup, 2), untitled);
    for _ in 0..mimir_core::CLOSED_TAIL {
        setup.event(Event::PaneClosedToClients {
            pane: PaneId(2),
            why: ClosedWhy::Tail,
        });
    }
    assert_eq!(title_for_the_gate(&mut setup, 2), untitled);

    // The program sets a title anew: that one is told.
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("make test".into()),
    });
    assert_eq!(title_for_the_gate(&mut setup, 2), "make test");
    // The user saw the title all along; nothing of this is their view.
}

/// Findings I1 and I8: the window's own copy of a terminal is closed where
/// the core says so, also for a pane that was never isolated in this
/// window (it entered a session that is closed); the title it has is held
/// back, and the user is told that the pane began closed. A mark in the
/// bytes of the output closes nothing (finding IK2-3 of the second
/// review). Fails if `Event::PaneClosedToClients` is passed over by the
/// window.
#[gpui::test]
fn the_windows_copy_of_a_terminal_is_closed_where_the_core_says(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let untitled = title_for_the_gate(&mut setup, 2);
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"of the closed time\r\nand its answer\r\n".to_vec(),
    });
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim secrets.txt".into()),
    });
    assert_eq!(open_from(&mut setup), Some(0));

    // What a host could send closes nothing; the core's word does.
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"\x1b]mimir;closed;here\x07".to_vec(),
    });
    assert_eq!(
        open_from(&mut setup),
        Some(0),
        "closed by bytes a host sends"
    );
    setup.event(Event::PaneClosedToClients {
        pane: PaneId(1),
        why: ClosedWhy::Entered,
    });

    // The two rows are closed; what comes on the third is open.
    assert_eq!(open_from(&mut setup), Some(2));
    assert_eq!(title_for_the_gate(&mut setup, 1), untitled);
    let said = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    let said = said.expect("the user is told that the pane began closed");
    assert!(said.contains('1'), "{said}");
    assert!(!setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.notice_is_failure()));
    assert_eq!(isolated(&mut setup), [0u64; 0], "closing isolates nothing");
}

/// How the isolation of a pane came, as the window says it.
fn began(setup: &mut Setup, pane: u64) -> IsolatedHow {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.isolation_began(PaneId(pane))
    })
}

/// What the window says went wrong.
fn failure_said(setup: &mut Setup) -> String {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        assert!(workspace.notice_is_failure());
        workspace.notice().map(str::to_owned).expect("a notice")
    })
}

/// Finding IK-4 of the review: how an isolation came is the window's to
/// say, and one that stands only until the window knows whose pane it is
/// is none the core writes down. Fails if `isolation_began` calls every
/// isolation the user's.
#[gpui::test]
fn the_window_says_how_an_isolation_came(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(began(&mut setup, 2), IsolatedHow::User);

    // The core says that the session of a pane was isolated before.
    setup.event(Event::PaneWasIsolated { pane: PaneId(3) });
    setup.event(Event::PaneOpened {
        pane: PaneId(3),
        columns: 80,
        rows: 24,
    });
    assert_eq!(began(&mut setup, 3), IsolatedHow::Carried);

    // What it showed before is closed, and nobody reads on in it. Fails if the
    // user is told that clients read what comes from here on.
    setup.event(Event::PaneClosedToClients {
        pane: PaneId(3),
        why: ClosedWhy::Entered,
    });
    let said = notice_of(&mut setup).expect("the user is told");
    let expected = mimir_ui::text("notice.pane_began_closed_isolated", "en");
    assert_eq!(said, expected.replace("%{pane}", "3"));
}

/// Entries that do not read, and a client that was turned away, are told
/// to the user (findings IK-1 and IK-6 of the review): nothing is closed
/// or refused in silence. Fails if the window passes these events over.
#[gpui::test]
fn the_user_is_told_of_entries_that_do_not_read_and_of_a_client_turned_away(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let mut said = Vec::new();
    for event in [
        Event::IsolatedEntriesUnread { files: 2 },
        Event::IsolatedEntriesUnread { files: 0 },
        Event::ClientTurnedAway { placed: true },
        Event::ClientTurnedAway { placed: false },
    ] {
        setup.event(event);
        said.push(failure_said(&mut setup));
    }
    assert!(said[0].contains('2'), "{}", said[0]);
    said.sort();
    said.dedup();
    assert_eq!(said.len(), 4, "four things, four sentences: {said:?}");
}

/// A line of output of pane 2, as the core hands it on.
fn piece_for_two(setup: &mut Setup, text: &str) {
    setup.event(Event::Output {
        pane: PaneId(2),
        bytes: format!("{text}\r\n").into_bytes(),
    });
}

/// The first row of pane 2 a client may read, by the window's own copy.
fn open_from_two(setup: &mut Setup) -> Option<u64> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let view = workspace.pane_view(PaneId(2)).expect("pane 2").read(cx);
        view.terminal().open_to_clients()
    })
}

/// Findings I8 and IK-11: between the user's lifting and the core's word
/// for where it closed, and for the pieces the core closes behind it,
/// output that reaches the window is closed in the turn it is fed, so
/// that no client reads it out of the window's copy while the gate
/// already says "open". Fails if the window waits for the core's word to
/// close a piece (`closes_fed_piece` taken out of the feeding of output).
#[gpui::test]
fn output_of_the_isolated_time_is_closed_in_the_turn_the_window_feeds_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    piece_for_two(&mut setup, "shown while isolated");
    setup.cx.dispatch_action(ToggleIsolation);
    confirm_lift(&mut setup);
    assert_eq!(open_from_two(&mut setup), Some(1));

    // Still on its way when the user lifted: no word of the core yet.
    piece_for_two(&mut setup, "waiting in the queue");
    assert_eq!(open_from_two(&mut setup), Some(2));
    setup.event(Event::PaneClosedToClients {
        pane: PaneId(2),
        why: ClosedWhy::Lifted,
    });
    // The two pieces the core closes behind it, before their own words.
    piece_for_two(&mut setup, "in the pipe, one");
    assert_eq!(open_from_two(&mut setup), Some(3));
    piece_for_two(&mut setup, "in the pipe, two");
    assert_eq!(open_from_two(&mut setup), Some(4));
    // And what comes after that is new.
    piece_for_two(&mut setup, "written after the lifting");
    assert_eq!(open_from_two(&mut setup), Some(4));
}

/// Finding M2 of the review of 27 December 2026, for the window's copy: a
/// piece of the isolated time opens an update that ends in a later one. Fails
/// if the window closes behind the piece without ending the update, as the
/// core does at the same place.
#[gpui::test]
fn an_update_a_closed_piece_opens_never_lands_open_in_the_windows_copy(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    confirm_lift(&mut setup);
    setup.event(Event::PaneClosedToClients {
        pane: PaneId(2),
        why: ClosedWhy::Lifted,
    });
    piece_for_two(&mut setup, "in the pipe");
    piece_for_two(&mut setup, "\x1b[?2026hof the isolated time");
    let open_from = open_from_two(&mut setup).expect("rows");
    setup.event(Event::Output {
        pane: PaneId(2),
        bytes: b"\x1b[?2026l".to_vec(),
    });
    // Both rows are closed, and nothing is on the first open one.
    assert_eq!(open_from, 2);
    assert_eq!(open_from_two(&mut setup), Some(2));
    let text = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let view = workspace.pane_view(PaneId(2)).expect("pane 2").read(cx);
        view.terminal().row_text(2)
    });
    assert_eq!(text.trim(), "");
}

/// The user hears of a record that does not reach back to every session: as a
/// failure where entries were missing, as a word of its own else, and never
/// for each pane. Fails if the window passes the event over, or says
/// something for `ClosedWhy::BeforeTheRecord`.
#[gpui::test]
fn the_user_is_told_that_the_record_is_not_complete(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let notice = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
    };
    let before = notice(&mut setup);
    setup.event(Event::PaneClosedToClients {
        pane: PaneId(1),
        why: ClosedWhy::BeforeTheRecord,
    });
    assert_eq!(notice(&mut setup), before);
    for (why, key) in [
        (
            RecordIncomplete::BeforeTheRecord,
            "notice.isolated_record_before",
        ),
        (
            RecordIncomplete::Unsealed,
            "notice.isolated_record_unsealed",
        ),
        (
            RecordIncomplete::LostEarlier,
            "notice.isolated_record_lost_earlier",
        ),
    ] {
        setup.event(Event::IsolatedRecordIncomplete { why });
        let said = notice(&mut setup).expect("a word");
        assert_eq!(said, mimir_ui::text(key, "en"));
    }
    for (why, key) in [
        (RecordIncomplete::Changed, "notice.isolated_record_anew"),
        (
            RecordIncomplete::EndedWithoutAWord,
            "notice.isolated_record_unfinished",
        ),
        (
            RecordIncomplete::NotAllWritten,
            "notice.isolated_record_unwritten",
        ),
    ] {
        setup.event(Event::IsolatedRecordIncomplete { why });
        let failure = failure_said(&mut setup);
        assert_eq!(failure, mimir_ui::text(key, "en"));
    }
}
