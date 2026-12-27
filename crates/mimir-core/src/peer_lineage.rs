//! Whether a program that connects to the socket of the control interface
//! runs inside an isolated pane (`docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", finding T10 of the threat model).
//!
//! Isolation hid a pane from clients. It did not keep the program in that
//! pane from being a client: with access switched on, an agent in an
//! isolated pane connected like any program of the user and read every
//! other pane. So the server asks, before it greets a client and again
//! after every isolation since, whether the process at the other end of
//! the socket descends from a process of an isolated pane or session of this
//! machine ([`PeerCheck`]). The line of parents comes from `/proc`
//! ([`lineage`]).
//!
//! - **A failure turns away.** A peer without a process number, a line of
//!   parents that cannot be read, an isolated pane whose first process
//!   cannot be told: the connection is closed without a word to the
//!   program. The user is told, and the log has a line
//!   (`crate::audit::PEER_ACTIONS`): no connection is refused in silence.
//!   At most one line a minute for each reason, with the number of those in
//!   between ([`LINE_EVERY`]).
//! - **A session without a pane counts.** One that was left isolated goes on
//!   when its pane is closed, detached or not opened again after a restart,
//!   and so does the agent in it (`core/closed.rs`).
//! - **The line is read no further than it has to be.** It ends at the
//!   first process of the system and at Mimir itself: neither can be
//!   inside a pane, and what is above them (a login, a display manager)
//!   is often not readable for the user, with `/proc` mounted `hidepid`
//!   on a hardened machine. A check that needed those would turn every
//!   client away (finding IK-6 of the review).
//! - **What this does not see**, said in the specification and on the page
//!   "AI": a program that leaves the line of its parents. `tmux run-shell`
//!   and `tmux new-window` on Mimir's own server start it under the tmux
//!   server, not under the shell of the pane, and that takes one command;
//!   a double fork, `systemd-run --user` or a container do the same. The
//!   check keeps the agent of an isolated pane from using the client it
//!   was set up with; it does not hold a program that wants out. A
//!   program on an SSH host reaches the socket only if the user forwards
//!   it there.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mimir_proto::{Request, Response};
use tokio::time::Instant;

use crate::audit::{AuditLog, AuditSink, PEER_ACTIONS};
use crate::core::Core;
use crate::lineage::{ancestry_below, seen_in_proc, ProcessId};

/// How often at most a turning away gets a line of its own in the log, and
/// the user a word of it, for each of the two reasons. What comes in between
/// is one line with its number: a program that connects in a loop, before it
/// has shown any key, must not push the log out of its files (finding M4 of
/// the review of 27 December 2026).
pub const LINE_EVERY: Duration = Duration::from_secs(60);

/// Counts the isolations of a run. Whoever checked a peer against the
/// isolated panes checks again when the count has changed.
#[derive(Debug, Default)]
pub struct IsolationSeen(AtomicU64);

impl IsolationSeen {
    /// A pane was isolated.
    pub fn isolated(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    /// How many times a pane was isolated in this run.
    pub fn times(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    /// Whether a pane was isolated in this run at all.
    pub fn ever(&self) -> bool {
        self.times() > 0
    }
}

/// The answer of a [`PeerCheck`], later.
pub type Checked<'a> = Pin<Box<dyn Future<Output = bool> + Send + 'a>>;

/// What a server asks about the process at the other end of a connection.
pub trait PeerCheck: Send + Sync + 'static {
    /// How many times a pane was isolated so far: a connection that was
    /// checked is checked again when this has changed.
    fn isolations(&self) -> u64;

    /// Whether the connection is to be closed: the process runs inside an
    /// isolated pane, or nobody can say that it does not. `pid` is `None`
    /// where the system did not name the process.
    fn turns_away(&self, pid: Option<u32>) -> Checked<'_>;
}

/// The process `pid` and its parents, up to and without the first process of
/// the system and Mimir itself, neither of which is read: nothing above them
/// can be inside a pane. `None` wherever not all of it is known
/// (`crate::lineage`).
pub(crate) fn lineage(pid: u32) -> Option<Vec<ProcessId>> {
    let process = ProcessId::of(pid)?;
    let stops = [1, std::process::id()];
    ancestry_below(process, &stops, seen_in_proc)
}

/// Whether a line of parents passes through one of these processes.
pub(crate) fn comes_from(lineage: &[ProcessId], roots: &[u32]) -> bool {
    lineage
        .iter()
        .any(|process| roots.contains(&process.number))
}

/// The look at a peer as the program gives it to the server of the control
/// interface: the core knows which panes are isolated and where their
/// first processes are, the window counts the isolations
/// ([`IsolationSeen`]), and every program that is turned away gets a line
/// in the log of the AI clients.
pub struct LineageCheck {
    core: Core,
    seen: Arc<IsolationSeen>,
    lines: Arc<Lines>,
}

/// The lines of those that were turned away ([`LINE_EVERY`]).
struct Lines {
    log: Arc<AuditLog>,
    every: Duration,
    /// For "it runs inside" and for "nobody can say".
    paced: Mutex<[Paced; 2]>,
}

#[derive(Debug, Default, Clone, Copy)]
struct Paced {
    /// When the last line was due.
    last: Option<Instant>,
    /// How many came since that have no line yet, and those whose line could
    /// not be written.
    without: u64,
    /// Whether somebody waits to write that number.
    waited_for: bool,
}

/// The word of the log for a program that was turned away.
fn word(placed: bool) -> &'static str {
    PEER_ACTIONS[usize::from(!placed)]
}

impl Lines {
    /// Notes one that was turned away: with a line of its own, or in the
    /// number of the next one, which is written once the pause is over
    /// whether or not another comes. One whose line could not be written
    /// goes into that number as well (finding N7 of the second review of 27
    /// December 2026: it was gone without a word).
    async fn turned_away(self: &Arc<Self>, placed: bool) {
        let at = usize::from(!placed);
        let now = Instant::now();
        let has_its_own = {
            let mut paced = self.paced.lock().unwrap_or_else(PoisonError::into_inner);
            let paced = &mut paced[at];
            let due = paced
                .last
                .is_none_or(|last| now.duration_since(last) >= self.every);
            if due {
                paced.last = Some(now);
            }
            due
        };
        if has_its_own {
            let lines = Arc::clone(self);
            let written = tokio::task::spawn_blocking(move || {
                let entry = crate::vault_lock::vault_entry(word(placed));
                lines.log.record(&entry).is_ok()
            })
            .await;
            if written.unwrap_or(false) {
                return;
            }
        }
        let first = {
            let mut paced = self.paced.lock().unwrap_or_else(PoisonError::into_inner);
            let paced = &mut paced[at];
            paced.without = paced.without.saturating_add(1);
            !std::mem::replace(&mut paced.waited_for, true)
        };
        if first {
            tokio::spawn(Arc::clone(self).tells_the_number(placed));
        }
    }

    /// Writes how many have no line of their own, at most once in a pause,
    /// until there is none left: a number the log did not take is kept and
    /// tried again after the next pause.
    async fn tells_the_number(self: Arc<Self>, placed: bool) {
        let at = usize::from(!placed);
        loop {
            let last = self.paced.lock().unwrap_or_else(PoisonError::into_inner)[at].last;
            tokio::time::sleep_until(last.unwrap_or_else(Instant::now) + self.every).await;
            let count = {
                let mut paced = self.paced.lock().unwrap_or_else(PoisonError::into_inner);
                paced[at].last = Some(Instant::now());
                std::mem::take(&mut paced[at].without)
            };
            let lines = Arc::clone(&self);
            let written = tokio::task::spawn_blocking(move || {
                let time = crate::hook_server::now_ms();
                lines
                    .log
                    .peers_turned_away(time, word(placed), count)
                    .is_ok()
            })
            .await;
            let mut paced = self.paced.lock().unwrap_or_else(PoisonError::into_inner);
            let paced = &mut paced[at];
            if !written.unwrap_or(false) {
                paced.without = paced.without.saturating_add(count);
            }
            // Looked at and given up in one turn: whoever comes next either
            // is in the number that is still waited for, or waits itself.
            if paced.without == 0 {
                paced.waited_for = false;
                return;
            }
        }
    }
}

impl LineageCheck {
    /// `seen` counts the isolations of this run, as the window hears them.
    pub fn new(core: Core, seen: Arc<IsolationSeen>, log: Arc<AuditLog>) -> Self {
        Self::pausing(core, seen, log, LINE_EVERY)
    }

    /// The same with another pause between two lines, for tests.
    pub fn pausing(
        core: Core,
        seen: Arc<IsolationSeen>,
        log: Arc<AuditLog>,
        every: Duration,
    ) -> Self {
        let lines = Arc::new(Lines {
            log,
            every,
            paced: Mutex::default(),
        });
        Self { core, seen, lines }
    }
}

impl PeerCheck for LineageCheck {
    fn isolations(&self) -> u64 {
        self.seen.times()
    }

    fn turns_away(&self, pid: Option<u32>) -> Checked<'_> {
        Box::pin(async move {
            // The core is asked also where no pane was isolated in this run:
            // a session an earlier run left isolated goes on without a pane
            // (finding M3 of the review of 27 December 2026). A peer the
            // system does not name is asked about as 0: the core says of it
            // that nobody can place it.
            let asked = Request::FromIsolatedPane {
                pid: pid.unwrap_or(0),
            };
            let (away, placed) = match self.core.request(asked).await {
                Response::FromIsolatedPane { isolated, placed } => (isolated, placed),
                // The core did not answer the question: nobody can say.
                _ => (true, false),
            };
            if away {
                self.lines.turned_away(placed).await;
            }
            away
        })
    }
}
