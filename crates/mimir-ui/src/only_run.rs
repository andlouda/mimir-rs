//! Whether this run is the one that keeps the window (`docs/SPEC.md`,
//! "Zwei Mimir nebeneinander").
//!
//! The list of open sessions and the geometry are the picture of one
//! window. The first Mimir of an instance holds its lock
//! ([`mimir_core::run_lock`]) and keeps them. One started beside it opens
//! all the same and says so, but it neither reads nor writes them, takes up
//! none of the first one's sessions, takes over no file of before and holds
//! its own programs in no session: a session of this machine that it made
//! would have the name of one of the first one's.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mimir_core::run_lock::RunLock;
use mimir_core::store::{Store, MARK_AGE_MS};
use rust_i18n::t;

use crate::places::Paths;
use crate::startup::Persistence;

/// The kinds of entries that come and go with every session. None of
/// them is asked for a deleted entry: a mark of such a kind decides
/// nothing, and one that is gone says the same as one that never was.
///
/// The switches and the highest levels of panes are among them since 25
/// December 2026 (finding SF-5 of the audit of what Mimir writes to this
/// machine): one entry each per session, deleted when the session ends,
/// and the gate lists the kind on every call, opening every mark. A live
/// entry of these two counts only with its seal; the mark of a deleted one
/// was never read for anything, and the seal of the entry went with it.
/// Only marks older than `MARK_AGE_MS` go, as for the others.
pub const CHURNING_KINDS: [&str; 8] = [
    crate::session_list::KIND,
    mimir_core::HOST_SESSION_KIND,
    crate::pane_names::KIND,
    crate::pane_folders::MEMBER_KIND,
    // A note that is gone and one that never was say the same.
    mimir_core::seal::KNOWN_KIND,
    // A new entry for every click on a set in a pane.
    mimir_core::sets::PANE_SETS_KIND,
    mimir_core::access::SWITCH_KIND,
    mimir_core::access::PANE_LEVEL_KIND,
];

/// What this run may keep of the window.
#[derive(Debug)]
pub struct OnlyRun {
    standing: Standing,
}

#[derive(Debug)]
enum Standing {
    /// The lock is this run's, until it is let go of.
    First { _lock: RunLock },
    /// The environment names no place for the state of programs: nothing of
    /// the window is kept there by any run.
    NoPlace,
    /// Another run holds the lock.
    Beside,
    /// Whether another run holds it cannot be told, for this reason.
    /// Treated as [`Standing::Beside`].
    Unknown(String),
}

impl OnlyRun {
    /// Takes the lock of the instance these places belong to, waiting at
    /// most `wait` for a run that is just ending.
    pub fn start(paths: &Paths, wait: Duration) -> Self {
        let Some(state) = paths.geometry.as_deref().and_then(Path::parent) else {
            return Self {
                standing: Standing::NoPlace,
            };
        };
        let standing = match RunLock::take(state, wait) {
            Ok(Some(lock)) => Standing::First { _lock: lock },
            Ok(None) => Standing::Beside,
            Err(error) => Standing::Unknown(error.to_string()),
        };
        Self { standing }
    }

    /// Whether this run reads and writes the list of sessions and the
    /// geometry, takes up the sessions the last run left and takes over the
    /// files of before.
    pub fn keeps_the_window(&self) -> bool {
        matches!(self.standing, Standing::First { .. } | Standing::NoPlace)
    }

    /// What keeps the programs of the panes in this run, where the settings
    /// say `wanted`.
    pub fn persistence(&self, wanted: Persistence) -> Persistence {
        if self.keeps_the_window() {
            wanted
        } else {
            Persistence::None
        }
    }

    /// Has the old deletion marks of what comes and goes removed
    /// ([`Store::purge_marks`]), on a thread of its own: only by the run
    /// that keeps the window, so that no two do it at once. Gives back the
    /// thread for a test to wait for.
    pub fn tidy(&self, store: Arc<Store>) -> Option<std::thread::JoinHandle<usize>> {
        if !self.keeps_the_window() {
            return None;
        }
        std::thread::Builder::new()
            .name("mimir-tidy".to_owned())
            .spawn(move || {
                // What cannot be removed now is tried at the next start.
                CHURNING_KINDS
                    .iter()
                    .filter_map(|kind| store.purge_marks(kind, MARK_AGE_MS).ok())
                    .sum()
            })
            .ok()
    }

    /// Has the files removed that writes of a killed run left in these
    /// directories of Mimir's (`mimir_core::whole_file::sweep`), on a thread
    /// of its own, by the same run and for the same reason.
    pub fn sweep(&self, roots: Vec<PathBuf>) -> Option<std::thread::JoinHandle<usize>> {
        if !self.keeps_the_window() {
            return None;
        }
        std::thread::Builder::new()
            .name("mimir-sweep".to_owned())
            .spawn(move || {
                let age = mimir_core::whole_file::LEFTOVER_AGE;
                roots
                    .iter()
                    .map(|root| mimir_core::whole_file::sweep(root, age))
                    .sum()
            })
            .ok()
    }

    /// What the window says about it at its bottom edge, if there is
    /// something to say.
    pub fn notice(&self) -> Option<String> {
        match &self.standing {
            Standing::First { .. } | Standing::NoPlace => None,
            Standing::Beside => Some(t!("notice.second_run").into_owned()),
            Standing::Unknown(reason) => {
                Some(t!("notice.second_run_unknown", reason = reason).into_owned())
            }
        }
    }
}
