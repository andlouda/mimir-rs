//! The question about a held call of an agent, in the bar of the window
//! (`docs/SPEC.md`, "Mimir fragt im eigenen Fenster: halten statt fragen",
//! "Was das Fenster zeigt, und was ein Ja deckt"): what the review of the
//! branch `w-ask` found there (M2, M3, M7).
//!
//! Written without having been run (`W-ASK-NOTES.txt`).

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::Duration;

use gpui::{px, size, Modifiers, TestAppContext, VisualTestContext};
use mimir_proto::{Event, HeldCall, HeldOutcome, PaneId, Request, Response, Said};
use mimir_ui::client::CoreClient;
use mimir_ui::desktop_notice::{DesktopNotice, DesktopNotifier};
use mimir_ui::workspace::{self, FirstPanes, Workspace, ANSWER_REST};

/// How long a held call stands, as the core says it.
const PATIENCE: Duration = Duration::from_secs(300);

/// A core that opens every pane it is asked for, takes every answer to a
/// held call, and keeps what it was asked.
#[derive(Default)]
struct Core {
    requests: RefCell<Vec<Request>>,
}

impl Core {
    /// The answers to held calls that arrived: the question and the word.
    fn answers(&self) -> Vec<(u64, bool)> {
        self.requests
            .borrow()
            .iter()
            .filter_map(|request| match request {
                Request::AnswerHeld { question, yes, .. } => Some((*question, *yes)),
                _ => None,
            })
            .collect()
    }
}

impl CoreClient for Core {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        let response = match &request {
            Request::OpenPane { .. } => Response::PaneOpened { pane: PaneId(1) },
            Request::AnswerHeld { .. } => Response::HeldAnswered {
                outcome: HeldOutcome::Answered,
            },
            _ => Response::Done,
        };
        self.requests.borrow_mut().push(request);
        Box::pin(std::future::ready(response))
    }
}

/// Shows nothing on any desktop.
struct Quiet;

impl DesktopNotifier for Quiet {
    fn show(&self, _notice: &DesktopNotice) {}
}

struct Setup<'a> {
    workspace: gpui::Entity<Workspace>,
    core: Rc<Core>,
    cx: &'a mut VisualTestContext,
}

impl Setup<'_> {
    /// The core says that it holds this call.
    fn hold(&mut self, call: HeldCall) {
        self.workspace.update_in(self.cx, |workspace, window, cx| {
            workspace.handle_event(Event::CallHeld { call }, window, cx)
        });
        self.cx.run_until_parked();
    }

    fn pass(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    fn click(&mut self, name: &'static str) {
        let place = self
            .cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("{name} was not painted"))
            .center();
        self.cx.simulate_click(place, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn yes_key(&mut self) {
        self.cx.simulate_keystrokes("ctrl-shift-y");
        self.cx.run_until_parked();
    }

    fn left(&mut self) -> Option<Duration> {
        self.workspace
            .read_with(self.cx, |workspace, cx| workspace.question_left(cx))
    }

    fn question(&mut self) -> String {
        self.workspace
            .read_with(self.cx, |workspace, _| workspace.question())
            .expect("the window asks")
    }

    fn hidden(&mut self) -> usize {
        self.workspace
            .read_with(self.cx, |workspace, _| workspace.hidden_questions())
    }
}

/// A window wide enough that a short question fits whole, before a user who
/// looks at it.
fn open(cx: &mut TestAppContext) -> Setup<'_> {
    cx.update(workspace::init);
    let core = Rc::new(Core::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let notifier: Rc<dyn DesktopNotifier> = Rc::new(Quiet);
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(client, FirstPanes::Plain, window, cx);
        workspace.set_notifier(notifier);
        workspace
    });
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.run_until_parked();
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
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    Setup {
        workspace,
        core,
        cx,
    }
}

/// A held `rm` in pane 1, with all of its time left.
fn held(question: u64, command: &str) -> HeldCall {
    HeldCall {
        question,
        pane: PaneId(1),
        tool: "Bash".to_owned(),
        what: Said::new(command.to_owned()),
        cut: false,
        rule: "rm".to_owned(),
        only_user: false,
        left_ms: u64::try_from(PATIENCE.as_millis()).unwrap(),
        directory: Some(Said::new("/home/dev/project".to_owned())),
        more: Vec::new(),
    }
}

/// The production change this fails for: a question that takes the front
/// after it was hidden and shown again counting as rested and read, so that
/// the key held down for the one before it, or a second press, says yes to
/// it as well (finding M2 of the review of `w-ask`).
#[gpui::test]
fn a_key_held_down_never_answers_the_next_question(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.hold(held(1, "rm -rf build"));
    setup.hold(held(2, "rm -rf target"));
    setup.pass(ANSWER_REST);

    // Both are hidden, the first one first, and brought back.
    setup.click("ai-question-close");
    setup.pass(ANSWER_REST);
    setup.click("ai-question-close");
    assert_eq!(setup.hidden(), 2);
    assert!(setup.core.answers().is_empty(), "hiding answers nothing");
    setup.click("ai-question-show");
    assert_eq!(setup.hidden(), 0);

    // Brought back, nothing counts at once.
    setup.yes_key();
    assert!(setup.core.answers().is_empty(), "it has not rested");

    // The user reads the first and says yes; the key stays down.
    setup.pass(ANSWER_REST);
    setup.yes_key();
    assert_eq!(setup.core.answers(), [(1, true)]);
    for _ in 0..10 {
        setup.yes_key();
        setup.pass(Duration::from_millis(30));
    }
    assert_eq!(
        setup.core.answers(),
        [(1, true)],
        "the held key said yes to the next question"
    );

    // Let go, and pressed again: at most one press goes on in the text.
    for _ in 0..2 {
        setup.pass(ANSWER_REST);
        setup.yes_key();
    }
    assert_eq!(setup.core.answers(), [(1, true), (2, true)]);
}

/// The production change this fails for: the time left of a held call being
/// counted from the moment it takes the front of the bar, and not from the
/// moment the core took it (finding M7 of the review of `w-ask`).
#[gpui::test]
fn the_time_left_of_a_held_call_does_not_wait_for_its_turn(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.hold(held(1, "rm -rf build"));
    setup.hold(held(2, "rm -rf target"));
    let waited = Duration::from_secs(240);
    setup.pass(waited);
    assert!(setup.left().unwrap() <= PATIENCE - waited);

    // The first one goes behind; the second has waited as long.
    setup.click("ai-question-close");
    assert!(setup.question().contains("rm -rf target"));
    let left = setup.left().unwrap();
    assert!(left <= PATIENCE - waited, "{left:?}");
    assert!(left > Duration::from_secs(30), "{left:?}");
}

/// The production change this fails for: the held call of an isolated pane
/// not being put to the user in the window, or its answer not going to the
/// core (the owner's decision of 1 January 2027, finding M1 of the review of
/// `w-ask`: "Du wirst gefragt, KI nie").
#[gpui::test]
fn the_question_of_an_isolated_pane_stands_in_the_window(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.isolate_pane(PaneId(1), cx);
    });
    setup.cx.run_until_parked();
    let isolated = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.isolated_panes());
    assert_eq!(isolated, [PaneId(1)]);
    let mut call = held(1, "rm -rf build");
    call.only_user = true;
    setup.hold(call);
    assert!(setup.question().contains("rm -rf build"));
    setup.pass(ANSWER_REST);
    setup.yes_key();
    assert_eq!(setup.core.answers(), [(1, true)]);
}

/// The production change this fails for: the question not saying where the
/// call runs, or not naming the fields of the call that nobody sees and a
/// yes covers all the same (finding M3 of the review of `w-ask`).
#[gpui::test]
fn the_question_says_everything_a_yes_covers(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let mut call = held(1, "rm -rf build");
    call.more = vec![
        "dangerouslyDisableSandbox".to_owned(),
        "run_in_background".to_owned(),
    ];
    call.only_user = true;
    setup.hold(call);
    let question = setup.question();
    assert!(question.contains("rm -rf build"), "{question}");
    assert!(question.contains("/home/dev/project"), "{question}");
    assert!(question.contains("dangerouslyDisableSandbox"), "{question}");
    assert!(question.contains("run_in_background"), "{question}");
}
