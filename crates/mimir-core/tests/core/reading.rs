//! What is read of a pane.

use super::*;

#[tokio::test]
async fn the_last_lines_of_a_pane_are_read_and_said_to_be_cut() {
    let (core, mut events) = start();
    let pane = open(&core, "seq 1 30; printf 'last line'; read x").await;
    output_until(&mut events, pane, "last line").await;

    let (text, complete, marker) = piece(&core, pane, ReadScope::All, Some(3), None).await;
    assert_eq!(text, "29\n30\nlast line");
    assert!(!complete);
    assert!(marker.is_some());
    let (text, complete, _) = piece(&core, pane, ReadScope::Screen, Some(2), None).await;
    assert_eq!(text, "30\nlast line");
    assert!(!complete);

    // More lines than there are: all of it, complete.
    let all = read(&core, pane, ReadScope::All).await;
    let (text, complete, _) = piece(&core, pane, ReadScope::All, Some(2000), None).await;
    assert_eq!(text, all);
    assert!(complete);
}

#[tokio::test]
async fn a_marker_gives_what_scrolled_in_after_it_and_the_screen_again() {
    let (core, mut events) = start();
    let script = "seq 1 30; echo mark; read x; seq 100 140; printf end; read y";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "mark\r\n").await;
    let (screen, _, _) = piece(&core, pane, ReadScope::Screen, None, None).await;
    let (_, _, marker) = piece(&core, pane, ReadScope::All, None, None).await;
    assert!(marker.is_some());

    enter(&core, pane).await;
    output_until(&mut events, pane, "end").await;
    let (text, complete, next) = piece(&core, pane, ReadScope::All, None, marker).await;

    // From the screen of the first read on, which a program could have
    // redrawn; nothing of what was above it.
    assert!(text.starts_with(&format!("{screen}\n")), "{text}");
    assert!(!screen.lines().any(|line| line == "1"), "{screen}");
    assert!(text.lines().any(|line| line == "100"), "{text}");
    assert!(text.ends_with("140\nend"), "{text}");
    assert!(complete);
    assert_ne!(next, marker);
    // Nothing new since then: the screen again.
    let (again, complete, _) = piece(&core, pane, ReadScope::All, None, next).await;
    let (screen, _, _) = piece(&core, pane, ReadScope::Screen, None, None).await;
    assert_eq!(again, screen);
    assert!(complete);
}

#[tokio::test]
async fn rows_that_left_the_scrollback_after_the_marker_make_the_read_incomplete() {
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        scrollback: 10,
        ..CoreOptions::default()
    });
    let pane = open(&core, "echo first; read x; seq 1 100; printf end; read y").await;
    output_until(&mut events, pane, "first\r\n").await;
    let (_, _, marker) = piece(&core, pane, ReadScope::All, None, None).await;

    enter(&core, pane).await;
    output_until(&mut events, pane, "end").await;
    let (text, complete, _) = piece(&core, pane, ReadScope::All, None, marker).await;

    assert!(!complete);
    assert!(!text.contains("first"), "{text}");
    assert!(text.ends_with("100\nend"), "{text}");
}

#[tokio::test]
async fn a_marker_of_another_pane_or_from_the_future_yields_what_there_is() {
    let (core, mut events) = start();
    let small = open(&core, "printf 'in small'; read x").await;
    output_until(&mut events, small, "in small").await;
    let large = open(&core, "seq 1 60; printf 'in large'; read x").await;
    output_until(&mut events, large, "in large").await;
    let (_, _, of_large) = piece(&core, large, ReadScope::All, None, None).await;

    for foreign in [of_large, Some(u64::MAX), Some(1 << 40)] {
        let (text, complete, marker) = piece(&core, small, ReadScope::All, None, foreign).await;
        assert_eq!(text, "in small", "{foreign:?}");
        assert!(!complete, "{foreign:?}");
        assert!(marker.is_some());
    }
}

#[tokio::test]
async fn the_content_stays_readable_after_the_program_ended() {
    let (core, mut events) = start();
    let pane = open(&core, "printf 'left behind'").await;
    output_until_exit(&mut events, pane).await;

    assert_eq!(read(&core, pane, ReadScope::Screen).await, "left behind");
}
