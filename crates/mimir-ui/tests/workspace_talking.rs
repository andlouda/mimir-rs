//! The workspace: talking to the agent in a pane in auto mode
//! (`docs/SPEC.md`, "Mit dem Programm im Pane sprechen"). On only for an
//! agent the core proves, only in a pane in auto mode on this machine and
//! only after its own bar; off at once; marked where auto mode is marked.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::access::Widening;
use mimir_proto::{AgentInFront, AgentProgram, InFront};
use mimir_ui::ai_page::AiState;
use mimir_ui::workspace::{ToggleAutoMode, ToggleTalking};

const CODEX: AgentInFront = AgentInFront {
    program: AgentProgram::Codex,
    process: 4711,
    started: 9,
};
/// Another process of the same program.
const LATER: AgentInFront = AgentInFront {
    started: 10,
    ..CODEX
};

/// The owner tells the workspace this state.
fn says(setup: &mut Setup, state: AiState) {
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
}

fn auto_in(panes: &[u64], talking: &[u64]) -> AiState {
    AiState {
        auto_mode: panes.iter().copied().collect(),
        auto_talking: talking.iter().map(|pane| (*pane, CODEX)).collect(),
        ..access_on()
    }
}

fn talks(pane: u64, with: Option<AgentInFront>) -> WorkspaceEvent {
    WorkspaceEvent::Talking {
        pane: PaneId(pane),
        with,
    }
}

fn wanted(pane: u64) -> Widening {
    Widening::Talking { pane, with: CODEX }
}

fn toggle(setup: &mut Setup) {
    setup.cx.dispatch_action(ToggleTalking);
    // The core is asked who sits there first.
    setup.cx.run_until_parked();
}

fn asked(setup: &mut Setup) -> Option<Widening> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked())
}

fn note(setup: &mut Setup) -> String {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("the window says something")
}

fn in_talking(setup: &mut Setup, pane: u64) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.in_talking(PaneId(pane)))
}

/// The next round of the agents.
fn round(setup: &mut Setup) {
    setup
        .cx
        .executor()
        .advance_clock(mimir_ui::workspace::AGENTS_EVERY + std::time::Duration::from_millis(50));
    setup.cx.run_until_parked();
}

/// The production change this fails for: talking going on at a key press,
/// with the bar of auto mode or for another agent than the one the bar
/// named; or going off only after a question.
#[gpui::test]
fn it_goes_on_after_its_own_bar_and_off_at_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.in_front.set(InFront::Agent(CODEX));
    says(&mut setup, auto_in(&[2], &[]));
    let events = told(&mut setup);

    toggle(&mut setup);
    toggle(&mut setup);
    assert_eq!(decided(&events), [], "nothing at a key press");
    assert_eq!(asked(&mut setup), Some(wanted(2)));
    // Another one sits there by the time of the yes: the yes is still for
    // the one that was named, and the gate finds that it is gone.
    setup.core.in_front.set(InFront::Agent(LATER));
    confirm_lift(&mut setup);
    assert_eq!(
        decided(&events),
        [confirmed_by_click(wanted(2)), talks(2, Some(CODEX))]
    );
    // The window only asks: nothing counts before the gate says it.
    assert!(!in_talking(&mut setup, 2));

    setup.core.in_front.set(InFront::Agent(CODEX));
    says(&mut setup, auto_in(&[2], &[2]));
    assert!(in_talking(&mut setup, 2));
    assert!(!in_talking(&mut setup, 1));
    let said = note(&mut setup);
    assert!(said.contains('2') && said.contains("Codex"), "{said}");

    toggle(&mut setup);
    assert_eq!(asked(&mut setup), None);
    assert_eq!(events.borrow().last(), Some(&talks(2, None)));
    says(&mut setup, auto_in(&[2], &[]));
    assert!(!in_talking(&mut setup, 2));
}

/// The production change this fails for: a bar whose yes would be for no
/// proven agent, or a refusal nobody is told the reason of.
#[gpui::test]
fn without_a_proven_agent_there_is_no_bar_and_the_window_says_why(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    says(&mut setup, auto_in(&[2], &[]));
    let events = told(&mut setup);
    let mut reasons = Vec::new();
    for front in [InFront::Other, InFront::Unknown] {
        setup.core.in_front.set(front);
        toggle(&mut setup);
        assert_eq!(asked(&mut setup), None, "{front:?}");
        reasons.push(note(&mut setup));
    }
    assert_ne!(reasons[0], reasons[1]);
    assert_eq!(decided(&events), []);
}

/// The production change this fails for: talking being offered in a pane on
/// an SSH host, where nothing proves who reads, or not saying why not.
#[gpui::test]
fn in_a_pane_on_a_host_it_is_not_there_and_the_window_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.in_front.set(InFront::Agent(CODEX));
    connect_to_build_box(&mut setup);
    let pane = setup.active().unwrap().0;
    says(&mut setup, auto_in(&[pane], &[]));
    let events = told(&mut setup);
    setup.core.take();

    toggle(&mut setup);
    assert_eq!(asked(&mut setup), None);
    assert_eq!(decided(&events), []);
    assert!(note(&mut setup).contains("SSH"));
    let asked_of_the_core = setup.core.take();
    assert!(
        !asked_of_the_core
            .iter()
            .any(|request| matches!(request, Request::AgentInFront { .. })),
        "{asked_of_the_core:?}"
    );
}

/// The production change this fails for: a bar for talking in a pane that is
/// not in auto mode, or the bar of auto mode switching talking on with it.
#[gpui::test]
fn without_auto_mode_there_is_no_bar_and_auto_mode_brings_no_talking(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.in_front.set(InFront::Agent(CODEX));
    says(&mut setup, access_on());
    let events = told(&mut setup);

    toggle(&mut setup);
    assert_eq!(asked(&mut setup), None);
    assert_eq!(decided(&events), []);
    assert!(note(&mut setup).contains('2'));

    setup.cx.dispatch_action(ToggleAutoMode);
    assert_eq!(asked(&mut setup), Some(Widening::AutoMode { pane: 2 }));
    confirm_lift(&mut setup);
    let said = decided(&events);
    assert!(
        said.iter()
            .all(|event| !matches!(event, WorkspaceEvent::Talking { .. })),
        "{said:?}"
    );
}

/// The production change this fails for: the mark of talking standing
/// without the auto mode it rests on, or a bar for it outliving that.
#[gpui::test]
fn talking_is_never_shown_without_auto_mode(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.in_front.set(InFront::Agent(CODEX));
    // A state no gate gives: the window must not make anything of it.
    says(&mut setup, auto_in(&[], &[2]));
    assert!(!in_talking(&mut setup, 2));

    says(&mut setup, auto_in(&[2], &[]));
    toggle(&mut setup);
    assert_eq!(asked(&mut setup), Some(wanted(2)));
    // Auto mode of the pane ends while the bar stands: the bar goes.
    says(&mut setup, auto_in(&[], &[]));
    assert_eq!(asked(&mut setup), None);
}

/// The production change this fails for: the mark staying until the next
/// call although the agent has ended, or going because the core could not
/// tell for a moment.
#[gpui::test]
fn the_window_looks_whether_the_agent_is_still_there(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.in_front.set(InFront::Agent(CODEX));
    says(&mut setup, auto_in(&[2], &[2]));
    let events = told(&mut setup);
    let looked = |events: &Rc<RefCell<Vec<WorkspaceEvent>>>| {
        let events = events.borrow();
        let looked = events
            .iter()
            .filter(|event| matches!(event, WorkspaceEvent::TalkingLooked { .. }));
        looked.cloned().collect::<Vec<_>>()
    };
    round(&mut setup);
    setup.core.in_front.set(InFront::Unknown);
    round(&mut setup);
    assert_eq!(looked(&events), []);

    setup.core.in_front.set(InFront::Other);
    round(&mut setup);
    assert_eq!(
        looked(&events).first(),
        Some(&WorkspaceEvent::TalkingLooked {
            pane: PaneId(2),
            with: CODEX,
            front: InFront::Other,
        })
    );
}

/// The production change this fails for: the bar saying less than what the
/// user has to know before the yes. The words of the file, in both
/// languages: which program, that Mimir cannot read what it does, that the
/// fixed list does not hold, and that a client can answer its questions.
#[gpui::test]
fn the_bar_says_what_mimir_cannot_know(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.in_front.set(InFront::Agent(CODEX));
    says(&mut setup, auto_in(&[2], &[]));
    toggle(&mut setup);
    assert!(painted_at(&mut setup, "lift-text").is_some());
    for (language, needed) in [
        (
            "en",
            [
                "cannot read",
                "does not hold there",
                "answer the questions",
                "Enter is the yes",
            ],
        ),
        (
            "de",
            [
                "nicht lesen",
                "gilt dort nicht",
                "Fragen beantworten",
                "ist Enter das Ja",
            ],
        ),
    ] {
        let said = rust_i18n::t!(
            "lift.talking",
            locale = language,
            pane = 2,
            program = "Codex",
            process = 4711
        );
        for words in needed.into_iter().chain(["run_command", "rm", "Codex", "4711"]) {
            assert!(said.contains(words), "{language}: {words}");
        }
        assert!(!said.contains("%{"), "{language}: {said}");
    }
}
