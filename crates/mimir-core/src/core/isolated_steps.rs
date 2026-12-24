//! Marking by what changed during an isolation (`docs/SPEC.md`, "Vermerk:
//! lief isoliert", "Was vermerkt wird"; finding R3-H3 of the review of the
//! third round).
//!
//! Which session file belongs to which pane the core knows only now and
//! then. So it does not mark what it could attribute: it takes the listing
//! of the sessions of a machine when a pane there is isolated, takes it
//! again at every round over the agents, when the isolation ends and when
//! the pane goes, and marks whatever is new or has another time or size
//! than in the listing before. Only values of one machine are compared
//! with each other, never with the clock of this one.
//!
//! Everything here runs away from the core: a host may take its time.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use mimir_agents::{session_id, PROJECTS_DIRECTORY};
use mimir_proto::PaneId;
use tokio::time::timeout;

use super::IsolatedPanes;
use crate::agent::CLAUDE_DIRECTORY;
use crate::host::{plain_name, HomePath, Host};
use crate::isolated_panes::SessionRef;

/// How long a host gets to list its sessions for one step.
const LISTING_PATIENCE: Duration = Duration::from_secs(30);
/// How often at most the entry of a pane is told up to when everything is
/// in the marks: the entry is a file, and a round comes every two seconds.
const ADVANCE_EVERY_MS: u64 = 60_000;

/// The sessions of a machine as one listing showed them: for the name of
/// the project directory and the id of the session, the time of the last
/// change (by the clock of that machine) and the size. No file is read
/// for it.
pub(super) type Snapshot = HashMap<(String, String), (u64, u64)>;

/// What one step is told by the core, which knows the panes.
pub(super) struct Told {
    /// The project directory of the agent the last round found in the
    /// pane, with where it works. `None`: no agent was found, or not where
    /// it works, or nobody could look: every session of the machine counts.
    pub(super) scope: Option<String>,
    /// The sessions a hook attributes exactly to another pane on the same
    /// machine that is not isolated.
    pub(super) exempt: BTreeSet<(String, String)>,
    /// The isolation ended or the pane went: this is its last step.
    pub(super) last: bool,
}

/// The listing of the sessions of a machine. `None` where the host lets no
/// files be read, is not connected, fails or does not answer in time:
/// then nothing is known of what changed.
pub(super) async fn listing(host: &dyn Host) -> Option<Snapshot> {
    if !host.capabilities().await.read_files {
        return None;
    }
    let place = HomePath::new([CLAUDE_DIRECTORY, PROJECTS_DIRECTORY])?;
    let asked = timeout(LISTING_PATIENCE, host.list_files_one_below(&place)).await;
    let files = asked.ok()?.ok()?;
    let mut listed = Snapshot::new();
    for found in files {
        let Some(session) = session_id(&found.file.name) else {
            continue;
        };
        if plain_name(&found.directory) {
            let named = (found.directory, session.to_owned());
            listed.insert(named, (found.file.modified_ms, found.file.size));
        }
    }
    Some(listed)
}

/// The latest time of change a listing holds, by the clock of its machine;
/// 0 for an empty one.
pub(super) fn newest(listed: &Snapshot) -> u64 {
    listed.values().map(|(modified_ms, _)| *modified_ms).max().unwrap_or(0)
}

/// The sessions that are new in `now` or have another time or size than
/// in `before`, within the scope and without the exempt ones. With no
/// listing before (the machine could not be listed then) every session of
/// the scope counts as changed: what did change cannot be told.
pub(super) fn changed(
    before: Option<&Snapshot>,
    now: &Snapshot,
    scope: Option<&str>,
    exempt: &BTreeSet<(String, String)>,
) -> Vec<(String, String)> {
    let mut changed: Vec<(String, String)> = now
        .iter()
        .filter(|(named, state)| before.is_none_or(|before| before.get(*named) != Some(*state)))
        .map(|(named, _)| named.clone())
        .filter(|named| scope.is_none_or(|project| named.0 == project))
        .filter(|named| !exempt.contains(named))
        .collect();
    changed.sort();
    changed
}

/// The sessions an open entry of an earlier isolation is resolved to:
/// every one whose time of change is not before the time the entry
/// carries (both by the clock of the machine), or every one where it
/// carries none. `None` where the listing is as long as a listing gets and
/// every session in it qualifies: older ones that qualify too may lie
/// beyond it, and the entry stays open.
pub(super) fn since(listed: &Snapshot, baseline_ms: Option<u64>) -> Option<Vec<(String, String)>> {
    let qualifies = |modified_ms: u64| baseline_ms.is_none_or(|baseline| modified_ms >= baseline);
    let mut sessions: Vec<(String, String)> = listed
        .iter()
        .filter(|(_, (modified_ms, _))| qualifies(*modified_ms))
        .map(|(named, _)| named.clone())
        .collect();
    if sessions.len() >= crate::host::MAX_LISTED_FILES {
        return None;
    }
    sessions.sort();
    Some(sessions)
}

fn refs(profile: Option<&str>, sessions: Vec<(String, String)>, record: &str) -> Vec<(SessionRef, String)> {
    sessions
        .into_iter()
        .map(|(project, session)| {
            let session = SessionRef {
                profile: profile.map(str::to_owned),
                project,
                session,
            };
            (session, record.to_owned())
        })
        .collect()
}

impl IsolatedPanes {
    /// Begins to watch a pane that is isolated: writes its entry and takes
    /// the first listing of its machine. Nothing is marked by it.
    pub(super) async fn begin(&self, pane: PaneId, held_in: Option<String>) {
        let Some((since_ms, profile, host, turn)) = self.begun(pane) else {
            return;
        };
        let _turn = turn.lock().await;
        let records = Arc::clone(&self.records);
        let of = profile.clone();
        let writing =
            tokio::task::spawn_blocking(move || records.began(pane.0, held_in, of, since_ms));
        let record = writing.await.ok().flatten();
        let listed = match &host {
            Some(host) => listing(host.as_ref()).await,
            None => None,
        };
        if let (Some(record), Some(listed)) = (&record, &listed) {
            let (records, record, newest) = (Arc::clone(&self.records), record.clone(), newest(listed));
            let _ = tokio::task::spawn_blocking(move || records.advance(&record, newest)).await;
        }
        self.listed(pane, record, listed.map(Arc::new), None, crate::hook_server::now_ms());
    }

    /// One step for a pane that is watched: lists its machine again and
    /// marks what changed since the listing before. A step that finds
    /// another one of the same pane under way does nothing, unless it is
    /// the last one, which waits for its turn.
    pub(super) async fn step(&self, pane: PaneId, told: Told) {
        let Some(watched) = self.watched(pane) else {
            return;
        };
        let _turn = if told.last {
            watched.turn.lock().await
        } else {
            match watched.turn.try_lock() {
                Ok(turn) => turn,
                Err(_) => return,
            }
        };
        // Read again: the step before may have changed it.
        let Some(watched) = self.watched(pane) else {
            return;
        };
        let now_ms = crate::hook_server::now_ms();
        let listed = match &watched.host {
            Some(host) => listing(host.as_ref()).await,
            None => None,
        };
        let record = watched.record.clone().unwrap_or_default();
        let mut written = false;
        if let Some(listed) = &listed {
            let sessions = changed(
                watched.snapshot.as_deref(),
                listed,
                told.scope.as_deref(),
                &told.exempt,
            );
            let owed = refs(watched.profile.as_deref(), sessions, &record);
            let records = Arc::clone(&self.records);
            let owing = tokio::task::spawn_blocking(move || records.owe(owed));
            written = matches!(owing.await, Ok(Ok(())));
        }
        let due = now_ms.saturating_sub(watched.advanced_ms) >= ADVANCE_EVERY_MS;
        let advanced = written && (due || told.last) && watched.record.is_some();
        if let (true, Some(listed)) = (advanced && !told.last, &listed) {
            let (records, id, newest) = (Arc::clone(&self.records), record.clone(), newest(listed));
            let _ = tokio::task::spawn_blocking(move || records.advance(&id, newest)).await;
        }
        if told.last {
            if watched.record.is_some() {
                let records = Arc::clone(&self.records);
                let profile = watched.profile.clone();
                let ending = tokio::task::spawn_blocking(move || {
                    records.ended(&record, pane.0, profile, now_ms, written);
                });
                let _ = ending.await;
            }
            self.gone(pane);
            return;
        }
        let advanced_ms = if advanced { now_ms } else { watched.advanced_ms };
        // A listing that could not be had leaves the one before in place.
        if let Some(listed) = listed {
            self.listed(pane, watched.record, Some(Arc::new(listed)), told.scope, advanced_ms);
        }
    }

    /// Resolves the open entries of earlier isolations on the machines
    /// that can be listed now. One call at a time; another one that comes
    /// meanwhile does nothing.
    pub(super) async fn resolve_open(&self, hosts: Vec<(Option<String>, Arc<dyn Host>)>) {
        let Some(_only) = self.resolving() else {
            return;
        };
        let records = Arc::clone(&self.records);
        let reading = tokio::task::spawn_blocking(move || records.open_entries());
        let open = reading.await.unwrap_or_default();
        for entry in open {
            let host = hosts.iter().find(|(profile, _)| *profile == entry.profile);
            let Some((profile, host)) = host else {
                continue;
            };
            let Some(listed) = listing(host.as_ref()).await else {
                continue;
            };
            let Some(sessions) = since(&listed, entry.baseline_ms) else {
                continue;
            };
            let sessions = refs(profile.as_deref(), sessions, &entry.id)
                .into_iter()
                .map(|(session, _)| session)
                .collect();
            let records = Arc::clone(&self.records);
            let _ = tokio::task::spawn_blocking(move || records.resolve(&entry.id, sessions)).await;
        }
    }
}

#[cfg(test)]
#[path = "isolated_steps_tests.rs"]
mod tests;
