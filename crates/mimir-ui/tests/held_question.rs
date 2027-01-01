//! The question about a held call of an agent, in the bar of the window
//! (`docs/SPEC.md`, "Mimir fragt im eigenen Fenster: halten statt fragen",
//! "Was das Fenster zeigt, und was ein Ja deckt"): what the review of the
//! branch `w-ask` found there (M2, M3, M7).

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
        terminal: false,
        by_hand: false,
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

// No question of Mimir stops the app (`docs/SPEC.md`, "Keine Rückfrage von
// Mimir hält die App an"; the owner's word of 1 January 2027).

impl Core {
    /// How many times something was typed into a pane, and how many bytes.
    fn typed(&self) -> (usize, usize) {
        let requests = self.requests.borrow();
        let inputs = requests.iter().filter_map(|request| match request {
            Request::Input { bytes, .. } => Some(bytes.len()),
            _ => None,
        });
        inputs.fold((0, 0), |(times, bytes), more| (times + 1, bytes + more))
    }
}

impl Setup<'_> {
    /// What has the keyboard in the window.
    fn focused(&mut self) -> Option<gpui::FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// Types what a user types for a program in a pane, and says what of it
    /// reached the core as input for a pane.
    fn types_for_a_pane(&mut self) -> (usize, usize) {
        let before = self.core.typed();
        self.cx
            .simulate_keystrokes("l s space - l a enter y n escape");
        self.cx.run_until_parked();
        let after = self.core.typed();
        (after.0 - before.0, after.1 - before.1)
    }
}

/// The production change this fails for: a question taking the keyboard
/// from the pane that has it when it appears, or handing it elsewhere when
/// it ends or is hidden.
#[gpui::test]
fn a_question_takes_the_keyboard_from_nobody(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let before = setup.focused();
    setup.hold(held(1, "rm -rf build"));
    assert_eq!(setup.focused(), before, "it appeared");
    setup.hold(held(2, "rm -rf target"));
    assert_eq!(setup.focused(), before, "a second one");
    setup.click("ai-question-close");
    assert_eq!(setup.focused(), before, "one was hidden");
    for question in [1, 2] {
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                let over = Event::HeldCallOver {
                    question,
                    conflict: false,
                };
                workspace.handle_event(over, window, cx)
            });
        setup.cx.run_until_parked();
    }
    assert_eq!(setup.focused(), before, "they ended");
}

/// The production change this fails for: keys typed for a terminal being
/// taken by a question that stands (Enter, y, n and Escape among them), or
/// answering it: only the two chords and a click answer.
#[gpui::test]
fn what_is_typed_goes_to_the_pane_and_answers_nothing(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    // What the same keys do while no question stands. (Where the pane of
    // this test takes no keys at all, both are nothing, and the test says
    // only that nothing was answered.)
    let alone = setup.types_for_a_pane();
    setup.hold(held(1, "rm -rf build"));
    setup.hold(held(2, "rm -rf target"));
    setup.pass(ANSWER_REST);
    let beside_questions = setup.types_for_a_pane();
    assert_eq!(beside_questions, alone, "the pane got what it always gets");
    assert!(
        setup.core.answers().is_empty(),
        "a key for a terminal answered"
    );
    assert_eq!(setup.hidden(), 0);
    assert!(setup.question().contains("rm -rf build"), "it still stands");
    // Several that wait are one bar with a count, and no second bar.
    let bar = setup.cx.debug_bounds("ai-question-text").expect("the bar");
    let window = setup.cx.update(|window, _| window.viewport_size());
    assert!(
        bar.size.height < window.height * 0.5,
        "{bar:?} in {window:?}"
    );
}

/// The production change this fails for: a question in one window keeping
/// another window from being used, or standing there as well.
#[gpui::test]
fn a_question_in_one_window_leaves_another_window_alone(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.hold(held(1, "rm -rf build"));
    {
        let other_core = Rc::new(Core::default());
        let client: Rc<dyn CoreClient> = other_core.clone();
        let (other, other_cx) = setup
            .cx
            .add_window_view(|window, cx| Workspace::new(client, FirstPanes::Plain, window, cx));
        other_cx.run_until_parked();
        let asks = other.read_with(other_cx, |workspace, _| workspace.question());
        assert_eq!(asks, None, "the question is the first window's");
        other_cx.simulate_keystrokes("l s enter");
        other_cx.run_until_parked();
        assert!(other_core.answers().is_empty());
    }
    assert!(setup.question().contains("rm -rf build"));
    assert!(setup.core.answers().is_empty());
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

/// The production change this fails for: hiding a question and bringing it back
/// needing a pointer, or one of the two keys answering it.
#[gpui::test]
fn the_keys_hide_a_question_and_bring_it_back(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    for question in [1, 2] {
        setup.hold(held(question, "rm -rf build"));
    }
    setup.pass(ANSWER_REST);
    for hidden in [1, 2, 2] {
        setup.cx.simulate_keystrokes(mimir_ui::closing::CLOSE_KEYS);
        setup.cx.run_until_parked();
        assert_eq!(setup.hidden(), hidden);
    }
    // Only hidden ones are left: no key answers anything.
    setup.pass(ANSWER_REST);
    setup.yes_key();
    setup.cx.simulate_keystrokes("ctrl-shift-n");
    setup.cx.run_until_parked();
    let keys = workspace::SHOW_QUESTIONS_KEYS;
    setup.cx.simulate_keystrokes(keys);
    setup.cx.run_until_parked();
    assert_eq!(setup.hidden(), 0);
    assert!(setup.core.answers().is_empty());
    setup.pass(ANSWER_REST);
    setup.yes_key();
    assert_eq!(setup.core.answers(), [(1, true)]);
}

/// The production change this fails for: a long command taking the room of the
/// panes, or its end not being in reach any more for that.
#[gpui::test]
fn a_long_call_leaves_the_panes_half_of_the_window(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let long = format!("rm -rf {}", "build/part ".repeat(1200));
    setup.hold(held(1, &long));
    for (width, height) in [(640., 480.), (1200., 800.), (2560., 1400.)] {
        setup.cx.simulate_resize(size(px(width), px(height)));
        setup.cx.run_until_parked();
        let bar = setup.cx.debug_bounds("ai-question").expect("the bar");
        let most = workspace::question_most(height, 1.);
        assert!(f32::from(bar.size.height) <= most + 1., "{bar:?}");
        assert!(most <= (height / 2.).max(260.), "{height}: {most}");
    }
    setup.pass(ANSWER_REST);
    setup.yes_key();
    assert!(setup.core.answers().is_empty(), "the end was not in view");
    for _ in 0..40 {
        setup.pass(ANSWER_REST);
        setup.yes_key();
    }
    assert_eq!(setup.core.answers(), [(1, true)], "the key reads on");
}

/// A second dialog stands in the terminal, and the core cannot press the key
/// any more. The production change this fails for: the question going on to say
/// that it will; a second question for the same call; or a yes to the words of
/// before counting for the new ones.
#[gpui::test]
fn what_an_answer_does_in_the_terminal_is_said_as_it_is_now(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let mut call = held(1, "rm -rf build");
    call.terminal = true;
    setup.hold(call.clone());
    setup.hold(held(2, "rm -rf target"));
    setup.pass(ANSWER_REST);
    let before = setup.question();
    call.by_hand = true;
    setup.hold(call);
    let now = setup.question();
    assert!(now.contains("rm -rf build") && now != before, "{now}");
    setup.yes_key();
    assert!(setup.core.answers().is_empty(), "those words were not read");
    setup.pass(ANSWER_REST);
    setup.yes_key();
    setup.pass(ANSWER_REST);
    setup.yes_key();
    assert_eq!(setup.core.answers(), [(1, true), (2, true)]);
}

/// The production change this fails for: a question leaving the window because
/// two reports of its call do not fit together, without a word to the user.
#[gpui::test]
fn a_conflict_is_said_and_answers_nothing(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.hold(held(1, "rm -rf build"));
    let over = Event::HeldCallOver {
        question: 1,
        conflict: true,
    };
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_event(over, window, cx)
        });
    setup.cx.run_until_parked();
    let (asks, notice) = setup.workspace.read_with(setup.cx, |workspace, _| {
        (workspace.question(), workspace.notice().map(str::to_owned))
    });
    assert_eq!(asks, None);
    assert_eq!(notice, Some(mimir_ui::text("notice.held_conflict", "en")));
    assert!(setup.core.answers().is_empty());
}
