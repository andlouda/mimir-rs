//! The sidebar: agents by host and directory, the lamp that says who waits,
//! folding, the keyboard in the list, the sessions that run without a pane,
//! the SSH profiles nothing of which is open, and the foot that leads to
//! the pages.
//!
//! What the sidebar paints is read from the frame: a lit lamp, the picked-out
//! line and the outline of the cursor are rectangles in a colour of the
//! theme. Positions come from where the sidebar says its rows are, never
//! from fixed pixel values.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    point, px, size, Bounds, Entity, Focusable, Hsla, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, TestAppContext,
    VisualContext, VisualTestContext,
};
use mimir_proto::{PaneId, WaitsFor};
use mimir_ui::sidebar::{
    self, foot_plan, format_duration, lamp_text, lamp_text_in, session_age_text, session_line_text,
    session_tail, visible_lines, waiting_count, without_pane_text, AgentRow, DirectoryGroup,
    DropTarget, Folded, FolderGroup, FootTexts, HostGroup, Line, Manager, Overview, PageKind,
    ProfileRow, SessionAbout, SessionRow, Sidebar, SidebarEvent, Tally, Target, ToolCall,
    PROFILE_MARK,
};
use mimir_ui::theme::{
    AgentKind, AgentState, FAILED, GAP, LINE, PAD, ROW_HEIGHT, SIDEBAR_MIN_WIDTH, SIDEBAR_WIDTH,
    SURFACE_RAISED, TEXT, WAITING,
};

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
        manager: Manager::default(),
        host: None,
        tags: Vec::new(),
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
        manager: Manager::default(),
        host: None,
        tags: Vec::new(),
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
            running_for: Some(Duration::from_secs(7)),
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
        folders: Vec::new(),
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
        folders: Vec::new(),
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
        server: false,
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
                Line::Folder { name, folded, .. } => (format!("folder {name}"), *folded),
                Line::InFolder(row) => (row.label.clone(), false),
                Line::NewFolder => ("new folder".to_owned(), false),
                Line::Choice { choice, .. } => (format!("choice {choice:?}"), false),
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
        folders: Vec::new(),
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
    assert_eq!(lamp_text(0), "Mimir sees nobody waiting");
    assert_eq!(lamp_text(1), "1 agent waits for you");
    assert_eq!(lamp_text(2), "2 agents wait for you");
    assert_eq!(lamp_text(12), "12 agents wait for you");
}

/// The room the words of the lamp have in a sidebar this wide: what is
/// left of the width after the hairline at the edge of the sidebar, the
/// outline of the cursor and the pixel the tile keeps away from it at both
/// ends, and the room the tile keeps free around its words.
fn lamp_room(width: f32) -> f32 {
    width - GAP - 2. * 2. - 2. * (PAD - 2.)
}

/// Whether a text is whole in the lamp of a sidebar this wide, as the
/// terminal's typeface takes it.
fn whole_in_lamp(text: &str, width: f32) -> bool {
    text.chars().count() as f32 * ADVANCE <= lamp_room(width)
}

/// The number a text of the lamp starts with, if it starts with one.
fn number_in(text: &str) -> Option<usize> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[test]
fn at_the_usual_width_the_lamp_says_who_waits_in_words_that_are_whole() {
    // The long form has no room there in either language: it was cut off
    // in the middle of "for you".
    let said = [
        ("en", 1, "1 agent waits"),
        ("en", 2, "2 agents wait"),
        ("en", 12, "12 agents wait"),
        ("en", 120, "120 agents wait"),
        ("de", 1, "1 Agent wartet"),
        ("de", 2, "2 Agenten warten"),
        ("de", 12, "12 Agenten warten"),
        ("de", 120, "120 Agenten warten"),
    ];

    for (locale, waiting, expected) in said {
        let text = lamp_text_in(waiting, SIDEBAR_WIDTH, locale);

        assert_eq!(text, expected, "{locale}: {waiting}");
        assert!(whole_in_lamp(&text, SIDEBAR_WIDTH), "{locale}: {text}");
        assert_eq!(number_in(&text), Some(waiting), "{locale}: {text}");
    }
    // While nobody waits the lamp says what Mimir sees, whole.
    for (locale, expected) in [("en", "None seen"), ("de", "Niemand gesehen")] {
        let text = lamp_text_in(0, SIDEBAR_WIDTH, locale);
        assert_eq!(text, expected);
        assert!(whole_in_lamp(&text, SIDEBAR_WIDTH), "{locale}: {text}");
    }
}

#[test]
fn where_the_long_form_has_room_the_lamp_says_it_in_full() {
    let wide = 2. * SIDEBAR_WIDTH;

    assert_eq!(lamp_text_in(1, wide, "en"), "1 agent waits for you");
    assert_eq!(lamp_text_in(12, wide, "en"), "12 agents wait for you");
    assert_eq!(lamp_text_in(1, wide, "de"), "1 Agent wartet auf dich");
    assert_eq!(lamp_text_in(120, wide, "de"), "120 Agenten warten auf dich");
    for locale in ["en", "de"] {
        for waiting in [1, 2, 12, 120] {
            let text = lamp_text_in(waiting, wide, locale);
            assert!(whole_in_lamp(&text, wide), "{locale}: {text}");
        }
    }
}

#[test]
fn at_its_least_width_the_lamp_still_says_the_number() {
    let said = [
        ("en", 1, "1 waits"),
        ("en", 2, "2 wait"),
        ("en", 12, "12 wait"),
        ("en", 120, "120 wait"),
        ("de", 1, "1 wartet"),
        ("de", 2, "2 warten"),
        ("de", 12, "12 warten"),
        // Not even the one word has room beside three digits: the number
        // stands alone, on the lit lamp, and is not cut.
        ("de", 120, "120"),
    ];

    for (locale, waiting, expected) in said {
        let text = lamp_text_in(waiting, SIDEBAR_MIN_WIDTH, locale);

        assert_eq!(text, expected, "{locale}: {waiting}");
        assert!(whole_in_lamp(&text, SIDEBAR_MIN_WIDTH), "{locale}: {text}");
        assert_eq!(number_in(&text), Some(waiting), "{locale}: {text}");
    }
    // Nobody waits: one word that is whole says more than two that are cut.
    // In English two of them are whole there.
    assert_eq!(lamp_text_in(0, SIDEBAR_MIN_WIDTH, "en"), "None seen");
    assert_eq!(lamp_text_in(0, SIDEBAR_MIN_WIDTH, "de"), "Niemand");
}

#[test]
fn at_every_width_the_lamp_says_the_number_and_never_fewer_words_than_have_room() {
    for locale in ["en", "de"] {
        for waiting in [1usize, 2, 9, 12, 120, 1000] {
            let mut before = 0;
            for width in 40..=600u16 {
                let width = f32::from(width);
                let text = lamp_text_in(waiting, width, locale);

                // Whatever else gives way, the number is the number of
                // agents that wait, whole and first.
                assert_eq!(
                    number_in(&text),
                    Some(waiting),
                    "{locale} at {width}: {text}"
                );
                // From the least width the sidebar can be dragged to, what
                // the lamp says is whole.
                if width >= SIDEBAR_MIN_WIDTH {
                    assert!(whole_in_lamp(&text, width), "{locale} at {width}: {text}");
                }
                // A wider sidebar never says less.
                let length = text.chars().count();
                assert!(length >= before, "{locale} at {width}: {text}");
                before = length;
            }
            // With all the room there is, the long form.
            let long = mimir_ui::text(
                if waiting == 1 {
                    "sidebar.waiting_one"
                } else {
                    "sidebar.waiting_many"
                },
                locale,
            )
            .replace("%{count}", &waiting.to_string());
            assert_eq!(lamp_text_in(waiting, 600., locale), long, "{locale}");
        }
    }
}

#[test]
fn the_texts_of_the_sidebar_exist_in_german_and_english() {
    let text = mimir_ui::text;

    // What Mimir sees: an agent it does not know may wait.
    assert_eq!(
        text("sidebar.waiting_none", "de"),
        "Mimir sieht niemanden warten"
    );
    assert_eq!(
        text("sidebar.waiting_none", "en"),
        "Mimir sees nobody waiting"
    );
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
    // The same in fewer words, for a lamp that has no room for all of them.
    let shorter = [
        ("sidebar.waiting_none_seen", "Niemand gesehen", "None seen"),
        ("sidebar.waiting_none_short", "Niemand", "Nobody"),
        (
            "sidebar.waiting_one_short",
            "1 Agent wartet",
            "1 agent waits",
        ),
        (
            "sidebar.waiting_many_short",
            "%{count} Agenten warten",
            "%{count} agents wait",
        ),
        ("sidebar.waiting_one_shortest", "1 wartet", "1 waits"),
        (
            "sidebar.waiting_many_shortest",
            "%{count} warten",
            "%{count} wait",
        ),
    ];
    for (key, in_german, in_english) in shorter {
        assert_eq!(text(key, "de"), in_german);
        assert_eq!(text(key, "en"), in_english);
    }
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

/// Where the words of the lamp were painted.
fn lamp_words(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds("sidebar-lamp-text")
        .expect("the lamp says something")
}

/// One directory in which so many agents wait.
fn waiting_overview(agents: u64) -> Overview {
    Overview {
        hosts: vec![HostGroup {
            host: "pi5".into(),
            directories: vec![DirectoryGroup {
                path: "~/mimir".into(),
                rows: (1..=agents)
                    .map(|pane| agent(pane, &format!("worktree-{pane}"), AgentState::Waiting))
                    .collect(),
            }],
            without_pane: Vec::new(),
        }],
        profiles: Vec::new(),
        folders: Vec::new(),
    }
}

#[gpui::test]
fn the_words_of_the_lamp_are_painted_whole_at_the_usual_and_at_the_least_width(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, _events) = open(cx, overview());
    for agents in [0, 1, 2, 12, 120] {
        sidebar.update(cx, |sidebar, cx| {
            sidebar.set_overview(waiting_overview(agents), cx)
        });
        for width in [SIDEBAR_WIDTH, SIDEBAR_MIN_WIDTH] {
            set_width(&sidebar, cx, width);
            let lamp = lamp_row(cx);
            let words = lamp_words(cx);

            // The words start where the names of the hosts start, and they
            // stand inside the lamp.
            assert!(inside(words, lamp), "{words:?} in {lamp:?}");
            assert!(near(words.left(), lamp.left() + px(PAD)), "{words:?}");
            // Words that are cut fill their room to its end, where the sign
            // of the cut stands. These end before it: they are whole.
            let end = lamp.right() - px(PAD);
            assert!(
                words.right() < end - px(2.),
                "{agents} at {width}: {words:?} in a room that ends at {end:?}"
            );
            // And the lamp is lit as before, whatever it says.
            assert_eq!(lit(cx, WAITING, lamp), agents > 0, "{agents} at {width}");
        }
    }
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

/// The overview with the tool of pane 1 running for so long, or for a time
/// nobody knows.
fn running_for(running_for: Option<Duration>) -> Overview {
    let mut overview = overview();
    let rows = overview
        .hosts
        .iter_mut()
        .flat_map(|host| &mut host.directories)
        .flat_map(|directory| &mut directory.rows);
    for row in rows {
        if let Some(tool) = row.tool.as_mut() {
            tool.running_for = running_for;
        }
    }
    overview
}

/// Where a part of the tool that runs in a pane was painted, if it was:
/// `name` or `duration`.
fn running_part(cx: &mut VisualTestContext, pane: u64, part: &str) -> Option<Bounds<Pixels>> {
    named(cx, format!("sidebar-running-{pane}-{part}"))
}

#[gpui::test]
fn the_row_of_an_agent_at_work_shows_its_tool_and_for_how_long(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, overview());

    // Pane 1, line 2, runs `Bash` for 7 s: the name, then the duration, at
    // the right end of its line.
    let line = line_row(cx, 2);
    let name = running_part(cx, 1, "name").expect("the name of the tool");
    let duration = running_part(cx, 1, "duration").expect("its duration");
    assert!(inside(name, line));
    assert!(inside(duration, line));
    assert!(name.right() <= duration.left());
    // Pane 4 works too, but no tool runs there.
    assert!(running_part(cx, 4, "name").is_none());

    // The session names no time for the call: the name stands alone.
    let unknown = running_for(None);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(unknown, cx));
    assert!(running_part(cx, 1, "name").is_some());
    assert!(running_part(cx, 1, "duration").is_none());

    // The agent waits or is done: no tool runs, whatever the row was given.
    for state in [AgentState::Waiting, AgentState::Done] {
        let overview = with_state(running_for(Some(Duration::from_secs(7))), 1, state);
        sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview, cx));
        assert!(running_part(cx, 1, "name").is_none(), "{state:?}");
    }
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
        folders: Vec::new(),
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
        .expect("the entry for the settings was painted");

    // The last row of the sidebar, below the list and not part of it.
    assert!(near(row.bottom(), room.bottom()));
    assert_eq!(row.size.height, px(ROW_HEIGHT));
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
        .expect("the entry for the page about AI was painted");
    let settings = cx
        .debug_bounds("sidebar-settings")
        .expect("the entry for the settings was painted");

    // In the row above the settings, which stand in the right column
    // beside the log.
    assert!(near(ai.bottom(), settings.top()));
    assert!(near(ai.right(), settings.left()));
    assert_eq!(ai.size.height, px(ROW_HEIGHT));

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
        folders: Vec::new(),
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
fn the_way_to_the_ssh_profiles_begins_the_foot_with_the_vault_beside_it_and_ai_below(
    cx: &mut TestAppContext,
) {
    let (_sidebar, cx, events) = open(cx, overview());

    let ssh = cx
        .debug_bounds("sidebar-ssh")
        .expect("the entry for SSH was painted");
    let ai = cx
        .debug_bounds("sidebar-ai")
        .expect("the entry for the page about AI was painted");

    // The vault stands beside the profiles: its secrets belong to them.
    // The page about AI follows in the row under the two.
    let vault = cx
        .debug_bounds("sidebar-vault")
        .expect("the entry for the vault was painted");
    assert!(near(vault.top(), ssh.top()));
    assert!(near(ssh.right(), vault.left()));
    assert!(near(ssh.bottom(), ai.top()));
    assert!(near(vault.bottom(), ai.top()));
    assert!(near(ai.left(), ssh.left()));
    assert_eq!(ssh.size.height, px(ROW_HEIGHT));
    assert_eq!(vault.size.height, px(ROW_HEIGHT));

    click(cx, ssh);
    assert_eq!(*events.borrow(), [SidebarEvent::SshRequested]);
    events.borrow_mut().clear();
    click(cx, vault);
    assert_eq!(*events.borrow(), [SidebarEvent::VaultRequested]);
}

#[gpui::test]
fn the_way_to_the_log_stands_under_ai_and_before_the_settings(cx: &mut TestAppContext) {
    let (_sidebar, cx, events) = open(cx, overview());

    let ai = cx.debug_bounds("sidebar-ai").expect("the entry for AI");
    let log = cx
        .debug_bounds("sidebar-audit")
        .expect("the entry for the log was painted");
    let settings = cx
        .debug_bounds("sidebar-settings")
        .expect("the entry for the settings");

    // Under AI, and the settings beside it in the same row.
    assert!(near(log.top(), ai.bottom()));
    assert!(near(log.left(), ai.left()));
    assert!(near(log.top(), settings.top()));
    assert!(near(log.right(), settings.left()));
    assert_eq!(log.size.height, px(ROW_HEIGHT));

    click(cx, log);
    assert_eq!(*events.borrow(), [SidebarEvent::AuditRequested]);
}

#[gpui::test]
fn the_way_to_the_overview_stands_first_across_the_foot_and_asks_for_its_page(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, overview());

    let whole = foot(cx);
    let entry_bounds = cx
        .debug_bounds("sidebar-overview")
        .expect("the entry for the overview was painted");
    let ssh = cx.debug_bounds("sidebar-ssh").expect("the entry for SSH");
    // First in the foot, a row of its own across it; under it, since 24
    // December 2026, the sessions, then SSH.
    let sessions = cx
        .debug_bounds("sidebar-sessions")
        .expect("the entry for the sessions");
    assert!(near(entry_bounds.top(), whole.top()));
    assert!(near(entry_bounds.left(), whole.left()));
    assert!(near(entry_bounds.right(), whole.right()));
    assert!(near(entry_bounds.bottom(), sessions.top()));
    assert!(near(sessions.bottom(), ssh.top()));
    assert_eq!(entry_bounds.size.height, px(ROW_HEIGHT));
    let name = entry_part(cx, "name", "sidebar-overview").expect("the word");
    assert!(inside(name, entry_bounds), "{name:?} in {entry_bounds:?}");

    click(cx, entry_bounds);
    assert_eq!(*events.borrow(), [SidebarEvent::OverviewRequested]);
    assert_eq!(open_page(&sidebar, cx), None);

    // Open, its entry carries the bar.
    show_page(&sidebar, cx, Some(PageKind::Overview));
    let bar = open_mark(cx).expect("the overview is open");
    assert!(inside(bar, entry_bounds), "{bar:?} in {entry_bounds:?}");

    // In the narrowest sidebar it stays, first.
    set_width(&sidebar, cx, SIDEBAR_MIN_WIDTH);
    assert_eq!(read_order(cx).first(), Some(&"sidebar-overview"));
}

#[gpui::test]
fn the_way_to_the_hooks_stands_beside_ai_and_asks_for_their_page(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());

    let ai = cx.debug_bounds("sidebar-ai").expect("the entry for AI");
    let hooks = cx
        .debug_bounds("sidebar-hooks")
        .expect("the entry for the hooks was painted");
    let log = cx
        .debug_bounds("sidebar-audit")
        .expect("the entry for the log");

    // After AI, in its row, and above the log.
    assert!(near(hooks.top(), ai.top()));
    assert!(near(ai.right(), hooks.left()));
    assert!(near(hooks.bottom(), log.top()));
    assert_eq!(hooks.size.height, px(ROW_HEIGHT));
    let name = entry_part(cx, "name", "sidebar-hooks").expect("the word");
    assert!(inside(name, hooks), "{name:?} in {hooks:?}");

    click(cx, hooks);
    assert_eq!(*events.borrow(), [SidebarEvent::HooksRequested]);
    assert_eq!(open_page(&sidebar, cx), None);

    // Open, its entry carries the bar.
    show_page(&sidebar, cx, Some(PageKind::Hooks));
    let bar = open_mark(cx).expect("the hooks are open");
    assert!(inside(bar, hooks), "{bar:?} in {hooks:?}");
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
        folders: Vec::new(),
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

/// A session on this machine that no pane shows: it has no profile.
fn local(name: &str) -> SessionRow {
    SessionRow {
        profile: String::new(),
        session: name.into(),
    }
}

/// This machine with one pane, and a session on Mimir's own tmux server of
/// this machine that no pane shows: line 2.
fn with_a_local_session() -> Overview {
    Overview {
        hosts: vec![HostGroup {
            host: "pi5".into(),
            directories: vec![DirectoryGroup {
                path: String::new(),
                rows: vec![shell(1, "zsh")],
            }],
            without_pane: vec![local("pane-3")],
        }],
        profiles: Vec::new(),
        folders: Vec::new(),
    }
}

#[test]
fn a_session_on_this_machine_without_a_pane_stands_under_it_with_its_whole_name() {
    let lines = visible_lines(&with_a_local_session(), &Folded::default());

    assert_eq!(listing(&lines), ["pi5", "  zsh", "  session pane-3"]);
    // The name is short and of Mimir's making: it is shown whole.
    assert_eq!(
        lines[2],
        Line::Session {
            session: local("pane-3"),
            tail: "pane-3".into(),
        }
    );
    assert_eq!(lines[2].target(), Target::Session(local("pane-3")));
}

#[gpui::test]
fn a_session_on_this_machine_is_opened_and_ended_like_one_on_a_host(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_a_local_session());
    let opened = SidebarEvent::SessionOpenRequested {
        profile: String::new(),
        session: "pane-3".into(),
    };
    let ended = SidebarEvent::SessionEndRequested {
        profile: String::new(),
        session: "pane-3".into(),
    };

    click_line(cx, 2);
    assert_eq!(*events.borrow(), std::slice::from_ref(&opened));

    // Ending it takes the second step: the offer alone ends nothing.
    right_click_line(cx, 2);
    assert_eq!(shown(&sidebar, cx)[2..], ["  session pane-3", "    end"]);
    assert_eq!(*events.borrow(), std::slice::from_ref(&opened));
    click_line(cx, 3);
    assert_eq!(*events.borrow(), [opened, ended]);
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

/// The list without the lines of the folder menu of a pane, after checking
/// that every choice in it is one about folders.
fn without_folder_menu(list: Vec<String>) -> Vec<String> {
    list.into_iter()
        .filter(|line| {
            let Some(choice) = line.trim_start().strip_prefix("choice ") else {
                return true;
            };
            assert!(
                choice.starts_with("IntoNewFolder")
                    || choice.starts_with("Into ")
                    || choice.starts_with("OutOfFolder"),
                "only folder choices on a pane: {line}"
            );
            false
        })
        .collect()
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
    // Since the folders (21 December 2026) a right click on a pane offers
    // its folder menu; it never offers to end a session.
    assert_eq!(
        without_folder_menu(shown(&sidebar, cx)),
        open_list(&with_sessions())
    );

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
    // (A pane offers its folder menu since 21 December 2026, never more.)
    for line in [0, 1, 3, 6, 8] {
        right_click_line(cx, line);
        assert_eq!(
            without_folder_menu(shown(&sidebar, cx)),
            open_list(&waiting)
        );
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
        .debug_bounds("sidebar-overview")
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
        folders: Vec::new(),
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
        folders: Vec::new(),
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
        .debug_bounds("sidebar-overview")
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

// The foot: the way to the pages of the program. At the usual width of the
// sidebar the overview has a row of its own, then two entries stand in a
// row, and hairlines divide them:
//
//   -----------------------
//   Overview
//   -----------+-----------
//   SSH        | Vault
//   -----------+-----------
//   AI       2 | Log          two AI clients are connected
//   -----------+-----------
//   Settings
//
// Every entry is as high as a row of the list and draws the hairline over
// itself inside that row, and the one at its left where it stands in the
// right column. In a sidebar too narrow for the words of two entries in a
// row, five stand one under the other. The interface of these tests is
// in English; what holds for German words is read from the plan of the
// foot.

/// The pages in the order the foot shows them, each with the name of its
/// entry in the frame and with what a click on that entry asks for.
fn pages() -> [(PageKind, &'static str, SidebarEvent); 8] {
    [
        (
            PageKind::Overview,
            "sidebar-overview",
            SidebarEvent::OverviewRequested,
        ),
        (
            PageKind::Sessions,
            "sidebar-sessions",
            SidebarEvent::SessionsRequested,
        ),
        (PageKind::Ssh, "sidebar-ssh", SidebarEvent::SshRequested),
        (
            PageKind::Vault,
            "sidebar-vault",
            SidebarEvent::VaultRequested,
        ),
        (PageKind::Ai, "sidebar-ai", SidebarEvent::AiRequested),
        (
            PageKind::Hooks,
            "sidebar-hooks",
            SidebarEvent::HooksRequested,
        ),
        (
            PageKind::Audit,
            "sidebar-audit",
            SidebarEvent::AuditRequested,
        ),
        (
            PageKind::Settings,
            "sidebar-settings",
            SidebarEvent::SettingsRequested,
        ),
    ]
}

/// The names of the entries in the order of `pages`.
fn names() -> [&'static str; 8] {
    pages().map(|(_, selector, _)| selector)
}

/// The names of the entries the foot shows right now, in the order of
/// `pages`. Where the entries stand one under the other the hooks and the
/// log have no row: the foot is never higher than six rows.
fn shown_names(cx: &mut VisualTestContext) -> Vec<&'static str> {
    names()
        .into_iter()
        .filter(|selector| cx.debug_bounds(selector).is_some())
        .collect()
}

/// The pages whose entries the foot shows right now.
fn shown_pages(cx: &mut VisualTestContext) -> Vec<(PageKind, &'static str, SidebarEvent)> {
    pages()
        .into_iter()
        .filter(|(_, selector, _)| cx.debug_bounds(selector).is_some())
        .collect()
}

/// What the terminal's typeface takes for a character at the size of
/// chrome, in pixels, as measured (docs/PROBE-RESULTS.md).
const ADVANCE: f32 = 8.43;

/// Where the foot as a whole was painted.
fn foot(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds("sidebar-foot")
        .expect("the foot was painted")
}

/// Where the entry of the foot with this name was painted.
fn entry(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("the foot has no entry {selector}"))
}

/// Where the entries that are shown were painted, in the order of
/// `pages`.
fn entries(cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    shown_names(cx)
        .into_iter()
        .map(|selector| entry(cx, selector))
        .collect()
}

/// Where a part of an entry was painted, if it was: its "name", or the
/// "keys" that open its page.
fn entry_part(cx: &mut VisualTestContext, part: &str, selector: &str) -> Option<Bounds<Pixels>> {
    let tag = selector.trim_start_matches("sidebar-");
    named(cx, format!("sidebar-foot-{part}-{tag}"))
}

/// Where the entry for AI says that so many clients are connected, if it
/// says so.
fn clients_at(cx: &mut VisualTestContext, clients: usize) -> Option<Bounds<Pixels>> {
    named(cx, format!("sidebar-foot-count-{clients}"))
}

/// Where the word for that number was painted, if it was.
fn clients_word(cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds("sidebar-foot-count-word")
}

/// Where the open page is marked, if one is.
fn open_mark(cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds("sidebar-foot-open")
}

/// Makes the sidebar this wide, as its owner does when its edge is dragged.
fn set_width(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext, width: f32) {
    sidebar.update(cx, |sidebar, cx| sidebar.set_width(width, cx));
}

/// Says which page is shown in the place of the panes, as the owner of the
/// sidebar does.
fn show_page(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext, page: Option<PageKind>) {
    sidebar.update(cx, |sidebar, cx| sidebar.set_open_page(page, cx));
}

fn open_page(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext) -> Option<PageKind> {
    sidebar.read_with(cx, |sidebar, _| sidebar.open_page())
}

/// Says how many AI clients are connected, as the owner of the sidebar does.
fn set_clients(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext, clients: usize) {
    sidebar.update(cx, |sidebar, cx| sidebar.set_ai_clients(clients, cx));
}

/// The names of the entries in the order they are read: row after row, and
/// in a row from the left.
fn read_order(cx: &mut VisualTestContext) -> Vec<&'static str> {
    let mut found: Vec<(f32, f32, &'static str)> = shown_names(cx)
        .into_iter()
        .map(|selector| {
            let at = entry(cx, selector);
            (f32::from(at.top()), f32::from(at.left()), selector)
        })
        .collect();
    found.sort_by(|one, other| one.0.total_cmp(&other.0).then(one.1.total_cmp(&other.1)));
    found.into_iter().map(|(_, _, selector)| selector).collect()
}

/// Whether two things were painted in the same place, but for rounding.
fn same(one: Bounds<Pixels>, other: Bounds<Pixels>) -> bool {
    near(one.left(), other.left())
        && near(one.top(), other.top())
        && near(one.right(), other.right())
        && near(one.bottom(), other.bottom())
}

/// Every rectangle of the frame in a colour of the theme that is inside
/// the foot.
fn painted_in_foot(cx: &mut VisualTestContext, colour: u32) -> Vec<Bounds<Pixels>> {
    let whole = foot(cx);
    painted(cx, colour)
        .into_iter()
        .filter(|quad| inside(*quad, whole))
        .collect()
}

/// Every rectangle of the frame in a colour of the theme as far as it
/// shows, in logical pixels: what is left of it in the element that holds
/// it.
fn shown_painted(cx: &mut VisualTestContext, colour: u32) -> Vec<Bounds<Pixels>> {
    let colour: Hsla = gpui::rgb(colour).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| {
                quad.background.as_solid() == Some(colour) || quad.border_color == colour
            })
            .map(|quad| quad.bounds.intersect(&quad.content_mask.bounds))
            .filter(|shown| shown.size.width.0 > 0. && shown.size.height.0 > 0.)
            .map(|shown| shown.map(|value| Pixels::from(value.0 / scale)))
            .collect()
    })
}

/// How thick the hairlines are that something draws at its own edges, in
/// logical pixels: over it, at its right, under it and at its left. `None`
/// if it draws none.
fn hairlines(cx: &mut VisualTestContext, of: Bounds<Pixels>) -> Option<[f32; 4]> {
    let colour: Hsla = gpui::rgb(LINE).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        let unscaled =
            |bounds: Bounds<gpui::ScaledPixels>| bounds.map(|value| Pixels::from(value.0 / scale));
        // GPUI paints a border that is not the same on every side as one
        // quad for each side: a quad of the whole element in the colour of
        // the border, cut down to the strip of that side. What is left of
        // each such quad says which side it is and how thick.
        let strips: Vec<Bounds<Pixels>> = window
            .painted_quads()
            .iter()
            .filter(|quad| quad.border_color == colour)
            .filter(|quad| same(unscaled(quad.bounds), of))
            .map(|quad| unscaled(quad.bounds.intersect(&quad.content_mask.bounds)))
            .collect();
        if strips.is_empty() {
            return None;
        }
        let mut found = [0_f32; 4];
        for strip in strips {
            let (wide, high) = (strip.size.width, strip.size.height);
            let across = near(wide, of.size.width);
            let down = high > of.size.height / 2.;
            if across && !down && near(strip.top(), of.top()) {
                found[0] = f32::from(high);
            } else if across && !down && near(strip.bottom(), of.bottom()) {
                found[2] = f32::from(high);
            } else if !across && near(strip.left(), of.left()) {
                found[3] = f32::from(wide);
            } else if !across && near(strip.right(), of.right()) {
                found[1] = f32::from(wide);
            }
        }
        Some(found)
    })
}

/// Holds that an entry draws the hairline over itself, the one at its left
/// if it stands in the right column, and no other.
fn assert_hairlines(cx: &mut VisualTestContext, selector: &'static str, at_left: bool) {
    let own = entry(cx, selector);
    let found = hairlines(cx, own).unwrap_or_else(|| panic!("{selector} draws no hairline"));
    let at_left = if at_left { GAP } else { 0. };
    assert_eq!(found, [GAP, 0., 0., at_left], "{selector}");
}

/// Holds that no entry of the foot is marked as open: there is no bar,
/// nothing in the foot is in the colour of text, and no entry is picked
/// out.
fn assert_unmarked(cx: &mut VisualTestContext) {
    assert_eq!(open_mark(cx), None);
    let bright = painted_in_foot(cx, TEXT);
    assert!(bright.is_empty(), "{bright:?}");
    for selector in shown_names(cx) {
        let own = entry(cx, selector);
        assert!(
            !covered(cx, SURFACE_RAISED, own),
            "{selector} is picked out"
        );
    }
}

/// Holds that the foot and everything in it are inside the sidebar, every
/// part inside its entry and no part on another, and that no rectangle the
/// foot paints shows beside the sidebar.
fn assert_foot_inside(cx: &mut VisualTestContext, room: Bounds<Pixels>) {
    let whole = foot(cx);
    assert!(inside(whole, room), "{whole:?} in {room:?}");
    for selector in shown_names(cx) {
        let own = entry(cx, selector);
        assert!(inside(own, whole), "{selector}: {own:?} in {whole:?}");
        let name =
            entry_part(cx, "name", selector).unwrap_or_else(|| panic!("{selector} has no word"));
        assert!(inside(name, own), "{selector}: {name:?} in {own:?}");
        if let Some(keys) = entry_part(cx, "keys", selector) {
            assert!(inside(keys, own), "{selector}: {keys:?} in {own:?}");
            assert!(
                keys.left() >= name.right(),
                "{selector}: {keys:?} behind {name:?}"
            );
        }
    }
    // What stands behind "AI": the number of clients and the word for it.
    let ai = entry(cx, "sidebar-ai");
    let name = entry_part(cx, "name", "sidebar-ai").expect("the word of the entry for AI");
    let number = (1..=12).find_map(|clients| clients_at(cx, clients));
    for found in [number, clients_word(cx)].into_iter().flatten() {
        assert!(inside(found, ai), "{found:?} in {ai:?}");
        assert!(found.left() >= name.right(), "{found:?} behind {name:?}");
    }
    if let Some(bar) = open_mark(cx) {
        assert!(inside(bar, whole), "{bar:?} in {whole:?}");
    }
    // Everything from the top of the foot down is the foot's.
    let in_foot = shown_quads(cx)
        .into_iter()
        .filter(|quad| quad.bottom() > whole.top());
    for quad in in_foot {
        assert!(
            quad.left() >= room.left() - px(1.) && quad.right() <= room.right() + px(1.),
            "{quad:?} shows beside {room:?}"
        );
    }
}

#[test]
fn the_words_of_the_foot_exist_in_german_and_english() {
    let text = mimir_ui::text;
    let german = FootTexts::in_language("de");
    let english = FootTexts::in_language("en");
    let words = [
        ("sidebar.overview", "Übersicht", "Overview"),
        ("sidebar.ssh", "SSH", "SSH"),
        ("sidebar.vault", "Tresor", "Vault"),
        ("sidebar.ai", "KI", "AI"),
        ("sidebar.hooks", "Hooks", "Hooks"),
        ("sidebar.audit", "Protokoll", "Log"),
        ("sidebar.settings", "Einstellungen", "Settings"),
    ];

    // In the order the foot shows the pages.
    for (page, (key, in_german, in_english)) in PageKind::ALL.into_iter().zip(words) {
        assert_eq!(text(key, "de"), in_german);
        assert_eq!(text(key, "en"), in_english);
        // They are what the foot says.
        assert_eq!(german.name(page), in_german, "{page:?}");
        assert_eq!(english.name(page), in_english, "{page:?}");
    }
    // The word behind the number of AI clients.
    assert_eq!(text("sidebar.ai_clients_connected", "de"), "verbunden");
    assert_eq!(text("sidebar.ai_clients_connected", "en"), "connected");
    assert_eq!(german.connected(), "verbunden");
    assert_eq!(english.connected(), "connected");
    // The same in one text, for whoever has to say it in a sentence.
    assert_eq!(
        text("sidebar.ai_connected", "de"),
        "KI (%{count} verbunden)"
    );
    assert_eq!(
        text("sidebar.ai_connected", "en"),
        "AI (%{count} connected)"
    );
}

#[test]
fn the_keys_in_the_foot_are_those_of_the_list_of_shortcuts() {
    let english = FootTexts::in_language("en");
    let german = FootTexts::in_language("de");
    // What each page is opened with: what the list of shortcuts calls that,
    // and the keys as a user reads them.
    let keys = [
        // No key opens the overview.
        (PageKind::Overview, None),
        (
            PageKind::Ssh,
            Some(("keys.open_ssh", "Ctrl+Shift+S", "Strg+Umschalt+S")),
        ),
        (
            PageKind::Vault,
            Some(("keys.open_vault", "Ctrl+Shift+K", "Strg+Umschalt+K")),
        ),
        // No key opens the page about AI, nor the one with the hooks.
        (PageKind::Ai, None),
        (PageKind::Hooks, None),
        (
            PageKind::Audit,
            Some(("keys.open_audit", "Ctrl+Shift+L", "Strg+Umschalt+L")),
        ),
        (
            PageKind::Settings,
            Some(("keys.open_settings", "Ctrl+,", "Strg+,")),
        ),
    ];

    for (page, expected) in keys {
        let Some((does, in_english, in_german)) = expected else {
            assert_eq!(english.key(page), None, "{page:?}");
            assert_eq!(german.key(page), None, "{page:?}");
            continue;
        };
        assert_eq!(english.key(page), Some(in_english), "{page:?}");
        assert_eq!(german.key(page), Some(in_german), "{page:?}");
        // They are not written down a second time: they are the keys the
        // list of shortcuts has for that, and it has them once.
        let listed: Vec<&str> = mimir_ui::shortcuts::all()
            .iter()
            .filter(|shortcut| shortcut.label == does)
            .map(|shortcut| shortcut.keys)
            .collect();
        assert_eq!(listed.len(), 1, "{does}");
        let written = mimir_ui::shortcuts::display_in(listed[0], "en");
        assert_eq!(english.key(page), Some(written.as_str()), "{page:?}");
    }
}

#[test]
fn the_plan_of_the_foot_puts_two_in_a_row_only_where_every_word_stays_whole() {
    for locale in ["en", "de"] {
        let texts = FootTexts::in_language(locale);
        // How wide an entry is that shows its word whole, with the room it
        // keeps free at both edges.
        let whole = |page: PageKind| texts.name(page).chars().count() as f32 * ADVANCE + 2. * PAD;

        // In both languages: two in a row at the usual width, one under the
        // other at the smallest.
        assert!(
            foot_plan(SIDEBAR_WIDTH, &texts, 0).left.is_some(),
            "{locale}"
        );
        assert_eq!(
            foot_plan(SIDEBAR_MIN_WIDTH, &texts, 0).left,
            None,
            "{locale}"
        );

        let mut in_a_row = false;
        for width in 96..=600u16 {
            let width = f32::from(width);
            let plan = foot_plan(width, &texts, 0);
            match plan.left {
                Some(left) => {
                    in_a_row = true;
                    // The room of the foot, less the hairline at its edge
                    // and the one between the columns.
                    let right = width - 2. * GAP - left;
                    assert!(
                        left >= whole(PageKind::Ssh).max(whole(PageKind::Ai)),
                        "{locale} at {width}: {left}"
                    );
                    assert!(
                        right >= whole(PageKind::Vault).max(whole(PageKind::Hooks)),
                        "{locale} at {width}: {right}"
                    );
                    // The log and the settings share a row only where
                    // both words stay whole there.
                    if plan.last {
                        assert!(left >= whole(PageKind::Audit), "{locale} at {width}");
                        assert!(right >= whole(PageKind::Settings), "{locale} at {width}");
                    }
                    // The hairline between the columns is on a pixel.
                    assert_eq!(left, left.floor(), "{locale} at {width}");
                }
                // Once there is room for two in a row, there is at every
                // width above.
                None => assert!(!in_a_row, "{locale} at {width}"),
            }
            // The foot does not change its form when clients connect.
            for clients in 1..=9 {
                assert_eq!(
                    foot_plan(width, &texts, clients).left,
                    plan.left,
                    "{locale} at {width} with {clients}"
                );
            }
        }
        assert!(in_a_row, "{locale}");
    }
}

#[test]
fn the_hairline_between_the_columns_stands_in_the_middle_and_gives_way_to_the_longer_words() {
    let english = FootTexts::in_language("en");
    let german = FootTexts::in_language("de");
    let middle = |width: f32| ((width - 2. * GAP) / 2.).floor();

    // The words beside the hairline are short in both languages: at the
    // usual width both columns are as wide.
    assert_eq!(
        foot_plan(SIDEBAR_WIDTH, &english, 0).left,
        Some(middle(SIDEBAR_WIDTH))
    );
    assert_eq!(
        foot_plan(SIDEBAR_WIDTH, &german, 0).left,
        Some(middle(SIDEBAR_WIDTH))
    );

    // "Log" and "Settings" share the last row there; "Protokoll" and
    // "Einstellungen" do not fit beside each other and have a row each.
    assert!(foot_plan(SIDEBAR_WIDTH, &english, 0).last);
    assert!(!foot_plan(SIDEBAR_WIDTH, &german, 0).last);

    // In a wide sidebar it is in the middle in both languages, and the
    // last row is shared in both.
    let wide = 2. * SIDEBAR_WIDTH;
    assert_eq!(foot_plan(wide, &english, 0).left, Some(middle(wide)));
    assert_eq!(foot_plan(wide, &german, 0).left, Some(middle(wide)));
    assert!(foot_plan(wide, &german, 0).last);
    // Where the entries stand one under the other, none shares a row.
    assert!(!foot_plan(SIDEBAR_MIN_WIDTH, &english, 0).last);
}

#[test]
fn the_plan_shows_keys_only_where_every_entry_has_room_for_them() {
    let english = FootTexts::in_language("en");
    let german = FootTexts::in_language("de");

    // At the usual width the words have the room, in both languages.
    assert!(!foot_plan(SIDEBAR_WIDTH, &english, 0).keys);
    assert!(!foot_plan(SIDEBAR_WIDTH, &german, 0).keys);
    // At twice that width the English names of the keys fit beside the
    // words. "Strg+Umschalt+K" does not fit beside "Tresor" yet, so no
    // entry shows keys in German: not "Strg+," alone.
    assert!(foot_plan(2. * SIDEBAR_WIDTH, &english, 0).keys);
    assert!(!foot_plan(2. * SIDEBAR_WIDTH, &german, 0).keys);
    assert!(
        foot_plan(600., &german, 0).keys,
        "wide enough, the sidebar shows them in German as well"
    );

    // Once they are shown, they are shown at every width above.
    for texts in [&english, &german] {
        let mut shown = false;
        for width in 96..=600u16 {
            let plan = foot_plan(f32::from(width), texts, 0);
            assert!(plan.keys || !shown, "at {width}");
            shown = plan.keys;
        }
        assert!(shown);
    }
}

#[test]
fn the_plan_puts_the_word_behind_the_number_only_with_clients_and_with_room() {
    for locale in ["en", "de"] {
        let texts = FootTexts::in_language(locale);

        // Nobody is connected: there is no number and no word for it.
        for width in [SIDEBAR_MIN_WIDTH, SIDEBAR_WIDTH, 2. * SIDEBAR_WIDTH, 600.] {
            assert!(!foot_plan(width, &texts, 0).word, "{locale} at {width}");
        }
        // At the usual width "AI" has half a row: the number stands alone.
        assert!(!foot_plan(SIDEBAR_WIDTH, &texts, 2).word, "{locale}");
        assert!(foot_plan(2. * SIDEBAR_WIDTH, &texts, 2).word, "{locale}");
    }
}

#[gpui::test]
fn a_click_on_an_entry_of_the_foot_asks_for_its_page_and_for_nothing_else(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());

    // Where two entries stand in a row, and where they stand one under the
    // other.
    for width in [SIDEBAR_WIDTH, SIDEBAR_MIN_WIDTH] {
        set_width(&sidebar, cx, width);
        for (_, selector, event) in shown_pages(cx) {
            let own = entry(cx, selector);

            click(cx, own);

            assert_eq!(*events.borrow(), [event], "{selector} at {width}");
            events.borrow_mut().clear();
            assert!(
                !has_keyboard(&sidebar, cx),
                "the owner shows the page, the keyboard does not stop here"
            );
            // Which page is open is the owner's to say, not the click's.
            assert_eq!(open_page(&sidebar, cx), None);
        }
    }
}

#[gpui::test]
fn at_its_usual_width_the_foot_shows_the_pages_two_in_a_row_in_their_order(
    cx: &mut TestAppContext,
) {
    let (_sidebar, cx, _events) = open(cx, overview());
    let room = room(cx);
    let whole = foot(cx);
    let found = entries(cx);
    let [overview, sessions, ssh, vault, ai, hooks, log, settings] = found[..] else {
        panic!("eight entries at the usual width: {found:?}");
    };

    // The foot ends the sidebar, and is as wide as it but for the hairline
    // at its edge. It is five rows high, its hairlines included: the
    // sessions have had one since 24 December 2026.
    assert!(near(whole.bottom(), room.bottom()));
    assert!(near(whole.left(), room.left()));
    assert!(near(whole.right(), room.right() - px(GAP)));
    assert!(near(whole.size.height, px(5. * ROW_HEIGHT)), "{whole:?}");
    for own in [overview, sessions, ssh, vault, ai, hooks, log, settings] {
        assert_eq!(own.size.height, px(ROW_HEIGHT));
        assert!(inside(own, whole), "{own:?} in {whole:?}");
    }

    // The first row: the overview, across the foot. Under it, since 24
    // December 2026, the sessions, across the foot as well.
    assert!(near(overview.top(), whole.top()));
    assert!(near(overview.left(), whole.left()));
    assert!(near(overview.right(), whole.right()));
    assert!(near(sessions.top(), overview.bottom()));
    assert!(near(sessions.left(), whole.left()) && near(sessions.right(), whole.right()));
    assert_eq!(sessions.size.height, px(ROW_HEIGHT));
    // The second: SSH, and beside it the vault.
    assert!(near(ssh.top(), sessions.bottom()));
    assert!(near(ssh.left(), whole.left()));
    assert!(near(vault.top(), ssh.top()));
    assert!(near(vault.left(), ssh.right()));
    assert!(near(vault.right(), whole.right()));
    // The third: AI under SSH, the hooks under the vault.
    assert!(near(ai.top(), ssh.bottom()));
    assert!(near(hooks.top(), ai.top()));
    assert!(near(ai.left(), ssh.left()) && near(ai.right(), ssh.right()));
    assert!(near(hooks.left(), vault.left()) && near(hooks.right(), vault.right()));
    // The fourth: the log under AI, the settings beside it.
    assert!(near(log.top(), ai.bottom()));
    assert!(near(settings.top(), log.top()));
    assert!(near(log.left(), ai.left()) && near(log.right(), ai.right()));
    assert!(near(settings.left(), hooks.left()) && near(settings.right(), whole.right()));
    assert!(near(settings.bottom(), whole.bottom()));

    // Hairlines divide them: one over every entry, the first of which is
    // the hairline under the list, and one before each entry of the right
    // column. They are inside the rows; no entry is lower for them.
    assert_hairlines(cx, "sidebar-overview", false);
    assert_hairlines(cx, "sidebar-ssh", false);
    assert_hairlines(cx, "sidebar-vault", true);
    assert_hairlines(cx, "sidebar-ai", false);
    assert_hairlines(cx, "sidebar-hooks", true);
    assert_hairlines(cx, "sidebar-audit", false);
    assert_hairlines(cx, "sidebar-settings", true);

    // Read row after row, the entries are in the order given.
    assert_eq!(read_order(cx), names());
    // Every word is whole: it ends before the room its entry keeps free.
    for selector in names() {
        let own = entry(cx, selector);
        let name = entry_part(cx, "name", selector).expect("the word");
        assert!(name.left() >= own.left() + px(PAD), "{selector}");
        assert!(name.left() <= own.left() + px(PAD + GAP), "{selector}");
        assert!(name.right() <= own.right() - px(PAD), "{selector}");
    }
}

#[gpui::test]
fn in_a_sidebar_too_narrow_for_two_in_a_row_the_pages_stand_one_under_the_other(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, _events) = open(cx, overview());
    set_width(&sidebar, cx, SIDEBAR_MIN_WIDTH);
    let room = room(cx);
    let whole = foot(cx);
    let found = entries(cx);

    // Rows as high as those of the list that touch each other, in the
    // order given, each across the foot. That is the foot at its highest:
    // six rows, with the one of the sessions. The hooks and the log have no row of their own
    // here; the page about AI leads to both, and a key opens the log.
    assert_eq!(found.len(), 6, "{found:?}");
    assert!(cx.debug_bounds("sidebar-hooks").is_none());
    assert!(cx.debug_bounds("sidebar-audit").is_none());
    assert!(near(found[0].top(), whole.top()));
    for pair in found.windows(2) {
        assert!(near(pair[0].bottom(), pair[1].top()), "{pair:?}");
    }
    for own in &found {
        assert_eq!(own.size.height, px(ROW_HEIGHT));
        assert!(
            near(own.left(), whole.left()) && near(own.right(), whole.right()),
            "{own:?} in {whole:?}"
        );
    }
    assert!(near(found[5].bottom(), room.bottom()));
    assert!(near(whole.size.height, px(6. * ROW_HEIGHT)));
    assert_eq!(
        read_order(cx),
        [
            "sidebar-overview",
            "sidebar-sessions",
            "sidebar-ssh",
            "sidebar-vault",
            "sidebar-ai",
            "sidebar-settings"
        ]
    );
    // Each draws the hairline over itself inside its row, and no other.
    for selector in shown_names(cx) {
        assert_hairlines(cx, selector, false);
    }
}

#[gpui::test]
fn the_foot_is_never_higher_than_five_rows_and_lower_where_two_stand_in_a_row(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, _events) = open(cx, overview());
    // With all it can show: a number behind "AI", and a page that is open.
    set_clients(&sidebar, cx, 12);
    show_page(&sidebar, cx, Some(PageKind::Ai));
    let most = px(6. * ROW_HEIGHT);

    // From the smallest width to more than twice the usual one.
    for step in 0..=30u8 {
        let width = SIDEBAR_MIN_WIDTH + 10. * f32::from(step);
        set_width(&sidebar, cx, width);
        let whole = foot(cx);
        assert!(whole.size.height <= most, "{whole:?} at {width}");
        assert!(
            near(whole.bottom(), room(cx).bottom()),
            "{whole:?} at {width}"
        );
    }

    // At the usual width it is five rows, and the list has the one it
    // gave up.
    set_width(&sidebar, cx, SIDEBAR_WIDTH);
    let whole = foot(cx);
    assert!(near(whole.size.height, px(5. * ROW_HEIGHT)), "{whole:?}");
}

#[gpui::test]
fn the_open_page_is_marked_by_a_bar_down_its_entry_and_no_other_entry_is(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());

    for width in [SIDEBAR_WIDTH, SIDEBAR_MIN_WIDTH] {
        set_width(&sidebar, cx, width);
        for (page, selector, _) in shown_pages(cx) {
            show_page(&sidebar, cx, Some(page));
            assert_eq!(open_page(&sidebar, cx), Some(page));
            let own = entry(cx, selector);

            // The shape: a bar down the left edge of the entry, inside its
            // hairlines and as high as the entry is inside them, wider than
            // a hairline and far from a tile.
            let bar = open_mark(cx).unwrap_or_else(|| panic!("{selector} is open and not marked"));
            assert!(inside(bar, own), "{bar:?} in {own:?}");
            assert!(bar.left() <= own.left() + px(GAP), "{bar:?} in {own:?}");
            assert!(bar.top() <= own.top() + px(GAP), "{bar:?} in {own:?}");
            assert!(near(bar.bottom(), own.bottom()), "{bar:?} in {own:?}");
            assert!(
                bar.size.width > px(GAP) && bar.size.width <= px(4.),
                "{bar:?}"
            );
            // It is painted in the colour of text, and nothing else in the
            // foot is: one page is open.
            let bright = painted_in_foot(cx, TEXT);
            assert_eq!(bright.len(), 1, "{selector} at {width}: {bright:?}");
            assert!(same(bright[0], bar), "{bright:?} and {bar:?}");

            // Colour comes second: the entry is picked out, as the line of
            // the active pane is, and no other entry.
            assert!(covered(cx, SURFACE_RAISED, own), "{selector} at {width}");
            for other in shown_names(cx) {
                if other != selector {
                    let other = entry(cx, other);
                    assert!(!covered(cx, SURFACE_RAISED, other), "{other:?}");
                }
            }
        }
    }
    assert_eq!(
        *events.borrow(),
        [],
        "saying which page is open asks for nothing"
    );
}

#[gpui::test]
fn with_no_page_open_no_entry_of_the_foot_is_marked(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());

    // Until its owner says otherwise, the panes are shown.
    assert_eq!(open_page(&sidebar, cx), None);
    for width in [SIDEBAR_WIDTH, SIDEBAR_MIN_WIDTH] {
        set_width(&sidebar, cx, width);
        assert_unmarked(cx);

        // A page comes and goes again, and its mark with it.
        show_page(&sidebar, cx, Some(PageKind::Vault));
        assert!(open_mark(cx).is_some());
        show_page(&sidebar, cx, None);
        assert_eq!(open_page(&sidebar, cx), None);
        assert_unmarked(cx);
    }
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_pointer_on_an_entry_picks_it_out_but_marks_nothing_and_asks_for_nothing(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, overview());
    show_page(&sidebar, cx, Some(PageKind::Ssh));
    let ssh = entry(cx, "sidebar-ssh");
    let log = entry(cx, "sidebar-audit");
    let settings = entry(cx, "sidebar-settings");
    let bar = open_mark(cx).expect("SSH is open");
    assert!(!covered(cx, SURFACE_RAISED, log));

    cx.simulate_mouse_move(log.center(), None, Modifiers::none());

    // As bright as the open page, and told from it by the bar it has not.
    assert!(covered(cx, SURFACE_RAISED, log));
    assert!(
        covered(cx, SURFACE_RAISED, ssh),
        "the open page stays picked out"
    );
    assert!(!covered(cx, SURFACE_RAISED, settings));
    assert_eq!(open_mark(cx), Some(bar), "the bar stays with the open page");
    assert_eq!(painted_in_foot(cx, TEXT).len(), 1, "one bar and no more");

    // The pointer goes on, and nothing stays behind.
    cx.simulate_mouse_move(settings.center(), None, Modifiers::none());
    assert!(!covered(cx, SURFACE_RAISED, log));
    assert!(covered(cx, SURFACE_RAISED, settings));

    // Resting on an entry asks for nothing and opens nothing.
    assert_eq!(*events.borrow(), []);
    assert_eq!(open_page(&sidebar, cx), Some(PageKind::Ssh));
    assert!(!has_keyboard(&sidebar, cx));
}

#[gpui::test]
fn the_entry_for_ai_shows_how_many_clients_are_connected_and_nothing_while_none_is(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, overview());

    for width in [SIDEBAR_WIDTH, SIDEBAR_MIN_WIDTH] {
        set_width(&sidebar, cx, width);
        set_clients(&sidebar, cx, 0);
        let before = entries(cx);
        for clients in [0, 1, 2, 12] {
            assert!(clients_at(cx, clients).is_none(), "{clients} at {width}");
        }

        set_clients(&sidebar, cx, 2);
        let ai = entry(cx, "sidebar-ai");
        let name = entry_part(cx, "name", "sidebar-ai").expect("the word of the entry");
        let number = clients_at(cx, 2).expect("the entry says that two are connected");
        // In the entry, behind its word and not on it, and whole.
        assert!(inside(number, ai), "{number:?} in {ai:?}");
        assert!(number.size.width > px(0.), "{number:?}");
        assert!(name.size.width > px(0.), "{name:?}");
        assert!(number.left() >= name.right(), "{number:?} behind {name:?}");
        assert!(clients_at(cx, 1).is_none());
        // No lamp is lit for a client: nobody waits, and nothing failed.
        assert!(!lit(cx, WAITING, ai));
        assert!(!lit(cx, FAILED, ai));
        // Nothing has moved when the clients came.
        assert_eq!(entries(cx), before, "at {width}");

        // The number follows the clients.
        set_clients(&sidebar, cx, 12);
        let number = clients_at(cx, 12).expect("twelve by now");
        assert!(inside(number, ai), "{number:?} in {ai:?}");
        assert!(clients_at(cx, 2).is_none());

        set_clients(&sidebar, cx, 0);
        assert!(clients_at(cx, 12).is_none(), "nobody is connected now");
        assert_eq!(entries(cx), before, "at {width}");
    }

    // With a number behind its word the entry leads to its page as before.
    set_clients(&sidebar, cx, 2);
    let ai = entry(cx, "sidebar-ai");
    click(cx, ai);
    assert_eq!(*events.borrow(), [SidebarEvent::AiRequested]);
    // And the same is still said in one text.
    let said = sidebar.read_with(cx, |sidebar, _| sidebar.ai_label());
    assert_eq!(said, "AI (2 connected)");
}

#[gpui::test]
fn the_number_of_ai_clients_is_followed_by_its_word_where_there_is_room(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, overview());
    set_clients(&sidebar, cx, 2);

    // At the usual width "AI" has half a row: the number stands alone.
    assert!(clients_at(cx, 2).is_some());
    assert!(clients_word(cx).is_none());

    // In a wide sidebar the word follows the number, at the end of the
    // entry and whole.
    set_width(&sidebar, cx, 2. * SIDEBAR_WIDTH);
    let ai = entry(cx, "sidebar-ai");
    let number = clients_at(cx, 2).expect("the number");
    let word = clients_word(cx).expect("the word for the number");
    assert!(inside(word, ai), "{word:?} in {ai:?}");
    assert!(word.size.width > px(0.), "{word:?}");
    assert!(word.left() >= number.right(), "{word:?} behind {number:?}");
    assert!(
        near(word.right(), ai.right() - px(PAD)),
        "{word:?} in {ai:?}"
    );

    // Without clients there is no number, and no word for it.
    set_clients(&sidebar, cx, 0);
    assert!(clients_word(cx).is_none());
    assert!(clients_at(cx, 2).is_none());
}

#[gpui::test]
fn in_a_wide_sidebar_every_entry_shows_the_keys_that_open_its_page(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());
    let with_keys = [
        "sidebar-ssh",
        "sidebar-vault",
        "sidebar-audit",
        "sidebar-settings",
    ];

    // At the usual width the words have the room. No entry shows keys,
    // rather than one or two of them.
    for selector in shown_names(cx) {
        assert!(entry_part(cx, "keys", selector).is_none(), "{selector}");
    }

    set_width(&sidebar, cx, 2. * SIDEBAR_WIDTH);
    for selector in with_keys {
        let own = entry(cx, selector);
        let name = entry_part(cx, "name", selector).expect("the word");
        let keys =
            entry_part(cx, "keys", selector).unwrap_or_else(|| panic!("{selector} shows no keys"));
        // At the end of the entry, behind the word and clear of it.
        assert!(inside(keys, own), "{keys:?} in {own:?}");
        assert!(keys.size.width > px(0.), "{keys:?}");
        assert!(
            near(keys.right(), own.right() - px(PAD)),
            "{keys:?} in {own:?}"
        );
        assert!(
            keys.left() >= name.right() + px(PAD) - px(1.),
            "{keys:?} behind {name:?}"
        );
    }
    // No key opens the page about AI.
    assert!(entry_part(cx, "keys", "sidebar-ai").is_none());

    // The keys are shown, not pressed: a click on them is a click on their
    // entry.
    let keys = entry_part(cx, "keys", "sidebar-vault").expect("the keys of the vault");
    click(cx, keys);
    assert_eq!(*events.borrow(), [SidebarEvent::VaultRequested]);

    // Back at the usual width they are gone again.
    set_width(&sidebar, cx, SIDEBAR_WIDTH);
    for selector in shown_names(cx) {
        assert!(entry_part(cx, "keys", selector).is_none(), "{selector}");
    }
    // No key opens the page with the hooks either.
    assert!(entry_part(cx, "keys", "sidebar-hooks").is_none());
}

#[gpui::test]
fn at_its_smallest_and_at_twice_its_usual_width_the_foot_paints_inside_the_sidebar(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, _events) = open(cx, overview());
    set_clients(&sidebar, cx, 12);

    for width in [SIDEBAR_MIN_WIDTH, 2. * SIDEBAR_WIDTH] {
        set_width(&sidebar, cx, width);
        let room = room(cx);
        assert!(near(room.size.width, px(width)), "{room:?}");

        // At rest, with the panes shown.
        show_page(&sidebar, cx, None);
        assert_foot_inside(cx, room);

        // Every page open in turn, with the pointer on its entry: all that
        // the foot can paint.
        for (page, selector, _) in shown_pages(cx) {
            show_page(&sidebar, cx, Some(page));
            let own = entry(cx, selector);
            cx.simulate_mouse_move(own.center(), None, Modifiers::none());
            assert!(covered(cx, SURFACE_RAISED, own), "{selector} at {width}");
            assert!(open_mark(cx).is_some(), "{selector} at {width}");
            assert_foot_inside(cx, room);
        }
    }
}

#[gpui::test]
fn a_word_that_has_no_room_is_cut_with_a_sign_and_stays_inside_its_entry(cx: &mut TestAppContext) {
    // No English word of the foot is too long for the smallest sidebar, as
    // "Einstellungen" is. So the sidebar is made narrower than its owner
    // lets it get: too narrow for "Settings" in a row of its own.
    let (sidebar, cx, events) = open(cx, overview());
    set_clients(&sidebar, cx, 2);
    set_width(&sidebar, cx, 64.);
    let room = room(cx);
    let own = entry(cx, "sidebar-settings");
    let name = entry_part(cx, "name", "sidebar-settings").expect("the word");

    // The word ends inside its entry, where the room begins that the entry
    // keeps free at its edge. So it is laid out in the room it has and
    // ends with the sign of a cut; a word that the edge of the entry only
    // clipped would reach past it.
    assert!(inside(name, own), "{name:?} in {own:?}");
    assert!(near(name.left(), own.left() + px(PAD)), "{name:?}");
    assert!(
        near(name.right(), own.right() - px(PAD)),
        "{name:?} in {own:?}"
    );
    assert!(name.size.width > px(0.), "{name:?}");
    // A word that fits is as wide as it is, and ends before that room.
    let short = entry_part(cx, "name", "sidebar-ssh").expect("the word");
    assert!(short.size.width < name.size.width, "{short:?}");
    assert_foot_inside(cx, room);

    // The number behind "AI" is not what gives way.
    let ai = entry(cx, "sidebar-ai");
    let number = clients_at(cx, 2).expect("the number of clients");
    assert!(inside(number, ai), "{number:?} in {ai:?}");
    assert!(
        near(number.right(), ai.right() - px(PAD)),
        "{number:?} in {ai:?}"
    );

    // And a click on the entry still asks for its page.
    click(cx, own);
    assert_eq!(*events.borrow(), [SidebarEvent::SettingsRequested]);
}

#[gpui::test]
fn the_foot_never_overlaps_the_list_above_it_also_in_a_low_window(cx: &mut TestAppContext) {
    // Every line of a pane lights a lamp, so that every such line that
    // shows paints something.
    let mut waiting = long_overview(80);
    for row in &mut waiting.hosts[0].directories[0].rows {
        row.state = Some(AgentState::Waiting);
    }
    let (sidebar, cx, _events) = open(cx, waiting);

    // In both forms of the foot.
    for width in [SIDEBAR_WIDTH, SIDEBAR_MIN_WIDTH] {
        set_width(&sidebar, cx, width);
        // From a window with room to spare down to one that is lower than
        // the head and the foot of the sidebar together.
        // The foot in one column has a row for the sessions as well since 24
        // December 2026: the list has room in a window one row higher.
        let has_room = if width == SIDEBAR_WIDTH {
            240.
        } else {
            240. + ROW_HEIGHT
        };
        for height in [900., 300., 240. + ROW_HEIGHT, 240., 100.] {
            cx.simulate_resize(size(px(800.), px(height)));
            cx.run_until_parked();
            let room = room(cx);
            assert!(near(room.size.height, px(height)), "{room:?}");
            let lamp = lamp_row(cx);
            let whole = foot(cx);

            // The foot stands under the lamp row and the hairline of that
            // row: it is never pushed onto the head either.
            assert!(
                whole.top() >= lamp.bottom() + px(GAP),
                "{whole:?} under {lamp:?}"
            );
            // Where the window has the room, the foot ends the sidebar.
            if height >= 240. {
                assert!(near(whole.bottom(), room.bottom()), "{whole:?} in {room:?}");
            }

            // What shows of the list are the lamps of its lines. None of
            // them shows in the foot, which begins with its own hairline.
            let lines: Vec<Bounds<Pixels>> = shown_painted(cx, WAITING)
                .into_iter()
                .filter(|lit| lit.top() >= lamp.bottom())
                .collect();
            for line in &lines {
                assert!(
                    line.bottom() <= whole.top() + px(1.),
                    "{line:?} over {whole:?} at {width} by {height}"
                );
            }
            if height >= has_room {
                assert!(
                    !lines.is_empty(),
                    "the list has room at {width} by {height}"
                );
            }
        }
    }
}

// Managers: how many subagents an agent runs and what it waits for.

fn manager(subagents: u32, waits_for: Option<WaitsFor>) -> Manager {
    Manager {
        subagents,
        waits_for,
    }
}

#[test]
fn a_manager_says_its_subagents_and_what_it_waits_for_in_words() {
    let english = |subagents, waits_for| manager(subagents, waits_for).words_in("en");
    let german = |subagents, waits_for| manager(subagents, waits_for).words_in("de");

    // Nothing to say.
    assert_eq!(english(0, None), None);
    assert_eq!(german(0, None), None);
    // Subagents that run.
    assert_eq!(english(1, None).as_deref(), Some("1 subagent"));
    assert_eq!(english(3, None).as_deref(), Some("3 subagents"));
    assert_eq!(german(1, None).as_deref(), Some("1 Unteragent"));
    assert_eq!(german(3, None).as_deref(), Some("3 Unteragenten"));
    // What it waits for.
    assert_eq!(
        german(0, Some(WaitsFor::Permission)).as_deref(),
        Some("wartet auf Freigabe")
    );
    assert_eq!(
        german(0, Some(WaitsFor::Input)).as_deref(),
        Some("wartet auf Eingabe")
    );
    assert_eq!(
        german(3, Some(WaitsFor::Subagents)).as_deref(),
        Some("wartet auf 3 Unteragenten")
    );
    assert_eq!(
        german(1, Some(WaitsFor::Subagents)).as_deref(),
        Some("wartet auf 1 Unteragenten")
    );
    assert_eq!(
        german(0, Some(WaitsFor::Subagents)).as_deref(),
        Some("wartet auf Unteragenten")
    );
    assert_eq!(
        english(0, Some(WaitsFor::Permission)).as_deref(),
        Some("waits for permission")
    );
    assert_eq!(
        english(0, Some(WaitsFor::Input)).as_deref(),
        Some("waits for input")
    );
    assert_eq!(
        english(2, Some(WaitsFor::Subagents)).as_deref(),
        Some("waits for 2 subagents")
    );
    // Waiting for the user while subagents run: both.
    assert_eq!(
        german(2, Some(WaitsFor::Permission)).as_deref(),
        Some("wartet auf Freigabe · 2 Unteragenten")
    );
    assert_eq!(
        english(1, Some(WaitsFor::Input)).as_deref(),
        Some("waits for input · 1 subagent")
    );
    // The language of the interface is English in the tests.
    assert_eq!(
        manager(3, Some(WaitsFor::Subagents)).words().as_deref(),
        Some("waits for 3 subagents")
    );
}

/// The overview with this manager at pane 1 (line 2), which works, with
/// or without its tool.
fn with_manager(manager: Manager, tool: bool) -> Overview {
    let mut overview = overview();
    for row in overview
        .hosts
        .iter_mut()
        .flat_map(|host| &mut host.directories)
        .flat_map(|directory| &mut directory.rows)
        .filter(|row| row.pane == PaneId(1))
    {
        row.manager = manager;
        if !tool {
            row.tool = None;
        }
    }
    overview
}

#[gpui::test]
fn the_row_of_a_manager_says_its_subagents_and_what_it_waits_for(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, overview());
    // Nothing to say: no words.
    assert!(named(cx, "sidebar-manager-1".to_owned()).is_none());

    // Its turn is over and it waits for its subagents: no tool runs.
    let waits = with_manager(manager(3, Some(WaitsFor::Subagents)), false);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(waits, cx));
    let line = line_row(cx, 2);
    let words = named(cx, "sidebar-manager-1".to_owned()).expect("the words of the manager");
    assert!(inside(words, line));
    // A manager that waits for its subagents works: it lights no lamp.
    let shown = sidebar.read_with(cx, |sidebar, _| sidebar.overview().clone());
    assert_eq!(waiting_count(&shown), 0);

    // It works, with subagents and a tool of its own: the words, then the
    // tool, at the right end of the line.
    let works = with_manager(manager(2, None), true);
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(works, cx));
    let line = line_row(cx, 2);
    let words = named(cx, "sidebar-manager-1".to_owned()).expect("the words of the manager");
    let tool = running_part(cx, 1, "name").expect("the name of the tool");
    assert!(inside(words, line));
    assert!(inside(tool, line));
    assert!(words.right() <= tool.left());

    // A pane without an agent says nothing of subagents, whatever it was
    // given.
    let mut overview = overview();
    for row in overview
        .hosts
        .iter_mut()
        .flat_map(|host| &mut host.directories)
        .flat_map(|directory| &mut directory.rows)
        .filter(|row| row.pane == PaneId(3))
    {
        row.manager = manager(2, None);
    }
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview, cx));
    assert!(named(cx, "sidebar-manager-3".to_owned()).is_none());
}

// Folders. The overview with two folders: pane 2 is in "mimir", "notes" is
// empty. The lines:
//
//   0  folder mimir
//   1    fix-paste      pane 2, with its host
//   2  folder notes     empty
//   3  pi5
//   4    ~/mimir
//   5      main         pane 1
//   6    ~/notes
//   7      zsh          pane 3
//   8  build
//   9    /srv/app
//  10      release      pane 4

const FOLDER_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const FOLDER_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn with_folders() -> Overview {
    let mut overview = overview();
    let moved = overview.hosts[0].directories[0].rows.remove(1);
    overview.folders = vec![
        FolderGroup {
            id: FOLDER_A.into(),
            name: "mimir".into(),
            rows: vec![AgentRow {
                host: Some("pi5".into()),
                ..moved
            }],
        },
        FolderGroup {
            id: FOLDER_B.into(),
            name: "notes".into(),
            rows: Vec::new(),
        },
    ];
    overview
}

/// Where something with this name for tests was painted, if it was.
fn shown_at(cx: &mut VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    let selector: &'static str = Box::leak(selector.into_boxed_str());
    cx.debug_bounds(selector)
}

fn click_painted(cx: &mut VisualTestContext, selector: String) {
    let bounds = shown_at(cx, selector.clone()).unwrap_or_else(|| panic!("{selector} is shown"));
    click(cx, bounds);
}

#[test]
fn folders_stand_above_the_hosts_with_their_panes_a_step_in() {
    let lines = visible_lines(&with_folders(), &Folded::default());
    assert_eq!(
        listing(&lines),
        [
            "folder mimir",
            "  fix-paste",
            "folder notes",
            "pi5",
            "  ~/mimir",
            "    main",
            "  ~/notes",
            "    zsh",
            "build",
            "  /srv/app",
            "    release",
        ]
    );
    // A pane in a folder is the same pane: choosing its line chooses it.
    assert_eq!(lines[1].target(), Target::Pane(PaneId(2)));
    // A folded folder hides its panes.
    let mut folded = Folded::default();
    folded.set_folder(FOLDER_A, true);
    let lines = visible_lines(&with_folders(), &folded);
    assert_eq!(
        listing(&lines)[..2],
        ["folder mimir [folded]", "folder notes"]
    );
}

#[test]
fn two_worktrees_of_one_repository_are_two_groups_after_the_panes_without_one() {
    // As the window groups them: under the folders, the panes of a host
    // outside any repository first, then each Git directory with its panes
    // in the order of their numbers.
    let overview = Overview {
        hosts: vec![HostGroup {
            host: "agents-vm".into(),
            directories: vec![
                DirectoryGroup {
                    path: String::new(),
                    rows: vec![shell(2, "bash")],
                },
                DirectoryGroup {
                    path: "~/src/app".into(),
                    rows: vec![agent(1, "main", AgentState::Working), shell(5, "vim")],
                },
                DirectoryGroup {
                    path: "\u{2026}/wt/app-hotfix".into(),
                    rows: vec![agent(4, "worktree hotfix", AgentState::Waiting)],
                },
            ],
            without_pane: Vec::new(),
        }],
        profiles: Vec::new(),
        folders: vec![FolderGroup {
            id: FOLDER_A.into(),
            name: "managers".into(),
            rows: vec![AgentRow {
                host: Some("agents-vm".into()),
                ..agent(3, "main", AgentState::Done)
            }],
        }],
    };

    let lines = visible_lines(&overview, &Folded::default());

    assert_eq!(
        listing(&lines),
        [
            "folder managers",
            "  main",
            "agents-vm",
            "  bash",
            "  ~/src/app",
            "    main",
            "    vim",
            "  \u{2026}/wt/app-hotfix",
            "    worktree hotfix",
        ]
    );
    // A pane in a folder is not repeated in its group.
    let panes: Vec<Target> = lines
        .iter()
        .map(Line::target)
        .filter(|target| matches!(target, Target::Pane(_)))
        .collect();
    assert_eq!(panes, [pane(3), pane(2), pane(1), pane(5), pane(4)]);
    // A folded group hides its panes and still says who waits in it.
    let mut folded = Folded::default();
    folded.set_directory("agents-vm", "\u{2026}/wt/app-hotfix", true);
    let lines = visible_lines(&overview, &folded);
    match lines.last() {
        Some(Line::Directory {
            folded: true,
            tally,
            ..
        }) => assert_eq!(tally.lamp(), Some((WAITING, 1))),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_agent_that_waits_in_a_folder_lights_the_lamp() {
    let mut overview = with_folders();
    overview.folders[0].rows[0].state = Some(AgentState::Waiting);
    assert_eq!(waiting_count(&overview), 1);
}

#[gpui::test]
fn an_empty_folder_says_so_and_a_pane_in_a_folder_carries_its_host(cx: &mut TestAppContext) {
    let (_sidebar, cx, _events) = open(cx, with_folders());
    // The count of the empty folder stands where the number would.
    assert!(shown_at(cx, "sidebar-folder-count-2".into()).is_some());
    assert!(shown_at(cx, "sidebar-folder-count-0".into()).is_some());
    // The host of the pane in the folder, as a quiet tag at its end.
    assert!(shown_at(cx, "sidebar-tag-2-0".into()).is_some());
    // A pane under its host carries none.
    assert!(shown_at(cx, "sidebar-tag-1-0".into()).is_none());
}

#[gpui::test]
fn a_right_click_on_a_pane_offers_the_folders_and_choosing_one_puts_it_there(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, with_folders());

    right_click_line(cx, 5);
    // A new folder, and both folders: the pane is in none.
    assert!(shown_at(cx, "sidebar-choice-new-folder".into()).is_some());
    assert!(shown_at(cx, format!("sidebar-choice-into-{FOLDER_B}")).is_some());
    assert!(shown_at(cx, "sidebar-choice-out".into()).is_none());
    click_painted(cx, format!("sidebar-choice-into-{FOLDER_A}"));

    assert_eq!(
        events.borrow().last(),
        Some(&SidebarEvent::PaneFolderRequested {
            pane: PaneId(1),
            folder: Some(FOLDER_A.into()),
        })
    );
    // The choices are gone once one is made.
    assert!(!shown(&sidebar, cx)
        .iter()
        .any(|line| line.contains("choice")));

    // A pane in a folder can leave it, and is not offered its own folder.
    right_click_line(cx, 1);
    assert!(shown_at(cx, format!("sidebar-choice-into-{FOLDER_A}")).is_none());
    click_painted(cx, "sidebar-choice-out".into());
    assert_eq!(
        events.borrow().last(),
        Some(&SidebarEvent::PaneFolderRequested {
            pane: PaneId(2),
            folder: None,
        })
    );
}

#[gpui::test]
fn a_folder_is_moved_and_removed_only_on_the_second_step(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_folders());

    right_click_line(cx, 0);
    // The first folder cannot go further up.
    assert!(shown_at(cx, "sidebar-choice-up".into()).is_none());
    click_painted(cx, "sidebar-choice-down".into());
    assert_eq!(
        events.borrow().last(),
        Some(&SidebarEvent::FolderMoveRequested {
            folder: FOLDER_A.into(),
            up: false,
        })
    );

    right_click_line(cx, 0);
    click_painted(cx, "sidebar-choice-remove".into());
    // Nothing is removed yet: the answer stands under the folder.
    let asked = events.borrow().len();
    assert!(shown_at(cx, "sidebar-choice-confirm-remove".into()).is_some());
    // Escape takes it back.
    cx.simulate_keystrokes("escape");
    assert!(shown_at(cx, "sidebar-choice-confirm-remove".into()).is_none());
    assert_eq!(events.borrow().len(), asked);

    right_click_line(cx, 0);
    click_painted(cx, "sidebar-choice-remove".into());
    click_painted(cx, "sidebar-choice-confirm-remove".into());
    assert_eq!(
        events.borrow().last(),
        Some(&SidebarEvent::FolderRemoveRequested {
            folder: FOLDER_A.into(),
        })
    );
    // Nothing asked to close or end anything.
    assert!(!events
        .borrow()
        .iter()
        .any(|event| matches!(event, SidebarEvent::SessionEndRequested { .. })));
    let _ = sidebar;
}

#[gpui::test]
fn a_folder_is_named_in_a_field_in_the_list(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_folders());
    let naming = |sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext| {
        sidebar.read_with(cx, |sidebar, cx| {
            sidebar
                .naming_folder()
                .map(|folder| folder.map(str::to_owned))
                .zip(sidebar.folder_name_field(cx))
        })
    };

    // "+ Folder" in the first row opens an empty field after the folders.
    click_painted(cx, "sidebar-new-folder".into());
    assert_eq!(naming(&sidebar, cx), Some((None, String::new())));
    assert!(shown(&sidebar, cx).contains(&"new folder".to_owned()));
    cx.simulate_input("ops");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        events.borrow().last(),
        Some(&SidebarEvent::FolderCreateRequested {
            name: "ops".into(),
            pane: None,
        })
    );
    assert_eq!(naming(&sidebar, cx), None);

    // An empty name makes no folder, and Escape drops what was typed.
    let made = events.borrow().len();
    click_painted(cx, "sidebar-new-folder".into());
    cx.simulate_input("   ");
    cx.simulate_keystrokes("enter");
    click_painted(cx, "sidebar-new-folder".into());
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape");
    assert_eq!(events.borrow().len(), made);

    // A click on the name of a folder opens the field with its name.
    click_painted(cx, "sidebar-folder-name-0".into());
    assert_eq!(
        naming(&sidebar, cx),
        Some((Some(FOLDER_A.to_owned()), "mimir".to_owned()))
    );
    cx.simulate_input("proj");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        events.borrow().last(),
        Some(&SidebarEvent::FolderRenameRequested {
            folder: FOLDER_A.into(),
            name: "proj".into(),
        })
    );

    // "Into a new folder" under a pane names the folder the pane goes to.
    right_click_line(cx, 5);
    click_painted(cx, "sidebar-choice-new-folder".into());
    cx.simulate_input("build");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        events.borrow().last(),
        Some(&SidebarEvent::FolderCreateRequested {
            name: "build".into(),
            pane: Some(PaneId(1)),
        })
    );
}

#[gpui::test]
fn the_keyboard_reaches_the_choices_of_a_folder(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_folders());
    cx.focus(&sidebar);
    // The cursor starts at the top: the first folder.
    assert_eq!(cursor(&sidebar, cx), Some(Target::Folder(FOLDER_A.into())));

    // Shift+F10 shows what can be done; the first choice renames.
    cx.simulate_keystrokes("shift-f10");
    assert!(shown_at(cx, "sidebar-choice-rename".into()).is_some());
    cx.simulate_keystrokes("down enter");
    assert_eq!(
        sidebar.read_with(cx, |sidebar, _| sidebar
            .naming_folder()
            .map(|folder| folder.map(str::to_owned))),
        Some(Some(FOLDER_A.to_owned()))
    );
    cx.simulate_keystrokes("escape");

    // Delete asks; the answer under the folder removes it.
    cx.focus(&sidebar);
    cx.simulate_keystrokes("delete");
    assert!(shown_at(cx, "sidebar-choice-confirm-remove".into()).is_some());
    cx.simulate_keystrokes("down enter");
    assert_eq!(
        events.borrow().last(),
        Some(&SidebarEvent::FolderRemoveRequested {
            folder: FOLDER_A.into(),
        })
    );
}

/// The heading of a host wears a quiet tag for its hooks in one of three
/// states, as the owner tells them: on, on without events, off. A host the
/// owner says nothing about wears none.
#[gpui::test]
fn the_heading_of_a_host_says_whether_its_hooks_are_on_on_without_events_or_off(
    cx: &mut TestAppContext,
) {
    use mimir_ui::hooks_page::HooksTag;
    use std::collections::BTreeMap;

    let (sidebar, cx, _events) = open(cx, overview());
    cx.run_until_parked();
    // Nothing told: no tag at either host.
    assert!(named(cx, "sidebar-host-hooks-0".into()).is_none());
    assert!(named(cx, "sidebar-host-hooks-6".into()).is_none());

    for (pi5, build) in [
        (HooksTag::On, HooksTag::OnWithoutEvents),
        (HooksTag::OnWithoutEvents, HooksTag::Off),
        (HooksTag::Off, HooksTag::On),
    ] {
        let told = BTreeMap::from([("pi5".to_owned(), pi5), ("build".to_owned(), build)]);
        sidebar.update(cx, |sidebar, cx| sidebar.set_host_hooks(told, cx));
        cx.run_until_parked();
        sidebar.read_with(cx, |sidebar, _| {
            assert_eq!(sidebar.host_hooks("pi5"), Some(pi5));
            assert_eq!(sidebar.host_hooks("build"), Some(build));
            assert_eq!(sidebar.host_hooks("elsewhere"), None);
        });
        // Each on the line of its host: pi5 is line 0, build line 6.
        let tag = named(cx, "sidebar-host-hooks-0".into()).expect("the tag of pi5");
        assert!(inside(tag, line_row(cx, 0)));
        let tag = named(cx, "sidebar-host-hooks-6".into()).expect("the tag of build");
        assert!(inside(tag, line_row(cx, 6)));
    }
    // Told nothing more: nothing is left standing.
    sidebar.update(cx, |sidebar, cx| {
        sidebar.set_host_hooks(BTreeMap::new(), cx)
    });
    cx.run_until_parked();
    assert!(named(cx, "sidebar-host-hooks-0".into()).is_none());
}

/// One SSH host "Agent VM" with one pane; line 0 is the host.
fn agent_vm() -> Overview {
    Overview {
        hosts: vec![HostGroup {
            host: "Agent VM".into(),
            directories: vec![DirectoryGroup {
                path: String::new(),
                rows: vec![shell(1, "zsh")],
            }],
            without_pane: Vec::new(),
        }],
        profiles: Vec::new(),
        folders: Vec::new(),
    }
}

#[gpui::test]
fn a_host_keeps_six_characters_of_its_name_beside_the_tag_of_its_hooks(cx: &mut TestAppContext) {
    use mimir_ui::hooks_page::HooksTag;
    use std::collections::BTreeMap;

    let (sidebar, cx, _events) = open(cx, agent_vm());
    for state in [HooksTag::OnWithoutEvents, HooksTag::On, HooksTag::Off] {
        for width in [SIDEBAR_WIDTH, 240.] {
            set_width(&sidebar, cx, width);
            let told = BTreeMap::from([("Agent VM".to_owned(), state)]);
            sidebar.update(cx, |sidebar, cx| sidebar.set_host_hooks(told, cx));
            cx.run_until_parked();
            let at = format!("{state:?} at {width} px");
            let row = line_row(cx, 0);
            let tag = named(cx, "sidebar-host-hooks-0".into()).expect("the tag of the host");
            // Six characters of the terminal's type in the test's text
            // system, after the indentation of the line.
            let six = 6. * 0.6 * 14.;
            assert!(
                f32::from(tag.left() - row.left()) >= six + PAD - 1.,
                "{at}: the name has {:?} before the tag {tag:?} in {row:?}",
                tag.left() - row.left()
            );
            // The tag stays whole, inside the line.
            assert!(inside(tag, row), "{at}: {tag:?} {row:?}");
        }
    }
}

#[test]
fn the_short_words_of_the_hooks_of_a_host_say_the_same_state_in_both_languages() {
    use mimir_ui::hooks_page::HooksTag;
    use mimir_ui::sidebar::host_hooks_text_in;

    for locale in ["en", "de"] {
        let states = [HooksTag::On, HooksTag::OnWithoutEvents, HooksTag::Off];
        let short: Vec<String> = states
            .iter()
            .map(|state| host_hooks_text_in(*state, true, locale))
            .collect();
        // Three states, three different words, each about the hooks: told
        // apart without the colour.
        for (place, words) in short.iter().enumerate() {
            assert!(words.contains("Hooks"), "{locale}: {words}");
            assert!(
                !short[place + 1..].contains(words),
                "{locale}: {short:?} are not all different"
            );
        }
        // The short form is no longer than the long one, and the long one
        // is that of the page "Hooks".
        for state in states {
            let long = host_hooks_text_in(state, false, locale);
            let short = host_hooks_text_in(state, true, locale);
            assert!(
                short.chars().count() <= long.chars().count(),
                "{short} {long}"
            );
        }
        assert_eq!(
            host_hooks_text_in(HooksTag::OnWithoutEvents, false, locale),
            mimir_ui::text("hooks.host_tag_no_events", locale)
        );
    }
}

// Dragging rows of the list: panes into and out of folders, folders among
// each other. The lines of `with_folders`:
//
//   0  ▭ mimir (A)
//   1      fix-paste    pane 2, in A
//   2  ▭ notes (B)      empty
//   3  pi5
//   4    ~/mimir
//   5      main         pane 1
//   6    ~/notes
//   7      zsh          pane 3
//   8  build
//   9    /srv/app
//  10      release      pane 4

/// Moves the pointer with the left button held through these places
/// without a frame being painted between them, as a pointer does that
/// reports more often than the window is drawn; then lets a frame come.
fn drag_through(cx: &mut VisualTestContext, positions: &[Point<Pixels>]) {
    cx.update(|window, cx| {
        for position in positions {
            let _ = window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: *position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }),
                cx,
            );
        }
    });
    cx.run_until_parked();
}

/// The way from one place to another in eight steps, as a hand moves.
fn steps(from: Point<Pixels>, to: Point<Pixels>) -> Vec<Point<Pixels>> {
    (1..=8)
        .map(|step| {
            let part = step as f32 / 8.;
            point(
                from.x + (to.x - from.x) * part,
                from.y + (to.y - from.y) * part,
            )
        })
        .collect()
}

fn press_at(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
}

fn release_at(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
}

/// Where a press on the heading of a folder misses its name: at the right
/// end of the heading.
fn beside_the_name(heading: Bounds<Pixels>) -> Point<Pixels> {
    point(heading.right() - px(12.), heading.center().y)
}

fn drop_target(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext) -> Option<DropTarget> {
    sidebar.read_with(cx, |sidebar, _| sidebar.drop_target())
}

/// Whether two rectangles are the same but for rounding to device pixels.
fn about_the_same(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let near = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() < 1.;
    near(a.left(), b.left())
        && near(a.top(), b.top())
        && near(a.right(), b.right())
        && near(a.bottom(), b.bottom())
}

/// Whether a mark lies over a row: inside it, and as high as the row but
/// for its outline.
fn lies_over(mark: Bounds<Pixels>, row: Bounds<Pixels>) -> bool {
    inside(mark, row) && f32::from(mark.size.height) >= f32::from(row.size.height) - 3.
}

fn folder_events(events: &Events) -> Vec<SidebarEvent> {
    events
        .borrow()
        .iter()
        .filter(|event| {
            matches!(
                event,
                SidebarEvent::PaneFolderRequested { .. }
                    | SidebarEvent::FolderPlaceRequested { .. }
                    | SidebarEvent::FolderMoveRequested { .. }
            )
        })
        .cloned()
        .collect()
}

#[gpui::test]
fn the_sidebar_says_where_it_painted_each_line_and_which_folder_it_belongs_to(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, _events) = open(cx, with_folders());
    cx.run_until_parked();
    let rows = sidebar.read_with(cx, |sidebar, _| sidebar.painted_rows());
    assert_eq!(rows.len(), 11);
    for (index, row) in rows.iter().enumerate() {
        assert!(
            about_the_same(row.bounds, line_row(cx, index)),
            "line {index}: {:?}",
            row.bounds
        );
    }
    assert_eq!(rows[0].folder.as_deref(), Some(FOLDER_A));
    assert_eq!(rows[1].folder.as_deref(), Some(FOLDER_A));
    assert_eq!(rows[2].folder.as_deref(), Some(FOLDER_B));
    assert_eq!(rows[3].folder, None);
    assert_eq!(rows[5].folder, None);
}

#[gpui::test]
fn a_pane_dragged_onto_a_folder_goes_into_it_and_the_folder_is_marked_meanwhile(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, with_folders());
    cx.run_until_parked();
    let pane = line_row(cx, 5).center();
    let mimir = line_row(cx, 0);
    let notes = line_row(cx, 2);

    press_at(cx, pane);
    // Over the first folder and on to the second, all before a frame: what
    // counts is where the pointer is, not what the last frame marked.
    let mut way = steps(pane, mimir.center());
    way.extend(steps(mimir.center(), notes.center()));
    drag_through(cx, &way);

    assert_eq!(
        drop_target(&sidebar, cx),
        Some(DropTarget::Into(FOLDER_B.into()))
    );
    let mark = shown_at(cx, "sidebar-drop-into".into()).expect("the folder is marked");
    assert!(lies_over(mark, notes), "{mark:?} {notes:?}");
    assert!(shown_at(cx, "sidebar-drag-ghost".into()).is_some());
    // Nothing is asked before the button is let go.
    assert!(folder_events(&events).is_empty());

    release_at(cx, notes.center());
    assert_eq!(
        folder_events(&events),
        [SidebarEvent::PaneFolderRequested {
            pane: PaneId(1),
            folder: Some(FOLDER_B.into()),
        }]
    );
    // The marks and the ghost are gone with the drag.
    assert_eq!(drop_target(&sidebar, cx), None);
    assert!(shown_at(cx, "sidebar-drop-into".into()).is_none());
    assert!(shown_at(cx, "sidebar-drag-ghost".into()).is_none());

    // Onto any row in a folder is into that folder: pane 3 onto the row of
    // pane 2 goes into "mimir".
    let zsh = line_row(cx, 7).center();
    let fix_paste = line_row(cx, 1).center();
    press_at(cx, zsh);
    drag_through(cx, &steps(zsh, fix_paste));
    release_at(cx, fix_paste);
    assert_eq!(
        folder_events(&events).last(),
        Some(&SidebarEvent::PaneFolderRequested {
            pane: PaneId(3),
            folder: Some(FOLDER_A.into()),
        })
    );
}

#[gpui::test]
fn a_pane_dragged_out_of_its_folder_goes_back_under_its_host(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_folders());
    cx.run_until_parked();
    let pane = line_row(cx, 1).center();
    let host = line_row(cx, 3);

    press_at(cx, pane);
    drag_through(cx, &steps(pane, host.center()));
    assert_eq!(drop_target(&sidebar, cx), Some(DropTarget::Out));
    // The host it goes back to is marked.
    let mark = shown_at(cx, "sidebar-drop-out".into()).expect("the host is marked");
    assert!(lies_over(mark, host), "{mark:?} {host:?}");
    release_at(cx, host.center());
    assert_eq!(
        folder_events(&events),
        [SidebarEvent::PaneFolderRequested {
            pane: PaneId(2),
            folder: None,
        }]
    );

    // Into the room under the last line is out as well.
    let below = point(
        line_row(cx, 10).center().x,
        line_row(cx, 10).bottom() + px(30.),
    );
    press_at(cx, pane);
    drag_through(cx, &steps(pane, below));
    assert_eq!(drop_target(&sidebar, cx), Some(DropTarget::Out));
    release_at(cx, below);
    assert_eq!(folder_events(&events).len(), 2);

    // Onto its own folder changes nothing, and asks nothing.
    let own = line_row(cx, 0).center();
    press_at(cx, pane);
    drag_through(cx, &steps(pane, point(own.x, own.y + px(2.))));
    assert_eq!(drop_target(&sidebar, cx), None);
    release_at(cx, own);
    assert_eq!(folder_events(&events).len(), 2);
}

#[gpui::test]
fn a_folder_dragged_below_another_takes_its_place(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_folders());
    cx.run_until_parked();
    let from = beside_the_name(line_row(cx, 0));
    let notes = line_row(cx, 2);
    let to = point(from.x, notes.bottom() - px(2.));

    press_at(cx, from);
    drag_through(cx, &steps(from, to));
    assert_eq!(drop_target(&sidebar, cx), Some(DropTarget::Place(1)));
    assert!(shown_at(cx, "sidebar-drop-line".into()).is_some());
    release_at(cx, to);
    assert_eq!(
        folder_events(&events),
        [SidebarEvent::FolderPlaceRequested {
            folder: FOLDER_A.into(),
            place: 1,
        }]
    );
    // Holding the heading folded nothing.
    assert!(shown(&sidebar, cx).contains(&"  fix-paste".to_owned()));

    // Back above "mimir": "notes" goes first.
    let from = beside_the_name(notes);
    let to = point(from.x, line_row(cx, 0).top() + px(2.));
    press_at(cx, from);
    drag_through(cx, &steps(from, to));
    assert_eq!(drop_target(&sidebar, cx), Some(DropTarget::Place(0)));
    release_at(cx, to);
    assert_eq!(
        folder_events(&events).last(),
        Some(&SidebarEvent::FolderPlaceRequested {
            folder: FOLDER_B.into(),
            place: 0,
        })
    );
}

#[gpui::test]
fn a_pane_dragged_onto_a_directory_or_its_rows_leaves_its_folder(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_folders());
    cx.run_until_parked();
    let pane = line_row(cx, 1).center();
    let pi5 = line_row(cx, 3);

    // The heading of a directory of its own host, a row in another
    // directory, the heading of a directory on another host: all of it is
    // outside the folders, and the pane goes back under its own host.
    for (index, line) in [4, 7, 9].into_iter().enumerate() {
        let to = line_row(cx, line).center();
        press_at(cx, pane);
        drag_through(cx, &steps(pane, to));
        assert_eq!(drop_target(&sidebar, cx), Some(DropTarget::Out), "{line}");
        let mark = shown_at(cx, "sidebar-drop-out".into()).expect("the host is marked");
        assert!(lies_over(mark, pi5), "{line}: {mark:?} {pi5:?}");
        release_at(cx, to);
        assert_eq!(folder_events(&events).len(), index + 1, "{line}");
        assert_eq!(
            folder_events(&events).last(),
            Some(&SidebarEvent::PaneFolderRequested {
                pane: PaneId(2),
                folder: None,
            })
        );
    }

    // A pane in a directory dragged onto another directory changes
    // nothing: it is outside the folders already.
    let main = line_row(cx, 5).center();
    let notes = line_row(cx, 6).center();
    press_at(cx, main);
    drag_through(cx, &steps(main, notes));
    assert_eq!(drop_target(&sidebar, cx), None);
    release_at(cx, notes);
    assert_eq!(folder_events(&events).len(), 3);
}

#[gpui::test]
fn a_drag_that_ends_nowhere_changes_nothing(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_folders());
    cx.focus(&sidebar);
    cx.run_until_parked();
    let pane = line_row(cx, 5).center();
    let notes = line_row(cx, 2).center();

    // Let go beside the sidebar.
    let outside = point(px(SIDEBAR_WIDTH + 200.), notes.y);
    press_at(cx, pane);
    drag_through(cx, &[steps(pane, notes), steps(notes, outside)].concat());
    assert_eq!(drop_target(&sidebar, cx), None);
    release_at(cx, outside);

    // Escape while the row is held.
    press_at(cx, pane);
    drag_through(cx, &steps(pane, notes));
    assert!(drop_target(&sidebar, cx).is_some());
    cx.simulate_keystrokes("escape");
    assert_eq!(drop_target(&sidebar, cx), None);
    assert!(shown_at(cx, "sidebar-drop-into".into()).is_none());
    release_at(cx, notes);

    // The button let go where the window did not see it: the next move
    // comes without it.
    press_at(cx, pane);
    drag_through(cx, &steps(pane, notes));
    cx.simulate_mouse_move(notes, None, Modifiers::none());
    assert_eq!(drop_target(&sidebar, cx), None);

    assert!(folder_events(&events).is_empty());
}

#[gpui::test]
fn a_click_on_a_row_does_what_it_did_and_a_wobble_is_a_click(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_folders());
    cx.run_until_parked();

    // A click on a pane chooses it.
    let pane = line_row(cx, 5).center();
    press_at(cx, pane);
    drag_through(cx, &[point(pane.x + px(2.), pane.y + px(1.))]);
    release_at(cx, point(pane.x + px(2.), pane.y + px(1.)));
    assert_eq!(
        events.borrow().last(),
        Some(&SidebarEvent::PaneChosen(PaneId(1)))
    );

    // A click on the heading of a folder, beside its name, folds it and
    // unfolds it.
    let heading = beside_the_name(line_row(cx, 0));
    cx.simulate_click(heading, Modifiers::none());
    assert!(!shown(&sidebar, cx).contains(&"  fix-paste".to_owned()));
    cx.simulate_click(heading, Modifiers::none());
    assert!(shown(&sidebar, cx).contains(&"  fix-paste".to_owned()));

    // A click on its name opens the field for it.
    click_painted(cx, "sidebar-folder-name-0".into());
    assert_eq!(
        sidebar.read_with(cx, |sidebar, _| sidebar
            .naming_folder()
            .map(|folder| folder.map(str::to_owned))),
        Some(Some(FOLDER_A.to_owned()))
    );
    assert!(folder_events(&events).is_empty());
}

#[gpui::test]
fn a_drag_that_starts_on_the_name_of_a_folder_moves_the_folder(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_folders());
    cx.run_until_parked();
    let name = shown_at(cx, "sidebar-folder-name-0".into())
        .expect("the name is shown")
        .center();
    let to = point(name.x, line_row(cx, 2).bottom() - px(2.));
    press_at(cx, name);
    drag_through(cx, &steps(name, to));
    release_at(cx, to);
    assert_eq!(
        folder_events(&events),
        [SidebarEvent::FolderPlaceRequested {
            folder: FOLDER_A.into(),
            place: 1,
        }]
    );
    // No field was opened on the way.
    assert!(sidebar.read_with(cx, |sidebar, _| sidebar.naming_folder().is_none()));
}

#[gpui::test]
fn alt_up_and_down_move_the_folder_the_cursor_is_on(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, with_folders());
    cx.focus(&sidebar);
    assert_eq!(cursor(&sidebar, cx), Some(Target::Folder(FOLDER_A.into())));

    // The first folder cannot go further up.
    cx.simulate_keystrokes("alt-up");
    assert!(folder_events(&events).is_empty());
    cx.simulate_keystrokes("alt-down");
    assert_eq!(
        folder_events(&events),
        [SidebarEvent::FolderMoveRequested {
            folder: FOLDER_A.into(),
            up: false,
        }]
    );

    // On "notes": up, and not down past the last.
    cx.simulate_keystrokes("down down");
    assert_eq!(cursor(&sidebar, cx), Some(Target::Folder(FOLDER_B.into())));
    cx.simulate_keystrokes("alt-down");
    cx.simulate_keystrokes("alt-up");
    assert_eq!(
        folder_events(&events).last(),
        Some(&SidebarEvent::FolderMoveRequested {
            folder: FOLDER_B.into(),
            up: true,
        })
    );
    assert_eq!(folder_events(&events).len(), 2);
}

// Dragging in the cases the first tests left out: a list longer than its
// room (the list scrolls while a row is held at its edge), every step of
// the text size, SSH hosts with their sessions and profiles, rows with
// tags, and a drag let go outside the window.

/// How often the list scrolls while a row is held at its edge, as the
/// sidebar does it; the tests let the clock run in such steps.
const TICK: Duration = Duration::from_millis(50);

/// Lets the clock run `ticks` steps, painting after each.
fn let_time_pass(cx: &mut VisualTestContext, ticks: usize) {
    for _ in 0..ticks {
        cx.executor().advance_clock(TICK);
        cx.run_until_parked();
    }
}

/// The long list with an empty folder above the host. Line 0 is the
/// folder, line 1 the host, line 2 the directory, line `n + 2` pane `n`.
fn long_with_folder() -> Overview {
    let mut overview = long_overview(80);
    overview.folders = vec![FolderGroup {
        id: FOLDER_B.into(),
        name: "notes".into(),
        rows: Vec::new(),
    }];
    overview
}

/// Where the list of the sidebar begins: under the lamp row and its
/// hairline.
fn list_top(cx: &mut VisualTestContext) -> Pixels {
    lamp_row(cx).bottom() + px(GAP)
}

/// Where the list ends: on the foot.
fn list_bottom(cx: &mut VisualTestContext) -> Pixels {
    foot(cx).top()
}

/// Scrolls the list to its end with the wheel.
fn scroll_to_the_end(cx: &mut VisualTestContext) {
    let at = line_row(cx, 3).center();
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., -500.)),
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_row_held_at_the_top_edge_of_a_long_list_scrolls_it_up_to_the_folder(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, long_with_folder());
    cx.run_until_parked();
    scroll_to_the_end(cx);
    let top = list_top(cx);
    assert!(
        line_row(cx, 0).bottom() <= top,
        "the folder is out of view: {:?}",
        line_row(cx, 0)
    );

    // Pane 80, the last line, is held and taken to the top of the list.
    let held = line_row(cx, 82).center();
    assert!(held.y < list_bottom(cx), "the last pane is in view");
    press_at(cx, held);
    let edge = point(held.x, top + px(3.));
    drag_through(cx, &steps(held, edge));

    // The pointer stays where it is; time alone scrolls the list, up to
    // its start, and no further.
    let_time_pass(cx, 400);
    assert!(
        near(line_row(cx, 0).top(), top),
        "the list is at its start: {:?} under {top:?}",
        line_row(cx, 0)
    );
    // What is under the pointer now counts, though it did not move.
    assert_eq!(
        drop_target(&sidebar, cx),
        Some(DropTarget::Into(FOLDER_B.into()))
    );
    release_at(cx, edge);
    assert_eq!(
        folder_events(&events),
        [SidebarEvent::PaneFolderRequested {
            pane: PaneId(80),
            folder: Some(FOLDER_B.into()),
        }]
    );

    // With the row let go, time scrolls nothing.
    scroll_to_the_end(cx);
    let still = line_row(cx, 40);
    let_time_pass(cx, 10);
    assert_eq!(line_row(cx, 40), still);
}

#[gpui::test]
fn a_row_held_at_the_bottom_edge_scrolls_down_until_the_pointer_leaves_the_edge(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, long_with_folder());
    // Escape reaches the sidebar where it has the keyboard; in the window
    // the window hands it on (`workspace.rs`).
    cx.focus(&sidebar);
    cx.run_until_parked();
    let held = line_row(cx, 3).center();
    press_at(cx, held);
    let edge = point(held.x, list_bottom(cx) - px(3.));
    drag_through(cx, &steps(held, edge));

    let before = line_row(cx, 40);
    let_time_pass(cx, 5);
    let after = line_row(cx, 40);
    assert!(
        after.top() < before.top(),
        "the list scrolled down: {before:?} to {after:?}"
    );

    // Back in the middle of the list: the list stands still.
    let middle = point(held.x, (list_top(cx) + list_bottom(cx)) / 2.);
    drag_through(cx, &steps(edge, middle));
    let standing = line_row(cx, 40);
    let_time_pass(cx, 10);
    assert_eq!(line_row(cx, 40), standing);

    // At the edge again until the end: the last line comes into view and
    // the list goes no further.
    drag_through(cx, &steps(middle, edge));
    let_time_pass(cx, 400);
    let last = line_row(cx, 82);
    assert!(
        near(last.bottom(), list_bottom(cx)) || last.bottom() < list_bottom(cx),
        "the last line is in view: {last:?}"
    );
    let end = line_row(cx, 40);
    let_time_pass(cx, 5);
    assert_eq!(line_row(cx, 40), end);

    // Escape gives the drag up, and with it the scrolling.
    cx.simulate_keystrokes("escape");
    assert!(!sidebar.read_with(cx, |sidebar, _| sidebar.is_dragging()));
    release_at(cx, edge);
    assert!(folder_events(&events).is_empty());
}

#[gpui::test]
fn a_drag_let_go_outside_the_window_changes_nothing_and_stops_the_scrolling(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, long_with_folder());
    cx.run_until_parked();
    let held = line_row(cx, 3).center();
    let folder = line_row(cx, 0).center();

    // Over the folder, then above and left of the window, let go there.
    let away = point(px(-40.), px(-40.));
    press_at(cx, held);
    drag_through(cx, &[steps(held, folder), steps(folder, away)].concat());
    assert_eq!(drop_target(&sidebar, cx), None);
    release_at(cx, away);
    assert!(!sidebar.read_with(cx, |sidebar, _| sidebar.is_dragging()));
    assert!(shown_at(cx, "sidebar-drag-ghost".into()).is_none());

    // At the bottom edge, scrolling, then out under the window and let go
    // there.
    let edge = point(held.x, list_bottom(cx) - px(3.));
    let under = point(held.x, room(cx).bottom() + px(60.));
    press_at(cx, held);
    drag_through(cx, &steps(held, edge));
    let_time_pass(cx, 3);
    drag_through(cx, &steps(edge, under));
    release_at(cx, under);
    assert!(!sidebar.read_with(cx, |sidebar, _| sidebar.is_dragging()));
    let standing = line_row(cx, 40);
    let_time_pass(cx, 10);
    assert_eq!(line_row(cx, 40), standing, "nothing scrolls after the drag");

    // Let go outside the window where the window did not see it: the next
    // move comes without the button, and the scrolling ends with the drag.
    let from = line_row(cx, 40).center();
    press_at(cx, from);
    let edge = point(from.x, list_bottom(cx) - px(3.));
    drag_through(cx, &steps(from, edge));
    cx.simulate_mouse_move(point(px(-5.), px(-5.)), None, Modifiers::none());
    assert!(!sidebar.read_with(cx, |sidebar, _| sidebar.is_dragging()));
    let standing = line_row(cx, 40);
    let_time_pass(cx, 10);
    assert_eq!(line_row(cx, 40), standing);

    assert!(folder_events(&events).is_empty());
}

#[gpui::test]
fn rows_are_dragged_the_same_way_at_every_text_size(cx: &mut TestAppContext) {
    use mimir_ui::theme::{apply_text_size, TextSize};

    let (sidebar, cx, events) = open(cx, with_folders());
    for step in TextSize::STEPS {
        cx.update(|window, _| apply_text_size(step, window));
        cx.run_until_parked();
        events.borrow_mut().clear();
        let size = step.pixels();

        // Pane 1 onto the empty folder "notes".
        let pane = line_row(cx, 5).center();
        let notes = line_row(cx, 2);
        press_at(cx, pane);
        drag_through(cx, &steps(pane, notes.center()));
        let mark = shown_at(cx, "sidebar-drop-into".into()).expect("the folder is marked");
        assert!(lies_over(mark, notes), "size {size}: {mark:?} {notes:?}");
        release_at(cx, notes.center());

        // Pane 2 out of "mimir" onto its host.
        let in_folder = line_row(cx, 1).center();
        let host = line_row(cx, 3);
        press_at(cx, in_folder);
        drag_through(cx, &steps(in_folder, host.center()));
        let mark = shown_at(cx, "sidebar-drop-out".into()).expect("the host is marked");
        assert!(lies_over(mark, host), "size {size}: {mark:?} {host:?}");
        release_at(cx, host.center());

        // "mimir" by its name below "notes": the folder moves, and no
        // field opens.
        let name = shown_at(cx, "sidebar-folder-name-0".into())
            .expect("the name is shown")
            .center();
        let below = point(name.x, line_row(cx, 2).bottom() - px(2.));
        press_at(cx, name);
        drag_through(cx, &steps(name, below));
        assert_eq!(
            drop_target(&sidebar, cx),
            Some(DropTarget::Place(1)),
            "size {size}"
        );
        release_at(cx, below);
        assert!(
            sidebar.read_with(cx, |sidebar, _| sidebar.naming_folder().is_none()),
            "size {size}: no field after a drag from the name"
        );

        assert_eq!(
            folder_events(&events),
            [
                SidebarEvent::PaneFolderRequested {
                    pane: PaneId(1),
                    folder: Some(FOLDER_B.into()),
                },
                SidebarEvent::PaneFolderRequested {
                    pane: PaneId(2),
                    folder: None,
                },
                SidebarEvent::FolderPlaceRequested {
                    folder: FOLDER_A.into(),
                    place: 1,
                },
            ],
            "size {size}"
        );

        // A click on the name still opens the field.
        click_painted(cx, "sidebar-folder-name-0".into());
        assert!(
            sidebar.read_with(cx, |sidebar, _| sidebar.naming_folder().is_some()),
            "size {size}: a click opens the field"
        );
        cx.simulate_keystrokes("escape");
        assert!(sidebar.read_with(cx, |sidebar, _| sidebar.naming_folder().is_none()));
    }
}

const PROFILE_VM: &str = "11111111-2222-3333-4444-555555555555";

/// Panes on an SSH host with tags, one of them in a folder, the sessions
/// without a pane of the host and a profile nothing of which is open:
///
///   0  ▭ vm (A)
///   1      claude       pane 2, in A, tags and its host
///   2  ▭ notes (B)      empty
///   3  agent-vm
///   4    ~/repo
///   5      manager      pane 1, tags
///   6    ◌ without a pane
///   7    ◌ without a pane
///   8  ╌ build-box      profile
fn ssh_with_folders() -> Overview {
    let tags = |words: &[&str]| -> Vec<mimir_ui::tags::Tag> {
        words
            .iter()
            .map(|text| mimir_ui::tags::Tag {
                text: (*text).into(),
                look: mimir_ui::tags::TagLook::Quiet,
            })
            .collect()
    };
    let manager = AgentRow {
        tags: tags(&["CC · working", "3", "tx"]),
        ..agent(1, "manager", AgentState::Working)
    };
    let in_folder = AgentRow {
        host: Some("agent-vm".into()),
        tags: tags(&["CC · done", "tx"]),
        ..agent(2, "claude", AgentState::Done)
    };
    let session = |name: &str| SessionRow {
        profile: PROFILE_VM.into(),
        session: name.into(),
    };
    Overview {
        hosts: vec![HostGroup {
            host: "agent-vm".into(),
            directories: vec![DirectoryGroup {
                path: "~/repo".into(),
                rows: vec![manager],
            }],
            without_pane: vec![
                session("mimir-11111111-aaaaaaaaaaaa"),
                session("mimir-11111111-bbbbbbbbbbbb"),
            ],
        }],
        profiles: vec![ProfileRow {
            id: "99999999-2222-3333-4444-555555555555".into(),
            label: "build-box".into(),
            server: false,
        }],
        folders: vec![
            FolderGroup {
                id: FOLDER_A.into(),
                name: "vm".into(),
                rows: vec![in_folder],
            },
            FolderGroup {
                id: FOLDER_B.into(),
                name: "notes".into(),
                rows: Vec::new(),
            },
        ],
    }
}

#[gpui::test]
fn ssh_rows_with_tags_are_dragged_by_their_tags_and_onto_sessions_and_profiles(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, events) = open(cx, ssh_with_folders());
    // Wide enough for the tags beside the names.
    set_width(&sidebar, cx, 420.);
    cx.run_until_parked();
    assert_eq!(
        shown(&sidebar, cx).len(),
        9,
        "the lines: {:?}",
        shown(&sidebar, cx)
    );

    // Pane 1, held by one of its tags, into "vm".
    // Tags are named for tests by pane and place.
    let tag = shown_at(cx, "sidebar-tag-1-0".into())
        .expect("the tag of the manager is shown")
        .center();
    let vm = line_row(cx, 0);
    press_at(cx, tag);
    drag_through(cx, &steps(tag, vm.center()));
    assert_eq!(
        drop_target(&sidebar, cx),
        Some(DropTarget::Into(FOLDER_A.into()))
    );
    release_at(cx, vm.center());

    // Pane 2, held by its first tag, onto a session of its host: out.
    let host_tag = shown_at(cx, "sidebar-tag-2-0".into())
        .expect("a tag of the pane in the folder is shown")
        .center();
    let session = line_row(cx, 6).center();
    press_at(cx, host_tag);
    drag_through(cx, &steps(host_tag, session));
    assert_eq!(drop_target(&sidebar, cx), Some(DropTarget::Out));
    release_at(cx, session);

    // Onto the profile: out as well.
    let profile = profile_row(cx, 0).center();
    let in_folder = line_row(cx, 1).center();
    press_at(cx, in_folder);
    drag_through(cx, &steps(in_folder, profile));
    assert_eq!(drop_target(&sidebar, cx), Some(DropTarget::Out));
    release_at(cx, profile);

    // A pane under its host onto a session of the host changes nothing.
    let manager = line_row(cx, 5).center();
    press_at(cx, manager);
    drag_through(cx, &steps(manager, session));
    assert_eq!(drop_target(&sidebar, cx), None);
    release_at(cx, session);

    assert_eq!(
        folder_events(&events),
        [
            SidebarEvent::PaneFolderRequested {
                pane: PaneId(1),
                folder: Some(FOLDER_A.into()),
            },
            SidebarEvent::PaneFolderRequested {
                pane: PaneId(2),
                folder: None,
            },
            SidebarEvent::PaneFolderRequested {
                pane: PaneId(2),
                folder: None,
            },
        ]
    );

    // A session without a pane and a profile are no rows to drag.
    for from in [session, profile] {
        press_at(cx, from);
        drag_through(cx, &steps(from, vm.center()));
        assert_eq!(drop_target(&sidebar, cx), None);
        assert!(shown_at(cx, "sidebar-drag-ghost".into()).is_none());
        release_at(cx, vm.center());
    }
    assert_eq!(folder_events(&events).len(), 3);
}

// What runs in a session without a pane, and since when.

#[test]
fn the_age_of_a_session_is_told_coarsely() {
    let age = |seconds: u64| session_age_text(Duration::from_secs(seconds));

    // Under an hour in minutes, never none.
    assert_eq!(age(0), "1 min");
    assert_eq!(age(59), "1 min");
    assert_eq!(age(150), "2 min");
    assert_eq!(age(3_599), "59 min");
    // Under a day in hours.
    assert_eq!(age(3_600), "1 h");
    assert_eq!(age(3 * 3_600 + 1_799), "3 h");
    assert_eq!(age(86_399), "23 h");
    // Then in days, however many.
    assert_eq!(age(86_400), "1 d");
    assert_eq!(age(2 * 86_400 + 80_000), "2 d");
    assert_eq!(age(400 * 86_400), "400 d");
}

#[test]
fn the_line_of_a_session_says_what_the_host_could_tell_of_it() {
    let three_hours = Some(Duration::from_secs(3 * 3_600));

    // What runs first: in a narrow sidebar the end of the line is cut, and
    // the mark before the line already says that no pane shows it.
    assert_eq!(
        session_line_text(Some("claude"), three_hours),
        "claude \u{b7} for 3 h \u{b7} no pane"
    );
    assert_eq!(
        session_line_text(Some("claude"), None),
        "claude \u{b7} no pane"
    );
    assert_eq!(
        session_line_text(None, three_hours),
        "for 3 h \u{b7} no pane"
    );
    // Nothing known: the words as before.
    assert_eq!(session_line_text(None, None), "no pane");
}

#[test]
fn the_texts_about_what_runs_without_a_pane_exist_in_german_and_english() {
    let text = mimir_ui::text;

    assert_eq!(
        text("sidebar.without_pane_program_since", "de"),
        "%{program} \u{b7} seit %{age} \u{b7} ohne Pane"
    );
    assert_eq!(
        text("sidebar.without_pane_program_since", "en"),
        "%{program} \u{b7} for %{age} \u{b7} no pane"
    );
    assert_eq!(
        text("sidebar.without_pane_program", "de"),
        "%{program} \u{b7} ohne Pane"
    );
    assert_eq!(
        text("sidebar.without_pane_program", "en"),
        "%{program} \u{b7} no pane"
    );
    assert_eq!(
        text("sidebar.without_pane_since", "de"),
        "seit %{age} \u{b7} ohne Pane"
    );
    assert_eq!(
        text("sidebar.without_pane_since", "en"),
        "for %{age} \u{b7} no pane"
    );
}

#[gpui::test]
fn a_session_without_a_pane_shows_its_program_and_its_age(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, with_sessions());
    let about = SessionAbout {
        profile: PROFILE.into(),
        session: FIRST.into(),
        program: Some("claude".into()),
        age: Some(Duration::from_secs(3 * 3_600)),
        directory: None,
        elsewhere: false,
    };
    sidebar.update(cx, |sidebar, cx| {
        sidebar.set_session_about(vec![about.clone()], cx)
    });

    let text_of = |cx: &mut VisualTestContext, row: SessionRow| {
        sidebar.read_with(cx, |sidebar, _| sidebar.session_text(&row))
    };
    assert_eq!(
        text_of(cx, session(FIRST)),
        "claude \u{b7} for 3 h \u{b7} no pane"
    );
    // A session the host said nothing more of has the words as before.
    assert_eq!(text_of(cx, session(SECOND)), "no pane");
    // The same name under another profile is another session.
    let elsewhere = SessionRow {
        profile: "89abcdef".into(),
        session: FIRST.into(),
    };
    assert_eq!(text_of(cx, elsewhere), "no pane");
    // What the sidebar is told of a session does not change what the line
    // stands for: the line is still the session.
    let lines = sidebar.read_with(cx, |sidebar, _| sidebar.lines());
    assert_eq!(lines[9].target(), Target::Session(session(FIRST)));
    assert_eq!(
        sidebar.read_with(cx, |sidebar, _| sidebar.session_about().to_vec()),
        [about]
    );
    // The line is painted with what it says.
    assert!(named(cx, "sidebar-line-9-session-text".to_owned()).is_some());
}

#[test]
fn the_line_of_a_session_says_quietly_where_it_works_and_that_it_is_connected_elsewhere() {
    use mimir_ui::sidebar::session_line_text_with;
    let three_hours = Some(Duration::from_secs(3 * 3_600));

    assert_eq!(
        session_line_text_with(Some("claude"), three_hours, true, Some("~/src/mimir")),
        "claude \u{b7} for 3 h \u{b7} no pane \u{b7} connected elsewhere \u{b7} ~/src/mimir"
    );
    assert_eq!(
        session_line_text_with(None, None, false, Some("/srv/work")),
        "no pane \u{b7} /srv/work"
    );
    assert_eq!(
        session_line_text_with(None, None, true, None),
        "no pane \u{b7} connected elsewhere"
    );
    // Nothing more known: the line as before.
    assert_eq!(
        session_line_text_with(Some("claude"), three_hours, false, None),
        session_line_text(Some("claude"), three_hours)
    );
    // Both languages have the words.
    for key in ["sidebar.connected_elsewhere", "sidebar.without_pane_more"] {
        for locale in ["de", "en"] {
            assert_ne!(mimir_ui::text(key, locale), key, "{key} in {locale}");
        }
    }
    assert_eq!(
        mimir_ui::text("sidebar.connected_elsewhere", "de"),
        "anderswo verbunden"
    );
}

#[gpui::test]
fn a_session_without_a_pane_shows_where_it_works_and_that_it_is_connected_elsewhere(
    cx: &mut TestAppContext,
) {
    let (sidebar, cx, _events) = open(cx, with_sessions());
    let about = SessionAbout {
        profile: PROFILE.into(),
        session: FIRST.into(),
        program: Some("claude".into()),
        age: None,
        directory: Some("~/src/mimir".into()),
        elsewhere: true,
    };
    sidebar.update(cx, |sidebar, cx| sidebar.set_session_about(vec![about], cx));

    let text = sidebar.read_with(cx, |sidebar, _| sidebar.session_text(&session(FIRST)));
    assert_eq!(
        text,
        "claude \u{b7} no pane \u{b7} connected elsewhere \u{b7} ~/src/mimir"
    );
    // The other session the host said nothing more of keeps its words.
    let other = sidebar.read_with(cx, |sidebar, _| sidebar.session_text(&session(SECOND)));
    assert_eq!(other, "no pane");
    assert!(named(cx, "sidebar-line-9-session-text".to_owned()).is_some());
}

#[gpui::test]
fn a_host_without_panes_says_how_many_sessions_run_there_folded_or_not(cx: &mut TestAppContext) {
    // The last pane of "build" is gone; its sessions run on.
    let mut overview = with_sessions();
    overview.hosts[1].directories = Vec::new();
    let (sidebar, cx, _events) = open(cx, overview);
    assert_eq!(
        shown(&sidebar, cx)[6..],
        ["build", "  session 89ab", "  session c3f0"]
    );
    let host_line = line_row(cx, 6);
    assert!(count_at(cx, 6, 2).is_some());

    click(cx, host_line);
    assert_eq!(shown(&sidebar, cx)[6..], ["build [folded]"]);
    let count = count_at(cx, 6, 2).expect("the folded host still says so");
    assert!(inside(count, host_line));
}

// What a profile is for (`docs/SPEC.md`, "SSH und Persistenz", "Wofür ein
// Profil ist"): the line of a server nothing of which is open says so.

#[gpui::test]
fn the_line_of_a_server_without_a_pane_carries_its_tag_and_the_others_none(
    cx: &mut TestAppContext,
) {
    for pixels in [14, 20] {
        let mut overview = with_profiles();
        overview.profiles[1].server = true;
        let (_sidebar, cx, _events) = open(cx, overview);
        let text_size = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
        cx.update(|window, _| mimir_ui::theme::apply_text_size(text_size, window));
        cx.run_until_parked();

        // The lines stand in the order the owner gave them.
        assert!(
            cx.debug_bounds("sidebar-profile-0-server").is_none(),
            "{pixels}"
        );
        let tag = cx
            .debug_bounds("sidebar-profile-1-server")
            .unwrap_or_else(|| panic!("the tag of the server at {pixels}"));
        let line = cx
            .debug_bounds("sidebar-profile-1")
            .expect("the line of the server");
        assert!(
            tag.left() >= line.left() && tag.right() <= line.right() + gpui::px(1.),
            "{tag:?} in {line:?} at {pixels}"
        );
    }
}

/// The largest rectangle painted in the colour of chrome at rest, in logical
/// pixels: the ground of the sidebar where it is painted.
fn largest_surface(cx: &mut VisualTestContext) -> f32 {
    let surface: Hsla = gpui::rgb(mimir_ui::theme::SURFACE).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background.as_solid() == Some(surface))
            .map(|quad| quad.bounds.size.width.0 * quad.bounds.size.height.0 / (scale * scale))
            .fold(0., f32::max)
    })
}

#[gpui::test]
fn the_sidebar_paints_its_ground_where_drawing_costs_little(cx: &mut TestAppContext) {
    let (_sidebar, cx, _events) = open(cx, overview());
    cx.run_until_parked();

    // A window of the test is 1920 by 1080 or so; the ground is the whole
    // height of the sidebar.
    assert!(largest_surface(cx) > 100. * 400., "{}", largest_surface(cx));
}

#[gpui::test]
fn drawn_in_software_the_sidebar_leaves_its_ground_to_the_cleared_window(cx: &mut TestAppContext) {
    // docs/SPEC.md, "Eingabe ohne spürbare Verzögerung": every painted area
    // costs time on each key press when the processor draws, and the ground
    // of the sidebar was a third of the work of a key press.
    cx.update(|cx| {
        cx.set_global(mimir_ui::terminal::Drawing {
            fill_background: false,
        })
    });
    let (_sidebar, cx, _events) = open(cx, overview());
    cx.run_until_parked();

    // Rows may still be picked out; nothing the size of the ground is painted.
    assert!(largest_surface(cx) < 100. * 400., "{}", largest_surface(cx));
    // The hairline that sets the sidebar apart stays.
    assert!(!painted(cx, mimir_ui::theme::LINE).is_empty());
}

// The entry of the sessions (24 December 2026, the owner's wish to see how
// many sessions there are): under the overview's, with the number of those
// that run.

fn set_running(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext, running: usize) {
    sidebar.update(cx, |sidebar, cx| sidebar.set_running_sessions(running, cx));
}

// Fails if the arm for `PageKind::Sessions` in `Sidebar::page_entry`
// (`src/sidebar.rs`) no longer shows the number of sessions that run
// (`sessions_count`), shows one while none runs, or if `Sidebar::foot`
// leaves the entry out at any width.
#[gpui::test]
fn the_entry_of_the_sessions_says_how_many_run_and_asks_for_its_page(cx: &mut TestAppContext) {
    let (sidebar, cx, events) = open(cx, overview());
    let count = |cx: &mut VisualTestContext| cx.debug_bounds("sidebar-foot-sessions-count");

    // None runs: the word alone.
    assert!(cx.debug_bounds("sidebar-sessions").is_some());
    assert_eq!(count(cx), None);
    for running in [1, 3, 12] {
        set_running(&sidebar, cx, running);
        let own = cx.debug_bounds("sidebar-sessions").expect("the entry");
        let number = count(cx).unwrap_or_else(|| panic!("no number for {running}"));
        assert!(inside(number, own), "{number:?} in {own:?}");
        let name = entry_part(cx, "name", "sidebar-sessions").expect("the word");
        assert!(
            name.right() <= number.left() + px(1.),
            "{name:?} {number:?}"
        );
        assert_eq!(
            sidebar.read_with(cx, |sidebar, _| sidebar.running_sessions()),
            running
        );
    }
    set_running(&sidebar, cx, 0);
    assert_eq!(count(cx), None);

    // A click asks for the page; open, the entry carries the bar.
    let own = cx.debug_bounds("sidebar-sessions").expect("the entry");
    click(cx, own);
    assert_eq!(*events.borrow(), [SidebarEvent::SessionsRequested]);
    show_page(&sidebar, cx, Some(PageKind::Sessions));
    let bar = open_mark(cx).expect("the page of the sessions is open");
    let own = cx.debug_bounds("sidebar-sessions").expect("the entry");
    assert!(inside(bar, own), "{bar:?} in {own:?}");

    // It stays in the narrowest sidebar, with its number, second.
    set_running(&sidebar, cx, 3);
    set_width(&sidebar, cx, SIDEBAR_MIN_WIDTH);
    assert_eq!(read_order(cx)[1], "sidebar-sessions");
    assert!(count(cx).is_some());
}

// Fails if `PageKind::Sessions` gets keys (`PageKind::keys`): whether the
// foot shows keys would then hang on this entry too, in either language.
// Or if its word changes (`sidebar.sessions` in the locales).
#[test]
fn the_entry_of_the_sessions_has_its_word_and_shows_no_keys() {
    for locale in ["de", "en"] {
        let texts = FootTexts::in_language(locale);
        assert_eq!(texts.key(PageKind::Sessions), None, "{locale}");
        let word = if locale == "de" {
            "Sitzungen"
        } else {
            "Sessions"
        };
        assert_eq!(texts.name(PageKind::Sessions), word);
    }
}
