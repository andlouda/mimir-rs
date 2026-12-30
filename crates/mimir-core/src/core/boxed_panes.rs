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
//!
//! tmux names the process it started. Mimir hands it the box word by word, and
//! then that is the box itself, whatever shell the user has (`tmux(1)`,
//! "executed directly"). A pane somebody opened with one line runs that line in
//! a shell, and a shell may stay in front of what it starts (finding M5): so a
//! process counts too whose parent tmux names, and which was started as a box.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{oneshot, Semaphore};
use tokio::time::Instant;

use super::{Core, CoreLink, Envelope, State};
use crate::host::Host;
use crate::lineage::{seen_in_proc, ProcessId};
use crate::pane_box::inside::was_started_as_box;

/// How many programs of tmux are started at once to answer this. Anybody can
/// connect in a loop; the others wait for their turn.
const ASKED_AT_ONCE: usize = 2;
/// How long whoever took a connection waits for the answer. None in time is a
/// no.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long a no is kept, of how many processes. A program that connects again
/// and again with a name of its own making would else have a tmux started each
/// time, and those with a box would wait behind it (finding L7). A no that is
/// a moment too old turns somebody away and lets nobody in.
const NO_FOR: Duration = Duration::from_secs(2);
const MOST_REFUSED: usize = 256;

/// What tmux said, kept: that a process was started as a box does not change
/// while it runs.
#[derive(Debug)]
pub(super) struct BoxedInTmux {
    known: Mutex<Vec<ProcessId>>,
    refused: Mutex<Vec<(ProcessId, Instant)>>,
    turns: Semaphore,
}

impl Default for BoxedInTmux {
    fn default() -> Self {
        Self {
            known: Mutex::default(),
            refused: Mutex::default(),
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

    /// Whether tmux said no to this one a moment ago.
    fn was_refused(&self, process: ProcessId) -> bool {
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        refused.retain(|(_, since)| since.elapsed() < NO_FOR);
        refused.iter().any(|(one, _)| *one == process)
    }

    fn keep_the_no(&self, process: ProcessId) {
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        if refused.len() < MOST_REFUSED {
            refused.push((process, Instant::now()));
        }
    }

    /// Whether this is the outer process of a pane with a box. A yes is kept
    /// while the process runs, a no for a moment ([`NO_FOR`]).
    async fn is_one(&self, host: &dyn Host, process: u32) -> bool {
        let Some(process) = ProcessId::of(process) else {
            return false;
        };
        if self.knows(process) {
            return true;
        }
        if self.was_refused(process) {
            return false;
        }
        let Ok(_turn) = self.turns.acquire().await else {
            return false;
        };
        // Whoever had the turn before may have asked the same.
        if self.knows(process) {
            return true;
        }
        if self.was_refused(process) {
            return false;
        }
        let first = host.boxed_processes().await.unwrap_or_default();
        let is_one = is_the_outer_one(process, first).await && process.still_runs();
        if is_one {
            self.keep(process);
        } else {
            self.keep_the_no(process);
        }
        is_one
    }
}

/// Whether a process is the outer one of a box in one of the panes with these
/// first processes: one of them, or the box a shell among them has started.
///
/// Nothing in a box can be the child of such a shell: who loses its parent
/// there falls to the first process of the box. A program outside that is one
/// (the shell read it from a file of the user's) speaks for what it has
/// started itself, and gains nothing.
async fn is_the_outer_one(process: ProcessId, first: Vec<u32>) -> bool {
    if first.contains(&process.number) {
        return true;
    }
    let looked = move || {
        let parent = seen_in_proc(process.number).map(|seen| seen.parent);
        parent.is_some_and(|parent| first.contains(&parent)) && was_started_as_box(process.number)
    };
    tokio::task::spawn_blocking(looked).await.unwrap_or(false)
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
    /// tmux); if a no is asked for again at once (finding L7); or if it is
    /// kept for longer than a moment.
    #[tokio::test(start_paused = true)]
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
            assert_eq!(asked(&machine), 1);
            tokio::time::advance(NO_FOR).await;
            assert!(!boxed.is_one(&machine, me).await);
            assert_eq!(asked(&machine), 2);
        }
    }

    /// Finding M5. Fails if the box behind a shell that stays in front of it is
    /// not known (`fish` does not make way for its last command), if anything
    /// else such a shell started counts as one, or if a box further down does:
    /// that one was started inside.
    #[tokio::test]
    async fn the_box_a_shell_has_started_is_known_and_nothing_else_of_it() {
        use std::io::BufRead;
        use std::process::{Child, Command, Stdio};
        // A script called `box` has the words of a box: `sh box -- sh`. It
        // says its number and ends with its input.
        let place = tempfile::tempdir().expect("a directory");
        let script = "echo $$; while read -r line; do :; done";
        for name in ["box", "other"] {
            std::fs::write(place.path().join(name), script).expect("written");
        }
        let started = |line: &str| -> (Child, ProcessId) {
            let mut shell = Command::new("/bin/sh")
                .args(["-c", line])
                .current_dir(place.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("a shell");
            let mut said = String::new();
            let mut words = std::io::BufReader::new(shell.stdout.take().expect("its words"));
            words.read_line(&mut said).expect("a number");
            let number = said.trim().parse().expect("a number");
            (shell, ProcessId::of(number).expect("it runs"))
        };
        let (mut shell, one) = started("exec 3<&0; /bin/sh box -- sh <&3 & wait");
        assert!(is_the_outer_one(one, vec![shell.id()]).await);
        assert!(is_the_outer_one(one, vec![one.number]).await);
        assert!(!is_the_outer_one(one, vec![std::process::id()]).await);
        assert!(!is_the_outer_one(one, Vec::new()).await);
        let (mut second, other) = started("exec 3<&0; /bin/sh other -- sh <&3 & wait");
        assert!(!is_the_outer_one(other, vec![second.id()]).await);
        let below = "exec 3<&0; (/bin/sh box -- sh <&3 & wait) & wait";
        let (mut third, deep) = started(below);
        assert!(!is_the_outer_one(deep, vec![third.id()]).await);
        for shell in [&mut shell, &mut second, &mut third] {
            // Closing its input ends what it started, and that ends it.
            drop(shell.stdin.take());
            shell.wait().expect("collected");
        }
    }
}
