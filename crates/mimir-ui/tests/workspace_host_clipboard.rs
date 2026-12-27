//! Writes of a host to the clipboard (OSC 52) as the window takes them
//! (docs/SPEC.md, "Schreiben in die Zwischenablage vom Host"): two rules
//! the audit of the terminal of 24 December 2026 found built and without
//! a test.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

/// "Ist der Schalter seit dem Öffnen ausgeschaltet worden, gilt das
/// sofort." The core goes by the switch as it was when the pane was
/// opened and still passes writes on; the window goes by the profiles as
/// the core listed them last.
///
/// Fails if `Workspace::host_wrote_clipboard` does not ask the profile.
#[gpui::test]
fn a_switch_turned_off_since_the_pane_was_opened_counts_at_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);
    host_writes(&mut setup, 3, false, "while it was allowed");
    assert_eq!(
        clipboard_of(&mut setup).as_deref(),
        Some("while it was allowed")
    );

    // The user turns the switch off on the page "SSH"; the pane stays.
    for profile in setup.core.profiles.borrow_mut().iter_mut() {
        profile.clipboard_write = false;
    }
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();

    host_writes(&mut setup, 3, false, "after it was turned off");
    host_writes(&mut setup, 3, true, "after it was turned off");

    assert_eq!(
        clipboard_of(&mut setup).as_deref(),
        Some("while it was allowed")
    );
    assert_eq!(primary_of(&mut setup).as_deref(), Some(MINE));
}

/// "Ein isoliertes Pane folgt seinem Profil: Isolation regelt den Zugriff
/// einer KI, nicht den des Hosts."
///
/// Fails if the window drops the write of a pane because it is isolated.
#[gpui::test]
fn an_isolated_pane_of_a_profile_that_allows_it_still_writes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);
    if !isolated(&mut setup).contains(&3) {
        isolate(&mut setup, 3);
    }

    host_writes(&mut setup, 3, false, "from an isolated pane");

    assert_eq!(
        clipboard_of(&mut setup).as_deref(),
        Some("from an isolated pane")
    );
}

/// The other half: isolation gives a host nothing its profile does not.
#[gpui::test]
fn an_isolated_pane_of_a_profile_that_does_not_allow_it_writes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, false);
    if !isolated(&mut setup).contains(&3) {
        isolate(&mut setup, 3);
    }

    host_writes(&mut setup, 3, false, "from an isolated pane");

    assert_eq!(clipboard_of(&mut setup).as_deref(), Some(MINE));
}
