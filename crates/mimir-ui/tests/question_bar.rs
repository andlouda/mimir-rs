//! The question before a call of the highest level (docs/SPEC.md,
//! "Rückbestätigung"): the user can always read the whole question before
//! an answer, in a small window and at a large text size. The answers lie
//! wholly in the window, below the text and never over it, and the text
//! scrolls to its last character and back to its first.
//!
//! Where things are comes from where the window says they are, never from
//! fixed pixel values.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    point, px, size, Bounds, Entity, Pixels, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext,
};
use mimir_core::access::{
    Check, ClientInfo, Confirmation, Offer, Role, Shown, Verdict, CONFIRM_PATIENCE,
};
use mimir_proto::control::Tool;
use mimir_proto::{Event, PaneId, Request, Response, TestPage};
use mimir_ui::client::CoreClient;
use mimir_ui::desktop_notice::{DesktopNotice, DesktopNotifier};
use mimir_ui::theme::{TextSize, PROSE_LINE};
use mimir_ui::workspace::{
    self, time_left_text, Ask, FirstPanes, Workspace, QUESTION_LINES, QUESTION_SHARE,
};

/// The small window the question has to fit.
const WIDTH: f32 = 480.;
const HEIGHT: f32 = 320.;

/// The longest address `open_link` takes, in bytes.
const LONGEST_ADDRESS: usize = 2048;

/// A core that opens every pane it is asked for and says "done" to the
/// rest.
#[derive(Default)]
struct Core {
    requests: RefCell<Vec<Request>>,
    opened: Cell<u64>,
}

impl CoreClient for Core {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        let response = match &request {
            Request::OpenPane { .. } => {
                self.opened.set(self.opened.get() + 1);
                Response::PaneOpened {
                    pane: PaneId(self.opened.get()),
                }
            }
            _ => Response::Done,
        };
        self.requests.borrow_mut().push(request);
        Box::pin(std::future::ready(response))
    }
}

struct Setup<'a> {
    workspace: Entity<Workspace>,
    cx: &'a mut VisualTestContext,
}

impl Setup<'_> {
    fn set_text_size(&mut self, pixels: u32) {
        let size = TextSize::from_pixels(pixels).expect("a step");
        self.workspace.update_in(self.cx, |workspace, window, cx| {
            workspace.set_text_size(size, window, cx)
        });
        self.cx.run_until_parked();
    }

    fn ask(&mut self, id: u64, tool: Tool, check: Option<Check>, offer: Offer) {
        self.ask_shown(id, tool, check, offer, Shown::default());
    }

    /// Asks with `shown` to tell when the question stands before the user.
    fn ask_shown(&mut self, id: u64, tool: Tool, check: Option<Check>, offer: Offer, shown: Shown) {
        let (answer, _verdict) = tokio::sync::oneshot::channel::<Verdict>();
        let question = Confirmation {
            client: ClientInfo {
                role: Role::Mcp,
                name: "claude-code".to_owned(),
            },
            tool,
            check,
        };
        self.workspace.update_in(self.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::ConfirmOffer {
                    id,
                    question,
                    offer,
                    answer,
                    shown,
                },
                window,
                cx,
            )
        });
        self.cx.run_until_parked();
    }

    /// How long the user has left for the question that stands.
    fn left(&mut self) -> Option<Duration> {
        self.workspace
            .read_with(self.cx, |workspace, cx| workspace.question_left(cx))
    }

    fn question_text(&mut self) -> String {
        self.workspace
            .read_with(self.cx, |workspace, _| workspace.question())
            .expect("the window asks")
    }

    fn pass(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    fn activate_window(&mut self) {
        self.cx.update(|window, _| window.activate_window());
        self.cx.run_until_parked();
        assert!(self.cx.update(|window, _| window.is_window_active()));
    }

    fn deactivate_window(&mut self) {
        self.cx.deactivate_window();
        assert!(!self.cx.update(|window, _| window.is_window_active()));
    }

    fn withdraw(&mut self, id: u64) {
        self.workspace.update_in(self.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::Withdraw { id }, window, cx)
        });
        self.cx.run_until_parked();
    }

    fn bounds(&mut self, name: &str) -> Bounds<Pixels> {
        self.shown(name)
            .unwrap_or_else(|| panic!("{name} was not painted"))
    }

    fn shown(&mut self, name: &str) -> Option<Bounds<Pixels>> {
        // `debug_bounds` wants a name that lives as long as the program.
        let selector: &'static str = Box::leak(name.to_owned().into_boxed_str());
        self.cx.debug_bounds(selector)
    }

    fn window(&mut self) -> Bounds<Pixels> {
        let extent = self.cx.update(|window, _| window.viewport_size());
        Bounds::new(point(px(0.), px(0.)), extent)
    }

    fn scroll_question(&mut self, lines: f32) {
        let text = self.bounds("ai-question-text");
        self.cx.simulate_event(ScrollEvent {
            position: text.center(),
            delta: ScrollDelta::Lines(point(0., lines)),
            ..Default::default()
        });
        self.cx.run_until_parked();
    }
}

/// Keeps every notice it is handed, in order.
#[derive(Default)]
struct Recorder {
    notices: RefCell<Vec<DesktopNotice>>,
}

impl Recorder {
    fn take(&self) -> Vec<DesktopNotice> {
        self.notices.borrow_mut().drain(..).collect()
    }
}

impl DesktopNotifier for Recorder {
    fn show(&self, notice: &DesktopNotice) {
        self.notices.borrow_mut().push(notice.clone());
    }
}

/// One pane in a window of [`WIDTH`] × [`HEIGHT`].
fn open(cx: &mut TestAppContext) -> Setup<'_> {
    open_with(cx, Rc::new(Recorder::default()))
}

/// As [`open`], with notices going to `recorder`.
fn open_with(cx: &mut TestAppContext, recorder: Rc<Recorder>) -> Setup<'_> {
    cx.update(workspace::init);
    let client: Rc<dyn CoreClient> = Rc::new(Core::default());
    let notifier: Rc<dyn DesktopNotifier> = recorder;
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(client, FirstPanes::Plain, window, cx);
        workspace.set_notifier(notifier);
        workspace
    });
    cx.simulate_resize(size(px(WIDTH), px(HEIGHT)));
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
    Setup { workspace, cx }
}

/// Whether the first rectangle lies in the second, but for rounding to
/// device pixels.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    inner.left() >= outer.left() - slack
        && inner.right() <= outer.right() + slack
        && inner.top() >= outer.top() - slack
        && inner.bottom() <= outer.bottom() + slack
}

fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() <= 1.
}

/// An address of exactly [`LONGEST_ADDRESS`] bytes.
fn longest_address() -> String {
    let mut url = String::from("https://example.org/");
    let mut part = 0;
    while url.len() < LONGEST_ADDRESS {
        url.push_str(&format!("p{part}/"));
        part += 1;
    }
    url.truncate(LONGEST_ADDRESS);
    url
}

/// A long simple command whose first four words, each as long as a word of
/// a rule may be, are the beginning offered.
fn long_command() -> (String, Vec<String>) {
    let words: Vec<String> = ["build", "tool", "target", "profile"]
        .iter()
        .map(|stem| format!("{stem}{}", "x".repeat(128 - stem.len())))
        .collect();
    let mut command = words.join(" ");
    for argument in 0..40 {
        command.push_str(&format!(" --option-{argument}=value-{argument}"));
    }
    (command, words)
}

const ANSWERS: [&str; 5] = [
    "ai-question-refuse",
    "ai-question-always",
    "ai-question-pane",
    "ai-question-shorten",
    "ai-question-allow",
];

/// What has to hold for the question that stands, whatever it is: the bar
/// and every answer in the window, the answers below the text, the text
/// with its lines in view, and its whole content reachable by scrolling.
fn assert_wholly_readable(setup: &mut Setup, pixels: u32, what: &str) {
    let window = setup.window();
    let bar = setup.bounds("ai-question");
    let text = setup.bounds("ai-question-text");
    let answers = setup.bounds("ai-question-answers");
    let scale = TextSize::from_pixels(pixels).expect("a step").scale();

    assert!(
        inside(bar, window),
        "{what} at {pixels}: {bar:?} in {window:?}"
    );
    assert!(
        f32::from(bar.size.height) <= f32::from(window.size.height) * QUESTION_SHARE + 1.,
        "{what} at {pixels}: the bar keeps to its share: {bar:?}"
    );
    assert!(inside(text, bar), "{what} at {pixels}: {text:?} in {bar:?}");
    assert!(
        inside(answers, bar),
        "{what} at {pixels}: {answers:?} in {bar:?}"
    );
    // Nothing of the answers lies over the text.
    assert!(
        text.bottom() <= answers.top() + px(0.5),
        "{what} at {pixels}: the text {text:?} above the answers {answers:?}"
    );
    // The text keeps its lines in view.
    assert!(
        f32::from(text.size.height) >= PROSE_LINE * QUESTION_LINES * scale - 1.,
        "{what} at {pixels}: {text:?}"
    );

    // Every answer there is lies wholly in its row and in the window.
    let mut shown = 0;
    for name in ANSWERS {
        if let Some(button) = setup.shown(name) {
            shown += 1;
            assert!(
                inside(button, answers),
                "{what} at {pixels}: {name} {button:?} in {answers:?}"
            );
            assert!(
                inside(button, window),
                "{what} at {pixels}: {name} {button:?} in {window:?}"
            );
        }
    }
    assert!(setup.shown("ai-question-refuse").is_some(), "{what}");
    assert!(setup.shown("ai-question-allow").is_some(), "{what}");
    assert!(shown >= 3, "{what} at {pixels}: {shown} answers");

    // The question is longer than its room here, so it really scrolls; it
    // starts at its beginning.
    let words = setup.bounds("ai-question-words");
    assert!(
        words.size.height > text.size.height,
        "{what} at {pixels}: the test asks a question longer than its room: {words:?} in {text:?}"
    );
    assert!(
        near(words.top(), text.top()),
        "{what} at {pixels}: {words:?}"
    );

    // Down as far as it goes: the last line is in view, at the bottom.
    setup.scroll_question(-100_000.);
    let end = setup.bounds("ai-question-words");
    assert_eq!(end.size, words.size, "{what} at {pixels}");
    assert!(
        near(end.bottom(), text.bottom()),
        "{what} at {pixels}: the end {end:?} in {text:?}"
    );
    // Scrolling moves only the text.
    assert_eq!(setup.bounds("ai-question-text"), text, "{what} at {pixels}");
    assert_eq!(
        setup.bounds("ai-question-answers"),
        answers,
        "{what} at {pixels}"
    );

    // And back up to the first line.
    setup.scroll_question(100_000.);
    let start = setup.bounds("ai-question-words");
    assert!(
        near(start.top(), text.top()),
        "{what} at {pixels}: the start {start:?} in {text:?}"
    );
}

#[gpui::test]
fn the_longest_address_can_be_read_whole_and_every_answer_is_in_view(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let url = longest_address();
    assert_eq!(url.len(), LONGEST_ADDRESS);

    for (id, pixels) in [(1, 14), (2, 20)] {
        setup.set_text_size(pixels);
        setup.ask(id, Tool::OpenLink { url: url.clone() }, None, Offer::Host);
        assert!(setup.shown("ai-question-always").is_some());
        assert_wholly_readable(&mut setup, pixels, "the address");
        setup.withdraw(id);
        assert!(setup.shown("ai-question").is_none());
    }
}

#[gpui::test]
fn a_long_command_and_its_beginning_can_be_read_whole_and_every_answer_is_in_view(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    let (command, words) = long_command();

    for (id, pixels) in [(1, 14), (2, 20)] {
        setup.set_text_size(pixels);
        let check = Check {
            words: words.clone(),
            ..Check::default()
        };
        setup.ask(
            id,
            Tool::RunCommand {
                pane: 1,
                command: command.clone(),
            },
            Some(check),
            Offer::Command,
        );
        // The beginning is in the text that scrolls, not on a button.
        let asked = setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.question())
            .expect("the window asks");
        assert!(asked.contains(&words.join(" ")), "{asked}");
        for name in [
            "ai-question-pane",
            "ai-question-always",
            "ai-question-shorten",
        ] {
            assert!(setup.shown(name).is_some(), "{name}");
        }
        assert_wholly_readable(&mut setup, pixels, "the command");
        setup.withdraw(id);
    }
}

#[gpui::test]
fn a_new_question_starts_at_its_beginning(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.set_text_size(20);
    let url = longest_address();

    setup.ask(1, Tool::OpenLink { url: url.clone() }, None, Offer::Host);
    setup.scroll_question(-100_000.);
    let text = setup.bounds("ai-question-text");
    let words = setup.bounds("ai-question-words");
    assert!(words.top() < text.top() - px(1.), "scrolled: {words:?}");
    setup.withdraw(1);

    setup.ask(2, Tool::OpenLink { url }, None, Offer::Host);
    let text = setup.bounds("ai-question-text");
    let words = setup.bounds("ai-question-words");
    assert!(near(words.top(), text.top()), "{words:?} in {text:?}");
}

#[gpui::test]
fn the_time_left_counts_from_when_a_question_is_shown_and_the_next_gets_all_of_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup.activate_window();
    let (first, mut first_seen) = Shown::new(CONFIRM_PATIENCE);
    let (second, mut second_seen) = Shown::new(CONFIRM_PATIENCE);

    setup.ask_shown(1, Tool::SendEnter { pane: 1 }, None, Offer::Once, first);
    setup.ask_shown(
        2,
        Tool::NamePane {
            pane: 1,
            name: "build".to_owned(),
        },
        None,
        Offer::Once,
        second,
    );

    // The first stands and its time runs; the second waits, and its time
    // does not.
    assert!(setup.question_text().contains("send Enter"));
    assert!(first_seen.try_recv().is_ok(), "the gate is told");
    assert!(second_seen.try_recv().is_err(), "not shown yet");
    assert_eq!(setup.left(), Some(CONFIRM_PATIENCE));
    assert!(setup.shown("ai-question-time").is_some());

    // The bar counts down by the window's clock.
    setup.pass(Duration::from_secs(30));
    assert_eq!(
        setup.left(),
        Some(CONFIRM_PATIENCE - Duration::from_secs(30))
    );
    assert!(second_seen.try_recv().is_err(), "still not shown");

    // The first goes (its time is up at the gate): the second comes to the
    // front with all of its time.
    setup.withdraw(1);
    assert!(setup.question_text().contains("name pane 1"));
    assert!(second_seen.try_recv().is_ok(), "shown now");
    assert_eq!(setup.left(), Some(CONFIRM_PATIENCE));
}

#[test]
fn the_time_left_is_said_in_whole_seconds_rounded_up() {
    assert_eq!(time_left_text(Duration::from_secs(120)), "120 s left");
    assert_eq!(time_left_text(Duration::from_millis(89_100)), "90 s left");
    assert_eq!(time_left_text(Duration::ZERO), "0 s left");
    assert_eq!(mimir_ui::text("question.left", "de"), "noch %{seconds} s");
}

#[gpui::test]
fn a_question_stands_in_the_bar_while_a_page_is_shown(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.show_page_for_test(TestPage::OverviewTerminals, window, cx)
        });
    setup.cx.run_until_parked();
    assert!(setup.shown("overview-back").is_some(), "the page is shown");

    setup.ask(1, Tool::SendEnter { pane: 1 }, None, Offer::Once);

    for name in ["ai-question", "ai-question-allow", "ai-question-refuse"] {
        assert!(setup.shown(name).is_some(), "{name}");
    }
}

#[gpui::test]
fn a_question_to_a_window_the_user_does_not_look_at_is_told_on_the_desktop(
    cx: &mut TestAppContext,
) {
    let recorder = Rc::new(Recorder::default());
    let mut setup = open_with(cx, recorder.clone());
    setup.deactivate_window();
    let (shown, mut seen) = Shown::new(CONFIRM_PATIENCE);

    setup.ask_shown(
        1,
        Tool::NamePane {
            pane: 1,
            name: "secret-name".to_owned(),
        },
        None,
        Offer::Once,
        shown,
    );

    // Which tool and which pane, by the number the sidebar shows; never
    // the name the client gave itself or the name it wants.
    let notices = recorder.take();
    assert_eq!(
        notices,
        [DesktopNotice {
            summary: "An AI client asks".to_owned(),
            body: "name_pane \u{b7} pane 1".to_owned(),
        }]
    );
    // The user does not see the question yet: its time has not begun.
    setup.pass(Duration::from_secs(30));
    assert!(
        seen.try_recv().is_err(),
        "not shown while the window is not active"
    );
    assert_eq!(setup.left(), Some(CONFIRM_PATIENCE));

    // The user comes to the window: the time begins within a second.
    setup.activate_window();
    setup.pass(Duration::from_millis(1_100));
    assert!(seen.try_recv().is_ok(), "shown once the window is active");
    assert!(setup.left().is_some_and(|left| left < CONFIRM_PATIENCE));

    // A question to the window the user works in needs no notice.
    setup.ask(2, Tool::SendEnter { pane: 1 }, None, Offer::Once);
    assert!(recorder.take().is_empty());
}
