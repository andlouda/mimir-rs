//! The tabs of the agents in the strip at the top of the window, as the
//! window acts (`docs/SPEC.md`, "Fensterleiste und Tabs der Agenten").
//!
//! What is decided without a window (which tabs have a slot, what gives
//! way) is in `agent_tabs.rs`; the bar of the window where Mimir draws it
//! is in `workspace_window_bar.rs`.
//!
//! The fake core and the helpers are shared with the other `workspace_*.rs`
//! programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");
include!("support/strip.rs");

/// Fails if a workspace nobody told how its window is framed shows a strip
/// (every test of before would measure another window), or if the strip is
/// not the first row of the window, across it, as high as the header of a
/// pane.
#[gpui::test]
fn the_strip_is_there_once_the_window_is_framed_and_stands_first(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    assert!(painted_at(&mut setup, "agent-strip").is_none());
    let pane_before = setup.pane_bounds(1);

    framed(&mut setup);

    let strip = strip(&mut setup);
    let width = setup.cx.update(|window, _| window.viewport_size().width);
    assert_eq!(strip.top(), px(0.));
    assert_eq!(strip.left(), px(0.));
    assert_eq!(strip.size.width, width);
    assert_eq!(strip.size.height, setup.header_bounds(1).size.height);
    // The panes stand under it and lose its height, nothing else.
    let pane = setup.pane_bounds(1);
    let moved = pane.top() - pane_before.top();
    assert!((moved - strip.size.height).abs() < px(0.5), "{moved:?}");
    assert_eq!(pane.left(), pane_before.left());
}

/// Fails if an agent that starts gets no tab, if one that ends keeps its
/// tab, or if a pane without an agent has one.
#[gpui::test]
fn a_tab_appears_when_an_agent_starts_and_goes_when_it_ends(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    assert_eq!(tabs(&mut setup), Vec::<u64>::new());
    // The empty strip says so. The program is named by the corner before
    // it, and not a second time by the line (`workspace_corner.rs`).
    assert!(painted_at(&mut setup, "agent-tabs-empty").is_some());
    assert!(painted_at(&mut setup, "agent-tabs-name").is_none());
    assert!(painted_at(&mut setup, "corner-word").is_some());

    agents(&mut setup, vec![hooked_in(2, AgentState::Working)]);

    assert_eq!(tabs(&mut setup), [2]);
    assert!(slot_of(&mut setup, 2).is_some());
    assert!(slot_of(&mut setup, 1).is_none(), "a shell has no tab");
    assert!(painted_at(&mut setup, "agent-tabs-empty").is_none());

    agents(&mut setup, Vec::new());

    assert_eq!(tabs(&mut setup), Vec::<u64>::new());
    assert!(slot_of(&mut setup, 2).is_none());
    assert!(painted_at(&mut setup, "agent-tabs-empty").is_some());
}

/// Fails if a change of state does not reach the tab: the lamp is lit only
/// while the agent waits, and the tab holds the state the sidebar holds.
#[gpui::test]
fn a_change_of_state_marks_and_lights_the_tab_anew(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    framed(&mut setup);
    // Pane 3 has the keyboard: the tab of pane 1 is not the raised one.
    agents(&mut setup, vec![hooked_in(1, AgentState::Working)]);
    let slot = slot_of(&mut setup, 1).expect("a slot");
    assert_eq!(tab_of(&mut setup, 1).row.state, Some(Stands::Working));
    assert!(!fills_in(&mut setup, slot).contains(&colour(theme::WAITING)));

    agents(&mut setup, vec![hooked_in(1, AgentState::Waiting)]);
    let slot = slot_of(&mut setup, 1).expect("a slot");
    assert_eq!(tab_of(&mut setup, 1).row.state, Some(Stands::Waiting));
    assert!(
        fills_in(&mut setup, slot).contains(&colour(theme::WAITING)),
        "the tile of an agent that waits is lit"
    );
    // The colour of a failure is for failures.
    assert!(!fills_in(&mut setup, slot).contains(&colour(theme::FAILED)));

    agents(&mut setup, vec![hooked_in(1, AgentState::Done)]);
    let slot = slot_of(&mut setup, 1).expect("a slot");
    assert_eq!(tab_of(&mut setup, 1).row.state, Some(Stands::Done));
    assert!(fills_in(&mut setup, slot).is_empty(), "done lights nothing");
    // The marks of the three differ, so no state hangs on a colour.
    let marks = [
        Stands::Working,
        Stands::Waiting,
        Stands::Done,
        Stands::Failed,
    ]
    .map(Stands::mark);
    for (place, mark) in marks.iter().enumerate() {
        assert!(
            !marks[..place].contains(mark),
            "{mark} stands for two states"
        );
    }
}

/// Fails if a tab says anything of a pane that its line in the sidebar
/// does not say in the same words: the tab holds that very line.
#[gpui::test]
fn a_tab_holds_the_line_the_sidebar_has_for_its_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Waiting),
            hooked_in(2, AgentState::Working),
        ],
    );
    let in_the_sidebar: Vec<mimir_ui::sidebar::AgentRow> =
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            let overview = workspace.sidebar().read(cx).overview();
            mimir_ui::agent_tabs::rows_in_order(overview)
                .into_iter()
                .cloned()
                .collect()
        });
    assert_eq!(in_the_sidebar.len(), 2);
    for row in in_the_sidebar {
        let tab = tab_of(&mut setup, row.pane.0);
        assert_eq!(tab.row, row);
        assert_eq!(tab.host, None, "a pane of this machine names no host");
        assert!(!tab.guessed, "a hook told the state");
    }
    // The digits are the sidebar's: the keys that go with them reach the
    // same pane.
    assert_eq!(tab_of(&mut setup, 1).row.digit, Some(1));
    assert_eq!(tab_of(&mut setup, 2).row.digit, Some(2));
}

/// Fails if a state read from the session file looks like one a hook told.
#[gpui::test]
fn a_state_no_hook_told_is_marked_as_a_guess(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    agents(
        &mut setup,
        vec![
            pane_agent(1, AgentKind::ClaudeCode, AgentState::Working),
            hooked_in(2, AgentState::Working),
        ],
    );
    assert!(tab_of(&mut setup, 1).looks_guessed());
    assert!(painted_at(&mut setup, "agent-tab-guessed-1").is_some());
    assert!(!tab_of(&mut setup, 2).looks_guessed());
    assert!(painted_at(&mut setup, "agent-tab-guessed-2").is_none());
}

/// Fails if a click on a tab does not give its pane the keyboard, or leaves
/// a minimised pane minimised: the way of a line of the sidebar.
#[gpui::test]
fn a_click_on_a_tab_gives_its_pane_the_keyboard_and_brings_a_minimised_one_back(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Working),
            hooked_in(2, AgentState::Waiting),
        ],
    );
    rest(&mut setup);
    assert_eq!(setup.active(), Some(PaneId(2)));

    let first = slot_of(&mut setup, 1).expect("a slot").center();
    setup.cx.simulate_click(first, Modifiers::none());
    setup.cx.run_until_parked();
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(pane_has_keyboard(&mut setup, 1), "the pane, not the strip");

    // Pane 1 is put away; its tab stays and says so.
    setup.cx.dispatch_action(MinimizePane);
    setup.cx.run_until_parked();
    assert_eq!(minimised(&mut setup), [1]);
    assert!(tab_of(&mut setup, 1).row.minimized);
    rest(&mut setup);

    let first = slot_of(&mut setup, 1).expect("a slot").center();
    setup.cx.simulate_click(first, Modifiers::none());
    setup.cx.run_until_parked();
    assert_eq!(minimised(&mut setup), Vec::<u64>::new());
    assert_eq!(setup.active(), Some(PaneId(1)));
}

/// Fails if a tab closes its pane or does anything at all for the middle or
/// the right button: closing a pane ends the work of an agent.
#[gpui::test]
fn the_middle_and_the_right_button_do_nothing_on_a_tab(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    own_bar(&mut setup);
    let asked = recording(&mut setup);
    agents(&mut setup, vec![hooked_in(1, AgentState::Working)]);
    rest(&mut setup);
    let first = slot_of(&mut setup, 1).expect("a slot").center();
    // What the core was asked until here is not what this is about.
    setup.core.take();

    for button in [MouseButton::Middle, MouseButton::Right] {
        setup
            .cx
            .simulate_mouse_down(first, button, Modifiers::none());
        setup.cx.simulate_mouse_up(first, button, Modifiers::none());
        setup.cx.run_until_parked();
    }

    assert_eq!(setup.shape(), "[1 2]", "both panes are there");
    assert_eq!(setup.active(), Some(PaneId(2)), "the keyboard stayed");
    assert!(setup.core.take().is_empty(), "the core heard nothing");
    assert!(asked.0.borrow().is_empty(), "nor the window: {:?}", asked.0);
}

/// The rule of the links, for slots. Fails if a click lands on the tab that
/// came to stand in a slot a moment ago: the user aimed at the one before.
#[gpui::test]
fn a_slot_that_just_got_another_tab_takes_no_click(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    framed(&mut setup);
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Working),
            hooked_in(2, AgentState::Working),
        ],
    );
    rest(&mut setup);
    let first = slot_of(&mut setup, 1).expect("a slot").center();
    assert_eq!(setup.active(), Some(PaneId(3)));

    // The agent of pane 1 ends: the tab of pane 2 stands where it stood. In
    // small steps, so that the click comes right after the picture that moved
    // it and not at the end of a whole round.
    *setup.core.states.borrow_mut() = vec![hooked_in(2, AgentState::Working)];
    let step = Duration::from_millis(10);
    let mut steps = 0;
    while !slot_of(&mut setup, 2).is_some_and(|slot| slot.contains(&first)) {
        assert!(steps < 500, "pane 2 never took the first slot");
        steps += 1;
        setup.cx.executor().advance_clock(step);
        setup.cx.run_until_parked();
    }

    setup.cx.simulate_click(first, Modifiers::none());
    setup.cx.run_until_parked();
    assert_eq!(setup.active(), Some(PaneId(3)), "too early: nothing");

    rest(&mut setup);
    setup.cx.simulate_click(first, Modifiers::none());
    setup.cx.run_until_parked();
    assert_eq!(setup.active(), Some(PaneId(2)), "it has stood: taken");
}

/// Fails if the two keys do not walk the tabs in their order, round and
/// round, or if they stop at a pane without an agent.
#[gpui::test]
fn the_keys_walk_the_tabs_round_and_round(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    framed(&mut setup);
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Working),
            hooked_in(3, AgentState::Done),
        ],
    );
    assert_eq!(setup.active(), Some(PaneId(3)));

    setup.cx.dispatch_action(NextAgent);
    assert_eq!(
        setup.active(),
        Some(PaneId(1)),
        "from the last to the first"
    );
    setup.cx.dispatch_action(NextAgent);
    assert_eq!(setup.active(), Some(PaneId(3)), "pane 2 has no agent");
    setup.cx.dispatch_action(PreviousAgent);
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.dispatch_action(PreviousAgent);
    assert_eq!(
        setup.active(),
        Some(PaneId(3)),
        "from the first to the last"
    );

    // From a pane without a tab: to the first, or to the last.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(2)));
    setup.cx.dispatch_action(NextAgent);
    assert_eq!(setup.active(), Some(PaneId(1)));
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(2)));
    setup.cx.dispatch_action(PreviousAgent);
    assert_eq!(setup.active(), Some(PaneId(3)));

    // The keys themselves, as the list of the shortcuts names them.
    setup
        .cx
        .simulate_keystrokes(mimir_ui::agent_tabs::NEXT_KEYS);
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup
        .cx
        .simulate_keystrokes(mimir_ui::agent_tabs::PREVIOUS_KEYS);
    assert_eq!(setup.active(), Some(PaneId(3)));
}

/// The rule the strip is there for. Fails if an agent that waits has no tab
/// in sight with thirty agents in a window of 640 pixels, if its tab is not
/// lit, or if the tabs without a slot are not counted.
#[gpui::test]
fn what_waits_is_in_sight_with_thirty_agents_in_a_window_of_640_pixels(cx: &mut TestAppContext) {
    let mut setup = open_thirty(cx);
    framed(&mut setup);
    own_bar(&mut setup);
    setup.cx.simulate_resize(size(px(640.), px(480.)));
    setup.cx.run_until_parked();
    let said = (1..=30)
        .map(|pane| {
            let state = if pane == 27 {
                AgentState::Waiting
            } else {
                AgentState::Working
            };
            hooked_in(pane, state)
        })
        .collect();
    agents(&mut setup, said);
    assert_eq!(tabs(&mut setup).len(), 30);

    let lit = slot_of(&mut setup, 27).expect("the tab of who waits has a slot");
    let more = painted_at(&mut setup, "agent-tabs-more").expect("the rest is counted");
    let minimise = painted_at(&mut setup, "window-minimise").expect("the controls");
    assert!(lit.left() >= px(0.) && lit.right() <= more.left() + px(0.5));
    assert!(more.right() <= minimise.left() + px(0.5), "{more:?}");
    assert!(minimise.right() <= px(640.));
    assert!(
        fills_in(&mut setup, lit).contains(&colour(theme::WAITING)),
        "and it is lit"
    );
    // Nobody who waits is among the counted ones: the count lights no lamp.
    assert!(painted_at(&mut setup, "agent-tabs-more-lamp").is_none());

    let shown = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.agent_tabs_shown());
    assert!(shown.len() < 30 && shown.contains(&PaneId(27)), "{shown:?}");
    let mut in_order = shown.clone();
    in_order.sort_unstable();
    assert_eq!(shown, in_order, "the order of the sidebar, not of urgency");
    // Every slot is as wide as every other.
    let widths: Vec<Pixels> = shown
        .iter()
        .map(|pane| slot_of(&mut setup, pane.0).expect("a slot").size.width)
        .collect();
    assert!(
        widths
            .iter()
            .all(|width| (*width - widths[0]).abs() < px(1.)),
        "{widths:?}"
    );

    // More wait than there are slots: the count is a lit lamp.
    let said = (1..=30)
        .map(|pane| hooked_in(pane, AgentState::Waiting))
        .collect();
    agents(&mut setup, said);
    let lamp = painted_at(&mut setup, "agent-tabs-more-lamp").expect("a lamp");
    assert!(fills_in(&mut setup, lamp).contains(&colour(theme::WAITING)));
}

/// Fails if an isolated pane's tab does not say so, or if another tab does.
#[gpui::test]
fn the_tab_of_an_isolated_pane_carries_the_sign_of_isolation(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Working),
            hooked_in(2, AgentState::Working),
        ],
    );
    assert!(painted_at(&mut setup, "agent-tab-isolated-1").is_none());

    isolate(&mut setup, 1);

    assert!(tab_of(&mut setup, 1).isolated);
    assert!(painted_at(&mut setup, "agent-tab-isolated-1").is_some());
    assert!(!tab_of(&mut setup, 2).isolated);
    assert!(painted_at(&mut setup, "agent-tab-isolated-2").is_none());
    // Inside its tab, where it is seen with the name.
    let slot = slot_of(&mut setup, 1).expect("a slot");
    let sign = painted_at(&mut setup, "agent-tab-isolated-1").expect("the sign");
    assert!(sign.left() >= slot.left() && sign.right() <= slot.right());
}

/// Fails if the tab of a pane in which an AI runs commands unasked does not
/// carry the mark for it.
#[gpui::test]
fn the_tab_of_a_pane_where_an_ai_runs_unasked_is_marked(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Working),
            hooked_in(2, AgentState::Working),
        ],
    );
    gate_says(
        &mut setup,
        &[2],
        mimir_core::access::DeveloperMode::default(),
    );

    assert!(tab_of(&mut setup, 2).unasked.is_some());
    assert!(painted_at(&mut setup, "agent-tab-unasked-2").is_some());
    assert!(tab_of(&mut setup, 1).unasked.is_none());
    assert!(painted_at(&mut setup, "agent-tab-unasked-1").is_none());
}

/// Fails if the strip paints a ground of its own where the window is drawn
/// in software, or fills anything at rest but the tab of the pane with the
/// keyboard; and if a lamp is lit for anything but who waits.
#[gpui::test]
fn at_rest_the_strip_fills_nothing_but_the_tab_of_the_pane_with_the_keyboard(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Working),
            hooked_in(2, AgentState::Done),
        ],
    );
    // Drawn by the GPU the strip has the ground of the chrome.
    let strip = strip(&mut setup);
    assert!(fills_in(&mut setup, strip).contains(&colour(theme::SURFACE)));

    // Drawn in software it has none, as the sidebar has none.
    setup.cx.update(|_, cx| {
        cx.set_global(mimir_ui::terminal::Drawing {
            fill_background: false,
        })
    });
    redraw(&mut setup);
    let fills = fills_in(&mut setup, strip);
    assert!(!fills.is_empty(), "the tab of pane 2 is raised");
    assert!(
        fills
            .iter()
            .all(|fill| *fill == colour(theme::SURFACE_RAISED)),
        "{fills:?}"
    );

    // Someone waits: the one thing that lights up.
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Waiting),
            hooked_in(2, AgentState::Done),
        ],
    );
    let fills = fills_in(&mut setup, strip);
    assert!(fills.contains(&colour(theme::WAITING)));
    assert!(fills
        .iter()
        .all(|fill| [theme::SURFACE_RAISED, theme::WAITING]
            .map(colour)
            .contains(fill)));
}

/// Finding M5 of the review of `cee393bc`. Fails if the tab of a pane whose
/// session is isolated in another window carries no sign of it, or does not
/// say on hover where it was isolated.
#[gpui::test]
fn the_tab_of_a_pane_isolated_elsewhere_carries_the_sign_too(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    framed(&mut setup);
    agents(
        &mut setup,
        vec![
            hooked_in(1, AgentState::Working),
            hooked_in(2, AgentState::Working),
        ],
    );
    let state = mimir_ui::ai_page::AiState {
        isolated_elsewhere: [1].into(),
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
    let tab = tab_of(&mut setup, 1);
    assert!(tab.isolated);
    assert!(painted_at(&mut setup, "agent-tab-isolated-1").is_some());
    let says = mimir_ui::text("tag.isolated_elsewhere_about", "en");
    assert!(mimir_ui::agent_tabs::hover_lines(&tab).contains(&says));
    assert!(!tab_of(&mut setup, 2).isolated);
    assert!(painted_at(&mut setup, "agent-tab-isolated-2").is_none());
}
