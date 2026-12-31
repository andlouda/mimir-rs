//! The width of the sidebar is the user's (`docs/SPEC.md`, "Sidebar",
//! "Breite"; the owner's report of 30 December 2026: with Claude Code running
//! the sidebar changed its size): nothing a line shows moves the edge, and the
//! marks that never give way are whole at every width all the same, beside the
//! name or on lines of their own under it.
//!
//! The sidebar alone in a window. What a whole workspace does with it is in
//! `workspace_sidebar_width.rs`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    point, px, Bounds, Entity, Modifiers, MouseButton, MouseMoveEvent, Pixels, PlatformInput,
    Point, TestAppContext, VisualContext, VisualTestContext,
};
use mimir_proto::{PaneId, WaitsFor};
use mimir_ui::sidebar::{
    self, least_width, AgentRow, DirectoryGroup, DropTarget, FolderGroup, HostGroup, Manager,
    Overview, ProfileRow, Sidebar, SidebarEvent, Target, ToolCall,
};
use mimir_ui::tags::{self, Tag, TagLook};
use mimir_ui::theme::{
    self, AgentKind, AgentState, TextSize, ROW_HEIGHT, SIDEBAR_MIN_WIDTH, SIDEBAR_WIDTH, TEXT_LINE,
    TEXT_SIZE, TEXT_SMALL,
};

const FOLDER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// How wide a character is in the text system of the tests, in ems.
const TEST_CELL: f32 = 0.6;

fn shell(pane: u64, label: &str, tags: Vec<Tag>) -> AgentRow {
    AgentRow {
        pane: PaneId(pane),
        label: label.into(),
        agent: None,
        state: None,
        tool: None,
        minimized: false,
        digit: u8::try_from(pane).ok().filter(|digit| *digit <= 9),
        manager: Manager::default(),
        host: None,
        tags,
    }
}

fn claude(pane: u64, tags: Vec<Tag>) -> AgentRow {
    AgentRow {
        agent: Some(AgentKind::ClaudeCode),
        state: Some(AgentState::Working),
        ..shell(pane, "Claude Code", tags)
    }
}

fn runs(row: AgentRow, tool: &str, seconds: u64) -> AgentRow {
    AgentRow {
        tool: Some(ToolCall {
            name: tool.into(),
            running_for: Some(Duration::from_secs(seconds)),
        }),
        ..row
    }
}

/// The widest mark there is: the German words, whatever the language of the
/// tests.
fn widest_mark() -> Tag {
    Tag {
        text: mimir_ui::text("tag.simple_unasked", "de"),
        look: TagLook::Unasked,
    }
}

/// Every mark that never gives way, with what a test finds it by.
fn every_mark() -> [(&'static str, Tag); 4] {
    [
        ("simple", widest_mark()),
        ("server", tags::server_tag()),
        ("isolated", tags::isolated_tag()),
        ("withheld", tags::withheld_tag()),
    ]
}

/// These rows in one directory of this machine.
fn in_a_directory(rows: Vec<AgentRow>) -> Overview {
    Overview {
        hosts: vec![HostGroup {
            host: "pi5".into(),
            directories: vec![DirectoryGroup {
                path: "~/mimir".into(),
                rows,
            }],
            without_pane: Vec::new(),
        }],
        profiles: Vec::new(),
        folders: Vec::new(),
    }
}

type Events = Rc<RefCell<Vec<SidebarEvent>>>;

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
    show(&sidebar, cx, overview);
    (sidebar, cx, events)
}

fn show(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext, overview: Overview) {
    sidebar.update(cx, |sidebar, cx| sidebar.set_overview(overview, cx));
    cx.run_until_parked();
}

/// The text size as the workspace sets it: in the window and in the sidebar.
/// Returns its scale.
fn set_text_size(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext, pixels: u32) -> f32 {
    let size = TextSize::from_pixels(pixels).expect("a step");
    cx.update(|window, _| theme::apply_text_size(size, window));
    sidebar.update(cx, |sidebar, cx| sidebar.set_scale(size.scale(), cx));
    cx.run_until_parked();
    size.scale()
}

fn drag_edge_to(sidebar: &Entity<Sidebar>, cx: &mut VisualTestContext, width: f32) {
    sidebar.update(cx, |sidebar, cx| sidebar.set_width(width, cx));
    cx.run_until_parked();
}

fn named(cx: &mut VisualTestContext, name: String) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let name: &'static str = Box::leak(name.into_boxed_str());
    cx.debug_bounds(name)
}

fn line(cx: &mut VisualTestContext, index: usize) -> Bounds<Pixels> {
    named(cx, format!("sidebar-line-{index}")).unwrap_or_else(|| panic!("no line {index}"))
}

/// How wide the sidebar was painted.
fn painted_width(cx: &mut VisualTestContext) -> f32 {
    f32::from(
        cx.debug_bounds("sidebar")
            .expect("the sidebar was painted")
            .size
            .width,
    )
}

fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let slack = px(1.);
    inner.left() >= outer.left() - slack
        && inner.top() >= outer.top() - slack
        && inner.right() <= outer.right() + slack
        && inner.bottom() <= outer.bottom() + slack
}

fn apart(one: Bounds<Pixels>, other: Bounds<Pixels>) -> bool {
    let slack = px(1.);
    one.right() <= other.left() + slack
        || other.right() <= one.left() + slack
        || one.bottom() <= other.top() + slack
        || other.bottom() <= one.top() + slack
}

/// Every mark of the pane in line `index` is painted whole: in its line, in the
/// sidebar, over no other mark, and with room for all its words, in one line
/// or (`may_break`) in several.
fn marks_are_whole(
    cx: &mut VisualTestContext,
    index: usize,
    pane: u64,
    marks: &[(&'static str, Tag)],
    scale: f32,
    may_break: bool,
    at: &str,
) {
    let room = cx.debug_bounds("sidebar").expect("the sidebar");
    let row = line(cx, index);
    assert!(inside(row, room), "{at}: {row:?} in {room:?}");
    let mut painted = Vec::new();
    for (kind, tag) in marks {
        let chip = named(cx, format!("sidebar-{kind}-{pane}"))
            .unwrap_or_else(|| panic!("{at}: {kind} is not painted"));
        assert!(inside(chip, row), "{at}: {kind} {chip:?} in {row:?}");
        // The words and the room in the hairline: what is there is at least as
        // large as what the words take.
        let words = tag.text.chars().count() as f32 * TEST_CELL * TEXT_SMALL * scale;
        let around = 2. * (theme::PAD_SMALL * scale + 1.);
        let across = f32::from(chip.size.width) - around;
        let lines = (f32::from(chip.size.height) / (TEXT_LINE * scale)).floor();
        assert!(
            across * lines >= words - 1.,
            "{at}: {kind} has {across} by {lines} for {words}"
        );
        if !may_break {
            assert_eq!(lines, 1., "{at}: {kind} {chip:?} broke");
        }
        painted.push(chip);
    }
    for (place, one) in painted.iter().enumerate() {
        for other in &painted[place + 1..] {
            assert!(apart(*one, *other), "{at}: {one:?} over {other:?}");
        }
    }
}

// Fails if `Sidebar::width` asks the lines again.
#[gpui::test]
fn no_mark_agent_or_tool_moves_the_edge_of_the_sidebar(cx: &mut TestAppContext) {
    let (sidebar, cx, _events) = open(cx, in_a_directory(vec![shell(1, "zsh", vec![])]));
    let everything: Vec<Tag> = every_mark().into_iter().map(|(_, tag)| tag).collect();
    let mut ways: Vec<(String, AgentRow)> = every_mark()
        .into_iter()
        .map(|(kind, tag)| (kind.to_owned(), shell(1, "zsh", vec![tag])))
        .collect();
    ways.push(("all marks".into(), shell(1, "zsh", everything.clone())));
    ways.push(("Claude Code".into(), claude(1, vec![])));
    ways.push(("a tool".into(), runs(claude(1, vec![]), "Bash", 7)));
    ways.push((
        "a long tool, isolated".into(),
        runs(
            claude(1, vec![tags::isolated_tag()]),
            "mcp__mimir__run_command_in_pane",
            4000,
        ),
    ));
    ways.push((
        "waits for the user, all marks".into(),
        AgentRow {
            state: Some(AgentState::Waiting),
            manager: Manager {
                subagents: 3,
                waits_for: Some(WaitsFor::Permission),
            },
            ..claude(1, everything)
        },
    ));

    for pixels in [12, 14, 20] {
        let scale = set_text_size(&sidebar, cx, pixels);
        // As at first, and dragged: as narrow as it goes, narrower than that
        // (kept from another text size), and wide.
        for dragged in [None, Some(least_width() * scale), Some(100.), Some(300.)] {
            // `SIDEBAR_WIDTH` says "as at first".
            let kept = dragged.unwrap_or(SIDEBAR_WIDTH);
            sidebar.update(cx, |sidebar, cx| sidebar.restore_width(kept, cx));
            show(&sidebar, cx, in_a_directory(vec![shell(1, "zsh", vec![])]));
            let before = (
                painted_width(cx),
                sidebar.read_with(cx, |sidebar, _| sidebar.width()),
            );
            let expected = dragged.unwrap_or(SIDEBAR_WIDTH * scale);
            assert!((before.0 - expected).abs() < 1., "{before:?}, {expected}");
            for (what, row) in &ways {
                show(&sidebar, cx, in_a_directory(vec![row.clone()]));
                let after = (
                    painted_width(cx),
                    sidebar.read_with(cx, |sidebar, _| sidebar.width()),
                );
                assert_eq!(after, before, "{what} at {pixels}, {dragged:?}");
                assert_eq!(
                    sidebar.read_with(cx, |sidebar, _| sidebar.kept_width()),
                    kept,
                    "{what}"
                );
            }
        }
    }
}

#[gpui::test]
fn every_mark_is_whole_at_every_width_from_the_least_on_and_at_every_text_size(
    cx: &mut TestAppContext,
) {
    let marks = every_mark();
    let tags: Vec<Tag> = marks.iter().map(|(_, tag)| tag.clone()).collect();
    // A pane in a folder, one under its directory and one with an agent that
    // runs something: lines 1, 4 and 5.
    let mut overview = in_a_directory(vec![
        shell(2, "a long name of a maintenance shell", tags.clone()),
        runs(claude(3, tags.clone()), "Bash", 7),
    ]);
    overview.folders = vec![FolderGroup {
        id: FOLDER.into(),
        name: "mimir".into(),
        rows: vec![AgentRow {
            host: Some("pi5".into()),
            ..shell(1, "zsh", tags)
        }],
    }];
    let (sidebar, cx, _events) = open(cx, overview);
    for pixels in [12, 14, 16, 18, 20] {
        let scale = set_text_size(&sidebar, cx, pixels);
        for width in [
            least_width(),
            least_width() + 20.,
            SIDEBAR_WIDTH,
            240.,
            320.,
            500.,
            700.,
        ] {
            drag_edge_to(&sidebar, cx, width * scale);
            for (index, pane) in [(1, 1), (4, 2), (5, 3)] {
                let at = format!("pane {pane}, {width} at text size {pixels}");
                marks_are_whole(cx, index, pane, &marks, scale, false, &at);
            }
            // The lines stand under one another, whatever their heights.
            for index in 0..5 {
                let (over, under) = (line(cx, index), line(cx, index + 1));
                assert!(
                    (f32::from(over.bottom()) - f32::from(under.top())).abs() < 1.,
                    "{over:?} then {under:?} at {width}, {pixels}"
                );
            }
        }
    }
}

/// The user made the sidebar narrow at the smallest text and then made the
/// text large: the edge stays, and a mark with too little room breaks in
/// itself. Also at the least width of before 30 December 2026, which a file of
/// an earlier Mimir may hold.
#[gpui::test]
fn in_a_sidebar_narrower_than_a_mark_the_mark_breaks_and_loses_nothing(cx: &mut TestAppContext) {
    let marks = every_mark();
    let tags = marks.iter().map(|(_, tag)| tag.clone()).collect();
    let (sidebar, cx, _events) = open(cx, in_a_directory(vec![shell(1, "zsh", tags)]));
    let small = set_text_size(&sidebar, cx, 12);
    for width in [least_width() * small, SIDEBAR_MIN_WIDTH] {
        drag_edge_to(&sidebar, cx, width);
        for pixels in [14, 20] {
            let scale = set_text_size(&sidebar, cx, pixels);
            assert!((painted_width(cx) - width).abs() < 1., "{width}, {pixels}");
            let at = format!("{width} px at text size {pixels}");
            marks_are_whole(cx, 2, 1, &marks, scale, true, &at);
        }
        set_text_size(&sidebar, cx, 12);
    }
}

/// The two long marks: "isolated elsewhere" and auto mode that rests. Fails if
/// one is cut, or missing, where the sidebar is as narrow as it can be made.
#[gpui::test]
fn the_long_marks_are_whole_in_the_narrowest_sidebar(cx: &mut TestAppContext) {
    let marks = [
        ("simple", tags::auto_mode_tag(true)),
        ("isolated", tags::isolated_elsewhere_tag()),
    ];
    let tags = marks.iter().map(|(_, tag)| tag.clone()).collect();
    let (sidebar, cx, _events) = open(cx, in_a_directory(vec![shell(1, "zsh", tags)]));
    for pixels in [12, 14, 20] {
        let scale = set_text_size(&sidebar, cx, pixels);
        drag_edge_to(&sidebar, cx, least_width() * scale);
        let at = format!("the least width at text size {pixels}");
        marks_are_whole(cx, 2, 1, &marks, scale, true, &at);
    }
}

#[gpui::test]
fn marks_stand_beside_a_name_that_leaves_room_and_under_one_that_does_not(cx: &mut TestAppContext) {
    let rows = |name: &str| in_a_directory(vec![shell(1, name, vec![tags::isolated_tag()])]);
    let (sidebar, cx, _events) = open(cx, rows("zsh"));
    // Narrow enough that a long name and the word do not fit together.
    drag_edge_to(&sidebar, cx, 150.);
    // Beside: the line is as high as any other.
    let row = line(cx, 2);
    assert!((f32::from(row.size.height) - ROW_HEIGHT).abs() < 1.);

    show(&sidebar, cx, rows("a long name of a shell"));
    let row = line(cx, 2);
    let chip = named(cx, "sidebar-isolated-1".into()).expect("the mark");
    assert!(f32::from(row.size.height) > 1.5 * ROW_HEIGHT, "{row:?}");
    assert!(chip.top() >= row.top() + px(ROW_HEIGHT - 2.), "{chip:?}");
    // The digit stays with the name.
    let digit = named(cx, "sidebar-digit-1".into()).expect("the digit");
    assert!(digit.bottom() <= chip.top() + px(1.), "{digit:?}, {chip:?}");

    // Wide enough for both: beside again.
    drag_edge_to(&sidebar, cx, 400.);
    let row = line(cx, 2);
    assert!((f32::from(row.size.height) - ROW_HEIGHT).abs() < 1.);
}

/// Claude Code starts a tool every few seconds: the list must not jump each
/// time. Fails if only the tool that runs right now is counted.
#[gpui::test]
fn a_tool_that_starts_or_ends_moves_no_line_of_the_list(cx: &mut TestAppContext) {
    let isolated = || vec![tags::isolated_tag()];
    let with = |row: AgentRow| in_a_directory(vec![row, shell(2, "zsh", vec![])]);
    let (sidebar, cx, _events) = open(cx, with(claude(1, isolated())));
    for width in [least_width(), SIDEBAR_WIDTH, 260., 320., 380., 500.] {
        drag_edge_to(&sidebar, cx, width);
        show(&sidebar, cx, with(claude(1, isolated())));
        let before = line(cx, 3);
        for (tool, seconds) in [("Bash", 1), ("Bash", 75), ("WebFetch", 9), ("Read", 0)] {
            show(
                &sidebar,
                cx,
                with(runs(claude(1, isolated()), tool, seconds)),
            );
            assert_eq!(line(cx, 3), before, "{tool} at {width}");
        }
    }
}

/// The second line belongs to its pane: a click there, a drag from there and
/// onto it, and the arrows, which go from pane to pane and not from line to
/// line.
#[gpui::test]
fn a_line_with_marks_under_its_name_is_one_place(cx: &mut TestAppContext) {
    let marked = |pane: u64| {
        shell(
            pane,
            "a long name of a shell",
            vec![tags::server_tag(), tags::isolated_tag()],
        )
    };
    let mut overview = in_a_directory(vec![marked(1), shell(2, "zsh", vec![])]);
    overview.folders = vec![FolderGroup {
        id: FOLDER.into(),
        name: "mimir".into(),
        rows: vec![AgentRow {
            host: Some("pi5".into()),
            ..marked(3)
        }],
    }];
    let (sidebar, cx, events) = open(cx, overview);
    // The lines: folder, pane 3, host, directory, pane 1, pane 2.
    let mark = named(cx, "sidebar-isolated-1".into()).expect("the mark of pane 1");
    assert!(mark.top() > line(cx, 4).top() + px(ROW_HEIGHT / 2.));

    cx.simulate_click(mark.center(), Modifiers::none());
    assert_eq!(*events.borrow(), [SidebarEvent::PaneChosen(PaneId(1))]);
    events.borrow_mut().clear();

    // From its mark onto the mark of a pane in the folder: into the folder.
    let goal = named(cx, "sidebar-isolated-3".into())
        .expect("the mark of pane 3")
        .center();
    cx.simulate_mouse_down(mark.center(), MouseButton::Left, Modifiers::none());
    move_held(cx, mark.center(), goal);
    assert_eq!(
        sidebar.read_with(cx, |sidebar, _| sidebar.drop_target()),
        Some(DropTarget::Into(FOLDER.into()))
    );
    cx.simulate_mouse_up(goal, MouseButton::Left, Modifiers::none());
    assert!(events
        .borrow()
        .contains(&SidebarEvent::PaneFolderRequested {
            pane: PaneId(1),
            folder: Some(FOLDER.into()),
        }));

    // One press, one pane.
    sidebar.update(cx, |sidebar, cx| {
        sidebar.set_active(Some(PaneId(1)), cx);
    });
    cx.focus(&sidebar);
    cx.simulate_keystrokes("down");
    assert_eq!(
        sidebar.read_with(cx, |sidebar, _| sidebar.cursor()),
        Some(Target::Pane(PaneId(2)))
    );
}

fn move_held(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.update(|window, cx| {
        for step in 1..=8 {
            let part = step as f32 / 8.;
            let position = point(
                from.x + (to.x - from.x) * part,
                from.y + (to.y - from.y) * part,
            );
            let _ = window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }),
                cx,
            );
        }
    });
    cx.run_until_parked();
}

/// The list scrolls to the line with the cursor by where that line is, not by
/// how many lines stand above it.
#[gpui::test]
fn the_cursor_stays_in_view_in_a_list_of_lines_of_two_heights(cx: &mut TestAppContext) {
    let rows = (1..=60)
        .map(|pane| {
            let tags = if pane % 2 == 0 {
                vec![tags::server_tag(), tags::isolated_tag()]
            } else {
                Vec::new()
            };
            shell(pane, "a long name of a shell", tags)
        })
        .collect();
    let (sidebar, cx, _events) = open(cx, in_a_directory(rows));
    sidebar.update(cx, |sidebar, cx| {
        sidebar.set_active(Some(PaneId(1)), cx);
    });
    cx.focus(&sidebar);
    for pane in 2..=60_usize {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        let bounds = sidebar.read_with(cx, |sidebar, _| sidebar.painted_rows()[pane + 1].bounds);
        let lamp = cx.debug_bounds("sidebar-lamp").expect("the lamp");
        let foot = cx.debug_bounds("sidebar-overview").expect("the foot");
        assert!(
            bounds.top() >= lamp.bottom() - px(1.) && bounds.bottom() <= foot.top() + px(1.),
            "pane {pane}: {bounds:?} between {lamp:?} and {foot:?}"
        );
    }
}

#[gpui::test]
fn the_server_tag_of_a_profile_is_whole_at_every_width(cx: &mut TestAppContext) {
    let overview = Overview {
        profiles: vec![ProfileRow {
            id: "0123456789abcdef0123456789abcdef".into(),
            label: "ops@backup.internal".into(),
            server: true,
        }],
        ..in_a_directory(vec![shell(1, "zsh", vec![])])
    };
    let (sidebar, cx, _events) = open(cx, overview);
    for pixels in [12, 14, 20] {
        let scale = set_text_size(&sidebar, cx, pixels);
        for width in [
            SIDEBAR_MIN_WIDTH,
            least_width() * scale,
            SIDEBAR_WIDTH * scale,
            400.,
        ] {
            drag_edge_to(&sidebar, cx, width);
            let row = named(cx, "sidebar-profile-0".into()).expect("the line");
            let tag = named(cx, "sidebar-profile-0-server".into()).expect("the tag");
            let name = named(cx, "sidebar-profile-0-name".into()).expect("the name");
            let at = format!("{width} px at text size {pixels}");
            assert!(inside(tag, row), "{at}: {tag:?} in {row:?}");
            assert!(apart(tag, name), "{at}: {tag:?} over {name:?}");
            assert!((painted_width(cx) - width).abs() < 1., "{at}");
        }
    }
}

/// The least width is a fixed rule: room for the widest single mark, in either
/// language, and nothing about which panes there are.
#[gpui::test]
fn the_least_width_is_the_same_whatever_the_sidebar_shows(cx: &mut TestAppContext) {
    for locale in ["de", "en"] {
        for key in [
            "tag.server",
            "tag.isolated",
            "tag.withheld",
            "tag.unchecked",
            "tag.simple_unasked",
            "tag.auto_mode",
        ] {
            let mark = Tag {
                text: mimir_ui::text(key, locale),
                look: TagLook::Quiet,
            };
            assert!(
                tags::tag_width(&mark) <= tags::widest_never_giving_way(),
                "{locale}: {key}"
            );
        }
    }
    assert!(tags::widest_never_giving_way() < least_width());
    assert!((SIDEBAR_MIN_WIDTH..SIDEBAR_WIDTH).contains(&least_width()));
    // And it leaves the user a third of the width at first to take away: the
    // long marks do not stop the edge (the full check of 31 December 2026 found
    // them doing so).
    assert!(
        least_width() <= SIDEBAR_WIDTH * 2. / 3.,
        "{}",
        least_width()
    );

    let (sidebar, cx, _events) = open(cx, Overview::default());
    let all: Vec<Tag> = every_mark().into_iter().map(|(_, tag)| tag).collect();
    for pixels in [12, 14, 20] {
        let scale = set_text_size(&sidebar, cx, pixels);
        for overview in [
            Overview::default(),
            in_a_directory(vec![runs(claude(1, all.clone()), "Bash", 7)]),
        ] {
            show(&sidebar, cx, overview);
            assert_eq!(
                sidebar.read_with(cx, |sidebar, _| sidebar.least_width()),
                least_width() * scale
            );
        }
        assert!((scale - pixels as f32 / TEXT_SIZE).abs() < 0.001);
    }
}
