//! Finding N9 without a socket: which of the two is ready first is said here,
//! and not left to the order in which the system tells it.

use std::future::{pending, poll_fn, ready};
use std::task::Poll;

use tokio::time::Instant;

use super::*;

/// The hello lies there, and the task has not looked when it has to leave.
/// Fails if it is sent away unheard.
#[tokio::test(start_paused = true)]
async fn who_has_said_hello_is_heard_before_it_goes() {
    let mut looked = false;
    let said = poll_fn(move |context| {
        if looked {
            return Poll::Ready("hello");
        }
        looked = true;
        context.waker().wake_by_ref();
        Poll::Pending
    });
    assert_eq!(heard_or_sent_away(said, ready(())).await, Some("hello"));
}

/// Fails if one that says nothing stays longer than the last moment, or if it
/// goes with nobody asking it to.
#[tokio::test(start_paused = true)]
async fn who_says_nothing_goes_after_the_last_moment() {
    let begun = Instant::now();
    let heard = heard_or_sent_away(pending::<()>(), ready(())).await;
    assert_eq!(heard, None);
    assert!(begun.elapsed() >= LAST_MOMENT);
    assert!(begun.elapsed() < LAST_MOMENT * 2);

    let long = Duration::from_secs(60);
    let stays = timeout(long, heard_or_sent_away(pending::<()>(), pending())).await;
    assert!(stays.is_err());
}
