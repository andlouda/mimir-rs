//! The workspace and the earlier sessions of Claude Code (docs/SPEC.md,
//! "Seite Sitzungen: frühere Sitzungen fortsetzen"): how the page is
//! reached, what "Resume" asks of the core and for how long, what the
//! notice line says when nothing was typed, and that the window carries
//! out neither of the two tools for earlier sessions, which the gate holds
//! back.
//!
//! The core here is a stand-in that records requests and answers at once.
//! Above each test stands the line of the program to revert to see it fail.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use std::time::Duration;

use mimir_proto::control::THIS_MACHINE;
use mimir_proto::PastSession;
use mimir_ui::sidebar::PageKind;
use mimir_ui::workspace::ResumePatience;

const PROJECT: &str = "-home-u-proj";
const NEWEST: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const OLDER: &str = "1c8e2d0f-6b40-4d32-8e9f-806b6c5d4e3f";
const DIRECTORY: &str = "/home/u/proj";
const TYPED: &str = "fix the failing test";

fn past(id: &str, pane: Option<u64>) -> PastSession {
    PastSession {
        project: PROJECT.to_owned(),
        session: id.to_owned(),
        modified_ms: 1_800_000_000_000,
        size: 4096,
        directory: Some(DIRECTORY.to_owned()),
        last_prompt: Some(Said::new(TYPED.to_owned())),
        pane: pane.map(PaneId),
        // The row shows the line, so the click is the yes.
        resume_line: Some(Said::new(format!(
            "cd '/home/u/proj' && claude --resume {id}"
        ))),
        resume_isolated: false,
    }
}

/// What the core says of the earlier sessions from now on.
fn core_lists(setup: &mut Setup, sessions: Vec<PastSession>) {
    *setup.core.past_sessions.borrow_mut() = Some(Response::AgentSessions {
        connected: true,
        readable: true,
        sessions,
        more: 0,
    });
}

/// What the core answers, one after the other, when it is asked to type.
fn core_answers_typing(setup: &mut Setup, answers: Vec<Response>) {
    setup.core.resume_answers.borrow_mut().extend(answers);
}

fn not_yet() -> Response {
    Response::Error {
        code: ErrorCode::Unavailable,
        message: "the shell of the pane does not wait at its prompt: nothing was typed".into(),
    }
}

fn sessions_shown(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sessions_page().is_some())
}

/// Opens the page with its key; the requests so far are taken.
fn open_sessions_page(setup: &mut Setup) {
    setup.cx.simulate_keystrokes("ctrl-shift-g");
    setup.cx.run_until_parked();
    assert!(sessions_shown(setup));
}

fn typing_of(pane: u64, id: &str) -> Request {
    Request::TypeResume {
        pane: PaneId(pane),
        project: PROJECT.to_owned(),
        session: id.to_owned(),
        // The line the row showed, as the core gave it: the core holds its
        // own against it.
        expected: Some(Said::new(format!(
            "cd '/home/u/proj' && claude --resume {id}"
        ))),
    }
}

/// The requests to type since the last call.
fn typings(setup: &mut Setup) -> Vec<Request> {
    setup
        .core
        .take()
        .into_iter()
        .filter(|request| matches!(request, Request::TypeResume { .. }))
        .collect()
}

/// What the window asked of the core since the last call about earlier
/// sessions and about new panes, in its order. What it asks beside that
/// (the agents, the sessions without a pane) is not this test's.
fn asked(setup: &mut Setup) -> Vec<Request> {
    setup
        .core
        .take()
        .into_iter()
        .filter(|request| {
            matches!(
                request,
                Request::AgentSessions { .. }
                    | Request::TypeResume { .. }
                    | Request::OpenPane { .. }
                    | Request::OpenSshPane { .. }
            )
        })
        .collect()
}

fn pass(setup: &mut Setup, time: Duration) {
    setup.cx.executor().advance_clock(time);
    setup.cx.run_until_parked();
}

/// A patience of a few steps, so that no test waits two minutes: every
/// 10 ms for 20 ms, then every 50 ms, 120 ms in all.
fn short_patience(setup: &mut Setup) {
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.set_resume_patience(ResumePatience {
            fast_every: Duration::from_millis(10),
            fast_for: Duration::from_millis(20),
            slow_every: Duration::from_millis(50),
            all: Duration::from_millis(120),
        })
    });
}

/// Nothing of a command and nothing out of a session file is in a text the
/// window shows.
fn names_no_command(text: &str) {
    for part in [
        "claude", "--resume", "cd ", DIRECTORY, TYPED, NEWEST, PROJECT,
    ] {
        assert!(!text.contains(part), "{part:?} in {text:?}");
    }
}

// Fails if the binding of `ctrl-shift-g` to `OpenSessions` in
// `workspace::init` goes, if `Workspace::show_sessions` no longer asks the
// core (`ask_for_sessions`), or if `tell_open_page` in `src/workspace.rs`
// no longer marks the overview for this page.
#[gpui::test]
fn its_key_opens_the_page_which_asks_for_the_sessions_of_this_machine(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(NEWEST, None)]);

    open_sessions_page(&mut setup);
    assert_eq!(
        asked(&mut setup),
        [Request::AgentSessions { profile: None }]
    );
    // The user asked: not as a client, so the core answers with the
    // directory and what was typed.
    assert!(setup.core.for_clients.borrow().is_empty());
    assert!(setup.cx.debug_bounds("sessions-row-0").is_some());
    // The sidebar is told that it is the page of the sessions; its foot
    // marks the entry of that page, or the overview's where it has none.
    let open = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).open_page()
    });
    assert_eq!(open, Some(PageKind::Sessions));

    // No timer asks again.
    pass(&mut setup, Duration::from_secs(600));
    assert!(setup
        .core
        .take()
        .iter()
        .all(|request| !matches!(request, Request::AgentSessions { .. })));

    // "Read again" asks; Escape leads back to the pane that had the
    // keyboard.
    press(&mut setup, "sessions-again");
    assert_eq!(
        asked(&mut setup),
        [Request::AgentSessions { profile: None }]
    );
    setup.cx.simulate_keystrokes("escape");
    assert!(!sessions_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
}

// Fails if `OverviewPage::sessions` is taken out of the band in
// `src/overview_page.rs`, or `handle_overview_event` no longer shows the
// page for `OverviewPageEvent::SessionsRequested`.
#[gpui::test]
fn the_band_of_the_overview_leads_to_the_page(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    assert!(!sessions_shown(&mut setup));

    press(&mut setup, "overview-sessions");
    assert!(sessions_shown(&mut setup));
    assert!(setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.overview_page().is_none()));

    // A click on a pane in the sidebar leads back, as from any page.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert!(!sessions_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(1)));
}

// Fails if `Workspace::resume` in `src/workspace/past_sessions.rs` no
// longer opens a pane the way a new pane opens (`open_pane_for`), or no
// longer asks the core to type into exactly that pane (`type_resume`), or
// sends the core anything but the project and the id.
#[gpui::test]
fn resume_opens_a_pane_as_every_pane_opens_and_asks_the_core_to_type(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(NEWEST, None), past(OLDER, None)]);
    open_sessions_page(&mut setup);
    setup.core.take();

    press(&mut setup, "sessions-resume-1");
    assert_eq!(
        asked(&mut setup),
        [
            Request::OpenPane {
                command: None,
                directory: None,
                session: None,
                columns: 80,
                rows: 24,
            },
            typing_of(3, OLDER),
        ]
    );
    // The user's wish, not a client's.
    assert!(setup.core.for_clients.borrow().is_empty());
    // And the user's pane: it gets the keyboard below, although the wish
    // listens for its number (finding R5-M3; `Opener::User` in
    // `Workspace::resume`. On a branch that reads "somebody listens" as
    // "a client opened it", this pane would stay without the keyboard).
    // The page went, and the line stands in the pane: nothing more to say.
    assert!(!sessions_shown(&mut setup));
    setup.announce(3);
    assert_eq!(notice_of(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(3)));
    // Typed once.
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());
}

// Fails if `Workspace::resume` opens a pane although the row names one
// that shows the session (drop the first `if let` of it).
#[gpui::test]
fn a_session_a_pane_shows_gets_the_keyboard_and_nothing_is_typed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(NEWEST, Some(1))]);
    open_sessions_page(&mut setup);
    setup.core.take();
    assert_eq!(setup.active(), Some(PaneId(2)));

    press(&mut setup, "sessions-resume-0");
    assert!(!sessions_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(1)));
    let requests = setup.core.take();
    assert!(
        !requests.iter().any(|request| matches!(
            request,
            Request::TypeResume { .. } | Request::OpenPane { .. } | Request::OpenSshPane { .. }
        )),
        "{requests:?}"
    );
}

// Fails if the loop of `Workspace::type_resume` stops at the first
// `ErrorCode::Unavailable` instead of resting and asking again, rests
// another time than `Patience` says, or goes on after `Response::Done`.
#[gpui::test]
fn while_the_shell_does_not_wait_the_window_asks_again_with_its_rests(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(NEWEST, None)]);
    core_answers_typing(&mut setup, vec![not_yet(), not_yet()]);
    open_sessions_page(&mut setup);
    setup.core.take();

    press(&mut setup, "sessions-resume-0");
    assert_eq!(typings(&mut setup), [typing_of(3, NEWEST)]);
    setup.announce(3);

    // Half a second between two tries at first: not before.
    pass(&mut setup, Duration::from_millis(400));
    assert!(typings(&mut setup).is_empty());
    pass(&mut setup, Duration::from_millis(150));
    assert_eq!(typings(&mut setup), [typing_of(3, NEWEST)]);
    pass(&mut setup, Duration::from_millis(550));
    assert_eq!(typings(&mut setup), [typing_of(3, NEWEST)]);
    // The core has typed: no more, and nothing to say.
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());
    assert_eq!(notice_of(&mut setup), None);
}

// Fails if `Workspace::type_resume` asks again after another error than
// `Unavailable` (make the arm for `Response::Error { code, message }`
// retry), or if the notice of `Typing::Refused` is not set.
#[gpui::test]
fn a_refusal_for_good_ends_the_asking_and_the_notice_says_so_without_the_command(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(NEWEST, None)]);
    core_answers_typing(
        &mut setup,
        vec![Response::Error {
            code: ErrorCode::Invalid,
            message: "the session names no directory Mimir starts it in".into(),
        }],
    );
    open_sessions_page(&mut setup);
    setup.core.take();

    press(&mut setup, "sessions-resume-0");
    setup.announce(3);
    assert_eq!(typings(&mut setup), [typing_of(3, NEWEST)]);
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());

    let notice = notice_of(&mut setup).expect("the window says that nothing was typed");
    assert!(says_a_failure(&mut setup));
    assert!(notice.contains("pane 3"), "{notice}");
    assert!(
        notice.contains("the session names no directory"),
        "{notice}"
    );
    names_no_command(&notice);
}

// Fails if `Workspace::type_resume` never gives up (drop the check of
// `patience.all`), or if the notice of `Typing::GivenUp` is not set or
// names the command.
#[gpui::test]
fn after_its_patience_the_window_gives_up_and_says_how_to_try_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    short_patience(&mut setup);
    core_lists(&mut setup, vec![past(NEWEST, None)]);
    core_answers_typing(&mut setup, vec![not_yet(); 50]);
    open_sessions_page(&mut setup);
    setup.core.take();

    press(&mut setup, "sessions-resume-0");
    setup.announce(3);
    // At 0, 10 and 20 ms, then every 50 ms while less than 120 ms have
    // passed by the clock: at 70 ms. At 120 ms the time is over, and
    // nothing is asked any more (finding RS-5). Four tries, and no fifth.
    pass(&mut setup, Duration::from_secs(5));
    assert_eq!(typings(&mut setup).len(), 4);
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());

    let notice = notice_of(&mut setup).expect("the window says that nothing was typed");
    assert!(says_a_failure(&mut setup));
    assert!(notice.contains("pane 3"), "{notice}");
    assert!(notice.contains("Sessions"), "{notice}");
    names_no_command(&notice);
    for locale in ["en", "de"] {
        names_no_command(&mimir_ui::text("notice.resume_not_typed", locale));
        names_no_command(&mimir_ui::text("notice.resume_refused", locale));
    }
}

// Fails if `Workspace::type_resume` goes on asking for a pane the core no
// longer knows (drop the arm for `ErrorCode::UnknownPane`), or says
// anything about it.
#[gpui::test]
fn a_pane_that_was_closed_meanwhile_ends_the_asking_without_a_word(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(NEWEST, None)]);
    core_answers_typing(
        &mut setup,
        vec![
            not_yet(),
            Response::Error {
                code: ErrorCode::UnknownPane,
                message: "no such pane".into(),
            },
        ],
    );
    open_sessions_page(&mut setup);
    setup.core.take();

    press(&mut setup, "sessions-resume-0");
    setup.announce(3);
    pass(&mut setup, Duration::from_secs(1));
    assert_eq!(typings(&mut setup).len(), 2);
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());
    assert_eq!(notice_of(&mut setup), None);
}

// Fails if `Workspace::resume` for a host no longer goes the way of
// "Connect" (`self.connect`), if `connect_answered` in `src/workspace.rs`
// no longer hands the pane it opened to `type_resume`, or if the session
// that waits for a pane outlives the answer of the core.
#[gpui::test]
fn on_a_host_resume_connects_as_the_profile_does_and_types_into_that_pane(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    let id = build_box().id;
    // A pane on the host: its machine can be chosen on the page.
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: id.clone(),
        },
    );
    setup.announce(3);
    core_lists(&mut setup, vec![past(NEWEST, None)]);
    open_sessions_page(&mut setup);
    setup.core.take();

    assert!(setup.cx.debug_bounds("sessions-machine-2").is_none());
    press(&mut setup, "sessions-machine-1");
    assert_eq!(
        asked(&mut setup),
        [Request::AgentSessions {
            profile: Some(id.clone())
        }]
    );

    press(&mut setup, "sessions-resume-0");
    assert_eq!(
        asked(&mut setup),
        [
            Request::OpenSshPane {
                profile: id.clone(),
                session: None,
                columns: 80,
                rows: 24,
                for_client: false,
                isolated: false,
            },
            typing_of(4, NEWEST),
        ]
    );
    assert!(setup.core.for_clients.borrow().is_empty());
    assert!(!sessions_shown(&mut setup));
    setup.announce(4);

    // The next pane of the profile is a plain one: nothing waits for it.
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: id.clone(),
        },
    );
    setup.announce(5);
    assert!(typings(&mut setup).is_empty());
}

// Fails if `Workspace::resume` leaves the session standing where no connect
// took it (drop `self.past.next.take()` after the call of `connect`): the
// next pane that opens on any host would get the command.
#[gpui::test]
fn a_host_whose_profile_is_gone_gets_no_pane_and_the_window_says_so(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    let id = build_box().id;
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: id.clone(),
        },
    );
    setup.announce(3);
    core_lists(&mut setup, vec![past(NEWEST, None)]);
    open_sessions_page(&mut setup);
    press(&mut setup, "sessions-machine-1");
    // The profile goes while the page stands.
    setup.core.profiles.borrow_mut().clear();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    setup.core.take();

    press(&mut setup, "sessions-resume-0");
    let requests = setup.core.take();
    assert!(
        !requests.iter().any(|request| matches!(
            request,
            Request::TypeResume { .. } | Request::OpenSshPane { .. }
        )),
        "{requests:?}"
    );
    let notice = notice_of(&mut setup).expect("the window says that no pane opened");
    names_no_command(&notice);
}

// Fails if `Workspace::show_page_without_keyboard` in
// `src/workspace/arrange.rs` has no arm for `Page::Sessions`, or
// `client_page_without_keyboard` leaves the page out (Escape would then
// reach nothing).
#[gpui::test]
fn a_client_brings_the_page_out_without_the_keyboard(cx: &mut TestAppContext) {
    use mimir_proto::control::Page;
    let mut setup = open_two(cx);

    assert_eq!(
        carry(
            &mut setup,
            Tool::ShowPage {
                page: Page::Sessions
            }
        ),
        Ok(Carried::Changed(Change::PageShown {
            page: Page::Sessions
        }))
    );
    assert!(sessions_shown(&mut setup));
    assert!(!page_has_keyboard(&mut setup, Page::Sessions));
    setup.cx.simulate_keystrokes("escape");
    assert!(!sessions_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
}

// Fails if `carry_out` in `src/workspace/access.rs` does anything for
// `Tool::ListAgentSessions` or `Tool::ResumeAgentSession` but refuse: no
// question to the core, as a client's or as the user's, no pane, no page.
// (The gate holds both tools back; this is the window's own second no.)
#[gpui::test]
fn the_window_carries_out_neither_tool_for_earlier_sessions(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(NEWEST, None)]);
    setup.core.take();
    let tools = [
        Tool::ListAgentSessions {
            profile: THIS_MACHINE.to_owned(),
        },
        Tool::ResumeAgentSession {
            profile: THIS_MACHINE.to_owned(),
            project: PROJECT.to_owned(),
            session: NEWEST.to_owned(),
            name: Some("resumed".to_owned()),
        },
    ];

    for tool in tools {
        let answer = carry(&mut setup, tool);
        // The code and the words of the gate's own refusal (finding
        // R5-L9; fails if the arm in `carry_out` answers with another code
        // or sentence than `HELD_BACK`). The gate's constant is not
        // public: its words stand here once more, and
        // `mimir-core/src/access/past_sessions.rs` holds its own.
        let refusal = answer.expect_err("refused");
        assert_eq!(refusal.code, RefusalCode::Barred);
        assert_eq!(refusal.message, mimir_ui::workspace::HELD_BACK);
        assert_eq!(
            refusal.message,
            "Earlier sessions are not available to clients yet: list_panes, read_agent, \
             read_inbox and wait_for tell the agents that run now, and the user resumes a \
             session on Mimir's page of sessions."
        );
    }

    assert!(asked(&mut setup).is_empty());
    assert!(setup.core.for_clients.borrow().is_empty());
    assert!(!sessions_shown(&mut setup));
    assert_eq!(notice_of(&mut setup), None);
}
