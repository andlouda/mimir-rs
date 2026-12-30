//! The edge of the sidebar in the whole window moves when the user drags it,
//! and not for anything that happens in a pane (`docs/SPEC.md`, "Sidebar",
//! "Breite"; the owner's report of 30 December 2026: "wenn claude code laeuft
//! dann aendert sich dei groess von der sidebar"). How the lines hold their
//! marks is in `sidebar_width.rs`.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

/// The gate says that a seal holds these panes back until the vault is open.
fn held_back(setup: &mut Setup, panes: &[u64]) {
    let state = mimir_ui::ai_page::AiState {
        withheld_panes: panes.iter().copied().collect(),
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    redraw(setup);
}

/// The mark is painted, and whole inside the sidebar.
fn whole_in_the_sidebar(setup: &mut Setup, mark: &str, at: &str) {
    let sidebar = painted_at(setup, "sidebar").expect("the sidebar");
    let chip = painted_at(setup, mark).unwrap_or_else(|| panic!("no {mark} at {at}"));
    assert!(
        chip.left() >= sidebar.left() - px(0.5) && chip.right() <= sidebar.right() + px(0.5),
        "{mark} {chip:?} in {sidebar:?} at {at}"
    );
}

/// Everything that puts a mark that never gives way, or an agent, into a line
/// of the sidebar, one after the other; the edge is where it was after each.
fn the_edge_stays_through_all_of_it(setup: &mut Setup, at: &str) {
    use mimir_core::access::DeveloperMode;
    let before = sidebar_width(setup);

    // Claude Code starts in both panes.
    with_agents(setup, &[1, 2]);
    redraw(setup);
    assert_eq!(sidebar_width(setup), before, "Claude Code, {at}");

    // An AI may run simple commands unasked in pane 1.
    gate_says(setup, &[1], DeveloperMode::default());
    redraw(setup);
    whole_in_the_sidebar(setup, "sidebar-simple-1", at);
    assert_eq!(sidebar_width(setup), before, "unasked, {at}");

    // A seal holds pane 1 back. The mark had its room before, and was not
    // painted.
    held_back(setup, &[1]);
    whole_in_the_sidebar(setup, "sidebar-withheld-1", at);
    assert_eq!(sidebar_width(setup), before, "held back, {at}");
    held_back(setup, &[]);
    assert!(painted_at(setup, "sidebar-withheld-1").is_none());
    assert_eq!(sidebar_width(setup), before, "let go, {at}");

    // The user isolates the active pane.
    setup.cx.dispatch_action(ToggleIsolation);
    redraw(setup);
    assert_eq!(isolated(setup), [2]);
    whole_in_the_sidebar(setup, "sidebar-isolated-2", at);
    assert_eq!(sidebar_width(setup), before, "isolated, {at}");

    // And the agents end.
    with_agents(setup, &[]);
    redraw(setup);
    assert_eq!(sidebar_width(setup), before, "the agents ended, {at}");
}

#[gpui::test]
fn nothing_in_a_pane_moves_the_edge_the_sidebar_has_at_first(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    the_edge_stays_through_all_of_it(&mut setup, "the width at first");
}

#[gpui::test]
fn nothing_in_a_pane_moves_an_edge_the_user_dragged_as_far_left_as_it_goes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let edge = sidebar_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(px(0.), edge.y));
    setup.release(point(px(0.), edge.y));
    redraw(&mut setup);
    assert!(near(
        sidebar_width(&mut setup),
        px(mimir_ui::sidebar::least_width())
    ));
    the_edge_stays_through_all_of_it(&mut setup, "the least width");
}

#[gpui::test]
fn a_server_that_opens_moves_no_edge_at_text_sizes_14_and_20(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.simulate_resize(size(px(1600.), px(700.)));
    set_text_size_of(&mut setup, 20);
    redraw(&mut setup);
    let before = sidebar_width(&mut setup);
    connect_to(&mut setup, mail_server());
    redraw(&mut setup);
    assert_eq!(sidebar_width(&mut setup), before);
    for mark in ["sidebar-server-3", "sidebar-isolated-3"] {
        whole_in_the_sidebar(&mut setup, mark, "text size 20");
    }
    set_text_size_of(&mut setup, 14);
    redraw(&mut setup);
    assert!(near(sidebar_width(&mut setup), px(first_width(14))));
    for mark in ["sidebar-server-3", "sidebar-isolated-3"] {
        whole_in_the_sidebar(&mut setup, mark, "text size 14");
    }
}

/// A width the user made comes back after a restart exactly, also beside a
/// pane that is isolated, and what is kept again is that width.
#[gpui::test]
fn a_dragged_width_comes_back_exactly_beside_an_isolated_pane(cx: &mut TestAppContext) {
    let layout = mimir_ui::layout::Layout {
        sidebar_width: 131.,
        isolated: vec!["pane-2".to_owned()],
        ..layout_before_the_restart()
    };
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2"], layout);
    setup.announce(1);
    setup.announce(2);
    redraw(&mut setup);
    assert_eq!(isolated(&mut setup), [2]);
    whole_in_the_sidebar(&mut setup, "sidebar-isolated-2", "131 px");
    let painted = painted_at(&mut setup, "sidebar").expect("the sidebar");
    assert!(near(painted.size.width, px(131.)), "{painted:?}");
    assert_eq!(layout_of(&mut setup).sidebar_width, 131.);
}

/// Found on 30 December 2026: at 640 pixels and the largest text the mark of a
/// pane held back made the sidebar 417 pixels wide, and the page beside it lost
/// its way back. The page keeps the room it has without the mark.
#[gpui::test]
fn in_a_narrow_window_with_the_largest_text_a_mark_takes_no_room_from_the_page(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.cx.simulate_resize(size(px(640.), px(700.)));
    set_text_size_of(&mut setup, 20);
    redraw(&mut setup);
    held_back(&mut setup, &[1, 2]);
    let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
    assert!(near(sidebar.size.width, px(first_width(20))), "{sidebar:?}");
    for mark in ["sidebar-withheld-1", "sidebar-withheld-2"] {
        whole_in_the_sidebar(&mut setup, mark, "640 px, text size 20");
    }
}

/// The production change this fails for: Escape putting the width back as a
/// number. The sidebar then counts as dragged and no longer follows the size
/// of the text.
#[gpui::test]
fn escape_leaves_an_edge_nobody_dragged_as_one_nobody_dragged(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.simulate_resize(size(px(1600.), px(700.)));
    redraw(&mut setup);
    let before = sidebar_width(&mut setup);
    let edge = sidebar_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x + px(60.), edge.y));
    redraw(&mut setup);
    assert!(near(sidebar_width(&mut setup), before + px(60.)));
    setup.cx.simulate_keystrokes("escape");
    setup.release(point(edge.x + px(60.), edge.y));
    redraw(&mut setup);
    assert_eq!(sidebar_width(&mut setup), before);
    set_text_size_of(&mut setup, 20);
    redraw(&mut setup);
    assert!(near(sidebar_width(&mut setup), before * (20. / 14.)));

    // One the user had chosen goes back to that width, and stays theirs.
    set_text_size_of(&mut setup, 14);
    redraw(&mut setup);
    let edge = sidebar_edge(&mut setup);
    let chosen = point(edge.x + px(30.), edge.y);
    setup.press(edge);
    setup.drag_to(chosen);
    setup.release(chosen);
    redraw(&mut setup);
    setup.press(chosen);
    setup.drag_to(point(edge.x + px(90.), edge.y));
    setup.cx.simulate_keystrokes("escape");
    setup.release(point(edge.x + px(90.), edge.y));
    redraw(&mut setup);
    assert!(near(sidebar_width(&mut setup), before + px(30.)));
    set_text_size_of(&mut setup, 20);
    redraw(&mut setup);
    assert!(near(sidebar_width(&mut setup), before + px(30.)));
}
