//! Which pane gets the line that resumes an earlier session, and until
//! when (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen fortsetzen";
//! findings RS-1, RS-2 and RS-5 of the review of 24 December 2026): the
//! wish belongs to its own connect, goes with the user's answer to the
//! pane that answer opens, and ends by the clock or when the user types
//! first.
//!
//! The core is a double that holds its answers back where a test says so.
//! Above each test stands the line of the program to revert to see it fail.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use std::time::Duration;

use mimir_proto::PastSession;
use mimir_ui::workspace::ResumePatience;

const PROJECT: &str = "-home-u-proj";
const NEWEST: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const OLDER: &str = "1c8e2d0f-6b40-4d32-8e9f-806b6c5d4e3f";
const DIRECTORY: &str = "/home/u/proj";
const TYPED: &str = "fix the failing test";

fn past(id: &str) -> PastSession {
    PastSession {
        project: PROJECT.to_owned(),
        session: id.to_owned(),
        modified_ms: 1_800_000_000_000,
        size: 4096,
        directory: Some(DIRECTORY.to_owned()),
        last_prompt: Some(Said::new(TYPED.to_owned())),
        pane: None,
        // The row shows the line, so the click is the yes.
        resume_line: Some(Said::new(format!(
            "cd '/home/u/proj' && claude --resume {id}"
        ))),
        resume_isolated: false,
    }
}

/// What the core says of the earlier sessions from now on.
fn core_lists(setup: &mut Setup, id: &str) {
    *setup.core.past_sessions.borrow_mut() = Some(Response::AgentSessions {
        connected: true,
        readable: true,
        sessions: vec![past(id)],
        more: 0,
    });
}

fn not_yet() -> Response {
    Response::Error {
        code: ErrorCode::Unavailable,
        message: "the shell of the pane does not wait at its prompt: nothing was typed".into(),
    }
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

fn pass(setup: &mut Setup, time: Duration) {
    setup.cx.executor().advance_clock(time);
    setup.cx.run_until_parked();
}

/// Every 10 ms for 20 ms, then every 50 ms, 120 ms in all.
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

fn names_no_command(text: &str) {
    for part in [
        "claude", "--resume", "cd ", DIRECTORY, TYPED, NEWEST, PROJECT,
    ] {
        assert!(!text.contains(part), "{part:?} in {text:?}");
    }
}

fn connect_in_sidebar(setup: &mut Setup, profile: &str) {
    choose_in_sidebar(
        setup,
        SidebarEvent::ConnectRequested {
            profile: profile.to_owned(),
        },
    );
}

/// Opens the page, chooses the machine at this place among the machines
/// and presses "Resume" at its first session. The requests so far are
/// taken first.
fn resume_on(setup: &mut Setup, machine: usize) {
    setup.cx.simulate_keystrokes("ctrl-shift-g");
    setup.cx.run_until_parked();
    // The machine the page opens at is chosen already.
    if painted_at(setup, &format!("sessions-machine-chosen-{machine}")).is_none() {
        press(setup, &format!("sessions-machine-{machine}"));
    }
    setup.core.take();
    press(setup, "sessions-resume-0");
}

/// Two profiles, a pane of the build box (3) so that its machine stands on
/// the page, and one session there.
fn with_a_pane_on_the_build_box<'a>(cx: &'a mut TestAppContext) -> (Setup<'a>, String) {
    let mut setup = with_two_profiles(cx);
    let id = build_box().id;
    connect_in_sidebar(&mut setup, &id);
    setup.announce(3);
    core_lists(&mut setup, NEWEST);
    (setup, id)
}

/// Begins a call of a client and hands back where its answer will be.
fn begin(
    setup: &mut Setup,
    tool: Tool,
) -> tokio::sync::oneshot::Receiver<Result<Carried, Refusal>> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    answer
}

fn host_panes_asked(requests: &[Request]) -> usize {
    requests
        .iter()
        .filter(|request| matches!(request, Request::OpenSshPane { .. }))
        .count()
}

// RS-1. Fails if the wish is kept by profile again and taken by whichever
// connect of that profile answers next: in `src/workspace.rs`,
// `connect_answered`, move `self.past.wish_for_connect(by_client)` into the
// closure that reads the core's answer and let `Workspace::resume` in
// `src/workspace/past_sessions.rs` leave `self.past.next` standing where it
// was not taken.
#[gpui::test]
fn the_users_line_never_lands_in_a_pane_a_client_opened(cx: &mut TestAppContext) {
    let (mut setup, id) = with_a_pane_on_the_build_box(cx);
    // A client's `connect_profile` for the same host is on its way: the
    // user said yes, `ssh` still asks for the password.
    setup.core.host_panes_held.set(true);
    let mut client = begin(
        &mut setup,
        Tool::ConnectProfile {
            profile: id.clone(),
            name: None,
        },
    );
    assert!(client.try_recv().is_err());

    resume_on(&mut setup, 1);

    // No second connect, and the window says why nothing happened.
    let requests = setup.core.take();
    assert_eq!(host_panes_asked(&requests), 0, "{requests:?}");
    let notice = notice_of(&mut setup).expect("the window says that nothing was opened");
    assert!(says_a_failure(&mut setup));
    assert!(notice.contains("connection"), "{notice}");
    names_no_command(&notice);
    for locale in ["en", "de"] {
        names_no_command(&mimir_ui::text("notice.resume_connecting", locale));
    }

    // The client's pane opens. Nothing is typed into it, now or later.
    let pane = setup.core.open_held_host_pane(0);
    setup.cx.run_until_parked();
    setup.announce(pane);
    assert_eq!(client.try_recv(), Ok(Ok(Carried::Opened { pane })));
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());

    // Nor into the next pane of the profile: nothing was kept.
    setup.core.host_panes_held.set(false);
    connect_in_sidebar(&mut setup, &id);
    setup.announce(pane + 1);
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());
}

// RS-1. Fails for the same change as the test above: the wish would ride
// on the user's other connect, which was not made for it.
#[gpui::test]
fn nor_in_a_pane_that_another_connect_of_the_user_opens(cx: &mut TestAppContext) {
    let (mut setup, id) = with_a_pane_on_the_build_box(cx);
    setup.core.host_panes_held.set(true);
    connect_in_sidebar(&mut setup, &id);

    resume_on(&mut setup, 1);

    let requests = setup.core.take();
    assert_eq!(host_panes_asked(&requests), 0, "{requests:?}");
    assert!(notice_of(&mut setup).is_some());
    let pane = setup.core.open_held_host_pane(0);
    setup.cx.run_until_parked();
    setup.announce(pane);
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());
}

// RS-1. Fails if `Past::wish_for_connect` in
// `src/workspace/past_sessions.rs` hands the wish to nobody (return
// `None`), or if `connect_answered` no longer gives the pane it opened to
// `type_resume`.
#[gpui::test]
fn the_pane_of_its_own_connect_gets_the_line_however_long_the_login_takes(cx: &mut TestAppContext) {
    let (mut setup, _) = with_a_pane_on_the_build_box(cx);
    setup.core.host_panes_held.set(true);

    resume_on(&mut setup, 1);

    let requests = setup.core.take();
    assert_eq!(host_panes_asked(&requests), 1, "{requests:?}");
    assert_eq!(notice_of(&mut setup), None);
    // The login takes its time; nothing is asked meanwhile.
    pass(&mut setup, Duration::from_secs(600));
    assert!(typings(&mut setup).is_empty());

    let pane = setup.core.open_held_host_pane(0);
    setup.cx.run_until_parked();
    assert_eq!(typings(&mut setup), [typing_of(pane, NEWEST)]);
    assert!(setup.core.for_clients.borrow().is_empty());
}

// RS-1. Fails if the wish is kept in one place for all connects that are
// on their way (make `Past::next` outlive the call of `connect` in
// `Workspace::resume`): the answer that comes first would take the wish of
// the other.
#[gpui::test]
fn two_wishes_for_two_hosts_each_reach_the_pane_of_their_own_connect(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    let (build, stage) = (build_box().id, staging().id);
    connect_in_sidebar(&mut setup, &build);
    setup.announce(3);
    connect_in_sidebar(&mut setup, &stage);
    setup.announce(4);
    setup.core.host_panes_held.set(true);

    // The machines stand in the order of the profiles: this machine, the
    // build box, staging.
    core_lists(&mut setup, NEWEST);
    resume_on(&mut setup, 1);
    core_lists(&mut setup, OLDER);
    resume_on(&mut setup, 2);
    setup.core.take();

    // The connect that was asked for last answers first.
    let of_stage = setup.core.open_held_host_pane(1);
    setup.cx.run_until_parked();
    assert_eq!(typings(&mut setup), [typing_of(of_stage, OLDER)]);
    let of_build = setup.core.open_held_host_pane(0);
    setup.cx.run_until_parked();
    assert_eq!(typings(&mut setup), [typing_of(of_build, NEWEST)]);
}

/// The pane asks where its profile, whose seal does not count, leads, and
/// its program has ended: the question stands in it.
fn asks_about_its_way(setup: &mut Setup, pane: u64) {
    use mimir_proto::ssh::{KnownHostsCheck, UnconfirmedWay, WayHop};
    setup.event(Event::PaneUnreached {
        pane: PaneId(pane),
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
        pane: PaneId(pane),
        exit: Exit::Lost,
    });
    assert!(painted_at(setup, "way-question").is_some());
}

/// The pane asks which keys its login may offer.
fn asks_about_other_keys(setup: &mut Setup, pane: u64) {
    setup.event(Event::PaneUnreached {
        pane: PaneId(pane),
        failure: ConnectFailure::OtherKeys {
            offered: vec!["/home/dev/.ssh/id_work".to_owned()],
            blocked: None,
            hops: Vec::new(),
        },
    });
    setup.event(Event::PaneExited {
        pane: PaneId(pane),
        exit: Exit::Lost,
    });
    assert!(painted_at(setup, "keys-question").is_some());
}

/// How many wishes to have a line typed the window holds.
fn wishes(setup: &mut Setup) -> usize {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.resume_wishes())
}

/// Clicks an answer of the question in the pane, once it has stood.
fn answer(setup: &mut Setup, name: &str) {
    let_the_question_be_read(setup);
    let at = painted_at(setup, name).unwrap_or_else(|| panic!("no {name}"));
    setup.cx.simulate_click(at.center(), Modifiers::none());
    setup.cx.run_until_parked();
}

/// A resume on the build box whose pane (4) the core has opened; the
/// first request to type into it is answered "not yet".
fn resumed_in_a_pane_that_will_ask<'a>(cx: &'a mut TestAppContext) -> Setup<'a> {
    let (mut setup, _) = with_a_pane_on_the_build_box(cx);
    setup
        .core
        .resume_answers
        .borrow_mut()
        .extend([not_yet(), not_yet()]);
    resume_on(&mut setup, 1);
    setup.announce(4);
    assert_eq!(typings(&mut setup), [typing_of(4, NEWEST)]);
    setup
}

// RS-2. Fails if `Past::wish_for_connect` in
// `src/workspace/past_sessions.rs` no longer hands on the wish of the pane
// that asked (return `own` alone), or if the loop of
// `Workspace::type_resume` goes on asking for a pane that asks before its
// login (drop the branch that returns `Step::Park`).
#[gpui::test]
fn the_wish_goes_with_the_users_yes_to_the_pane_that_answer_opens(cx: &mut TestAppContext) {
    let mut setup = resumed_in_a_pane_that_will_ask(cx);
    asks_about_its_way(&mut setup, 4);
    // While the question stands the core is not asked: no shell comes in
    // this pane. (A minute, not a quarter of an hour: since finding R3-M6
    // a wish that waits at a question has the two minutes of every wish;
    // `tests/workspace_resume_bound.rs` holds what happens after them.)
    pass(&mut setup, Duration::from_secs(60));
    assert!(typings(&mut setup).is_empty());
    assert_eq!(notice_of(&mut setup), None);

    answer(&mut setup, "way-answer-connect");

    let requests = setup.core.take();
    assert!(
        requests.iter().any(|request| matches!(
            request,
            Request::ConnectUnconfirmed {
                pane: PaneId(4),
                test: false,
                ..
            }
        )),
        "{requests:?}"
    );
    // The pane the answer opened gets the line; the one that asked gets
    // nothing more.
    let typed: Vec<_> = requests
        .into_iter()
        .filter(|request| matches!(request, Request::TypeResume { .. }))
        .collect();
    assert_eq!(typed, [typing_of(5, NEWEST)]);
    setup.announce(5);
    pass(&mut setup, Duration::from_secs(300));
    assert_eq!(typings(&mut setup), [typing_of(5, NEWEST)]);
    assert_eq!(notice_of(&mut setup), None);
    assert!(setup.core.for_clients.borrow().is_empty());
}

// RS-2. Fails if the wish of a pane that asked is taken without ending it
// there (`self.typing.get(&pane)` in the place of `remove` in
// `Past::wish_for_connect`): a second question in a row would find the old
// wish, or none.
#[gpui::test]
fn the_wish_goes_on_through_two_questions_in_a_row(cx: &mut TestAppContext) {
    let mut setup = resumed_in_a_pane_that_will_ask(cx);
    // In a small pane the longer question scrolls: room for all its answers.
    setup.cx.simulate_resize(size(px(1800.), px(2400.)));
    asks_about_its_way(&mut setup, 4);
    pass(&mut setup, Duration::from_secs(5));
    answer(&mut setup, "way-answer-connect");
    setup.announce(5);
    // The pane of the answer is told "not yet" and then asks itself.
    assert_eq!(typings(&mut setup), [typing_of(5, NEWEST)]);
    asks_about_other_keys(&mut setup, 5);
    pass(&mut setup, Duration::from_secs(5));
    assert!(typings(&mut setup).is_empty());

    answer(&mut setup, "keys-answer-as-configured");

    let requests = setup.core.take();
    let typed = |request: &&Request| matches!(request, Request::TypeResume { .. });
    let typed: Vec<_> = requests.iter().filter(typed).collect();
    assert_eq!(typed, [&typing_of(6, NEWEST)], "{requests:?}");
    setup.announce(6);
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());
}

// RS-2. Fails if `answer_way` in `src/workspace/unreached.rs` no longer
// ends the wish where the user says no (drop `self.past.end_wish(pane)`),
// or if a wish outlives its pane (drop the `retain` in
// `Workspace::type_resume`).
#[gpui::test]
fn a_no_or_a_closed_pane_ends_the_wish_without_a_word(cx: &mut TestAppContext) {
    let mut setup = resumed_in_a_pane_that_will_ask(cx);
    asks_about_its_way(&mut setup, 4);
    pass(&mut setup, Duration::from_secs(5));

    answer(&mut setup, "way-answer-cancel");

    // Nothing waits any more, and the next pane of the profile is a plain
    // one.
    assert_eq!(wishes(&mut setup), 0);
    let id = build_box().id;
    connect_in_sidebar(&mut setup, &id);
    setup.announce(5);
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());
    assert_eq!(notice_of(&mut setup), None);
}

// RS-2. Fails if a wish that waits at a pane is still handed on after that
// pane was closed and another resume began (drop the `retain` in
// `Workspace::type_resume`).
#[gpui::test]
fn a_wish_that_waited_at_a_pane_goes_with_that_pane(cx: &mut TestAppContext) {
    let mut setup = resumed_in_a_pane_that_will_ask(cx);
    asks_about_its_way(&mut setup, 4);
    pass(&mut setup, Duration::from_secs(5));
    setup.event(Event::PaneClosed { pane: PaneId(4) });

    // Another session is resumed on this machine: pane 5.
    core_lists(&mut setup, OLDER);
    resume_on(&mut setup, 0);
    setup.announce(5);
    pass(&mut setup, Duration::from_secs(5));
    let typed = typings(&mut setup);
    assert!(
        typed.iter().all(|request| *request == typing_of(5, OLDER)) && !typed.is_empty(),
        "{typed:?}"
    );
    assert_eq!(wishes(&mut setup), 0);
}

/// A resume on this machine whose pane (3) is open.
fn resumed_on_this_machine(setup: &mut Setup) {
    core_lists(setup, NEWEST);
    resume_on(setup, 0);
    setup.announce(3);
}

// RS-5. Fails if the loop of `Workspace::type_resume` counts its rests
// again instead of the clock (`rested += rest` in the place of
// `clock.now().duration_since(began)`): a core that is slow to answer
// would be asked for as many tries as ever, long after the time is over.
#[gpui::test]
fn the_time_of_a_wish_is_counted_by_the_clock_with_what_the_core_takes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    short_patience(&mut setup);
    // The core takes 100 ms to say "not yet": nearly the whole time of the
    // wish (120 ms), and far more than a rest.
    setup.core.typing_held.set(true);
    resumed_on_this_machine(&mut setup);
    assert_eq!(typings(&mut setup).len(), 1);
    pass(&mut setup, Duration::from_millis(100));
    setup.core.answer_held_typing(not_yet());
    setup.cx.run_until_parked();

    // 20 ms are left, and they pass. One try was made; counted by its
    // rests the window would have four more to go. Nothing is asked any
    // more, and the window says so.
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());
    assert!(setup.core.held_typings.borrow().is_empty());
    let notice = notice_of(&mut setup).expect("the window says that nothing was typed");
    assert!(notice.contains("pane 3"), "{notice}");
    names_no_command(&notice);
    assert_eq!(wishes(&mut setup), 0);
}

// RS-5. Fails if `Workspace::user_typed_into` in
// `src/workspace/past_sessions.rs` no longer ends the wish (drop
// `self.past.typed_first(pane)`), or if `send_input` in
// `src/workspace/held_input.rs` no longer calls it.
#[gpui::test]
fn the_first_input_of_the_user_ends_the_wish_and_the_window_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup
        .core
        .resume_answers
        .borrow_mut()
        .extend(vec![not_yet(); 50]);
    resumed_on_this_machine(&mut setup);
    pass(&mut setup, Duration::from_secs(2));
    assert!(!typings(&mut setup).is_empty());

    // The user types into the pane while the shell does not wait yet.
    setup.cx.simulate_input("ls");
    setup.cx.run_until_parked();

    let requests = setup.core.take();
    assert!(
        requests.iter().any(|request| matches!(
            request,
            Request::Input {
                pane: PaneId(3),
                ..
            }
        )),
        "the input goes its way: {requests:?}"
    );
    let notice = notice_of(&mut setup).expect("the window says that nothing was typed");
    assert!(says_a_failure(&mut setup));
    assert!(notice.contains("pane 3"), "{notice}");
    assert!(notice.contains("first"), "{notice}");
    names_no_command(&notice);
    for locale in ["en", "de"] {
        names_no_command(&mimir_ui::text("notice.resume_typed_first", locale));
    }
    // No line follows the user's own, now or later.
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());
    assert_eq!(wishes(&mut setup), 0);
}

// RS-5. Fails if the arm for `TerminalViewEvent::Paste` in
// `src/workspace.rs` no longer calls `user_typed_into`: pasted text is the
// user's input like typed text.
#[gpui::test]
fn pasted_text_ends_the_wish_like_typed_text(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup
        .core
        .resume_answers
        .borrow_mut()
        .extend(vec![not_yet(); 50]);
    resumed_on_this_machine(&mut setup);
    pass(&mut setup, Duration::from_secs(2));
    setup.core.take();

    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("make test".to_owned()));
    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.cx.run_until_parked();

    let requests = setup.core.take();
    assert!(
        requests.iter().any(|request| matches!(
            request,
            Request::Paste {
                pane: PaneId(3),
                ..
            }
        )),
        "{requests:?}"
    );
    pass(&mut setup, Duration::from_secs(300));
    assert!(typings(&mut setup).is_empty());
    assert_eq!(wishes(&mut setup), 0);
}
