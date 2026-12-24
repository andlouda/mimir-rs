//! The page "Sessions" since resuming starts the session at once (docs/SPEC.md,
//! "Seite Sitzungen: frühere Sitzungen fortsetzen", w-resume-3): the row
//! shows the line that will run, as the core gave it; a row without one asks
//! first; a session that ran isolated says so and its mark can be lifted,
//! after a second yes; and the page says when the marks cannot be told.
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
        ran_isolated: false,
    }
}

fn isolated(id: &str) -> PastSession {
    PastSession {
        ran_isolated: true,
        ..session(id, Some(LINE))
    }
}

fn answered(sessions: Vec<PastSession>, marks_unknown: bool) -> Listing {
    Listing::Answered {
        connected: true,
        readable: true,
        sessions,
        more: 0,
        now_ms: NOW,
        marks_unknown,
        marks_why: None,
    }
}

fn open(
    cx: &mut TestAppContext,
    sessions: Vec<PastSession>,
    marks_unknown: bool,
) -> (Entity<SessionsPage>, &mut VisualTestContext, Events) {
    cx.update(sessions_page::init);
    let (page, cx) =
        cx.add_window_view(|_window, cx| SessionsPage::new(vec![Machine::this()], cx));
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
        page.set_listing(None, answered(sessions, marks_unknown), cx)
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

    let (_page, cx, _events) = open(cx, vec![with, without], false);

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

    let (_page, cx, events) = open(cx, vec![running], false);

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
        for hidden in ['\u{202e}', '\u{1b}', '\r', '\n', '\u{200b}', '\u{2066}', '\u{2069}'] {
            assert!(!shown.contains(hidden), "{hostile:?} is shown as {shown:?}");
        }
    }
    // A line of nothing that shows is none, and a long one is cut.
    assert_eq!(line_text(&session(NEWEST, Some(" \u{200b} "))), None);
    let long = "x".repeat(100_000);
    assert!(line_text(&session(NEWEST, Some(&long))).unwrap().chars().count() < 5_000);
}

// Fails if `SessionsPage::pressed` resumes a session whose line could not be
// shown without asking (drop the `self.ask(Asked::Resume(row), ..)`), or
// asks where the row showed the line.
#[gpui::test]
fn a_row_without_its_line_asks_before_it_starts_anything(cx: &mut TestAppContext) {
    let sessions = vec![session(NEWEST, Some(LINE)), session(OLDER, None)];
    let (page, cx, events) = open(cx, sessions, false);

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

// Fails if `SessionsPage::session_block` no longer shows the mark of a
// session that ran isolated, or offers lifting for one that has none
// (`SessionsPage::may_lift`).
#[gpui::test]
fn a_session_that_ran_isolated_says_so_and_only_it_offers_lifting(cx: &mut TestAppContext) {
    let sessions = vec![isolated(NEWEST), session(OLDER, Some(LINE))];
    let (_page, cx, _events) = open(cx, sessions, false);

    assert!(shown(cx, "sessions-isolated-0") && shown(cx, "sessions-lift-0"));
    assert!(!shown(cx, "sessions-isolated-1") && !shown(cx, "sessions-lift-1"));
}

// Fails if `Act::Lift` in `SessionsPage::pressed` emits the wish at once
// instead of asking, if a no emits it, or if the yes emits it twice.
#[gpui::test]
fn lifting_a_mark_asks_and_only_the_yes_sends_it_once(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, vec![isolated(NEWEST)], false);
    let lift = SessionsPageEvent::LiftRequested {
        profile: None,
        project: PROJECT.to_owned(),
        session: NEWEST.to_owned(),
    };

    click(cx, "sessions-lift-0");
    assert_eq!(
        page.read_with(cx, |page, _| page.asked()),
        Some(Asked::Lift(0))
    );
    assert!(events.borrow().is_empty());
    click(cx, "sessions-ask-no");
    assert!(events.borrow().is_empty());
    assert!(!shown(cx, "sessions-ask"));

    click(cx, "sessions-lift-0");
    click(cx, "sessions-ask-yes");
    assert_eq!(*events.borrow(), [lift]);
    // The question is gone: a second Enter or click finds no yes.
    assert!(!shown(cx, "sessions-ask-yes"));
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().len(), 2, "Enter on the row resumes, it lifts nothing");
    assert!(matches!(
        events.borrow()[1],
        SessionsPageEvent::ResumeRequested { .. }
    ));
}

// Fails if `SessionsPage::may_lift` offers lifting while a pane shows the
// session (drop `session.pane.is_none()`).
#[gpui::test]
fn no_mark_is_lifted_while_a_pane_shows_the_session(cx: &mut TestAppContext) {
    let mut running = isolated(NEWEST);
    running.pane = Some(PaneId(4));

    let (_page, cx, _events) = open(cx, vec![running], false);

    assert!(shown(cx, "sessions-isolated-0"));
    assert!(!shown(cx, "sessions-lift-0"));
}

// Fails if `SessionsPage::set_listing` keeps a question about a row of the
// list before (drop `self.asked = None`): the yes would be about another
// session.
#[gpui::test]
fn a_new_list_ends_the_question_about_a_row_of_the_old_one(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, vec![isolated(NEWEST)], false);
    click(cx, "sessions-lift-0");
    assert!(shown(cx, "sessions-ask"));

    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![isolated(OLDER)], false), cx)
    });
    cx.run_until_parked();

    assert!(!shown(cx, "sessions-ask"));
    assert_eq!(page.read_with(cx, |page, _| page.asked()), None);
    assert!(events.borrow().is_empty());
}

// Fails if `session_blocks` in `src/sessions_page/rows.rs` no longer says
// that the marks cannot be told (`sessions-marks-unknown`), or says it when
// they can; and if a refusal to lift is not shown (`set_lift_refused`).
#[gpui::test]
fn the_page_says_when_it_cannot_tell_the_marks_and_when_lifting_was_refused(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx, vec![session(NEWEST, Some(LINE))], true);
    assert!(page.read_with(cx, |page, _| page.marks_unknown()));
    assert!(shown(cx, "sessions-marks-unknown"));
    // The page keeps working: the session is there and can be resumed.
    assert!(shown(cx, "sessions-resume-0"));

    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![isolated(NEWEST)], false), cx)
    });
    cx.run_until_parked();
    assert!(!shown(cx, "sessions-marks-unknown"));

    assert!(!shown(cx, "sessions-lift-refused"));
    page.update(cx, |page, cx| {
        page.set_lift_refused("the vault is locked".to_owned(), cx)
    });
    cx.run_until_parked();
    assert!(shown(cx, "sessions-lift-refused"));
}
