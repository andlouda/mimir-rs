//! What binds a resume to what the user saw and where it may go
//! (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen fortsetzen";
//! findings R3-M1, R3-M2 and R3-M6 of the review of 25 December 2026): the
//! line that was shown travels with every request, a session the core
//! wants resumed isolated comes back in an isolated pane, the window says
//! so when the records of isolated panes cannot be kept, a wish that waits
//! at a question has its time, and a pane on a host that took a password
//! is followed by one more pane.
//!
//! The core is a double. No test waits by the wall clock: the clock of the
//! window is moved. Above each test stands the line of the program to
//! revert to see it fail.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use std::time::Duration;

use mimir_proto::PastSession;

const PROJECT: &str = "-home-u-proj";
const ID: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const LINE: &str = "cd '/home/u/proj' && claude --resume 0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";

fn past(line: Option<&str>, resume_isolated: bool) -> PastSession {
    PastSession {
        project: PROJECT.to_owned(),
        session: ID.to_owned(),
        modified_ms: 1_800_000_000_000,
        size: 4096,
        directory: line.map(|_| "/home/u/proj".to_owned()),
        last_prompt: None,
        pane: None,
        resume_line: line.map(|line| Said::new(line.to_owned())),
        resume_isolated,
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
    // The machine the page opens at is chosen already.
    if painted_at(setup, &format!("sessions-machine-chosen-{machine}")).is_none() {
        press(setup, &format!("sessions-machine-{machine}"));
    }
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
    core_lists(&mut setup, vec![past(Some(odd), false)]);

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
    core_lists(&mut setup, vec![past(None, false)]);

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
    core_lists(&mut setup, vec![past(Some(LINE), false)]);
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

// R3-M2. Fails if `Workspace::type_resume` no longer isolates the pane of a
// wish that is to begin isolated (drop `self.decided_by_user(pane, true, cx)`),
// or does so only after the core was asked.
#[gpui::test]
fn a_session_the_core_wants_isolated_comes_back_in_an_isolated_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(Some(LINE), true)]);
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
    // Written down as what it is: Mimir did it, for want of proof. Fails if
    // the pane is not among the `unproven` ones there.
    let how = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.isolation_began(PaneId(3))
    });
    assert_eq!(how, mimir_proto::IsolatedHow::Unproven);
}

// R3-M2. Fails if every resume isolates its pane (drop the look at
// `wanted.isolated` in `Workspace::type_resume`), or if the window has a
// rule of its own beside the core's word (`resume_terms` in
// `src/sessions_page/records.rs` hands on `resume_isolated` and nothing
// else).
#[gpui::test]
fn a_session_the_core_lets_open_as_ever_is_not_isolated(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(Some(LINE), false)]);
    resume_on(&mut setup, 0);
    setup.announce(3);
    assert_eq!(typings(&mut setup).len(), 1);
    assert!(isolated(&mut setup).is_empty());

    // The same session, and now the core says "isolated": the next pane is.
    core_lists(&mut setup, vec![past(Some(LINE), true)]);
    resume_on(&mut setup, 0);
    setup.announce(4);
    assert_eq!(typings(&mut setup).len(), 1);
    assert_eq!(isolated(&mut setup), [4]);
}

// Fails if `handle_sessions_event` in `src/workspace/past_sessions.rs` no
// longer says in the notice line that the records of isolated panes cannot
// be kept when a session is resumed meanwhile (drop the look at
// `records_unusable`), or says it while they can.
#[gpui::test]
fn a_resume_while_the_records_cannot_be_kept_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let unusable = mimir_ui::text("notice.resume_records_unusable", "en");
    // While the records are kept, a resume says nothing of them.
    core_lists(&mut setup, vec![past(Some(LINE), false)]);
    resume_on(&mut setup, 0);
    setup.announce(3);
    assert_ne!(notice_of(&mut setup), Some(unusable.clone()));

    // They cannot be kept. The core's word on every row is "isolated"
    // then; the window adds nothing to it, and says what is the matter.
    core_lists(&mut setup, vec![past(Some(LINE), true)]);
    *setup.core.isolated_records.borrow_mut() = Some(Response::IsolatedPaneRecords {
        records: Vec::new(),
        more: false,
        usable: false,
        known_since_ms: None,
        unsealed: false,
    });
    resume_on(&mut setup, 0);
    setup.announce(4);

    let said = notice_of(&mut setup).expect("a notice");
    assert_eq!(said, unusable);
    names_no_command(&said);
    assert_eq!(isolated(&mut setup), [4]);
}

/// Two profiles, a pane of the build box (3) so that its machine stands on
/// the page, and one session there.
fn with_a_pane_on_the_build_box<'a>(cx: &'a mut TestAppContext) -> Setup<'a> {
    let mut setup = with_two_profiles(cx);
    let id = build_box().id;
    choose_in_sidebar(&mut setup, SidebarEvent::ConnectRequested { profile: id });
    setup.announce(3);
    core_lists(&mut setup, vec![past(Some(LINE), false)]);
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
    // The pane of the click itself.
    assert_eq!(host_panes_asked(&setup.core.take()), 1);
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
    setup
        .core
        .resume_answers
        .borrow_mut()
        .extend([not_yet(), not_yet()]);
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

// The order on every path (finding R5-L10 of the review of w-resume-5):
// the pane of a session that resumes isolated is isolated BEFORE the core
// is asked to type into it for the first time. The core refuses a line for
// a pane it was not told is isolated, and the program tells it of an
// isolation when the workspace tells its owner (`WorkspaceEvent::Isolated`,
// `main.rs`): so the telling has to come first.

/// Notes every isolation the workspace tells its owner from now on, each
/// with how many requests to type into that very pane the core had got by
/// then.
fn isolations_with_typings_before(setup: &mut Setup) -> Rc<RefCell<Vec<(u64, usize)>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let core = setup.core.clone();
    setup.cx.update(|_, cx| {
        let seen = seen.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            if let WorkspaceEvent::Isolated {
                pane,
                isolated: true,
            } = event
            {
                let before = core
                    .requests
                    .borrow()
                    .iter()
                    .filter(|request| {
                        matches!(request, Request::TypeResume { pane: asked, .. } if asked == pane)
                    })
                    .count();
                seen.borrow_mut().push((pane.0, before));
            }
        })
        .detach();
    });
    seen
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

/// Clicks an answer of the question in the pane, once it has stood.
fn answer(setup: &mut Setup, name: &str) {
    let_the_question_be_read(setup);
    let at = painted_at(setup, name).unwrap_or_else(|| panic!("no {name}"));
    setup.cx.simulate_click(at.center(), Modifiers::none());
    setup.cx.run_until_parked();
}

// R5-L10, this machine. Fails if `Workspace::type_resume` in
// `src/workspace/past_sessions.rs` isolates the pane only after it has
// asked the core (move `self.decided_by_user(pane, true, cx)` behind the
// first `this.client.send(request)`), or not at all.
#[gpui::test]
fn on_this_machine_the_pane_is_isolated_before_the_core_is_asked_to_type(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    core_lists(&mut setup, vec![past(Some(LINE), true)]);
    let seen = isolations_with_typings_before(&mut setup);

    resume_on(&mut setup, 0);
    setup.announce(3);

    assert_eq!(*seen.borrow(), [(3, 0)]);
    assert_eq!(typings(&mut setup), [typing_of(3, Some(LINE))]);
}

// R5-L10, a host. Fails if the pane a connect opens for a wish gets its
// first request before `type_resume` has isolated it (`connect_answered`
// in `src/workspace.rs` asking the core itself in the place of calling
// `type_resume`).
#[gpui::test]
fn on_a_host_the_pane_is_isolated_before_the_core_is_asked_to_type(cx: &mut TestAppContext) {
    let mut setup = with_a_pane_on_the_build_box(cx);
    core_lists(&mut setup, vec![past(Some(LINE), true)]);
    let seen = isolations_with_typings_before(&mut setup);

    resume_on(&mut setup, 1);
    setup.announce(4);

    assert_eq!(*seen.borrow(), [(4, 0)]);
    assert_eq!(typings(&mut setup), [typing_of(4, Some(LINE))]);
}

// R5-L10, a wish carried over a question. Fails if the wish that goes on
// to the pane the user's answer opens loses that it resumes isolated
// (`Past::wish_for_connect` handing on a `Wanted` with `isolated: false`),
// or if that pane is asked before it is isolated.
#[gpui::test]
fn the_pane_an_answer_opens_is_isolated_before_the_core_is_asked_to_type(cx: &mut TestAppContext) {
    let mut setup = with_a_pane_on_the_build_box(cx);
    core_lists(&mut setup, vec![past(Some(LINE), true)]);
    setup
        .core
        .resume_answers
        .borrow_mut()
        .extend([not_yet(), not_yet()]);
    let seen = isolations_with_typings_before(&mut setup);
    resume_on(&mut setup, 1);
    setup.announce(4);
    assert_eq!(typings(&mut setup), [typing_of(4, Some(LINE))]);

    asks_about_its_way(&mut setup, 4);
    answer(&mut setup, "way-answer-connect");

    // Both panes of the wish, each before its first request.
    assert_eq!(*seen.borrow(), [(4, 0), (5, 0)]);
    assert_eq!(typings(&mut setup), [typing_of(5, Some(LINE))]);
}

// R5-L10, the further pane after a password. Fails if the wish that goes
// on in one more pane loses that it resumes isolated (`isolated` dropped
// where `src/workspace/past_sessions/wishes.rs` makes the `Wanted` of the
// further pane), or if that pane is asked before it is isolated.
#[gpui::test]
fn the_further_pane_after_a_password_is_isolated_before_the_core_is_asked(cx: &mut TestAppContext) {
    let mut setup = with_a_pane_on_the_build_box(cx);
    core_lists(&mut setup, vec![past(Some(LINE), true)]);
    setup
        .core
        .resume_answers
        .borrow_mut()
        .extend([not_yet(), not_yet(), refused_for_good()]);
    let seen = isolations_with_typings_before(&mut setup);
    resume_on(&mut setup, 1);
    setup.announce(4);
    setup.cx.simulate_input("not-a-real-password");
    setup.cx.run_until_parked();
    setup.core.shell_waits.set(Some(Some(true)));
    pass(&mut setup, Duration::from_secs(3));
    setup.announce(5);
    pass(&mut setup, Duration::from_secs(1));

    assert_eq!(*seen.borrow(), [(4, 0), (5, 0)]);
    let typed = typings(&mut setup);
    assert!(typed.contains(&typing_of(5, Some(LINE))), "{typed:?}");
}
