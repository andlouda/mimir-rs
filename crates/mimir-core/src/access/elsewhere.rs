//! A session of this window that is isolated in another one (`docs/SPEC.md`,
//! "Isolation: was über ein Terminal hinaus gilt", "Dieselbe Sitzung in zwei
//! Fenstern"; finding M3 of the second review of auto mode, 30 December 2026).
//!
//! Two windows are two gates. An isolation was told to the gate of its own
//! window alone, so the other one went on letting clients read, type and run
//! commands in the very session the user had just closed to them. The gap was
//! there before auto mode; with it nobody was asked either.
//!
//! The record of the isolated panes (`crate::isolated_panes`) is what both
//! see. This gate looks at it before every call, at the start and right before
//! the call is carried out ([`Gate::look_elsewhere`], from `Gate::check`):
//!
//! - **A session that stands isolated there is isolated here:** its panes are
//!   none for clients, like those the user isolated in this window
//!   ([`State::lacks`] names them, so every rule that asks for an isolated
//!   pane finds them), and what the user had given in them ends as it does at
//!   an isolation here: auto mode with its entry, the switch for simple
//!   commands that lives in memory, the permissions for the pane.
//! - **Where the record cannot be read nothing runs unasked** in a pane that
//!   shows a session ([`State::is_in_doubt`]): no approval of any kind counts
//!   there, and the user is asked. Not isolated: that would close every pane
//!   for one damaged file, and the user's own answer is a sound ground.
//! - **Lifted** there, the panes are reachable again; what had been given does
//!   not come back. The user can lift it here as well, by isolating the pane
//!   and letting it go: their later word counts in this window.
//!
//! Between the click in the other window and the entry on the disk lies a
//! moment, and a call that is decided in it goes through. A pane without a
//! session is nobody else's and is not looked for.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use tokio::time::timeout;

use super::auto_mode::AutoEnd;
use super::{open_call, Gate, State};
use crate::isolated_panes::on_disk::{stands, ShownHere};
use crate::isolated_panes::pane_records::{self, Entries};
use crate::store::Store;

/// How long the disk may take. After that nobody can say.
const PATIENCE: Duration = Duration::from_secs(2);
/// How old the last change of the folder has to be for what was read since to
/// count without reading it again: two changes closer together than the file
/// system tells times apart would look like one.
const SETTLED: Duration = Duration::from_secs(2);

/// What was read of the record, and when its folder had changed last.
type LastRead = Option<(PathBuf, SystemTime, Arc<Entries>)>;

/// What the gate knows of the isolations of other windows.
#[derive(Debug, Default)]
pub(super) struct Elsewhere {
    isolated: BTreeSet<u64>,
    in_doubt: BTreeSet<u64>,
    /// When the user lifted the isolation of a pane in this window last.
    lifted_here: BTreeMap<u64, u64>,
    /// The panes this window isolated by itself ([`State::heard_here`]).
    windows_own: BTreeSet<u64>,
    /// Shared with the thread that reads.
    last_read: Arc<Mutex<LastRead>>,
}

impl State {
    /// Whether the session this pane shows is isolated in another window.
    pub(super) fn is_isolated_elsewhere(&self, pane: u64) -> bool {
        self.elsewhere.isolated.contains(&pane)
    }

    /// The panes of which that is so.
    pub(super) fn isolated_elsewhere(&self) -> &BTreeSet<u64> {
        &self.elsewhere.isolated
    }

    /// Whether nobody can say that for this pane: then nothing runs in it
    /// without a question.
    pub(super) fn is_in_doubt(&self, pane: u64) -> bool {
        self.elsewhere.in_doubt.contains(&pane)
    }

    /// This window isolates the pane or lets it go. Where the user lifts it,
    /// what began before is over here. One the window made itself, until it
    /// knew whose pane it is, is no word of the user's, and letting it go is
    /// none either: whose it was is kept from its beginning, for by its end
    /// nobody holds it any more.
    pub(super) fn heard_here(&mut self, pane: u64, isolated: bool) {
        if isolated {
            if self.widenings.is_the_windows_own(pane) {
                self.elsewhere.windows_own.insert(pane);
            } else {
                self.elsewhere.windows_own.remove(&pane);
            }
            return;
        }
        if !self.elsewhere.windows_own.remove(&pane) {
            let now = crate::record_clock::now_ms();
            self.elsewhere.lifted_here.insert(pane, now);
            self.elsewhere.isolated.remove(&pane);
        }
    }

    /// The pane is closed.
    pub(super) fn forget_elsewhere(&mut self, pane: u64) {
        self.elsewhere.isolated.remove(&pane);
        self.elsewhere.in_doubt.remove(&pane);
        self.elsewhere.lifted_here.remove(&pane);
        self.elsewhere.windows_own.remove(&pane);
    }

    /// What was given in a pane whose session another window isolated ends,
    /// as at an isolation here ([`super::UserChange::Isolated`]). `true` if a
    /// switch for simple commands was among it, which owes an entry.
    fn close_as_elsewhere(&mut self, pane: u64) -> bool {
        // A yes that waits for its turn is not kept any more.
        *self.isolations.entry(pane).or_default() += 1;
        self.end_auto(pane, AutoEnd::Isolated);
        self.pane_allowed.retain(|allowed| allowed.pane != pane);
        self.simple.remove(&pane).is_some()
    }
}

/// The entries as the disk has them now; `None` where they cannot be read or
/// one of them could concern any session. Blocking.
fn read(store: &Store, last_read: &Mutex<LastRead>) -> Option<Arc<Entries>> {
    let folder = store.directory().join(pane_records::KIND);
    let changed = std::fs::metadata(&folder)
        .and_then(|found| found.modified())
        .ok();
    let mut last = last_read.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((of, at, entries)) = &*last {
        if *of == folder && Some(*at) == changed {
            return Some(Arc::clone(entries));
        }
    }
    let entries = Arc::new(pane_records::read(store).ok()?);
    if entries.unjudged > 0 {
        *last = None;
        return None;
    }
    // Looked at before it was read: a change since makes it another time.
    *last = changed
        .filter(|at| at.elapsed().is_ok_and(|ago| ago > SETTLED))
        .map(|at| (folder, at, Arc::clone(&entries)));
    Some(entries)
}

impl Gate {
    /// The panes of this window whose session another window has isolated,
    /// for the window to mark.
    pub fn isolated_elsewhere(&self) -> BTreeSet<u64> {
        self.state().isolated_elsewhere().clone()
    }

    /// Looks at which sessions of this window's panes are isolated in another
    /// one. Before every call of a client, and before the hook of an agent is
    /// told anything of auto mode.
    pub(super) async fn look_elsewhere(&self) {
        // Without a place there is no record, and one that cannot be used
        // keeps every pane from clients anyway (`place`).
        let Some(store) = self.store() else {
            return;
        };
        let (shown, last_read) = {
            let state = self.state();
            let shown: Vec<(u64, ShownHere)> = state
                .places
                .iter()
                .map(|(pane, place)| {
                    let here = ShownHere {
                        profile: place.profile.clone(),
                        session: place.session.clone(),
                        made: state.sessions.get(pane).map(|session| session.created),
                        lifted_here: state.elsewhere.lifted_here.get(pane).copied(),
                    };
                    (*pane, here)
                })
                .collect();
            (shown, Arc::clone(&state.elsewhere.last_read))
        };
        if shown.is_empty() {
            return;
        }
        let panes: BTreeSet<u64> = shown.iter().map(|(pane, _)| *pane).collect();
        let look = tokio::task::spawn_blocking(move || {
            let entries = read(&store, &last_read)?;
            let isolated = shown
                .into_iter()
                .filter(|(_, here)| stands(&entries, here))
                .map(|(pane, _)| pane);
            Some(isolated.collect::<BTreeSet<u64>>())
        });
        let told = timeout(PATIENCE, look)
            .await
            .ok()
            .and_then(Result::ok)
            .flatten();
        let mut switched_off = Vec::new();
        let has_changed = {
            let mut state = self.state();
            match told {
                Some(isolated) => {
                    // Isolated in this window as well: that is said there.
                    let isolated: BTreeSet<u64> = isolated
                        .into_iter()
                        .filter(|pane| {
                            !state.isolated.contains(pane) && !state.closed.contains(pane)
                        })
                        .collect();
                    let new: Vec<u64> = isolated
                        .difference(&state.elsewhere.isolated)
                        .copied()
                        .collect();
                    for pane in new {
                        if state.close_as_elsewhere(pane) {
                            switched_off.push(pane);
                        }
                    }
                    let has_changed = isolated != state.elsewhere.isolated;
                    state.elsewhere.isolated = isolated;
                    state.elsewhere.in_doubt.clear();
                    has_changed
                }
                // What was known to be isolated stays so.
                None => {
                    state.elsewhere.in_doubt = panes;
                    false
                }
            }
        };
        if has_changed {
            self.ring();
            self.note_auto_ends().await;
            for pane in switched_off {
                let entry = self.simple_entry(pane, false);
                open_call::note(Arc::clone(&self.audit), entry).await;
            }
        }
    }
}
