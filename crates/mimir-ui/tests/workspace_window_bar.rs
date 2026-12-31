//! The bar of the window where Mimir draws it, as the window acts
//! (`docs/SPEC.md`, "Fensterleiste und Tabs der Agenten"): the controls at
//! the end of the strip, the edges, the way the window closes, the ground of
//! the window, its title, and the choice on the page Settings.
//!
//! What is decided without a window (what the window system is asked for,
//! why the bar is whose it is) is in `window_bar.rs`; the tabs of the agents
//! are in `workspace_agent_tabs.rs`.
//!
//! The fake core and the helpers are shared with the other `workspace_*.rs`
//! programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");
include!("support/strip.rs");

/// Fails if the strip shows controls, takes hold of the window or frames it
/// while the system draws the bar (they would be there twice), or if the
/// tabs are gone with the controls.
#[gpui::test]
fn under_the_systems_bar_the_strip_shows_the_tabs_and_nothing_of_the_window(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    agents(&mut setup, vec![hooked_in(1, AgentState::Waiting)]);
    assert!(slot_of(&mut setup, 1).is_some());
    for part in [
        "window-minimise",
        "window-maximise",
        "window-close",
        "window-drag-room",
        "window-grip-top",
        "window-grip-bottom-right",
        "window-frame-left",
    ] {
        assert!(painted_at(&mut setup, part).is_none(), "{part}");
    }

    own_bar(&mut setup);

    for part in [
        "window-minimise",
        "window-maximise",
        "window-close",
        "window-drag-room",
        "window-grip-top",
        "window-grip-bottom",
        "window-grip-left",
        "window-grip-right",
        "window-grip-top-left",
        "window-grip-top-right",
        "window-grip-bottom-left",
        "window-grip-bottom-right",
        "window-frame-top",
        "window-frame-bottom",
        "window-frame-left",
        "window-frame-right",
    ] {
        assert!(painted_at(&mut setup, part).is_some(), "{part}");
    }
    assert!(slot_of(&mut setup, 1).is_some());
    // The controls stand at the end, close last.
    let close = painted_at(&mut setup, "window-close").expect("close");
    let width = setup.cx.update(|window, _| window.viewport_size().width);
    assert_eq!(close.right(), width);

    // A window held on every edge has neither frame nor grip.
    own_bar_tiled(&mut setup, Tiling::tiled());
    assert!(painted_at(&mut setup, "window-grip-top").is_none());
    assert!(painted_at(&mut setup, "window-frame-top").is_none());
    assert!(painted_at(&mut setup, "window-close").is_some());

    // And when the window system takes the bar back, the strip follows.
    let window = setup.cx.update(|window, _| window.window_handle());
    setup
        .cx
        .simulate_window_decorations_change(window, Decorations::Server);
    setup.cx.run_until_parked();
    assert!(painted_at(&mut setup, "window-close").is_none());
    assert!(slot_of(&mut setup, 1).is_some());
}

/// Fails if a control, the free part of the strip or an edge asks the window
/// for something else than it stands for, or if any of them takes the
/// keyboard from the pane.
#[gpui::test]
fn the_strip_asks_the_window_and_leaves_the_keyboard_where_it_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    own_bar(&mut setup);
    let asked = recording(&mut setup);
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    assert!(pane_has_keyboard(&mut setup, 2));
    let said = |asked: &Asked| std::mem::take(&mut *asked.0.borrow_mut());

    let minimise = painted_at(&mut setup, "window-minimise").expect("minimise");
    setup
        .cx
        .simulate_click(minimise.center(), Modifiers::none());
    assert_eq!(said(&asked), ["minimise"]);

    let maximise = painted_at(&mut setup, "window-maximise").expect("maximise");
    setup
        .cx
        .simulate_click(maximise.center(), Modifiers::none());
    assert_eq!(said(&asked), ["zoom"]);

    // The free part of the strip: held and moved, the window follows; a
    // press alone asks for nothing.
    let free = painted_at(&mut setup, "window-drag-room")
        .expect("room to drag")
        .center();
    setup
        .cx
        .simulate_mouse_down(free, MouseButton::Left, Modifiers::none());
    assert_eq!(said(&asked), Vec::<String>::new());
    setup.cx.simulate_mouse_move(
        free + point(px(6.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    assert_eq!(said(&asked), ["move"]);
    setup
        .cx
        .simulate_mouse_up(free, MouseButton::Left, Modifiers::none());
    // A move of the pointer without a button held moves nothing.
    setup.cx.simulate_mouse_move(free, None, Modifiers::none());
    assert_eq!(said(&asked), Vec::<String>::new());

    // The second press of a double click maximises.
    setup.cx.simulate_event(MouseDownEvent {
        position: free,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    assert_eq!(said(&asked), ["zoom"]);
    setup
        .cx
        .simulate_mouse_up(free, MouseButton::Left, Modifiers::none());

    // The right button: the window system's menu.
    setup
        .cx
        .simulate_mouse_down(free, MouseButton::Right, Modifiers::none());
    assert_eq!(said(&asked), ["menu"]);

    // An edge and a corner.
    let right = painted_at(&mut setup, "window-grip-right").expect("the right edge");
    setup
        .cx
        .simulate_mouse_down(right.center(), MouseButton::Left, Modifiers::none());
    assert_eq!(said(&asked), ["resize Right"]);
    setup
        .cx
        .simulate_mouse_up(right.center(), MouseButton::Left, Modifiers::none());
    let corner = painted_at(&mut setup, "window-grip-bottom-left").expect("a corner");
    setup
        .cx
        .simulate_mouse_down(corner.center(), MouseButton::Left, Modifiers::none());
    assert_eq!(said(&asked), ["resize BottomLeft"]);
    setup
        .cx
        .simulate_mouse_up(corner.center(), MouseButton::Left, Modifiers::none());

    setup.cx.run_until_parked();
    assert!(pane_has_keyboard(&mut setup, 2), "the keyboard stayed");
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(setup.shape(), "[1 2]");
}

/// What the program asks before its window closes, counted; it lets the
/// window close or keeps it.
fn asks_before_closing(setup: &mut Setup, lets_close: bool) -> Rc<Cell<usize>> {
    let asked = Rc::new(Cell::new(0));
    let count = asked.clone();
    let ask = close_ask(move |_, _| {
        count.set(count.get() + 1);
        lets_close
    });
    // As the program does: the same one for the window system's close and
    // for the control of the strip.
    let for_the_strip = ask.clone();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.ask_before_the_window_closes(for_the_strip);
            window.on_window_should_close(cx, move |window, cx| ask(window, cx));
        });
    asked
}

/// Fails if the control that closes the window goes another way than the
/// window system's own close: the same question is asked, once, and its
/// no keeps the window.
#[gpui::test]
fn the_close_control_asks_what_the_window_systems_close_asks(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    own_bar(&mut setup);
    let asked = asks_before_closing(&mut setup, false);
    setup.core.take();

    let close = painted_at(&mut setup, "window-close").expect("close");
    setup.cx.simulate_click(close.center(), Modifiers::none());
    setup.cx.run_until_parked();

    assert_eq!(asked.get(), 1, "the control asked");
    assert_eq!(setup.cx.windows().len(), 1, "a no keeps the window");
    assert!(painted_at(&mut setup, "agent-strip").is_some());
    // The window system's own close asks the very same.
    assert!(!setup.cx.simulate_close());
    assert_eq!(asked.get(), 2);
    assert!(setup.core.take().is_empty(), "no pane was closed for it");
}

/// Fails if a yes to that question does not close the window, or if the
/// question is not asked first.
#[gpui::test]
fn the_close_control_closes_the_window_on_a_yes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    own_bar(&mut setup);
    let asked = asks_before_closing(&mut setup, true);
    let closed = Rc::new(Cell::new(0));
    let count = closed.clone();
    setup.cx.update(|_, cx| {
        cx.on_window_closed(move |_, _| count.set(count.get() + 1))
            .detach();
    });

    let close = painted_at(&mut setup, "window-close").expect("close");
    setup.cx.simulate_click(close.center(), Modifiers::none());
    setup.cx.run_until_parked();

    assert_eq!(asked.get(), 1);
    assert_eq!(closed.get(), 1, "the program hears of it as it does today");
    assert!(setup.cx.windows().is_empty());
}

/// Fails if the mark of the developer mode loses its place: the first row
/// under the bar of the window, across the window.
#[gpui::test]
fn the_developer_mark_stands_right_under_the_strip(cx: &mut TestAppContext) {
    use mimir_core::access::DeveloperMode;
    let mut setup = open_two(cx);
    framed(&mut setup);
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

    let strip = strip(&mut setup);
    let mark = painted_at(&mut setup, "developer-mark").expect("the mark");
    assert!((mark.top() - strip.bottom()).abs() < px(0.5), "{mark:?}");
    assert_eq!(mark.left(), px(0.));
    assert_eq!(mark.size.width, strip.size.width);
    assert!(mark.bottom() <= setup.pane_bounds(1).top() + px(0.5));
}

/// Fails if a Wayland window that draws its own bar leaves its ground
/// unpainted (what lies behind it would show through every pane), or if a
/// window under the system's bar paints one it does not need.
#[gpui::test]
fn on_wayland_a_window_with_its_own_bar_paints_its_whole_ground(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.update(|_, cx| {
        cx.set_global(mimir_ui::terminal::Drawing {
            fill_background: false,
        })
    });
    framed_as(
        &mut setup,
        Framing {
            system: WindowSystem::Wayland,
            software: true,
            ..Framing::default()
        },
    );
    let window = setup
        .cx
        .update(|window, _| Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
    let ground = colour(theme::GROUND);
    assert!(!fills_in(&mut setup, window).contains(&ground));

    own_bar(&mut setup);

    let whole = setup.cx.update(|window, _| {
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            let filled = quad.bounds.map(|value| Pixels::from(value.0 / scale));
            quad.background.as_solid() == Some(ground)
                && filled.size.width >= window.viewport_size().width
                && filled.size.height >= window.viewport_size().height
        })
    });
    assert!(whole, "the ground covers the window");

    // The window system takes the bar back: the window is whole again, and
    // the ground is left to it.
    let handle = setup.cx.update(|window, _| window.window_handle());
    setup
        .cx
        .simulate_window_decorations_change(handle, Decorations::Server);
    setup.cx.run_until_parked();
    assert!(!fills_in(&mut setup, window).contains(&ground));
}

/// Fails if a window on X11 paints a ground for its own bar: there the
/// window is not see-through for it, and the painting would cost what it
/// costs on Wayland for nothing.
#[gpui::test]
fn on_x11_a_window_with_its_own_bar_paints_no_ground(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.update(|_, cx| {
        cx.set_global(mimir_ui::terminal::Drawing {
            fill_background: false,
        })
    });
    framed_as(
        &mut setup,
        Framing {
            system: WindowSystem::X11,
            software: true,
            ..Framing::default()
        },
    );
    own_bar(&mut setup);
    let window = setup
        .cx
        .update(|window, _| Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
    assert!(painted_at(&mut setup, "window-close").is_some());
    assert!(!fills_in(&mut setup, window).contains(&colour(theme::GROUND)));
}

/// Fails if the name of an instance or the word for a run a test drives is
/// lost with the system's bar: what the title says beyond the name of the
/// program stands in the corner of the strip, and it never gives way to
/// tabs.
///
/// Until 31 December 2026 the whole title stood at the beginning of the
/// strip, and only where Mimir draws the bar of the window ("the system's
/// bar shows it: not twice"). A compositor can hide the system's bar
/// without Mimir hearing of it, so the plates stand in the corner under
/// either bar now; the rest of the rule is in `workspace_corner.rs`.
#[gpui::test]
fn the_title_of_the_window_stands_in_the_strip_whoever_draws_the_bar(cx: &mut TestAppContext) {
    let mut setup = open_thirty(cx);
    framed_as(
        &mut setup,
        Framing {
            title: Some("[dev] Mimir (test mode)".to_owned()),
            instance: Some("dev".to_owned()),
            test_mode: true,
            ..Framing::default()
        },
    );
    let both = ["corner-instance", "corner-test"];
    // Under the system's bar too: Mimir cannot know whether it is seen.
    for plate in both {
        assert!(painted_at(&mut setup, plate).is_some(), "{plate}");
    }

    own_bar(&mut setup);
    setup.cx.simulate_resize(size(px(640.), px(480.)));
    setup.cx.run_until_parked();
    let said = (1..=30)
        .map(|pane| hooked_in(pane, AgentState::Working))
        .collect();
    agents(&mut setup, said);

    let strip = strip(&mut setup);
    // Before the first tab, with thirty agents in a narrow window.
    let first = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.agent_tabs_shown())
        .first()
        .copied()
        .expect("a tab has a slot");
    let first = slot_of(&mut setup, first.0).expect("a slot");
    for plate in both {
        let at = painted_at(&mut setup, plate).expect("a plate");
        assert!(at.left() >= strip.left() && at.right() <= first.left());
        assert!(at.size.width > px(0.), "{plate}: {at:?}");
        // Filled, as the name of an instance was in the sidebar.
        assert!(
            fills_in(&mut setup, at).contains(&colour(theme::TEXT)),
            "{plate} is filled"
        );
    }
    // A title of which nobody named the parts is not lost either: all of it
    // stands on the plate.
    framed_as(
        &mut setup,
        Framing {
            title: Some("[dev] Mimir".to_owned()),
            ..Framing::default()
        },
    );
    let whole = painted_at(&mut setup, "corner-instance").expect("the title");
    assert!(fills_in(&mut setup, whole).contains(&colour(theme::TEXT)));
    assert!(painted_at(&mut setup, "corner-test").is_none());
}

/// Fails if the page Settings does not say who draws the bar and why, if a
/// choice is not taken at once, or if a choice that cannot be kept is kept
/// silently.
#[gpui::test]
fn the_page_settings_says_who_draws_the_bar_and_takes_a_choice_at_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed_as(
        &mut setup,
        Framing {
            system: WindowSystem::Wayland,
            software: true,
            ..Framing::default()
        },
    );
    setup.cx.dispatch_action(OpenSettings);
    setup.cx.run_until_parked();
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.settings_page().cloned())
        .expect("the page");
    let shown = |setup: &mut Setup| page.read_with(setup.cx, |page, _| page.window_bar());

    // Nothing chosen, drawn in software on Wayland: the system's bar, and
    // the page says that this is why.
    assert_eq!(
        shown(&mut setup),
        Some(WindowBarShown {
            choice: WindowBar::Auto,
            holds: Holds::SystemForSpeed,
            software_on_wayland: true,
        })
    );
    assert!(painted_at(&mut setup, "settings-window-bar").is_some());
    assert!(painted_at(&mut setup, "settings-window-bar-cost").is_some());

    page.update(setup.cx, |_, cx| {
        cx.emit(SettingsPageEvent::WindowBarChosen(WindowBar::Mimir))
    });
    setup.cx.run_until_parked();

    let bar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.window_bar());
    assert_eq!(bar, Some(WindowBar::Mimir));
    // The window of the tests keeps its bar: the page says that the system
    // insists, not that Mimir draws it.
    assert_eq!(
        shown(&mut setup).map(|shown| (shown.choice, shown.holds)),
        Some((WindowBar::Mimir, Holds::SystemInsists))
    );
    // This workspace has no place for settings: the user hears that the
    // choice ends with the run.
    let said = notice_of(&mut setup).expect("a notice");
    let reason = mimir_ui::text("notice.runtime_no_place", "en");
    assert!(said.contains(&reason), "{said}");

    // When the window system gives Mimir the bar, the page follows.
    own_bar(&mut setup);
    assert_eq!(shown(&mut setup).map(|shown| shown.holds), Some(Holds::Own));
}

/// Fails if the choices of the bar are not reached by Tab, or if they come
/// before a stop the page had before them.
#[gpui::test]
fn the_choices_of_the_bar_are_the_last_stops_of_the_page(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    setup.cx.dispatch_action(OpenSettings);
    setup.cx.run_until_parked();
    let chosen = |setup: &mut Setup| {
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.window_bar())
    };
    assert_eq!(chosen(&mut setup), Some(WindowBar::Auto));
    // Shift+Tab from the page goes to its last stop, the last choice, and
    // Enter presses the choice with the keyboard.
    setup.cx.simulate_keystrokes("shift-tab enter");
    assert_eq!(chosen(&mut setup), Some(WindowBar::System));
    // The stop before it is the choice before it, and so on.
    setup.cx.simulate_keystrokes("shift-tab enter");
    assert_eq!(chosen(&mut setup), Some(WindowBar::Mimir));
    setup.cx.simulate_keystrokes("shift-tab space");
    assert_eq!(chosen(&mut setup), Some(WindowBar::Auto));
    // Tab walks them the other way, and from the last of them the round
    // begins anew at the page itself, where Enter chooses nothing.
    setup.cx.simulate_keystrokes("tab enter");
    assert_eq!(chosen(&mut setup), Some(WindowBar::Mimir));
    setup.cx.simulate_keystrokes("tab enter");
    assert_eq!(chosen(&mut setup), Some(WindowBar::System));
    setup.cx.simulate_keystrokes("tab enter");
    assert_eq!(chosen(&mut setup), Some(WindowBar::System));
    assert!(
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.settings_page().is_some()),
        "the page is still there"
    );
}
