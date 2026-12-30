//! Which processes are the first ones of a pane with a box, for whoever takes
//! a connection (`crate::arrived`): only their word counts for whom they
//! connected.
//!
//! By what the core started itself, for a pane without a session; and by the
//! word of Mimir's own tmux server for every session on it, so that a box
//! goes on being known after Mimir was started anew or updated. No program in
//! a box reaches that server. One outside every box does, and could have it
//! say what it likes; such a program reaches every pane anyway
//! (`docs/SPEC.md`, "Was die Box nicht hält").

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{oneshot, Semaphore};

use super::{Core, CoreLink, Envelope, State};
use crate::host::Host;
use crate::lineage::ProcessId;

/// How many programs of tmux are started at once to answer this. Anybody can
/// connect in a loop; the others wait for their turn.
const ASKED_AT_ONCE: usize = 2;
/// How long whoever took a connection waits for the answer. None in time is a
/// no.
const PATIENCE: Duration = Duration::from_secs(5);

/// What tmux said, kept: that a process was started as a box does not change
/// while it runs.
#[derive(Debug)]
pub(super) struct BoxedInTmux {
    known: Mutex<Vec<ProcessId>>,
    turns: Semaphore,
}

impl Default for BoxedInTmux {
    fn default() -> Self {
        Self {
            known: Mutex::default(),
            turns: Semaphore::new(ASKED_AT_ONCE),
        }
    }
}

impl BoxedInTmux {
    fn knows(&self, process: ProcessId) -> bool {
        let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.contains(&process)
    }

    /// Keeps this one, and forgets those that have ended.
    fn keep(&self, process: ProcessId) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.retain(|one| *one != process && one.still_runs());
        known.push(process);
    }

    /// Whether this is the first process of a pane with a box. Only a yes is
    /// kept: a pane may be opened a moment later.
    async fn is_one(&self, host: &dyn Host, process: u32) -> bool {
        let Some(process) = ProcessId::of(process) else {
            return false;
        };
        if self.knows(process) {
            return true;
        }
        let Ok(_turn) = self.turns.acquire().await else {
            return false;
        };
        // Whoever had the turn before may have asked the same.
        if self.knows(process) {
            return true;
        }
        let said = host.boxed_processes().await;
        let is_one = said.is_ok_and(|all| all.contains(&process.number)) && process.still_runs();
        if is_one {
            self.keep(process);
        }
        is_one
    }
}

impl State {
    /// Answers [`Envelope::IsBox`]; where tmux has to be asked, away from the
    /// core and for as long as somebody waits.
    pub(super) fn tell_whether_box(&self, process: u32, mut reply: oneshot::Sender<bool>) {
        let was_started_here = self.processes.iter().any(|(pane, number)| {
            // The program the core started for a pane in a session is only
            // the one that shows the session.
            !self.sessions.contains_key(pane)
                && !self.pane_hosts.contains_key(pane)
                && self.runtimes.was_started_in_a_box(*pane)
                && number.now() == Some(process)
        });
        if was_started_here {
            let _ = reply.send(true);
            return;
        }
        let (host, boxed) = (Arc::clone(&self.host), Arc::clone(&self.runtimes.boxed));
        tokio::spawn(async move {
            let is_one = tokio::select! {
                biased;
                () = reply.closed() => return,
                is_one = boxed.is_one(&*host, process) => is_one,
            };
            let _ = reply.send(is_one);
        });
    }
}

/// Whoever is asked for the answer, and nobody where the core has stopped.
async fn heard(answer: oneshot::Receiver<bool>) -> bool {
    let heard = tokio::time::timeout(PATIENCE, answer).await;
    heard.is_ok_and(|answer| answer.unwrap_or(false))
}

impl CoreLink {
    /// Whether this process is the first one of a pane with a box.
    pub(crate) async fn is_box(&self, process: u32) -> bool {
        let (reply, answer) = oneshot::channel();
        {
            let Some(core) = self.0.upgrade() else {
                return false;
            };
            if core.send(Envelope::IsBox { process, reply }).await.is_err() {
                return false;
            }
        }
        heard(answer).await
    }
}

impl Core {
    /// The same, for the server of the control interface.
    pub(crate) async fn is_box(&self, process: u32) -> bool {
        let (reply, answer) = oneshot::channel();
        let asked = Envelope::IsBox { process, reply };
        self.envelopes.send(asked).await.is_ok() && heard(answer).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Answer, Capabilities, HostError, Session, SessionSpec};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A machine whose tmux names these processes, and counts how often it is
    /// asked.
    struct Told(Result<Vec<u32>, ()>, AtomicUsize);

    impl Host for Told {
        fn name(&self) -> String {
            "told".to_owned()
        }

        fn capabilities(&self) -> Answer<'_, Capabilities> {
            Box::pin(async { Capabilities::default() })
        }

        fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
            Err(HostError::NotSupported("start programs"))
        }

        fn sessions(&self) -> Answer<'_, Vec<String>> {
            Box::pin(async { Vec::new() })
        }

        fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
            Box::pin(async { Ok(()) })
        }

        fn boxed_processes(&self) -> Answer<'_, Result<Vec<u32>, HostError>> {
            self.1.fetch_add(1, Ordering::SeqCst);
            let said = self.0.clone();
            Box::pin(async move { said.map_err(|()| HostError::NotSupported("answer")) })
        }
    }

    /// Fails if a process counts as a box that tmux does not name, or where
    /// tmux says nothing; if a yes is not kept (every hook would start a
    /// tmux); or if a no is.
    #[tokio::test]
    async fn only_what_tmux_names_is_a_box_and_a_yes_is_kept() {
        let me = std::process::id();
        let host = |said| Told(said, AtomicUsize::new(0));
        let asked = |host: &Told| host.1.load(Ordering::SeqCst);

        let boxed = BoxedInTmux::default();
        let names_it = host(Ok(vec![7, me]));
        assert!(boxed.is_one(&names_it, me).await);
        assert!(boxed.is_one(&names_it, me).await);
        assert_eq!(asked(&names_it), 1);
        // Named, and not there: its number is nobody's.
        assert!(!boxed.is_one(&host(Ok(vec![u32::MAX])), u32::MAX).await);

        for said in [Ok(vec![me + 1]), Ok(Vec::new()), Err(())] {
            let boxed = BoxedInTmux::default();
            let machine = host(said);
            assert!(!boxed.is_one(&machine, me).await);
            assert!(!boxed.is_one(&machine, me).await);
            assert_eq!(asked(&machine), 2);
        }
    }
}
