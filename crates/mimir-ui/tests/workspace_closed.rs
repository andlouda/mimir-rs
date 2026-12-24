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
    assert_eq!(isolated(&mut setup), [0u64; 0]);

    // What a pane without a title is called, as for pane 1.
    assert_eq!(title_for_the_gate(&mut setup, 2), untitled);
    // The core closes at the lifting. Output that was on its way sets the
    // title once more: still one of the isolated time.
    setup.event(Event::PaneClosedToClients { pane: PaneId(2) });
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("ssh root@db".into()),
    });
    assert_eq!(title_for_the_gate(&mut setup, 2), untitled);
    for _ in 0..mimir_core::CLOSED_TAIL {
        setup.event(Event::PaneClosedToClients { pane: PaneId(2) });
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

/// Findings I1 and I8: the window's own copy of a terminal is closed at
/// the place of the stream the core names, also for a pane that was never
/// isolated in this window (it entered a session that is closed), and the
/// title it has is held back with it. Fails if `Event::PaneClosedToClients`
/// is passed over by the window.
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

    setup.event(Event::PaneClosedToClients { pane: PaneId(1) });

    // The two rows are closed; what comes on the third is open.
    assert_eq!(open_from(&mut setup), Some(2));
    assert_eq!(title_for_the_gate(&mut setup, 1), untitled);
    assert_eq!(isolated(&mut setup), [0u64; 0], "closing isolates nothing");
}
