//! The sidebar: agents by host and directory, the lamp that says who waits,
//! folding, the keyboard in the list, the sessions that run without a pane,
//! and the SSH profiles nothing of which is open.
//!
//! What the sidebar paints is read from the frame: a lit lamp, the picked-out
//! line and the outline of the cursor are rectangles in a colour of the
//! theme. Positions come from where the sidebar says its rows are, never
//! from fixed pixel values.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    point, px, Bounds, Entity, Focusable, Hsla, Modifiers, MouseButton, MouseDownEvent, Pixels,
    ScrollDelta, ScrollEvent, TestAppContext, VisualContext, VisualTestContext,
};
use mimir_proto::PaneId;
use mimir_ui::sidebar::{
    self, format_duration, lamp_text, session_tail, visible_lines, waiting_count,
    without_pane_text, AgentRow, DirectoryGroup, Folded, HostGroup, Line, Overview, ProfileRow,
    SessionRow, Sidebar, SidebarEvent, Tally, Target, ToolCall, PROFILE_MARK,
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
                without_pane: Vec::new(),
            },
            HostGroup {
                host: "build".into(),
                directories: vec![DirectoryGroup {
                    path: "/srv/app".into(),
                    rows: vec![agent(4, "release", AgentState::Working)],
                }],
                without_pane: Vec::new(),
            },
        ],
        profiles: Vec::new(),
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
            without_pane: Vec::new(),
        }],
        profiles: Vec::new(),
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

/// The SSH profile the sessions of these tests belong to.
const PROFILE: &str = "0123abcd";
/// Two sessions on a host as Mimir names them, in the order of their names.
const FIRST: &str = "mimir-0123abcd-0123456789ab";
const SECOND: &str = "mimir-0123abcd-fedcba98c3f0";

/// A session on a host that no pane shows.
fn session(name: &str) -> SessionRow {
    SessionRow {
        profile: PROFILE.into(),
        session: name.into(),
    }
}

// The overview with two sessions on the second host that no pane shows.
// Their lines follow the panes of that host:
//
//   6  build
//   7    /srv/app
//   8      release        pane 4, works
//   9    session 89ab     runs without a pane
//  10    session c3f0     runs without a pane
fn with_sessions() -> Overview {
    let mut overview = overview();
    overview.hosts[1].without_pane = vec![session(FIRST), session(SECOND)];
    overview
}

/// The line of a session that runs without a pane.
fn lost(name: &str) -> Target {
    Target::Session(session(name))
}

/// The answer that ends a session, under its line.
fn answer(name: &str) -> Target {
    Target::End(session(name))
}

fn open_requested(name: &str) -> SidebarEvent {
    SidebarEvent::SessionOpenRequested {
        profile: PROFILE.into(),
        session: name.into(),
    }
}

fn end_requested(name: &str) -> SidebarEvent {
    SidebarEvent::SessionEndRequested {
        profile: PROFILE.into(),
        session: name.into(),
    }
}

/// Two SSH profiles nothing of which is open, each with its id and what it
/// is called: one by a name, one by its user and host. The order the owner
/// gives them in is not that of their names.
const STAGING: (&str, &str) = ("7f3a9c21", "staging");
const BACKUP: (&str, &str) = ("02b4e6d8", "ops@backup");

/// An SSH profile nothing of which is open.
fn profile(of: (&str, &str)) -> ProfileRow {
    ProfileRow {
        id: of.0.into(),
        label: of.1.into(),
    }
}

// The overview with two such profiles. Their lines follow the last host and
// everything on it:
//
//   6  build
//   7    /srv/app
//   8      release           pane 4, works
//   9  profile staging       nothing of it is open
//  10  profile ops@backup    nothing of it is open
fn with_profiles() -> Overview {
    let mut overview = overview();
    overview.profiles = vec![profile(STAGING), profile(BACKUP)];
    overview
}

/// The line of an SSH profile nothing of which is open.
fn unopened(of: (&str, &str)) -> Target {
    Target::Profile(of.0.into())
}

fn connect_requested(of: (&str, &str)) -> SidebarEvent {
    SidebarEvent::ConnectRequested {
        profile: of.0.into(),
    }
}

/// The lines of an overview with nothing folded and nothing asked.
fn open_list(overview: &Overview) -> Vec<String> {
    listing(&visible_lines(overview, &Folded::default()))
}

/// The lines as text, indented by their depth, so that a list reads in a
/// test the way it reads in the sidebar. A session without a pane is
/// written with the end of its name, as its row shows it, the answer that
/// ends a session as "end", or as "end, said" once it is given, and an SSH
/// profile nothing of which is open as "profile" and what it is called.
fn listing(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            let (name, folded) = match line {
                Line::Host { host, folded, .. } => (host.clone(), *folded),
                Line::Directory { path, folded, .. } => (path.clone(), *folded),
                Line::Agent(row) | Line::Pane(row) => (row.label.clone(), false),
                Line::Session { tail, .. } => (format!("session {tail}"), false),
                Line::End { answered, .. } => {
                    let name = if *answered { "end, said" } else { "end" };
                    (name.to_owned(), false)
                }
                Line::Profile { profile, .. } => (format!("profile {}", profile.label), false),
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
            without_pane: Vec::new(),
        }],
        profiles: Vec::new(),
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

fn right_click_line(cx: &mut VisualTestContext, index: usize) {
    let position = line_row(cx, index).center();
    cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
}

/// The second press of a double click on a row.
fn press_again(cx: &mut VisualTestContext, row: Bounds<Pixels>) {
    cx.simulate_event(MouseDownEvent {
        position: row.center(),
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
}

/// Gives the keyboard to the sidebar and moves the cursor down by so many
/// stops, one at least, from where it starts.
fn go_down(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext, stops: usize) {
    cx.focus(sidebar);
    let presses = vec!["down"; stops].join(" ");
    cx.simulate_keystrokes(&presses);
}

/// Whether the list holds the answer that ends a session.
fn offered(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext) -> bool {
    sidebar.read_with(cx, |sidebar, _| {
        sidebar
            .lines()
            .iter()
            .any(|line| matches!(line, Line::End { .. }))
    })
}

/// Where something with a name of its own was painted, if it was.
fn named(cx: &mut VisualTestContext, name: String) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(name.into_boxed_str());
    cx.debug_bounds(selector)
}

/// Where the line of a host says that so many of its sessions run without
/// a pane, if it says so.
fn count_at(cx: &mut VisualTestContext, line: usize, count: usize) -> Option<Bounds<Pixels>> {
    named(cx, format!("sidebar-line-{line}-without-pane-{count}"))
}

/// Whether one thing was painted inside another, but for rounding.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let slack = px(1.);
    inner.left() >= outer.left() - slack
        && inner.top() >= outer.top() - slack
        && inner.right() <= outer.right() + slack
        && inner.bottom() <= outer.bottom() + slack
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
            without_pane: Vec::new(),
        }],
        profiles: Vec::new(),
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
            without_pane: Vec::new(),
        }],
        profiles: Vec::new(),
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
fn the_way_to_the_ssh_profiles_stands_above_the_vault_and_the_page_about_ai(
    cx: &mut TestAppContext,
) {
    let (_sidebar, cx, events) = open(cx, overview());

    let ssh = cx
        .debug_bounds("sidebar-ssh")
        .expect("the row for SSH was painted");
    let ai = cx
        .debug_bounds("sidebar-ai")
        .expect("the row for the page about AI was painted");

    // The vault stands between them: its secrets belong to the profiles.
    let vault = cx
        .debug_bounds("sidebar-vault")
        .expect("the row for the vault was painted");
    assert!(near(ssh.bottom(), vault.top()));
    assert!(near(vault.bottom(), ai.top()));
    assert_eq!(ssh.size.height, px(mimir_ui::theme::ROW_HEIGHT));
    assert_eq!(vault.size.height, px(mimir_ui::theme::ROW_HEIGHT));

    click(cx, ssh);
    assert_eq!(*events.borrow(), [SidebarEvent::SshRequested]);
    events.borrow_mut().clear();
    click(cx, vault);
    assert_eq!(*events.borrow(), [SidebarEvent::VaultRequested]);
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

// Sessions that run without a pane. In `with_sessions` they are the lines 9
// and 10, under the one pane of the host "build".

#[test]
fn sessions_without_a_pane_are_listed_under_their_host_after_its_panes() {
    let lines = visible_lines(&with_sessions(), &Folded::default());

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
            "  session 89ab",
            "  session c3f0",
        ]
    );
    assert_eq!(
        lines[9],
        Line::Session {
            session: session(FIRST),
            tail: "89ab".into(),
        }
    );
    // Such a line stands for its session, not for a pane.
    assert_eq!(lines[9].target(), lost(FIRST));
    assert_eq!(lines[10].target(), lost(SECOND));
}

#[test]
fn such_sessions_follow_panes_without_a_directory_and_stand_on_a_host_without_panes() {
    let overview = Overview {
        hosts: vec![
            HostGroup {
                host: "pi5".into(),
                directories: vec![DirectoryGroup {
                    path: String::new(),
                    rows: vec![shell(1, "Shell"), shell(2, "vim")],
                }],
                without_pane: vec![session(FIRST)],
            },
            HostGroup {
                host: "build".into(),
                directories: Vec::new(),
                without_pane: vec![session(SECOND)],
            },
        ],
        profiles: Vec::new(),
    };

    assert_eq!(
        open_list(&overview),
        [
            "pi5",
            "  Shell",
            "  vim",
            "  session 89ab",
            "build",
            "  session c3f0",
        ]
    );
}

#[test]
fn a_folded_host_hides_its_sessions_and_a_folded_directory_does_not() {
    let mut folded = Folded::default();
    folded.set_directory("build", "/srv/app", true);
    assert_eq!(
        listing(&visible_lines(&with_sessions(), &folded))[6..],
        [
            "build",
            "  /srv/app [folded]",
            "  session 89ab",
            "  session c3f0",
        ]
    );

    folded.set_host("build", true);
    assert_eq!(
        listing(&visible_lines(&with_sessions(), &folded))[6..],
        ["build [folded]"]
    );
}

#[test]
fn a_session_is_told_from_the_others_on_its_host_by_the_end_of_its_name() {
    let on_host = [session(FIRST), session(SECOND)];
    assert_eq!(session_tail(FIRST, &on_host), "89ab");
    assert_eq!(session_tail(SECOND, &on_host), "c3f0");

    // Two that end alike show as much as tells them apart.
    let alike = [
        session("mimir-0123abcd-00000a89ab"),
        session("mimir-0123abcd-00000b89ab"),
    ];
    assert_eq!(session_tail("mimir-0123abcd-00000a89ab", &alike), "a89ab");
    assert_eq!(session_tail("mimir-0123abcd-00000b89ab", &alike), "b89ab");

    // A short name is shown whole, and a longer one that ends like it shows
    // one character more.
    let short = [session("ab"), session("work"), session("homework")];
    assert_eq!(session_tail("ab", &short), "ab");
    assert_eq!(session_tail("work", &short), "work");
    assert_eq!(session_tail("homework", &short), "ework");

    // Characters are counted, not bytes.
    assert_eq!(session_tail("büro-äöüß", &[session("büro-äöüß")]), "äöüß");

    // The same name under two profiles cannot be told apart by its end,
    // and the end does not grow for it.
    let twice = [
        session(FIRST),
        SessionRow {
            profile: "89abcdef".into(),
            session: FIRST.into(),
        },
    ];
    assert_eq!(session_tail(FIRST, &twice), "89ab");
}

#[test]
fn a_host_says_how_many_of_its_sessions_run_without_a_pane() {
    assert_eq!(without_pane_text(0), None, "with none, nothing is said");
    // The mark of the lines below, and the number.
    assert_eq!(without_pane_text(1).as_deref(), Some("\u{2b1a} 1"));
    assert_eq!(without_pane_text(12).as_deref(), Some("\u{2b1a} 12"));
}

#[test]
fn the_texts_about_sessions_without_a_pane_exist_in_german_and_english() {
    let text = mimir_ui::text;

    assert_eq!(text("sidebar.without_pane", "de"), "ohne Pane");
    assert_eq!(text("sidebar.without_pane", "en"), "no pane");
    assert_eq!(
        text("sidebar.end_session", "de"),
        "Sitzung beenden, ihr Programm endet"
    );
    assert_eq!(
        text("sidebar.end_session", "en"),
        "End the session, its program ends"
    );
    // What the two keys do, for the list of shortcuts.
    assert_eq!(
        text("keys.sidebar_end", "de"),
        "Beenden einer Sitzung ohne Pane anbieten, wie mit einem Rechtsklick"
    );
    assert_eq!(
        text("keys.sidebar_end", "en"),
        "Offer to end a session without a pane, as a right click does"
    );
    assert_eq!(
        text("keys.sidebar_keep", "de"),
        "Angebot zurücknehmen, die Sitzung läuft weiter"
    );
    assert_eq!(
        text("keys.sidebar_keep", "en"),
        "Take the offer back, the session runs on"
    );
}

#[gpui::test]
fn the_count_stands_at_the_host_folded_and_unfolded_and_only_where_there_are_such_sessions(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, _events) = open(cx, with_sessions());
    let host_line = line_row(cx, 6);

    let count = count_at(cx, 6, 2).expect("the host says that two sessions run without a pane");
    assert!(inside(count, host_line));
    assert!(
        count_at(cx, 0, 0).is_none(),
        "with none, nothing is said at a host"
    );

    // Folded, the sessions are hidden and their number is not.
    click(cx, host_line);
    assert_eq!(shown(&sidebar, cx)[6..], ["build [folded]"]);
    let count = count_at(cx, 6, 2).expect("the folded host still says so");
    assert!(inside(count, host_line));

    // The number follows the sessions.
    let mut one_left = with_sessions();
    one_left.hosts[1].without_pane.pop();
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(one_left, cx));
    assert!(count_at(cx, 6, 2).is_none());
    assert!(count_at(cx, 6, 1).is_some());

    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview(), cx));
    assert!(count_at(cx, 6, 1).is_none());
    assert!(count_at(cx, 6, 0).is_none(), "with none, nothing is said");
}

#[gpui::test]
fn the_count_of_a_folded_host_stands_beside_its_lamp_and_is_none_itself(cx: &mut TestAppContext) {
    let waiting = with_state(with_sessions(), 4, AgentState::Waiting);
    let (_sidebar, cx, _events) = open(cx, waiting);
    click_line(cx, 6);
    let host_line = line_row(cx, 6);

    assert!(lit(cx, WAITING, host_line), "the agent that waits");
    let count = count_at(cx, 6, 2).expect("and the sessions without a pane");
    assert!(inside(count, host_line));
    assert!(!lit(cx, WAITING, count));
    assert!(!lit(cx, FAILED, count));
}

#[gpui::test]
fn a_session_without_a_pane_is_no_pane(cx: &mut TestAppContext) {
    // Every pane has a digit, as the workspace gives them out.
    let mut overview = with_sessions();
    let panes = overview
        .hosts
        .iter_mut()
        .flat_map(|host| &mut host.directories)
        .flat_map(|directory| &mut directory.rows);
    for (place, row) in panes.enumerate() {
        row.digit = u8::try_from(place + 1).ok();
    }
    let (sidebar, cx, events) = open(cx, overview.clone());
    let rows = [line_row(cx, 9), line_row(cx, 10)];

    // No digit stands in its line.
    assert!(
        named(cx, "sidebar-digit-4".to_owned()).is_some(),
        "the panes have their digits"
    );
    for digit in 1..=9 {
        let Some(mark) = named(cx, format!("sidebar-digit-{digit}")) else {
            continue;
        };
        for row in rows {
            assert!(
                mark.bottom() <= row.top() + px(1.) || mark.top() >= row.bottom() - px(1.),
                "digit {digit} stands in the line of a session"
            );
        }
    }

    // It lights no lamp, and it is not counted among the panes of its host.
    for row in rows {
        assert!(!lit(cx, WAITING, row));
        assert!(!lit(cx, FAILED, row));
    }
    assert_eq!(waiting_count(&overview), 0);
    let host_line = sidebar.read_with(cx, |sidebar, _| sidebar.lines()[6].clone());
    assert_eq!(
        host_line,
        Line::Host {
            host: "build".into(),
            folded: false,
            tally: Tally {
                rows: 1,
                waiting: 0,
                failed: 0,
            },
        }
    );

    // It is never the active pane, whichever pane has the keyboard.
    for pane in 1..=4 {
        sidebar.update(cx, |sidebar, cx| sidebar.set_active(Some(PaneId(pane)), cx));
        for row in rows {
            assert!(!covered(cx, SURFACE_RAISED, row));
        }
    }
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_click_on_a_session_without_a_pane_asks_for_a_pane_that_shows_it(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());

    click_line(cx, 9);

    assert_eq!(*events.borrow(), [open_requested(FIRST)]);
    assert!(
        !has_keyboard(&sidebar, cx),
        "the owner gives the keyboard to the new pane, it does not stop here"
    );

    click_line(cx, 10);
    assert_eq!(
        *events.borrow(),
        [open_requested(FIRST), open_requested(SECOND)]
    );
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
}

#[gpui::test]
fn enter_on_a_session_without_a_pane_asks_for_a_pane_that_shows_it(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());

    go_down(&sidebar, cx, 9);
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));
    cx.simulate_keystrokes("enter");

    assert_eq!(*events.borrow(), [open_requested(FIRST)]);

    // The last session holds the cursor like any last line.
    cx.simulate_keystrokes("down down");
    assert_eq!(cursor(&sidebar, cx), Some(lost(SECOND)));
    // And there is nothing to fold on it.
    cx.simulate_keystrokes("left right");
    assert_eq!(cursor(&sidebar, cx), Some(lost(SECOND)));
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
}

#[gpui::test]
fn the_second_click_of_a_double_click_is_no_second_wish(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    let row = line_row(cx, 9);

    click(cx, row);
    press_again(cx, row);
    assert_eq!(*events.borrow(), [open_requested(FIRST)]);

    // On the answer the second press says nothing more either, and no
    // other line has come under the pointer.
    right_click_line(cx, 9);
    let answer_row = line_row(cx, 10);
    click(cx, answer_row);
    press_again(cx, answer_row);
    assert_eq!(
        *events.borrow(),
        [open_requested(FIRST), end_requested(FIRST)]
    );
    assert_eq!(line_row(cx, 10), answer_row);
    assert_eq!(
        shown(&sidebar, cx)[9..],
        ["  session 89ab", "    end, said", "  session c3f0"]
    );
}

#[gpui::test]
fn a_pane_beside_such_sessions_behaves_as_before(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());

    click_line(cx, 8);
    assert_eq!(*events.borrow(), [SidebarEvent::PaneChosen(PaneId(4))]);
    assert!(!has_keyboard(&sidebar, cx));

    // The cursor starts on the active pane, Enter chooses it, and the keys
    // and the button that offer to end a session offer nothing on it.
    sidebar.update(cx, |sidebar, cx| sidebar.set_active(Some(PaneId(4)), cx));
    cx.focus(&sidebar);
    assert_eq!(cursor(&sidebar, cx), Some(pane(4)));
    cx.simulate_keystrokes("delete enter");
    right_click_line(cx, 8);
    assert_eq!(
        *events.borrow(),
        [
            SidebarEvent::PaneChosen(PaneId(4)),
            SidebarEvent::PaneChosen(PaneId(4))
        ]
    );
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));

    // Its directory is above it, the sessions are below.
    cx.simulate_keystrokes("up");
    assert_eq!(cursor(&sidebar, cx), Some(directory("build", "/srv/app")));
    cx.simulate_keystrokes("down down");
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));
}

#[gpui::test]
fn delete_on_a_session_offers_to_end_it_and_ends_nothing(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    go_down(&sidebar, cx, 9);

    cx.simulate_keystrokes("delete");

    // The answer that ends the session stands under it. The cursor stays
    // on the session.
    let offer = ["    release", "  session 89ab", "    end", "  session c3f0"];
    assert_eq!(shown(&sidebar, cx)[8..], offer);
    let under = sidebar.read_with(cx, |sidebar, _| sidebar.lines()[10].target());
    assert_eq!(under, answer(FIRST));
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));
    assert_eq!(*events.borrow(), []);

    // A key that is held down asks no second time and answers nothing.
    cx.simulate_keystrokes("delete delete delete");
    assert_eq!(shown(&sidebar, cx)[8..], offer);
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));
    assert_eq!(*events.borrow(), []);

    // Enter on the session still opens it, and that takes the offer back.
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [open_requested(FIRST)]);
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
}

#[gpui::test]
fn the_keyboard_alone_ends_a_session_in_two_steps(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    go_down(&sidebar, cx, 9);

    cx.simulate_keystrokes("delete down");
    assert_eq!(cursor(&sidebar, cx), Some(answer(FIRST)));
    assert_eq!(
        *events.borrow(),
        [],
        "the cursor on the answer is no answer yet"
    );

    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [end_requested(FIRST)]);
    // The answer is given. It stays where it is, and the cursor on it, so
    // that nothing moves at the moment something ends.
    let said = ["  session 89ab", "    end, said", "  session c3f0"];
    assert_eq!(shown(&sidebar, cx)[9..], said);
    assert_eq!(cursor(&sidebar, cx), Some(answer(FIRST)));

    // It is given once: a key that is held down ends nothing else and
    // opens nothing.
    cx.simulate_keystrokes("enter enter enter");
    assert_eq!(*events.borrow(), [end_requested(FIRST)]);
    assert_eq!(shown(&sidebar, cx)[9..], said);

    // The owner takes the session out of the list when it has ended, and
    // the answer goes with it.
    let mut ended = with_sessions();
    ended.hosts[1].without_pane.remove(0);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(ended.clone(), cx));
    assert_eq!(shown(&sidebar, cx), open_list(&ended));
    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));
    assert_eq!(*events.borrow(), [end_requested(FIRST)]);
}

#[gpui::test]
fn the_pointer_alone_ends_a_session_in_two_steps(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());

    right_click_line(cx, 9);
    assert_eq!(
        shown(&sidebar, cx)[9..],
        ["  session 89ab", "    end", "  session c3f0"]
    );
    assert_eq!(*events.borrow(), [], "the offer ends nothing");
    assert!(
        has_keyboard(&sidebar, cx),
        "the offer stands while the keyboard is here, and Escape takes it back"
    );

    click_line(cx, 10);
    assert_eq!(*events.borrow(), [end_requested(FIRST)]);
    // The answer is given and stays under the pointer; another click on it
    // says nothing more.
    let said = ["  session 89ab", "    end, said", "  session c3f0"];
    assert_eq!(shown(&sidebar, cx)[9..], said);
    click_line(cx, 10);
    assert_eq!(*events.borrow(), [end_requested(FIRST)]);
    assert_eq!(shown(&sidebar, cx)[9..], said);

    // The owner takes the session out of the list when it has ended.
    let mut ended = with_sessions();
    ended.hosts[1].without_pane.remove(0);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(ended.clone(), cx));
    assert_eq!(shown(&sidebar, cx), open_list(&ended));
}

#[gpui::test]
fn an_answer_that_is_given_can_be_taken_away_or_asked_for_anew(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    go_down(&sidebar, cx, 9);
    cx.simulate_keystrokes("delete down enter");
    assert_eq!(*events.borrow(), [end_requested(FIRST)]);

    // Escape takes it away like one that was not given.
    cx.simulate_keystrokes("escape");
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));

    // The session is still there, so its end may have failed. Asked anew,
    // the answer can be given again, on purpose.
    cx.simulate_keystrokes("delete");
    assert_eq!(
        shown(&sidebar, cx)[9..],
        ["  session 89ab", "    end", "  session c3f0"]
    );
    cx.simulate_keystrokes("down enter");
    assert_eq!(
        *events.borrow(),
        [end_requested(FIRST), end_requested(FIRST)]
    );

    // From a given answer back on the session, Delete asks anew as well.
    cx.simulate_keystrokes("up delete");
    assert_eq!(
        shown(&sidebar, cx)[9..],
        ["  session 89ab", "    end", "  session c3f0"]
    );
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));

    // And a second right click on the session takes a given answer away.
    cx.simulate_keystrokes("down enter");
    right_click_line(cx, 9);
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
    assert_eq!(
        *events.borrow(),
        [
            end_requested(FIRST),
            end_requested(FIRST),
            end_requested(FIRST)
        ]
    );
}

#[gpui::test]
fn a_given_answer_does_not_answer_the_pointer(cx: &mut TestAppContext) {
    let (_sidebar, cx, events) = open(cx, with_sessions());
    right_click_line(cx, 9);
    let answer_row = line_row(cx, 10);

    // Before it is given it is picked out under the pointer, like every
    // line that can be chosen.
    cx.simulate_mouse_move(answer_row.center(), None, Modifiers::none());
    assert!(covered(cx, SURFACE_RAISED, answer_row));

    click(cx, answer_row);

    assert_eq!(*events.borrow(), [end_requested(FIRST)]);
    assert_eq!(line_row(cx, 10), answer_row);
    assert!(!covered(cx, SURFACE_RAISED, answer_row));
}

#[gpui::test]
fn escape_takes_the_offer_back(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    go_down(&sidebar, cx, 9);

    cx.simulate_keystrokes("delete escape");
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));

    // From the answer as well; the cursor goes back to the session.
    cx.simulate_keystrokes("delete down escape");
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));

    // With nothing offered, Escape changes nothing here.
    cx.simulate_keystrokes("escape");
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));
    assert!(has_keyboard(&sidebar, cx));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn moving_the_cursor_away_takes_the_offer_back(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    go_down(&sidebar, cx, 9);

    cx.simulate_keystrokes("delete up");
    assert_eq!(cursor(&sidebar, cx), Some(pane(4)));
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));

    // The offer stands while the cursor goes between the session and its
    // answer.
    cx.simulate_keystrokes("down delete down up down");
    assert_eq!(cursor(&sidebar, cx), Some(answer(FIRST)));
    assert!(offered(&sidebar, cx));

    // Past the answer it is gone, and Enter on the next line is no answer.
    cx.simulate_keystrokes("down");
    assert_eq!(cursor(&sidebar, cx), Some(lost(SECOND)));
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [open_requested(SECOND)]);
}

#[gpui::test]
fn a_click_on_another_line_takes_the_offer_back(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());

    // On a pane: the pane is chosen and nothing is ended.
    right_click_line(cx, 9);
    click_line(cx, 8);
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));

    // On the session itself: it is opened, as without the offer.
    right_click_line(cx, 9);
    click_line(cx, 9);
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));

    // On the other session, which stands below the answer.
    right_click_line(cx, 9);
    click_line(cx, 11);
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));

    assert_eq!(
        *events.borrow(),
        [
            SidebarEvent::PaneChosen(PaneId(4)),
            open_requested(FIRST),
            open_requested(SECOND)
        ]
    );
}

#[gpui::test]
fn a_second_right_click_takes_the_offer_back_and_one_on_another_session_moves_it(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, with_sessions());

    right_click_line(cx, 9);
    right_click_line(cx, 9);
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));

    right_click_line(cx, 9);
    // The other session stands below the answer.
    right_click_line(cx, 11);
    assert_eq!(
        shown(&sidebar, cx)[9..],
        ["  session 89ab", "  session c3f0", "    end"]
    );
    let under = sidebar.read_with(cx, |sidebar, _| sidebar.lines()[11].target());
    assert_eq!(under, answer(SECOND));
    assert_eq!(cursor(&sidebar, cx), Some(lost(SECOND)));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn folding_the_host_takes_the_offer_back(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    right_click_line(cx, 9);
    assert!(offered(&sidebar, cx));

    click_line(cx, 6);
    assert_eq!(shown(&sidebar, cx)[6..], ["build [folded]"]);

    // Unfolded again, the sessions are back and the offer is not.
    click_line(cx, 6);
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_offer_is_taken_back_when_the_keyboard_leaves_the_sidebar(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    go_down(&sidebar, cx, 9);
    cx.simulate_keystrokes("delete down");
    assert_eq!(cursor(&sidebar, cx), Some(answer(FIRST)));

    cx.update(|window, cx| window.blur(cx));
    assert!(!offered(&sidebar, cx));

    // Back in the sidebar the cursor is on the session, not on an answer
    // nobody sees, and Enter opens the session.
    cx.focus(&sidebar);
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [open_requested(FIRST)]);
}

#[gpui::test]
fn the_offer_is_taken_back_when_another_pane_gets_the_keyboard(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    go_down(&sidebar, cx, 9);
    cx.simulate_keystrokes("delete");
    assert!(offered(&sidebar, cx));

    sidebar.update(cx, |sidebar, cx| sidebar.set_active(Some(PaneId(1)), cx));

    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
    assert_eq!(cursor(&sidebar, cx), Some(pane(1)));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_offer_goes_with_its_session_and_does_not_come_back_with_it(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    go_down(&sidebar, cx, 9);
    cx.simulate_keystrokes("delete down");

    // A new overview that still has the session leaves the offer and the
    // cursor where they are.
    let moved_on = with_state(with_sessions(), 4, AgentState::Done);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(moved_on, cx));
    assert!(offered(&sidebar, cx));
    assert_eq!(cursor(&sidebar, cx), Some(answer(FIRST)));

    // The session is gone, ended from somewhere else: so is the offer.
    let mut without = with_sessions();
    without.hosts[1].without_pane.remove(0);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(without.clone(), cx));
    assert_eq!(shown(&sidebar, cx), open_list(&without));

    // A session of that name that comes back is not asked about, and the
    // cursor is on the session, not on an answer.
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(with_sessions(), cx));
    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn nothing_but_a_session_can_be_asked_to_end(cx: &mut TestAppContext) {
    let waiting = with_state(with_sessions(), 2, AgentState::Waiting);
    let (sidebar, cx, events) = open(cx, waiting.clone());
    cx.focus(&sidebar);

    // The lamp, then the nine lines above the sessions: hosts, directories
    // and panes.
    for _ in 0..10 {
        cx.simulate_keystrokes("delete");
        assert_eq!(shown(&sidebar, cx), open_list(&waiting));
        cx.simulate_keystrokes("down");
    }
    assert_eq!(
        cursor(&sidebar, cx),
        Some(lost(FIRST)),
        "every stop above the sessions was tried"
    );

    // A right click offers nothing there either, and does nothing else.
    for line in [0, 1, 3, 6, 8] {
        right_click_line(cx, line);
        assert_eq!(shown(&sidebar, cx), open_list(&waiting));
    }
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn delete_and_escape_do_nothing_while_the_keyboard_is_elsewhere(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_sessions());
    // A click on a session puts the cursor there and leaves the keyboard
    // where it was.
    click_line(cx, 9);
    assert!(!has_keyboard(&sidebar, cx));
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));

    cx.simulate_keystrokes("delete down enter escape");

    assert_eq!(shown(&sidebar, cx), open_list(&with_sessions()));
    assert_eq!(*events.borrow(), [open_requested(FIRST)]);
}

#[gpui::test]
fn the_cursor_stays_with_its_session_when_the_list_changes_around_it(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, with_sessions());
    go_down(&sidebar, cx, 10);
    assert_eq!(cursor(&sidebar, cx), Some(lost(SECOND)));

    // A directory goes away above, and another session comes before it.
    let mut next = with_sessions();
    next.hosts[0].directories.pop();
    next.hosts[1]
        .without_pane
        .insert(0, session("mimir-0123abcd-000000000000"));
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(next, cx));
    assert_eq!(cursor(&sidebar, cx), Some(lost(SECOND)));

    // Its session is gone: the cursor is at the top again.
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview(), cx));
    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));
}

#[gpui::test]
fn the_answer_stands_under_its_session_and_the_session_is_picked_out(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, with_sessions());
    go_down(&sidebar, cx, 9);
    let session_row = line_row(cx, 9);
    assert!(!covered(cx, SURFACE_RAISED, session_row));

    cx.simulate_keystrokes("delete");

    let answer_row = line_row(cx, 10);
    let other = line_row(cx, 11);
    assert_eq!(
        line_row(cx, 9),
        session_row,
        "the session stays in its place"
    );
    assert!(near(answer_row.top(), session_row.bottom()));
    assert!(
        answer_row.size.height >= px(mimir_ui::theme::ROW_HEIGHT),
        "the answer takes the lines its words need: {answer_row:?}"
    );
    assert!(
        near(other.top(), answer_row.bottom()),
        "and the list goes on below them"
    );

    // The session the offer is about is picked out. Nothing lights a lamp
    // for it: the two lamps mean something else.
    assert!(covered(cx, SURFACE_RAISED, session_row));
    assert!(!covered(cx, SURFACE_RAISED, other));
    for row in [session_row, answer_row] {
        assert!(!lit(cx, WAITING, row));
        assert!(!lit(cx, FAILED, row));
    }

    // The cursor is outlined on the session, and on the answer once it is
    // put there.
    assert!(covered(cx, TEXT, session_row));
    assert!(!covered(cx, TEXT, answer_row));
    cx.simulate_keystrokes("down");
    assert!(covered(cx, TEXT, answer_row));
    assert!(!covered(cx, TEXT, session_row));
}

#[gpui::test]
fn the_answer_comes_into_view_under_a_session_at_the_end_of_the_room(cx: &mut TestAppContext) {
    // The session is the last line of a list longer than the window: line
    // 82, under the eighty panes.
    let mut long = long_overview(80);
    long.hosts[0].without_pane = vec![session(FIRST)];
    let (sidebar, cx, _events) = open(cx, long);
    cx.focus(&sidebar);
    let presses = vec!["down"; 90].join(" ");
    cx.simulate_keystrokes(&presses);
    assert_eq!(cursor(&sidebar, cx), Some(lost(FIRST)));

    cx.simulate_keystrokes("delete");

    // The answer has to be read before it is given: it is between the lamp
    // and the rows at the bottom, not below the edge of the list.
    let answer_row = line_row(cx, 83);
    let lamp = lamp_row(cx);
    let below = cx
        .debug_bounds("sidebar-ssh")
        .expect("the first row under the list");
    assert!(
        answer_row.top() >= lamp.bottom() - px(1.) && answer_row.bottom() <= below.top() + px(1.),
        "the answer is in view: {answer_row:?} between {lamp:?} and {below:?}"
    );
    let session_row = line_row(cx, 82);
    assert!(
        session_row.top() >= lamp.bottom() - px(1.),
        "and so is its session: {session_row:?}"
    );
}

// SSH profiles nothing of which is open. In `with_profiles` they are the
// lines 9 and 10 of the list, after the last host and everything on it. In
// the frame they are found by their place among such profiles, not by
// their line.

/// Where the line of such a profile was painted, counted among them from 0.
fn profile_row(cx: &mut VisualTestContext, place: usize) -> Bounds<Pixels> {
    named(cx, format!("sidebar-profile-{place}"))
        .unwrap_or_else(|| panic!("the list has no line for profile {place}"))
}

/// Where a part of that line was painted, if it was: its "mark", its "name",
/// or the "words" that say what Enter does. The words are found only where
/// the keyboard shows them; where they wait for the pointer they have no
/// name.
fn profile_part(cx: &mut VisualTestContext, place: usize, part: &str) -> Option<Bounds<Pixels>> {
    named(cx, format!("sidebar-profile-{place}-{part}"))
}

fn click_profile(cx: &mut VisualTestContext, place: usize) {
    let row = profile_row(cx, place);
    click(cx, row);
}

fn right_click_profile(cx: &mut VisualTestContext, place: usize) {
    let position = profile_row(cx, place).center();
    cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
}

/// Every rectangle of the frame as far as it shows, in logical pixels. GPUI
/// keeps a rectangle whole and clips it to the element that holds it; what
/// counts here is the part that is seen.
fn shown_quads(cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .map(|quad| quad.bounds.intersect(&quad.content_mask.bounds))
            .filter(|shown| shown.size.width.0 > 0. && shown.size.height.0 > 0.)
            .map(|shown| shown.map(|value| Pixels::from(value.0 / scale)))
            .collect()
    })
}

/// Holds that the line of such a profile and what is in it are inside the
/// sidebar, and that no rectangle of the frame shows beside the sidebar.
fn assert_inside(cx: &mut VisualTestContext, place: usize, room: Bounds<Pixels>) {
    let row = profile_row(cx, place);
    assert!(inside(row, room), "{row:?} in {room:?}");
    for part in ["mark", "name", "words"] {
        let Some(found) = profile_part(cx, place, part) else {
            continue;
        };
        assert!(inside(found, row), "the {part}: {found:?} in {row:?}");
    }
    for quad in shown_quads(cx) {
        assert!(
            quad.left() >= room.left() - px(1.) && quad.right() <= room.right() + px(1.),
            "{quad:?} shows beside {room:?}"
        );
    }
}

#[test]
fn profiles_without_a_pane_are_listed_after_the_hosts_in_the_order_given() {
    let lines = visible_lines(&with_profiles(), &Folded::default());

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
            "profile staging",
            "profile ops@backup",
        ]
    );
    // As the owner hands them over, not by their names. Each knows its
    // place among them.
    assert_eq!(
        lines[9],
        Line::Profile {
            profile: profile(STAGING),
            place: 0,
        }
    );
    assert_eq!(
        lines[10],
        Line::Profile {
            profile: profile(BACKUP),
            place: 1,
        }
    );
    // Such a line stands for its profile: not for a host, not for a pane.
    assert_eq!(lines[9].target(), unopened(STAGING));
    assert_eq!(lines[10].target(), unopened(BACKUP));
    // It is under no host.
    assert_eq!(lines[9].depth(), 0);
}

#[test]
fn such_profiles_follow_the_sessions_of_the_last_host_and_no_fold_hides_them() {
    let mut overview = with_sessions();
    overview.profiles = vec![profile(STAGING), profile(BACKUP)];
    assert_eq!(
        open_list(&overview)[8..],
        [
            "    release",
            "  session 89ab",
            "  session c3f0",
            "profile staging",
            "profile ops@backup",
        ]
    );

    // They belong to no host: whatever is folded, they are shown.
    let mut folded = Folded::default();
    folded.set_host("pi5", true);
    folded.set_host("build", true);
    assert_eq!(
        listing(&visible_lines(&overview, &folded)),
        [
            "pi5 [folded]",
            "build [folded]",
            "profile staging",
            "profile ops@backup",
        ]
    );
}

#[test]
fn without_such_profiles_no_line_stands_for_them() {
    for overview in [Overview::default(), overview(), with_sessions()] {
        let lines = visible_lines(&overview, &Folded::default());
        let profiles = lines
            .iter()
            .filter(|line| matches!(line, Line::Profile { .. }))
            .count();
        assert_eq!(profiles, 0, "{:?}", listing(&lines));
    }

    // With no host at all they are all there is.
    let alone = Overview {
        hosts: Vec::new(),
        profiles: vec![profile(STAGING), profile(BACKUP)],
    };
    let listed = open_list(&alone);
    assert_eq!(listed, ["profile staging", "profile ops@backup"]);
    // None of them waits for anybody.
    assert_eq!(waiting_count(&with_profiles()), 0);
}

#[test]
fn the_mark_of_such_a_profile_is_none_of_the_other_marks() {
    let states = [
        AgentState::Working,
        AgentState::Waiting,
        AgentState::Done,
        AgentState::Failed,
    ];
    for state in states {
        assert_ne!(PROFILE_MARK, state.mark(), "{state:?}");
    }
    let sessions = without_pane_text(1).expect("there is one");
    assert!(!sessions.contains(PROFILE_MARK));
    // A line in dashes, one cell of the terminal's typeface wide, so that
    // the name behind it starts on the grid.
    assert_eq!(PROFILE_MARK, "\u{254c}");
}

#[test]
fn the_words_about_such_a_profile_exist_in_german_and_english() {
    let text = mimir_ui::text;

    // What a click or Enter does.
    assert_eq!(text("sidebar.connect", "de"), "verbinden");
    assert_eq!(text("sidebar.connect", "en"), "connect");
    // It is the word the page "SSH" has on its button for the same thing.
    for locale in ["de", "en"] {
        assert_eq!(
            text("sidebar.connect", locale),
            text("ssh.connect", locale).to_lowercase()
        );
    }
}

#[gpui::test]
fn without_such_profiles_nothing_is_painted_for_them(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, with_profiles());
    assert!(named(cx, "sidebar-profile-0".to_owned()).is_some());
    assert!(named(cx, "sidebar-profile-1".to_owned()).is_some());
    let above = line_row(cx, 8);

    // Both have got a pane and are hosts now, or are gone.
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview(), cx));

    assert_eq!(shown(&sidebar, cx), open_list(&overview()));
    for part in ["", "-mark", "-name", "-words"] {
        assert!(
            named(cx, format!("sidebar-profile-0{part}")).is_none(),
            "sidebar-profile-0{part} is still painted"
        );
    }
    assert_eq!(line_row(cx, 8), above, "and the lines above stay put");
}

#[gpui::test]
fn such_a_profile_is_told_from_a_host_by_its_mark_and_by_the_room_above_it(
    cx: &mut TestAppContext,
) {
    let (_sidebar, cx, _events) = open(cx, with_profiles());
    let host_line = line_row(cx, 6);
    let above = line_row(cx, 8);
    let first = profile_row(cx, 0);
    let second = profile_row(cx, 1);
    let pad = mimir_ui::theme::PAD;
    let indent = mimir_ui::theme::INDENT;

    // A line like the others, as high and as wide.
    assert_eq!(first.size, host_line.size);
    assert_eq!(second.size, host_line.size);

    // The name of a host starts its line. Here a mark stands in that place,
    // and the name starts a step further in.
    for (place, row) in [(0, first), (1, second)] {
        let mark = profile_part(cx, place, "mark").expect("the mark");
        let name = profile_part(cx, place, "name").expect("the name");
        assert!(inside(mark, row), "{mark:?} in {row:?}");
        assert!(inside(name, row), "{name:?} in {row:?}");
        assert!(near(mark.left(), row.left() + px(pad)), "{mark:?}");
        assert!(near(mark.size.width, px(indent)), "{mark:?}");
        assert!(
            near(name.left(), row.left() + px(pad + indent)),
            "{name:?} in {row:?}"
        );
    }

    // Room is kept free between the hosts and the first of them, and less
    // than a line of it: no heading stands there. The next one follows at
    // once.
    let free = first.top() - above.bottom();
    assert!(
        free > px(pad - 1.) && free < px(mimir_ui::theme::ROW_HEIGHT),
        "{free:?} between {above:?} and {first:?}"
    );
    assert!(near(second.top(), first.bottom()));
}

#[gpui::test]
fn with_no_host_above_them_such_profiles_start_the_list(cx: &mut TestAppContext) {
    let alone = Overview {
        hosts: Vec::new(),
        profiles: vec![profile(STAGING), profile(BACKUP)],
    };
    let (sidebar, cx, events) = open(cx, alone);
    let lamp = lamp_row(cx);
    let first = profile_row(cx, 0);

    assert!(
        first.top() - lamp.bottom() < px(mimir_ui::theme::PAD),
        "no room is kept free above the first line of the list: {first:?} under {lamp:?}"
    );

    // The keyboard starts on the first of them, and its coming connects to
    // nothing.
    cx.focus(&sidebar);
    assert_eq!(cursor(&sidebar, cx), Some(unopened(STAGING)));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_click_on_such_a_profile_asks_for_a_pane_on_its_host_and_for_nothing_else(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, with_profiles());

    click_profile(cx, 0);

    assert_eq!(*events.borrow(), [connect_requested(STAGING)]);
    assert!(
        !has_keyboard(&sidebar, cx),
        "the owner gives the keyboard to the new pane, it does not stop here"
    );
    // The line stays until the owner takes it away, and nothing else in
    // the list has changed.
    assert_eq!(shown(&sidebar, cx), open_list(&with_profiles()));

    click_profile(cx, 1);
    assert_eq!(
        *events.borrow(),
        [connect_requested(STAGING), connect_requested(BACKUP)]
    );
}

#[gpui::test]
fn a_double_click_on_such_a_profile_is_one_wish(cx: &mut TestAppContext) {
    let (_sidebar, cx, events) = open(cx, with_profiles());
    let row = profile_row(cx, 0);

    click(cx, row);
    press_again(cx, row);

    assert_eq!(*events.borrow(), [connect_requested(STAGING)]);
}

#[gpui::test]
fn enter_on_such_a_profile_asks_for_a_pane_on_its_host(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_profiles());

    go_down(&sidebar, cx, 9);
    assert_eq!(cursor(&sidebar, cx), Some(unopened(STAGING)));
    assert_eq!(*events.borrow(), [], "the cursor on the line is no wish");
    cx.simulate_keystrokes("enter");

    assert_eq!(*events.borrow(), [connect_requested(STAGING)]);
    // The cursor stays on the line, and the line in the list.
    assert_eq!(cursor(&sidebar, cx), Some(unopened(STAGING)));
    assert_eq!(shown(&sidebar, cx), open_list(&with_profiles()));

    cx.simulate_keystrokes("down enter");
    assert_eq!(
        *events.borrow(),
        [connect_requested(STAGING), connect_requested(BACKUP)]
    );
}

#[gpui::test]
fn the_keyboard_walks_over_such_profiles_in_their_order_and_asks_for_nothing(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, with_profiles());

    // They are stops like the other lines, in the order they are shown.
    go_down(&sidebar, cx, 8);
    assert_eq!(cursor(&sidebar, cx), Some(pane(4)));
    cx.simulate_keystrokes("down");
    assert_eq!(cursor(&sidebar, cx), Some(unopened(STAGING)));
    cx.simulate_keystrokes("down");
    assert_eq!(cursor(&sidebar, cx), Some(unopened(BACKUP)));
    // The last of them holds the cursor like any last line.
    cx.simulate_keystrokes("down");
    assert_eq!(cursor(&sidebar, cx), Some(unopened(BACKUP)));
    // There is nothing to fold on such a line.
    cx.simulate_keystrokes("left right");
    assert_eq!(cursor(&sidebar, cx), Some(unopened(BACKUP)));
    cx.simulate_keystrokes("up up");
    assert_eq!(cursor(&sidebar, cx), Some(pane(4)));

    assert_eq!(shown(&sidebar, cx), open_list(&with_profiles()));
    assert_eq!(*events.borrow(), [], "moving the cursor asks for nothing");
}

#[gpui::test]
fn the_pointer_on_such_a_profile_picks_its_line_out_and_asks_for_nothing(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_profiles());
    let first = profile_row(cx, 0);
    let second = profile_row(cx, 1);
    assert!(!covered(cx, SURFACE_RAISED, first));

    cx.simulate_mouse_move(first.center(), None, Modifiers::none());
    assert!(covered(cx, SURFACE_RAISED, first));
    assert!(!covered(cx, SURFACE_RAISED, second));

    cx.simulate_mouse_move(second.center(), None, Modifiers::none());
    assert!(!covered(cx, SURFACE_RAISED, first));
    assert!(covered(cx, SURFACE_RAISED, second));

    assert_eq!(*events.borrow(), [], "resting on a line asks for nothing");
    assert!(!has_keyboard(&sidebar, cx));
    // No lamp is lit for it either: nobody waits, and nothing has failed.
    for row in [first, second] {
        assert!(!lit(cx, WAITING, row));
        assert!(!lit(cx, FAILED, row));
    }
}

#[gpui::test]
fn the_line_with_the_keyboard_says_in_words_what_enter_does(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_profiles());
    // The words wait for the pointer or for the keyboard.
    assert!(profile_part(cx, 0, "words").is_none());
    assert!(profile_part(cx, 1, "words").is_none());

    go_down(&sidebar, cx, 9);

    let row = profile_row(cx, 0);
    let name = profile_part(cx, 0, "name").expect("the name");
    let words = profile_part(cx, 0, "words").expect("the words");
    assert!(inside(words, row), "{words:?} in {row:?}");
    assert!(
        words.size.width > px(0.),
        "they have room behind a short name"
    );
    assert!(
        words.left() >= name.right() - px(1.),
        "and stand behind the name, not on it: {words:?} and {name:?}"
    );
    assert!(covered(cx, TEXT, row), "the cursor is outlined");
    assert!(profile_part(cx, 1, "words").is_none());

    // They go with the cursor.
    cx.simulate_keystrokes("down");
    assert!(profile_part(cx, 0, "words").is_none());
    assert!(profile_part(cx, 1, "words").is_some());

    // And they are gone when the keyboard is.
    cx.update(|window, cx| window.blur(cx));
    assert!(profile_part(cx, 1, "words").is_none());
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn such_a_profile_is_no_pane_and_has_no_digit(cx: &mut TestAppContext) {
    // Every pane has a digit, as the workspace gives them out.
    let mut overview = with_profiles();
    let panes = overview
        .hosts
        .iter_mut()
        .flat_map(|host| &mut host.directories)
        .flat_map(|directory| &mut directory.rows);
    for (place, row) in panes.enumerate() {
        row.digit = u8::try_from(place + 1).ok();
    }
    let (sidebar, cx, events) = open(cx, overview.clone());
    let rows = [profile_row(cx, 0), profile_row(cx, 1)];

    // No digit stands in its line.
    assert!(
        named(cx, "sidebar-digit-4".to_owned()).is_some(),
        "the panes have their digits"
    );
    for digit in 1..=9 {
        let Some(mark) = named(cx, format!("sidebar-digit-{digit}")) else {
            continue;
        };
        for row in rows {
            assert!(
                mark.bottom() <= row.top() + px(1.) || mark.top() >= row.bottom() - px(1.),
                "digit {digit} stands in the line of a profile"
            );
        }
    }

    // It lights no lamp, and it is not counted among the panes of a host.
    for row in rows {
        assert!(!lit(cx, WAITING, row));
        assert!(!lit(cx, FAILED, row));
    }
    assert_eq!(waiting_count(&overview), 0);
    let host_line = sidebar.read_with(cx, |sidebar, _| sidebar.lines()[6].clone());
    assert_eq!(
        host_line,
        Line::Host {
            host: "build".into(),
            folded: false,
            tally: Tally {
                rows: 1,
                waiting: 0,
                failed: 0,
            },
        }
    );

    // It is never the active pane, whichever pane has the keyboard.
    for pane in 1..=4 {
        sidebar.update(cx, |sidebar, cx| sidebar.set_active(Some(PaneId(pane)), cx));
        for row in rows {
            assert!(!covered(cx, SURFACE_RAISED, row));
        }
    }
    assert_eq!(*events.borrow(), []);

    // Chosen with the pointer or with the keyboard, it is never taken for
    // a pane.
    click(cx, rows[0]);
    go_down(&sidebar, cx, 1);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [connect_requested(STAGING), connect_requested(BACKUP)]
    );
    let taken_for_a_pane = events
        .borrow()
        .iter()
        .any(|event| matches!(event, SidebarEvent::PaneChosen(_)));
    assert!(!taken_for_a_pane);
}

#[gpui::test]
fn delete_and_a_right_click_on_such_a_profile_do_nothing(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_profiles());
    go_down(&sidebar, cx, 9);
    assert_eq!(cursor(&sidebar, cx), Some(unopened(STAGING)));

    // There is nothing on it to end or to delete, however long the key is
    // held, and nothing for Escape to take back.
    cx.simulate_keystrokes("delete delete delete escape");
    assert_eq!(shown(&sidebar, cx), open_list(&with_profiles()));
    assert!(!offered(&sidebar, cx));
    assert_eq!(cursor(&sidebar, cx), Some(unopened(STAGING)));

    // A right click offers nothing either, on neither of them, and moves
    // no cursor.
    for place in [0, 1] {
        right_click_profile(cx, place);
        assert_eq!(shown(&sidebar, cx), open_list(&with_profiles()));
        assert!(!offered(&sidebar, cx));
        assert_eq!(cursor(&sidebar, cx), Some(unopened(STAGING)));
    }
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_click_on_such_a_profile_takes_an_offer_to_end_a_session_back(cx: &mut TestAppContext) {
    let mut overview = with_sessions();
    overview.profiles = vec![profile(STAGING)];
    let (sidebar, cx, events) = open(cx, overview.clone());
    right_click_line(cx, 9);
    assert!(offered(&sidebar, cx));

    click_profile(cx, 0);

    // The profile is asked for, and no session is ended.
    assert_eq!(shown(&sidebar, cx), open_list(&overview));
    assert_eq!(*events.borrow(), [connect_requested(STAGING)]);
}

#[gpui::test]
fn the_line_stays_while_the_owner_hands_the_profile_over_again(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_profiles());
    let row = profile_row(cx, 0);
    click(cx, row);
    assert_eq!(*events.borrow(), [connect_requested(STAGING)]);

    // The pane is not there yet. The owner says the same again, with
    // something else changed meanwhile.
    let later = with_state(with_profiles(), 4, AgentState::Done);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(later.clone(), cx));

    assert_eq!(shown(&sidebar, cx), open_list(&later));
    assert_eq!(profile_row(cx, 0), row, "the line is where it was");
    // Nothing on it is switched off: whether a second wish opens a second
    // pane is up to the owner.
    click(cx, row);
    assert_eq!(
        *events.borrow(),
        [connect_requested(STAGING), connect_requested(STAGING)]
    );
}

#[gpui::test]
fn the_cursor_stays_with_its_profile_when_the_list_changes_around_it(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_profiles());
    go_down(&sidebar, cx, 10);
    assert_eq!(cursor(&sidebar, cx), Some(unopened(BACKUP)));

    // A directory goes away above, the profile before it has got a pane
    // and is a host now, and its own is called something else: it is
    // known by its id.
    let mut next = with_profiles();
    next.hosts[0].directories.pop();
    next.profiles.remove(0);
    next.profiles[0].label = "backup".into();
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(next.clone(), cx));
    assert_eq!(cursor(&sidebar, cx), Some(unopened(BACKUP)));
    assert_eq!(shown(&sidebar, cx), open_list(&next));
    let last = shown(&sidebar, cx).pop();
    assert_eq!(last.as_deref(), Some("profile backup"));

    // Its profile is gone: the cursor is at the top again.
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview(), cx));
    assert_eq!(cursor(&sidebar, cx), Some(host("pi5")));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_list_scrolls_to_a_profile_the_cursor_comes_to(cx: &mut TestAppContext) {
    // The profiles are the last lines of a list longer than the window:
    // the lines 82 and 83, under the eighty panes.
    let mut long = long_overview(80);
    long.profiles = vec![profile(STAGING), profile(BACKUP)];
    let (sidebar, cx, events) = open(cx, long);
    let room = room(cx);
    let last = profile_row(cx, 1);
    assert!(
        last.top() >= room.bottom(),
        "the list is longer than the room: {last:?} in {room:?}"
    );
    cx.focus(&sidebar);

    // More presses than there are lines; the last line holds the cursor.
    let presses = vec!["down"; 90].join(" ");
    cx.simulate_keystrokes(&presses);

    assert_eq!(cursor(&sidebar, cx), Some(unopened(BACKUP)));
    let last = profile_row(cx, 1);
    let lamp = lamp_row(cx);
    let below = cx
        .debug_bounds("sidebar-ssh")
        .expect("the first row under the list");
    assert!(
        last.top() >= lamp.bottom() - px(1.) && last.bottom() <= below.top() + px(1.),
        "the line with the cursor is in view: {last:?} between {lamp:?} and {below:?}"
    );
    assert!(covered(cx, TEXT, last));
    assert_eq!(*events.borrow(), [], "walking there connects to nothing");
}

#[gpui::test]
fn a_long_name_is_cut_with_a_sign_and_pushes_nothing_out_of_the_sidebar(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, with_profiles());
    let room_before = room(cx);
    let host_before = line_row(cx, 0);
    let row_before = profile_row(cx, 0);
    let pages_before = cx
        .debug_bounds("sidebar-ssh")
        .expect("the first row under the list");

    let mut long = with_profiles();
    long.profiles[0].label = "deploy@staging-eu-central-1.cluster-07.example.internal".into();
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(long, cx));

    // Nothing has grown and nothing has moved.
    assert_eq!(room(cx), room_before);
    assert_eq!(line_row(cx, 0), host_before);
    assert_eq!(cx.debug_bounds("sidebar-ssh"), Some(pages_before));
    let row = profile_row(cx, 0);
    assert_eq!(row, row_before);
    assert!(inside(row, room_before), "{row:?} in {room_before:?}");

    // The name ends inside its line. So it is laid out in the room it has
    // and ends with the sign of a cut; a name that the edge of the line
    // only clipped would reach past it. It takes the room up to the
    // padding of the line, and the mark before it keeps its own.
    let mark = profile_part(cx, 0, "mark").expect("the mark");
    let name = profile_part(cx, 0, "name").expect("the name");
    let pad = mimir_ui::theme::PAD;
    assert!(inside(name, row), "{name:?} in {row:?}");
    assert!(
        name.right() <= row.right() - px(pad - 1.) && name.right() > row.right() - px(2. * pad),
        "{name:?} in {row:?}"
    );
    assert!(near(mark.size.width, px(mimir_ui::theme::INDENT)));
    assert!(near(name.left(), mark.right()));

    // With the keyboard on the line, the words that say what Enter does
    // have no room left, and the name does not give way to them.
    go_down(&sidebar, cx, 9);
    assert_eq!(cursor(&sidebar, cx), Some(unopened(STAGING)));
    assert_eq!(profile_part(cx, 0, "name"), Some(name));
    let words = profile_part(cx, 0, "words").expect("the words");
    assert!(inside(words, row), "{words:?} in {row:?}");
    assert!(words.left() >= name.right() - px(1.));
    assert_inside(cx, 0, room_before);
}

#[gpui::test]
fn with_the_sidebar_at_its_smallest_such_a_line_still_paints_inside_it(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_profiles());
    let least = mimir_ui::theme::SIDEBAR_MIN_WIDTH;
    sidebar.update(cx, |sidebar, cx| sidebar.set_width(least, cx));
    let room = room(cx);
    assert!(near(room.size.width, px(least)), "{room:?}");

    // At rest. The mark keeps its room, and the name has what is left.
    assert_inside(cx, 0, room);
    assert_inside(cx, 1, room);
    let row = profile_row(cx, 1);
    let mark = profile_part(cx, 1, "mark").expect("the mark");
    let name = profile_part(cx, 1, "name").expect("the name");
    assert!(near(mark.size.width, px(mimir_ui::theme::INDENT)));
    assert!(name.size.width > px(0.), "{name:?}");

    // Under the pointer.
    cx.simulate_mouse_move(row.center(), None, Modifiers::none());
    assert!(covered(cx, SURFACE_RAISED, row));
    assert_inside(cx, 1, room);

    // With the keyboard on it, where the words that say what Enter does
    // are in the line as well. The name has not given way to them.
    go_down(&sidebar, cx, 10);
    assert_eq!(cursor(&sidebar, cx), Some(unopened(BACKUP)));
    assert!(covered(cx, TEXT, row));
    assert!(profile_part(cx, 1, "words").is_some());
    assert_inside(cx, 1, room);
    assert_eq!(profile_part(cx, 1, "name"), Some(name));

    // And a click on it still connects.
    click(cx, row);
    assert_eq!(*events.borrow(), [connect_requested(BACKUP)]);
}
