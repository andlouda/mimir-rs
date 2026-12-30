//! The workspace: panes in splits: opening, closing, moving, the keyboard, the mouse and the clipboard.
//! The core here is a stand-in that records requests and answers at once;
//! events are handed to the workspace the way the real core's events are.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

#[gpui::test]
fn an_announced_pane_is_shown_and_gets_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open_without_pane(cx);
    setup.core.take();

    setup.announce(1);

    assert_eq!(setup.shape(), "1");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("l s enter");
    assert_eq!(
        setup.core.take(),
        [
            Request::Input {
                pane: PaneId(1),
                bytes: b"l".to_vec()
            },
            Request::Input {
                pane: PaneId(1),
                bytes: b"s".to_vec()
            },
            Request::Input {
                pane: PaneId(1),
                bytes: b"\r".to_vec()
            },
        ]
    );
}

/// Finding S7: a core that failed left a window with dead panes and no
/// word, or closed it with its last pane.
#[gpui::test]
fn a_window_whose_core_has_failed_says_so_and_keeps_its_panes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let emptied = Rc::new(Cell::new(false));
    let seen = emptied.clone();
    let workspace = setup.workspace.clone();
    setup.cx.update(|_, cx| {
        cx.subscribe(&workspace, move |_, event: &WorkspaceEvent, _| {
            if matches!(event, WorkspaceEvent::Empty) {
                seen.set(true);
            }
        })
        .detach();
    });

    setup.event(Event::CoreFailed {});
    for pane in [1, 2] {
        setup.event(Event::PaneExited {
            pane: PaneId(pane),
            exit: Exit::Unknown,
        });
        setup.event(Event::PaneClosed { pane: PaneId(pane) });
    }

    assert_eq!(setup.shape(), "[1 2]", "what the panes showed stays");
    assert!(!emptied.get(), "the program does not quit with the word");
    let said = |setup: &mut Setup| {
        setup.workspace.update(setup.cx, |workspace, cx| {
            // No later word takes it away; only the user closes it
            // (`workspace_said.rs`).
            workspace.show_notice("something else".to_owned(), cx);
            assert!(workspace.notice_is_failure());
            workspace.notice().map(str::to_owned)
        })
    };
    let words = said(&mut setup).expect("the window says it");
    assert_ne!(words, "something else");
    assert!(setup.cx.debug_bounds("notice").is_some());
}

/// Finding S2: input the core refuses was dropped without a word.
#[gpui::test]
fn a_pane_that_takes_no_input_says_so_until_it_takes_some_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let says = |setup: &mut Setup, pane: u64| {
        setup.cx.run_until_parked();
        let selector: &'static str = match pane {
            1 => "pane-input-held-1",
            _ => "pane-input-held-2",
        };
        setup.cx.debug_bounds(selector).is_some()
    };
    setup.cx.simulate_keystrokes("a");
    assert!(!says(&mut setup, 2));

    setup.core.input_refused.set(true);
    setup.cx.simulate_keystrokes("b");
    assert!(says(&mut setup, 2), "in the pane that was typed into");
    assert!(!says(&mut setup, 1), "and in no other");

    setup.core.input_refused.set(false);
    setup.cx.simulate_keystrokes("c");
    assert!(!says(&mut setup, 2));
}

#[gpui::test]
fn the_pane_tells_the_core_how_many_cells_fit(cx: &mut TestAppContext) {
    let mut setup = open_without_pane(cx);
    setup.announce(1);

    let resize = setup
        .core
        .requests
        .borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            Request::Resize {
                pane,
                columns,
                rows,
                cell_width,
                cell_height,
            } => Some((*pane, *columns, *rows, *cell_width, *cell_height)),
            _ => None,
        })
        .expect("a resize request");

    let (pane, columns, rows, cell_width, cell_height) = resize;
    assert_eq!(pane, PaneId(1));
    assert!(columns > 100 && rows > 30, "{columns} by {rows}");
    assert!(cell_width > 0 && cell_height > 0);
}

#[gpui::test]
fn output_and_resizes_from_the_core_reach_the_pane(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"hello".to_vec(),
    });
    assert_eq!(setup.row(1, 0), "hello");

    setup.event(Event::Resized {
        pane: PaneId(1),
        columns: 100,
        rows: 30,
    });
    let size = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let terminal = workspace.pane_view(PaneId(1)).unwrap().read(cx).terminal();
        (terminal.columns(), terminal.screen_lines())
    });
    assert_eq!(size, (100, 30));
}

#[gpui::test]
fn the_header_says_while_the_program_has_the_mouse_and_clicks_reach_the_core(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    assert!(setup.cx.debug_bounds("pane-mouse-1").is_none());

    // The program asks for clicks in the SGR encoding, as tmux does.
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"\x1b[?1000h\x1b[?1006h".to_vec(),
    });
    let mark = setup
        .cx
        .debug_bounds("pane-mouse-1")
        .expect("the header says that the program has the mouse");
    // It is in the header, above the grid.
    let geometry = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let view = workspace.pane_view(PaneId(1)).expect("the pane exists");
        view.read(cx).geometry().expect("the pane was painted")
    });
    assert!(mark.bottom() <= geometry.bounds.top());

    // A click in the pane is the program's.
    setup
        .cx
        .simulate_click(geometry.cell_center(0, 0), Modifiers::none());
    setup.cx.run_until_parked();
    let input: Vec<u8> = setup
        .core
        .take()
        .into_iter()
        .flat_map(|request| match request {
            Request::Input {
                pane: PaneId(1),
                bytes,
            } => bytes,
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(input, b"\x1b[<0;1;1M\x1b[<0;1;1m");

    // Once it gives the mouse back the mark goes.
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"\x1b[?1000l".to_vec(),
    });
    assert!(setup.cx.debug_bounds("pane-mouse-1").is_none());
}

#[gpui::test]
fn events_for_a_pane_that_is_not_there_are_ignored(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    for event in [
        Event::Output {
            pane: PaneId(9),
            bytes: b"x".to_vec(),
        },
        Event::Resized {
            pane: PaneId(9),
            columns: 10,
            rows: 10,
        },
        Event::Title {
            pane: PaneId(9),
            title: Some("x".into()),
        },
        Event::Bell { pane: PaneId(9) },
        Event::PaneClosed { pane: PaneId(9) },
    ] {
        setup.event(event);
    }

    assert_eq!(setup.shape(), "1");
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn splitting_puts_a_new_pane_beside_or_below_the_active_one(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.cx.dispatch_action(SplitRight);
    assert!(matches!(setup.core.take()[..], [Request::OpenPane { .. }]));
    setup.announce(2);
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.active(), Some(PaneId(2)), "the new pane is active");

    setup.cx.dispatch_action(SplitDown);
    setup.announce(3);
    assert_eq!(setup.shape(), "[1 {2 3}]");

    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take().last(),
        Some(&Request::Input {
            pane: PaneId(3),
            bytes: b"x".to_vec()
        })
    );
}

#[gpui::test]
fn the_split_keys_work_from_inside_a_pane(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-d");
    setup.announce(2);
    setup.cx.simulate_keystrokes("ctrl-shift-e");
    setup.announce(3);

    assert_eq!(setup.shape(), "[1 {2 3}]");
    let typed = setup
        .core
        .take()
        .iter()
        .any(|request| matches!(request, Request::Input { .. }));
    assert!(
        !typed,
        "the keys of the workspace are not input for the program"
    );
}

#[gpui::test]
fn a_pane_announced_before_its_request_is_answered_still_lands_in_its_place(
    cx: &mut TestAppContext,
) {
    // The announcement and the response travel on different paths; either
    // may come first. Here pane 2 is announced with no request made: it
    // goes to the default place, right of the active pane.
    let mut setup = open(cx);

    setup.announce(2);

    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn a_pane_whose_program_ended_is_closed(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.core.take();

    setup.event(Event::PaneExited {
        pane: PaneId(2),
        exit: Exit::Code(0),
    });
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(2) }]);
    assert_eq!(setup.shape(), "[1 2]", "it stays until the core confirms");

    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(setup.shape(), "1");
    // The neighbour is the active pane; the keyboard it does not get for
    // a pane that ended by itself (finding GF-H1 of the review of 24
    // December 2026; until then it did: `workspace_users_place.rs`). The
    // user's own key gives it the keyboard.
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take(), []);
    setup.cx.simulate_keystrokes("alt-1 x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn the_workspace_says_when_its_last_pane_is_gone(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let empty = Rc::new(Cell::new(0));
    setup.cx.update(|_, cx| {
        let empty = empty.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            assert_eq!(*event, WorkspaceEvent::Empty);
            empty.set(empty.get() + 1);
        })
        .detach();
    });

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(setup.shape(), "");
    assert_eq!(empty.get(), 1);
}

#[gpui::test]
fn pasting_goes_to_the_core_which_applies_the_rules(cx: &mut TestAppContext) {
    let setup = open(cx);
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));

    setup.cx.simulate_keystrokes("ctrl-shift-v");

    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: "one\ntwo".into(),
            confirmed: false,
        }]
    );
}

#[gpui::test]
fn a_paste_the_core_holds_back_is_sent_again_after_the_users_yes(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.core.paste_needs_confirmation.set(true);
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));
    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.core.take();
    let question = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            let view = workspace.pane_view(PaneId(1)).unwrap().read(cx);
            view.held_back_paste().map(str::to_owned)
        })
    };
    assert_eq!(question(&mut setup).as_deref(), Some("one\ntwo"));

    setup.cx.simulate_keystrokes("enter");

    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: "one\ntwo".into(),
            confirmed: true,
        }]
    );
    assert_eq!(question(&mut setup), None);
}

#[gpui::test]
fn a_pane_that_cannot_open_is_reported(cx: &mut TestAppContext) {
    let setup = open(cx);
    setup.core.opening_fails.set(true);
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .notice()
            .map(str::to_owned)),
        None
    );

    setup.cx.dispatch_action(SplitRight);
    setup.cx.run_until_parked();

    let notice = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("a notice");
    assert!(notice.contains("no such program"), "{notice}");
    assert!(setup.cx.debug_bounds("notice").is_some(), "and it is shown");
}

#[gpui::test]
fn a_notice_stays_until_it_is_clicked_away(cx: &mut TestAppContext) {
    let setup = open(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.show_notice("something went wrong".into(), cx)
    });
    let notice = setup
        .cx
        .debug_bounds("notice")
        .expect("the notice is shown");

    setup.cx.simulate_keystrokes("x");
    assert!(
        setup.cx.debug_bounds("notice").is_some(),
        "typing leaves it"
    );

    setup
        .cx
        .simulate_click(notice.center(), gpui::Modifiers::none());

    assert!(setup.cx.debug_bounds("notice").is_none());
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .notice()
            .map(str::to_owned)),
        None
    );
}

#[gpui::test]
fn the_focus_keys_move_the_keyboard_to_the_pane_on_that_side(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    assert_eq!(setup.shape(), "[1 {2 3}]");
    assert_eq!(setup.active(), Some(PaneId(3)));

    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [input(1, b"x")],
        "typing goes to that pane, and the focus key was not typed"
    );

    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert_eq!(setup.active(), Some(PaneId(2)), "the upper of the two");
    setup.cx.simulate_keystrokes("ctrl-shift-down");
    assert_eq!(setup.active(), Some(PaneId(3)));
    setup.cx.simulate_keystrokes("ctrl-shift-up");
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.simulate_keystrokes("y");
    assert_eq!(setup.core.take(), [input(2, b"y")]);
}

#[gpui::test]
fn a_focus_key_without_a_pane_on_that_side_does_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-right");
    setup.cx.simulate_keystrokes("ctrl-shift-up");
    setup.cx.simulate_keystrokes("ctrl-shift-down");

    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(setup.core.take(), [], "nor is the key typed");
}

#[gpui::test]
fn the_workspace_knows_where_its_panes_and_headers_are(cx: &mut TestAppContext) {
    // What the pointer does goes by these places, so they have to be the
    // places the panes are painted at.
    let mut setup = open_one_beside_two(cx);

    for pane in [1, 2, 3] {
        let bounds = setup.pane_bounds(pane);
        let header = setup.header_bounds(pane);
        let grid = setup.grid(pane);

        // The header lies across the top of the pane.
        let top = Bounds::from_corners(bounds.origin, point(bounds.right(), header.bottom()));
        assert!(same(header, top), "pane {pane}: {header:?} in {bounds:?}");
        assert!(header.size.height > px(10.), "pane {pane}: {header:?}");
        // The grid is all of the pane below the header.
        let rest = Bounds::from_corners(header.bottom_left(), bounds.bottom_right());
        assert!(same(grid, rest), "pane {pane}: {grid:?} is not {rest:?}");
    }
}

#[gpui::test]
fn dragging_a_divider_gives_one_pane_room_from_the_other(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let left = setup.pane_bounds(1);
    let right = setup.pane_bounds(2);
    let shared = f32::from(left.size.width + right.size.width);
    // Two pixels inside pane 1: the divider is easier to take hold of than
    // its one pixel would be.
    let grip = point(left.right() - px(2.), left.center().y);

    setup.press(grip);
    setup.drag_to(point(grip.x + px(100.), grip.y));

    let shares = setup.shares();
    assert!(
        (shares[0][0] - (0.5 + 100. / shared)).abs() < 1e-3,
        "{shares:?}"
    );
    assert!((shares[0][0] + shares[0][1] - 1.).abs() < 1e-4);
    assert!(near(setup.pane_bounds(1).right(), left.right() + px(100.)));

    // Far outside the window the drag goes on, and pane 1 keeps a minimum.
    setup.drag_to(point(px(-500.), px(-500.)));
    let shares = setup.shares();
    assert!((shares[0][0] - 0.05).abs() < 1e-4, "{shares:?}");
    assert!(!setup.has_selection(1), "the press was not for the pane");

    // The divider follows the pointer back to where it was.
    setup.drag_to(grip);
    let shares = setup.shares();
    assert!((shares[0][0] - 0.5).abs() < 1e-3, "{shares:?}");

    setup.release(grip);
    setup.drag_to(point(grip.x + px(200.), grip.y));
    assert_eq!(setup.shares(), shares, "released is released");
    assert_eq!(setup.core.take(), [], "the core is not asked");
}

#[gpui::test]
fn a_divider_follows_a_pointer_that_reports_faster_than_the_window_paints(cx: &mut TestAppContext) {
    // The same as for the edge of the sidebar: several reports of the
    // pointer between two frames must not add up to more than the way the
    // pointer went.
    let mut setup = open_two(cx);
    let left = setup.pane_bounds(1);
    let grip = point(left.right() - px(2.), left.center().y);
    let at = |x: f32| point(grip.x + px(x), grip.y);

    setup.press(grip);
    setup.drag_through_within_a_frame(&[at(30.), at(60.), at(100.)]);
    assert!(
        near(setup.pane_bounds(1).right(), left.right() + px(100.)),
        "{:?} after three steps to the right from {:?}",
        setup.pane_bounds(1).right(),
        left.right()
    );
    setup.drag_through_within_a_frame(&[at(50.), at(0.), at(-40.), at(-80.)]);
    assert!(
        near(setup.pane_bounds(1).right(), left.right() - px(80.)),
        "{:?} after four steps to the left",
        setup.pane_bounds(1).right()
    );
    setup.release(at(-80.));
}

#[gpui::test]
fn a_divider_between_stacked_panes_moves_up_and_down(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    let upper = setup.pane_bounds(2);
    let lower = setup.pane_bounds(3);
    let shared = f32::from(upper.size.height + lower.size.height);
    // Two pixels below pane 2, which is on the header of pane 3: the divider
    // comes before a header it crosses.
    let grip = point(upper.center().x, upper.bottom() + px(2.));
    let higher = point(grip.x + px(300.), grip.y - px(60.));

    setup.press(grip);
    setup.drag_to(higher);
    setup.release(higher);

    let shares = setup.shares();
    assert_eq!(shares[0], [0.5, 0.5], "the split around it is as it was");
    assert!(
        (shares[1][0] - (0.5 - 60. / shared)).abs() < 1e-3,
        "{shares:?}"
    );
    assert_eq!(setup.shape(), "[1 {2 3}]", "and no pane was moved");
    assert_eq!(setup.active(), Some(PaneId(3)), "the keyboard stayed");
}

#[gpui::test]
fn a_divider_drag_ends_when_the_release_was_missed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let left = setup.pane_bounds(1);
    let grip = point(left.right(), left.center().y);
    setup.press(grip);
    setup.drag_to(point(grip.x + px(100.), grip.y));
    let dragged = setup.shares();
    assert!(dragged[0][0] > 0.54, "{dragged:?}");

    // A move without a button: it was released outside the window.
    setup.move_to(point(grip.x + px(150.), grip.y));
    setup.drag_to(point(grip.x + px(300.), grip.y));

    assert_eq!(setup.shares(), dragged, "the divider stays where it was");
}

#[gpui::test]
fn escape_puts_a_dragged_divider_back(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let before = setup.shares();
    let left = setup.pane_bounds(1);
    let grip = point(left.right(), left.center().y);
    setup.press(grip);
    setup.drag_to(point(grip.x - px(200.), grip.y));
    assert!(setup.shares()[0][0] < 0.45);

    setup.cx.simulate_keystrokes("escape");

    let shares = setup.shares();
    assert!((shares[0][0] - before[0][0]).abs() < 1e-3, "{shares:?}");
    setup.drag_to(point(grip.x + px(200.), grip.y));
    assert_eq!(setup.shares(), shares, "the drag is over");
    assert_eq!(setup.core.take(), [], "Escape was not typed");
}

#[gpui::test]
fn a_pane_dropped_on_the_left_of_another_goes_there(cx: &mut TestAppContext) {
    assert_eq!(drop_pane_1_on_pane_3(cx, Edge::Left), "[2 1 3]");
}

#[gpui::test]
fn a_pane_dropped_on_the_right_of_another_goes_there(cx: &mut TestAppContext) {
    assert_eq!(drop_pane_1_on_pane_3(cx, Edge::Right), "[2 3 1]");
}

#[gpui::test]
fn a_pane_dropped_on_the_top_of_another_goes_above_it(cx: &mut TestAppContext) {
    assert_eq!(drop_pane_1_on_pane_3(cx, Edge::Top), "[2 {1 3}]");
}

#[gpui::test]
fn a_pane_dropped_on_the_bottom_of_another_goes_below_it(cx: &mut TestAppContext) {
    assert_eq!(drop_pane_1_on_pane_3(cx, Edge::Bottom), "[2 {3 1}]");
}

#[gpui::test]
fn the_side_a_dragged_pane_would_take_is_marked(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let target = setup.pane_bounds(2);
    let middle = target.center();
    let header = setup.header(1);
    let right = setup.zone(2, Edge::Right);
    let top = setup.zone(2, Edge::Top);
    let own = setup.zone(1, Edge::Left);

    setup.press(header);
    assert!(setup.drop_zones().is_empty(), "not before the pane moves");

    setup.drag_to(right);
    let zones = setup.drop_zones();
    assert_eq!(zones.len(), 1);
    let half = Bounds::from_corners(point(middle.x, target.top()), target.bottom_right());
    assert!(same(zones[0], half), "{:?} is not {half:?}", zones[0]);

    setup.drag_to(top);
    let zones = setup.drop_zones();
    assert_eq!(zones.len(), 1);
    let half = Bounds::from_corners(target.origin, point(target.right(), middle.y));
    assert!(same(zones[0], half), "{:?} is not {half:?}", zones[0]);

    // Over the dragged pane itself there is nowhere to go.
    setup.drag_to(own);
    assert!(setup.drop_zones().is_empty());

    setup.release(own);
    assert_eq!(setup.shape(), "[1 2]", "dropped on itself, a pane stays");
    assert!(setup.drop_zones().is_empty());
}

#[gpui::test]
fn a_click_on_a_header_only_gives_that_pane_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    assert_eq!(setup.active(), Some(PaneId(2)));
    let header = setup.header(1);
    // A hand is never quite still.
    let nearby = point(header.x + px(2.), header.y + px(1.));

    setup.press(header);
    setup.drag_to(nearby);
    assert!(setup.drop_zones().is_empty());
    setup.release(nearby);

    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take(), [input(1, b"x")]);
}

#[gpui::test]
fn a_pane_dropped_outside_all_panes_stays_where_it_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header(1);
    let outside = point(px(-40.), px(-40.));

    setup.press(header);
    setup.drag_to(outside);
    assert!(setup.drop_zones().is_empty());
    setup.release(outside);

    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_pane_is_not_dropped_when_the_release_was_missed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header(1);
    let zone = setup.zone(2, Edge::Right);
    setup.press(header);
    setup.drag_to(zone);
    assert_eq!(setup.drop_zones().len(), 1);

    // A move without a button: it was released outside the window.
    setup.move_to(zone);

    assert!(setup.drop_zones().is_empty());
    setup.release(zone);
    assert_eq!(setup.shape(), "[1 2]", "it was not dropped");
}

#[gpui::test]
fn escape_gives_up_dragging_a_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header(1);
    let zone = setup.zone(2, Edge::Right);
    setup.press(header);
    setup.drag_to(zone);
    assert_eq!(setup.drop_zones().len(), 1);

    setup.cx.simulate_keystrokes("escape");

    assert!(setup.drop_zones().is_empty());
    setup.drag_to(zone);
    setup.release(zone);
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.core.take(), [], "Escape was not typed");
}

#[gpui::test]
fn escape_without_a_drag_is_input_for_the_program(cx: &mut TestAppContext) {
    let setup = open(cx);

    setup.cx.simulate_keystrokes("escape");

    assert_eq!(setup.core.take(), [input(1, b"\x1b")]);
}

#[gpui::test]
fn closing_the_dragged_pane_ends_the_drag(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header(1);
    let zone = setup.zone(2, Edge::Right);
    setup.press(header);
    setup.drag_to(zone);
    assert_eq!(setup.drop_zones().len(), 1);

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(setup.shape(), "2");
    assert!(setup.drop_zones().is_empty());
    setup.drag_to(zone);
    setup.release(zone);
    assert_eq!(setup.shape(), "2");
    assert_eq!(setup.active(), Some(PaneId(2)));
}

#[gpui::test]
fn closing_a_pane_ends_the_drag_of_a_divider(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    let left = setup.pane_bounds(1);
    let grip = point(left.right(), left.center().y);
    setup.press(grip);
    setup.drag_to(point(grip.x + px(50.), grip.y));

    // Pane 1 now ends at a border to pane 3. It is not the border that was
    // taken hold of, so it must not go on where that one stopped.
    setup.event(Event::PaneClosed { pane: PaneId(2) });

    assert_eq!(setup.shape(), "[1 3]");
    let shares = setup.shares();
    setup.drag_to(point(grip.x + px(300.), grip.y));
    setup.release(point(grip.x + px(300.), grip.y));
    assert_eq!(setup.shares(), shares);
}

#[gpui::test]
fn closing_the_last_pane_but_one_ends_the_drag_of_the_last_divider(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let left = setup.pane_bounds(1);
    let grip = point(left.right(), left.center().y);
    setup.press(grip);
    setup.drag_to(point(grip.x + px(50.), grip.y));

    setup.event(Event::PaneClosed { pane: PaneId(2) });

    setup.drag_to(point(grip.x + px(300.), grip.y));
    setup.release(point(grip.x + px(300.), grip.y));
    assert_eq!(setup.shape(), "1");
}

#[gpui::test]
fn a_minimised_pane_leaves_the_arrangement_and_its_program_runs_on(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-m");

    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(minimised(&mut setup), [3]);
    // Nothing is said to the core: the program is not ended.
    assert_eq!(setup.core.take(), []);
    // The keyboard goes to a pane that is still shown.
    assert_eq!(setup.active(), Some(PaneId(2)));
    // The pane still takes what its program writes, and the sidebar still
    // lists it, as minimised.
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: b"while away".to_vec(),
    });
    assert_eq!(sidebar_of(&mut setup).0.len(), 3);
    assert_eq!(minimised_in_the_sidebar(&mut setup), [3]);
}

#[gpui::test]
fn a_minimised_pane_comes_back_to_where_it_was(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.simulate_keystrokes("ctrl-shift-up");
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.dispatch_action(MinimizePane);
    assert_eq!(setup.shape(), "[1 3]");

    setup.cx.simulate_keystrokes("ctrl-shift-o");

    assert_eq!(setup.shape(), "[1 {2 3}]");
    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
    assert_eq!(minimised_in_the_sidebar(&mut setup), [] as [u64; 0]);
    assert_eq!(setup.active(), Some(PaneId(2)));
    // It shows what its program wrote in the meantime: the view is the one
    // from before.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(2),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn a_pane_whose_neighbours_are_gone_comes_back_beside_the_active_one(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(MinimizePane);
    assert_eq!(setup.shape(), "[1 2]");
    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(setup.shape(), "1");

    setup.cx.dispatch_action(RestorePane);

    assert_eq!(setup.shape(), "[1 3]");
    assert_eq!(setup.active(), Some(PaneId(3)));
}

#[gpui::test]
fn the_pane_minimised_last_comes_back_first(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(MinimizePane); // 3
    setup.cx.dispatch_action(MinimizePane); // 2, the active one after that
    assert_eq!(minimised(&mut setup), [3, 2]);

    setup.cx.dispatch_action(RestorePane);
    assert_eq!(minimised(&mut setup), [3]);
    assert_eq!(setup.active(), Some(PaneId(2)));

    setup.cx.dispatch_action(RestorePane);
    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
    assert_eq!(setup.active(), Some(PaneId(3)));
    // With nothing minimised the key does nothing.
    setup.cx.dispatch_action(RestorePane);
    assert_eq!(setup.active(), Some(PaneId(3)));
}

#[gpui::test]
fn with_every_pane_minimised_the_window_stays_and_says_how_to_get_them_back(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    let empty = Rc::new(Cell::new(0));
    setup.cx.update(|_, cx| {
        let empty = empty.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            assert_eq!(*event, WorkspaceEvent::Empty);
            empty.set(empty.get() + 1);
        })
        .detach();
    });

    setup.cx.simulate_keystrokes("ctrl-shift-m");

    assert_eq!(setup.shape(), "");
    assert_eq!(empty.get(), 0, "a minimised pane is not a closed one");
    assert_eq!(setup.active(), None);
    assert!(
        setup.cx.debug_bounds("all-minimised").is_some(),
        "the empty room says where the panes are"
    );
    // Nothing typed now reaches a program.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take(), []);

    // The key still works without a pane that has the keyboard.
    setup.cx.simulate_keystrokes("ctrl-shift-o");
    assert_eq!(setup.shape(), "1");
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(setup.cx.debug_bounds("all-minimised").is_none());
}

#[gpui::test]
fn a_minimised_pane_that_ends_is_gone_for_good(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(MinimizePane);

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
    assert_eq!(sidebar_of(&mut setup).0.len(), 2);
    setup.cx.dispatch_action(RestorePane);
    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn the_last_pane_closing_while_others_are_minimised_does_not_end_the_window(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.cx.dispatch_action(MinimizePane);
    let empty = Rc::new(Cell::new(0));
    setup.cx.update(|_, cx| {
        let empty = empty.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            assert_eq!(*event, WorkspaceEvent::Empty);
            empty.set(empty.get() + 1);
        })
        .detach();
    });

    setup.event(Event::PaneClosed { pane: PaneId(1) });
    assert_eq!(empty.get(), 0);
    assert_eq!(minimised(&mut setup), [2]);

    // The minimised pane closing as well leaves nothing.
    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(empty.get(), 1);
}

#[gpui::test]
fn a_zoomed_pane_takes_the_room_of_all_panes(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    let left = setup.pane_bounds(1);
    let before = setup.pane_bounds(3);
    let top_right = setup.pane_bounds(2);

    setup.cx.simulate_keystrokes("ctrl-shift-z");

    assert_eq!(zoomed(&mut setup), Some(PaneId(3)));
    let now = setup.pane_bounds(3);
    assert_eq!(now.origin, left.origin);
    assert_eq!(now.right(), before.right());
    assert_eq!(now.bottom(), before.bottom());
    assert_eq!(now.top(), top_right.top());
    // The others are not shown, and still there.
    let hidden = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)));
    assert_eq!(hidden, None);
    assert_eq!(setup.shape(), "[1 {2 3}]");
    assert_eq!(setup.core.take(), [], "nothing is closed or opened");

    // The same key puts everything back.
    setup.cx.dispatch_action(ZoomPane);
    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.pane_bounds(3), before);
    assert_eq!(setup.pane_bounds(1), left);
}

#[gpui::test]
fn giving_the_keyboard_to_another_pane_ends_the_zoom(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(ZoomPane);

    setup.cx.simulate_keystrokes("ctrl-shift-left");

    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(3)))
        .is_some());
}

#[gpui::test]
fn a_new_pane_a_closed_pane_and_a_minimised_pane_end_the_zoom(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);

    setup.cx.dispatch_action(ZoomPane);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(4);
    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(4)));

    setup.cx.dispatch_action(ZoomPane);
    assert_eq!(zoomed(&mut setup), Some(PaneId(4)));
    setup.event(Event::PaneClosed { pane: PaneId(4) });
    assert_eq!(zoomed(&mut setup), None);

    let active = setup.active().expect("a pane has the keyboard");
    setup.cx.dispatch_action(ZoomPane);
    assert_eq!(zoomed(&mut setup), Some(active));
    setup.cx.dispatch_action(MinimizePane);
    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(minimised(&mut setup), [active.0]);
}

#[gpui::test]
fn the_header_of_a_pane_has_its_buttons_at_the_right_end(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header_bounds(1);
    let order = [
        HeaderButton::SplitRight,
        HeaderButton::SplitDown,
        HeaderButton::Zoom,
        HeaderButton::Minimize,
        HeaderButton::Close,
    ];

    let places: Vec<Bounds<Pixels>> = order
        .iter()
        .map(|which| button(&mut setup, 1, *which).expect("a wide header shows every button"))
        .collect();

    // Side by side in this order, as high as the header, the last one at
    // its right end.
    for pair in places.windows(2) {
        assert!(near(pair[0].right(), pair[1].left()), "{pair:?}");
    }
    for place in &places {
        assert!(near(place.top(), header.top()) && near(place.bottom(), header.bottom()));
        assert!(place.left() >= header.left());
    }
    assert!(near(places[4].right(), header.right()));
    // A pane that is not there has none.
    assert_eq!(button(&mut setup, 9, HeaderButton::Close), None);
}

#[gpui::test]
fn the_minimise_button_puts_its_pane_away(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    // Not the pane with the keyboard: the button acts on its own pane.
    click_button(&mut setup, 1, HeaderButton::Minimize);

    assert_eq!(minimised(&mut setup), [1]);
    assert_eq!(setup.shape(), "2");
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(setup.core.take(), [], "the program is not ended");
}

#[gpui::test]
fn the_zoom_button_gives_its_pane_the_room_and_takes_it_back(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    click_button(&mut setup, 1, HeaderButton::Zoom);
    assert_eq!(zoomed(&mut setup), Some(PaneId(1)));
    assert_eq!(
        setup.active(),
        Some(PaneId(1)),
        "the pane that is shown has the keyboard"
    );

    // The button is at the right end of the larger header now.
    click_button(&mut setup, 1, HeaderButton::Zoom);
    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn the_split_buttons_open_a_pane_beside_and_below_their_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    click_button(&mut setup, 1, HeaderButton::SplitRight);
    assert!(matches!(setup.core.take()[..], [Request::OpenPane { .. }]));
    setup.announce(3);
    assert_eq!(setup.shape(), "[1 3 2]");

    click_button(&mut setup, 2, HeaderButton::SplitDown);
    assert!(matches!(setup.core.take()[..], [Request::OpenPane { .. }]));
    setup.announce(4);
    assert_eq!(setup.shape(), "[1 3 {2 4}]");
}

#[gpui::test]
fn a_press_on_a_button_does_not_take_hold_of_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let at = button(&mut setup, 1, HeaderButton::SplitDown)
        .expect("the button")
        .center();
    let far = setup.zone(2, Edge::Right);

    setup.press(at);
    setup.drag_to(far);
    setup.release(far);

    assert_eq!(setup.shape(), "[1 2]", "the pane was not dragged");
}

#[gpui::test]
fn a_narrow_pane_keeps_the_buttons_at_the_right_as_long_as_they_fit(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // An agent in pane 1, so that its header would have the action.
    with_agents(&mut setup, &[1]);
    // Pane 1 is squeezed by the border between the panes.
    let border = point(setup.pane_bounds(2).left(), setup.pane_bounds(2).center().y);
    let target = point(setup.pane_bounds(1).left() + px(130.), border.y);
    setup.press(border);
    setup.drag_to(target);
    setup.release(target);
    let header = setup.header_bounds(1);
    assert!(header.size.width < px(160.), "{header:?}");

    let close = button(&mut setup, 1, HeaderButton::Close).expect("the last button stays");
    assert!(near(close.right(), header.right()));
    assert_eq!(button(&mut setup, 1, HeaderButton::SplitRight), None);
    // The action for the agent panel stands left of them all and is the
    // widest: it is the first to go. Its key still brings the panel out.
    assert_eq!(button(&mut setup, 1, HeaderButton::AgentPanel), None);
    // Whatever is shown lies inside the header and leaves the title room.
    for which in [
        HeaderButton::SplitDown,
        HeaderButton::Zoom,
        HeaderButton::Minimize,
        HeaderButton::Close,
    ] {
        if let Some(place) = button(&mut setup, 1, which) {
            assert!(
                place.left() >= header.left() + px(60.),
                "{which:?} at {place:?}"
            );
        }
    }
}

#[gpui::test]
fn a_double_click_on_a_header_zooms_the_pane_and_another_takes_it_back(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Beside the name: a click on the name itself opens the field for a
    // name (21 December 2026), so the double click goes to the rest of the
    // header.
    let title = point(setup.header_bounds(1).left() + px(120.), setup.header(1).y);

    double_click(&mut setup, title);
    assert_eq!(zoomed(&mut setup), Some(PaneId(1)));
    assert_eq!(setup.shape(), "[1 2]", "nothing was dragged");

    let title = point(setup.header_bounds(1).left() + px(120.), setup.header(1).y);
    double_click(&mut setup, title);
    assert_eq!(zoomed(&mut setup), None);
}

#[gpui::test]
fn a_damaged_layout_leaves_the_panes_side_by_side(cx: &mut TestAppContext) {
    let twice = mimir_ui::layout::Layout {
        tree: Some(Node::Split {
            axis: Axis::Row,
            children: vec![
                Node::Pane("pane-1".to_owned()),
                Node::Pane("pane-1".to_owned()),
            ],
            shares: vec![0.5, 0.5],
        }),
        minimized: Vec::new(),
        ..saved_layout()
    };
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2"], twice);
    for pane in 1..=2 {
        setup.announce(pane);
    }

    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
}

#[gpui::test]
fn ctrl_shift_and_a_digit_give_the_keyboard_to_the_pane_with_that_digit(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    assert_eq!(setup.active(), Some(PaneId(3)));

    setup.cx.simulate_keystrokes("ctrl-shift-1");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("ctrl-shift-3");
    assert_eq!(setup.active(), Some(PaneId(3)));

    // A digit without a pane does nothing, and none of this is input for a
    // program.
    setup.core.take();
    setup.cx.simulate_keystrokes("ctrl-shift-7");
    assert_eq!(setup.active(), Some(PaneId(3)));
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn ctrl_shift_and_a_digit_bring_a_minimised_pane_back(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(MinimizePane);
    assert_eq!(minimised(&mut setup), [3]);
    // A minimised pane keeps its digit: it is still in the sidebar.
    assert_eq!(digits(&mut setup)[2], (3, Some(3)));

    setup.cx.simulate_keystrokes("ctrl-shift-3");

    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
    assert_eq!(setup.shape(), "[1 {2 3}]");
    assert_eq!(setup.active(), Some(PaneId(3)));
}

#[test]
fn the_digit_behind_a_shifted_key_depends_on_the_keyboard_layout() {
    use mimir_ui::workspace::digit_of_shifted_key as digit;

    // On Linux a digit key pressed with Shift arrives as the sign printed
    // above the digit, and which sign that is, is the layout's business.
    let german: Vec<Option<usize>> = "!\"§$%&/()"
        .chars()
        .map(|key| digit(&key.to_string(), "German"))
        .collect();
    assert_eq!(german, (1..=9).map(Some).collect::<Vec<_>>());
    let american: Vec<Option<usize>> = "!@#$%^&*("
        .chars()
        .map(|key| digit(&key.to_string(), "English (US)"))
        .collect();
    assert_eq!(american, (1..=9).map(Some).collect::<Vec<_>>());
    // The same sign is another digit on another layout.
    assert_eq!(digit("&", "German"), Some(6));
    assert_eq!(digit("&", "English (US)"), Some(7));
    assert_eq!(digit("&", "German (no dead keys)"), Some(6));
    // A layout that is not known gives no digit, rather than a wrong one,
    // and neither does anything that is no single sign of the row.
    assert_eq!(digit("!", "French"), None);
    assert_eq!(digit("!", ""), None);
    assert_eq!(digit("a", "German"), None);
    assert_eq!(digit("", "German"), None);
    assert_eq!(digit("!!", "German"), None);
    assert_eq!(digit("=", "German"), None);
}

#[gpui::test]
fn ctrl_shift_and_a_digit_work_as_the_keyboard_sends_them(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.set_keyboard_layout("German")
    });

    // Ctrl+Shift+1 on a German keyboard.
    setup.cx.simulate_keystrokes("ctrl-!");
    assert_eq!(setup.active(), Some(PaneId(1)));
    // Ctrl+Shift+3.
    setup.cx.simulate_keystrokes("ctrl-§");
    assert_eq!(setup.active(), Some(PaneId(3)));
    assert_eq!(setup.core.take(), [], "none of it is input for a program");

    // Without Ctrl the sign is typed into the program as always.
    setup.cx.simulate_input("!");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(3),
            bytes: b"!".to_vec()
        }]
    );
}

#[gpui::test]
fn alt_and_a_digit_give_the_keyboard_to_that_pane_on_any_layout(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.set_keyboard_layout("some layout")
    });

    setup.cx.simulate_keystrokes("alt-1");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("alt-2");
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn what_the_core_refuses_stays_in_the_editor_with_its_reason(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-new");
    type_into_ssh_field(&mut setup, "host", "lab.example.org");
    type_into_ssh_field(&mut setup, "user", "ops");
    let wrong = SshFieldProblem {
        field: SshField::Host,
        problem: SshProblem::Invalid,
    };
    *setup.core.profile_problems.borrow_mut() = vec![wrong];
    setup.core.take();

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    let (view, problems) = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page exists").read(cx);
        (page.view(), page.problems())
    });
    assert_eq!(view, SshView::Editor);
    assert_eq!(problems, [wrong]);
    assert_eq!(ssh_field(&mut setup, SshField::Host), "lab.example.org");
    // Nothing was stored, so there is no new list to ask for.
    let asked = setup.core.take();
    assert!(
        matches!(asked.as_slice(), [Request::SaveProfile { .. }]),
        "{asked:?}"
    );
}

#[gpui::test]
fn the_keys_to_choose_from_are_asked_of_the_core(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-new");
    press(&mut setup, "ssh-auth-key");
    setup.core.take();

    press(&mut setup, "ssh-choose-key");

    assert_eq!(setup.core.take(), [Request::ListKeys {}]);
    // The core found none; the page says so instead of waiting.
    assert!(setup.cx.debug_bounds("ssh-no-keys").is_some());
}

#[gpui::test]
fn a_way_is_removed_with_a_proof_and_a_way_the_core_keeps_is_said_to_stay(cx: &mut TestAppContext) {
    let mut setup = open_vault_with(cx, VaultStatus::Unlocked, vec![master_way(), desk_key()]);
    let remove = || Request::RemoveVaultWay {
        proof: by_master(),
        way: DESK.to_owned(),
    };

    press(&mut setup, "vault-way-remove-1");
    assert_eq!(setup.core.take(), [], "the first click only asks");

    // The core keeps the way: too few would be left. The page says what
    // would be left and what a vault needs.
    setup.core.too_few_ways.set(true);
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    press(&mut setup, "vault-remove-yes");
    assert_eq!(setup.core.take(), [remove()]);
    let said = vault_problem(&mut setup).unwrap_or_default();
    assert!(said.contains("the master password"), "{said}");
    assert!(said.contains("at least two hardware keys"), "{said}");
    assert_eq!(notice_of(&mut setup), None);
    assert_eq!(setup.core.ways.borrow().len(), 2);
    assert!(painted(&mut setup, "vault-form-remove"));

    // This time the core removes it, and the page lists what is left.
    setup.core.too_few_ways.set(false);
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    press(&mut setup, "vault-remove-yes");
    assert_eq!(setup.core.take().first(), Some(&remove()));
    assert_eq!(*setup.core.ways.borrow(), [master_way()]);
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ways, [master_way()]);
    assert!(!painted(&mut setup, "vault-way-1"));
    assert!(!painted(&mut setup, "vault-form-remove"));
}

#[gpui::test]
fn a_local_pane_whose_program_failed_still_closes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.event(Event::PaneExited {
        pane: PaneId(2),
        exit: Exit::Code(1),
    });

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(2) }]);
}

#[gpui::test]
fn copying_puts_exactly_the_offered_command_on_the_clipboard_and_sends_nothing(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_without_tmux(&mut setup, Some(apt_offer()));
    let offered = tmux_offer_of(&mut setup)
        .and_then(|(_, _, command)| command)
        .expect("a command is offered");

    press(&mut setup, "tmux-offer-copy");

    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(offered.as_str()));
    // Nothing is typed and nothing installed: the user pastes it.
    assert_eq!(setup.core.take(), []);
    // The offer stays until the user goes on without tmux.
    assert!(tmux_offer_of(&mut setup).is_some());
}

#[gpui::test]
fn an_install_the_core_refused_is_said_with_its_reason(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_without_tmux(&mut setup, Some(apt_offer()));
    *setup.core.install_fails.borrow_mut() =
        Some("the shell of the pane does not wait at its prompt".to_owned());

    let_the_question_be_read(&mut setup);
    press(&mut setup, "tmux-offer-install");

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("does not wait at its prompt"), "{notice}");
    assert!(notice.contains(&build_box().label()), "{notice}");
    assert!(says_a_failure(&mut setup));
}

#[gpui::test]
fn without_a_command_the_offer_has_nothing_to_install(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    build_box_without_tmux(
        &mut setup,
        Some(mimir_proto::TmuxOffer {
            kind: mimir_proto::TmuxLack::Missing,
            manager: None,
            command: None,
        }),
    );

    assert_eq!(
        tmux_offer_of(&mut setup),
        Some((PaneId(3), build_box().label(), None))
    );
    assert!(setup.cx.debug_bounds("tmux-offer-install").is_none());
    assert!(setup.cx.debug_bounds("tmux-offer-copy").is_none());
    assert!(setup.cx.debug_bounds("tmux-offer-command").is_none());
    press(&mut setup, "tmux-offer-decline");
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_offer_goes_with_its_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_without_tmux(&mut setup, Some(apt_offer()));

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert_eq!(tmux_offer_of(&mut setup), None);
}

#[gpui::test]
fn a_pane_that_came_back_to_its_program_needs_no_word(cx: &mut TestAppContext) {
    let mut setup = open_with_host_sessions(
        cx,
        layout_with_host(),
        vec![left_on_build_box()],
        vec![build_box()],
    );
    setup.announce(1);
    setup.announce(2);
    let plain = label_of(&mut setup, 2);

    setup.event(Event::PaneKept {
        pane: PaneId(2),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: true,
    });

    assert_eq!(label_of(&mut setup, 2), plain);
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn the_pane_that_takes_the_place_of_an_isolated_one_is_isolated_at_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [3]);
    setup.core.take();

    setup.cx.simulate_keystrokes("enter");

    // From the answer of the core on, before the pane is even shown.
    assert!(
        isolated(&mut setup).contains(&4),
        "{:?}",
        isolated(&mut setup)
    );
    setup.announce(4);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert_eq!(isolated(&mut setup), [4]);
}

#[gpui::test]
fn any_other_key_in_a_lost_pane_takes_nothing_up(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);

    setup.cx.simulate_keystrokes("x");

    let asked = setup.core.take();
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::OpenSshPane { .. })),
        "{asked:?}"
    );
}

#[gpui::test]
fn a_pane_whose_way_back_failed_can_try_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);
    setup.cx.simulate_keystrokes("enter");
    setup.announce(4);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    setup.core.take();
    // The host is still not there: `ssh` gives up in the new pane.
    setup.event(Event::PaneExited {
        pane: PaneId(4),
        exit: Exit::Code(255),
    });
    assert_eq!(setup.core.take(), []);

    setup.cx.simulate_keystrokes("enter");

    assert_eq!(
        setup.core.take(),
        [
            takes_up_on_build_box(),
            Request::ClosePane { pane: PaneId(4) }
        ]
    );
}

#[gpui::test]
fn splitting_a_pane_of_this_machine_stays_on_this_machine(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    // The keyboard goes back to a local pane.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    setup.core.take();

    setup.cx.dispatch_action(SplitRight);

    let asked = setup.core.take();
    assert!(
        matches!(asked.as_slice(), [Request::OpenPane { .. }]),
        "{asked:?}"
    );
}

#[gpui::test]
fn the_isolation_of_a_pane_is_there_again_after_a_restart(cx: &mut TestAppContext) {
    // The first run: pane 2 is isolated, and the layout says so by the
    // name of its session.
    let saved = {
        let mut setup = open_with_sessions(cx, &[], false);
        setup.announce(1);
        setup.split_right(2);
        setup.cx.dispatch_action(ToggleIsolation);
        layout_of(&mut setup)
    };
    assert_eq!(saved.isolated, ["pane-2"]);
}

#[gpui::test]
fn a_restored_pane_is_isolated_before_anybody_can_ask_for_it(cx: &mut TestAppContext) {
    let layout = mimir_ui::layout::Layout {
        version: mimir_ui::layout::VERSION,
        tree: None,
        minimized: Vec::new(),
        isolated: vec!["pane-2".to_owned()],
        sidebar_width: 186.,
        sidebar_shown: true,
        directories: Default::default(),
    };
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2"], layout);

    // The core has answered for both sessions; only the first pane has
    // been announced. The second is isolated already.
    setup.announce(1);
    assert_eq!(isolated(&mut setup), [2]);
    setup.announce(2);
    assert_eq!(isolated(&mut setup), [2]);
    // And a client that got past the gate by a mistake there is refused
    // here once more, as if the pane did not exist.
    let answer = carry(&mut setup, Tool::FocusPane { pane: 2 });
    assert!(refused_as_unknown(&answer), "{answer:?}");
}

#[gpui::test]
fn a_read_in_pieces_reaches_the_core_with_its_bounds(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.content.borrow_mut() = "Cargo.toml".to_owned();

    let piece = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::Scrollback,
            lines: Some(40),
            since: Some(12),
        },
    );

    assert_eq!(
        piece,
        Ok(Carried::Content {
            pane: 1,
            text: "Cargo.toml".to_owned(),
            complete: true,
            marker: None,
            blanked: 0,
        })
    );
    assert_eq!(
        setup.core.take(),
        [Request::ReadPane {
            pane: PaneId(1),
            scope: ReadScope::All,
            lines: Some(40),
            since: Some(12),
        }]
    );
}

#[gpui::test]
fn a_pane_that_is_isolated_or_not_there_is_refused_alike_and_nothing_happens(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.core.take();
    let tools = |pane: u64| {
        vec![
            Tool::ReadPane {
                pane,
                what: ReadWhat::Screen,
                lines: None,
                since: None,
            },
            Tool::ReadAgent { pane },
            Tool::FocusPane { pane },
            Tool::MinimizePane { pane },
            Tool::RestorePane { pane },
            Tool::ZoomPane { pane },
            Tool::WriteText {
                pane,
                text: "x".into(),
            },
            Tool::SendEnter { pane },
            Tool::SendKey {
                pane,
                key: NamedKey::Down,
            },
            Tool::SendKey {
                pane,
                key: NamedKey::CtrlC,
            },
            Tool::ClosePane { pane },
            Tool::OpenPane {
                beside: Some(pane),
                side: None,
                name: None,
            },
            Tool::NamePane {
                pane,
                name: "build".into(),
            },
        ]
    };

    // Pane 2 is isolated, pane 9 does not exist.
    for (isolated_tool, missing_tool) in tools(2).into_iter().zip(tools(9)) {
        let isolated = carry(&mut setup, isolated_tool.clone());
        let missing = carry(&mut setup, missing_tool);
        assert!(
            refused_as_unknown(&isolated),
            "{isolated_tool:?}: {isolated:?}"
        );
        assert_eq!(isolated, missing, "{isolated_tool:?}");
    }
    assert_eq!(setup.core.take(), [], "nothing reached a program");
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.active(), Some(PaneId(2)));

    // The list of panes is the gate's to answer, not the window's to act on.
    let list = carry(&mut setup, Tool::ListPanes {});
    assert!(
        matches!(&list, Err(refusal) if refusal.code == RefusalCode::Invalid),
        "{list:?}"
    );
}

#[gpui::test]
fn the_user_refuses_with_a_click_or_with_the_key_for_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    let mut by_click = ask_the_user(&mut setup, 1, Tool::ClosePane { pane: 2 });
    let_the_question_be_read(&mut setup);
    press(&mut setup, "ai-question-refuse");
    assert_eq!(answered(&mut by_click), Some(false));
    assert_eq!(question(&mut setup), None);

    let mut by_key = ask_the_user(&mut setup, 2, Tool::ClosePane { pane: 2 });
    let_the_question_be_read(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-n");
    assert_eq!(answered(&mut by_key), Some(false));

    let mut allowed = ask_the_user(&mut setup, 3, Tool::ClosePane { pane: 2 });
    let_the_question_be_read(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    assert_eq!(answered(&mut allowed), Some(true));
    assert_eq!(
        setup.core.take(),
        [],
        "the keys were not input for a program"
    );
}

#[gpui::test]
fn what_went_well_is_said_without_the_colour_of_a_failure(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    press(&mut setup, "ssh-import");

    // The user is told, and not in the colour that means something failed.
    assert!(notice_of(&mut setup).is_some());
    assert!(!says_a_failure(&mut setup));
    let failed: Hsla = gpui::rgb(mimir_ui::theme::FAILED_SURFACE).into();
    assert_ne!(notice_background(&mut setup), failed);
}

#[gpui::test]
fn what_went_wrong_keeps_the_colour_of_a_failure(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.old_profiles.borrow_mut() = Some(Err("no file".to_owned()));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    press(&mut setup, "ssh-import");

    assert!(says_a_failure(&mut setup));
    let failed: Hsla = gpui::rgb(mimir_ui::theme::FAILED_SURFACE).into();
    assert_eq!(notice_background(&mut setup), failed);
}

#[gpui::test]
fn a_failure_is_not_covered_by_something_that_went_well_after_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    // First the import fails, then one works.
    *setup.core.old_profiles.borrow_mut() = Some(Err("no file".to_owned()));
    press(&mut setup, "ssh-import");
    let failure = notice_of(&mut setup).expect("the failure is said");
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    press(&mut setup, "ssh-import");

    // The failure stays until the user has taken it away; then what went
    // well is read.
    assert_eq!(notice_of(&mut setup).as_deref(), Some(failure.as_str()));
    assert!(says_a_failure(&mut setup));
    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));
    setup.cx.run_until_parked();
    assert!(!says_a_failure(&mut setup));
    assert!(notice_of(&mut setup).is_some());
    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));
    setup.cx.run_until_parked();
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn reading_the_log_again_is_asked_of_its_owner(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_audit_state(one_entry(), 1_766_160_060_000, cx)
    });
    let events = told(&mut setup);

    press(&mut setup, "audit-again");

    assert_eq!(*events.borrow(), [WorkspaceEvent::AuditRequested]);
}

#[gpui::test]
fn the_key_for_the_log_opens_it_and_escape_goes_back_to_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-l");
    assert!(audit_shown(&mut setup));

    setup.cx.simulate_keystrokes("escape");
    assert!(!audit_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(
        setup.core.take(),
        [],
        "the keys were not input for a program"
    );
}

#[gpui::test]
fn the_panel_is_for_the_pane_that_has_the_keyboard(cx: &mut TestAppContext) {
    // Panes 1 and 2; pane 2 has the keyboard and no agent, pane 1 has one.
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    assert_eq!(panel_content(&mut setup), None);

    // The keyboard goes to pane 1: its agent is asked for at once, not at
    // the next round, and with nothing known, although a session is shown.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    setup.cx.run_until_parked();
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    assert!(panel_content(&mut setup).is_some());

    // And back: what pane 1 said is not left standing beside pane 2.
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    setup.cx.run_until_parked();
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    assert_eq!(panel_content(&mut setup), None);
}

#[gpui::test]
fn a_link_chosen_in_the_panel_is_handed_to_the_system_and_closing_the_panel_gives_the_keyboard_back(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    let opened = links_opened(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    let panel = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.agent_panel().clone());

    // The panel has checked the address and shown it; the window hands it
    // to the system and opens nothing itself.
    panel.update(setup.cx, |_, cx| {
        cx.emit(AgentPanelEvent::LinkChosen(
            "https://example.org/run/7".to_owned(),
        ))
    });
    setup.cx.run_until_parked();
    assert_eq!(*opened.urls.borrow(), ["https://example.org/run/7"]);
    // GPUI's own way starts a program around the turn of the core.
    assert_eq!(setup.cx.opened_url(), None);

    // With the keyboard in the panel, its way out puts it away and the
    // keyboard is in the pane again.
    panel.update_in(setup.cx, |panel, window, cx| {
        gpui::Focusable::focus_handle(panel, cx).focus(window, cx)
    });
    setup.cx.run_until_parked();
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(1, b"y")));
}

#[gpui::test]
fn a_link_chosen_in_a_pane_is_handed_to_the_system_and_nothing_is_sent_to_the_core(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    let opened = links_opened(&mut setup);
    let pane = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .pane_view(PaneId(1))
            .expect("the pane exists")
            .clone()
    });
    assert_eq!(*opened.urls.borrow(), [] as [String; 0]);

    // The pane has found the address in what it shows and checked it; the
    // window hands it to the system, as it does for a link of the agent
    // panel, and opens nothing itself.
    pane.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::LinkChosen(
            "https://example.org/run/7".to_owned(),
        ))
    });
    setup.cx.run_until_parked();

    assert_eq!(*opened.urls.borrow(), ["https://example.org/run/7"]);
    // GPUI's own way starts a program around the turn of the core.
    assert_eq!(setup.cx.opened_url(), None);
    // Choosing an address is between the user and the system: the program
    // in the pane and the core hear nothing of it.
    assert_eq!(setup.core.take(), []);
}

#[test]
fn the_panel_is_as_wide_as_the_window_has_room_for() {
    // Its own width in a wide window, half of a narrower one, and never
    // narrower than it can be read.
    assert_eq!(workspace::agent_width(1700.), workspace::AGENT_WIDTH);
    assert_eq!(workspace::agent_width(700.), 350.);
    assert_eq!(workspace::agent_width(500.), workspace::AGENT_LEAST);
}

#[test]
fn a_width_the_user_chose_for_the_panel_is_held_to_what_the_window_allows() {
    // As it was chosen where the window has the room.
    assert_eq!(workspace::held_agent_width(600., 1700.), 600.);
    assert_eq!(workspace::held_agent_width(330., 1700.), 330.);
    // No wider than half the window, which may be smaller now than when
    // the width was chosen.
    assert_eq!(workspace::held_agent_width(900., 1700.), 850.);
    assert_eq!(workspace::held_agent_width(600., 1000.), 500.);
    // And never narrower than it can be read, which wins where the two
    // meet.
    assert_eq!(
        workspace::held_agent_width(100., 1700.),
        workspace::AGENT_LEAST
    );
    assert_eq!(
        workspace::held_agent_width(600., 500.),
        workspace::AGENT_LEAST
    );
    // With no width chosen it is the usual one, held the same way.
    assert_eq!(
        workspace::agent_width(1700.),
        workspace::held_agent_width(workspace::AGENT_WIDTH, 1700.)
    );
}

#[gpui::test]
fn a_width_no_panel_can_have_is_not_used_wherever_it_comes_from(cx: &mut TestAppContext) {
    let mut setup = open_with_panel(cx, core_with_agent(), PanelPlace::default());
    let window = window_width(&mut setup);
    let usual = px(workspace::agent_width(f32::from(window)));
    let restore = |setup: &mut Setup, width: f32| {
        let place = PanelPlace {
            shown: true,
            width: Some(width),
        };
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                workspace.restore_agent_panel(place, window, cx)
            });
        setup.cx.run_until_parked();
    };

    // A place that never was in a file is checked like one that was: what
    // is no width leaves the panel its usual one, and is not kept.
    for nonsense in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -440., 0.] {
        restore(&mut setup, nonsense);

        assert!(panel_shown(&mut setup), "{nonsense}");
        assert!(near(panel_width(&mut setup), usual), "{nonsense}");
        assert_eq!(panel_place(&mut setup).width, None, "{nonsense}");
    }
    // A width that is one, but none the panel can have here, is held to
    // what it can have.
    restore(&mut setup, 12.);
    assert!(near(panel_width(&mut setup), px(workspace::AGENT_LEAST)));
    restore(&mut setup, 9000.);
    assert!(near(panel_width(&mut setup), window / 2.));
}

#[gpui::test]
fn the_action_stays_where_the_panel_is_out_and_the_key_works_on_every_pane(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    // Pane 2 has the keyboard and no agent: the key brings the panel all
    // the same.
    bring_panel_out(&mut setup);
    assert!(panel_shown(&mut setup));
    // While it is out for pane 2, pane 2 has the action to put it away,
    // and pane 1 none.
    let action = button(&mut setup, 2, HeaderButton::AgentPanel).expect("the action stays");
    assert!(shows_panel_out(&mut setup, 2));
    assert_eq!(button(&mut setup, 1, HeaderButton::AgentPanel), None);
    // A round of the core with no agent anywhere does not take it.
    with_agents(&mut setup, &[]);
    assert_eq!(
        button(&mut setup, 2, HeaderButton::AgentPanel),
        Some(action)
    );

    click_button(&mut setup, 2, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    // Put away, it goes.
    assert_eq!(button(&mut setup, 2, HeaderButton::AgentPanel), None);
}

#[gpui::test]
fn the_action_in_a_header_puts_the_panel_away_also_while_the_panel_has_the_keyboard(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    with_agents(&mut setup, &[1]);
    click_button(&mut setup, 1, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));

    click_button(&mut setup, 1, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();

    // A panel that is put away cannot keep the keyboard: the pane has it.
    assert!(!panel_shown(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
}

#[gpui::test]
fn a_core_that_cannot_tell_what_runs_in_a_pane_is_an_answer_that_says_so(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.core.agents_unknown.set(true);

    let carried = carry(&mut setup, Tool::ReadAgent { pane: 1 });

    // Not a refusal: the tool was carried out, and nothing is known.
    assert_eq!(
        carried,
        Ok(Carried::Agent {
            pane: 1,
            known: false,
            agent: None,
        })
    );
}

#[gpui::test]
fn a_directory_that_is_no_line_of_the_length_of_a_path_is_not_told_at_all(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let too_long = format!("/{}", "x".repeat(MAX_AGENT_DIRECTORY));

    for directory in ["/home/u/a\nb", "/home/u/a\tb", too_long.as_str(), ""] {
        setup.core.agents.borrow_mut().insert(
            1,
            AgentReport {
                directory: Some(directory.to_owned()),
                ..agent_report(100, "The fix is in.")
            },
        );

        let agent = told_agent(&mut setup, 1);

        // Not passed on changed, but not at all; which agent it is, is
        // told all the same.
        assert_eq!(agent.directory, None, "{directory:?}");
        assert_eq!(agent.kind, AgentKind::ClaudeCode, "{directory:?}");
    }

    // The longest path there is, is told.
    let longest = format!("/{}", "x".repeat(MAX_AGENT_DIRECTORY - 1));
    setup.core.agents.borrow_mut().insert(
        1,
        AgentReport {
            directory: Some(longest.clone()),
            ..agent_report(100, "The fix is in.")
        },
    );
    assert_eq!(told_agent(&mut setup, 1).directory, Some(longest));
}

#[gpui::test]
fn a_simple_command_is_asked_with_its_beginning_which_the_user_can_shorten(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::{Check, Offer, Verdict as Answer};
    let mut setup = open_two(cx);
    let check = Check {
        words: command_words("git status"),
        ..Check::default()
    };
    let mut verdict = ask_with_check(
        &mut setup,
        1,
        Tool::RunCommand {
            pane: 1,
            command: "git status -s".into(),
        },
        check,
        Offer::Command,
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("git status -s"), "{asked}");
    assert!(asked.contains("claude-code"), "{asked}");
    assert!(setup.cx.debug_bounds("ai-question-pane").is_some());
    assert!(setup.cx.debug_bounds("ai-question-always").is_some());
    let count = |setup: &mut Setup| {
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.question_word_count())
    };
    assert_eq!(count(&mut setup), 2);
    let_the_question_be_read(&mut setup);
    press(&mut setup, "ai-question-shorten");
    assert_eq!(count(&mut setup), 1);
    // One word is the least: nothing left to shorten.
    assert!(setup.cx.debug_bounds("ai-question-shorten").is_none());
    // The buttons moved and the answer would allow something else now: a
    // second click right after the first is no answer.
    press(&mut setup, "ai-question-always");
    assert!(verdict.try_recv().is_err(), "too soon");
    let_the_question_be_read(&mut setup);
    press(&mut setup, "ai-question-always");
    assert_eq!(verdict.try_recv().ok(), Some(Answer::CommandAlways(1)));
    assert_eq!(setup.core.take(), [], "the window only answers");
}

#[gpui::test]
fn a_dangerous_command_is_asked_with_a_warning_and_nothing_lasting(cx: &mut TestAppContext) {
    use mimir_core::access::{Check, Offer, Verdict as Answer};
    use mimir_core::command::Danger;
    let mut setup = open_two(cx);
    let check = Check {
        dangers: vec![Danger::Remove, Danger::Remote],
        ..Check::default()
    };
    let mut verdict = ask_with_check(
        &mut setup,
        1,
        Tool::RunCommand {
            pane: 1,
            command: "ssh host rm -rf /tmp/x".into(),
        },
        check,
        Offer::Once,
    );
    let asked = question(&mut setup).expect("the window asks");
    let warned = asked.contains("Warning") || asked.contains("Warnung");
    assert!(warned, "{asked}");
    assert!(asked.contains("rm"), "{asked}");
    assert!(setup.cx.debug_bounds("ai-question-pane").is_none());
    assert!(setup.cx.debug_bounds("ai-question-always").is_none());
    assert!(setup.cx.debug_bounds("ai-question-shorten").is_none());
    let_the_question_be_read(&mut setup);
    press(&mut setup, "ai-question-allow");
    assert_eq!(verdict.try_recv().ok(), Some(Answer::Once));
}

#[gpui::test]
fn run_command_empties_the_input_line_then_writes_the_command_and_enter(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.take();
    let carried = carry(
        &mut setup,
        Tool::RunCommand {
            pane: 1,
            command: "git status".into(),
        },
    );
    assert!(
        matches!(
            carried,
            Ok(Carried::Changed(Change::CommandRun { pane: 1 }))
        ),
        "{carried:?}"
    );
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"\x05\x15git status\r".to_vec(),
        }]
    );
    let note = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .unwrap_or_default();
    assert!(note.contains('1'), "{note}");
    assert!(
        !note.contains("git status"),
        "the window says where, not what"
    );
}

#[gpui::test]
fn the_developer_mode_is_marked_at_the_top_of_the_window_while_it_is_on(cx: &mut TestAppContext) {
    use mimir_core::access::DeveloperMode;
    let setup = open_two(cx);
    assert!(setup.cx.debug_bounds("developer-mark").is_none());
    let on = mimir_ui::ai_page::AiState {
        developer: DeveloperMode {
            on: true,
            ssh: true,
            off_at_start: false,
        },
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(on, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("developer-mark").is_some());
    let mark = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.developer_mark())
        .unwrap();
    assert!(mark.contains("a plain ssh"), "{mark}");
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(access_on(), 1_766_160_001_000, cx)
    });
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("developer-mark").is_none());
}

#[gpui::test]
fn a_detach_the_core_refuses_says_why_and_the_pane_stays(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    *setup.core.detach_fails.borrow_mut() = Some("not in a session".to_owned());
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_view(PaneId(1)).expect("the pane").clone()
    });

    view.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::DetachRequested)
    });
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(1) }]);
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("not in a session"), "{notice}");
    assert!(says_a_failure(&mut setup));
    assert_eq!(setup.shape(), "1");
}

#[gpui::test]
fn a_pane_on_this_machine_or_one_that_is_not_there_changes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);

    host_writes(&mut setup, 1, false, "from this machine");
    host_writes(&mut setup, 9, false, "from nowhere");

    assert_eq!(clipboard_of(&mut setup).as_deref(), Some(MINE));
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_write_that_is_too_large_or_no_plain_text_changes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);

    let too_large = "a".repeat(mimir_term::MAX_HOST_CLIPBOARD_BYTES + 1);
    host_writes(&mut setup, 3, false, &too_large);
    host_writes(&mut setup, 3, false, "echo safe\x1b[31m");
    host_writes(&mut setup, 3, true, "rm -rf ~\x03");
    host_writes(&mut setup, 3, false, "");

    assert_eq!(clipboard_of(&mut setup).as_deref(), Some(MINE));
    assert_eq!(primary_of(&mut setup).as_deref(), Some(MINE));
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_write_of_the_greatest_size_is_taken(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);

    let largest = "a".repeat(mimir_term::MAX_HOST_CLIPBOARD_BYTES);
    host_writes(&mut setup, 3, false, &largest);

    assert_eq!(clipboard_of(&mut setup), Some(largest));
}

#[test]
fn printing_a_write_shows_nothing_of_its_text() {
    let event = Event::ClipboardWrite {
        pane: PaneId(3),
        primary: false,
        text: ClipboardText::new("hunter2".to_owned()),
    };

    let printed = format!("{event:?}");

    assert!(!printed.contains("hunter2"), "{printed}");
}

#[gpui::test]
fn a_pane_without_a_remote_has_no_link_where_a_reference_stands(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let opened = links_opened(&mut setup);
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"see !243 now".to_vec(),
    });
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .pane_view(PaneId(1))
            .expect("the pane exists")
            .clone()
    });
    let geometry = view
        .read_with(setup.cx, |view, _| view.geometry())
        .expect("the pane was painted");
    let on_it = geometry.cell_center(0, 5);
    setup.core.take();

    setup
        .cx
        .simulate_mouse_move(on_it, None::<MouseButton>, Modifiers::control());
    setup.cx.run_until_parked();
    assert_eq!(remote_questions(&setup.core.take()), [1]);
    assert_eq!(
        view.read_with(setup.cx, |view, _| view.link_target_shown()),
        None
    );
    setup.cx.simulate_click(on_it, Modifiers::control());
    setup.cx.run_until_parked();
    assert_eq!(*opened.urls.borrow(), [] as [String; 0]);
}

// Two panes never look alike.

#[gpui::test]
fn two_shells_in_the_same_directory_are_told_apart(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.foregrounds.borrow_mut() = vec![
        in_front(1, Some("bash"), Some("~")),
        in_front(2, Some("bash"), Some("~")),
    ];
    a_branch_round(&mut setup);
    // Same directory, same host, no session: the number.
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("bash · ~ #1"));
    assert_eq!(heading_of(&mut setup, 2).as_deref(), Some("bash · ~ #2"));
    assert_eq!(
        sidebar_of(&mut setup).0,
        [(1, "bash · ~ #1".to_owned()), (2, "bash · ~ #2".to_owned())]
    );

    // Directories that end alike: more of them.
    *setup.core.foregrounds.borrow_mut() = vec![
        in_front(1, Some("bash"), Some("~/one/app")),
        in_front(2, Some("bash"), Some("~/two/app")),
    ];
    a_branch_round(&mut setup);
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("bash · one/app"));
    assert_eq!(heading_of(&mut setup, 2).as_deref(), Some("bash · two/app"));

    // A name the user gave stays as it was written; where it is the same
    // as the other pane's line, both get their number.
    *setup.core.foregrounds.borrow_mut() = vec![
        in_front(1, Some("bash"), Some("~")),
        in_front(2, Some("bash"), Some("~")),
    ];
    a_branch_round(&mut setup);
    name_active_pane(&mut setup, "bash · ~");
    assert_eq!(heading_of(&mut setup, 2).as_deref(), Some("bash · ~ #2"));
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("bash · ~ #1"));
}

#[gpui::test]
fn the_load_gives_way_first_in_a_narrow_header_at_text_sizes_12_and_20(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &[], false);
    setup.announce(1);
    *setup.core.loads.borrow_mut() = vec![loaded(1, 243, 4, 52)];
    a_branch_round(&mut setup);
    let wanted = ["tx".to_owned(), "load 2.4/4 · RAM 52%".to_owned()];
    let chips = ["pane-tag-1-0", "pane-tag-1-1", "pane-tag-1-2"];
    let buttons = [
        HeaderButton::AgentPanel,
        HeaderButton::SplitRight,
        HeaderButton::SplitDown,
        HeaderButton::Zoom,
        HeaderButton::Minimize,
        HeaderButton::Close,
    ];

    for pixels in [12, 20] {
        let text = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                workspace.set_text_size(text, window, cx)
            });
        let mut tmux_alone = false;
        for width in (200..=1800).rev().step_by(20) {
            setup.cx.simulate_resize(size(px(width as f32), px(700.)));
            redraw(&mut setup);
            let shown: Vec<String> = header_tags_of(&mut setup, 1)
                .into_iter()
                .map(|(text, _)| text)
                .collect();
            // Whole tags from the front: the load is never shown without
            // the tag before it.
            assert!(
                wanted.starts_with(&shown),
                "{shown:?} at {width} px, text size {pixels}"
            );
            if width == 1800 {
                assert_eq!(shown, wanted, "text size {pixels}");
            }
            tmux_alone |= shown == wanted[..1];

            // Drawn as counted: inside the header, after the name and
            // before every button that is there.
            let header = setup.header_bounds(1);
            let name = setup.workspace.read_with(setup.cx, |workspace, _| {
                workspace.header_name_bounds(PaneId(1))
            });
            let placed: Vec<Bounds<Pixels>> = buttons
                .iter()
                .filter_map(|button| {
                    setup.workspace.read_with(setup.cx, |workspace, _| {
                        workspace.header_button_bounds(PaneId(1), *button)
                    })
                })
                .collect();
            for (place, chip) in chips.iter().enumerate() {
                let drawn = setup.cx.debug_bounds(chip);
                assert_eq!(
                    drawn.is_some(),
                    place < shown.len(),
                    "{chip} at {width} px, text size {pixels}"
                );
                let Some(drawn) = drawn else {
                    continue;
                };
                let at = format!("{chip} at {width} px, text size {pixels}");
                assert!(drawn.left() >= header.left() - px(0.5), "{at}");
                assert!(drawn.right() <= header.right() + px(0.5), "{at}");
                assert!(drawn.top() >= header.top() - px(0.5), "{at}");
                assert!(drawn.bottom() <= header.bottom() + px(0.5), "{at}");
                if let Some(name) = name {
                    assert!(drawn.left() >= name.right() - px(1.), "{at}: over the name");
                }
                for button in &placed {
                    assert!(
                        drawn.right() <= button.left() + px(1.),
                        "{at}: over a button"
                    );
                }
            }
        }
        assert!(
            tmux_alone,
            "at text size {pixels} some header had room for tx and not for the load"
        );
    }
}

#[gpui::test]
fn folders_are_reordered_and_removing_one_leaves_every_pane_open(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    let (a, b) = setup.workspace.update(setup.cx, |workspace, cx| {
        (
            workspace
                .create_folder("a", Some(PaneId(1)), cx)
                .expect("made"),
            workspace
                .create_folder("b", Some(PaneId(2)), cx)
                .expect("made"),
        )
    });
    assert_eq!(folders_of(&mut setup), ["a", "b"]);

    from_sidebar(
        &mut setup,
        SidebarEvent::FolderMoveRequested {
            folder: b.clone(),
            up: true,
        },
    );
    assert_eq!(folders_of(&mut setup), ["b", "a"]);
    // The digits follow: pane 2 in "b" is first now.
    setup.cx.simulate_keystrokes("alt-1");
    assert_eq!(setup.active(), Some(PaneId(2)));

    setup.core.take();
    from_sidebar(
        &mut setup,
        SidebarEvent::FolderRemoveRequested { folder: b },
    );
    from_sidebar(
        &mut setup,
        SidebarEvent::FolderRemoveRequested { folder: a },
    );
    assert!(folders_of(&mut setup).is_empty());
    // Both panes are open, under their host, and nothing was closed.
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(sidebar_of(&mut setup).0.len(), 2);
    assert!(!setup.core.take().iter().any(|request| matches!(
        request,
        Request::ClosePane { .. } | Request::EndSession { .. }
    )));
}

#[gpui::test]
fn folders_and_their_panes_come_back_after_a_restart(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    {
        let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
        setup.announce(1);
        setup.workspace.update(setup.cx, |workspace, cx| {
            workspace.create_folder("empty one", None, cx);
            workspace.create_folder("mimir", Some(PaneId(1)), cx);
        });
        let mimir = folder_id(&mut setup, "mimir");
        let empty = folder_id(&mut setup, "empty one");
        setup.workspace.update(setup.cx, |workspace, cx| {
            workspace.move_folder(&mimir, true, cx);
        });
        assert_eq!(folders_of(&mut setup), ["mimir", "empty one"]);
        let _ = empty;
    }

    let mut setup = open_with_folders(
        cx,
        FirstPanes::Sessions(vec!["pane-1".to_owned()]),
        directory.path(),
    );
    setup.announce(1);

    assert_eq!(folders_of(&mut setup), ["mimir", "empty one"]);
    assert_eq!(
        shown_folders(&mut setup),
        [
            ("mimir".to_owned(), vec![1]),
            ("empty one".to_owned(), vec![])
        ]
    );
}

#[gpui::test]
fn the_setup_shows_the_plan_and_writes_nothing_before_the_yes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    *setup.core.host_file.borrow_mut() = Some(build_box_file(true));
    *setup.core.host_plan.borrow_mut() = Some(build_box_plan());
    connect_to(&mut setup, build_box());
    press(&mut setup, "hooks-offer-set-up");

    // The page shows the host with exactly the plan of the core.
    let views = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.host_hooks_views());
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].label, "Build box");
    assert_eq!(views[0].plan, Some(build_box_plan()));
    let shown = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .hooks_page()
            .map(|page| page.read(cx).hosts().to_vec())
    });
    assert_eq!(shown, Some(views));
    assert!(painted(&mut setup, "hooks-host-0-plan"));
    assert!(painted(&mut setup, "hooks-host-0-plan-path"));
    assert!(painted(&mut setup, "hooks-host-0-plan-socket"));
    assert_eq!(asked_to_apply(&setup.core.take()), Vec::<String>::new());

    // Cancel: the plan goes, and nothing is written.
    press(&mut setup, "hooks-host-0-cancel");
    assert!(!painted(&mut setup, "hooks-host-0-plan"));
    assert_eq!(asked_to_apply(&setup.core.take()), Vec::<String>::new());

    // Set up again, and the yes: exactly that plan, once.
    press(&mut setup, "hooks-host-0-set-up");
    assert!(painted(&mut setup, "hooks-host-0-confirm"));
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(true, true)];
    press(&mut setup, "hooks-host-0-confirm");
    let asked = setup.core.take();
    assert_eq!(asked_to_apply(&asked), ["plan-of-the-core"]);
    // The switch and the file are read again, never assumed.
    assert!(asked.contains(&Request::ListProfiles {}), "{asked:?}");
    assert!(painted(&mut setup, "hooks-host-0-note"));
    assert!(!painted(&mut setup, "hooks-host-0-confirm"));
}

#[gpui::test]
fn an_isolated_pane_is_not_switched(cx: &mut TestAppContext) {
    use mimir_ui::workspace::ToggleSimpleCommands;
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleSimpleCommands);

    assert_eq!(*events.borrow(), []);
    // Said for this, not only what isolating the pane said.
    let why = mimir_ui::text("notice.simple_isolated", "en").replace("%{pane}", "2");
    assert_eq!(notice_of(&mut setup), Some(why));
}

/// The rest of owner's decision D6: a pane isolated by the user has its
/// shell already, and that shell goes on writing its history. The window
/// says so where the pane is isolated, with what to type, and Mimir types
/// nothing itself. On the old code nothing was said.
#[gpui::test]
fn isolating_a_pane_whose_shell_runs_says_that_its_history_goes_on(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.take();
    let said = mimir_ui::text("notice.isolated_shell_history", "en").replace("%{pane}", "2");
    for command in ["unset HISTFILE", "set -g fish_history ''"] {
        for locale in ["en", "de"] {
            let text = mimir_ui::text("notice.isolated_shell_history", locale);
            assert!(text.contains(command), "{locale}: {text}");
        }
    }

    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(notice_of(&mut setup), Some(said));
    assert!(!says_a_failure(&mut setup));
    assert!(
        !setup.core.take().iter().any(|request| matches!(
            request,
            Request::Input { .. } | Request::Paste { .. } | Request::PasteAsText { .. }
        )),
        "nothing is typed into a running shell"
    );

    // The isolation ends, and what was said about it with it.
    setup.cx.dispatch_action(ToggleIsolation);
    confirm_lift(&mut setup);
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    assert_eq!(notice_of(&mut setup), None);
}

/// The shell of a pane opened anew isolated has no history file: isolating
/// such a pane again says nothing that is not true of it.
#[gpui::test]
fn a_shell_that_began_isolated_is_not_said_to_write_its_history(cx: &mut TestAppContext) {
    let layout = mimir_ui::layout::Layout {
        isolated: vec!["pane-2".to_owned()],
        ..layout_before_the_restart()
    };
    let mut setup = open_after_restart(cx, &[], layout, |_| {});
    setup.announce(1);
    setup.announce(2);
    assert_eq!(setup.active(), Some(PaneId(2)));

    setup.cx.dispatch_action(ToggleIsolation);
    confirm_lift(&mut setup);
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn rows_under_different_git_directories_are_not_told_apart_by_what_their_headings_say(
    cx: &mut TestAppContext,
) {
    // Pane 1 on "main" in ~/mimir-rs here, pane 3 on "main" in /srv/app
    // on the build box: each under its own heading.
    let mut setup = panes_in_two_worktrees(cx);

    assert_eq!(label_of(&mut setup, 1), "main");
    assert_eq!(label_of(&mut setup, 3), "main");
    // The headers have no headings above them: there they are told apart.
    assert_ne!(heading_of(&mut setup, 1), heading_of(&mut setup, 3));

    // Two rows under the same heading never look alike.
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "main", None, Some("~/mimir-rs")),
        in_git(3, "main", None, Some("/srv/app")),
        in_git(4, "fix/login", Some("hotfix"), Some("/srv/app-hotfix")),
        in_git(5, "main", None, Some("/srv/app")),
    ];
    a_branch_round(&mut setup);
    let (three, five) = (label_of(&mut setup, 3), label_of(&mut setup, 5));
    assert_ne!(three, five);
    assert!(
        three.starts_with("main") && five.starts_with("main"),
        "{three} {five}"
    );
    // Pane 1 has nobody like it under its heading.
    assert_eq!(label_of(&mut setup, 1), "main");
}

#[gpui::test]
fn the_digits_run_in_the_order_the_groups_show_the_panes(cx: &mut TestAppContext) {
    let mut setup = panes_in_two_worktrees(cx);

    assert_eq!(
        digits(&mut setup),
        [
            (2, Some(1)),
            (1, Some(2)),
            (3, Some(3)),
            (5, Some(4)),
            (4, Some(5)),
        ]
    );
    setup.cx.simulate_keystrokes("ctrl-shift-4");
    assert_eq!(setup.active(), Some(PaneId(5)));
    setup.cx.simulate_keystrokes("ctrl-shift-1");
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.simulate_keystrokes("alt-5");
    assert_eq!(setup.active(), Some(PaneId(4)));
}

#[gpui::test]
fn a_pane_whose_directory_changes_moves_to_its_new_group_with_the_next_answer(
    cx: &mut TestAppContext,
) {
    let mut setup = open_three(cx);
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "main", None, Some("~/a")),
        in_git(2, "main", None, Some("~/a")),
        in_git(3, "main", None, Some("~/b")),
    ];
    a_branch_round(&mut setup);
    assert_eq!(
        groups_here(&mut setup),
        [("~/a".to_owned(), vec![1, 2]), ("~/b".to_owned(), vec![3])]
    );

    // The agent in pane 1 went to another worktree. Until the core says
    // so, nothing moves.
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "fix", Some("fix"), Some("~/b-fix")),
        in_git(2, "main", None, Some("~/a")),
        in_git(3, "main", None, Some("~/b")),
    ];
    assert_eq!(groups_here(&mut setup)[0], ("~/a".to_owned(), vec![1, 2]));
    a_branch_round(&mut setup);
    // The groups stand by their first pane: the new one holds pane 1.
    assert_eq!(
        groups_here(&mut setup),
        [
            ("~/b-fix".to_owned(), vec![1]),
            ("~/a".to_owned(), vec![2]),
            ("~/b".to_owned(), vec![3]),
        ]
    );

    // Pane 2 left every repository: it stands under its host, first.
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "fix", Some("fix"), Some("~/b-fix")),
        in_git(3, "main", None, Some("~/b")),
    ];
    a_branch_round(&mut setup);
    assert_eq!(
        groups_here(&mut setup),
        [
            (String::new(), vec![2]),
            ("~/b-fix".to_owned(), vec![1]),
            ("~/b".to_owned(), vec![3]),
        ]
    );

    // The core can say nothing: no group stands as if it were known.
    *setup.core.branches.borrow_mut() = Vec::new();
    a_branch_round(&mut setup);
    assert_eq!(groups_here(&mut setup), [(String::new(), vec![1, 2, 3])]);
}

#[gpui::test]
fn a_directory_the_window_cannot_show_as_it_is_makes_no_group(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    let long = format!("/{}", "d".repeat(400));
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "main", None, Some("~/o\u{202e}dd")),
        in_git(2, "main", None, Some(&long)),
        in_git(3, "main", None, Some("")),
    ];
    a_branch_round(&mut setup);

    // The branch is still what the rows say; only the group is not there.
    assert_eq!(groups_here(&mut setup), [(String::new(), vec![1, 2, 3])]);
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| {
            workspace.pane_branch(PaneId(1))
        }),
        Some("main".to_owned())
    );
}

#[gpui::test]
fn a_pane_dragged_from_its_group_into_a_folder_comes_back_to_its_own_group(
    cx: &mut TestAppContext,
) {
    let mut setup = panes_in_two_worktrees(cx);
    let host = build_box().label();
    let folder = setup
        .workspace
        .update(setup.cx, |workspace, cx| {
            workspace.create_folder("managers", None, cx)
        })
        .expect("made");
    setup.cx.run_until_parked();

    let from = pane_line(&mut setup, 3).center();
    let to = folder_line(&mut setup, &folder).center();
    drag_row(&mut setup, from, to);

    assert_eq!(
        shown_folders(&mut setup),
        [("managers".to_owned(), vec![3])]
    );
    // It is not repeated in its group. The groups stand by the first pane
    // they show, and the digits follow what is shown.
    assert_eq!(
        groups_on(&mut setup, &host),
        [
            ("/srv/app-hotfix".to_owned(), vec![4]),
            ("/srv/app".to_owned(), vec![5]),
        ]
    );
    assert_eq!(digits(&mut setup)[2..], [(4, Some(4)), (5, Some(5))]);
    setup.cx.simulate_keystrokes("ctrl-shift-1");
    assert_eq!(setup.active(), Some(PaneId(3)));

    // Out onto the heading of the other worktree: back under its host, in
    // the group of its own directory.
    let from = pane_line(&mut setup, 3).center();
    let to = directory_line(&mut setup, "/srv/app-hotfix").center();
    drag_row(&mut setup, from, to);

    assert_eq!(shown_folders(&mut setup), [("managers".to_owned(), vec![])]);
    assert_eq!(
        groups_on(&mut setup, &host),
        [
            ("/srv/app".to_owned(), vec![3, 5]),
            ("/srv/app-hotfix".to_owned(), vec![4]),
        ]
    );
}

#[gpui::test]
fn a_pane_of_a_server_opens_isolated_and_says_server_in_its_header_and_its_row(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);

    connect_to(&mut setup, mail_server());

    assert_eq!(isolated(&mut setup), [3]);
    // The first tag, before anything else: it gives way last.
    assert_eq!(
        row_tags(&mut setup, 3).first().map(String::as_str),
        Some(SERVER_TAG)
    );
    assert!(setup.cx.debug_bounds("pane-tag-3-0").is_some());
    // The panes of this machine carry no such tag and stay open to
    // clients.
    assert!(row_tags(&mut setup, 1).is_empty());
    // The gate hears of it: the pane is isolated for every client.
    let told: Vec<u64> = panes_for_the_gate(&mut setup)
        .iter()
        .map(|info| info.pane)
        .collect();
    assert!(told.contains(&3), "the gate is told every pane: {told:?}");
}

#[gpui::test]
fn a_pane_of_a_server_announced_before_the_core_answers_is_isolated_at_once(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    // The answer to the request never comes: the window hears of the
    // pane only from the core's event, and cannot yet know whose it is.
    setup.core.host_pane_hangs.set(true);
    setup.core.profiles.borrow_mut().push(mail_server());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");

    setup.announce(3);

    assert_eq!(isolated(&mut setup), [3]);
}

#[gpui::test]
fn a_pane_beside_a_pane_of_a_server_is_isolated_as_well(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to(&mut setup, mail_server());
    setup.core.take();

    setup.split_right(4);

    assert_eq!(isolated(&mut setup), [3, 4]);
}

#[gpui::test]
fn the_user_can_end_the_isolation_of_a_pane_of_a_server(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to(&mut setup, mail_server());
    assert_eq!(setup.active(), Some(PaneId(3)));

    setup.cx.simulate_keystrokes("ctrl-shift-i");
    setup.cx.run_until_parked();
    confirm_lift(&mut setup);

    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    // It still says what it is.
    assert_eq!(
        row_tags(&mut setup, 3).first().map(String::as_str),
        Some(SERVER_TAG)
    );
}

/// Finding R27 of the seventh review: a settings file of the host may give
/// the shell of an isolated pane its history file back. The specification
/// said so, the window did not. Said where the shell reads those files, not
/// for the clean shell, and once for a profile.
///
/// Fails where `note_shell_start` says nothing, or says it whatever the
/// shell is.
#[gpui::test]
fn an_isolated_pane_with_the_settings_of_its_host_says_what_is_not_promised(
    cx: &mut TestAppContext,
) {
    use mimir_proto::ssh::SshShell;
    for (shell, said) in [(SshShell::Host, true), (SshShell::Clean, false)] {
        let mut setup = open_two(cx);
        connect_to(
            &mut setup,
            SshProfile {
                shell,
                ..mail_server()
            },
        );
        // Whatever the window says already has its place first.
        for _ in 0..2 {
            setup
                .workspace
                .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));
        }
        let started = Event::PaneKept {
            pane: PaneId(3),
            session: Some(SESSION_ON_HOST.to_owned()),
            resumed: false,
        };
        setup.event(started.clone());
        let expected = mimir_ui::text("notice.history_not_promised", "en").replace("%{pane}", "3");
        let shown = notice_of(&mut setup);
        assert_eq!(
            shown.as_deref() == Some(expected.as_str()),
            said,
            "{shown:?}"
        );
        // Dismissed, it is not said again for this profile.
        setup
            .workspace
            .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));
        setup.event(started);
        assert_ne!(notice_of(&mut setup).as_deref(), Some(expected.as_str()));
    }
}

#[gpui::test]
fn the_tag_of_a_server_is_painted_at_both_text_sizes(cx: &mut TestAppContext) {
    for pixels in [14, 20] {
        let mut setup = open_two(cx);
        let text_size = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
        setup
            .cx
            .update(|window, _| mimir_ui::theme::apply_text_size(text_size, window));
        connect_to(&mut setup, mail_server());
        setup.cx.run_until_parked();

        assert!(
            setup.cx.debug_bounds("pane-tag-3-0").is_some(),
            "header at {pixels}"
        );
        let tag = setup.cx.debug_bounds("pane-tag-3-0").unwrap();
        let header = setup.header_bounds(3);
        assert!(
            tag.right() <= header.right() + px(1.) && tag.left() >= header.left() - px(1.),
            "{tag:?} in {header:?} at {pixels}"
        );
    }
}

#[gpui::test]
fn a_waiting_login_whose_pane_is_closed_leaves_no_word_behind(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::LoginWantsVault {
        pane: PaneId(3),
        waits: true,
    });
    assert!(notice_of(&mut setup).is_some());

    // The user closes it, with nothing to ask first.
    setup.core.shell_waits.set(Some(Some(true)));
    close_key(&mut setup);
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn the_three_buttons_of_each_key_stand_together_inside_the_window_at_every_width_and_size(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let second = mimir_proto::ssh::SshKeyInfo {
        id: "fedcba9876543210fedcba9876543210".to_owned(),
        name: "Work".to_owned(),
        ..listed_key()
    };
    setup
        .core
        .ssh_keys
        .borrow_mut()
        .extend([listed_key(), second]);
    insert_public_key(&mut setup, 1);
    for pixels in [14, 20] {
        set_text_size_of(&mut setup, pixels);
        for width in [1200., 640.] {
            setup.cx.simulate_resize(size(px(width), px(700.)));
            redraw(&mut setup);
            let at = format!("{width} px, text size {pixels}");
            for index in 0..2 {
                let button = |setup: &mut Setup, what: &str| {
                    painted_at(setup, &format!("key-picker-{what}-{index}"))
                        .unwrap_or_else(|| panic!("no {what} of key {index} at {at}"))
                };
                let into = button(&mut setup, "into-pane");
                let command = button(&mut setup, "command");
                let public = button(&mut setup, "public");
                // One line, in their order.
                for other in [command, public] {
                    assert!(
                        (other.top() - into.top()).abs() < px(1.),
                        "key {index} at {at}: {into:?} {other:?}"
                    );
                }
                assert!(into.right() <= command.left() && command.right() <= public.left());
                // Inside the window.
                assert!(
                    into.left() >= px(0.) && public.right() <= px(width) + px(0.5),
                    "key {index} at {at}: {into:?} .. {public:?}"
                );
                // The words of the key are beside the buttons or above
                // them, never over them.
                let words = button(&mut setup, "words");
                assert!(
                    words.right() <= into.left() + px(0.5)
                        || words.bottom() <= into.top() + px(0.5),
                    "key {index} at {at}: {words:?} {into:?}"
                );
            }
            // Both keys are laid out alike: their buttons start in the same
            // column.
            let first = painted_at(&mut setup, "key-picker-into-pane-0").expect("key 0");
            let second = painted_at(&mut setup, "key-picker-into-pane-1").expect("key 1");
            assert!(
                (first.left() - second.left()).abs() < px(1.),
                "at {at}: {first:?} {second:?}"
            );
        }
    }
}

// "isolated" never gives way either (docs/SPEC.md, "Isolierte Panes"):
// a tag in the header and the row, not words at the end of the name that
// a narrow header cuts.

#[gpui::test]
fn an_isolated_pane_says_so_with_a_tag_that_never_gives_way_at_text_sizes_14_and_20(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("a very long title of a shell ".repeat(4).trim().to_owned()),
    });
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    for pixels in [14, 20] {
        set_text_size_of(&mut setup, pixels);
        for width in [1800., 1200., 900., 640.] {
            setup.cx.simulate_resize(size(px(width), px(700.)));
            redraw(&mut setup);
            let at = format!("{width} px, text size {pixels}");
            let header = setup.header_bounds(2);
            // A header with no room for a word has none for a tag either.
            if f32::from(header.size.width) < 80. * pixels as f32 / 14. {
                continue;
            }
            // First in the header, painted inside it, and the name is cut
            // before it. Where the header is too narrow for the word, its
            // sign stands there, with the word on hover (owner's decision
            // D9).
            let tags = header_words(&mut setup, 2);
            assert!(
                tags.first().is_some_and(|first| is_isolated_mark(first)),
                "{tags:?} at {at}"
            );
            let chip = painted_at(&mut setup, "pane-tag-2-0")
                .unwrap_or_else(|| panic!("no tag in the header at {at}"));
            assert!(
                chip.left() >= header.left() - px(0.5) && chip.right() <= header.right() + px(0.5),
                "{chip:?} in {header:?} at {at}"
            );
            let name = setup.workspace.read_with(setup.cx, |workspace, _| {
                workspace.header_name_bounds(PaneId(2))
            });
            if let Some(name) = name {
                assert!(name.right() <= chip.left() + px(1.), "{at}: over the name");
            }
            // The name itself no longer carries it.
            let heading = heading_of(&mut setup, 2).expect("a heading");
            assert!(!heading.contains(ISOLATED_TAG), "{heading} at {at}");
            // And in the row of the sidebar.
            let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
            let row_chip = painted_at(&mut setup, "sidebar-isolated-2")
                .unwrap_or_else(|| panic!("no tag in the row at {at}"));
            assert!(
                row_chip.left() >= sidebar.left() - px(0.5)
                    && row_chip.right() <= sidebar.right() + px(0.5),
                "{row_chip:?} in {sidebar:?} at {at}"
            );
        }
    }
    // Isolation ended: the tag goes.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    confirm_lift(&mut setup);
    assert!(!header_words(&mut setup, 2).contains(&ISOLATED_TAG.to_owned()));
    assert!(painted_at(&mut setup, "sidebar-isolated-2").is_none());
}

/// "isolated" never gives way at any width (owner's decision D9, 22
/// December 2026: "finde deine Idee gut"): in a header too narrow for the
/// word it stands as its sign, which says the word on hover, still first,
/// inside the header, with the name cut before it; where there is room it
/// is the word.
#[gpui::test]
fn in_a_very_narrow_header_isolated_is_a_sign_with_its_word_on_hover_and_never_gives_way(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("a very long title of a shell ".repeat(4).trim().to_owned()),
    });
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    let (mut signs, mut words) = (0, 0);
    for pixels in [14, 20] {
        set_text_size_of(&mut setup, pixels);
        let scale = pixels as f32 / 14.;
        for width in (300..=1800).rev().step_by(50) {
            setup.cx.simulate_resize(size(px(width as f32), px(700.)));
            redraw(&mut setup);
            let at = format!("{width} px, text size {pixels}");
            let header = setup.header_bounds(2);
            // Below the padding of the header and the sign in its hairline
            // nothing fits at all.
            if f32::from(header.size.width) < 48. * scale {
                continue;
            }
            let tags = header_words(&mut setup, 2);
            let first = tags.first().cloned().unwrap_or_default();
            assert!(
                is_isolated_mark(&first),
                "the mark gave way at {at}: {tags:?}"
            );
            if first == ISOLATED_SIGN {
                signs += 1;
            } else {
                words += 1;
            }
            let chip = painted_at(&mut setup, "pane-tag-2-0")
                .unwrap_or_else(|| panic!("no mark in the header at {at}"));
            let slack = px(0.5);
            assert!(
                chip.left() >= header.left() - slack && chip.right() <= header.right() + slack,
                "{chip:?} in {header:?} at {at}"
            );
            let name = setup.workspace.read_with(setup.cx, |workspace, _| {
                workspace.header_name_bounds(PaneId(2))
            });
            if let Some(name) = name {
                assert!(name.right() <= chip.left() + px(1.), "{at}: over the name");
            }
        }
        // Wide again: the word.
        setup.cx.simulate_resize(size(px(1800.), px(700.)));
        redraw(&mut setup);
        assert_eq!(
            header_words(&mut setup, 2).first().map(String::as_str),
            Some(ISOLATED_TAG),
            "text size {pixels}"
        );
    }
    assert!(signs > 0, "no header was narrow enough for the sign");
    assert!(words > 0, "no header was wide enough for the word");
}

#[gpui::test]
fn a_pane_of_a_server_shows_server_and_isolated_in_its_header_and_row_at_sizes_14_and_20(
    cx: &mut TestAppContext,
) {
    let mut setup = a_server_pane_with_a_long_title(cx);
    for pixels in [14, 20] {
        set_text_size_of(&mut setup, pixels);
        for width in [1800., 1200.] {
            setup.cx.simulate_resize(size(px(width), px(700.)));
            redraw(&mut setup);
            let at = format!("{width} px, text size {pixels}");
            let tags = header_words(&mut setup, 3);
            // "isolated" may stand as its sign where the header is too
            // narrow for the word (owner's decision D9).
            assert_eq!(
                tags.first().map(String::as_str),
                Some(SERVER_TAG),
                "{tags:?} at {at}"
            );
            assert!(
                tags.get(1).is_some_and(|second| is_isolated_mark(second)),
                "{tags:?} at {at}"
            );
            let header = setup.header_bounds(3);
            for chip in ["pane-tag-3-0", "pane-tag-3-1"] {
                let drawn =
                    painted_at(&mut setup, chip).unwrap_or_else(|| panic!("no {chip} at {at}"));
                assert!(
                    drawn.left() >= header.left() - px(0.5)
                        && drawn.right() <= header.right() + px(0.5),
                    "{chip} {drawn:?} in {header:?} at {at}"
                );
            }
            let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
            for chip in ["sidebar-server-3", "sidebar-isolated-3"] {
                let drawn =
                    painted_at(&mut setup, chip).unwrap_or_else(|| panic!("no {chip} at {at}"));
                // Whole at every text size: the width of the sidebar at
                // first follows the text size (186 pixels at 14, 266 at 20).
                assert!(
                    drawn.left() >= sidebar.left() - px(0.5)
                        && drawn.right() <= sidebar.right() + px(0.5),
                    "{chip} {drawn:?} in {sidebar:?} at {at}"
                );
            }
        }
    }
}

#[test]
fn the_gone_panes_of_a_layout_are_those_of_this_machine_that_do_not_run() {
    let mut layout = layout_before_the_restart();
    layout.tree = Some(Node::Split {
        axis: Axis::Row,
        children: vec![
            Node::Pane("pane-3".to_owned()),
            Node::Pane("mimir-0123abcd-5f0c2a9e7b3d".to_owned()),
            Node::Pane("pane-1".to_owned()),
            Node::Pane("pane-2".to_owned()),
        ],
        shares: vec![0.25, 0.25, 0.25, 0.25],
    });
    layout.minimized = vec!["pane-7".to_owned()];
    // A session whose pane went while it was isolated is no pane; one that
    // is a pane says that it was isolated.
    layout.isolated = vec!["pane-9".to_owned(), "pane-3".to_owned()];

    let gone = workspace::gone_after_restart(&layout, &["pane-2".to_owned()]);

    assert_eq!(
        gone,
        [
            workspace::Anew {
                session: "pane-1".to_owned(),
                directory: Some("/home/dev/work".to_owned()),
                isolated: false,
            },
            workspace::Anew {
                session: "pane-3".to_owned(),
                directory: None,
                isolated: true,
            },
            workspace::Anew {
                session: "pane-7".to_owned(),
                directory: None,
                isolated: false,
            },
        ]
    );
}

#[gpui::test]
fn a_pane_gone_with_the_machine_comes_back_in_its_place_and_directory_said_to_be_new(
    cx: &mut TestAppContext,
) {
    let mut setup = open_after_restart(cx, &["pane-2"], layout_before_the_restart(), |_| {});

    // The session that runs is shown as always; the gone one is asked for
    // anew, in the directory of before.
    let asked = setup.core.take();
    assert_eq!(
        sessions_asked_for(&asked),
        [Some("pane-2".to_owned())],
        "{asked:?}"
    );
    assert!(
        asked.contains(&Request::ReopenPane {
            session: "pane-1".to_owned(),
            directory: Some("/home/dev/work".to_owned()),
            columns: 80,
            rows: 24,
            isolated: false,
        }),
        "{asked:?}"
    );
    setup.announce(1);
    setup.announce(2);

    // Pane 2 shows pane-1 again and stands at the left, where it stood.
    assert_eq!(setup.shape(), "[2 1]");
    assert_eq!(
        sessions_shape(&layout_of(&mut setup).tree),
        "[pane-1 pane-2]"
    );
    // It says that it is new, in its header, in the sidebar and in a line
    // that names where it starts; the other pane says nothing of the kind.
    let heading = heading_of(&mut setup, 2).expect("a heading");
    assert!(heading.contains("started anew"), "{heading}");
    assert!(label_of(&mut setup, 2).contains("started anew"));
    assert!(!heading_of(&mut setup, 1)
        .expect("a heading")
        .contains("started anew"));
    let words = restarted_words_of(&mut setup, 2).expect("the line is there");
    assert!(
        words.iter().any(|line| line == "/home/dev/work"),
        "{words:?}"
    );
    assert!(
        words
            .iter()
            .any(|line| line.contains("its output was not kept")),
        "{words:?}"
    );
    assert_eq!(restarted_words_of(&mut setup, 1), None);
    // The directory stays remembered for it.
    assert_eq!(
        layout_of(&mut setup)
            .directories
            .get("pane-1")
            .map(String::as_str),
        Some("/home/dev/work")
    );
    // Nothing went wrong.
    assert_eq!(notice_of(&mut setup), None);

    // Used, it says nothing more about it. It stands at the left: the
    // keyboard goes there.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("l");
    assert!(setup.core.take().contains(&input(2, b"l")));
    assert_eq!(restarted_words_of(&mut setup, 2), None);
    assert!(!heading_of(&mut setup, 2)
        .expect("a heading")
        .contains("started anew"));
}

#[gpui::test]
fn the_line_of_a_pane_started_anew_moves_nothing_of_the_terminal_when_it_goes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_after_restart(cx, &["pane-2"], layout_before_the_restart(), |_| {});
    setup.announce(1);
    setup.announce(2);
    redraw(&mut setup);
    assert!(restarted_words_of(&mut setup, 2).is_some());
    // The two panes stand side by side and are as high as each other: the
    // line takes no row from the terminal of the pane started anew.
    let before = rows_told(&setup, 2).expect("the pane told its size");
    assert_eq!(Some(before), rows_told(&setup, 1));
    // It lies over the lower part of the terminal, inside the pane.
    let pane = setup.pane_bounds(2);
    let line = setup
        .cx
        .debug_bounds("pane-restarted-2")
        .expect("the line is shown");
    assert!(
        (f32::from(line.bottom()) - f32::from(pane.bottom())).abs() <= 1.
            && line.top() > pane.top(),
        "{line:?} in {pane:?}"
    );

    // The first key: the line goes, and the terminal keeps its rows.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.simulate_keystrokes("l");
    redraw(&mut setup);
    assert_eq!(restarted_words_of(&mut setup, 2), None);
    assert!(setup.cx.debug_bounds("pane-restarted-2").is_none());
    assert_eq!(rows_told(&setup, 2), Some(before));
}

#[gpui::test]
fn a_directory_that_is_gone_is_said_and_the_pane_starts_at_home(cx: &mut TestAppContext) {
    let mut setup = open_after_restart(cx, &["pane-2"], layout_before_the_restart(), |core| {
        core.reopen_at_home.set(true)
    });
    setup.announce(1);
    setup.announce(2);

    let words = restarted_words_of(&mut setup, 2).expect("the line is there");
    assert!(
        words.iter().any(|line| line.contains("home directory")),
        "{words:?}"
    );
    // The directory that is gone is named, so that the user knows which.
    assert!(
        words.iter().any(|line| line == "/home/dev/work"),
        "{words:?}"
    );
    assert!(!words
        .iter()
        .any(|line| line.contains("starts in the directory of before")));
}

#[gpui::test]
fn a_pane_that_was_isolated_comes_back_anew_isolated_before_anybody_can_ask(
    cx: &mut TestAppContext,
) {
    let layout = mimir_ui::layout::Layout {
        isolated: vec!["pane-2".to_owned()],
        ..layout_before_the_restart()
    };

    // Nothing runs any more.
    let mut setup = open_after_restart(cx, &[], layout, |_| {});

    // Both are asked for anew, and no pane in a session of its own besides.
    let asked = setup.core.take();
    assert_eq!(sessions_asked_for(&asked), Vec::<Option<String>>::new());
    // The shell of the isolated one is to keep its history in no file
    // (owner's decision D6): the core is told with the request.
    let anew: Vec<(&str, bool)> = asked
        .iter()
        .filter_map(|request| match request {
            Request::ReopenPane {
                session, isolated, ..
            } => Some((session.as_str(), *isolated)),
            _ => None,
        })
        .collect();
    assert_eq!(anew, [("pane-1", false), ("pane-2", true)]);
    // Known from the answer of the core, before the pane is even shown.
    assert_eq!(isolated(&mut setup), [2]);
    setup.announce(1);
    setup.announce(2);
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(setup.shape(), "[1 2]");
    // A new pane after them gets a name no session had.
    // (`split_right` would take the requests away before they are read.)
    setup.cx.dispatch_action(SplitRight);
    setup.announce(3);
    assert!(sessions_asked_for(&setup.core.take()).contains(&Some("pane-3".to_owned())));
}

#[gpui::test]
fn taking_over_says_only_what_is_not_zero_in_the_singular_or_plural(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // One profile taken over; the fake core counts one known and two that
    // are no profiles. Of the known hosts one line without an entry, and
    // nothing else.
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    *setup.core.old_known_hosts.borrow_mut() = Some(Response::KnownHostsImported {
        taken: Vec::new(),
        taken_hashed: 0,
        known: 0,
        conflicts: Vec::new(),
        conflicts_hashed: 0,
        markers: 0,
        skipped: 1,
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    press(&mut setup, "ssh-import");

    let said = notice_of(&mut setup).expect("the user is told");
    assert_eq!(
        said,
        "From the old Mimir: 1 profile taken over, 1 profile here already, \
         2 profiles not usable. Known hosts of the old Mimir: 1 line without a usable entry."
    );
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_closed_pane_lets_go_of_its_view_and_terminal(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .pane_view(PaneId(2))
            .expect("the pane exists")
            .downgrade()
    });
    setup.event(Event::PaneExited {
        pane: PaneId(2),
        exit: Exit::Code(0),
    });
    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(setup.shape(), "1");
    setup.cx.run_until_parked();
    assert!(
        view.upgrade().is_none(),
        "nothing holds the view of a closed pane"
    );
}
