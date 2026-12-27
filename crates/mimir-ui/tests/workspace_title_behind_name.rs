//! The title of the program behind the name of a pane. A title comes from
//! a program and is data: wherever a header shows one, it goes through
//! `workspace::shown_title` (finding T-8 of the audit of the terminal of
//! 24 December 2026: behind a name it was shown as it came).
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

/// Fails if the header takes `pane.title` as it is (trimmed only): the
/// title of nothing but characters that do not show is then an element in
/// the header, with whatever those characters do to the text around it.
#[gpui::test]
fn the_title_behind_a_name_is_shown_as_every_title_is(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });
    name_active_pane(&mut setup, "build");
    assert!(setup.cx.debug_bounds("pane-title-behind-name").is_some());

    // Zero width, an override of the direction, an isolate: nothing a
    // header shows.
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("\u{200b}\u{202e}\u{2066}".into()),
    });

    assert!(setup.cx.debug_bounds("pane-title-behind-name").is_none());
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("build"));
}
