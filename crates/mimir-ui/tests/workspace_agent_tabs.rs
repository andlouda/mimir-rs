//! The strip at the top of the window, as the window acts (`docs/SPEC.md`,
//! "Fensterleiste und Tabs der Agenten"): the tabs of the agents, and the
//! bar of the window where Mimir draws it.
//!
//! What is decided without a window (which tabs have a slot, what gives
//! way, who draws the bar) is in `agent_tabs.rs` and `window_bar.rs`.
//!
//! The window of GPUI's tests answers "the system draws the bar" until a
//! test says otherwise ([`own_bar`]), and it panics when it is asked to
//! minimise, maximise or move: what the strip asks of the window is
//! recorded by [`Asked`] in its place.
//!
//! The fake core and the helpers are shared with the other `workspace_*.rs`
//! programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use std::time::Duration;

use gpui::{Decorations, ResizeEdge, Tiling, Window};
use mimir_ui::agent_tabs::{AgentTab, NextAgent, PreviousAgent, SLOT_REST};
use mimir_ui::settings_page::{SettingsPageEvent, WindowBarShown};
use mimir_ui::theme::{self, AgentState as Stands};
use mimir_ui::window_bar::{close_ask, Framing, Holds, WindowActs, WindowBar, WindowSystem};

/// Tells the workspace how its window is framed, as the program does at
/// its start: from here on the strip is there.
fn framed_as(setup: &mut Setup, framing: Framing) {
    setup.workspace.update_in(setup.cx, |workspace, window, cx| {
        workspace.frame_window(framing, window, cx)
    });
    setup.cx.run_until_parked();
}

/// The strip, in a window no title of which says more than "Mimir".
fn framed(setup: &mut Setup) {
    framed_as(setup, Framing::default());
}

/// The window system answers that Mimir draws the bar of the window, with
/// these edges held.
fn own_bar_tiled(setup: &mut Setup, tiling: Tiling) {
    let window = setup.cx.update(|window, _| window.window_handle());
    setup
        .cx
        .simulate_window_decorations_change(window, Decorations::Client { tiling });
    setup.cx.run_until_parked();
}

/// The window system answers that Mimir draws the bar of a window that
/// floats.
fn own_bar(setup: &mut Setup) {
    own_bar_tiled(setup, Tiling::default());
}

/// What the strip asked of the window, in words.
#[derive(Default)]
struct Asked(RefCell<Vec<String>>);

impl WindowActs for Asked {
    fn minimise(&self, _: &mut Window) {
        self.0.borrow_mut().push("minimise".to_owned());
    }

    fn zoom(&self, _: &mut Window) {
        self.0.borrow_mut().push("zoom".to_owned());
    }

    fn leave_fullscreen(&self, _: &mut Window) {
        self.0.borrow_mut().push("leave fullscreen".to_owned());
    }

    fn start_move(&self, _: &mut Window) {
        self.0.borrow_mut().push("move".to_owned());
    }

    fn start_resize(&self, edge: ResizeEdge, _: &mut Window) {
        self.0.borrow_mut().push(format!("resize {edge:?}"));
    }

    fn show_menu(&self, _: Point<Pixels>, _: &mut Window) {
        self.0.borrow_mut().push("menu".to_owned());
    }
}

/// Has the strip ask a recorder in the place of the window.
fn recording(setup: &mut Setup) -> Rc<Asked> {
    let asked = Rc::new(Asked::default());
    let acts = asked.clone();
    setup
        .workspace
        .update(setup.cx, |workspace, _| workspace.set_window_acts(acts));
    asked
}

/// The core says these agents, from the next round on.
fn agents(setup: &mut Setup, said: Vec<PaneAgent>) {
    *setup.core.states.borrow_mut() = said;
    a_round(setup);
}

/// Claude Code in a pane, in this state, told by its hooks.
fn hooked_in(pane: u64, state: AgentState) -> PaneAgent {
    hooked(pane_agent(pane, AgentKind::ClaudeCode, state))
}

/// Lets a slot stand long enough to take a click.
fn rest(setup: &mut Setup) {
    setup
        .cx
        .executor()
        .advance_clock(SLOT_REST + Duration::from_millis(50));
    setup.cx.run_until_parked();
}

/// The panes of the tabs, in the order of the strip.
fn tabs(setup: &mut Setup) -> Vec<u64> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .agent_tabs()
            .iter()
            .map(|tab| tab.row.pane.0)
            .collect()
    })
}

/// The tab of a pane, as the strip holds it.
fn tab_of(setup: &mut Setup, pane: u64) -> AgentTab {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .agent_tabs()
            .iter()
            .find(|tab| tab.row.pane.0 == pane)
            .cloned()
            .expect("the pane has a tab")
    })
}

/// Where the tab of a pane was painted, if it has a slot.
fn slot_of(setup: &mut Setup, pane: u64) -> Option<Bounds<Pixels>> {
    painted_at(setup, &format!("agent-tab-{pane}"))
}

fn strip(setup: &mut Setup) -> Bounds<Pixels> {
    painted_at(setup, "agent-strip").expect("the strip is there")
}

/// The colours of everything filled inside these bounds that is more than a
/// line: wider and higher than two pixels. A frame without a ground (a
/// rectangle GPUI paints for a border alone) fills nothing.
fn fills_in(setup: &mut Setup, within: Bounds<Pixels>) -> Vec<Hsla> {
    let slack = px(1.);
    setup.cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter_map(|quad| {
                let filled = quad.bounds.map(|value| Pixels::from(value.0 / scale));
                let inside = filled.left() >= within.left() - slack
                    && filled.right() <= within.right() + slack
                    && filled.top() >= within.top() - slack
                    && filled.bottom() <= within.bottom() + slack;
                let area = filled.size.width > px(2.) && filled.size.height > px(2.);
                (inside && area)
                    .then(|| quad.background.as_solid())
                    .flatten()
                    .filter(|fill| fill.a > 0.)
            })
            .collect()
    })
}

fn colour(value: u32) -> Hsla {
    gpui::rgb(value).into()
}

/// Whether the keyboard is in a pane.
fn pane_has_keyboard(setup: &mut Setup, pane: u64) -> bool {
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .pane_view(PaneId(pane))
            .expect("the pane exists")
            .clone()
    });
    setup.cx.update(|window, cx| {
        gpui::Focusable::focus_handle(&view, cx).contains_focused(window, cx)
    })
}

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
    // The empty strip says so, and names the program.
    assert!(painted_at(&mut setup, "agent-tabs-empty").is_some());
    assert!(painted_at(&mut setup, "agent-tabs-name").is_some());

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
    let marks = [Stands::Working, Stands::Waiting, Stands::Done, Stands::Failed].map(Stands::mark);
    for (place, mark) in marks.iter().enumerate() {
        assert!(!marks[..place].contains(mark), "{mark} stands for two states");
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
        vec![hooked_in(1, AgentState::Waiting), hooked_in(2, AgentState::Working)],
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
        vec![hooked_in(1, AgentState::Working), hooked_in(2, AgentState::Waiting)],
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
        vec![hooked_in(1, AgentState::Working), hooked_in(2, AgentState::Working)],
    );
    rest(&mut setup);
    let first = slot_of(&mut setup, 1).expect("a slot").center();
    assert_eq!(setup.active(), Some(PaneId(3)));

    // The agent of pane 1 ends: the tab of pane 2 stands where it stood.
    agents(&mut setup, vec![hooked_in(2, AgentState::Working)]);
    let moved = slot_of(&mut setup, 2).expect("a slot");
    assert!(moved.contains(&first), "pane 2 took the first slot");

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
        vec![hooked_in(1, AgentState::Working), hooked_in(3, AgentState::Done)],
    );
    assert_eq!(setup.active(), Some(PaneId(3)));

    setup.cx.dispatch_action(NextAgent);
    assert_eq!(setup.active(), Some(PaneId(1)), "from the last to the first");
    setup.cx.dispatch_action(NextAgent);
    assert_eq!(setup.active(), Some(PaneId(3)), "pane 2 has no agent");
    setup.cx.dispatch_action(PreviousAgent);
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.dispatch_action(PreviousAgent);
    assert_eq!(setup.active(), Some(PaneId(3)), "from the first to the last");

    // From a pane without a tab: to the first, or to the last.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(2)));
    setup.cx.dispatch_action(NextAgent);
    assert_eq!(setup.active(), Some(PaneId(1)));
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(2)));
    setup.cx.dispatch_action(PreviousAgent);
    assert_eq!(setup.active(), Some(PaneId(3)));

    // The keys themselves, as the list of the shortcuts names them.
    setup.cx.simulate_keystrokes(mimir_ui::agent_tabs::NEXT_KEYS);
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup
        .cx
        .simulate_keystrokes(mimir_ui::agent_tabs::PREVIOUS_KEYS);
    assert_eq!(setup.active(), Some(PaneId(3)));
}

/// Thirty panes with an agent each, all but pane 1 put away so that no
/// pane is narrower than half the window.
fn open_thirty(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open(cx);
    for pane in 2..=30 {
        setup.split_right(pane);
        setup.cx.dispatch_action(MinimizePane);
        setup.cx.run_until_parked();
    }
    setup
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
        widths.iter().all(|width| (*width - widths[0]).abs() < px(1.)),
        "{widths:?}"
    );

    // More wait than there are slots: the count is a lit lamp.
    let said = (1..=30).map(|pane| hooked_in(pane, AgentState::Waiting)).collect();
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
        vec![hooked_in(1, AgentState::Working), hooked_in(2, AgentState::Working)],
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
        vec![hooked_in(1, AgentState::Working), hooked_in(2, AgentState::Working)],
    );
    gate_says(&mut setup, &[2], mimir_core::access::DeveloperMode::default());

    assert!(tab_of(&mut setup, 2).unasked.is_some());
    assert!(painted_at(&mut setup, "agent-tab-unasked-2").is_some());
    assert!(tab_of(&mut setup, 1).unasked.is_none());
    assert!(painted_at(&mut setup, "agent-tab-unasked-1").is_none());
}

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
    setup.cx.simulate_click(minimise.center(), Modifiers::none());
    assert_eq!(said(&asked), ["minimise"]);

    let maximise = painted_at(&mut setup, "window-maximise").expect("maximise");
    setup.cx.simulate_click(maximise.center(), Modifiers::none());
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
    setup.workspace.update_in(setup.cx, |workspace, window, cx| {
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
        vec![hooked_in(1, AgentState::Working), hooked_in(2, AgentState::Done)],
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
    setup
        .workspace
        .update(setup.cx, |_, cx: &mut gpui::Context<Workspace>| cx.notify());
    setup.cx.run_until_parked();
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
        vec![hooked_in(1, AgentState::Waiting), hooked_in(2, AgentState::Done)],
    );
    let fills = fills_in(&mut setup, strip);
    assert!(fills.contains(&colour(theme::WAITING)));
    assert!(fills
        .iter()
        .all(|fill| [theme::SURFACE_RAISED, theme::WAITING]
            .map(colour)
            .contains(fill)));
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
    let window = setup.cx.update(|window, _| {
        Bounds::new(point(px(0.), px(0.)), window.viewport_size())
    });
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
    let window = setup.cx.update(|window, _| {
        Bounds::new(point(px(0.), px(0.)), window.viewport_size())
    });
    assert!(painted_at(&mut setup, "window-close").is_some());
    assert!(!fills_in(&mut setup, window).contains(&colour(theme::GROUND)));
}

/// Fails if the name of an instance or the word for a run a test drives is
/// lost with the system's bar: where Mimir draws the bar the title stands
/// in the strip, and it never gives way to tabs.
#[gpui::test]
fn the_title_of_the_window_stands_in_the_strip_where_mimir_draws_the_bar(
    cx: &mut TestAppContext,
) {
    let mut setup = open_thirty(cx);
    framed_as(
        &mut setup,
        Framing {
            title: Some("[dev] Mimir (test mode)".to_owned()),
            ..Framing::default()
        },
    );
    // The system's bar shows it: not twice.
    assert!(painted_at(&mut setup, "window-title").is_none());

    own_bar(&mut setup);
    setup.cx.simulate_resize(size(px(640.), px(480.)));
    setup.cx.run_until_parked();
    let said = (1..=30).map(|pane| hooked_in(pane, AgentState::Working)).collect();
    agents(&mut setup, said);

    let title = painted_at(&mut setup, "window-title").expect("the title");
    let strip = strip(&mut setup);
    assert!(title.left() >= strip.left() && title.right() < strip.right());
    // Whole, before the first tab, with thirty agents in a narrow window.
    let first = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.agent_tabs_shown())
        .first()
        .copied()
        .expect("a tab has a slot");
    let first = slot_of(&mut setup, first.0).expect("a slot");
    assert!(title.right() <= first.left());
    assert!(title.size.width > px(100.), "{title:?}");
    // Filled, as the name of an instance is in the sidebar.
    assert!(fills_in(&mut setup, title).contains(&colour(theme::TEXT)));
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
    assert_eq!(
        shown(&mut setup).map(|shown| shown.holds),
        Some(Holds::Own)
    );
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
