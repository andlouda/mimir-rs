//! The page "Overview": its two views, its rows, and the way from a row to
//! its pane, with the pointer and with the keyboard.
//!
//! Where things are comes from where the page says they are, never from
//! fixed pixel values.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    px, size, Bounds, Entity, Focusable, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext,
};
use mimir_proto::{PaneId, WaitsFor};
use mimir_ui::overview_page::{
    self, AgentLine, OverviewPage, OverviewPageEvent, OverviewRows, OverviewView, PaneMark,
    Project, Source, TerminalRow,
};
use mimir_ui::page::WIDE_FROM;
use mimir_ui::sidebar::{Manager, ToolCall};
use mimir_ui::theme::{AgentKind, AgentState};

type Events = Rc<RefCell<Vec<OverviewPageEvent>>>;

/// A window with nothing but the page in it, wide enough for the rail. The
/// keyboard is nowhere until a test gives it to the page.
fn open(
    cx: &mut TestAppContext,
    view: OverviewView,
    rows: OverviewRows,
) -> (Entity<OverviewPage>, &mut VisualTestContext, Events) {
    cx.update(overview_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| OverviewPage::new(view, rows, cx));
    cx.simulate_resize(size(px(WIDE_FROM + 300.), px(900.)));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &OverviewPageEvent, _| {
            events.borrow_mut().push(*event)
        })
        .detach();
    });
    cx.run_until_parked();
    (page, cx, events)
}

fn terminal(pane: u64, label: &str, marks: Vec<PaneMark>) -> TerminalRow {
    TerminalRow {
        pane: PaneId(pane),
        number: pane as usize,
        label: label.to_owned(),
        host: "pi5".to_owned(),
        directory: Some("~/mimir".to_owned()),
        program: Some("bash".to_owned()),
        tmux: true,
        folder: None,
        marks,
    }
}

fn agent(pane: u64, isolated: bool) -> AgentLine {
    AgentLine {
        pane: PaneId(pane),
        number: pane as usize,
        label: "Claude Code".to_owned(),
        project: Some(Project::Directory("mimir".to_owned())),
        kind: AgentKind::ClaudeCode,
        state: Some(AgentState::Working),
        manager: Manager {
            subagents: 2,
            waits_for: Some(WaitsFor::Subagents),
        },
        tool: Some(ToolCall {
            name: "Agent".to_owned(),
            running_for: Some(Duration::from_secs(42)),
        }),
        source: Source::Hooks,
        isolated,
        minimized: false,
    }
}

/// Three panes: one that runs, one minimised, one isolated with an agent.
fn rows() -> OverviewRows {
    OverviewRows {
        terminals: vec![
            terminal(1, "bash · mimir", Vec::new()),
            terminal(2, "bash · notes", vec![PaneMark::Minimized]),
            terminal(3, "Claude Code (isolated)", vec![PaneMark::Isolated]),
        ],
        agents: vec![agent(3, true)],
    }
}

fn bounds(cx: &mut VisualTestContext, name: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(name.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn row(cx: &mut VisualTestContext, pane: u64) -> Option<Bounds<Pixels>> {
    bounds(cx, &format!("overview-row-{pane}"))
}

fn click(cx: &mut VisualTestContext, at: Bounds<Pixels>) {
    cx.simulate_click(at.center(), Modifiers::none());
}

fn has_keyboard(page: &Entity<OverviewPage>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| page.focus_handle(cx).is_focused(window))
}

fn give_keyboard(page: &Entity<OverviewPage>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| page.focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
}

fn view(page: &Entity<OverviewPage>, cx: &mut VisualTestContext) -> OverviewView {
    page.read_with(cx, |page, _| page.view())
}

#[gpui::test]
fn the_terminals_are_shown_a_row_each_one_under_the_other(cx: &mut TestAppContext) {
    let (_page, cx, events) = open(cx, OverviewView::Terminals, rows());

    let band = bounds(cx, "overview-band").expect("the band");
    let head = bounds(cx, "overview-head").expect("the names of the columns");
    let rows: Vec<Bounds<Pixels>> = (1..=3)
        .map(|pane| row(cx, pane).unwrap_or_else(|| panic!("row {pane}")))
        .collect();
    // Under the band, the names first, then the rows in their order.
    assert!(head.top() >= band.bottom() - px(1.));
    assert!(rows[0].top() >= head.bottom() - px(1.));
    assert!(rows[1].top() >= rows[0].bottom() - px(1.));
    assert!(rows[2].top() >= rows[1].bottom() - px(1.));
    // Every row says its state; the agents are not shown in this view.
    for pane in 1..=3 {
        assert!(bounds(cx, &format!("overview-state-{pane}")).is_some());
        assert!(bounds(cx, &format!("overview-label-{pane}")).is_some());
    }
    assert!(bounds(cx, "overview-agent-state-3").is_none());
    assert!(bounds(cx, "overview-empty").is_none());
    // The chosen view has its bar; the other none.
    assert!(bounds(cx, "overview-view-chosen-terminals").is_some());
    assert!(bounds(cx, "overview-view-chosen-agents").is_none());
    // The notes stand in the rail of a wide window.
    assert!(bounds(cx, "overview-rail").is_some());
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_click_on_the_other_view_switches_to_it_and_says_so(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, OverviewView::Terminals, rows());

    let agents = bounds(cx, "overview-view-agents").expect("the button for the agents");
    click(cx, agents);

    assert_eq!(view(&page, cx), OverviewView::Agents);
    assert_eq!(
        *events.borrow(),
        [OverviewPageEvent::ViewChosen(OverviewView::Agents)]
    );
    // One row: the agent of pane 3, with what it does.
    assert!(row(cx, 3).is_some());
    assert!(row(cx, 1).is_none());
    for part in [
        "overview-agent-state-3",
        "overview-subagents-3",
        "overview-waits-3",
        "overview-source-3",
    ] {
        assert!(bounds(cx, part).is_some(), "{part}");
    }
    assert!(bounds(cx, "overview-view-chosen-agents").is_some());
    assert!(bounds(cx, "overview-view-chosen-terminals").is_none());

    // The view that is shown already asks for nothing.
    events.borrow_mut().clear();
    let agents = bounds(cx, "overview-view-agents").expect("the button for the agents");
    click(cx, agents);
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_click_on_a_row_asks_for_its_pane(cx: &mut TestAppContext) {
    let (_page, cx, events) = open(cx, OverviewView::Terminals, rows());

    let minimised = row(cx, 2).expect("the row of the minimised pane");
    click(cx, minimised);

    assert_eq!(*events.borrow(), [OverviewPageEvent::Chosen(PaneId(2))]);
}

#[gpui::test]
fn the_arrow_keys_move_the_cursor_and_enter_asks_for_its_pane(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, OverviewView::Terminals, rows());
    give_keyboard(&page, cx);
    assert_eq!(page.read_with(cx, |page, _| page.cursor()), Some(PaneId(1)));

    cx.simulate_keystrokes("down down down up");
    assert_eq!(page.read_with(cx, |page, _| page.cursor()), Some(PaneId(2)));

    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [OverviewPageEvent::Chosen(PaneId(2))]);

    cx.simulate_keystrokes("escape");
    assert_eq!(
        *events.borrow(),
        [
            OverviewPageEvent::Chosen(PaneId(2)),
            OverviewPageEvent::Closed
        ]
    );
}

#[gpui::test]
fn tab_reaches_the_views_where_the_arrow_keys_switch_them(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, OverviewView::Terminals, rows());
    give_keyboard(&page, cx);

    cx.simulate_keystrokes("tab");
    assert!(!has_keyboard(&page, cx));
    assert!(cx.update(|window, cx| page.read(cx).switch_has_keyboard(window)));

    cx.simulate_keystrokes("right");
    assert_eq!(view(&page, cx), OverviewView::Agents);
    // Enter there switches as well, and goes to no pane.
    cx.simulate_keystrokes("enter");
    assert_eq!(view(&page, cx), OverviewView::Terminals);
    assert_eq!(
        *events.borrow(),
        [
            OverviewPageEvent::ViewChosen(OverviewView::Agents),
            OverviewPageEvent::ViewChosen(OverviewView::Terminals)
        ]
    );

    cx.simulate_keystrokes("tab");
    assert!(has_keyboard(&page, cx));
}

#[gpui::test]
fn the_back_button_asks_to_leave(cx: &mut TestAppContext) {
    let (_page, cx, events) = open(cx, OverviewView::Agents, rows());
    let back = bounds(cx, "overview-back").expect("the way back");
    cx.simulate_mouse_down(back.center(), MouseButton::Left, Modifiers::none());
    assert_eq!(*events.borrow(), [OverviewPageEvent::Closed]);
}

#[gpui::test]
fn an_isolated_pane_is_listed_and_marked_in_both_views(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, OverviewView::Terminals, rows());
    let isolated = page.read_with(cx, |page, _| {
        page.rows()
            .terminals
            .iter()
            .find(|row| row.pane == PaneId(3))
            .map(|row| row.marks.clone())
    });
    assert_eq!(isolated, Some(vec![PaneMark::Isolated]));
    assert!(row(cx, 3).is_some());
    assert_eq!(overview_page::marks_text(&[PaneMark::Isolated]), "isolated");

    page.update(cx, |page, cx| page.set_view(OverviewView::Agents, cx));
    cx.run_until_parked();
    assert!(row(cx, 3).is_some());
    assert!(page.read_with(cx, |page, _| page.rows().agents[0].isolated));
}

#[gpui::test]
fn an_empty_view_says_so_in_one_sentence(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, OverviewView::Agents, OverviewRows::default());
    assert!(bounds(cx, "overview-empty").is_some());
    assert!(bounds(cx, "overview-head").is_some());

    page.update(cx, |page, cx| page.set_view(OverviewView::Terminals, cx));
    cx.run_until_parked();
    assert!(bounds(cx, "overview-empty").is_some());

    // Rows that come take its place, and the cursor goes to the first.
    page.update(cx, |page, cx| page.set_rows(rows(), cx));
    cx.run_until_parked();
    assert!(bounds(cx, "overview-empty").is_none());
    assert_eq!(page.read_with(cx, |page, _| page.cursor()), Some(PaneId(1)));
}

#[test]
fn every_text_of_the_page_is_there_in_german_and_english() {
    let keys = [
        "sidebar.overview",
        "overview.title",
        "overview.view_terminals",
        "overview.view_agents",
        "overview.back",
        "overview.no_panes",
        "overview.no_agents",
        "overview.state_isolated",
        "overview.source_hooks",
        "overview.source_file",
        "overview.note_what",
        "overview.note_keys",
        "overview.note_source",
    ];
    for key in keys {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(text != key && !text.is_empty(), "{key} in {locale}");
        }
    }
    assert_eq!(mimir_ui::text("overview.title", "de"), "Übersicht");
    assert_eq!(mimir_ui::text("overview.view_agents", "de"), "Agenten");
}
