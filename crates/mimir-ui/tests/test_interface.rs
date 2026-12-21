//! The requests of the test interface that the window answers.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use gpui::{px, size, ClipboardItem, Entity, TestAppContext, VisualTestContext};
use mimir_proto::{
    AgentKind, AgentPart, AgentReport, AgentSession, AgentStamp, AgentState, AgentTurn,
    ControlResponse, ErrorCode, Event, PaneAgent, PaneId, Request, Response, Said, UiRequest,
    UiResponse,
};
use mimir_ui::client::CoreClient;
use mimir_ui::test_interface::answer;
use mimir_ui::workspace::{self, FirstPanes, Workspace};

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
