//! What the workspace says of its first panes before the program listens
//! reaches it all the same (`docs/SPEC.md`, "Dieselbe Sitzung in zwei
//! Fenstern"): found in the built program on 31 December 2026, where the gate
//! never heard of the first pane of a run, neither which session it shows nor
//! that it came back isolated.
//!
//! The fake core and the helpers are shared with the `workspace_*.rs`
//! programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_ui::early_events::EarlyEvents;

/// A workspace whose core answers for the first pane before anybody listens,
/// as in `main.rs`, and what was kept until then. The last run left the pane
/// isolated.
fn answered_early(cx: &mut TestAppContext) -> (Setup<'_>, EarlyEvents) {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let early = Rc::new(RefCell::new(None));
    let keeps = early.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let first = FirstPanes::Sessions(vec!["pane-1".to_owned()]);
        let workspace = Workspace::new(client, first, window, cx);
        let this = cx.entity();
        *keeps.borrow_mut() = Some(EarlyEvents::of(&this, cx));
        workspace
    });
    cx.run_until_parked();
    let mut setup = Setup {
        core,
        workspace,
        cx,
    };
    setup.announce(1);
    let early = early.take().expect("made with the workspace");
    (setup, early)
}

/// The production change this fails for: what is said before the owner
/// listens being lost, told out of its order, or told twice.
#[gpui::test]
fn what_was_said_before_the_owner_listened_reaches_it_once(cx: &mut TestAppContext) {
    let (mut setup, early) = answered_early(cx);
    isolate(&mut setup, 1);
    let events = Rc::new(RefCell::new(Vec::new()));
    let workspace = setup.workspace.clone();
    setup.cx.update(|_, cx| {
        let into = events.clone();
        cx.subscribe(&workspace, move |_, event: &WorkspaceEvent, _| {
            into.borrow_mut().push(event.clone())
        })
        .detach();
        early.tell_again(&workspace, cx);
    });
    setup.cx.run_until_parked();

    let at = |wanted: &dyn Fn(&WorkspaceEvent) -> bool| -> Vec<usize> {
        let events = events.borrow();
        let found = events.iter().enumerate().filter(|(_, event)| wanted(event));
        found.map(|(at, _)| at).collect()
    };
    let named = at(&|event| {
        matches!(event, WorkspaceEvent::SessionNamed { pane: PaneId(1), session, .. }
            if session == "pane-1")
    });
    let isolated = at(&|event| {
        *event
            == WorkspaceEvent::Isolated {
                pane: PaneId(1),
                isolated: true,
            }
    });
    assert_eq!((named.len(), isolated.len()), (1, 1), "{events:?}");
    assert!(named < isolated, "{events:?}");

    // From then on each is told as it happens, and once.
    events.borrow_mut().clear();
    setup.split_right(2);
    let second = at(&|event| {
        matches!(
            event,
            WorkspaceEvent::SessionNamed {
                pane: PaneId(2),
                ..
            }
        )
    });
    assert_eq!(second.len(), 1, "{events:?}");
}

/// The program keeps the early events and tells them to its own ear, in the
/// update in which that begins to listen. Read from the source, for no test
/// runs `main.rs`. The production change this fails for: either call going, or
/// something between the workspace and the first of them.
#[test]
fn the_program_keeps_what_is_said_before_it_listens() {
    let source = include_str!("../src/main.rs");
    let at = |text: &str| {
        let found: Vec<usize> = source.match_indices(text).map(|(at, _)| at).collect();
        assert_eq!(found.len(), 1, "{text}");
        found[0]
    };
    let made = at("Workspace::new(client, first, window, cx)");
    let kept = at("EarlyEvents::of(&workspace, cx)");
    let listens = at("cx.subscribe(&workspace, ");
    let told = at("early.tell_again(&workspace, cx)");
    assert!(made < kept && kept < listens && listens < told);
    assert_eq!(
        source[made..kept].matches("workspace.update(").count(),
        0,
        "nothing is done with it before"
    );
}
