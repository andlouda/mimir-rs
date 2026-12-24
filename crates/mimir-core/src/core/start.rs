//! The start of a program on this machine, away from the core's own task
//! (finding R2 of the audit of robustness; `docs/SPEC.md`, "Ein Kern, der
//! hängt").
//!
//! Before, `open_pane` called the host on the core's task: opening the
//! terminal, `fork`, and the wait until the child has called `exec`. With
//! the home directory, the shell or tmux on a filesystem that has stopped
//! answering, that call did not come back, and with it nothing of the core
//! did: no request, no key into any pane, no lock of the vault.
//!
//! Now the core only says what is to be started and what follows
//! ([`Starter::start`]). One task starts the programs, one after the other
//! in the order they were asked for (so panes get their numbers in that
//! order), each on a thread that may block and with a deadline
//! ([`START_PATIENCE`]). What became of it comes back to the core as a
//! message (`Envelope::Started`), and the core adopts the pane there, as it
//! adopts a session that was taken up again.
//!
//! That no start slips back onto the core's task is not left to this
//! module: `crate::spawn::turn` refuses there.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use mimir_proto::{ErrorCode, Response};
use tokio::sync::{mpsc, oneshot};

use super::{error, Envelope, State};
use crate::host::{HostError, Session};

/// How long a program gets to start: opening its terminal, `fork` and
/// `exec`. Local work that takes milliseconds; after this the request is
/// answered with the reason, and what starts later after all is ended.
pub(super) const START_PATIENCE: Duration = Duration::from_secs(20);

/// How long this machine gets to say whether a directory is there before
/// a session that is taken up again opens at home instead.
pub(super) const DIRECTORY_PATIENCE: Duration = Duration::from_secs(5);

/// How many starts may wait for their turn. Beyond that a request is
/// refused as busy.
const QUEUE: usize = 64;

/// The call that starts the program. Runs on a thread that may block.
pub(super) type Open = Box<dyn FnOnce() -> Result<Session, HostError> + Send>;

/// What the core does with what became of the start, on its own task: the
/// answer to the request.
pub(super) type After = Box<dyn FnOnce(&mut State, Result<Session, HostError>) -> Response + Send>;

struct Start {
    open: Open,
    after: After,
    reply: oneshot::Sender<Response>,
}

/// The core's end of the task that starts programs. The task ends when
/// this is dropped.
pub(super) struct Starter(mpsc::Sender<Start>);

impl Starter {
    /// Must be called on a tokio runtime.
    pub(super) fn new(back: mpsc::WeakSender<Envelope>) -> Self {
        let (queue, starts) = mpsc::channel(QUEUE);
        tokio::spawn(run(starts, back));
        Self(queue)
    }

    /// Has `open` run away from the core, then `after` on the core's task
    /// with what it gave; `reply` gets what `after` answers. Never waits.
    pub(super) fn start(&self, open: Open, after: After, reply: oneshot::Sender<Response>) {
        let queued = self.0.try_send(Start { open, after, reply });
        if let Err(
            mpsc::error::TrySendError::Full(refused) | mpsc::error::TrySendError::Closed(refused),
        ) = queued
        {
            let _ = refused.reply.send(error(
                ErrorCode::Busy,
                "too many programs are waiting to be started; nothing was started",
            ));
        }
    }
}

async fn run(mut starts: mpsc::Receiver<Start>, back: mpsc::WeakSender<Envelope>) {
    while let Some(Start { open, after, reply }) = starts.recv().await {
        let opened = Box::new(within(START_PATIENCE, open).await);
        // A core that has stopped answers nothing: the reply goes with the
        // message, and what was started ends with it.
        let Some(back) = back.upgrade() else {
            return;
        };
        let told = back.send(Envelope::Started {
            opened,
            after,
            reply,
        });
        if told.await.is_err() {
            return;
        }
    }
}

/// Runs `open` on a thread that may block and gives what it gave, or the
/// reason after `patience`. A start that comes back after that has nobody
/// who waits for it: its program is ended, and its session with it.
pub(super) async fn within(patience: Duration, open: Open) -> Result<Session, HostError> {
    let given_up = Arc::new(AtomicBool::new(false));
    let late = Arc::clone(&given_up);
    let started = tokio::task::spawn_blocking(move || {
        let opened = open();
        if late.load(Ordering::SeqCst) {
            if let Ok(session) = opened {
                session.end();
            }
            return Err(HostError::Spawn(String::new()));
        }
        opened
    });
    match tokio::time::timeout(patience, started).await {
        Ok(Ok(opened)) => opened,
        Ok(Err(_)) => Err(HostError::Spawn(
            "the start of the program failed; nothing was opened".to_owned(),
        )),
        Err(_) => {
            given_up.store(true, Ordering::SeqCst);
            Err(HostError::Spawn(format!(
                "the program did not start within {} seconds: its directory or the program \
                 itself may lie on a filesystem that does not answer; nothing was opened",
                patience.as_secs()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A start that does not come back is answered after its deadline, with
    /// the reason. The start here cannot come back before the test lets it:
    /// nothing depends on how fast anything is. Fails if `within` awaits
    /// the start without `tokio::time::timeout`.
    #[tokio::test]
    async fn a_start_that_does_not_come_back_is_answered_after_its_deadline() {
        let (release, held) = std::sync::mpsc::channel::<()>();
        let open: Open = Box::new(move || {
            let _ = held.recv();
            Err(HostError::Invalid("came back late".to_owned()))
        });

        let answered = within(Duration::from_millis(1), open).await;

        let Err(HostError::Spawn(reason)) = answered else {
            panic!("not refused as a start that did not happen");
        };
        assert!(reason.contains("did not start within"), "{reason}");
        drop(release);
    }

    /// What starts in time is handed on as it is. Fails if `within` gives
    /// up on a start that came back.
    #[tokio::test]
    async fn a_start_that_comes_back_is_handed_on() {
        let open: Open = Box::new(|| Err(HostError::Invalid("as it is".to_owned())));
        let answered = within(START_PATIENCE, open).await;
        assert!(
            matches!(&answered, Err(HostError::Invalid(said)) if said == "as it is"),
            "changed on the way"
        );
    }
}
