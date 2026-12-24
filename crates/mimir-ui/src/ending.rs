//! How the program ends (`docs/SPEC.md`, "Beenden mit Frist").
//!
//! The first signal ends Mimir as closing its window does. The same one
//! again, while that is under way, ends it at once: whoever asks twice does
//! not want to wait for a host that does not answer. Neither ends a session
//! in tmux.

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

/// How long everything after the window may take: the clients and the test
/// interface are told, then the core ends within its own deadlines (about
/// eleven seconds at most).
pub const DEADLINE: Duration = Duration::from_secs(14);
/// How long the last changes about the access of clients get to be written,
/// before anything else ends.
pub const CHANGES_DEADLINE: Duration = Duration::from_secs(2);
/// The file a run leaves beside the geometry if it did not come to its end
/// in time: the next start says so ([`was_missed`]).
pub const MISSED_FILE: &str = "end-missed";
/// How long writing that note may take: the disk may be what was slow.
const NOTE_DEADLINE: Duration = Duration::from_millis(500);
/// How long threads that read or write a file get after that.
pub const THREADS_DEADLINE: Duration = Duration::from_secs(1);

/// How long after the first a repeat of the same signal counts as asked
/// twice. What ends a session sends its signals within milliseconds of each
/// other; a hand needs longer.
pub const ASKED_AGAIN: Duration = Duration::from_millis(400);

/// A signal that asks the program to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EndSignal {
    /// SIGTERM: `kill`, a session that ends, the service manager.
    Terminate,
    /// SIGINT: Ctrl+C in the terminal Mimir was started from.
    Interrupt,
    /// SIGHUP: that terminal is gone. Nobody asks for anything twice with
    /// it.
    HangUp,
}

/// Waits for the signals that ask the program to end, handed over through
/// `asked` with the time each came: at the first `quit` is called; `end_now`
/// once one is repeated ([`EndSignal::HangUp`] never counts) at least
/// [`ASKED_AGAIN`] after it came first. Two different signals are not asking
/// twice: at a logout the terminal sends one and the session another
/// (finding R7 of the seventh review).
pub async fn obey_signals(
    mut asked: mpsc::Receiver<(EndSignal, Instant)>,
    quit: impl FnOnce(),
    end_now: impl FnOnce(),
) {
    let mut quit = Some(quit);
    let mut first: HashMap<EndSignal, Instant> = HashMap::new();
    while let Some((signal, at)) = asked.recv().await {
        if let Some(quit) = quit.take() {
            quit();
        }
        let came = *first.entry(signal).or_insert(at);
        let again = at.saturating_duration_since(came) >= ASKED_AGAIN;
        if again && signal != EndSignal::HangUp {
            end_now();
            return;
        }
    }
}

/// Leaves the note that this run ended before everything was done. Never
/// waits longer than [`NOTE_DEADLINE`].
pub fn note_missed(file: &Path) {
    let file = file.to_owned();
    let (done, written) = std::sync::mpsc::channel();
    let started = std::thread::Builder::new()
        .name("mimir-end".to_owned())
        .spawn(move || {
            let _ = mimir_core::whole_file::write(&file, b"missed\n");
            let _ = done.send(());
        });
    if started.is_ok() {
        let _ = written.recv_timeout(NOTE_DEADLINE);
    }
}

/// Whether the last run left that note. It is taken away: it is said once.
pub fn was_missed(file: &Path) -> bool {
    std::fs::remove_file(file).is_ok()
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

    use EndSignal::{HangUp, Interrupt, Terminate};

    /// What is done when these signals come, each so many milliseconds
    /// after the first.
    fn obeyed(signals: &[(EndSignal, u64)]) -> Vec<&'static str> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let done = RefCell::new(Vec::new());
        let start = Instant::now();
        let (signal, asked) = mpsc::channel(8);
        for (kind, ms) in signals {
            let at = start + Duration::from_millis(*ms);
            signal.try_send((*kind, at)).unwrap();
        }
        drop(signal);
        runtime.block_on(obey_signals(
            asked,
            || done.borrow_mut().push("quit"),
            || done.borrow_mut().push("end now"),
        ));
        done.into_inner()
    }

    /// Finding S3: only the first signal was heard.
    #[test]
    fn the_first_signal_quits_and_the_same_one_again_ends_at_once() {
        assert!(obeyed(&[]).is_empty());
        for signal in [Terminate, Interrupt] {
            assert_eq!(obeyed(&[(signal, 0)]), ["quit"]);
            assert_eq!(obeyed(&[(signal, 0), (signal, 700)]), ["quit", "end now"]);
            // A third in between does not begin the count anew.
            assert_eq!(
                obeyed(&[(signal, 0), (signal, 300), (signal, 500)]),
                ["quit", "end now"]
            );
        }
        // Whoever asks twice after the terminal has gone is heard as well.
        assert_eq!(
            obeyed(&[(HangUp, 0), (Interrupt, 900), (Interrupt, 1_800)]),
            ["quit", "end now"]
        );
    }

    /// Finding R7 of the seventh review: any two signals ended Mimir at
    /// once, so a logout skipped the orderly end. Fails if the kind, the
    /// time between them or the exception for SIGHUP is left out.
    #[test]
    fn what_a_logout_sends_is_asked_once() {
        for signals in [
            &[(HangUp, 0), (Terminate, 3)][..],
            &[(Terminate, 0), (HangUp, 3)],
            &[(HangUp, 0), (Terminate, 2_000)],
            &[(Terminate, 0), (Interrupt, 2_000)],
            &[(Terminate, 0), (Terminate, 5)],
            &[(HangUp, 0), (HangUp, 2_000), (HangUp, 9_000)],
        ] {
            assert_eq!(obeyed(signals), ["quit"], "{signals:?}");
        }
    }

    /// Fails if the note is not written, or stays and is said at every
    /// start.
    #[test]
    fn an_end_that_was_missed_is_said_once_at_the_next_start() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("state").join(MISSED_FILE);
        assert!(!was_missed(&file));
        note_missed(&file);
        assert!(was_missed(&file));
        assert!(!was_missed(&file));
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
