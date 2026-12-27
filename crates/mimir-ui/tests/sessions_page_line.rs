//! The page "Sessions" and the line that resuming runs (docs/SPEC.md,
//! "Seite Sitzungen: frühere Sitzungen fortsetzen"): the row shows the
//! line as the core gave it, and a row without one asks first.
//!
//! Things are found by the names the page gives them. The tests run in
//! English. Above each test stands the line of the program to revert to
//! see it fail.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualContext, VisualTestContext,
};
use mimir_proto::{PaneId, PastSession, Said};
use mimir_ui::sessions_page::{
    self, line_text, Asked, Listing, Machine, SessionsPage, SessionsPageEvent,
};

type Events = Rc<RefCell<Vec<SessionsPageEvent>>>;

const PROJECT: &str = "-home-u-proj";
const NEWEST: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const OLDER: &str = "1c8e2d0f-6b40-4d32-8e9f-806b6c5d4e3f";
const NOW: u64 = 1_800_000_000_000;
const LINE: &str = "cd '/home/u/proj' && claude --resume 0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";

fn session(id: &str, line: Option<&str>) -> PastSession {
    PastSession {
        project: PROJECT.to_owned(),
        session: id.to_owned(),
        modified_ms: NOW - 60_000,
        size: 4096,
        directory: line.map(|_| "/home/u/proj".to_owned()),
        last_prompt: None,
        pane: None,
        resume_line: line.map(|line| Said::new(line.to_owned())),
        resume_isolated: false,
    }
}

fn answered(sessions: Vec<PastSession>) -> Listing {
    Listing::Answered {
        connected: true,
        readable: true,
        sessions,
        more: 0,
        now_ms: NOW,
    }
}

fn open(
    cx: &mut TestAppContext,
    sessions: Vec<PastSession>,
) -> (Entity<SessionsPage>, &mut VisualTestContext, Events) {
    cx.update(sessions_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| SessionsPage::new(vec![Machine::this()], cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &SessionsPageEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    cx.simulate_resize(size(px(1600.), px(900.)));
    page.update(cx, |page, cx| {
        page.set_listing(None, answered(sessions), cx)
    });
    cx.run_until_parked();
    (page, cx, events)
}

fn bounds_if_any(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn shown(cx: &mut VisualTestContext, selector: &str) -> bool {
    bounds_if_any(cx, selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let middle = bounds_if_any(cx, selector)
        .unwrap_or_else(|| panic!("the page shows no {selector}"))
        .center();
    cx.simulate_click(middle, Modifiers::none());
    cx.run_until_parked();
}

fn resume_of(id: &str) -> SessionsPageEvent {
    SessionsPageEvent::ResumeRequested {
        profile: None,
        project: PROJECT.to_owned(),
        session: id.to_owned(),
        pane: None,
    }
}

// Fails if `line_text` in `src/sessions_page/words.rs` builds a line of its
// own where the core gave none (anything but `session.resume_line`), or if
// `SessionsPage::line_of` (`src/sessions_page/rows.rs`) no longer shows the
// line of the core under a session.
#[gpui::test]
fn a_row_shows_the_line_the_core_gave_and_never_one_of_its_own(cx: &mut TestAppContext) {
    let with = session(NEWEST, Some(LINE));
    let mut without = session(OLDER, None);
    // Everything a line could be made of is there; the core gave none.
    without.directory = Some("/home/u/proj".to_owned());
    assert_eq!(line_text(&with).as_deref(), Some(LINE));
    assert_eq!(line_text(&without), None);

    let (_page, cx, _events) = open(cx, vec![with, without]);

    assert!(shown(cx, "sessions-line-0"));
    assert!(!shown(cx, "sessions-line-unread-0"));
    assert!(shown(cx, "sessions-line-unread-1"));
    assert!(!shown(cx, "sessions-line-1"));
}

// Fails if `SessionsPage::line_of` shows a line under a session a pane
// shows (drop the look at `session.pane`): going to that pane runs nothing.
#[gpui::test]
fn a_session_that_a_pane_shows_has_no_line_to_run(cx: &mut TestAppContext) {
    let mut running = session(NEWEST, Some(LINE));
    running.pane = Some(PaneId(7));

    let (_page, cx, events) = open(cx, vec![running]);

    assert!(!shown(cx, "sessions-line-0") && !shown(cx, "sessions-line-unread-0"));
    click(cx, "sessions-resume-0");
    assert_eq!(events.borrow().len(), 1);
}

// Fails if `line_text` hands the line on without `visible_text`: what does not
// show, or turns the writing around, would reach the screen as it is, in a
// line the user reads before it runs.
#[test]
fn a_hostile_line_never_reaches_the_screen_as_it_is() {
    for hostile in [
        "cd '/home/u/\u{202e}jorp' && claude --resume x",
        "cd '/home/u' && claude\u{1b}[2J --resume x",
        "cd '/home/u'\r\nreboot",
        "cd '/home/u/\u{200b}proj' && claude --resume x",
        "cd '/home/u' \u{2066}&& claude --resume x\u{2069}",
    ] {
        let shown = line_text(&session(NEWEST, Some(hostile))).expect("a line");
        for hidden in [
            '\u{202e}', '\u{1b}', '\r', '\n', '\u{200b}', '\u{2066}', '\u{2069}',
        ] {
            assert!(!shown.contains(hidden), "{hostile:?} is shown as {shown:?}");
        }
    }
    // A line of nothing that shows is none, and a long one is cut.
    assert_eq!(line_text(&session(NEWEST, Some(" \u{200b} "))), None);
    let long = "x".repeat(100_000);
    assert!(
        line_text(&session(NEWEST, Some(&long)))
            .unwrap()
            .chars()
            .count()
            < 5_000
    );
}

// Fails if `SessionsPage::pressed` resumes a session whose line could not be
// shown without asking (drop the `self.ask(Asked::Resume(row), ..)`), or
// asks where the row showed the line.
#[gpui::test]
fn a_row_without_its_line_asks_before_it_starts_anything(cx: &mut TestAppContext) {
    let sessions = vec![session(NEWEST, Some(LINE)), session(OLDER, None)];
    let (page, cx, events) = open(cx, sessions);

    // The line stood there: the click is the yes.
    click(cx, "sessions-resume-0");
    assert_eq!(*events.borrow(), [resume_of(NEWEST)]);
    assert_eq!(page.read_with(cx, |page, _| page.asked()), None);
    events.borrow_mut().clear();

    // No line: the page asks, and nothing has been asked of anybody yet.
    click(cx, "sessions-resume-1");
    assert_eq!(
        page.read_with(cx, |page, _| page.asked()),
        Some(Asked::Resume(1))
    );
    assert!(shown(cx, "sessions-ask-words"));
    assert!(events.borrow().is_empty());
    // The keyboard stands on the no: Enter starts nothing.
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().is_empty());
    assert_eq!(page.read_with(cx, |page, _| page.asked()), None);
    assert!(!shown(cx, "sessions-ask"));

    click(cx, "sessions-resume-1");
    click(cx, "sessions-ask-yes");
    assert_eq!(*events.borrow(), [resume_of(OLDER)]);
    assert!(!shown(cx, "sessions-ask"));
}

// Fails if `SessionsPage::set_listing` keeps a question about a row of the
// list before (drop `self.asked = None`): the yes would be about another
// session.
#[gpui::test]
fn a_new_list_ends_the_question_about_a_row_of_the_old_one(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, vec![session(NEWEST, None)]);
    click(cx, "sessions-resume-0");
    assert!(shown(cx, "sessions-ask"));

    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(OLDER, None)]), cx)
    });
    cx.run_until_parked();

    assert!(!shown(cx, "sessions-ask"));
    assert_eq!(page.read_with(cx, |page, _| page.asked()), None);
    assert!(events.borrow().is_empty());
}
