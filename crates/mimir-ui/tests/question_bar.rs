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

use gpui::{
    point, px, size, Bounds, Entity, Pixels, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext,
};
use mimir_core::access::{Check, ClientInfo, Confirmation, Offer, Role, Verdict};
use mimir_proto::control::Tool;
use mimir_proto::{Event, PaneId, Request, Response};
use mimir_ui::client::CoreClient;
use mimir_ui::theme::{TextSize, PROSE_LINE};
use mimir_ui::workspace::{self, Ask, FirstPanes, Workspace, QUESTION_LINES, QUESTION_SHARE};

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
                },
                window,
                cx,
            )
        });
        self.cx.run_until_parked();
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

/// One pane in a window of [`WIDTH`] × [`HEIGHT`].
fn open(cx: &mut TestAppContext) -> Setup<'_> {
    cx.update(workspace::init);
    let client: Rc<dyn CoreClient> = Rc::new(Core::default());
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::new(client, FirstPanes::Plain, window, cx));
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
