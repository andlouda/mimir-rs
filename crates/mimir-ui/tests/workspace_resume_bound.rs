//! What binds a resume to what the user saw and where it may go
//! (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen fortsetzen";
//! findings R3-M1, R3-M2 and R3-M6 of the review of 25 December 2026): the
//! line that was shown travels with every request, a question without the
//! line takes no yes, a session that ran isolated comes back isolated, a
//! wish that waits at a question has its time, and a pane on a host that
//! took a password is followed by one more pane.
//!
//! The core is a double. No test waits by the wall clock: the clock of the
//! window is moved. Above each test stands the line of the program to
//! revert to see it fail.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use std::time::Duration;

use mimir_proto::control::THIS_MACHINE;
use mimir_proto::{MarksUnknown, PastSession};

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

/// What the core says of the earlier sessions from now on.
fn core_lists(setup: &mut Setup, sessions: Vec<PastSession>, why: Option<MarksUnknown>) {
    *setup.core.past_sessions.borrow_mut() = Some(Response::AgentSessions {
        connected: true,
        readable: true,
        sessions,
        more: 0,
        marks_unknown: why.is_some(),
        marks_why: why,
    });
}

fn typing_of(pane: u64, expected: Option<&str>) -> Request {
    Request::TypeResume {
        pane: PaneId(pane),
        project: PROJECT.to_owned(),
        session: ID.to_owned(),
        expected: expected.map(|line| Said::new(line.to_owned())),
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

fn pass(setup: &mut Setup, time: Duration) {
    setup.cx.executor().advance_clock(time);
    setup.cx.run_until_parked();
}

/// Opens the page, chooses the machine at this place and presses the
/// action of its first session.
fn resume_on(setup: &mut Setup, machine: usize) {
    setup.cx.simulate_keystrokes("ctrl-shift-g");
    setup.cx.run_until_parked();
    press(setup, &format!("sessions-machine-{machine}"));
    setup.core.take();
    press(setup, "sessions-resume-0");
}

fn not_yet() -> Response {
    Response::Error {
        code: ErrorCode::Unavailable,
        message: "the shell of the pane does not wait at its prompt: nothing was typed".to_owned(),
    }
}

fn refused_for_good() -> Response {
    Response::Error {
        code: ErrorCode::Invalid,
        message: "something was typed into the pane before: the line was not sent".to_owned(),
    }
}

fn names_no_command(text: &str) {
    for part in ["claude", "--resume", "cd ", "/home/u/proj", ID, PROJECT] {
        assert!(!text.contains(part), "{part:?} in {text:?}");
    }
}

fn resume_tool() -> Tool {
    Tool::ResumeAgentSession {
        profile: THIS_MACHINE.to_owned(),
        project: PROJECT.to_owned(),
        session: ID.to_owned(),
        name: None,
    }
}

// R3-M1. Fails if `Workspace::type_resume` in
// `src/workspace/past_sessions.rs` sends the request without `expected`,
// or with anything but the line the row showed (`resume_terms` in
// `src/sessions_page/records.rs`: clean or cut the line there and this
// fails).
#[gpui::test]
fn the_request_to_type_carries_the_line_the_row_showed_as_the_core_gave_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    // A line with what a row would write another way when it shows it.
    let odd = "cd '/home/u/my  proj'\\''s' && claude --resume 0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
    core_lists(&mut setup, vec![past(Some(odd), false)], None);

    resume_on(&mut setup, 0);
    setup.announce(3);

    assert_eq!(typings(&mut setup), [typing_of(3, Some(odd))]);
}

// R3-M1. Fails if a row without a line sends a line of the window's own
// making (anything but `None` where the core gave none): the window never
// builds one.
#[gpui::test]
fn a_row_that_showed_no_line_asks_first_and_sends_none(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(None, false)], None);

    resume_on(&mut setup, 0);
    // The page asks before anything opens.
    assert!(typings(&mut setup).is_empty());
    press(&mut setup, "sessions-ask-yes");
    setup.announce(3);

    assert_eq!(typings(&mut setup), [typing_of(3, None)]);
}

// R3-M1. Fails if the window goes on or says nothing when the core refuses
// a line that differs from the one shown (treat `ErrorCode::Invalid` like
// "not yet" in the loop of `type_resume`).
#[gpui::test]
fn a_line_that_is_another_by_now_starts_nothing_and_the_notice_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(Some(LINE), false)], None);
    // The file names another directory by the time the core reads it.
    *setup.core.resume_expects.borrow_mut() =
        Some("cd '/home/u-proj' && claude --resume x".to_owned());

    resume_on(&mut setup, 0);
    setup.announce(3);
    pass(&mut setup, Duration::from_secs(300));

    // Asked once, with the line that was shown, and not again.
    assert_eq!(typings(&mut setup), [typing_of(3, Some(LINE))]);
    let notice = notice_of(&mut setup).expect("the window says that nothing was started");
    assert!(says_a_failure(&mut setup));
    assert!(notice.contains("pane 3"), "{notice}");
    names_no_command(&notice);
}

// R3-M1. Fails if `answer_question` in `src/workspace/access.rs` takes a
// yes for a resume whose line does not stand in the question (drop the
// look at `resume_line_unread`).
#[gpui::test]
fn a_question_about_a_resume_takes_no_yes_while_its_line_is_not_shown(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(None, false)], None);
    let mut verdict = ask_the_user(&mut setup, 1, resume_tool());
    let_the_question_be_read(&mut setup);
    assert!(question(&mut setup)
        .expect("a question")
        .contains("cannot show you the line that will run"));

    // The key and the button for yes, as often as one likes.
    for _ in 0..3 {
        setup.cx.simulate_keystrokes("ctrl-shift-y");
        setup.cx.run_until_parked();
        let at = painted_at(&mut setup, "ai-question-allow").expect("the place of the yes");
        setup.cx.simulate_click(at.center(), Modifiers::none());
        setup.cx.run_until_parked();
        pass(&mut setup, Duration::from_secs(2));
    }
    assert_eq!(answered(&mut verdict), None);
    assert!(question(&mut setup).is_some());

    // A no counts as ever.
    let at = painted_at(&mut setup, "ai-question-refuse").expect("the no");
    setup.cx.simulate_click(at.center(), Modifiers::none());
    setup.cx.run_until_parked();
    assert_eq!(answered(&mut verdict), Some(false));
}

// R3-M1. Fails if `Workspace::resume_for_client` in
// `src/workspace/past_sessions/for_clients.rs` opens a pane for a call
// whose line was never shown (drop the arm `None if wanted.line.is_none()`).
#[gpui::test]
fn no_pane_opens_for_a_clients_resume_whose_line_was_not_shown(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(Some(LINE), false)], None);
    setup.core.take();

    // No question stood for it: the window looked no line up.
    let answer = carry(&mut setup, resume_tool());

    assert_eq!(
        answer.map_err(|refusal| refusal.code),
        Err(RefusalCode::Invalid)
    );
    let requests = setup.core.take();
    assert!(
        !requests.iter().any(|request| matches!(
            request,
            Request::OpenPane { .. } | Request::OpenSshPane { .. } | Request::TypeResume { .. }
        )),
        "{requests:?}"
    );
}

// R3-M2. Fails if `Workspace::type_resume` no longer isolates the pane of a
// wish that is to begin isolated (drop `self.set_isolated(pane, true, cx)`),
// or does so only after the core was asked.
#[gpui::test]
fn a_session_that_ran_isolated_comes_back_in_an_isolated_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(Some(LINE), true)], None);
    // The core does not answer the request to type: what holds when the
    // request is out holds before any answer.
    setup.core.typing_held.set(true);
    setup.cx.simulate_keystrokes("ctrl-shift-g");
    setup.cx.run_until_parked();
    // The row says so before the click.
    let label = mimir_ui::text("sessions.resume_isolated", "en");
    assert!(label.contains("isolated"), "{label}");
    setup.core.take();
    press(&mut setup, "sessions-resume-0");
    setup.announce(3);

    assert_eq!(typings(&mut setup), [typing_of(3, Some(LINE))]);
    assert_eq!(isolated(&mut setup), [3]);
}

// R3-M2. Fails if every resume isolates its pane (drop the look at
// `wanted.isolated`), or if `SessionsPage::resume_terms` no longer says
// "isolated" while the marks are unknown.
#[gpui::test]
fn a_session_without_the_mark_opens_as_ever_unless_the_marks_are_unknown(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(Some(LINE), false)], None);
    resume_on(&mut setup, 0);
    setup.announce(3);
    assert_eq!(typings(&mut setup).len(), 1);
    assert!(isolated(&mut setup).is_empty());

    // The vault is locked: Mimir cannot tell, so the next pane is isolated.
    core_lists(
        &mut setup,
        vec![past(Some(LINE), false)],
        Some(MarksUnknown::VaultLocked),
    );
    resume_on(&mut setup, 0);
    setup.announce(4);
    assert_eq!(typings(&mut setup).len(), 1);
    assert_eq!(isolated(&mut setup), [4]);
}

/// Two profiles, a pane of the build box (3) so that its machine stands on
/// the page, and one session there.
fn with_a_pane_on_the_build_box<'a>(cx: &'a mut TestAppContext) -> Setup<'a> {
    let mut setup = with_two_profiles(cx);
    let id = build_box().id;
    choose_in_sidebar(&mut setup, SidebarEvent::ConnectRequested { profile: id });
    setup.announce(3);
    core_lists(&mut setup, vec![past(Some(LINE), false)], None);
    setup
}

fn host_panes_asked(requests: &[Request]) -> usize {
    requests
        .iter()
        .filter(|request| matches!(request, Request::OpenSshPane { .. }))
        .count()
}

// R3-M6. Fails if `Workspace::user_typed_into` ends the wish of a pane on
// a host (hand `false` for `on_host` to `Past::typed_first`), or if the
// window does not go on to one more pane when the core then refuses the
// first (drop the look at `goes_on_after_text` in the loop of
// `type_resume`).
#[gpui::test]
fn a_password_typed_in_the_new_pane_on_a_host_leads_to_one_more_pane(cx: &mut TestAppContext) {
    let mut setup = with_a_pane_on_the_build_box(cx);
    setup.core.resume_answers.borrow_mut().extend([
        not_yet(),
        not_yet(),
        // After the password the core takes no line for this pane.
        refused_for_good(),
    ]);
    resume_on(&mut setup, 1);
    setup.announce(4);
    assert_eq!(typings(&mut setup), [typing_of(4, Some(LINE))]);

    // The user types the password `ssh` asks for in pane 4.
    setup.cx.simulate_input("not-a-real-password");
    setup.cx.run_until_parked();
    // The wish stands, and nothing is said yet.
    assert_eq!(notice_of(&mut setup), None);

    // The login is over once the shell of pane 4 waits.
    setup.core.shell_waits.set(Some(Some(true)));
    pass(&mut setup, Duration::from_secs(3));

    let requests = setup.core.take();
    assert!(
        requests
            .iter()
            .any(|request| matches!(request, Request::ShellWaits { pane: PaneId(4) })),
        "{requests:?}"
    );
    assert_eq!(host_panes_asked(&requests), 1, "{requests:?}");
    let notice = notice_of(&mut setup).expect("the window says what it did");
    assert!(notice.contains("one more pane"), "{notice}");
    names_no_command(&notice);
    // The further pane gets the line, as the user's.
    setup.announce(5);
    pass(&mut setup, Duration::from_secs(1));
    assert!(setup.core.for_clients.borrow().is_empty());
}

// R3-M6. Fails if a further pane may be followed by a third
// (`second: wanted.again` dropped from the wish in `type_resume`, or
// `!wish.second` from `Past::goes_on_after_text`).
#[gpui::test]
fn the_one_further_pane_is_the_last(cx: &mut TestAppContext) {
    let mut setup = with_a_pane_on_the_build_box(cx);
    setup.core.shell_waits.set(Some(Some(true)));
    // Every answer to a request to type waits until the test gives it.
    setup.core.typing_held.set(true);
    resume_on(&mut setup, 1);
    setup.announce(4);
    setup.cx.simulate_input("x");
    setup.cx.run_until_parked();
    // The core takes no line for pane 4 after that text.
    setup.core.answer_held_typing(refused_for_good());
    pass(&mut setup, Duration::from_secs(3));
    let first = setup.core.take();
    assert_eq!(host_panes_asked(&first), 1, "{first:?}");

    // The same in the further pane (5): no third opens.
    setup.announce(5);
    setup.cx.simulate_input("x");
    setup.cx.run_until_parked();
    setup.core.answer_held_typing(refused_for_good());
    pass(&mut setup, Duration::from_secs(300));

    let later = setup.core.take();
    assert_eq!(host_panes_asked(&later), 0, "{later:?}");
    let notice = notice_of(&mut setup).expect("the window says that nothing was started");
    assert!(notice.contains("pane 5"), "{notice}");
}

// R3-M6. Fails if a wish that waits at a question has no end
// (`end_parked_wish_in_time` not called where the wish parks in
// `type_resume`): the answer half an hour later would still start the
// session.
#[gpui::test]
fn a_wish_that_waits_at_a_question_ends_with_its_time(cx: &mut TestAppContext) {
    use mimir_proto::ssh::{KnownHostsCheck, UnconfirmedWay, WayHop};
    let mut setup = with_a_pane_on_the_build_box(cx);
    setup.core.resume_answers.borrow_mut().extend([not_yet(), not_yet()]);
    resume_on(&mut setup, 1);
    setup.announce(4);
    // Pane 4 asks about its way and will never have a shell.
    setup.event(Event::PaneUnreached {
        pane: PaneId(4),
        failure: ConnectFailure::UnconfirmedWay {
            way: Box::new(UnconfirmedWay {
                host: WayHop {
                    user: "dev".to_owned(),
                    host: "10.6.6.6".to_owned(),
                    port: 22,
                },
                jumps: Vec::new(),
                why: mimir_proto::ProfileRestriction::VaultLocked,
                known_hosts: KnownHostsCheck::NotChecked,
                last: None,
                shell_settings: None,
                shell_diff: None,
            }),
        },
    });
    setup.event(Event::PaneExited {
        pane: PaneId(4),
        exit: Exit::Lost,
    });
    pass(&mut setup, Duration::from_secs(5));
    let wishes = |setup: &mut Setup| {
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.resume_wishes())
    };
    assert_eq!(wishes(&mut setup), 1);
    assert_eq!(notice_of(&mut setup), None);

    // Two minutes and a little: the wish is over, and the window says so.
    pass(&mut setup, Duration::from_secs(125));
    assert_eq!(wishes(&mut setup), 0);
    let notice = notice_of(&mut setup).expect("the window says that the time is over");
    assert!(notice.contains("pane 4"), "{notice}");
    assert!(notice.contains("question"), "{notice}");
    names_no_command(&notice);
}
