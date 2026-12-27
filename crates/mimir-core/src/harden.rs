//! What the program `mimir` does to itself before anything else
//! (`docs/SPEC.md`, "Mimirs eigener Speicher"): no other process of the user
//! may read its memory, and it never leaves a core dump behind.
//!
//! Mimir holds the key of the open vault, secrets taken from it for a
//! login, and what the panes show. Two things keep them in the process:
//!
//! - **Not dumpable** (`prctl(PR_SET_DUMPABLE, 0)`): another process of the
//!   same user can neither attach a debugger (`ptrace`) nor read
//!   `/proc/<pid>/mem` or `/proc/<pid>/environ`, and the kernel writes no
//!   core dump of it. The mark ends with every `execve`, so the programs
//!   Mimir starts are as dumpable as anywhere else.
//! - **No core file** (`RLIMIT_CORE` 0, the soft limit only): also where a
//!   system writes the dumps of programs that are not dumpable. Unlike the
//!   mark, a limit is handed on to every child. The shells of the panes on
//!   this machine get the limit the user had back ([`give_back_core_limit`])
//!   right after they start, so that the user's own programs dump as they
//!   always did; `ssh` and Mimir's helpers keep 0, since they hold the
//!   secrets of a login.
//!
//! One thing they do not keep there, and Mimir can only say so
//! ([`Hardened::swap`], `crate::swap`): the system may write pages of this
//! process to its swap when memory is short, and all of memory when the
//! machine hibernates. The key of the vault lives in a page that is locked
//! into memory and kept out of dumps where the system allows it
//! ([`Hardened::key_memory`]); the memory Argon2id works in is wiped and not
//! locked. Mimir looks at the swap of the machine once at its start, and the
//! page "Vault" says what it found and whether the key is locked.

use std::sync::OnceLock;

use rustix::process::{DumpableBehavior, Pid, Resource, Rlimit};

pub use crate::secrets::KeyMemory;
pub use crate::swap::Swap;

/// The limit for core files this process had when it started.
static STARTED_WITH: OnceLock<Rlimit> = OnceLock::new();

/// What [`harden`] did, for the start of the program to say if it failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hardened {
    pub not_dumpable: bool,
    pub no_core_file: bool,
    /// How the swap of the machine stood at the start: where pages of this
    /// process can end up that the system swaps out. Told on the page
    /// "Vault"; it is no part of [`Hardened::is_whole`], because nothing
    /// Mimir did or failed to do decides it.
    pub swap: Swap,
    /// Whether the key of the vault can be kept in memory that is locked
    /// and out of dumps (`crate::secrets::key_memory`), as tried at the
    /// start. Not being able to is no failure of the hardening and no part
    /// of [`Hardened::is_whole`]: the key is then wiped as before, and the
    /// page "Vault" says that it can reach the swap.
    pub key_memory: KeyMemory,
}

impl Hardened {
    /// Both held: what a core is told by default
    /// (`crate::core::CoreOptions::memory`), for tests and embedders that
    /// harden no process of their own. The program says what [`harden`]
    /// did instead, and a test of the other case says so.
    pub const WHOLE: Self = Self {
        not_dumpable: true,
        no_core_file: true,
        swap: Swap::None,
        key_memory: KeyMemory::Locked,
    };

    /// Whether both held. The limit alone is not enough: a system that
    /// hands core dumps to a program (`core_pattern` starting with `|`,
    /// such as `systemd-coredump`) ignores it, and only the mark keeps the
    /// kernel from making a dump at all.
    ///
    /// The swap is not asked here: swap in clear is the state of most
    /// machines, and a vault that refused to open on all of them would
    /// teach its users to click the refusal away. It is said on the page
    /// "Vault" instead, with what to do about it (`docs/SPEC.md`, "Nach der
    /// Prüfung des Tresors", V-M1; the question is in `docs/BLOCKED.md`).
    pub fn is_whole(self) -> bool {
        self.not_dumpable && self.no_core_file
    }
}

/// Makes this process not dumpable and sets its soft limit for core files
/// to 0; the hard limit stays, so that the limit of a child can be given
/// back. Called on the first line of `main` in every mode of the program.
/// Calling it again changes nothing.
pub fn harden() -> Hardened {
    let started = *STARTED_WITH.get_or_init(|| rustix::process::getrlimit(Resource::Core));
    let not_dumpable =
        rustix::process::set_dumpable_behavior(DumpableBehavior::NotDumpable).is_ok();
    let no_core_file = rustix::process::setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: started.maximum,
        },
    )
    .is_ok();
    Hardened {
        not_dumpable,
        no_core_file,
        swap: crate::swap::state(),
        key_memory: crate::secrets::key_memory(),
    }
}

/// Gives the program with this number (a shell of a pane on this machine,
/// just started) the limit for core files the user had before Mimir set
/// its own to 0. Nothing if [`harden`] was not called. A failure is not
/// worth more than that: the program then keeps 0.
pub fn give_back_core_limit(pid: u32) {
    let Some(started) = STARTED_WITH.get() else {
        return;
    };
    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    let _ = rustix::process::prlimit(Some(pid), Resource::Core, *started);
}

/// The program of a pane in tmux on this machine, started so that it gets
/// the user's limit for core files back: the tmux server was started by
/// Mimir and holds 0, and a limit given to the client after its start would
/// come too late for the server. A shell in front of the program raises its
/// own soft limit (never above the hard one) and becomes the program. The
/// program as it is where nothing is to be given back.
pub fn program_with_core_limit(program: Vec<String>) -> Vec<String> {
    let Some(started) = STARTED_WITH.get() else {
        return program;
    };
    // `ulimit -c` counts blocks of 512 bytes in dash and bash.
    let limit = match started.current {
        None => "unlimited".to_owned(),
        Some(0) => return program,
        Some(bytes) => (bytes / 512).max(1).to_string(),
    };
    let mut wrapped = vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        format!("ulimit -S -c {limit} 2>/dev/null; exec \"$@\""),
        "mimir-pane".to_owned(),
    ];
    wrapped.extend(program);
    wrapped
}

/// Whether this process is not dumpable now.
pub fn is_not_dumpable() -> bool {
    rustix::process::dumpable_behavior().is_ok_and(|now| now == DumpableBehavior::NotDumpable)
}
