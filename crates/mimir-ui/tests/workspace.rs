//! The workspace: panes in splits, wired to the core. The core here is a
//! stand-in that records requests and answers at once; events are handed to
//! the workspace the way the real core's events are.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use gpui::{ClipboardItem, Entity, TestAppContext, VisualTestContext};
use mimir_proto::{ErrorCode, Event, Exit, PaneId, Request, Response};
use mimir_ui::client::CoreClient;
use mimir_ui::split::{Axis, Node};
use mimir_ui::workspace::{self, ClosePane, SplitDown, SplitRight, Workspace, WorkspaceEvent};

#[derive(Default)]
struct FakeCore {
    requests: RefCell<Vec<Request>>,
    panes_opened: Cell<u64>,
    paste_needs_confirmation: Cell<bool>,
    opening_fails: Cell<bool>,
}

impl FakeCore {
    /// The requests since the last call, without the resizes that every
    /// repaint may add.
    fn take(&self) -> Vec<Request> {
        self.requests
            .borrow_mut()
            .drain(..)
            .filter(|request| !matches!(request, Request::Resize { .. }))
            .collect()
    }
}

impl CoreClient for FakeCore {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        let response = match &request {
            Request::OpenPane { .. } if self.opening_fails.get() => Response::Error {
                code: ErrorCode::Spawn,
                message: "no such program".into(),
            },
            Request::OpenPane { .. } => {
                self.panes_opened.set(self.panes_opened.get() + 1);
                Response::PaneOpened {
                    pane: PaneId(self.panes_opened.get()),
                }
            }
            Request::Paste {
                confirmed: false, ..
            } if self.paste_needs_confirmation.get() => Response::PasteNeedsConfirmation,
            _ => Response::Done,
        };
        self.requests.borrow_mut().push(request);
        Box::pin(std::future::ready(response))
    }
}

struct Setup<'a> {
    core: Rc<FakeCore>,
    workspace: Entity<Workspace>,
    cx: &'a mut VisualTestContext,
}

impl Setup<'_> {
    fn event(&mut self, event: Event) {
        self.workspace.update_in(self.cx, |workspace, window, cx| {
            workspace.handle_event(event, window, cx)
        });
        self.cx.run_until_parked();
    }

    /// Lets the core announce the pane the workspace asked for last.
    fn announce(&mut self, pane: u64) {
        self.event(Event::PaneOpened {
            pane: PaneId(pane),
            columns: 80,
            rows: 24,
        });
    }

    fn shape(&mut self) -> String {
        fn shape(node: &Node<PaneId>) -> String {
            match node {
                Node::Pane(id) => id.to_string(),
                Node::Split { axis, children, .. } => {
                    let (open, close) = if *axis == Axis::Row {
                        ('[', ']')
                    } else {
                        ('{', '}')
                    };
                    let inner: Vec<String> = children.iter().map(shape).collect();
                    format!("{open}{}{close}", inner.join(" "))
                }
            }
        }
        self.workspace.read_with(self.cx, |workspace, _| {
            workspace.tree().root().map(shape).unwrap_or_default()
        })
    }

    fn active(&mut self) -> Option<PaneId> {
        self.workspace
            .read_with(self.cx, |workspace, _| workspace.active_pane())
    }

    fn row(&mut self, pane: u64, row: i32) -> String {
        self.workspace.read_with(self.cx, |workspace, cx| {
            let view = workspace.pane_view(PaneId(pane)).expect("the pane exists");
            view.read(cx).terminal().row_text(row)
        })
    }
}

/// A workspace whose first pane, pane 1, is open.
fn open(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open_without_pane(cx);
    setup.announce(1);
    setup.core.take();
    setup
}

fn open_without_pane(cx: &mut TestAppContext) -> Setup<'_> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let (workspace, cx) = cx.add_window_view(|_window, cx| Workspace::new(client, cx));
    cx.run_until_parked();
    Setup {
        core,
        workspace,
        cx,
    }
}

#[gpui::test]
fn a_new_workspace_asks_for_one_pane_with_the_users_shell(cx: &mut TestAppContext) {
    let setup = open_without_pane(cx);

    assert_eq!(
        setup.core.take(),
        [Request::OpenPane {
            command: None,
            directory: None,
            columns: 80,
            rows: 24,
        }]
    );
}

#[gpui::test]
fn an_announced_pane_is_shown_and_gets_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open_without_pane(cx);
    setup.core.take();

    setup.announce(1);

    assert_eq!(setup.shape(), "1");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("l s enter");
    assert_eq!(
        setup.core.take(),
        [
            Request::Input {
                pane: PaneId(1),
                bytes: b"l".to_vec()
            },
            Request::Input {
                pane: PaneId(1),
                bytes: b"s".to_vec()
            },
            Request::Input {
                pane: PaneId(1),
                bytes: b"\r".to_vec()
            },
        ]
    );
}

#[gpui::test]
fn the_pane_tells_the_core_how_many_cells_fit(cx: &mut TestAppContext) {
    let mut setup = open_without_pane(cx);
    setup.announce(1);

    let resize = setup
        .core
        .requests
        .borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            Request::Resize {
                pane,
                columns,
                rows,
                cell_width,
                cell_height,
            } => Some((*pane, *columns, *rows, *cell_width, *cell_height)),
            _ => None,
        })
        .expect("a resize request");

    let (pane, columns, rows, cell_width, cell_height) = resize;
    assert_eq!(pane, PaneId(1));
    assert!(columns > 100 && rows > 30, "{columns} by {rows}");
    assert!(cell_width > 0 && cell_height > 0);
}

#[gpui::test]
fn output_and_resizes_from_the_core_reach_the_pane(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"hello".to_vec(),
    });
    assert_eq!(setup.row(1, 0), "hello");

    setup.event(Event::Resized {
        pane: PaneId(1),
        columns: 100,
        rows: 30,
    });
    let size = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let terminal = workspace.pane_view(PaneId(1)).unwrap().read(cx).terminal();
        (terminal.columns(), terminal.screen_lines())
    });
    assert_eq!(size, (100, 30));
}

#[gpui::test]
fn events_for_a_pane_that_is_not_there_are_ignored(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    for event in [
        Event::Output {
            pane: PaneId(9),
            bytes: b"x".to_vec(),
        },
        Event::Resized {
            pane: PaneId(9),
            columns: 10,
            rows: 10,
        },
        Event::Title {
            pane: PaneId(9),
            title: Some("x".into()),
        },
        Event::Bell { pane: PaneId(9) },
        Event::PaneClosed { pane: PaneId(9) },
    ] {
        setup.event(event);
    }

    assert_eq!(setup.shape(), "1");
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn splitting_puts_a_new_pane_beside_or_below_the_active_one(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.cx.dispatch_action(SplitRight);
    assert!(matches!(setup.core.take()[..], [Request::OpenPane { .. }]));
    setup.announce(2);
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(setup.active(), Some(PaneId(2)), "the new pane is active");

    setup.cx.dispatch_action(SplitDown);
    setup.announce(3);
    assert_eq!(setup.shape(), "[1 {2 3}]");

    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take().last(),
        Some(&Request::Input {
            pane: PaneId(3),
            bytes: b"x".to_vec()
        })
    );
}

#[gpui::test]
fn the_split_keys_work_from_inside_a_pane(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-d");
    setup.announce(2);
    setup.cx.simulate_keystrokes("ctrl-shift-e");
    setup.announce(3);

    assert_eq!(setup.shape(), "[1 {2 3}]");
    let typed = setup
        .core
        .take()
        .iter()
        .any(|request| matches!(request, Request::Input { .. }));
    assert!(
        !typed,
        "the keys of the workspace are not input for the program"
    );
}

#[gpui::test]
fn a_pane_announced_before_its_request_is_answered_still_lands_in_its_place(
    cx: &mut TestAppContext,
) {
    // The announcement and the response travel on different paths; either
    // may come first. Here pane 2 is announced with no request made: it
    // goes to the default place, right of the active pane.
    let mut setup = open(cx);

    setup.announce(2);

    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn a_pane_whose_program_ended_is_closed(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.core.take();

    setup.event(Event::PaneExited {
        pane: PaneId(2),
        exit: Exit::Code(0),
    });
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(2) }]);
    assert_eq!(setup.shape(), "[1 2]", "it stays until the core confirms");

    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(setup.shape(), "1");
    assert_eq!(
        setup.active(),
        Some(PaneId(1)),
        "the keyboard goes to a neighbour"
    );
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn the_close_key_asks_the_core_to_close_the_active_pane(cx: &mut TestAppContext) {
    let setup = open(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-w");

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(1) }]);
    setup.cx.dispatch_action(ClosePane);
    assert_eq!(
        setup.core.take(),
        [Request::ClosePane { pane: PaneId(1) }],
        "asking twice is harmless"
    );
}

#[gpui::test]
fn the_workspace_says_when_its_last_pane_is_gone(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let empty = Rc::new(Cell::new(0));
    setup.cx.update(|_, cx| {
        let empty = empty.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            let WorkspaceEvent::Empty = event;
            empty.set(empty.get() + 1);
        })
        .detach();
    });

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(setup.shape(), "");
    assert_eq!(empty.get(), 1);
}

#[gpui::test]
fn pasting_goes_to_the_core_which_applies_the_rules(cx: &mut TestAppContext) {
    let setup = open(cx);
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));

    setup.cx.simulate_keystrokes("ctrl-shift-v");

    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: "one\ntwo".into(),
            confirmed: false,
        }]
    );
}

#[gpui::test]
fn a_paste_the_core_holds_back_is_sent_again_after_the_users_yes(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.core.paste_needs_confirmation.set(true);
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));
    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.core.take();
    let question = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            let view = workspace.pane_view(PaneId(1)).unwrap().read(cx);
            view.held_back_paste().map(str::to_owned)
        })
    };
    assert_eq!(question(&mut setup).as_deref(), Some("one\ntwo"));

    setup.cx.simulate_keystrokes("enter");

    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: "one\ntwo".into(),
            confirmed: true,
        }]
    );
    assert_eq!(question(&mut setup), None);
}

#[gpui::test]
fn a_pane_that_cannot_open_is_reported(cx: &mut TestAppContext) {
    let setup = open(cx);
    setup.core.opening_fails.set(true);
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .notice()
            .map(str::to_owned)),
        None
    );

    setup.cx.dispatch_action(SplitRight);
    setup.cx.run_until_parked();

    let notice = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("a notice");
    assert!(notice.contains("no such program"), "{notice}");
    assert!(setup.cx.debug_bounds("notice").is_some(), "and it is shown");
}

#[gpui::test]
fn the_title_of_a_program_is_kept(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });

    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .pane_title(PaneId(1))
            .map(str::to_owned)),
        Some("vim notes.txt".to_owned())
    );
}

#[gpui::test]
fn a_notice_stays_until_it_is_clicked_away(cx: &mut TestAppContext) {
    let setup = open(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.show_notice("something went wrong".into(), cx)
    });
    let notice = setup
        .cx
        .debug_bounds("notice")
        .expect("the notice is shown");

    setup.cx.simulate_keystrokes("x");
    assert!(
        setup.cx.debug_bounds("notice").is_some(),
        "typing leaves it"
    );

    setup
        .cx
        .simulate_click(notice.center(), gpui::Modifiers::none());

    assert!(setup.cx.debug_bounds("notice").is_none());
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .notice()
            .map(str::to_owned)),
        None
    );
}
