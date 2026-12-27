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
//!
//! # What existed before is never ended here
//!
//! A start can fail to become a pane in four ways: it comes back after its
//! deadline, the core has stopped meanwhile, the core no longer wants it
//! (another pane got the session), or the start itself fails. In none of
//! them may Mimir end something that was there before the request or that
//! has a name to be found by again (finding WT-H3 of the review of 25
//! December 2026: a session taken up again late was ended, with the agents
//! in it). The one rule, in one place ([`let_go`]): a start that named a
//! session is left (`Session::leave`: the session and its programs go on,
//! and the session is listed as one without a pane); only a program in a
//! terminal of its own, which nothing else could ever show, is ended.
//! Nothing is started for a core that has stopped.

use std::time::Duration;

use mimir_proto::{ErrorCode, Response};
use tokio::sync::{mpsc, oneshot};

use super::entered::{Arrived, Look};
use super::{error, Envelope, State};
use crate::host::{HostError, Session};
use crate::pane::Closing;

/// How long a program gets to start: opening its terminal, `fork` and
/// `exec`. Local work that takes milliseconds; after this the request is
/// answered with the reason, and what starts later after all is let go
/// ([`let_go`]).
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
/// answer to the request. With the session the program is in, where one was
/// to be looked at ([`Look`]).
pub(super) type After =
    Box<dyn FnOnce(&mut State, Result<Session, HostError>, Option<Arrived>) -> Response + Send>;

struct Start {
    /// The request named a session: one that may have existed before, and
    /// that can be found again by its name.
    named: bool,
    /// Who looks, behind the start, at which session the program is in.
    look: Option<Look>,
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
    /// `named`: the start names a session ([`let_go`]). `look` is asked
    /// before `after` runs, in the order of the starts.
    pub(super) fn start(
        &self,
        named: bool,
        look: Option<Look>,
        open: Open,
        after: After,
        reply: oneshot::Sender<Response>,
    ) {
        let queued = self.0.try_send(Start {
            named,
            look,
            open,
            after,
            reply,
        });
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

/// How a started program that becomes no pane is let go: a session with a
/// name is left as it is, and goes on; a program in a terminal of its own
/// is ended, because nothing could ever show it again.
pub(super) fn closing_for(named: bool) -> Closing {
    if named {
        Closing::Leave
    } else {
        Closing::End
    }
}

/// Lets a started program go that becomes no pane ([`closing_for`]). The
/// one place of this module that ends or leaves anything.
fn let_go(opened: Session, named: bool) {
    match closing_for(named) {
        Closing::Leave => opened.leave(),
        Closing::End => opened.end(),
    }
}

async fn run(mut starts: mpsc::Receiver<Start>, back: mpsc::WeakSender<Envelope>) {
    while let Some(start) = starts.recv().await {
        let Start {
            named,
            look,
            open,
            after,
            reply,
        } = start;
        // Nothing is started for a core that has stopped: what still waits
        // in the queue is dropped, and its client hears that from the reply.
        if back.upgrade().is_none() {
            return;
        }
        let late = move |opened: Result<Session, HostError>| {
            if let Ok(opened) = opened {
                let_go(opened, named);
            }
        };
        let opened = Box::new(within(START_PATIENCE, open, late).await);
        // Nothing of the pane is told before it is known what it is in.
        let entered = (*opened).as_ref().ok().and_then(Session::entered);
        let arrived = match (look, entered) {
            (Some(look), Some(entered)) => Some(look.at(entered).await),
            _ => None,
        };
        // The core stopped while the program started: nobody adopts it.
        let Some(back) = back.upgrade() else {
            if let Ok(opened) = *opened {
                let_go(opened, named);
            }
            return;
        };
        let told = back.send(Envelope::Started {
            opened,
            arrived,
            after,
            reply,
        });
        if let Err(mpsc::error::SendError(unsent)) = told.await {
            if let Envelope::Started { opened, .. } = unsent {
                if let Ok(opened) = *opened {
                    let_go(opened, named);
                }
            }
            return;
        }
    }
}

/// Runs `open` on a thread that may block and gives what it gave, or the
/// reason after `patience`. What comes back after that has nobody who
/// waits for it: it is handed to `late`, on the thread that started it.
///
/// The hand-over is one step: what `open` gave either reaches whoever
/// waits here or goes to `late`, never neither. A start that comes back in
/// the very moment the patience ends is still taken.
pub(super) async fn within<T: Send + 'static>(
    patience: Duration,
    open: impl FnOnce() -> Result<T, HostError> + Send + 'static,
    late: impl FnOnce(Result<T, HostError>) + Send + 'static,
) -> Result<T, HostError> {
    let (hand, mut handed) = oneshot::channel();
    let started = tokio::task::spawn_blocking(move || {
        // Nobody takes it any more: the receiver was closed.
        if let Err(came_late) = hand.send(open()) {
            late(came_late);
        }
    });
    let in_time = tokio::time::timeout(patience, &mut handed).await;
    match in_time {
        Ok(Ok(opened)) => opened,
        // The start ended without handing anything over: it panicked.
        Ok(Err(_)) => Err(HostError::Spawn(
            "the start of the program failed; nothing was opened".to_owned(),
        )),
        Err(_) => {
            // From here on a start that comes back goes to `late`; one that
            // came back just now is still in the channel.
            handed.close();
            if let Ok(opened) = handed.try_recv() {
                return opened;
            }
            drop(started);
            Err(HostError::Spawn(format!(
                "the program did not start within {} seconds: its directory or the program \
                 itself may lie on a filesystem that does not answer, or the machine is under \
                 load; nothing was opened here, and a session that was named goes on",
                patience.as_secs()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc as std_mpsc;

    /// A start that does not come back is answered after its deadline, with
    /// the reason. The start here cannot come back before the test lets it:
    /// nothing depends on how fast anything is. Fails if `within` awaits
    /// the start without `tokio::time::timeout`.
    #[tokio::test]
    async fn a_start_that_does_not_come_back_is_answered_after_its_deadline() {
        let (release, held) = std_mpsc::channel::<()>();
        let open = move || {
            let _ = held.recv();
            Err::<(), _>(HostError::Invalid("came back late".to_owned()))
        };

        let answered = within(Duration::from_millis(1), open, |_| ()).await;

        let Err(HostError::Spawn(reason)) = answered else {
            panic!("not refused as a start that did not happen");
        };
        assert!(reason.contains("did not start within"), "{reason}");
        drop(release);
    }

    /// What starts in time is handed on as it is, and is not let go. Fails
    /// if `within` gives up on a start that came back.
    #[tokio::test]
    async fn a_start_that_comes_back_is_handed_on() {
        let (told, late) = std_mpsc::channel();
        let answered = within(
            START_PATIENCE,
            || Ok::<_, HostError>("the session"),
            move |came_late| {
                let _ = told.send(came_late.is_ok());
            },
        )
        .await;
        assert!(matches!(answered, Ok("the session")), "changed on the way");
        assert!(late.try_recv().is_err(), "let go although it was taken");
    }

    /// Finding WT-H3: a start that came back after its deadline was ended,
    /// also the attach to a session that existed before, with everything
    /// that ran in it. Here the late start is held until the deadline has
    /// passed and the request is answered; what it then brings goes to
    /// `late` whole, exactly once, and is not dropped on the way.
    ///
    /// Fails if `within` drops what comes back late instead of handing it
    /// to `late` (`hand.send(open())` without the `Err` arm).
    #[tokio::test]
    async fn what_comes_back_late_is_handed_to_whoever_lets_it_go() {
        let (release, held) = std_mpsc::channel::<()>();
        let (told, late) = std_mpsc::channel();
        let open = move || {
            let _ = held.recv();
            Ok::<_, HostError>("the session that was there before")
        };
        let let_go = move |came_late: Result<&'static str, HostError>| {
            let _ = told.send(came_late.ok());
        };

        let answered = within(Duration::from_millis(1), open, let_go).await;
        assert!(matches!(answered, Err(HostError::Spawn(_))));
        // Only now does the start come back.
        drop(release);

        let came = late.recv_timeout(Duration::from_secs(60));
        assert_eq!(came, Ok(Some("the session that was there before")));
        assert!(late.recv_timeout(Duration::from_secs(60)).is_err(), "twice");
    }

    /// And what lets it go leaves a session that has a name, whatever else
    /// happened: only a program nothing could show again is ended. Fails if
    /// `closing_for` ends what was named (the code before: `session.end()`
    /// for every late start).
    #[test]
    fn a_named_session_is_left_and_only_a_program_of_its_own_is_ended() {
        assert!(matches!(closing_for(true), Closing::Leave));
        assert!(matches!(closing_for(false), Closing::End));
    }
}
