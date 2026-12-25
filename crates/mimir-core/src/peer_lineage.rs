//! Whether a program that connects to the socket of the control interface
//! runs inside an isolated pane (`docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", finding T10 of the threat model).
//!
//! Isolation hid a pane from clients. It did not keep the program in that
//! pane from being a client: with access switched on, an agent in an
//! isolated pane connected like any program of the user and read every
//! other pane. So the server asks, before it greets a client and again
//! after every isolation since, whether the process at the other end of
//! the socket descends from the first process of an isolated pane of this
//! machine ([`PeerCheck`]). The line of parents comes from `/proc`
//! ([`lineage`]).
//!
//! - **A failure turns away.** A peer without a process number, a line of
//!   parents that cannot be read, an isolated pane whose first process
//!   cannot be told: the connection is closed without a word to the
//!   program. The user is told, and the log has a line
//!   (`crate::audit::PEER_ACTIONS`): no connection is refused in silence.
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
use std::io::Read;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use mimir_proto::{Request, Response};

use crate::audit::{AuditLog, AuditSink};
use crate::core::Core;

/// The most processes a line of parents is followed over. No real line is
/// near it; one that is longer is not believed.
const MAX_DEPTH: usize = 128;
/// The most bytes of a `stat` file that are read: far more than one has.
const MAX_STAT_BYTES: u64 = 4096;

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

/// The parent in the text of a `stat` file: `pid (comm) state ppid ...`.
/// The name in brackets may hold anything, brackets and spaces too, so the
/// fields are counted from the last closing bracket.
fn parent_in(stat: &str) -> Option<u32> {
    let (_, after_name) = stat.rsplit_once(')')?;
    let mut fields = after_name.split_ascii_whitespace();
    let _state = fields.next()?;
    fields.next()?.parse().ok()
}

/// The process `pid` and its parents, as `proc` (a mounted `/proc`) tells
/// them, up to and without the first process of the system (1) and the
/// process `own` (Mimir itself), neither of which is read: nothing above
/// them can be inside a pane. `None` for a process the system did not name
/// (0), where one of the others cannot be read, or where the line does not
/// end.
pub fn lineage_in(proc: &Path, pid: u32, own: u32) -> Option<Vec<u32>> {
    if pid == 0 {
        return None;
    }
    let mut line = Vec::new();
    let mut next = pid;
    // A parent of 0 is the top of what this system shows.
    while next != 0 && next != 1 && next != own {
        if line.len() >= MAX_DEPTH || line.contains(&next) {
            return None;
        }
        line.push(next);
        let file = std::fs::File::open(proc.join(next.to_string()).join("stat")).ok()?;
        let mut stat = String::new();
        file.take(MAX_STAT_BYTES).read_to_string(&mut stat).ok()?;
        next = parent_in(&stat)?;
    }
    Some(line)
}

/// [`lineage_in`] of this system and this process.
pub fn lineage(pid: u32) -> Option<Vec<u32>> {
    lineage_in(Path::new("/proc"), pid, std::process::id())
}

/// Whether a line of parents passes through one of these processes.
pub fn comes_from(lineage: &[u32], roots: &[u32]) -> bool {
    lineage.iter().any(|process| roots.contains(process))
}

/// The look at a peer as the program gives it to the server of the control
/// interface: the core knows which panes are isolated and where their
/// first processes are, the window counts the isolations
/// ([`IsolationSeen`]), and every program that is turned away gets a line
/// in the log of the AI clients.
pub struct LineageCheck {
    core: Core,
    seen: Arc<IsolationSeen>,
    log: Arc<AuditLog>,
}

impl LineageCheck {
    /// `seen` counts the isolations of this run, as the window hears them.
    pub fn new(core: Core, seen: Arc<IsolationSeen>, log: Arc<AuditLog>) -> Self {
        Self { core, seen, log }
    }
}

impl PeerCheck for LineageCheck {
    fn isolations(&self) -> u64 {
        self.seen.times()
    }

    fn turns_away(&self, pid: Option<u32>) -> Checked<'_> {
        Box::pin(async move {
            // No pane was isolated in this run: there is none to run in.
            if !self.seen.ever() {
                return false;
            }
            // A peer the system does not name is asked about as 0: the
            // core says of it that nobody can place it, and tells the
            // window.
            let asked = Request::FromIsolatedPane {
                pid: pid.unwrap_or(0),
            };
            let (away, placed) = match self.core.request(asked).await {
                Response::FromIsolatedPane { isolated, placed } => (isolated, placed),
                // The core did not answer the question: nobody can say.
                _ => (true, false),
            };
            if away {
                let word = if placed {
                    "peer_in_isolated_pane"
                } else {
                    "peer_not_placed"
                };
                let log = Arc::clone(&self.log);
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = log.record(&crate::vault_lock::vault_entry(word));
                })
                .await;
            }
            away
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `/proc` of a test: each process with its parent and its name.
    fn proc_with(processes: &[(u32, u32, &str)]) -> tempfile::TempDir {
        let proc = tempfile::tempdir().unwrap();
        for (pid, parent, name) in processes {
            let directory = proc.path().join(pid.to_string());
            std::fs::create_dir(&directory).unwrap();
            let stat = format!("{pid} ({name}) S {parent} {pid} {pid} 0 -1 4194304\n");
            std::fs::write(directory.join("stat"), stat).unwrap();
        }
        proc
    }

    /// Fails if the line stops at the peer (`next = parent_in(..)` taken
    /// out), or if the name of a process is taken for its fields.
    #[test]
    fn the_line_of_parents_leads_to_the_shell_of_the_pane_whatever_a_program_is_called() {
        let proc = proc_with(&[
            (1, 0, "systemd"),
            (700, 1, "mimir"),
            (800, 700, "sh"),
            // A name with a bracket and spaces in it, and a number that
            // would be taken for the parent.
            (900, 800, "claude) R 1 (x"),
            (950, 900, "mimir mcp"),
            (990, 1, "another program"),
        ]);
        // Mimir is 700: the line ends below it, and below the first
        // process of the system.
        let line = lineage_in(proc.path(), 950, 700).unwrap();
        assert_eq!(line, [950, 900, 800]);
        // The shell of the isolated pane is 800.
        assert!(comes_from(&line, &[800]));
        let beside = lineage_in(proc.path(), 990, 700).unwrap();
        assert_eq!(beside, [990]);
        assert!(!comes_from(&beside, &[800]));
        assert!(!comes_from(&line, &[]));
    }

    /// Fails if a line that cannot be read to its end is taken for one
    /// that does not pass through an isolated pane.
    #[test]
    fn a_line_that_cannot_be_read_to_its_end_is_no_line() {
        // The parent of 950 is gone; 20 and 21 are each other's parents;
        // 30 has a file that is no `stat`.
        let proc = proc_with(&[(950, 900, "mimir mcp"), (20, 21, "a"), (21, 20, "b")]);
        std::fs::create_dir(proc.path().join("30")).unwrap();
        std::fs::write(proc.path().join("30").join("stat"), "30 (x) S none").unwrap();
        // And 0 is what the kernel says for a process it does not name.
        for pid in [950, 20, 30, 4242, 0] {
            assert_eq!(lineage_in(proc.path(), pid, 700), None, "{pid}");
        }
    }

    /// Finding IK-6 of the review: where `/proc` hides the processes of
    /// other users, what is above Mimir and the first process of the
    /// system does not read, and the check turned every client away.
    /// Fails if the line is read beyond Mimir or beyond process 1.
    #[test]
    fn nothing_above_mimir_and_the_first_process_is_read() {
        // Neither 1 nor Mimir (700) nor Mimir's parent has a file here:
        // as with `hidepid`, or for a process of another user.
        let proc = proc_with(&[
            (800, 700, "sh"),
            (950, 800, "mimir mcp"),
            (990, 1, "beside"),
        ]);
        assert_eq!(lineage_in(proc.path(), 950, 700), Some(vec![950, 800]));
        assert_eq!(lineage_in(proc.path(), 990, 700), Some(vec![990]));
        // Read on, it would not end.
        assert_eq!(lineage_in(proc.path(), 950, 4242), None);
    }

    /// Against the real `/proc`: this test's own line of parents can be
    /// read and starts with the test itself.
    #[test]
    fn this_process_has_a_line_of_parents() {
        let me = std::process::id();
        // Read as another process would read it: from this one up.
        let line = lineage_in(Path::new("/proc"), me, 0).expect("the line of this process");
        assert_eq!(line.first(), Some(&me));
        // Mimir's own line ends at Mimir.
        assert_eq!(lineage(me), Some(Vec::new()));
    }
}
