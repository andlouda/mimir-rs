//! The corner of the strip at the top of the window, as the window acts
//! (`docs/SPEC.md`, "Fensterleiste und Tabs der Agenten", "Die Ecke"): it is
//! as wide as the sidebar and follows its edge; without the sidebar it is the
//! mark alone, and what only the sidebar showed stays in sight; the sidebar
//! goes and comes back by key, by click and by tool; which Mimir this is
//! stands there at all times.
//!
//! What is decided without a window (how wide, at what size the mark, what
//! gives way) is in `corner.rs`; the tabs of the agents are in
//! `workspace_agent_tabs.rs`, the bar of the window in
//! `workspace_window_bar.rs`.
//!
//! The fake core and the helpers are shared with the other `workspace_*.rs`
//! programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");
include!("support/strip.rs");

/// Where the corner was painted: with the sidebar all of it, without the
/// sidebar the square of the mark.
fn corner_of(setup: &mut Setup) -> Bounds<Pixels> {
    painted_at(setup, "corner").expect("the corner is there")
}

/// Something of the corner that has to be there.
fn part(setup: &mut Setup, name: &str) -> Bounds<Pixels> {
    painted_at(setup, name).unwrap_or_else(|| panic!("{name} was not painted"))
}

/// A click of the left button in the middle of something painted.
fn click(setup: &mut Setup, name: &str) {
    let at = part(setup, name).center();
    setup.cx.simulate_click(at, Modifiers::none());
    setup.cx.run_until_parked();
}

/// Puts the sidebar away, or brings it back, the way the key does.
fn toggle_sidebar(setup: &mut Setup) {
    setup.cx.dispatch_action(ToggleSidebar);
    setup.cx.run_until_parked();
}

/// Drags the edge of the sidebar this far to the right.
fn drag_sidebar_by(setup: &mut Setup, by: f32) {
    let edge = sidebar_edge(setup);
    let to = point(edge.x + px(by), edge.y);
    setup.press(edge);
    setup.drag_to(to);
    setup.release(to);
    setup.cx.run_until_parked();
}

/// The instance "dev", driven by a test.
fn dev_under_test() -> Framing {
    Framing {
        title: Some("[dev] Mimir (test mode)".to_owned()),
        instance: Some("dev".to_owned()),
        test_mode: true,
        ..Framing::default()
    }
}

/// Fails if the corner has another width than the sidebar, does not follow
/// the edge the user drags, or if the tabs begin anywhere but right of it:
/// the tabs stand over the panes alone.
#[gpui::test]
fn the_corner_is_as_wide_as_the_sidebar_and_follows_its_dragged_edge(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // A workspace nobody told how its window is framed has no strip, and so
    // no corner.
    assert!(painted_at(&mut setup, "corner").is_none());
    framed(&mut setup);
    agents(&mut setup, vec![hooked_in(1, AgentState::Working)]);

    let strip = strip(&mut setup);
    let corner = corner_of(&mut setup);
    assert_eq!(corner.left(), px(0.));
    assert_eq!(corner.top(), strip.top());
    assert!(
        near(corner.right(), sidebar_width(&mut setup)),
        "{corner:?}"
    );
    // The mark and the name stand in it, the control at its end.
    let logo = part(&mut setup, "corner-logo");
    let word = part(&mut setup, "corner-word");
    let toggle = part(&mut setup, "corner-toggle");
    assert!(logo.left() >= corner.left() && logo.right() <= word.left());
    assert!(word.right() <= toggle.left(), "{word:?} {toggle:?}");
    assert!(toggle.right() <= corner.right() && toggle.right() >= corner.right() - px(2.));
    // The user's own Mimir at work says nothing more of itself.
    assert!(painted_at(&mut setup, "corner-identity").is_none());
    // The first tab begins right of the corner, over the panes.
    let slot = slot_of(&mut setup, 1).expect("a slot");
    assert!(slot.left() >= corner.right(), "{slot:?}");
    assert!(slot.left() - corner.right() <= px(theme::PAD + 1.));

    // The edge of the sidebar is dragged: the corner follows it.
    drag_sidebar_by(&mut setup, 60.);
    let wider = corner_of(&mut setup);
    assert!(
        near(wider.size.width, corner.size.width + px(60.)),
        "{wider:?}"
    );
    assert!(near(wider.right(), sidebar_width(&mut setup)));
    let slot = slot_of(&mut setup, 1).expect("a slot");
    assert!(slot.left() >= wider.right(), "{slot:?}");

    drag_sidebar_by(&mut setup, -100.);
    let narrower = corner_of(&mut setup);
    assert!(narrower.size.width < corner.size.width, "{narrower:?}");
    assert!(near(narrower.right(), sidebar_width(&mut setup)));
    let toggle = part(&mut setup, "corner-toggle");
    assert!(
        toggle.right() <= narrower.right(),
        "the control stays in it"
    );
}

/// Fails if the corner without the sidebar is anything but a square of the
/// height of the row with the mark alone, or if the tabs do not start right
/// after it.
#[gpui::test]
fn without_the_sidebar_the_corner_is_a_square_with_the_mark_alone(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    agents(&mut setup, vec![hooked_in(1, AgentState::Working)]);

    toggle_sidebar(&mut setup);

    assert!(!sidebar_shown_now(&mut setup));
    let strip = strip(&mut setup);
    let corner = corner_of(&mut setup);
    assert_eq!(corner.origin, strip.origin);
    assert_eq!(corner.size.width, strip.size.height, "a square");
    // As high as the row, but for the hairline under the strip.
    assert!(corner.size.height <= strip.size.height);
    assert!(corner.size.height >= strip.size.height - px(1.));
    let logo = part(&mut setup, "corner-logo");
    assert!(logo.left() >= corner.left() && logo.right() <= corner.right());
    assert!(logo.top() >= corner.top() && logo.bottom() <= corner.bottom());
    // Nothing else: no name, no control, and while nobody waits no lamp.
    for gone in [
        "corner-word",
        "corner-toggle",
        "corner-identity",
        "corner-lamp",
    ] {
        assert!(painted_at(&mut setup, gone).is_none(), "{gone}");
    }
    // The tabs start right after it, and the panes have the room of the
    // sidebar.
    let slot = slot_of(&mut setup, 1).expect("a slot");
    assert!(slot.left() >= corner.right(), "{slot:?}");
    assert!(slot.left() - corner.right() <= px(theme::PAD + 1.));
    assert_eq!(setup.pane_bounds(1).left(), px(0.));
}

/// Fails if one of the three ways does not put the sidebar away or bring it
/// back, if the corner does not show which of the two holds, or if a click
/// takes the keyboard from the pane.
#[gpui::test]
fn the_sidebar_goes_and_comes_back_by_key_by_click_and_by_tool(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    assert!(pane_has_keyboard(&mut setup, 2));
    let with_sidebar = corner_of(&mut setup);
    // Without the sidebar the corner has no control: the mark is it.
    let folded = |setup: &mut Setup| painted_at(setup, "corner-toggle").is_none();
    assert!(!folded(&mut setup));

    // The key.
    setup.cx.simulate_keystrokes("ctrl-shift-b");
    setup.cx.run_until_parked();
    assert!(!sidebar_shown_now(&mut setup));
    assert!(folded(&mut setup));
    setup.cx.simulate_keystrokes("ctrl-shift-b");
    setup.cx.run_until_parked();
    assert!(sidebar_shown_now(&mut setup));
    assert_eq!(corner_of(&mut setup), with_sidebar);

    // The click: the control puts it away, the mark brings it back.
    click(&mut setup, "corner-toggle");
    assert!(!sidebar_shown_now(&mut setup), "the control puts it away");
    assert!(folded(&mut setup));
    assert_eq!(setup.pane_bounds(1).left(), px(0.));
    click(&mut setup, "corner");
    assert!(sidebar_shown_now(&mut setup), "the mark brings it back");
    assert_eq!(corner_of(&mut setup), with_sidebar);
    // The keyboard stayed in the pane through both clicks.
    assert!(pane_has_keyboard(&mut setup, 2), "the keyboard stayed");
    assert_eq!(setup.active(), Some(PaneId(2)));

    // The tool.
    assert_eq!(
        carry(&mut setup, Tool::HideSidebar {}),
        Ok(Carried::Changed(Change::SidebarHidden {}))
    );
    assert!(folded(&mut setup));
    assert_eq!(
        carry(&mut setup, Tool::ShowSidebar {}),
        Ok(Carried::Changed(Change::SidebarShown {}))
    );
    assert_eq!(corner_of(&mut setup), with_sidebar);

    // The other buttons do nothing on the control.
    let toggle = part(&mut setup, "corner-toggle").center();
    for button in [MouseButton::Middle, MouseButton::Right] {
        setup
            .cx
            .simulate_mouse_down(toggle, button, Modifiers::none());
        setup
            .cx
            .simulate_mouse_up(toggle, button, Modifiers::none());
        setup.cx.run_until_parked();
    }
    assert!(sidebar_shown_now(&mut setup));
}

/// Fails if the name of an instance or the word for a run a test drives is
/// missing from the corner in either state or under either bar, if they
/// are not filled, or if the word for a test is cut in a narrow corner: a
/// Mimir for tests must never look like the user's own.
#[gpui::test]
fn which_mimir_this_is_stands_in_the_corner_with_the_sidebar_and_without_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    framed_as(&mut setup, dev_under_test());
    agents(&mut setup, vec![hooked_in(1, AgentState::Working)]);
    let both = ["corner-instance", "corner-test"];

    // With the sidebar, under the system's bar: Mimir cannot know whether
    // that bar is seen, so the plates stand here too.
    let logo = part(&mut setup, "corner-logo");
    let toggle = part(&mut setup, "corner-toggle");
    for plate in both {
        let at = part(&mut setup, plate);
        assert!(at.left() >= logo.right(), "{plate}: {at:?}");
        assert!(at.right() <= toggle.left(), "{plate}: {at:?}");
        assert!(
            fills_in(&mut setup, at).contains(&colour(theme::TEXT)),
            "{plate} is filled"
        );
    }
    let name = part(&mut setup, "corner-instance");
    let test = part(&mut setup, "corner-test");
    assert!(name.right() <= test.left(), "{name:?} {test:?}");
    let whole = test.size.width;

    // Where Mimir draws the bar they stand there as well.
    own_bar(&mut setup);
    for plate in both {
        assert!(painted_at(&mut setup, plate).is_some(), "{plate}");
    }

    // In the narrowest corner the name of the program has given way, and
    // the word for a test is as wide as it was: never cut.
    drag_sidebar_by(&mut setup, -150.);
    assert!(painted_at(&mut setup, "corner-word").is_none());
    let toggle = part(&mut setup, "corner-toggle");
    let test = part(&mut setup, "corner-test");
    assert!(near(test.size.width, whole), "{test:?}");
    assert!(
        test.right() <= toggle.left() + px(0.5),
        "{test:?} {toggle:?}"
    );
    let name = part(&mut setup, "corner-instance");
    assert!(name.right() <= test.left(), "{name:?} {test:?}");

    // Without the sidebar: both whole, behind the mark, before the first
    // tab, and filled.
    toggle_sidebar(&mut setup);
    let corner = corner_of(&mut setup);
    let first = slot_of(&mut setup, 1).expect("a slot");
    let name = part(&mut setup, "corner-instance");
    let test = part(&mut setup, "corner-test");
    assert!(name.left() >= corner.right(), "{name:?}");
    assert!(name.right() <= test.left(), "{name:?} {test:?}");
    assert!(test.right() <= first.left(), "{test:?} {first:?}");
    assert!(near(test.size.width, whole), "{test:?}");
    for plate in [name, test] {
        assert!(fills_in(&mut setup, plate).contains(&colour(theme::TEXT)));
    }
}

/// Fails if a pane without an agent stands nowhere while the sidebar is
/// away, or loses there what marks it: isolated, an AI that runs commands
/// unasked, minimised. And if such a pane keeps a tab once the sidebar is
/// back: with the sidebar a tab is an agent.
#[gpui::test]
fn without_the_sidebar_every_pane_has_a_tab_with_its_marks(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    framed(&mut setup);
    agents(&mut setup, vec![hooked_in(1, AgentState::Working)]);
    assert_eq!(tabs(&mut setup), [1], "with the sidebar: the agents");

    toggle_sidebar(&mut setup);

    assert_eq!(tabs(&mut setup), [1, 2, 3], "without it: every pane");
    for pane in 1..=3 {
        assert!(slot_of(&mut setup, pane).is_some(), "pane {pane}");
    }
    // A pane without an agent has no state to mark; its digit is the one
    // of the sidebar.
    let shell = tab_of(&mut setup, 2);
    assert_eq!(shell.row.agent, None);
    assert_eq!(shell.row.state, None);
    assert_eq!(shell.row.digit, Some(2));

    // An AI runs commands unasked in pane 3; pane 2 is isolated.
    gate_says(
        &mut setup,
        &[3],
        mimir_core::access::DeveloperMode::default(),
    );
    assert!(painted_at(&mut setup, "agent-tab-unasked-3").is_some());
    assert!(painted_at(&mut setup, "agent-tab-unasked-2").is_none());
    isolate(&mut setup, 2);
    assert!(painted_at(&mut setup, "agent-tab-isolated-2").is_some());
    assert!(painted_at(&mut setup, "agent-tab-isolated-3").is_none());

    // Pane 3 is put away: it stands in no pane any more, and in its tab.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(3)));
    setup.cx.dispatch_action(MinimizePane);
    setup.cx.run_until_parked();
    assert_eq!(minimised(&mut setup), [3]);
    assert!(tab_of(&mut setup, 3).row.minimized);
    assert!(painted_at(&mut setup, "agent-tab-minimized-3").is_some());
    assert!(painted_at(&mut setup, "agent-tab-unasked-3").is_some());
    // A click on the tab brings it back, as its line in the sidebar did.
    rest(&mut setup);
    let third = slot_of(&mut setup, 3).expect("a slot").center();
    setup.cx.simulate_click(third, Modifiers::none());
    setup.cx.run_until_parked();
    assert_eq!(minimised(&mut setup), Vec::<u64>::new());
    assert_eq!(setup.active(), Some(PaneId(3)));

    // The sidebar is back and lists them: a tab is an agent again.
    toggle_sidebar(&mut setup);
    assert_eq!(tabs(&mut setup), [1]);
    assert!(slot_of(&mut setup, 2).is_none());
}

/// Fails if the lamp of the sidebar is lost with the sidebar: while somebody
/// waits it stands behind the mark, lit, and leads to the inbox. And if it
/// stands there with the sidebar (twice), or while nobody waits.
#[gpui::test]
fn without_the_sidebar_its_lamp_stands_behind_the_mark_and_leads_to_the_inbox(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Waiting),
            hooked_in(2, AgentState::Working),
        ],
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 1);
    // With the sidebar its own lamp says it.
    assert!(painted_at(&mut setup, "corner-lamp").is_none());

    toggle_sidebar(&mut setup);

    let corner = corner_of(&mut setup);
    let lamp = part(&mut setup, "corner-lamp");
    let first = slot_of(&mut setup, 1).expect("a slot");
    assert!(lamp.left() >= corner.right(), "{lamp:?}");
    assert!(lamp.right() <= first.left(), "{lamp:?} {first:?}");
    assert!(
        fills_in(&mut setup, lamp).contains(&colour(theme::WAITING)),
        "the lamp is lit"
    );
    assert!(!inbox_shown(&mut setup));

    setup.cx.simulate_click(lamp.center(), Modifiers::none());
    setup.cx.run_until_parked();
    assert!(inbox_shown(&mut setup), "the lamp leads to the inbox");
    assert!(!sidebar_shown_now(&mut setup), "and to nothing else");

    // Nobody waits any more: the mark stands alone again.
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Working),
            hooked_in(2, AgentState::Working),
        ],
    );
    assert!(painted_at(&mut setup, "corner-lamp").is_none());
}

/// Fails if a sidebar that is wider than a window made narrower since takes
/// the room of the tabs with its corner: who waits would be out of sight.
#[gpui::test]
fn the_corner_leaves_who_waits_a_slot_in_a_window_too_narrow_for_the_sidebar(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    own_bar(&mut setup);
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Waiting),
            hooked_in(2, AgentState::Working),
        ],
    );
    // Pane 2 is put away, so that the one pane left is not made narrow
    // beyond use below; its agent keeps its tab.
    setup.cx.dispatch_action(MinimizePane);
    setup.cx.run_until_parked();
    assert_eq!(minimised(&mut setup), [2]);
    assert_eq!(tabs(&mut setup), [1, 2]);
    // The user made the sidebar wide in a wide window ...
    setup.cx.simulate_resize(size(px(1600.), px(600.)));
    setup.cx.run_until_parked();
    let before = sidebar_width(&mut setup);
    drag_sidebar_by(&mut setup, 480. - f32::from(before));
    let sidebar = sidebar_width(&mut setup);
    assert!(near(sidebar, px(480.)), "{sidebar:?}");
    assert!(near(corner_of(&mut setup).right(), sidebar));

    // ... and the window is narrow now: as wide as the sidebar the corner
    // would leave the tabs less than one slot.
    setup.cx.simulate_resize(size(px(640.), px(480.)));
    setup.cx.run_until_parked();

    let strip = strip(&mut setup);
    let corner = corner_of(&mut setup);
    assert!(corner.size.width < sidebar, "{corner:?}");
    assert!(corner.size.width >= strip.size.height, "{corner:?}");
    let lit = slot_of(&mut setup, 1).expect("who waits keeps a slot");
    assert!(slot_of(&mut setup, 2).is_none(), "the other is counted");
    let more = part(&mut setup, "agent-tabs-more");
    let minimise = part(&mut setup, "window-minimise");
    assert!(lit.left() >= corner.right(), "{lit:?}");
    assert!(lit.right() <= more.left() + px(0.5), "{lit:?} {more:?}");
    assert!(more.right() <= minimise.left() + px(0.5), "{more:?}");
    assert!(
        fills_in(&mut setup, lit).contains(&colour(theme::WAITING)),
        "and it is lit"
    );
}

/// Fails if the mark and the name stand twice, in the corner and in the
/// first row of the sidebar under it, or if that row loses its place, its
/// height or the way to a new folder.
#[gpui::test]
fn the_first_row_of_the_sidebar_leaves_the_mark_and_the_name_to_the_corner(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    // Without a strip the first row of the sidebar has them.
    assert!(painted_at(&mut setup, "sidebar-logo").is_some());
    let row_before = part(&mut setup, "sidebar-brand");
    let lamp_before = part(&mut setup, "sidebar-lamp");

    framed(&mut setup);

    assert!(
        painted_at(&mut setup, "sidebar-logo").is_none(),
        "not twice"
    );
    let strip = strip(&mut setup);
    let corner = corner_of(&mut setup);
    let logo = part(&mut setup, "corner-logo");
    assert!(logo.left() >= corner.left() && logo.right() <= corner.right());
    assert!(painted_at(&mut setup, "corner-word").is_some());
    // The row keeps its place under the strip and its height, and the lamp
    // stays right under it.
    let row = part(&mut setup, "sidebar-brand");
    assert_eq!(row.size, row_before.size);
    assert!(near(row.top(), strip.bottom()), "{row:?}");
    let lamp = part(&mut setup, "sidebar-lamp");
    assert_eq!(lamp.size, lamp_before.size);
    assert!(near(lamp.top(), row.bottom()), "{lamp:?}");
    // The way to a new folder is still in it.
    let new_folder = part(&mut setup, "sidebar-new-folder");
    assert!(new_folder.left() >= row.left() && new_folder.right() <= row.right());
    assert!(new_folder.top() >= row.top() && new_folder.bottom() <= row.bottom());
}

/// Fails if the mark is drawn at a size between the whole parts of its
/// picture, follows the text size, or leaves its row; and if the corner
/// loses the edge of the sidebar at another text size.
#[gpui::test]
fn the_mark_is_drawn_sharp_at_every_text_size_and_the_corner_follows_the_sidebar(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    let factor = setup.cx.update(|window, _| window.scale_factor());
    let mut sides = Vec::new();
    for pixels in [12, 14, 16, 18, 20] {
        set_text_size_of(&mut setup, pixels);
        let strip = strip(&mut setup);
        let corner = corner_of(&mut setup);
        let logo = part(&mut setup, "corner-logo");
        assert_eq!(logo.size.width, logo.size.height, "{pixels}: a square");
        // A whole part of the 64 pixels of the picture, on the screen.
        let on_screen = f32::from(logo.size.width) * factor;
        assert!(
            [16., 32., 64.].contains(&on_screen),
            "{pixels}: {on_screen} pixels of the screen"
        );
        assert!(logo.top() >= strip.top() + px(1.), "{pixels}: {logo:?}");
        assert!(logo.bottom() <= strip.bottom() - px(1.), "{pixels}");
        assert!(
            near(corner.right(), sidebar_width(&mut setup)),
            "{pixels}: {corner:?}"
        );
        sides.push(logo.size.width);
    }
    // The same at every size: it follows the row, not the text.
    assert!(sides.iter().all(|side| *side == sides[0]), "{sides:?}");
}

/// Fails if a sidebar that was put away is back after a restart, if the
/// corner does not show it from the first picture on, or if a click on the
/// corner is not kept with the layout.
#[gpui::test]
fn a_sidebar_put_away_stays_away_over_a_restart_and_a_click_is_kept(cx: &mut TestAppContext) {
    // What the last run left: the sidebar put away, 140 pixels wide, and
    // pane 3 minimised.
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2", "pane-3"], saved_layout());
    for pane in 1..=3 {
        setup.announce(pane);
    }
    framed(&mut setup);

    assert!(!sidebar_shown_now(&mut setup));
    let strip = strip(&mut setup);
    let corner = corner_of(&mut setup);
    assert_eq!(corner.size.width, strip.size.height, "the mark alone");
    assert!(painted_at(&mut setup, "corner-toggle").is_none());
    // Every pane has its tab from the start, the minimised one too.
    assert_eq!(minimised(&mut setup), [3]);
    assert_eq!(tabs(&mut setup), [1, 2, 3]);
    assert!(!layout_of(&mut setup).sidebar_shown);

    click(&mut setup, "corner");

    assert!(sidebar_shown_now(&mut setup));
    assert!(layout_of(&mut setup).sidebar_shown, "kept with the layout");
    let corner = corner_of(&mut setup);
    assert!(near(corner.size.width, px(140.)), "{corner:?}");
    assert!(near(corner.right(), sidebar_width(&mut setup)));
    assert_eq!(tabs(&mut setup), Vec::<u64>::new(), "no agent runs");

    click(&mut setup, "corner-toggle");
    assert!(!layout_of(&mut setup).sidebar_shown, "kept as well");
}

/// Fails if the corner does not take hold of the window where Mimir draws
/// its bar, does so under the system's bar, or if its control or its mark
/// move the window instead of doing what they are there for.
#[gpui::test]
fn the_corner_takes_hold_of_the_window_and_its_controls_do_not(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    let asked = recording(&mut setup);
    let said = |asked: &Asked| std::mem::take(&mut *asked.0.borrow_mut());
    // Between the name and the control the corner is free.
    let free_part = |setup: &mut Setup| {
        let word = part(setup, "corner-word");
        let toggle = part(setup, "corner-toggle");
        assert!(word.right() + px(8.) < toggle.left(), "{word:?} {toggle:?}");
        point((word.right() + toggle.left()) / 2., toggle.center().y)
    };
    let a_little = point(px(6.), px(0.));

    // Under the system's bar the corner asks nothing of the window.
    let free = free_part(&mut setup);
    setup.press(free);
    setup.drag_to(free + a_little);
    setup.release(free + a_little);
    assert_eq!(said(&asked), Vec::<String>::new());

    own_bar(&mut setup);
    // Held and moved, the window follows.
    let free = free_part(&mut setup);
    setup.press(free);
    setup.drag_to(free + a_little);
    assert_eq!(said(&asked), ["move"]);
    setup.release(free + a_little);
    // The second press of a double click maximises.
    setup.cx.simulate_event(MouseDownEvent {
        position: free,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    assert_eq!(said(&asked), ["zoom"]);
    setup.release(free);
    // The right button: the window system's menu.
    setup
        .cx
        .simulate_mouse_down(free, MouseButton::Right, Modifiers::none());
    assert_eq!(said(&asked), ["menu"]);
    setup
        .cx
        .simulate_mouse_up(free, MouseButton::Right, Modifiers::none());

    // The control is a control: held and moved, the window stays where it
    // is; let go, the sidebar goes.
    let nearby = point(px(3.), px(0.));
    let toggle = part(&mut setup, "corner-toggle").center();
    setup.press(toggle);
    setup.drag_to(toggle + nearby);
    assert_eq!(said(&asked), Vec::<String>::new(), "the control");
    setup.release(toggle + nearby);
    setup.cx.run_until_parked();
    assert!(!sidebar_shown_now(&mut setup));

    // So is the mark while the sidebar is away.
    let mark = corner_of(&mut setup).center();
    setup.press(mark);
    setup.drag_to(mark + nearby);
    assert_eq!(said(&asked), Vec::<String>::new(), "the mark");
    setup.release(mark + nearby);
    setup.cx.run_until_parked();
    assert!(sidebar_shown_now(&mut setup));
}

/// Fails if the corner paints an area at rest where the window is drawn in
/// software, with the sidebar or without it: every painted area costs time
/// at each key press there. The mark under the pointer is raised: it is a
/// control then.
#[gpui::test]
fn at_rest_the_corner_fills_nothing_with_the_sidebar_or_without_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.update(|_, cx| {
        cx.set_global(mimir_ui::terminal::Drawing {
            fill_background: false,
        })
    });
    framed(&mut setup);
    // The pointer rests in a pane, not on the strip.
    let in_a_pane = setup.pane_bounds(2).center();
    setup.move_to(in_a_pane);
    redraw(&mut setup);

    let corner = corner_of(&mut setup);
    let fills = fills_in(&mut setup, corner);
    assert!(fills.is_empty(), "with the sidebar: {fills:?}");

    toggle_sidebar(&mut setup);
    let in_a_pane = setup.pane_bounds(2).center();
    setup.move_to(in_a_pane);
    redraw(&mut setup);

    let corner = corner_of(&mut setup);
    let fills = fills_in(&mut setup, corner);
    assert!(fills.is_empty(), "without it: {fills:?}");

    setup.move_to(corner.center());
    redraw(&mut setup);
    let fills = fills_in(&mut setup, corner);
    assert!(
        fills.contains(&colour(theme::SURFACE_RAISED)),
        "under the pointer: {fills:?}"
    );
}
