//! The page "Sessions" in general (docs/SPEC.md, "Seite Sitzungen", the
//! owner's word of 24 December 2026): a first section with the sessions
//! that run in a pane right now, a second with the earlier ones, and a
//! session that runs stands once.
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
use mimir_ui::sessions_page::{self, Listing, Machine, Running, SessionsPage, SessionsPageEvent};

type Events = Rc<RefCell<Vec<SessionsPageEvent>>>;

const NEWEST: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const OLDER: &str = "1c8e2d0f-6b40-4d32-8e9f-806b6c5d4e3f";
const NOW: u64 = 1_800_000_000_000;

fn session(id: &str, pane: Option<u64>) -> PastSession {
    PastSession {
        project: "-home-u-proj".to_owned(),
        session: id.to_owned(),
        modified_ms: NOW - 60_000,
        size: 4096,
        directory: Some("/home/u/proj".to_owned()),
        last_prompt: None,
        pane: pane.map(PaneId),
        resume_line: Some(Said::new(format!(
            "cd '/home/u/proj' && claude --resume {id}"
        ))),
        resume_isolated: false,
    }
}

fn running(pane: u64, state: &str) -> Running {
    Running {
        pane: PaneId(pane),
        agent: format!("Claude Code · pane {pane}"),
        state: state.to_owned(),
        project: Some("proj".to_owned()),
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<SessionsPage>, &mut VisualTestContext, Events) {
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
    (page, cx, events)
}

fn list(page: &Entity<SessionsPage>, cx: &mut VisualTestContext, sessions: Vec<PastSession>) {
    let listing = Listing::Answered {
        connected: true,
        readable: true,
        sessions,
        more: 0,
        now_ms: NOW,
    };
    page.update(cx, |page, cx| page.set_listing(None, listing, cx));
    cx.run_until_parked();
}

fn run(page: &Entity<SessionsPage>, cx: &mut VisualTestContext, running: Vec<Running>) {
    page.update(cx, |page, cx| page.set_running(running, cx));
    cx.run_until_parked();
}

fn at(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let middle = at(cx, selector)
        .unwrap_or_else(|| panic!("the page shows no {selector}"))
        .center();
    cx.simulate_click(middle, Modifiers::none());
    cx.run_until_parked();
}

// Fails if `SessionsPage::render` no longer builds the section of the
// sessions that run before the earlier ones (`running_blocks`), or if that
// section does not say that none runs.
#[gpui::test]
fn the_sessions_that_run_stand_first_and_the_earlier_ones_under_them(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![session(NEWEST, None)]);

    // None runs: the section says so, and the earlier ones follow.
    let head = at(cx, "sessions-running").expect("the section of running sessions");
    let none = at(cx, "sessions-running-none").expect("that none runs");
    let earlier = at(cx, "sessions-earlier").expect("the section of earlier sessions");
    let row = at(cx, "sessions-row-0").expect("the earlier session");
    assert!(head.top() < none.top() && none.bottom() <= earlier.top());
    assert!(earlier.bottom() <= row.top());

    run(
        &page,
        cx,
        vec![running(2, "waits for you"), running(5, "working")],
    );
    assert_eq!(at(cx, "sessions-running-none"), None);
    let first = at(cx, "sessions-running-row-0").expect("the first that runs");
    let second = at(cx, "sessions-running-row-1").expect("the second that runs");
    let earlier = at(cx, "sessions-earlier").expect("the section of earlier sessions");
    assert!(first.bottom() <= second.top() && second.bottom() <= earlier.top());
    assert!(at(cx, "sessions-running-state-0").is_some());
    assert_eq!(page.read_with(cx, |page, _| page.running().len()), 2);
}

// Fails if `SessionsPage::listed_below` (`src/sessions_page.rs`) no longer
// leaves out an earlier session whose pane stands among those that run, or
// leaves out one whose pane does not.
#[gpui::test]
fn a_session_that_runs_is_listed_once(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(
        &page,
        cx,
        vec![session(NEWEST, Some(2)), session(OLDER, None)],
    );
    // The window has said nothing of pane 2 yet: the row stands below.
    assert!(at(cx, "sessions-row-0").is_some() && at(cx, "sessions-row-1").is_some());

    run(&page, cx, vec![running(2, "working")]);
    assert!(at(cx, "sessions-running-row-0").is_some());
    assert_eq!(at(cx, "sessions-row-0"), None);
    assert!(at(cx, "sessions-row-1").is_some());

    // Another pane runs: the row of pane 2 is back below.
    run(&page, cx, vec![running(9, "working")]);
    assert!(at(cx, "sessions-row-0").is_some());
}

// Fails if `Act::GoTo` in `SessionsPage::pressed` no longer asks for the
// pane of the row, or if a click on the line itself does nothing
// (`running_line` in `src/sessions_page/running.rs`).
#[gpui::test]
fn a_running_session_leads_to_its_pane_by_click_and_by_enter(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, Vec::new());
    run(
        &page,
        cx,
        vec![running(2, "working"), running(5, "waits for you")],
    );

    click(cx, "sessions-running-go-1");
    assert_eq!(
        *events.borrow(),
        [SessionsPageEvent::PaneRequested(PaneId(5))]
    );
    events.borrow_mut().clear();

    // The line itself, beside its action.
    click(cx, "sessions-running-state-0");
    assert_eq!(
        *events.borrow(),
        [SessionsPageEvent::PaneRequested(PaneId(2))]
    );
    events.borrow_mut().clear();

    // With no earlier session the keyboard begins on the first that runs.
    page.update_in(cx, |page, window, cx| {
        gpui::Focusable::focus_handle(page, cx).focus(window, cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [SessionsPageEvent::PaneRequested(PaneId(2))]
    );
}

// Fails if `SessionsPage::step_row` steps onto an earlier session that is
// not shown because it runs (walk `self.sessions()` instead of
// `rows_below()`): the keyboard would stand on nothing.
#[gpui::test]
fn the_arrow_keys_pass_over_an_earlier_session_that_stands_above(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(
        &page,
        cx,
        vec![
            session(NEWEST, None),
            session(OLDER, Some(2)),
            session("2d9f3e1a-7c51-4e43-9fa0-917c7d6e5f40", None),
        ],
    );
    run(&page, cx, vec![running(2, "working")]);
    page.update_in(cx, |page, window, cx| {
        gpui::Focusable::focus_handle(page, cx).focus(window, cx)
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("down enter");
    let resumed: Vec<String> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            SessionsPageEvent::ResumeRequested { session, .. } => Some(session.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(resumed, ["2d9f3e1a-7c51-4e43-9fa0-917c7d6e5f40"]);
}
