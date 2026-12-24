//! While the data directory does not open, the window says so for as long
//! as it runs, and every pane begins isolated (finding SF-1 of the audit of
//! 25 December 2026; `docs/SPEC.md`, "Ein Datenverzeichnis, das sich nicht
//! öffnen lässt").
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

const SAID: &str = "the data directory cannot be used";

/// Fails where `add_pane` does not isolate a pane while the standing
/// notice is set (remove the block that reads `data_unusable` there), or
/// where the pane is let go once the core says whose it is.
#[gpui::test]
fn every_pane_begins_isolated_and_the_user_ends_it_pane_by_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.stand_on_unusable_data(SAID.to_owned(), cx);
    });
    setup.event(Event::PaneOpened {
        pane: PaneId(3),
        columns: 80,
        rows: 24,
    });
    assert_eq!(isolated(&mut setup), [3]);
    // The core says whose it is: it stays isolated.
    setup.workspace.read_with(setup.cx, |workspace, _| {
        assert!(workspace.is_isolation_kept(PaneId(3), true));
    });
    // The user's word ends it, for that pane.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(3)));
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert!(isolated(&mut setup).is_empty());
}

/// Fails where `Workspace::notice` does not fall back to the standing
/// notice, or where `dismiss_notice` takes it away.
#[gpui::test]
fn the_notice_stands_whenever_nothing_newer_is_said_and_is_not_clicked_away(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        assert_eq!(workspace.standing_notice(), None);
        workspace.stand_on_unusable_data(SAID.to_owned(), cx);
        assert_eq!(workspace.notice(), Some(SAID));
        assert!(workspace.notice_is_failure());
        // Something newer is read first, and clicked away.
        workspace.show_notice("newer".to_owned(), cx);
        assert_eq!(workspace.notice(), Some("newer"));
        workspace.dismiss_notice(cx);
        assert_eq!(workspace.notice(), Some(SAID));
        // The standing one is not.
        workspace.dismiss_notice(cx);
        assert_eq!(workspace.notice(), Some(SAID));
        assert_eq!(workspace.standing_notice(), Some(SAID));
    });
}

/// Finding SO-3: an environment that names no home gave the program "no
/// place", and nothing was said. Fails where `main` would get anything but
/// an unusable place for such paths, or where there are no words for it.
#[test]
fn an_environment_without_a_home_is_an_unusable_place_with_words() {
    use mimir_core::data_place::{Damage, DataPlace};

    let paths = mimir_ui::places::Paths::from_environment(|_| None);
    assert_eq!(paths.data, None);
    let place = DataPlace::of_program(paths.data.as_deref());
    let unusable = place.unusable().expect("never `no place` in the program");
    assert_eq!(unusable.damage, Damage::NoDirectory);
    for locale in ["en", "de"] {
        let said = mimir_ui::text("notice.data_unnamed", locale);
        assert!(said.contains("HOME") && !said.starts_with("notice."), "{said}");
    }
    assert!(mimir_ui::data_notice::standing(unusable).contains("HOME"));
}
