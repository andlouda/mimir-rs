// Shared by the test programs of the strip at the top of the window
// (`workspace_agent_tabs.rs`, `workspace_window_bar.rs`) through `include!`,
// after `support/workspace.rs`: how a test frames the window, what it reads
// of the strip, and the recorder that stands in for the window.
//
// The window of GPUI's tests answers "the system draws the bar" until a test
// says otherwise (`own_bar`), and it panics when it is asked to minimise,
// maximise or move: what the strip asks of the window is recorded by `Asked`
// in its place.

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
                // What of it is seen: GPUI paints a line at one edge as the whole
                // rectangle behind a mask.
                let filled = quad
                    .bounds
                    .intersect(&quad.content_mask.bounds)
                    .map(|value| Pixels::from(value.0 / scale));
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

