//! How the program ends (`docs/SPEC.md`, "Beenden mit Frist").
//!
//! The first signal ends Mimir as closing its window does. A second one,
//! while that is under way, ends it at once: whoever asks twice does not
//! want to wait for a host that does not answer. Neither ends a session in
//! tmux.

use std::future::Future;
use std::time::Duration;

use tokio::sync::mpsc;

/// How long everything after the window may take: the clients and the test
/// interface are told, then the core ends within its own deadlines (about
/// eleven seconds at most).
pub const DEADLINE: Duration = Duration::from_secs(14);
/// How long the last changes about the access of clients get to be written,
/// before anything else ends.
pub const CHANGES_DEADLINE: Duration = Duration::from_secs(2);
/// How long threads that read or write a file get after that.
pub const THREADS_DEADLINE: Duration = Duration::from_secs(1);

/// Waits for the signals that ask the program to end, handed over through
/// `asked`: at the first `quit` is called, at the second `end_now`.
pub async fn obey_signals(
    mut asked: mpsc::Receiver<()>,
    quit: impl FnOnce(),
    end_now: impl FnOnce(),
) {
    if asked.recv().await.is_none() {
        return;
    }
    quit();
    if asked.recv().await.is_some() {
        end_now();
    }
}

/// Runs what is left to do at the end, for at most `deadline`. `false` if
/// it was not done by then.
pub async fn in_time(deadline: Duration, work: impl Future<Output = ()>) -> bool {
    tokio::time::timeout(deadline, work).await.is_ok()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// Finding S3: only the first signal was heard.
    #[test]
    fn the_first_signal_quits_and_the_second_ends_at_once() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let done = RefCell::new(Vec::new());
        let signals = |count: usize| {
            let (signal, asked) = mpsc::channel(4);
            for _ in 0..count {
                signal.try_send(()).unwrap();
            }
            asked
        };
        for count in 0..=3 {
            done.borrow_mut().clear();
            runtime.block_on(obey_signals(
                signals(count),
                || done.borrow_mut().push("quit"),
                || done.borrow_mut().push("end now"),
            ));
            let wanted: &[&str] = match count {
                0 => &[],
                1 => &["quit"],
                _ => &["quit", "end now"],
            };
            assert_eq!(*done.borrow(), wanted, "{count} signals");
        }
    }

    #[test]
    fn what_does_not_come_to_an_end_is_left_at_the_deadline() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let short = Duration::from_millis(50);
        assert!(!runtime.block_on(in_time(short, std::future::pending())));
        assert!(runtime.block_on(in_time(Duration::from_secs(20), async {})));
    }
}
