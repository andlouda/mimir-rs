//! The sidebar: agents by host and directory, the lamp that says who waits,
//! folding, and the keyboard in the list.
//!
//! What the sidebar paints is read from the frame: a lit lamp, the picked-out
//! line and the outline of the cursor are rectangles in a colour of the
//! theme. Positions come from where the sidebar says its rows are, never
//! from fixed pixel values.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    point, px, Bounds, Entity, Focusable, Hsla, Modifiers, Pixels, ScrollDelta, ScrollEvent,
    TestAppContext, VisualContext, VisualTestContext,
};
use mimir_proto::PaneId;
use mimir_ui::sidebar::{
    self, format_duration, lamp_text, visible_lines, waiting_count, AgentRow, DirectoryGroup,
    Folded, HostGroup, Line, Overview, Sidebar, SidebarEvent, Tally, Target, ToolCall,
};
use mimir_ui::theme::{AgentKind, AgentState, FAILED, SURFACE_RAISED, TEXT, WAITING};

/// A pane with an agent in the given state.
fn agent(pane: u64, label: &str, state: AgentState) -> AgentRow {
    AgentRow {
        pane: PaneId(pane),
        label: label.into(),
        agent: Some(AgentKind::ClaudeCode),
        state: Some(state),
        tool: None,
        minimized: false,
        digit: None,
    }
}

/// A pane in which no agent runs.
fn shell(pane: u64, title: &str) -> AgentRow {
    AgentRow {
        pane: PaneId(pane),
        label: title.into(),
        agent: None,
        state: None,
        tool: None,
        minimized: false,
        digit: None,
    }
}

// Two hosts, three directories, four panes; nobody waits. The lines, with
// everything open:
//
//   0  pi5
//   1    ~/mimir
//   2      main         pane 1, runs a tool
//   3      fix-paste    pane 2, done
//   4    ~/notes
//   5      zsh          pane 3, no agent
//   6  build
//   7    /srv/app
//   8      release      pane 4, works
fn overview() -> Overview {
    let main = AgentRow {
        tool: Some(ToolCall {
            name: "Bash".into(),
            summary: "cargo test".into(),
            running_for: Duration::from_secs(7),
        }),
        ..agent(1, "main", AgentState::Working)
    };
    Overview {
        hosts: vec![
            HostGroup {
                host: "pi5".into(),
                directories: vec![
                    DirectoryGroup {
                        path: "~/mimir".into(),
                        rows: vec![main, agent(2, "fix-paste", AgentState::Done)],
                    },
                    DirectoryGroup {
                        path: "~/notes".into(),
                        rows: vec![shell(3, "zsh")],
                    },
                ],
            },
            HostGroup {
                host: "build".into(),
                directories: vec![DirectoryGroup {
                    path: "/srv/app".into(),
                    rows: vec![agent(4, "release", AgentState::Working)],
                }],
            },
        ],
    }
}

/// The overview with the agent of one pane in another state.
fn with_state(mut overview: Overview, pane: u64, state: AgentState) -> Overview {
    let rows = overview
        .hosts
        .iter_mut()
        .flat_map(|host| &mut host.directories)
        .flat_map(|directory| &mut directory.rows);
    for row in rows {
        if row.pane == PaneId(pane) {
            row.agent = Some(AgentKind::ClaudeCode);
            row.state = Some(state);
        }
    }
    overview
}

/// One directory with so many panes that the list is longer than the window.
/// Line 0 is the host, line 1 the directory, line `n + 1` pane `n`.
fn long_overview(panes: u64) -> Overview {
    Overview {
        hosts: vec![HostGroup {
            host: "pi5".into(),
            directories: vec![DirectoryGroup {
                path: "~/mimir".into(),
                rows: (1..=panes)
                    .map(|pane| agent(pane, &format!("worktree-{pane}"), AgentState::Done))
                    .collect(),
            }],
        }],
    }
}

fn host(name: &str) -> Target {
    Target::Host(name.into())
}

fn directory(host: &str, path: &str) -> Target {
    Target::Directory {
        host: host.into(),
        path: path.into(),
    }
}

fn pane(pane: u64) -> Target {
    Target::Pane(PaneId(pane))
}

/// The lines as text, indented by their depth, so that a list reads in a
/// test the way it reads in the sidebar.
fn listing(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            let (name, folded) = match line {
                Line::Host { host, folded, .. } => (host.as_str(), *folded),
                Line::Directory { path, folded, .. } => (path.as_str(), *folded),
                Line::Agent(row) | Line::Pane(row) => (row.label.as_str(), false),
            };
            let indent = "  ".repeat(line.depth());
            let folded = if folded { " [folded]" } else { "" };
            format!("{indent}{name}{folded}")
        })
        .collect()
}

#[test]
fn only_agents_that_wait_are_counted() {
    assert_eq!(waiting_count(&Overview::default()), 0);
    assert_eq!(
        waiting_count(&overview()),
        0,
        "working and done do not wait"
    );

    let one = with_state(overview(), 2, AgentState::Waiting);
    assert_eq!(waiting_count(&one), 1);

    // Over all hosts, and a failed agent is not one that waits.
    let two = with_state(one, 4, AgentState::Waiting);
    let two = with_state(two, 1, AgentState::Failed);
    assert_eq!(waiting_count(&two), 2);
}

#[test]
fn an_open_overview_lists_hosts_directories_and_agents_in_their_order() {
    let lines = visible_lines(&overview(), &Folded::default());

    assert_eq!(
        listing(&lines),
        [
            "pi5",
            "  ~/mimir",
            "    main",
            "    fix-paste",
            "  ~/notes",
            "    zsh",
            "build",
            "  /srv/app",
            "    release",
        ]
    );
    assert_eq!(lines[0].target(), host("pi5"));
    assert_eq!(lines[1].target(), directory("pi5", "~/mimir"));
    assert_eq!(lines[3].target(), pane(2));
}

#[test]
fn panes_whose_directory_is_not_known_stand_under_their_host_without_a_line_for_it() {
    let overview = Overview {
        hosts: vec![HostGroup {
            host: "pi5".into(),
            directories: vec![
                DirectoryGroup {
                    path: String::new(),
                    rows: vec![shell(1, "Shell"), shell(2, "vim")],
                },
                DirectoryGroup {
                    path: "~/mimir".into(),
                    rows: vec![shell(3, "zsh")],
                },
            ],
        }],
    };

    let lines = visible_lines(&overview, &Folded::default());

    assert_eq!(
        listing(&lines),
        ["pi5", "  Shell", "  vim", "  ~/mimir", "    zsh"]
    );
}

#[test]
fn a_folded_directory_hides_its_agents_and_nothing_else() {
    let mut folded = Folded::default();
    folded.set_directory("pi5", "~/mimir", true);

    assert_eq!(
        listing(&visible_lines(&overview(), &folded)),
        [
            "pi5",
            "  ~/mimir [folded]",
            "  ~/notes",
            "    zsh",
            "build",
            "  /srv/app",
            "    release",
        ]
    );
}

#[test]
fn a_folded_host_hides_its_directories_and_their_agents() {
    let mut folded = Folded::default();
    folded.set_host("pi5", true);
    // What is folded inside a folded host does not matter until it opens.
    folded.set_directory("pi5", "~/notes", true);

    assert_eq!(
        listing(&visible_lines(&overview(), &folded)),
        ["pi5 [folded]", "build", "  /srv/app", "    release"]
    );

    folded.set_host("pi5", false);
    assert_eq!(
        listing(&visible_lines(&overview(), &folded)),
        [
            "pi5",
            "  ~/mimir",
            "    main",
            "    fix-paste",
            "  ~/notes [folded]",
            "build",
            "  /srv/app",
            "    release",
        ]
    );
}

#[test]
fn a_directory_is_folded_on_its_host_only() {
    let mut overview = overview();
    // The same path on the other host.
    overview.hosts[1].directories[0].path = "~/mimir".into();
    let mut folded = Folded::default();
    folded.set_directory("build", "~/mimir", true);

    assert_eq!(
        listing(&visible_lines(&overview, &folded)),
        [
            "pi5",
            "  ~/mimir",
            "    main",
            "    fix-paste",
            "  ~/notes",
            "    zsh",
            "build",
            "  ~/mimir [folded]",
        ]
    );
}

#[test]
fn a_group_knows_how_many_of_its_agents_wait_and_how_many_failed() {
    let overview = with_state(overview(), 1, AgentState::Waiting);
    let overview = with_state(overview, 2, AgentState::Failed);
    let mut folded = Folded::default();
    folded.set_host("pi5", true);

    let lines = visible_lines(&overview, &folded);

    let on_host = Tally {
        rows: 3,
        waiting: 1,
        failed: 1,
    };
    assert_eq!(
        lines[0],
        Line::Host {
            host: "pi5".into(),
            folded: true,
            tally: on_host,
        }
    );
    // Amber goes before red: whoever waits is held up.
    assert_eq!(on_host.lamp(), Some((WAITING, 1)));
    let failed_only = Tally {
        rows: 3,
        waiting: 0,
        failed: 2,
    };
    assert_eq!(failed_only.lamp(), Some((FAILED, 2)));
    let quiet = Tally {
        rows: 3,
        waiting: 0,
        failed: 0,
    };
    assert_eq!(quiet.lamp(), None);
}

#[test]
fn a_duration_is_written_in_its_two_largest_units() {
    let written = |seconds: u64| format_duration(Duration::from_secs(seconds));

    assert_eq!(written(0), "0 s");
    assert_eq!(written(7), "7 s");
    assert_eq!(written(59), "59 s");
    assert_eq!(written(60), "1 min 00 s");
    assert_eq!(written(185), "3 min 05 s");
    assert_eq!(written(3599), "59 min 59 s");
    assert_eq!(written(3600), "1 h 00 min");
    assert_eq!(written(3720), "1 h 02 min");
    // There is no unit above the hour.
    assert_eq!(written(86_400), "24 h 00 min");
    assert_eq!(written(90_061), "25 h 01 min");
    // Parts of a second do not count.
    assert_eq!(format_duration(Duration::from_millis(7_900)), "7 s");
}

#[test]
fn the_lamp_says_how_many_agents_wait() {
    assert_eq!(lamp_text(0), "Nobody waits");
    assert_eq!(lamp_text(1), "1 agent waits for you");
    assert_eq!(lamp_text(2), "2 agents wait for you");
    assert_eq!(lamp_text(12), "12 agents wait for you");
}

#[test]
fn the_texts_of_the_sidebar_exist_in_german_and_english() {
    let text = mimir_ui::text;

    assert_eq!(text("sidebar.waiting_none", "de"), "Niemand wartet");
    assert_eq!(text("sidebar.waiting_none", "en"), "Nobody waits");
    assert_eq!(text("sidebar.waiting_one", "de"), "1 Agent wartet auf dich");
    assert_eq!(text("sidebar.waiting_one", "en"), "1 agent waits for you");
    assert_eq!(
        text("sidebar.waiting_many", "de"),
        "%{count} Agenten warten auf dich"
    );
    assert_eq!(
        text("sidebar.waiting_many", "en"),
        "%{count} agents wait for you"
    );
    // The units of a duration are the same signs in both languages.
    for locale in ["de", "en"] {
        assert_eq!(text("sidebar.duration_seconds", locale), "%{seconds} s");
        assert_eq!(
            text("sidebar.duration_minutes", locale),
            "%{minutes} min %{seconds} s"
        );
        assert_eq!(
            text("sidebar.duration_hours", locale),
            "%{hours} h %{minutes} min"
        );
    }
}

type Events = Rc<RefCell<Vec<SidebarEvent>>>;

/// A window with nothing but the sidebar in it. The keyboard is nowhere
/// until a test gives it to the sidebar.
fn open(
    cx: &mut TestAppContext,
    overview: Overview,
) -> (Entity<Sidebar>, &mut VisualTestContext, Events) {
    cx.update(sidebar::init);
    let (sidebar, cx) = cx.add_window_view(|_window, cx| Sidebar::new(cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&sidebar, move |_, event: &SidebarEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview, cx));
    (sidebar, cx, events)
}

fn shown(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext) -> Vec<String> {
    sidebar.read_with(cx, |sidebar, _| listing(&sidebar.lines()))
}

fn cursor(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext) -> Option<Target> {
    sidebar.read_with(cx, |sidebar, _| sidebar.cursor())
}

fn has_keyboard(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| sidebar.focus_handle(cx).is_focused(window))
}

/// Where the whole sidebar was painted.
fn room(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds("sidebar").expect("the sidebar was painted")
}

/// Where the lamp row was painted.
fn lamp_row(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds("sidebar-lamp")
        .expect("the lamp row was painted")
}

/// Where a line of the list was painted, counted from the top of the list.
fn line_row(cx: &mut VisualTestContext, index: usize) -> Bounds<Pixels> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(format!("sidebar-line-{index}").into_boxed_str());
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("the list has no line {index}"))
}

fn click(cx: &mut VisualTestContext, row: Bounds<Pixels>) {
    cx.simulate_click(row.center(), Modifiers::none());
}

fn click_line(cx: &mut VisualTestContext, index: usize) {
    let row = line_row(cx, index);
    click(cx, row);
}

/// Every rectangle of the frame in a colour of the theme, as a background
/// or as a border, in logical pixels.
fn painted(cx: &mut VisualTestContext, colour: u32) -> Vec<Bounds<Pixels>> {
    let colour: Hsla = gpui::rgb(colour).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| {
                quad.background.as_solid() == Some(colour) || quad.border_color == colour
            })
            .map(|quad| quad.bounds.map(|value| Pixels::from(value.0 / scale)))
            .collect()
    })
}

/// Whether two positions are the same but for rounding to device pixels.
fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 1.
}

/// Whether something inside a row is lit in a colour: a tile, or the number
/// on a folded group.
fn lit(cx: &mut VisualTestContext, colour: u32, row: Bounds<Pixels>) -> bool {
    let slack = px(1.);
    painted(cx, colour).into_iter().any(|tile| {
        tile.left() >= row.left() - slack
            && tile.top() >= row.top() - slack
            && tile.right() <= row.right() + slack
            && tile.bottom() <= row.bottom() + slack
    })
}

/// Whether a whole row is painted in a colour: its background, or the
/// outline around it.
fn covered(cx: &mut VisualTestContext, colour: u32, row: Bounds<Pixels>) -> bool {
    painted(cx, colour).into_iter().any(|quad| {
        near(quad.left(), row.left())
            && near(quad.top(), row.top())
            && near(quad.right(), row.right())
            && near(quad.bottom(), row.bottom())
    })
}

#[gpui::test]
fn the_lamp_is_dark_and_does_nothing_while_nobody_waits(cx: &mut TestAppContext) {
    let (_sidebar, cx, events) = open(cx, overview());
    let lamp = lamp_row(cx);
    assert!(!lit(cx, WAITING, lamp));

    click(cx, lamp);

    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_lamp_is_lit_while_an_agent_waits_and_a_click_asks_for_the_inbox(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_state(overview(), 2, AgentState::Waiting));
    let lamp = lamp_row(cx);
    assert!(lit(cx, WAITING, lamp));

    click(cx, lamp);

    assert_eq!(*events.borrow(), [SidebarEvent::InboxRequested]);
    assert!(
        !has_keyboard(&sidebar, cx),
        "where the keyboard goes is up to the owner"
    );
}

#[gpui::test]
fn the_lamp_goes_dark_when_the_last_agent_no_longer_waits(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_state(overview(), 2, AgentState::Waiting));
    let lamp = lamp_row(cx);
    assert!(lit(cx, WAITING, lamp));

    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview(), cx));

    assert!(!lit(cx, WAITING, lamp));
    click(cx, lamp);
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_click_on_the_line_of_an_agent_chooses_its_pane(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());

    click_line(cx, 3);

    assert_eq!(*events.borrow(), [SidebarEvent::PaneChosen(PaneId(2))]);
    assert!(
        !has_keyboard(&sidebar, cx),
        "the owner gives the keyboard to the pane, it does not stop here"
    );

    // A pane without an agent is chosen the same way.
    click_line(cx, 5);
    assert_eq!(
        *events.borrow(),
        [
            SidebarEvent::PaneChosen(PaneId(2)),
            SidebarEvent::PaneChosen(PaneId(3))
        ]
    );
}

#[gpui::test]
fn an_agent_that_waits_or_has_failed_is_a_lit_tile_in_its_line(cx: &mut TestAppContext) {
    let overview = with_state(overview(), 2, AgentState::Waiting);
    let overview = with_state(overview, 4, AgentState::Failed);
    let (_sidebar, cx, _events) = open(cx, overview);
    let working = line_row(cx, 2);
    let waiting = line_row(cx, 3);
    let failed = line_row(cx, 8);

    assert!(lit(cx, WAITING, waiting));
    assert!(!lit(cx, FAILED, waiting));
    assert!(lit(cx, FAILED, failed));
    assert!(!lit(cx, WAITING, failed));
    assert!(!lit(cx, WAITING, working), "work lights no lamp");
    assert!(!lit(cx, FAILED, working), "work lights no lamp");
}

#[gpui::test]
fn the_line_of_the_active_pane_is_picked_out(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, overview());
    let first = line_row(cx, 2);
    let second = line_row(cx, 3);
    assert!(!covered(cx, SURFACE_RAISED, first));

    sidebar.update(cx, |sidebar, cx| sidebar.set_active(Some(PaneId(1)), cx));
    assert!(covered(cx, SURFACE_RAISED, first));
    assert!(!covered(cx, SURFACE_RAISED, second));

    sidebar.update(cx, |sidebar, cx| sidebar.set_active(Some(PaneId(2)), cx));
    assert!(!covered(cx, SURFACE_RAISED, first));
    assert!(covered(cx, SURFACE_RAISED, second));

    sidebar.update(cx, |sidebar, cx| sidebar.set_active(None, cx));
    assert!(!covered(cx, SURFACE_RAISED, second));
}

#[gpui::test]
fn the_line_under_the_pointer_is_picked_out(cx: &mut TestAppContext) {
    let (_sidebar, cx, _events) = open(cx, overview());
    let one = line_row(cx, 5);
    let other = line_row(cx, 8);
    assert!(!covered(cx, SURFACE_RAISED, one));

    cx.simulate_mouse_move(one.center(), None, Modifiers::none());
    assert!(covered(cx, SURFACE_RAISED, one));

    cx.simulate_mouse_move(other.center(), None, Modifiers::none());
    assert!(!covered(cx, SURFACE_RAISED, one));
    assert!(covered(cx, SURFACE_RAISED, other));
}

#[gpui::test]
fn a_click_on_a_host_folds_it_and_another_click_unfolds_it(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());

    click_line(cx, 0);
    assert_eq!(
        shown(&sidebar, cx),
        ["pi5 [folded]", "build", "  /srv/app", "    release"]
    );
    assert!(
        has_keyboard(&sidebar, cx),
        "a click that stays in the list brings the keyboard"
    );

    click_line(cx, 0);
    assert_eq!(
        shown(&sidebar, cx),
        listing(&visible_lines(&overview(), &Folded::default()))
    );
    assert_eq!(*events.borrow(), [], "folding is nobody else's business");
}

#[gpui::test]
fn a_click_on_a_directory_folds_only_that_directory(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, overview());

    click_line(cx, 1);

    assert_eq!(
        shown(&sidebar, cx),
        [
            "pi5",
            "  ~/mimir [folded]",
            "  ~/notes",
            "    zsh",
            "build",
            "  /srv/app",
            "    release",
        ]
    );
    // The line under the folded directory has moved up and still works.
    click_line(cx, 2);
    assert_eq!(
        shown(&sidebar, cx),
        [
            "pi5",
            "  ~/mimir [folded]",
            "  ~/notes [folded]",
            "build",
            "  /srv/app",
            "    release",
        ]
    );
}

#[gpui::test]
fn what_is_folded_stays_folded_when_a_new_overview_comes(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, overview());
    click_line(cx, 0);
    click_line(cx, 2);
    let folded = ["pi5 [folded]", "build", "  /srv/app [folded]"];
    assert_eq!(shown(&sidebar, cx), folded);

    // The same groups with other things in them.
    let mut next = with_state(overview(), 2, AgentState::Waiting);
    next.hosts[1].directories[0]
        .rows
        .push(agent(5, "hotfix", AgentState::Working));
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(next, cx));
    assert_eq!(shown(&sidebar, cx), folded);

    // A host that was gone for a while comes back the way it was left.
    let mut without_build = overview();
    without_build.hosts.pop();
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(without_build, cx));
    assert_eq!(shown(&sidebar, cx), ["pi5 [folded]"]);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview(), cx));
    assert_eq!(shown(&sidebar, cx), folded);
}

#[gpui::test]
fn a_folded_group_still_shows_that_an_agent_in_it_waits(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, with_state(overview(), 2, AgentState::Waiting));
    let host_line = line_row(cx, 0);
    let directory_line = line_row(cx, 1);
    // Open, the groups are dark: the lit tile is the agent's own line.
    assert!(!lit(cx, WAITING, host_line));
    assert!(!lit(cx, WAITING, directory_line));

    click(cx, directory_line);
    assert_eq!(shown(&sidebar, cx)[1], "  ~/mimir [folded]");
    assert!(lit(cx, WAITING, directory_line));
    assert!(!lit(cx, WAITING, host_line));

    click(cx, host_line);
    assert_eq!(shown(&sidebar, cx)[0], "pi5 [folded]");
    assert!(lit(cx, WAITING, host_line));
    let lamp = lamp_row(cx);
    assert!(lit(cx, WAITING, lamp), "and the lamp row stays lit");
}

#[gpui::test]
fn a_folded_group_shows_a_failure_only_while_nobody_in_it_waits(cx: &mut TestAppContext) {
    let failed = with_state(overview(), 1, AgentState::Failed);
    let (sidebar, cx, _events) = open(cx, failed.clone());
    click_line(cx, 0);
    let host_line = line_row(cx, 0);
    assert!(lit(cx, FAILED, host_line));
    assert!(!lit(cx, WAITING, host_line));

    let waiting_too = with_state(failed, 2, AgentState::Waiting);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(waiting_too, cx));
    assert!(lit(cx, WAITING, host_line));
    assert!(!lit(cx, FAILED, host_line));

    // A folded group in which all is well lights nothing.
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview(), cx));
    assert!(!lit(cx, WAITING, host_line));
    assert!(!lit(cx, FAILED, host_line));
}

#[gpui::test]
fn the_arrow_keys_move_the_cursor_over_the_lamp_and_the_lines(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_state(overview(), 2, AgentState::Waiting));
    cx.focus(&sidebar);
    assert_eq!(cursor(&sidebar, cx), Some(Target::Lamp));

    cx.simulate_keystrokes("down");
    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));
    cx.simulate_keystrokes("down");
    assert_eq!(cursor(&sidebar, cx), Some(directory("pi5", "~/mimir")));
    cx.simulate_keystrokes("down");
    assert_eq!(cursor(&sidebar, cx), Some(pane(1)));

    cx.simulate_keystrokes("up up up");
    assert_eq!(cursor(&sidebar, cx), Some(Target::Lamp));
    // The ends hold the cursor.
    cx.simulate_keystrokes("up");
    assert_eq!(cursor(&sidebar, cx), Some(Target::Lamp));
    cx.simulate_keystrokes("down down down down down down down down down");
    assert_eq!(cursor(&sidebar, cx), Some(pane(4)));
    cx.simulate_keystrokes("down");
    assert_eq!(cursor(&sidebar, cx), Some(pane(4)));

    assert_eq!(*events.borrow(), [], "moving the cursor chooses nothing");
}

#[gpui::test]
fn a_dark_lamp_is_no_place_for_the_cursor(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());
    cx.focus(&sidebar);
    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));

    cx.simulate_keystrokes("up enter");

    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));
    assert_eq!(*events.borrow(), [], "Enter folded the host, nothing more");
    assert_eq!(shown(&sidebar, cx)[0], "pi5 [folded]");
}

#[gpui::test]
fn the_cursor_steps_over_what_is_folded_away(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, overview());
    click_line(cx, 1);
    assert_eq!(cursor(&sidebar, cx), Some(directory("pi5", "~/mimir")));

    cx.simulate_keystrokes("down");

    assert_eq!(cursor(&sidebar, cx), Some(directory("pi5", "~/notes")));
}

#[gpui::test]
fn the_cursor_starts_on_the_line_of_the_active_pane(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, with_state(overview(), 2, AgentState::Waiting));
    sidebar.update(cx, |sidebar, cx| sidebar.set_active(Some(PaneId(3)), cx));

    cx.focus(&sidebar);

    assert_eq!(cursor(&sidebar, cx), Some(pane(3)));
    cx.simulate_keystrokes("up");
    assert_eq!(cursor(&sidebar, cx), Some(directory("pi5", "~/notes")));
}

#[gpui::test]
fn with_its_line_folded_away_the_cursor_starts_on_the_group(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, overview());
    // Folds the directory of pane 4, then the other host, which takes the
    // cursor away from that directory.
    click_line(cx, 7);
    click_line(cx, 0);
    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));

    sidebar.update(cx, |sidebar, cx| sidebar.set_active(Some(PaneId(4)), cx));
    assert_eq!(cursor(&sidebar, cx), Some(directory("build", "/srv/app")));

    // Folds the host of pane 4 as well, and takes the cursor away again.
    click_line(cx, 1);
    click_line(cx, 0);
    assert_eq!(
        shown(&sidebar, cx),
        [
            "pi5",
            "  ~/mimir",
            "    main",
            "    fix-paste",
            "  ~/notes",
            "    zsh",
            "build [folded]",
        ]
    );
    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));
    sidebar.update(cx, |sidebar, cx| sidebar.set_active(None, cx));
    sidebar.update(cx, |sidebar, cx| sidebar.set_active(Some(PaneId(4)), cx));
    assert_eq!(cursor(&sidebar, cx), Some(host("build")));
}

#[gpui::test]
fn the_cursor_stays_with_its_pane_when_the_list_changes_around_it(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, overview());
    cx.focus(&sidebar);
    cx.simulate_keystrokes("down down down down down");
    assert_eq!(cursor(&sidebar, cx), Some(pane(3)));

    // The lamp lights up above, and a pane goes away above.
    let mut next = with_state(overview(), 2, AgentState::Waiting);
    next.hosts[0].directories[0].rows.remove(0);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(next, cx));
    assert_eq!(cursor(&sidebar, cx), Some(pane(3)));

    // Its own pane goes away: the cursor is at the top again.
    let mut without = overview();
    without.hosts[0].directories.pop();
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(without, cx));
    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));
}

#[gpui::test]
fn enter_on_the_line_of_an_agent_chooses_its_pane(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());
    cx.focus(&sidebar);

    cx.simulate_keystrokes("down down down enter");

    assert_eq!(*events.borrow(), [SidebarEvent::PaneChosen(PaneId(2))]);
}

#[gpui::test]
fn enter_on_the_lit_lamp_asks_for_the_inbox(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_state(overview(), 2, AgentState::Waiting));
    cx.focus(&sidebar);

    cx.simulate_keystrokes("enter");

    assert_eq!(*events.borrow(), [SidebarEvent::InboxRequested]);
}

#[gpui::test]
fn enter_on_a_group_folds_and_unfolds_it(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());
    cx.focus(&sidebar);
    cx.simulate_keystrokes("down");

    cx.simulate_keystrokes("enter");
    assert_eq!(shown(&sidebar, cx)[1], "  ~/mimir [folded]");
    assert_eq!(cursor(&sidebar, cx), Some(directory("pi5", "~/mimir")));

    cx.simulate_keystrokes("enter");
    assert_eq!(shown(&sidebar, cx)[1], "  ~/mimir");
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn left_folds_and_right_unfolds_the_group_under_the_cursor(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());
    cx.focus(&sidebar);

    cx.simulate_keystrokes("left");
    assert_eq!(shown(&sidebar, cx)[0], "pi5 [folded]");
    // Folding what is folded changes nothing.
    cx.simulate_keystrokes("left");
    assert_eq!(shown(&sidebar, cx)[0], "pi5 [folded]");
    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));

    cx.simulate_keystrokes("right");
    assert_eq!(shown(&sidebar, cx)[0], "pi5");
    cx.simulate_keystrokes("right");
    assert_eq!(shown(&sidebar, cx)[0], "pi5");

    cx.simulate_keystrokes("down left");
    assert_eq!(shown(&sidebar, cx)[1], "  ~/mimir [folded]");
    cx.simulate_keystrokes("right");
    assert_eq!(shown(&sidebar, cx)[1], "  ~/mimir");
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn left_and_right_do_nothing_on_the_line_of_an_agent_or_on_the_lamp(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_state(overview(), 2, AgentState::Waiting));
    let open_list = shown(&sidebar, cx);
    cx.focus(&sidebar);

    cx.simulate_keystrokes("left right");
    assert_eq!(cursor(&sidebar, cx), Some(Target::Lamp));

    cx.simulate_keystrokes("down down down left right");
    assert_eq!(cursor(&sidebar, cx), Some(pane(1)));

    assert_eq!(shown(&sidebar, cx), open_list);
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_keys_do_nothing_while_the_keyboard_is_elsewhere(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_state(overview(), 2, AgentState::Waiting));
    let open_list = shown(&sidebar, cx);

    cx.simulate_keystrokes("enter down enter left");

    assert_eq!(*events.borrow(), []);
    assert_eq!(shown(&sidebar, cx), open_list);
    assert_eq!(cursor(&sidebar, cx), Some(Target::Lamp));
}

#[gpui::test]
fn the_cursor_is_outlined_only_while_the_sidebar_has_the_keyboard(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, overview());
    let first = line_row(cx, 0);
    let second = line_row(cx, 1);
    assert!(!covered(cx, TEXT, first));

    cx.focus(&sidebar);
    assert!(covered(cx, TEXT, first));
    assert!(!covered(cx, TEXT, second));

    cx.simulate_keystrokes("down");
    assert!(!covered(cx, TEXT, first));
    assert!(covered(cx, TEXT, second));

    cx.update(|window, cx| window.blur(cx));
    assert!(!covered(cx, TEXT, first));
    assert!(!covered(cx, TEXT, second));
}

#[gpui::test]
fn the_cursor_on_the_lit_lamp_is_outlined_as_well(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, with_state(overview(), 2, AgentState::Waiting));
    let lamp = lamp_row(cx);
    assert!(!covered(cx, TEXT, lamp));

    cx.focus(&sidebar);

    assert!(covered(cx, TEXT, lamp));
    assert!(
        lit(cx, WAITING, lamp),
        "the lamp stays lit under the cursor"
    );
}

#[gpui::test]
fn a_list_longer_than_the_room_scrolls_with_the_wheel(cx: &mut TestAppContext) {
    let (_sidebar, cx, _events) = open(cx, long_overview(80));
    let room = room(cx);
    let last = line_row(cx, 81);
    assert!(
        last.top() >= room.bottom(),
        "the list is longer than the room: {last:?} in {room:?}"
    );
    // A line that is in view before and after.
    let before = line_row(cx, 10);
    let lamp_before = lamp_row(cx);
    let brand_before = cx.debug_bounds("sidebar-brand").expect("the first row");

    cx.simulate_event(ScrollEvent {
        position: before.center(),
        delta: ScrollDelta::Lines(point(0., -3.)),
        ..Default::default()
    });

    let after = line_row(cx, 10);
    assert!(
        after.top() < before.top(),
        "the lines moved up: from {before:?} to {after:?}"
    );
    // Only the list scrolls: the mark and the lamp stay at the top.
    assert_eq!(lamp_row(cx), lamp_before, "the lamp row stays where it is");
    assert_eq!(cx.debug_bounds("sidebar-brand"), Some(brand_before));
    assert!(near(brand_before.top(), room.top()));
    assert!(near(lamp_before.top(), brand_before.bottom()));
}

#[gpui::test]
fn the_list_scrolls_to_keep_the_cursor_in_view(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, long_overview(80));
    let room = room(cx);
    cx.focus(&sidebar);

    // More presses than there are lines; the last line holds the cursor.
    let presses = vec!["down"; 90].join(" ");
    cx.simulate_keystrokes(&presses);

    assert_eq!(cursor(&sidebar, cx), Some(pane(80)));
    let last = line_row(cx, 81);
    assert!(
        last.top() >= room.top() && last.bottom() <= room.bottom() + px(1.),
        "the line with the cursor is in view: {last:?} in {room:?}"
    );
    assert!(covered(cx, TEXT, last));

    // And back up again.
    let presses = vec!["up"; 90].join(" ");
    cx.simulate_keystrokes(&presses);
    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));
    let first = line_row(cx, 0);
    let lamp = lamp_row(cx);
    assert!(
        first.top() >= lamp.bottom() - px(1.),
        "the first line is under the lamp row again: {first:?}"
    );
}

#[gpui::test]
fn the_sidebar_begins_with_the_mark_and_the_name_of_mimir(cx: &mut TestAppContext) {
    let (_sidebar, cx, _events) = open(cx, overview());

    let brand = cx
        .debug_bounds("sidebar-brand")
        .expect("the row with the mark was painted");
    let mark = cx
        .debug_bounds("sidebar-logo")
        .expect("the mark was painted");

    // The first row of the sidebar, as high as the header of a pane beside
    // it, with the lamp right below.
    assert_eq!(brand.top(), room(cx).top());
    assert_eq!(brand.size.height, px(mimir_ui::theme::ROW_HEIGHT));
    assert_eq!(lamp_row(cx).top(), brand.bottom());
    // The mark is a square inside that row.
    assert_eq!(mark.size.width, mark.size.height);
    assert!(mark.top() >= brand.top() && mark.bottom() <= brand.bottom());
    assert!(mark.size.height >= px(14.));
}

#[gpui::test]
fn a_minimised_pane_is_marked_and_a_click_away(cx: &mut TestAppContext) {
    let away = AgentRow {
        minimized: true,
        ..shell(2, "vim")
    };
    let overview = Overview {
        hosts: vec![HostGroup {
            host: "pi5".into(),
            directories: vec![DirectoryGroup {
                path: String::new(),
                rows: vec![shell(1, "Shell"), away],
            }],
        }],
    };
    let (_sidebar, cx, events) = open(cx, overview);

    // One mark, in the line of the pane that is put away.
    let mark = cx
        .debug_bounds("sidebar-minimized")
        .expect("the mark of a minimised pane was painted");
    let line = line_row(cx, 2);
    assert!(mark.top() >= line.top() && mark.bottom() <= line.bottom());
    assert!(mark.right() <= line.right());

    click_line(cx, 2);
    assert_eq!(*events.borrow(), [SidebarEvent::PaneChosen(PaneId(2))]);
}

#[gpui::test]
fn the_sidebar_ends_with_the_way_to_the_settings(cx: &mut TestAppContext) {
    let (_sidebar, cx, events) = open(cx, long_overview(80));
    let room = room(cx);

    let row = cx
        .debug_bounds("sidebar-settings")
        .expect("the row for the settings was painted");

    // The last row of the sidebar, below the list and not part of it.
    assert!(near(row.bottom(), room.bottom()));
    assert_eq!(row.size.height, px(mimir_ui::theme::ROW_HEIGHT));
    let in_the_list = line_row(cx, 10).center();
    cx.simulate_event(ScrollEvent {
        position: in_the_list,
        delta: ScrollDelta::Lines(point(0., -3.)),
        ..Default::default()
    });
    assert_eq!(cx.debug_bounds("sidebar-settings"), Some(row));

    click(cx, row);
    assert_eq!(*events.borrow(), [SidebarEvent::SettingsRequested]);
}

#[gpui::test]
fn the_way_to_the_page_about_ai_stands_above_the_settings(cx: &mut TestAppContext) {
    let (_sidebar, cx, events) = open(cx, overview());

    let ai = cx
        .debug_bounds("sidebar-ai")
        .expect("the row for the page about AI was painted");
    let settings = cx
        .debug_bounds("sidebar-settings")
        .expect("the row for the settings was painted");

    // Above the settings, with the row for the log between the two (the
    // user asked for that row on 19 December 2026).
    assert!(near(
        ai.bottom() + px(mimir_ui::theme::ROW_HEIGHT),
        settings.top()
    ));
    assert_eq!(ai.size.height, px(mimir_ui::theme::ROW_HEIGHT));

    click(cx, ai);
    assert_eq!(*events.borrow(), [SidebarEvent::AiRequested]);
}

#[gpui::test]
fn a_pane_with_a_digit_shows_it_at_the_start_of_its_line(cx: &mut TestAppContext) {
    let numbered = |pane: u64, title: &str, digit: Option<u8>| AgentRow {
        digit,
        ..shell(pane, title)
    };
    let overview = Overview {
        hosts: vec![HostGroup {
            host: "pi5".into(),
            directories: vec![DirectoryGroup {
                path: String::new(),
                rows: vec![
                    numbered(1, "Shell", Some(1)),
                    numbered(2, "vim", Some(2)),
                    numbered(3, "late", None),
                ],
            }],
        }],
    };
    let (_sidebar, cx, _events) = open(cx, overview);

    for (digit, line) in [(1, 1), (2, 2)] {
        let selector: &'static str = Box::leak(format!("sidebar-digit-{digit}").into_boxed_str());
        let mark = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("digit {digit} was not painted"));
        let row = line_row(cx, line);
        assert!(mark.top() >= row.top() && mark.bottom() <= row.bottom());
        // Before the name, where the line is indented.
        assert!(mark.right() <= row.left() + px(mimir_ui::theme::PAD + mimir_ui::theme::INDENT));
    }
    assert!(cx.debug_bounds("sidebar-digit-3").is_none());
}

#[gpui::test]
fn the_way_to_the_ssh_profiles_stands_above_the_page_about_ai(cx: &mut TestAppContext) {
    let (_sidebar, cx, events) = open(cx, overview());

    let ssh = cx
        .debug_bounds("sidebar-ssh")
        .expect("the row for SSH was painted");
    let ai = cx
        .debug_bounds("sidebar-ai")
        .expect("the row for the page about AI was painted");

    assert!(near(ssh.bottom(), ai.top()));
    assert_eq!(ssh.size.height, px(mimir_ui::theme::ROW_HEIGHT));

    click(cx, ssh);
    assert_eq!(*events.borrow(), [SidebarEvent::SshRequested]);
}

#[gpui::test]
fn the_way_to_the_log_stands_between_ai_and_the_settings(cx: &mut TestAppContext) {
    let (_sidebar, cx, events) = open(cx, overview());

    let ai = cx.debug_bounds("sidebar-ai").expect("the row for AI");
    let log = cx
        .debug_bounds("sidebar-audit")
        .expect("the row for the log was painted");
    let settings = cx
        .debug_bounds("sidebar-settings")
        .expect("the row for the settings");

    assert!(near(ai.bottom(), log.top()));
    assert!(near(log.bottom(), settings.top()));

    click(cx, log);
    assert_eq!(*events.borrow(), [SidebarEvent::AuditRequested]);
}
