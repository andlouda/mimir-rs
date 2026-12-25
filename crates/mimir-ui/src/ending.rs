//! How the program ends (`docs/SPEC.md`, "Beenden mit Frist").
//!
//! The first signal ends Mimir as closing its window does. The same one
//! again, while that is under way, ends it at once: whoever asks twice does
//! not want to wait for a host that does not answer. Neither ends a session
//! in tmux.

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

// The numbers stand in one place, with what has to hold among them and
// with the patience of the log (`mimir_core::deadlines`; finding C9 of the
// review of 24 December 2026).

/// How long the clients of AI access get to hear that Mimir ends.
pub const CLIENTS_DEADLINE: Duration = mimir_core::deadlines::END_CLIENTS;
/// The same for the test interface.
pub const TEST_DEADLINE: Duration = mimir_core::deadlines::END_TEST;
/// How long the core gets after that: it ends within its own deadlines
/// (about eleven seconds at most).
pub const CORE_DEADLINE: Duration = mimir_core::deadlines::END_CORE;
/// How long the last changes about the access of clients get to be written,
/// before anything else ends.
pub const CHANGES_DEADLINE: Duration = mimir_core::deadlines::END_CHANGES;
/// The file a run leaves beside the geometry if it did not come to its end
/// in time: the next start says so ([`was_missed`]).
pub const MISSED_FILE: &str = "end-missed";
/// How long writing that note may take: the disk may be what was slow.
const NOTE_DEADLINE: Duration = mimir_core::deadlines::END_NOTE;
/// How long threads that read or write a file get after that.
pub const THREADS_DEADLINE: Duration = mimir_core::deadlines::END_THREADS;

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
    note_missed_within(file, NOTE_DEADLINE);
}

/// [`note_missed`] with another deadline, for its test: the write waits for
/// the disk, and a busy one may take longer than the end of a run may.
fn note_missed_within(file: &Path, deadline: Duration) {
    let file = file.to_owned();
    let (done, written) = std::sync::mpsc::channel();
    let started = std::thread::Builder::new()
        .name("mimir-end".to_owned())
        .spawn(move || {
            let _ = mimir_core::whole_file::write(&file, b"missed\n");
            let _ = done.send(());
        });
    if started.is_ok() {
        let _ = written.recv_timeout(deadline);
    }
}

/// Whether the last run left that note. It is taken away: it is said once.
pub fn was_missed(file: &Path) -> bool {
    std::fs::remove_file(file).is_ok()
}

/// Something that is left to do at the end.
pub type Step = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Does what is left to do at the end, one after the other, each for at
/// most its own time: one that hangs takes nothing from those after it, and
/// the core is always asked to stop (finding R26 of the seventh review).
/// Each is a task of its own, so that one that blocks its thread is left
/// behind as well. `false` if one was not done in its time.
pub async fn each_in_time(steps: Vec<(Duration, Step)>) -> bool {
    let mut all = true;
    for (deadline, step) in steps {
        let done = tokio::time::timeout(deadline, tokio::spawn(step)).await;
        all &= matches!(done, Ok(Ok(())));
    }
    all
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
        note_missed_within(&file, Duration::from_secs(20));
        assert!(was_missed(&file));
        assert!(!was_missed(&file));
    }

    /// Fails if the steps share one time, or if one that is over its time
    /// ends the way for those after it.
    #[test]
    fn a_step_that_does_not_come_to_an_end_takes_nothing_from_the_next() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (short, long) = (Duration::from_millis(50), Duration::from_secs(20));
        let (done, reached) = std::sync::mpsc::channel();
        let says = move |what: &'static str| -> Step {
            let done = done.clone();
            Box::pin(async move {
                let _ = done.send(what);
            })
        };
        let hangs: Step = Box::pin(std::future::pending());
        let blocks: Step = Box::pin(async { std::thread::sleep(Duration::from_millis(400)) });
        let steps = vec![
            (long, says("clients")),
            (short, hangs),
            (short, blocks),
            (long, says("core")),
        ];
        assert!(!runtime.block_on(each_in_time(steps)));
        assert_eq!(reached.try_iter().collect::<Vec<_>>(), ["clients", "core"]);

        assert!(runtime.block_on(each_in_time(vec![(long, says("alone"))])));
    }
}
