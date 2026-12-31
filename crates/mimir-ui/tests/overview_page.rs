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
    self, columns, AgentLine, OverviewPage, OverviewPageEvent, OverviewRows, OverviewView,
    PaneMark, Project, Source, TerminalRow,
};
use mimir_ui::page::WIDE_FROM;
use mimir_ui::sidebar::{Manager, ToolCall};
use mimir_ui::theme::{self, AgentKind, AgentState, TextSize, INDENT};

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
    cx.simulate_resize(size(px(WIDE_FROM + 486.), px(900.)));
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

/// The window width of a small laptop screen split in two, and one of the
/// usual size to compare.
const NARROW: f32 = 640.;
const USUAL: f32 = 1200.;

/// Opens the page in a window of this width, at this text size.
fn open_at(
    cx: &mut TestAppContext,
    view: OverviewView,
    width: f32,
    text_size: u32,
) -> (Entity<OverviewPage>, &mut VisualTestContext, Events) {
    let (page, cx, events) = open(cx, view, rows());
    let size_of_text = TextSize::from_pixels(text_size).expect("a step");
    cx.update(|window, _| theme::apply_text_size(size_of_text, window));
    cx.simulate_resize(size(px(width), px(900.)));
    cx.run_until_parked();
    (page, cx, events)
}

/// Whether the first lies inside the second, from top to bottom, give or
/// take a part of a pixel.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    f32::from(inner.top()) >= f32::from(outer.top()) - 0.5
        && f32::from(inner.bottom()) <= f32::from(outer.bottom()) + 0.5
}

/// The columns a row of the view shows, by their tags, read from where
/// they were painted. On the way it checks what holds in every width: the
/// names above the rows show the same columns at the same places, a column
/// with a width has it whole, no cell lies over the one before or beyond
/// its row.
fn shown_columns(cx: &mut VisualTestContext, view: OverviewView, pane: u64) -> Vec<&'static str> {
    let scale = cx.update(|window, _| theme::scale(window));
    let row = row(cx, pane).unwrap_or_else(|| panic!("row {pane}"));
    let head = bounds(cx, "overview-head").expect("the names of the columns");
    let mut shown = Vec::new();
    let mut right_before: Option<f32> = None;
    for column in columns(view) {
        let tag = column.tag;
        let in_head = bounds(cx, &format!("overview-head-{tag}"));
        let in_row = bounds(cx, &format!("overview-{tag}-{pane}"));
        let head_shows = in_head.is_some_and(|cell| inside(cell, head));
        let row_shows = in_row.is_some_and(|cell| inside(cell, row));
        assert_eq!(head_shows, row_shows, "{tag}: the names and the row agree");
        let (Some(name), Some(cell)) = (in_head, in_row) else {
            continue;
        };
        if !row_shows {
            continue;
        }
        let (left, width) = (f32::from(cell.left()), f32::from(cell.size.width));
        assert!(
            (f32::from(name.left()) - left).abs() <= 1.
                && (f32::from(name.size.width) - width).abs() <= 1.,
            "{tag}: the name stands over its cells ({name:?}, {cell:?})"
        );
        if let Some(fixed) = column.width {
            assert!(
                (width - fixed * scale).abs() <= 1.,
                "{tag} is cut: {width} of {}",
                fixed * scale
            );
        }
        assert!(
            left >= f32::from(row.left()) && left + width <= f32::from(row.right()) + 0.5,
            "{tag} lies beyond its row"
        );
        if let Some(before) = right_before {
            assert!(left >= before - 0.5, "{tag} lies over the column before");
        }
        right_before = Some(left + width);
        shown.push(tag);
    }
    shown
}

#[gpui::test]
fn in_a_narrow_window_the_terminals_leave_out_whole_columns_in_the_stated_order(
    cx: &mut TestAppContext,
) {
    let (_page, cx, _events) = open_at(cx, OverviewView::Terminals, NARROW, 14);
    for pane in 1..=3 {
        assert_eq!(
            shown_columns(cx, OverviewView::Terminals, pane),
            ["number", "label", "state", "directory"],
            "row {pane}"
        );
    }
}

#[gpui::test]
fn at_the_largest_text_the_terminals_keep_number_label_and_state(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open_at(cx, OverviewView::Terminals, NARROW, 20);
    assert_eq!(
        shown_columns(cx, OverviewView::Terminals, 1),
        ["number", "label", "state"]
    );
}

#[gpui::test]
fn in_a_narrow_window_the_agents_keep_what_they_do_and_wait_for(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open_at(cx, OverviewView::Agents, NARROW, 14);
    assert_eq!(
        shown_columns(cx, OverviewView::Agents, 3),
        ["number", "label", "agent-state", "waits"]
    );
}

#[gpui::test]
fn at_the_largest_text_the_agents_keep_the_same_columns(cx: &mut TestAppContext) {
    // Even these do not fit beside a label of its least width: the label
    // gets narrower, and the columns that stay keep their widths.
    let (_page, cx, _events) = open_at(cx, OverviewView::Agents, NARROW, 20);
    assert_eq!(
        shown_columns(cx, OverviewView::Agents, 3),
        ["number", "label", "agent-state", "waits"]
    );
}

#[gpui::test]
fn in_a_window_of_the_usual_size_every_column_is_shown(cx: &mut TestAppContext) {
    let (page, cx, _events) = open_at(cx, OverviewView::Terminals, USUAL, 14);
    let every = |view| {
        columns(view)
            .iter()
            .map(|column| column.tag)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shown_columns(cx, OverviewView::Terminals, 1),
        every(OverviewView::Terminals)
    );
    page.update(cx, |page, cx| page.set_view(OverviewView::Agents, cx));
    cx.run_until_parked();
    assert_eq!(
        shown_columns(cx, OverviewView::Agents, 3),
        every(OverviewView::Agents)
    );
}

#[gpui::test]
fn in_a_narrow_window_the_rows_are_still_reached_with_the_keys(cx: &mut TestAppContext) {
    let (page, cx, events) = open_at(cx, OverviewView::Terminals, NARROW, 20);
    give_keyboard(&page, cx);
    cx.simulate_keystrokes("down down");
    assert_eq!(page.read_with(cx, |page, _| page.cursor()), Some(PaneId(3)));
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [OverviewPageEvent::Chosen(PaneId(3))]);
    // And with the pointer: the row is as wide as the table.
    let second = row(cx, 2).expect("the second row");
    click(cx, second);
    assert_eq!(
        events.borrow().last(),
        Some(&OverviewPageEvent::Chosen(PaneId(2)))
    );
}

#[test]
fn the_columns_that_stay_come_first_and_every_name_fits_its_column_in_both_languages() {
    // One cell of the terminal's type is half an indent.
    let cell = INDENT / 2.;
    for view in OverviewView::ALL {
        let columns = columns(view);
        let first_other = columns
            .iter()
            .position(|column| !column.stays)
            .expect("a column that can be left out");
        assert!(
            columns[first_other..].iter().all(|column| !column.stays),
            "{view:?}: the columns that stay stand before the others"
        );
        for tag in ["number", "label"] {
            assert!(columns[..first_other]
                .iter()
                .any(|column| column.tag == tag));
        }
        for column in columns {
            let Some(width) = column.width else {
                continue;
            };
            for locale in ["de", "en"] {
                let name = mimir_ui::text(column.name, locale);
                let room = (width / cell).floor() as usize;
                assert!(
                    name.chars().count() <= room,
                    "{view:?}: \"{name}\" ({locale}) has {room} cells"
                );
            }
        }
    }
    // The order of leaving out, from the right end.
    let order = |view| {
        columns(view)
            .iter()
            .rev()
            .take_while(|column| !column.stays)
            .map(|column| column.tag)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        order(OverviewView::Terminals),
        ["tmux", "folder", "program", "host", "directory"]
    );
    assert_eq!(
        order(OverviewView::Agents),
        ["subagents", "since", "project", "source"]
    );
}

/// Above the table each host says how its hooks stand, in one of three
/// states: on, on without events, off.
#[gpui::test]
fn above_the_table_each_host_says_whether_its_hooks_are_on_on_without_events_or_off(
    cx: &mut TestAppContext,
) {
    use mimir_ui::hooks_page::HooksTag;

    let (page, cx, _events) = open(cx, OverviewView::Terminals, rows());
    assert!(bounds(cx, "overview-host-hooks").is_none(), "no hosts told");

    let told = vec![
        ("pi5".to_owned(), HooksTag::On),
        ("agent-vm".to_owned(), HooksTag::OnWithoutEvents),
        ("build".to_owned(), HooksTag::Off),
    ];
    page.update(cx, |page, cx| page.set_host_hooks(told.clone(), cx));
    cx.run_until_parked();
    assert_eq!(
        page.read_with(cx, |page, _| page.host_hooks().to_vec()),
        told
    );
    let row = bounds(cx, "overview-host-hooks").expect("the row of the hosts");
    for place in 0..3 {
        let tag = bounds(cx, &format!("overview-host-hooks-{place}"))
            .unwrap_or_else(|| panic!("the tag of host {place}"));
        assert!(tag.top() >= row.top() - px(1.) && tag.bottom() <= row.bottom() + px(1.));
    }
    // It stands above the names of the columns.
    let head = bounds(cx, "overview-head").expect("the names of the columns");
    assert!(row.bottom() <= head.top() + px(1.));
    // A narrow page: the sentence of a host takes another line and is not cut at
    // the edge, as seen on 29 December 2026.
    cx.simulate_resize(size(px(150.), px(900.)));
    cx.run_until_parked();
    let row = bounds(cx, "overview-host-hooks").expect("the row of the hosts");
    let tag = bounds(cx, "overview-host-hooks-1").expect("the tag");
    assert!(tag.right() <= row.right() + px(1.), "{tag:?} in {row:?}");

    page.update(cx, |page, cx| page.set_host_hooks(Vec::new(), cx));
    cx.run_until_parked();
    assert!(bounds(cx, "overview-host-hooks").is_none());
}

#[test]
fn every_word_of_the_source_fits_its_column_in_both_languages() {
    let cell = INDENT / 2.;
    let source = columns(OverviewView::Agents)
        .iter()
        .find(|column| column.tag == "source")
        .and_then(|column| column.width)
        .expect("the column of the source");
    let room = (source / cell).floor() as usize;
    for key in ["overview.source_hooks", "overview.source_file"] {
        for locale in ["de", "en"] {
            let word = mimir_ui::text(key, locale);
            assert!(
                word.chars().count() <= room,
                "\"{word}\" ({locale}) has {room} cells"
            );
        }
    }
}

/// How wide the sidebar is where the user has not moved its edge.
const SIDEBAR: f32 = mimir_ui::theme::SIDEBAR_WIDTH;

#[gpui::test]
fn beside_the_sidebar_in_a_window_of_the_usual_size_the_agents_keep_their_source(
    cx: &mut TestAppContext,
) {
    // The page has the room the sidebar leaves: on an SSH host the source
    // (hooks or session file) is what the view is for, so it stands; the
    // subagents give way first, "waits for" still names them.
    let (_page, cx, _events) = open_at(cx, OverviewView::Agents, USUAL - SIDEBAR, 14);
    assert_eq!(
        shown_columns(cx, OverviewView::Agents, 3),
        [
            "number",
            "label",
            "agent-state",
            "waits",
            "source",
            "project",
            "since"
        ]
    );
}

/// How wide a text of so many characters is in the type of the page at
/// this scale. The text system of the tests gives every character of the
/// terminal's type six tenths of the size of the type, as the real one
/// does within a hundredth.
fn text_width(characters: usize, scale: f32) -> f32 {
    characters as f32 * 0.6 * theme::TEXT_SIZE * scale
}

#[gpui::test]
fn the_name_of_the_page_stands_whole_beside_the_sidebar_in_a_narrow_window(
    cx: &mut TestAppContext,
) {
    // The window is 640 pixels wide and the sidebar is shown: the page has
    // what is left. The name must be whole in every language, so it gets
    // at least the width of its longest translation; the band takes a
    // second row for the actions rather than cutting it.
    let longest = ["de", "en"]
        .map(|locale| mimir_ui::text("overview.title", locale).chars().count())
        .into_iter()
        .max()
        .unwrap();
    for text_size in [14, 20] {
        let (_page, cx, _events) =
            open_at(cx, OverviewView::Terminals, NARROW - SIDEBAR, text_size);
        let scale = cx.update(|window, _| theme::scale(window));
        let band = bounds(cx, "overview-band").expect("the band");
        let title = bounds(cx, "overview-title").expect("the name of the page");
        let needed = text_width(longest, scale);
        assert!(
            f32::from(title.size.width) >= needed - 0.5,
            "size {text_size}: the name has {:?}, it needs {needed}",
            title.size.width
        );
        // Every action of the band is whole and inside it, and none lies
        // over the name.
        for (part, characters) in [
            ("overview-view-terminals", "overview.view_terminals"),
            ("overview-view-agents", "overview.view_agents"),
            ("overview-back", "overview.back"),
        ] {
            let action = bounds(cx, part).unwrap_or_else(|| panic!("{part}"));
            let shown = mimir_ui::text(characters, "en").chars().count();
            assert!(
                f32::from(action.size.width) >= text_width(shown, scale) - 0.5,
                "size {text_size}: {part} is cut: {action:?}"
            );
            assert!(
                action.left() >= band.left()
                    && action.right() <= band.right() + px(0.5)
                    && action.top() >= band.top()
                    && action.bottom() <= band.bottom() + px(0.5),
                "size {text_size}: {part} {action:?} in {band:?}"
            );
            let apart = action.left() >= title.right()
                || action.top() >= title.bottom()
                || action.bottom() <= title.top();
            assert!(apart, "size {text_size}: {part} {action:?} over {title:?}");
        }
        // The table starts under the band, however high it got.
        let head = bounds(cx, "overview-head").expect("the names of the columns");
        assert!(head.top() >= band.bottom() - px(1.));
    }
}

#[gpui::test]
fn ctrl_shift_x_asks_to_switch_simple_ai_commands_for_the_row_with_the_cursor(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx, OverviewView::Terminals, rows());
    give_keyboard(&page, cx);

    cx.simulate_keystrokes("down ctrl-shift-x");
    assert_eq!(
        *events.borrow(),
        [OverviewPageEvent::SimpleCommandsRequested(PaneId(2))]
    );
    // The page stays, with the keyboard and its cursor.
    assert!(has_keyboard(&page, cx));
    assert_eq!(page.read_with(cx, |page, _| page.cursor()), Some(PaneId(2)));

    // In the view of the agents the same key works on its rows.
    page.update(cx, |page, cx| page.set_view(OverviewView::Agents, cx));
    cx.run_until_parked();
    give_keyboard(&page, cx);
    let first = page.read_with(cx, |page, _| page.cursor()).expect("a row");
    cx.simulate_keystrokes("ctrl-shift-x");
    assert_eq!(
        events.borrow().last(),
        Some(&OverviewPageEvent::SimpleCommandsRequested(first))
    );
}

#[gpui::test]
fn a_pane_whose_simple_commands_run_unasked_says_so_in_its_state(cx: &mut TestAppContext) {
    assert_eq!(
        overview_page::marks_text(&[PaneMark::SimpleCommandsUnasked]),
        "AI unasked"
    );
    assert_eq!(
        overview_page::marks_text(&[PaneMark::Minimized, PaneMark::SimpleCommandsUnasked]),
        "minimised, AI unasked"
    );
    for locale in ["de", "en"] {
        let text = mimir_ui::text("overview.state_simple_unasked", locale);
        assert!(
            text != "overview.state_simple_unasked" && !text.is_empty(),
            "{locale}"
        );
    }
    let rows = OverviewRows {
        terminals: vec![terminal(1, "bash", vec![PaneMark::SimpleCommandsUnasked])],
        agents: Vec::new(),
    };
    let (_page, cx, _events) = open(cx, OverviewView::Terminals, rows);
    assert!(bounds(cx, "overview-state-1").is_some());
}

// What a profile is for (`docs/SPEC.md`, "SSH und Persistenz", "Wofür ein
// Profil ist"): a pane of a server says so first in its state.

#[gpui::test]
fn a_pane_of_a_server_says_server_first_in_its_state(cx: &mut TestAppContext) {
    assert_eq!(
        overview_page::marks_text(&[PaneMark::Server, PaneMark::Isolated]),
        "server, isolated"
    );
    let mut rows = rows();
    rows.terminals[2].marks = vec![PaneMark::Server, PaneMark::Isolated];
    for text_size in [14, 20] {
        let (_page, cx, _events) = open(cx, OverviewView::Terminals, rows.clone());
        let size_of_text = TextSize::from_pixels(text_size).expect("a step");
        cx.update(|window, _| theme::apply_text_size(size_of_text, window));
        cx.simulate_resize(size(px(NARROW), px(900.)));
        cx.run_until_parked();
        // The state is one of the columns that always stay.
        assert!(
            shown_columns(cx, OverviewView::Terminals, 3).contains(&"state"),
            "at {text_size}"
        );
    }
}

/// Seen on 30 December 2026 at 640 pixels with the sidebar and the largest
/// text: the page has 375 pixels there, and even the columns that stay do
/// not fit. "Pane" and "State" lay over each other, and "Waits for" was cut
/// at the edge. Fails if a column that stays keeps its width where there is
/// no room for it, or if the label is squeezed to nothing.
#[gpui::test]
fn where_even_the_columns_that_stay_have_no_room_none_lies_over_another(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open_at(cx, OverviewView::Agents, 375., 20);
    let head = bounds(cx, "overview-head").expect("the names of the columns");
    let mut right_before = f32::from(head.left());
    for tag in ["number", "label", "agent-state", "waits"] {
        let name = format!("overview-head-{tag}");
        let cell = bounds(cx, &name).unwrap_or_else(|| panic!("no {name}"));
        let (left, right) = (f32::from(cell.left()), f32::from(cell.right()));
        assert!(
            left >= right_before - 0.5,
            "{tag} lies over the column before: {cell:?}"
        );
        assert!(
            right <= f32::from(head.right()) + 0.5,
            "{tag} runs past the edge: {cell:?} in {head:?}"
        );
        assert!(right - left >= 1., "{tag} has no room at all: {cell:?}");
        right_before = right;
    }
}
