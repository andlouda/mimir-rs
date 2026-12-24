//! The workspace, the mark of a session that ran isolated, and the line a
//! client's resume would run (docs/SPEC.md, "Seite Sitzungen: frühere
//! Sitzungen fortsetzen", w-resume-3): lifting asks the core once and only
//! after the user's second yes, the question about a client's resume shows
//! the line as the core told the user's own window, and the window hands on
//! why a client's list is empty.
//!
//! The core here is a stand-in that records requests and answers at once.
//! Above each test stands the line of the program to revert to see it fail.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_proto::control::THIS_MACHINE;
use mimir_proto::PastSession;

const PROJECT: &str = "-home-u-proj";
const ID: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const LINE: &str = "cd '/home/u/proj' && claude --resume 0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";

fn past(line: Option<&str>, ran_isolated: bool) -> PastSession {
    PastSession {
        project: PROJECT.to_owned(),
        session: ID.to_owned(),
        modified_ms: 1_800_000_000_000,
        size: 4096,
        directory: line.map(|_| "/home/u/proj".to_owned()),
        last_prompt: None,
        pane: None,
        resume_line: line.map(|line| Said::new(line.to_owned())),
        ran_isolated,
    }
}

fn core_lists(setup: &mut Setup, sessions: Vec<PastSession>, marks_unknown: bool) {
    *setup.core.past_sessions.borrow_mut() = Some(Response::AgentSessions {
        connected: true,
        readable: true,
        sessions,
        more: 0,
        marks_unknown,
        marks_why: None,
    });
}

fn open_sessions_page(setup: &mut Setup) {
    setup.cx.simulate_keystrokes("ctrl-shift-g");
    setup.cx.run_until_parked();
}

/// The requests since the last call that lift a mark or ask for the list.
fn lifts_and_lists(setup: &mut Setup) -> Vec<Request> {
    setup
        .core
        .take()
        .into_iter()
        .filter(|request| {
            matches!(
                request,
                Request::LiftIsolatedMark { .. } | Request::AgentSessions { .. }
            )
        })
        .collect()
}

fn resume_tool() -> Tool {
    Tool::ResumeAgentSession {
        profile: THIS_MACHINE.to_owned(),
        project: PROJECT.to_owned(),
        session: ID.to_owned(),
        name: None,
    }
}

// Fails if `Workspace::lift_mark` in `src/workspace/past_sessions.rs` no
// longer sends `Request::LiftIsolatedMark`, sends it before the user's yes
// on the page (the page emits only then), or does not read the list again
// once the core has lifted the mark.
#[gpui::test]
fn lifting_a_mark_asks_the_core_once_after_the_yes_and_reads_the_list_again(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(Some(LINE), true)], false);
    open_sessions_page(&mut setup);
    setup.core.take();

    press(&mut setup, "sessions-lift-0");
    assert!(lifts_and_lists(&mut setup).is_empty());
    press(&mut setup, "sessions-ask-no");
    assert!(lifts_and_lists(&mut setup).is_empty());

    press(&mut setup, "sessions-lift-0");
    press(&mut setup, "sessions-ask-yes");
    assert_eq!(
        lifts_and_lists(&mut setup),
        [
            Request::LiftIsolatedMark {
                profile: None,
                project: PROJECT.to_owned(),
                session: ID.to_owned(),
            },
            Request::AgentSessions { profile: None },
        ]
    );
    // The user asked; no request of this went as a client's.
    assert!(setup.core.for_clients.borrow().is_empty());
}

// Fails if `Workspace::lift_mark` reads the list again although the core
// refused, or does not hand the core's words to the page
// (`SessionsPage::set_lift_refused`).
#[gpui::test]
fn a_refusal_to_lift_stands_on_the_page(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(Some(LINE), true)], false);
    *setup.core.lift_answer.borrow_mut() = Some(Response::Error {
        code: ErrorCode::Locked,
        message: "the vault is locked".into(),
    });
    open_sessions_page(&mut setup);
    setup.core.take();

    press(&mut setup, "sessions-lift-0");
    press(&mut setup, "sessions-ask-yes");

    let asked = lifts_and_lists(&mut setup);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(matches!(asked[0], Request::LiftIsolatedMark { .. }));
    assert!(painted_at(&mut setup, "sessions-lift-refused").is_some());
}

// Fails if `Workspace::look_up_resume_line`
// (`src/workspace/past_sessions/for_clients.rs`) asks the core as a client
// (then the answer carries no line), or if `question_parts` in
// `src/workspace/access.rs` no longer shows the line the core gave.
#[gpui::test]
fn the_question_about_a_clients_resume_shows_the_line_the_core_gave(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(Some(LINE), false)], false);
    setup.core.take();

    let _verdict = ask_the_user(&mut setup, 1, resume_tool());

    let question = question(&mut setup).expect("a question");
    assert!(question.contains(LINE), "{question}");
    assert!(question.contains("The line that will run:"), "{question}");
    // It was looked up as the user: only that answer carries the line.
    let asked = lifts_and_lists(&mut setup);
    assert_eq!(asked, [Request::AgentSessions { profile: None }]);
    assert!(setup.core.for_clients.borrow().is_empty());
}

// Fails if `Workspace::resume_line_for_question` makes up a line where the
// core gave none, or the question stays silent about it.
#[gpui::test]
fn the_question_says_so_where_the_line_is_not_known(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // The core lists the session without a line, and then not at all.
    for sessions in [vec![past(None, false)], Vec::new()] {
        core_lists(&mut setup, sessions, false);
        let mut verdict = ask_the_user(&mut setup, 1, resume_tool());

        let question = question(&mut setup).expect("a question");
        assert!(
            question.contains("cannot show you the line that will run"),
            "{question}"
        );
        assert!(!question.contains("claude --resume"), "{question}");
        // The question goes, for the next round.
        setup.cx.simulate_keystrokes("escape");
        setup.cx.run_until_parked();
        let _ = answered(&mut verdict);
    }
}

// Fails if `agent_sessions_for_client` drops `marks_unknown` of the core's
// answer: a client would be given an empty list without the reason.
#[gpui::test]
fn the_window_hands_on_why_a_clients_list_is_empty(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, Vec::new(), true);

    let answer = carry(
        &mut setup,
        Tool::ListAgentSessions {
            profile: THIS_MACHINE.to_owned(),
        },
    );

    assert_eq!(
        answer,
        Ok(Carried::AgentSessions {
            connected: true,
            readable: true,
            sessions: Vec::new(),
            more: 0,
            marks_unknown: true,
        })
    );
}

/// Asks the window what the gate asks before a client's resume: whether it
/// can show the line.
fn shows_line(setup: &mut Setup) -> bool {
    let (answer, mut shown) = tokio::sync::oneshot::channel();
    let session = [THIS_MACHINE.to_owned(), PROJECT.to_owned(), ID.to_owned()];
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::ResumeLine { session, answer }, window, cx)
        });
    setup.cx.run_until_parked();
    shown.try_recv().expect("the window answered")
}

// Fails if `Workspace::resume_line_shown`
// (`src/workspace/past_sessions/for_clients.rs`) says yes without a line of
// the core's (answer `true` whatever was found), or does not keep the line
// for the question that follows (the question would ask the core again and
// could show another).
#[gpui::test]
fn the_window_says_yes_to_the_gate_only_for_a_line_it_will_show(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // No line, no session: no.
    core_lists(&mut setup, vec![past(None, false)], false);
    assert!(!shows_line(&mut setup));
    core_lists(&mut setup, Vec::new(), false);
    assert!(!shows_line(&mut setup));

    core_lists(&mut setup, vec![past(Some(LINE), false)], false);
    setup.core.take();
    assert!(shows_line(&mut setup));
    assert_eq!(
        lifts_and_lists(&mut setup),
        [Request::AgentSessions { profile: None }]
    );
    assert!(setup.core.for_clients.borrow().is_empty());

    // The question that follows shows that very line, whatever the core
    // would say by now, and asks nobody again.
    core_lists(&mut setup, Vec::new(), false);
    let _verdict = ask_the_user(&mut setup, 1, resume_tool());
    let question = question(&mut setup).expect("a question");
    assert!(question.contains(LINE), "{question}");
    assert!(lifts_and_lists(&mut setup).is_empty());
}
