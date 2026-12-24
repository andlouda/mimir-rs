//! What the terminal answers while the user's input is held is kept and
//! handed over when the hold ends (finding D14 of the review of 24 December
//! 2026). Before, it was dropped: a program that asks where the cursor is
//! and waits for the answer waited until its own patience ended.

use super::*;

/// A pane with the user's input held, and what its program says, which is
/// kept so that the program does not stand still.
async fn held() -> (Pane, mpsc::Receiver<PtyEvent>) {
    let program = PtyCommand::new("/bin/sh").arg("-c").arg("exec cat");
    let (pty, events) = Pty::spawn(program, SIZE).unwrap();
    let mut pane = pane_with(Backend::Pty(pty));
    while !is_busy(&pane.write(b"k".to_vec(), typed())) {}
    while !pane.backend.as_ref().unwrap().input_drained() {
        tokio::task::yield_now().await;
    }
    tokio::time::advance(crate::input_latch::QUIET * 2).await;
    (pane, events)
}

/// Fails if `Pane::apply` drops an answer that finds the user's input held,
/// or if `Pane::hand_over` does not hand it over with the input that ends
/// the hold.
#[tokio::test(start_paused = true)]
async fn an_answer_that_came_during_a_hold_is_kept_and_goes_in_when_the_hold_ends() {
    let (mut pane, _events) = held().await;
    let answer = b"\x1b[5;1R".to_vec();
    pane.apply(vec![TerminalEvent::Reply(answer.clone())]);
    assert!(
        pane.backend.as_ref().unwrap().input_drained(),
        "not written behind the held line"
    );
    assert_eq!(pane.answers, answer, "and not lost");

    // A client does not end the hold, so the answer waits on.
    let client = Stamp::now(InputSource::Client);
    assert!(is_busy(&pane.write(b"\r".to_vec(), client)));
    assert_eq!(pane.answers, answer);

    // The user types: the hold ends, and the answer goes in with the key.
    assert_eq!(pane.write(b"x".to_vec(), typed()), Response::Done);
    assert!(pane.answers.is_empty());
    assert!(!pane.backend.as_ref().unwrap().input_drained());
}

/// Fails if answers are kept without a bound: a program that asks without
/// end while nothing goes in must not fill the memory.
#[tokio::test(start_paused = true)]
async fn the_answers_that_wait_are_bounded() {
    let (mut pane, _events) = held().await;
    for _ in 0..10_000 {
        pane.apply(vec![TerminalEvent::Reply(b"\x1b[5;1R".to_vec())]);
    }
    assert!(pane.answers.len() <= ANSWERS_KEPT);
    assert!(!pane.answers.is_empty());
}

/// Fails if `Pane::hand_over` hands over an answer whatever its age: the
/// program that asked has given up by then, and what reads the pane now gets
/// it as something the user typed (finding E14 of the third review of 24
/// December 2026).
#[tokio::test(start_paused = true)]
async fn an_answer_nobody_waits_for_any_more_is_not_put_in_front_of_the_users_key() {
    let (mut pane, _events) = held().await;
    pane.apply(vec![TerminalEvent::Reply(b"\x1b[5;1R".to_vec())]);
    assert!(!pane.answers.is_empty());
    tokio::time::advance(ANSWER_AGE * 2).await;
    pane.drop_old_answers();
    assert!(pane.answers.is_empty(), "too old");

    // One that comes after it starts a time of its own.
    pane.apply(vec![TerminalEvent::Reply(b"\x1b[6;1R".to_vec())]);
    tokio::time::advance(ANSWER_AGE / 2).await;
    pane.drop_old_answers();
    assert_eq!(pane.answers, b"\x1b[6;1R");
}
