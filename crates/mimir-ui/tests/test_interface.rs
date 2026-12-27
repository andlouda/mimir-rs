//! The requests of the test interface that the window answers.
//!
//! Part of the test mode (`docs/SPEC.md`, "Testmodus"): compiled, like what
//! it tests, only with the feature `test-mode`. `ci/check.sh` runs it with
//! it.
#![cfg(feature = "test-mode")]

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use gpui::{px, size, ClipboardItem, Entity, TestAppContext, VisualTestContext};
use mimir_proto::{
    AgentKind, AgentPart, AgentReport, AgentSession, AgentShown, AgentStamp, AgentState, AgentTurn,
    ControlResponse, ErrorCode, Event, PaneAgent, PaneId, PaneShown, Request, Response, Said,
    SidebarPane, TestPage, UiRequest, UiResponse,
};
use mimir_ui::client::CoreClient;
use mimir_ui::test_interface::answer;
use mimir_ui::workspace::{self, FirstPanes, ToggleIsolation, Workspace};

/// A core that opens pane 1 and agrees to everything.
struct AgreeingCore;

impl CoreClient for AgreeingCore {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        let response = match request {
            Request::OpenPane { .. } => Response::PaneOpened { pane: PaneId(1) },
            // In pane 1 an agent waits for the user, with two turns said.
            Request::Agents {} => Response::Agents {
                agents: vec![PaneAgent {
                    pane: PaneId(1),
                    kind: AgentKind::ClaudeCode,
                    directory: None,
                    state: AgentState::Waiting,
                    running: None,
                    from_hooks: false,
                    subagents: 0,
                    waits_for: None,
                }],
            },
            Request::Agent { .. } => Response::Agent {
                agent: Some(AgentReport {
                    kind: AgentKind::ClaudeCode,
                    directory: None,
                    session: Some(AgentSession {
                        stamp: AgentStamp {
                            file: "a.jsonl".to_owned(),
                            size: 1,
                            modified_ms: 1,
                        },
                        state: AgentState::Waiting,
                        turns: ["a made-up prompt", "a made-up answer"]
                            .into_iter()
                            .enumerate()
                            .map(|(index, said)| AgentTurn {
                                from_user: index == 0,
                                time_ms: None,
                                parts: vec![AgentPart::Text {
                                    text: Said::new(said.to_owned()),
                                }],
                            })
                            .collect(),
                        damaged: 0,
                    }),
                }),
            },
            _ => Response::Done,
        };
        Box::pin(std::future::ready(response))
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(workspace::init);
    let client: Rc<dyn CoreClient> = Rc::new(AgreeingCore);
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::new(client, FirstPanes::Plain, window, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.handle_event(
            Event::PaneOpened {
                pane: PaneId(1),
                columns: 80,
                rows: 24,
            },
            window,
            cx,
        )
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn ask(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    request: UiRequest,
) -> ControlResponse {
    workspace.update_in(cx, |workspace, window, cx| {
        answer(&request, workspace, window, cx)
    })
}

#[gpui::test]
fn the_window_tells_its_size(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    cx.simulate_resize(size(px(800.), px(600.)));

    let response = ask(&workspace, cx, UiRequest::WindowInfo {});

    let ControlResponse::Ui(UiResponse::Window {
        width,
        height,
        scale,
        ..
    }) = response
    else {
        panic!("not a window: {response:?}");
    };
    assert_eq!((width, height), (800., 600.));
    assert_eq!(scale, 2., "the scale of the test window");
}

#[gpui::test]
fn the_geometry_of_a_pane_is_where_its_grid_was_painted(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let mut output = Vec::new();
        for line in 0..100 {
            output.extend_from_slice(format!("line {line}\r\n").as_bytes());
        }
        workspace.handle_event(
            Event::Output {
                pane: PaneId(1),
                bytes: output,
            },
            window,
            cx,
        );
    });
    cx.run_until_parked();
    let (painted, columns, rows, history) = workspace.read_with(cx, |workspace, cx| {
        let view = workspace.pane_view(PaneId(1)).unwrap().read(cx);
        let terminal = view.terminal();
        (
            view.geometry().expect("painted"),
            terminal.columns(),
            terminal.screen_lines(),
            terminal.history_size(),
        )
    });

    let response = ask(&workspace, cx, UiRequest::PaneGeometry { pane: PaneId(1) });

    assert_eq!(
        response,
        ControlResponse::Ui(UiResponse::PaneGeometry {
            x: f32::from(painted.bounds.origin.x),
            y: f32::from(painted.bounds.origin.y),
            cell_width: f32::from(painted.cell_width),
            line_height: f32::from(painted.line_height),
            columns: columns as u16,
            rows: rows as u16,
            display_offset: 0,
            history: history as u32,
        })
    );
    assert!(history > 0);
    assert!(
        f32::from(painted.bounds.origin.y) > 0.,
        "below the header of the pane"
    );
}

#[gpui::test]
fn a_pane_that_is_not_there_has_no_geometry(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);

    let response = ask(&workspace, cx, UiRequest::PaneGeometry { pane: PaneId(9) });

    assert!(
        matches!(
            response,
            ControlResponse::Core(Response::Error {
                code: ErrorCode::UnknownPane,
                ..
            })
        ),
        "{response:?}"
    );
}

#[gpui::test]
fn the_clipboard_and_the_primary_selection_can_be_read(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let clipboard = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext, primary| {
        ask(workspace, cx, UiRequest::ReadClipboard { primary })
    };
    assert_eq!(
        clipboard(&workspace, cx, false),
        ControlResponse::Ui(UiResponse::Clipboard { text: None })
    );

    cx.write_to_clipboard(ClipboardItem::new_string("copied".into()));
    cx.update(|_, cx| cx.write_to_primary(ClipboardItem::new_string("selected".into())));

    assert_eq!(
        clipboard(&workspace, cx, false),
        ControlResponse::Ui(UiResponse::Clipboard {
            text: Some("copied".into())
        })
    );
    assert_eq!(
        clipboard(&workspace, cx, true),
        ControlResponse::Ui(UiResponse::Clipboard {
            text: Some("selected".into())
        })
    );
}

#[gpui::test]
fn the_window_can_be_given_a_size(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);

    let response = ask(
        &workspace,
        cx,
        UiRequest::ResizeWindow {
            width: 700,
            height: 500,
        },
    );
    cx.run_until_parked();

    assert_eq!(response, ControlResponse::Core(Response::Done));
    // The test window takes the size but does not announce it the way a
    // real window system does, so ask the window itself.
    let bounds = cx.update(|window, _| window.bounds());
    assert_eq!(bounds.size, size(px(700.), px(500.)));
}

#[gpui::test]
fn a_window_size_out_of_range_is_refused(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);

    for (width, height) in [(0, 500), (700, 0), (100_000, 500), (700, 100_000)] {
        let response = ask(&workspace, cx, UiRequest::ResizeWindow { width, height });
        assert!(
            matches!(
                response,
                ControlResponse::Core(Response::Error {
                    code: ErrorCode::Invalid,
                    ..
                })
            ),
            "{width}x{height}: {response:?}"
        );
    }
}

#[gpui::test]
fn the_window_tells_what_it_shows_of_agents_and_nothing_they_said(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    let shown = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| match ask(
        workspace,
        cx,
        UiRequest::AgentsShown {},
    ) {
        ControlResponse::Ui(UiResponse::AgentsShown {
            panel,
            agent,
            state,
            turns,
            waiting,
        }) => (panel, agent, state, turns, waiting),
        other => panic!("{other:?}"),
    };

    // The panel is put away: nothing stands in it. The lamp of the sidebar
    // counts all the same, once the core has said what the agents do.
    cx.executor()
        .advance_clock(workspace::AGENTS_EVERY + std::time::Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(shown(&workspace, cx), (false, None, None, 0, 1));

    // Brought out, it shows the agent of the pane with the keyboard.
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.run_until_parked();
    assert_eq!(
        shown(&workspace, cx),
        (
            true,
            Some("Claude Code".to_owned()),
            Some("waiting".to_owned()),
            2,
            1
        )
    );

    // The answer names how much the panel shows, never what.
    let printed = format!("{:?}", ask(&workspace, cx, UiRequest::AgentsShown {}));
    assert!(!printed.contains("made-up"), "{printed}");
}

/// What the window says it shows of the panes: the page, the view of the
/// overview, the keyboard on the page "Hooks", the offer, and the panes.
#[derive(Debug)]
struct Shown {
    page: String,
    overview_view: Option<String>,
    keyboard: Option<String>,
    hooks_offer: Option<PaneId>,
    host_plan: Option<String>,
    host_busy: bool,
    host_outcome: Option<String>,
    panes: Vec<PaneShown>,
}

fn panes_shown(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Shown {
    match ask(workspace, cx, UiRequest::PanesShown {}) {
        ControlResponse::Ui(UiResponse::PanesShown {
            page,
            overview_view,
            keyboard,
            hooks_offer,
            host_plan,
            host_busy,
            host_outcome,
            panes,
        }) => Shown {
            page,
            overview_view,
            keyboard,
            hooks_offer,
            host_plan,
            host_busy,
            host_outcome,
            panes,
        },
        other => panic!("{other:?}"),
    }
}

fn show(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, page: TestPage) {
    let response = ask(workspace, cx, UiRequest::ShowPage { page });
    assert_eq!(response, ControlResponse::Core(Response::Done));
    cx.run_until_parked();
}

#[gpui::test]
fn the_window_tells_what_its_rows_say_of_each_pane_in_fixed_words(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);
    cx.executor()
        .advance_clock(workspace::AGENTS_EVERY + std::time::Duration::from_millis(50));
    cx.run_until_parked();

    // The agent of pane 1 waits, as the core said, read from its session
    // file; the sidebar and the overview say the same. This machine has
    // not said whether its hooks reach Mimir: no tag.
    let waiting = AgentShown {
        state: "waiting".into(),
        waits_for: None,
        subagents: 0,
    };
    let pane_1 = PaneShown {
        pane: PaneId(1),
        sidebar: Some(waiting.clone()),
        overview: Some(waiting),
        source: Some("file".into()),
        host_tag: "none".into(),
        check: None,
    };
    let shown = panes_shown(&workspace, cx);
    assert_eq!(shown.page, "none");
    assert_eq!(shown.overview_view, None);
    assert_eq!(shown.keyboard, None);
    assert_eq!(shown.hooks_offer, None);
    assert_eq!(shown.host_plan, None);
    assert!(!shown.host_busy);
    assert_eq!(shown.host_outcome, None);
    assert_eq!(shown.panes, vec![pane_1.clone()]);

    // The overview in the view of the agents, as from the sidebar: its row
    // says what the sidebar says.
    show(&workspace, cx, TestPage::OverviewAgents);
    let shown = panes_shown(&workspace, cx);
    assert_eq!(shown.page, "overview");
    assert_eq!(shown.overview_view.as_deref(), Some("agents"));
    assert_eq!(shown.panes, vec![pane_1.clone()]);

    // The page "Hooks" has the keyboard; Tab moves it to its first
    // control, as the user's Tab does, and the window says where it is.
    show(&workspace, cx, TestPage::Hooks);
    assert_eq!(panes_shown(&workspace, cx).page, "hooks");
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert_eq!(
        panes_shown(&workspace, cx).keyboard.as_deref(),
        Some("again")
    );

    // Back to the panes.
    show(&workspace, cx, TestPage::Panes);
    let shown = panes_shown(&workspace, cx);
    assert_eq!(shown.page, "none");
    assert_eq!(shown.keyboard, None);

    // Nothing but fixed words: no label, no title, no word of the agent.
    let printed = format!("{:?}", ask(&workspace, cx, UiRequest::PanesShown {}));
    for word in ["Claude", "Shell", "made-up", "a.jsonl"] {
        assert!(!printed.contains(word), "{word} in {printed}");
    }

    // Without an offer and without such a profile the test requests that
    // act are refused, and change nothing.
    for request in [
        UiRequest::AnswerHooksOffer { set_up: true },
        UiRequest::OpenProfilePane {
            profile: "no-such-profile".into(),
        },
    ] {
        let response = ask(&workspace, cx, request.clone());
        assert!(
            matches!(
                response,
                ControlResponse::Core(Response::Error {
                    code: ErrorCode::Invalid,
                    ..
                })
            ),
            "{request:?}: {response:?}"
        );
    }
    assert_eq!(panes_shown(&workspace, cx).page, "none");

    // An isolated pane is not there for this interface.
    cx.simulate_keystrokes("ctrl-shift-i");
    cx.run_until_parked();
    assert_eq!(panes_shown(&workspace, cx).panes, Vec::<PaneShown>::new());
}

#[gpui::test]
fn the_window_tells_where_the_sidebar_painted_its_lines_and_no_isolated_pane(
    cx: &mut TestAppContext,
) {
    let (workspace, cx) = open(cx);
    cx.run_until_parked();
    let rows = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| match ask(
        workspace,
        cx,
        UiRequest::SidebarRows {},
    ) {
        ControlResponse::Ui(UiResponse::SidebarRows { lines, panes }) => (lines, panes),
        other => panic!("{other:?}"),
    };

    let (lines, panes) = rows(&workspace, cx);
    assert_eq!(
        panes,
        [SidebarPane {
            pane: PaneId(1),
            folder: None,
        }]
    );
    // This machine, and pane 1 under it, where the frame has them.
    let kinds: Vec<&str> = lines.iter().map(|line| line.kind.as_str()).collect();
    assert_eq!(kinds, ["host", "pane"]);
    let pane = &lines[1];
    assert_eq!(pane.pane, Some(PaneId(1)));
    assert_eq!(pane.folder, None);
    let painted = cx
        .debug_bounds("sidebar-line-1")
        .expect("the row of pane 1");
    let near = |a: f32, b: gpui::Pixels| (a - f32::from(b)).abs() < 1.;
    assert!(near(pane.x, painted.left()), "{pane:?} {painted:?}");
    assert!(near(pane.y, painted.top()), "{pane:?} {painted:?}");
    assert!(near(pane.width, painted.size.width), "{pane:?} {painted:?}");
    assert!(
        near(pane.height, painted.size.height),
        "{pane:?} {painted:?}"
    );

    // An isolated pane is not there for this interface, as anywhere else.
    cx.dispatch_action(ToggleIsolation);
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.isolated_panes()),
        [PaneId(1)]
    );
    let (lines, panes) = rows(&workspace, cx);
    assert!(panes.is_empty(), "{panes:?}");
    assert!(lines.iter().all(|line| line.pane.is_none()), "{lines:?}");
}

/// The pages a test of the whole program has to look at, reached by name as
/// the user's keys reach them: the page "SSH" with the editor of a new
/// profile, the vault, the settings, and the bar of public keys of a pane.
#[gpui::test]
fn a_test_reaches_the_pages_it_looks_at_and_the_bar_of_public_keys(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx);

    show(&workspace, cx, TestPage::Ssh);
    assert_eq!(panes_shown(&workspace, cx).page, "ssh");
    let response = ask(&workspace, cx, UiRequest::EditProfile { profile: None });
    assert_eq!(response, ControlResponse::Core(Response::Done));
    cx.run_until_parked();
    let view = workspace.update(cx, |workspace, cx| {
        workspace.ssh_page().map(|page| page.read(cx).view())
    });
    assert_eq!(view, Some(mimir_ui::ssh_page::SshView::Editor));
    // A profile the window does not know is said, and the editor stays.
    let response = ask(
        &workspace,
        cx,
        UiRequest::EditProfile {
            profile: Some("no-such-profile".into()),
        },
    );
    assert!(matches!(
        response,
        ControlResponse::Core(Response::Error {
            code: ErrorCode::Invalid,
            ..
        })
    ));

    show(&workspace, cx, TestPage::Vault);
    assert_eq!(panes_shown(&workspace, cx).page, "vault");
    show(&workspace, cx, TestPage::Settings);
    assert_eq!(panes_shown(&workspace, cx).page, "settings");
    show(&workspace, cx, TestPage::Panes);
    assert_eq!(panes_shown(&workspace, cx).page, "none");

    // The bar of public keys, as the pane menu opens it; not for a pane
    // that is not there.
    let response = ask(&workspace, cx, UiRequest::OpenKeyPicker { pane: PaneId(1) });
    assert_eq!(response, ControlResponse::Core(Response::Done));
    cx.run_until_parked();
    let picker = workspace.update(cx, |workspace, _| workspace.key_picker().map(|p| p.0));
    assert_eq!(picker, Some(PaneId(1)));
    let response = ask(&workspace, cx, UiRequest::OpenKeyPicker { pane: PaneId(9) });
    assert!(matches!(
        response,
        ControlResponse::Core(Response::Error {
            code: ErrorCode::UnknownPane,
            ..
        })
    ));
}

// Fails if `asked_as_a_client` in `src/test_interface.rs` no longer names
// one of the three requests about earlier sessions (take it out of the
// `matches!`): the test socket would get the user's list, with directories
// and what was typed, or start a session in a pane it can read (finding
// R5-M2).
#[test]
fn the_requests_about_earlier_sessions_are_not_asked_as_the_users() {
    use mimir_ui::test_interface::asked_as_a_client;

    let about_sessions = [
        Request::AgentSessions { profile: None },
        Request::AgentSessions {
            profile: Some("0123456789abcdef0123456789abcdef".to_owned()),
        },
        Request::TypeResume {
            pane: PaneId(1),
            project: "-home-u-proj".to_owned(),
            session: "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e".to_owned(),
            expected: None,
        },
        Request::IsolatedPaneRecords {},
    ];
    for request in &about_sessions {
        assert!(asked_as_a_client(request), "{request:?}");
    }
    // What the socket is for stays the user's.
    for request in [
        Request::ListPanes {},
        Request::Agents {},
        Request::ClosePane { pane: PaneId(1) },
    ] {
        assert!(!asked_as_a_client(&request), "{request:?}");
    }
}

