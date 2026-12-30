//! The inbox and the desktop notices, in a workspace without a window. The
//! core here is a stand-in that records requests and answers at once; what
//! the agents do is what it is told to say. Notices go to a stand-in that
//! records them: no test puts a notice on a real desktop.
//!
//! Things are found by the names the window gives them, never at fixed
//! pixel values. The tests run in English.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext};
use mimir_proto::ssh::SshProfile;
use mimir_proto::{
    AgentKind, AgentPart, AgentReport, AgentSession, AgentStamp, AgentState, AgentTurn, Event,
    HostSession, PaneAgent, PaneId, Request, Response, Said, VaultStatus, WaitsFor,
};
use mimir_ui::client::CoreClient;
use mimir_ui::desktop_notice::{DesktopNotice, DesktopNotifier};
use mimir_ui::inbox::{shown_exactly, InboxCall, InboxEntry, COMMAND_SHOWN};
use mimir_ui::sidebar::SidebarEvent;
use mimir_ui::workspace::{
    self, FirstPanes, FocusLeft, MinimizePane, SplitRight, ToggleAgentPanel, ToggleIsolation,
    Workspace,
};

/// The command the agent on the host wants to run.
const COMMAND: &str = "cargo test --workspace -- --nocapture";
/// The directory of the agent on the host.
const DIRECTORY: &str = "/home/dev/src/project";

#[derive(Default)]
struct FakeCore {
    requests: RefCell<Vec<Request>>,
    panes_opened: Cell<u64>,
    /// What the core says the agents of all panes do.
    states: RefCell<Vec<PaneAgent>>,
    /// The session the core finds in a pane, by the number of the pane.
    agents: RefCell<HashMap<u64, AgentReport>>,
}

impl FakeCore {
    /// The panes whose session was asked for since the last call.
    fn sessions_asked(&self) -> Vec<u64> {
        self.requests
            .borrow_mut()
            .drain(..)
            .filter_map(|request| match request {
                Request::Agent { pane, .. } => Some(pane.0),
                _ => None,
            })
            .collect()
    }
}

impl CoreClient for FakeCore {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        let response = match &request {
            Request::OpenPane { .. } | Request::OpenSshPane { .. } => {
                self.panes_opened.set(self.panes_opened.get() + 1);
                Response::PaneOpened {
                    pane: PaneId(self.panes_opened.get()),
                }
            }
            Request::Agents {} => Response::Agents {
                agents: self.states.borrow().clone(),
            },
            Request::Agent { pane, known } => {
                let agent = self.agents.borrow().get(&pane.0).cloned();
                let stamp = agent
                    .as_ref()
                    .and_then(|agent| agent.session.as_ref())
                    .map(|session| &session.stamp);
                // As the core does: a session in the state the asker knows
                // is not sent again.
                if known.is_some() && known.as_ref() == stamp {
                    Response::AgentUnchanged
                } else {
                    Response::Agent { agent }
                }
            }
            Request::ListSessionsOnHost { .. } => Response::SessionsOnHost {
                connected: true,
                sessions: Vec::new(),
            },
            Request::Vault {} => Response::Vault {
                status: VaultStatus::Locked,
                kept: Vec::new(),
                shell_settings: Vec::new(),
            },
            _ => Response::Done,
        };
        self.requests.borrow_mut().push(request);
        Box::pin(std::future::ready(response))
    }
}

/// Keeps every notice it is handed, in order.
#[derive(Default)]
struct Recorder {
    notices: RefCell<Vec<DesktopNotice>>,
}

impl DesktopNotifier for Recorder {
    fn show(&self, notice: &DesktopNotice) {
        self.notices.borrow_mut().push(notice.clone());
    }
}

struct Setup<'a> {
    core: Rc<FakeCore>,
    recorder: Rc<Recorder>,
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

    /// Opens a pane to the right of the active one; the new pane is active.
    fn split_right(&mut self, pane: u64) {
        self.cx.dispatch_action(SplitRight);
        self.announce(pane);
    }

    /// What the core says the agents do from now on.
    fn agents_do(&mut self, states: Vec<PaneAgent>) {
        *self.core.states.borrow_mut() = states;
    }

    /// Lets as much time pass as lies between two questions about all
    /// agents.
    fn a_round(&mut self) {
        self.cx
            .executor()
            .advance_clock(workspace::AGENTS_EVERY + Duration::from_millis(50));
        self.cx.run_until_parked();
    }

    fn active(&mut self) -> Option<PaneId> {
        self.workspace
            .read_with(self.cx, |workspace, _| workspace.active_pane())
    }

    fn inbox_shown(&mut self) -> bool {
        self.workspace
            .read_with(self.cx, |workspace, _| workspace.inbox_shown())
    }

    fn agent_panel_shown(&mut self) -> bool {
        self.workspace
            .read_with(self.cx, |workspace, _| workspace.agent_panel_shown())
    }

    fn entries(&mut self) -> Vec<InboxEntry> {
        self.workspace.read_with(self.cx, |workspace, cx| {
            workspace.inbox().read(cx).entries().to_vec()
        })
    }

    fn panes_in_inbox(&mut self) -> Vec<u64> {
        self.entries().iter().map(|entry| entry.pane.0).collect()
    }

    fn inbox_has_keyboard(&mut self) -> bool {
        let inbox = self
            .workspace
            .read_with(self.cx, |workspace, _| workspace.inbox().clone());
        self.cx
            .update(|window, cx| inbox.focus_handle(cx).is_focused(window))
    }

    /// Asks for the inbox as the lamp of the sidebar does, lit or not.
    fn ask_for_the_inbox(&mut self) {
        let sidebar = self
            .workspace
            .read_with(self.cx, |workspace, _| workspace.sidebar().clone());
        sidebar.update(self.cx, |_, cx| cx.emit(SidebarEvent::InboxRequested));
        self.cx.run_until_parked();
    }

    /// Whether the window shows something of this name.
    fn shows(&mut self, name: &str) -> bool {
        // `debug_bounds` wants a name that lives as long as the program.
        let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
        self.cx.debug_bounds(name).is_some()
    }

    /// Clicks the middle of what the window shows under this name.
    fn click(&mut self, name: &str) {
        let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
        let place = self
            .cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("the window shows no {name}"));
        self.cx.simulate_click(place.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn notices(&mut self) -> Vec<DesktopNotice> {
        self.recorder.notices.borrow_mut().drain(..).collect()
    }

    /// Makes the window the active one, as the window system does when
    /// the user works in it.
    fn activate_window(&mut self) {
        self.cx.update(|window, _| window.activate_window());
        self.cx.run_until_parked();
        assert!(
            self.cx.update(|window, _| window.is_window_active()),
            "the window is the active one"
        );
    }

    /// Makes sure the window is not the active one: the user works in
    /// another window, and no pane is in front.
    fn deactivate_window(&mut self) {
        self.cx.deactivate_window();
        assert!(
            !self.cx.update(|window, _| window.is_window_active()),
            "the window is not the active one"
        );
    }
}

/// A workspace whose first pane, pane 1, is open, with a recording
/// notifier, while the core says this about the agents from its first
/// answer on.
fn open_with(cx: &mut TestAppContext, states: Vec<PaneAgent>) -> Setup<'_> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    *core.states.borrow_mut() = states;
    let recorder = Rc::new(Recorder::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let notifier: Rc<dyn DesktopNotifier> = recorder.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(client, FirstPanes::Plain, window, cx);
        workspace.set_notifier(notifier);
        workspace
    });
    cx.run_until_parked();
    let mut setup = Setup {
        core,
        recorder,
        workspace,
        cx,
    };
    setup.announce(1);
    setup
}

fn open(cx: &mut TestAppContext) -> Setup<'_> {
    open_with(cx, Vec::new())
}

/// Panes 1 and 2 on this machine; pane 2 has the keyboard.
fn open_two(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open(cx);
    setup.split_right(2);
    setup
}

/// Panes 1, 2 and 3 on this machine; pane 3 has the keyboard.
fn open_three(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open_two(cx);
    setup.split_right(3);
    setup
}

fn build_box() -> SshProfile {
    SshProfile {
        id: "000000000000000000000000000000aa".to_owned(),
        name: "Build box".to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        ..SshProfile::default()
    }
}

/// Pane 1 on this machine, and pane 2 on the build box, in a session an
/// earlier run left there. Pane 2 has the keyboard.
fn open_with_host(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open(cx);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.reopen_host_sessions(
                vec![HostSession {
                    profile: build_box().id,
                    session: "mimir-00000000-0123456789ab".to_owned(),
                }],
                vec![build_box()],
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    setup.announce(2);
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup
}

fn pane_agent(pane: u64, state: AgentState) -> PaneAgent {
    PaneAgent {
        pane: PaneId(pane),
        kind: AgentKind::ClaudeCode,
        directory: Some(DIRECTORY.to_owned()),
        state,
        running: None,
        from_hooks: false,
        subagents: 0,
        waits_for: None,
    }
}

/// A session in which the agent read a file and then asked to run a
/// command, and waits.
fn waiting_session(command: &str) -> AgentReport {
    AgentReport {
        kind: AgentKind::ClaudeCode,
        directory: Some(DIRECTORY.to_owned()),
        session: Some(AgentSession {
            stamp: AgentStamp {
                file: "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl".to_owned(),
                size: 4711,
                modified_ms: 4712,
            },
            state: AgentState::Waiting,
            turns: vec![
                AgentTurn {
                    from_user: true,
                    time_ms: None,
                    parts: vec![AgentPart::Text {
                        text: Said::new("run the tests".to_owned()),
                    }],
                },
                AgentTurn {
                    from_user: false,
                    time_ms: None,
                    parts: vec![
                        AgentPart::Tool {
                            name: "Read".to_owned(),
                            on: Said::new("Cargo.toml".to_owned()),
                        },
                        AgentPart::Text {
                            text: Said::new("I will run the tests now.".to_owned()),
                        },
                        AgentPart::Tool {
                            name: "Bash".to_owned(),
                            on: Said::new(command.to_owned()),
                        },
                    ],
                },
            ],
            damaged: 0,
        }),
    }
}

// The inbox.

#[gpui::test]
fn the_lit_lamp_opens_the_inbox_with_the_keyboard_in_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.agents_do(vec![pane_agent(1, AgentState::Waiting)]);
    setup.a_round();
    assert!(!setup.inbox_shown());

    setup.click("sidebar-lamp");

    assert!(setup.inbox_shown());
    assert!(setup.shows("inbox"));
    assert!(setup.inbox_has_keyboard());
    assert_eq!(setup.panes_in_inbox(), [1]);
}

#[gpui::test]
fn with_nobody_waiting_the_inbox_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.ask_for_the_inbox();

    assert!(setup.inbox_shown());
    assert!(setup.entries().is_empty());
    assert!(setup.shows("inbox-empty"));

    // Someone waits, and then no more: the inbox follows both times.
    setup.agents_do(vec![pane_agent(1, AgentState::Waiting)]);
    setup.a_round();
    assert_eq!(setup.panes_in_inbox(), [1]);
    assert!(!setup.shows("inbox-empty"));
    setup.agents_do(vec![pane_agent(1, AgentState::Working)]);
    setup.a_round();
    assert!(setup.entries().is_empty());
    assert!(setup.shows("inbox-empty"));
}

#[gpui::test]
fn an_agent_waiting_on_a_host_is_in_the_inbox_within_three_seconds(cx: &mut TestAppContext) {
    let mut setup = open_with_host(cx);
    setup.ask_for_the_inbox();
    assert!(setup.entries().is_empty());

    // The agent on the host asks for something now.
    setup
        .core
        .agents
        .borrow_mut()
        .insert(2, waiting_session(COMMAND));
    setup.agents_do(vec![pane_agent(2, AgentState::Waiting)]);
    let step = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    while setup.entries().is_empty() {
        assert!(
            waited <= Duration::from_secs(3),
            "nothing in the inbox after {waited:?}"
        );
        setup.cx.executor().advance_clock(step);
        setup.cx.run_until_parked();
        waited += step;
    }
    assert!(waited <= Duration::from_secs(3), "{waited:?}");

    // The entry names agent, host, directory, tool and the exact command.
    assert_eq!(
        setup.entries(),
        [InboxEntry {
            pane: PaneId(2),
            agent: "Claude Code".to_owned(),
            host: "Build box".to_owned(),
            directory: Some(DIRECTORY.to_owned()),
            call: InboxCall::Tool {
                name: "Bash".to_owned(),
                on: COMMAND.to_owned(),
            },
            check: None,
        }]
    );
    for name in [
        "inbox-entry-2",
        "inbox-agent-2",
        "inbox-host-2",
        "inbox-directory-2",
        "inbox-tool-2",
        "inbox-command-2",
    ] {
        assert!(setup.shows(name), "the inbox shows no {name}");
    }
}

#[gpui::test]
fn an_agent_on_this_machine_is_named_with_this_machine(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.agents_do(vec![pane_agent(1, AgentState::Waiting)]);
    setup.a_round();

    setup.ask_for_the_inbox();

    let entries = setup.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].host, "This machine");
    // The core has no session for pane 1: no call is made up.
    assert_eq!(entries[0].call, InboxCall::Unknown);
}

#[gpui::test]
fn an_isolated_pane_shows_that_its_agent_waits_but_not_what_it_ran(cx: &mut TestAppContext) {
    let mut setup = open_with_host(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    setup
        .core
        .agents
        .borrow_mut()
        .insert(2, waiting_session(COMMAND));
    setup.agents_do(vec![pane_agent(2, AgentState::Waiting)]);
    setup.a_round();
    setup.core.sessions_asked();

    setup.ask_for_the_inbox();
    setup
        .cx
        .executor()
        .advance_clock(workspace::AGENT_EVERY + Duration::from_millis(50));
    setup.cx.run_until_parked();

    let entries = setup.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].agent, "Claude Code");
    assert_eq!(entries[0].host, "Build box");
    assert_eq!(entries[0].call, InboxCall::Isolated);
    assert!(setup.shows("inbox-isolated-2"));
    assert!(!setup.shows("inbox-command-2"));
    assert!(!setup.shows("inbox-tool-2"));
    // Its session is not even asked for.
    assert_eq!(setup.core.sessions_asked(), Vec::<u64>::new());
}

#[gpui::test]
fn isolating_a_pane_takes_its_command_out_of_the_inbox(cx: &mut TestAppContext) {
    let mut setup = open_with_host(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(2, waiting_session(COMMAND));
    setup.agents_do(vec![pane_agent(2, AgentState::Waiting)]);
    setup.a_round();
    setup.ask_for_the_inbox();
    assert!(matches!(setup.entries()[0].call, InboxCall::Tool { .. }));

    // Pane 2 still has the keyboard behind the inbox; the key isolates it.
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            let pane = workspace.pane_view(PaneId(2)).expect("pane 2").clone();
            pane.focus_handle(cx).focus(window, cx);
        });
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();

    assert_eq!(setup.entries()[0].call, InboxCall::Isolated);
    assert!(!setup.shows("inbox-command-2"));
}

#[gpui::test]
fn the_inbox_lists_the_longest_wait_first(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    setup.agents_do(vec![pane_agent(3, AgentState::Waiting)]);
    setup.a_round();
    setup.agents_do(vec![
        pane_agent(1, AgentState::Waiting),
        pane_agent(3, AgentState::Waiting),
    ]);
    setup.a_round();

    setup.ask_for_the_inbox();

    assert_eq!(setup.panes_in_inbox(), [3, 1]);
}

#[gpui::test]
fn a_click_on_an_entry_gives_its_pane_the_keyboard_and_shows_its_agent(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, waiting_session(COMMAND));
    setup.agents_do(vec![pane_agent(1, AgentState::Waiting)]);
    setup.a_round();
    setup.ask_for_the_inbox();
    assert_eq!(setup.active(), Some(PaneId(2)));

    setup.click("inbox-entry-1");

    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(!setup.inbox_shown());
    assert!(setup.agent_panel_shown());
    let (out_for_1, shows_agent) = setup.workspace.read_with(setup.cx, |workspace, cx| {
        (
            workspace.agent_panel_out_for(PaneId(1)),
            workspace.agent_panel().read(cx).content().is_some(),
        )
    });
    assert!(out_for_1);
    assert!(shows_agent, "the panel shows the agent of pane 1");
}

#[gpui::test]
fn the_arrow_keys_and_enter_choose_an_entry(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    setup.agents_do(vec![pane_agent(3, AgentState::Waiting)]);
    setup.a_round();
    setup.agents_do(vec![
        pane_agent(1, AgentState::Waiting),
        pane_agent(3, AgentState::Waiting),
    ]);
    setup.a_round();
    setup.click("sidebar-lamp");
    assert!(setup.inbox_has_keyboard());
    let cursor = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.inbox().read(cx).cursor()
        })
    };
    // The keyboard starts on the longest wait.
    assert_eq!(cursor(&mut setup), Some(PaneId(3)));

    setup.cx.simulate_keystrokes("down");
    assert_eq!(cursor(&mut setup), Some(PaneId(1)));
    // There is nothing below the last entry.
    setup.cx.simulate_keystrokes("down");
    assert_eq!(cursor(&mut setup), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("up down");
    assert_eq!(cursor(&mut setup), Some(PaneId(1)));

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(!setup.inbox_shown());
    assert!(setup.agent_panel_shown());
}

#[gpui::test]
fn choosing_the_entry_of_a_minimised_pane_brings_the_pane_back(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(FocusLeft);
    setup.cx.run_until_parked();
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.dispatch_action(MinimizePane);
    setup.cx.run_until_parked();
    let minimised = |setup: &mut Setup| {
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.minimized_panes())
    };
    assert_eq!(minimised(&mut setup), [PaneId(1)]);
    setup.agents_do(vec![pane_agent(1, AgentState::Waiting)]);
    setup.a_round();
    setup.ask_for_the_inbox();

    setup.click("inbox-entry-1");

    assert!(minimised(&mut setup).is_empty());
    assert_eq!(setup.active(), Some(PaneId(1)));
}

#[gpui::test]
fn the_key_of_the_agent_panel_brings_the_agent_back_and_escape_closes_the_inbox(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.agents_do(vec![pane_agent(1, AgentState::Waiting)]);
    setup.a_round();
    setup.ask_for_the_inbox();
    assert!(setup.inbox_shown());

    setup.cx.dispatch_action(ToggleAgentPanel);
    setup.cx.run_until_parked();

    assert!(!setup.inbox_shown());
    assert!(setup.agent_panel_shown());
    assert!(setup.shows("agent-panel"));
    assert!(!setup.shows("inbox"));

    // Back to the inbox, and Escape in it takes the side away.
    setup.ask_for_the_inbox();
    assert!(setup.inbox_has_keyboard());
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert!(!setup.inbox_shown());
    assert!(!setup.agent_panel_shown());
}

#[test]
fn a_command_is_shown_whole_with_what_does_not_show_made_visible() {
    assert_eq!(shown_exactly(COMMAND), COMMAND);
    // A line break stays one; a character without width is written as its
    // code, so that nothing hides in the command.
    assert_eq!(shown_exactly("ls\nrm -rf /"), "ls\nrm -rf /");
    assert_eq!(shown_exactly("echo\u{200b}hi"), "echo\\u{200b}hi");
    // A control character is written as the confirmation writes it: one
    // way (`visible_text`) for every place where the user decides.
    assert_eq!(shown_exactly("a\u{1b}[2Jb"), "a^[[2Jb");
    // A command too long for a list says how much is left out.
    let long = "x".repeat(COMMAND_SHOWN + 10);
    let shown = shown_exactly(&long);
    assert!(shown.starts_with(&"x".repeat(COMMAND_SHOWN)));
    assert!(shown.ends_with("(10 more bytes not shown)"), "{shown}");
}

#[test]
fn printing_an_entry_shows_nothing_of_the_command() {
    let call = InboxCall::Tool {
        name: "Bash".to_owned(),
        on: "printenv AWS_SECRET_ACCESS_KEY".to_owned(),
    };
    let printed = format!("{call:?}");
    assert!(!printed.contains("printenv"), "{printed}");
    assert!(printed.contains("Bash"), "{printed}");
}

// Desktop notices.

#[gpui::test]
fn an_agent_that_begins_to_wait_or_finishes_behind_the_front_gets_one_notice(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.activate_window();
    setup.agents_do(vec![pane_agent(1, AgentState::Working)]);
    setup.a_round();
    assert_eq!(setup.notices(), []);

    // Pane 2 has the keyboard; pane 1 is not in front.
    setup.agents_do(vec![pane_agent(1, AgentState::Waiting)]);
    setup.a_round();
    assert_eq!(
        setup.notices(),
        [DesktopNotice {
            summary: "Claude Code waits for you".to_owned(),
            body: "this machine, pane 1 in the sidebar".to_owned(),
        }]
    );
    // Once per change: nothing more while it waits on.
    setup.a_round();
    setup.a_round();
    assert_eq!(setup.notices(), []);

    setup.agents_do(vec![pane_agent(1, AgentState::Working)]);
    setup.a_round();
    assert_eq!(setup.notices(), []);
    setup.agents_do(vec![pane_agent(1, AgentState::Done)]);
    setup.a_round();
    // "Done" has to hold for one more answer of the core.
    assert_eq!(setup.notices(), []);
    setup.a_round();
    assert_eq!(
        setup.notices(),
        [DesktopNotice {
            summary: "Claude Code is done".to_owned(),
            body: "this machine, pane 1 in the sidebar".to_owned(),
        }]
    );
    setup.a_round();
    assert_eq!(setup.notices(), []);
}

#[gpui::test]
fn the_pane_in_front_gets_no_notice(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.activate_window();
    setup.agents_do(vec![pane_agent(2, AgentState::Working)]);
    setup.a_round();

    setup.agents_do(vec![pane_agent(2, AgentState::Waiting)]);
    setup.a_round();
    setup.agents_do(vec![pane_agent(2, AgentState::Done)]);
    setup.a_round();

    assert_eq!(setup.notices(), []);
}

#[gpui::test]
fn the_active_pane_of_a_window_that_is_not_active_is_not_in_front(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.activate_window();
    setup.agents_do(vec![pane_agent(2, AgentState::Working)]);
    setup.a_round();

    setup.deactivate_window();
    setup.agents_do(vec![pane_agent(2, AgentState::Waiting)]);
    setup.a_round();

    let notices = setup.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].body, "this machine, pane 2 in the sidebar");
}

#[gpui::test]
fn the_active_pane_behind_a_page_is_not_in_front(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.activate_window();
    setup.agents_do(vec![pane_agent(2, AgentState::Working)]);
    setup.a_round();
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());
    sidebar.update(setup.cx, |_, cx| cx.emit(SidebarEvent::SettingsRequested));
    setup.cx.run_until_parked();

    setup.agents_do(vec![pane_agent(2, AgentState::Waiting)]);
    setup.a_round();

    assert_eq!(setup.notices().len(), 1);
}

#[gpui::test]
fn an_isolated_pane_gets_no_notice(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(FocusLeft);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let isolated = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.isolated_panes());
    assert_eq!(isolated, [PaneId(1)]);
    // Pane 1 is not in front: the window is not the active one.
    setup.deactivate_window();
    setup.agents_do(vec![pane_agent(1, AgentState::Working)]);
    setup.a_round();

    setup.agents_do(vec![pane_agent(1, AgentState::Waiting)]);
    setup.a_round();
    setup.agents_do(vec![pane_agent(1, AgentState::Done)]);
    setup.a_round();

    assert_eq!(setup.notices(), []);
}

#[gpui::test]
fn the_first_answer_of_a_run_gives_no_notice(cx: &mut TestAppContext) {
    let mut setup = open_with(
        cx,
        vec![
            pane_agent(1, AgentState::Waiting),
            pane_agent(2, AgentState::Done),
        ],
    );
    setup.split_right(2);
    setup.a_round();
    setup.a_round();

    assert_eq!(setup.notices(), []);
}

#[gpui::test]
fn an_agent_that_is_new_and_done_gets_no_notice_but_one_that_is_new_and_waits_does(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.deactivate_window();
    setup.a_round();

    setup.agents_do(vec![pane_agent(1, AgentState::Done)]);
    setup.a_round();
    assert_eq!(setup.notices(), []);

    setup.agents_do(vec![
        pane_agent(1, AgentState::Done),
        pane_agent(2, AgentState::Waiting),
    ]);
    setup.a_round();
    let notices = setup.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].body, "this machine, pane 2 in the sidebar");
}

#[gpui::test]
fn a_notice_names_the_host_and_nothing_of_the_pane_or_the_directory(cx: &mut TestAppContext) {
    const TITLE_MARKER: &str = "TITLE-MARKER-6b1f";
    const DIRECTORY_MARKER: &str = "DIRECTORY-MARKER-93ac";
    let mut setup = open_with_host(cx);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some(format!("vim {TITLE_MARKER}")),
    });
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some(format!("claude {TITLE_MARKER}")),
    });
    let at_the_marker = |pane: u64, state: AgentState| PaneAgent {
        directory: Some(format!("/home/dev/{DIRECTORY_MARKER}")),
        ..pane_agent(pane, state)
    };
    // Neither pane is in front: the window is not the active one.
    setup.deactivate_window();
    setup.agents_do(vec![
        at_the_marker(1, AgentState::Working),
        at_the_marker(2, AgentState::Working),
    ]);
    setup.a_round();

    setup.agents_do(vec![
        at_the_marker(1, AgentState::Done),
        at_the_marker(2, AgentState::Waiting),
    ]);
    setup.a_round();
    // "Waits" is told at once, "done" once it has held for a round.
    setup.a_round();

    let notices = setup.notices();
    assert_eq!(
        notices,
        [
            DesktopNotice {
                summary: "Claude Code waits for you".to_owned(),
                body: "Build box, pane 2 in the sidebar".to_owned(),
            },
            DesktopNotice {
                summary: "Claude Code is done".to_owned(),
                body: "this machine, pane 1 in the sidebar".to_owned(),
            },
        ]
    );
    for notice in &notices {
        for text in [&notice.summary, &notice.body] {
            assert!(!text.contains(TITLE_MARKER), "{text}");
            assert!(!text.contains(DIRECTORY_MARKER), "{text}");
        }
    }
}

// A manager that waits for its subagents.

/// A manager in this pane whose turn ended while this many subagents run.
fn manager_waiting(pane: u64, subagents: u32) -> PaneAgent {
    PaneAgent {
        from_hooks: true,
        subagents,
        waits_for: Some(WaitsFor::Subagents),
        ..pane_agent(pane, AgentState::Working)
    }
}

#[gpui::test]
fn a_manager_that_waits_for_its_subagents_is_not_in_the_inbox_and_lights_no_lamp(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.agents_do(vec![
        manager_waiting(1, 3),
        pane_agent(2, AgentState::Waiting),
    ]);
    setup.a_round();
    setup.ask_for_the_inbox();

    // Only the agent that waits for the user is in the inbox and counted
    // by the lamp.
    assert_eq!(setup.panes_in_inbox(), [2]);
    let waiting = setup.workspace.read_with(setup.cx, |workspace, cx| {
        mimir_ui::sidebar::waiting_count(workspace.sidebar().read(cx).overview())
    });
    assert_eq!(waiting, 1);
    // Its row says what it waits for.
    let row = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .sidebar()
            .read(cx)
            .overview()
            .hosts
            .iter()
            .flat_map(|host| &host.directories)
            .flat_map(|directory| &directory.rows)
            .find(|row| row.pane == PaneId(1))
            .cloned()
            .expect("the row of pane 1")
    });
    assert_eq!(row.state, Some(mimir_ui::theme::AgentState::Working));
    assert_eq!(
        row.manager,
        mimir_ui::sidebar::Manager {
            subagents: 3,
            waits_for: Some(WaitsFor::Subagents),
        }
    );
    assert_eq!(
        row.manager.words().as_deref(),
        Some("waits for 3 subagents")
    );
}

#[gpui::test]
fn a_manager_that_waits_for_its_subagents_gets_no_notice_that_it_is_done(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.activate_window();
    setup.agents_do(vec![pane_agent(1, AgentState::Working)]);
    setup.a_round();
    assert_eq!(setup.notices(), []);

    // Pane 2 has the keyboard; pane 1 is not in front. Its turn ends while
    // its subagents run, and they end one by one.
    for subagents in [3, 2, 1] {
        setup.agents_do(vec![manager_waiting(1, subagents)]);
        setup.a_round();
        assert_eq!(setup.notices(), [], "{subagents}");
    }
    // The last one is over: now it is done, and told once that has held.
    setup.agents_do(vec![pane_agent(1, AgentState::Done)]);
    setup.a_round();
    assert_eq!(setup.notices(), []);
    setup.a_round();
    assert_eq!(
        setup.notices(),
        [DesktopNotice {
            summary: "Claude Code is done".to_owned(),
            body: "this machine, pane 1 in the sidebar".to_owned(),
        }]
    );
}

#[gpui::test]
fn the_agent_panel_says_what_the_manager_of_its_pane_waits_for(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.agents_do(vec![manager_waiting(2, 4)]);
    setup.a_round();
    // Pane 2 has the keyboard; the panel comes for it.
    setup.cx.dispatch_action(ToggleAgentPanel);
    setup.cx.run_until_parked();
    setup.a_round();
    let manager = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.agent_panel().read(cx).manager()
    });
    assert_eq!(
        manager,
        mimir_ui::sidebar::Manager {
            subagents: 4,
            waits_for: Some(WaitsFor::Subagents),
        }
    );
    // Its subagents are over: the panel says so with the next round.
    setup.agents_do(vec![pane_agent(2, AgentState::Done)]);
    setup.a_round();
    let manager = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.agent_panel().read(cx).manager()
    });
    assert_eq!(manager, mimir_ui::sidebar::Manager::default());
}
