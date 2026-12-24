//! A session the user isolated stays so, whichever window it was isolated
//! in (finding R8 of the seventh review).
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

/// The core says it before the pane is there. Fails if the event is not
/// taken, or if the pane is let go once the window knows whose it is.
#[gpui::test]
fn a_pane_whose_session_was_isolated_elsewhere_is_isolated_from_the_start(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.event(Event::PaneWasIsolated { pane: PaneId(3) });
    setup.event(Event::PaneOpened {
        pane: PaneId(3),
        columns: 80,
        rows: 24,
    });
    setup.workspace.read_with(setup.cx, |workspace, _| {
        assert_eq!(workspace.isolated_panes(), [PaneId(3)]);
        // Kept with its session; its end only where the user said so.
        assert!(workspace.is_isolation_kept(PaneId(3), true));
        assert!(!workspace.is_isolation_kept(PaneId(3), false));
    });
}
