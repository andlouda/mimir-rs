//! Which pane gets the line that resumes an earlier session, and until
//! when (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen fortsetzen";
//! findings RS-1, RS-2 and RS-5 of the review of 24 December 2026): the
//! wish belongs to its own connect, goes with the user's answer to the
//! pane that answer opens, and ends by the clock or when the user types
//! first.
//!
//! The core is a double that holds its answers back where a test says so.
//! Above each test stands the line of the program to revert to see it fail.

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
    for part in ["claude", "--resume", "cd ", DIRECTORY, TYPED, NEWEST, PROJECT] {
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
    press(setup, &format!("sessions-machine-{machine}"));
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
fn the_pane_of_its_own_connect_gets_the_line_however_long_the_login_takes(
    cx: &mut TestAppContext,
) {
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
