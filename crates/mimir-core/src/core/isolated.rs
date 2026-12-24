//! What the core knows of the panes that are isolated, and what follows
//! from it for the earlier sessions of an agent (`docs/SPEC.md`, "Vermerk:
//! lief isoliert").
//!
//! - Which panes are isolated right now ([`IsolatedPanes`]): the window
//!   tells the core every isolation and every end of one
//!   (`Request::SealRecord`; `Request::KeepIsolation` follows it and says
//!   nothing new here), and a pane that begins isolated because its
//!   session was is known to the core itself.
//! - For each of them the entry that says so, and the listing of the
//!   sessions of its machine as it was last seen: what changed against it
//!   is marked, at every round over the agents, when the isolation ends
//!   and when the pane goes ([`steps`]).
//! - Which sessions of a machine a client is told nothing of while a pane
//!   there is isolated ([`Hidden`]).
//! - The user's look at the entries, and the user's word that lifts the
//!   mark of a session ([`State::isolation_request`]).
//!
//! Who reaches a pane stays the gate's to decide. This is the core's own
//! look for what it tells and types itself for a client.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mimir_agents::{project_directory_name, session_file_name, session_id};
use mimir_proto::{is_agent_session_id, ErrorCode, PaneId, PastSession, Request, Response};
use tokio::sync::oneshot;

use self::steps::{Snapshot, Told};
use super::{error, State};
use crate::host::{plain_name, Host};
use crate::input_latch::Stamp;
use crate::isolated_panes::{IsolatedRecords, RecordsVault, SessionRef};
use crate::past_sessions::Shown;
use crate::secrets::Vault;
use crate::store::Store;

#[path = "isolated_steps.rs"]
mod steps;

/// The word of the entry the core writes before it lifts the mark of a
/// session on the user's word; one of `crate::audit::ISOLATION_ACTIONS`.
const MARK_LIFTED: &str = "isolated_mark_lifted";
/// The word of the entry that follows where the mark could not be lifted
/// after all (finding R3-L4): the log never leaves "lifted" standing alone
/// for what was not.
const MARK_NOT_LIFTED: &str = "isolated_mark_not_lifted";

/// How often at most the open entries of earlier isolations are tried.
const RESOLVE_EVERY_MS: u64 = 5_000;

/// An isolated pane as the core watches it.
#[derive(Clone)]
pub(super) struct Watched {
    /// Since when it is isolated, by the clock of this machine.
    pub(super) since_ms: u64,
    /// The work for it has begun: its entry is written or being written.
    begun: bool,
    /// The isolation ended or the pane went; its last step is under way.
    ending: bool,
    /// The id of its entry, once written.
    pub(super) record: Option<String>,
    /// The id of the profile of its host; `None` on this machine.
    pub(super) profile: Option<String>,
    /// Its host, as it was when the work for the pane began.
    pub(super) host: Option<Arc<dyn Host>>,
    /// The sessions of its machine as they were listed last. `None`: not
    /// listed yet, or the machine could not be listed.
    pub(super) snapshot: Option<Arc<Snapshot>>,
    /// The project directory of the agent the last step was told of.
    scope: Option<String>,
    /// When its entry was last told up to when everything is in the marks.
    pub(super) advanced_ms: u64,
    /// One step at a time.
    pub(super) turn: Arc<tokio::sync::Mutex<()>>,
    /// The session file a hook named for it last, already handed on to be
    /// marked: a hook speaks many times a second.
    hooked: Option<String>,
}

/// The panes the core knows as isolated. Shared with the work that left
/// the core to ask a host, so that it can look once more right before it
/// types (finding RS-3 of the review of the earlier sessions): the user
/// may isolate a pane while a host is asked.
#[derive(Clone)]
pub(super) struct IsolatedPanes {
    panes: Arc<Mutex<HashMap<PaneId, Watched>>>,
    /// The entries of the panes and the marks of their sessions.
    pub(super) records: Arc<IsolatedRecords>,
    /// The open entries of earlier isolations are being resolved.
    resolving: Arc<AtomicBool>,
    /// When that was last begun, by the clock of this machine; 0: never.
    resolved_ms: Arc<AtomicU64>,
}

/// Holds [`IsolatedPanes::resolving`] until it is dropped.
pub(super) struct Resolving(Arc<AtomicBool>);

impl Drop for Resolving {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl IsolatedPanes {
    /// `vault` is the vault of the run, `store` the store of its entries.
    pub(super) fn new(vault: Option<Arc<Vault>>, store: Option<Arc<Store>>) -> Self {
        let vault = vault.map(|vault| vault as Arc<dyn RecordsVault>);
        Self {
            panes: Arc::default(),
            records: Arc::new(IsolatedRecords::new(vault, store)),
            resolving: Arc::default(),
            resolved_ms: Arc::default(),
        }
    }

    fn panes(&self) -> MutexGuard<'_, HashMap<PaneId, Watched>> {
        self.panes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that a pane is isolated. The work for it begins with
    /// [`IsolatedPanes::start`], once the core knows where the pane is.
    /// Saying that a pane is not isolated is no end of an isolation here:
    /// that is [`IsolatedPanes::end`], which the last step follows.
    pub(super) fn note(&self, pane: PaneId, isolated: bool) {
        if !isolated {
            return;
        }
        self.panes().entry(pane).or_insert_with(|| Watched {
            since_ms: crate::hook_server::now_ms(),
            begun: false,
            ending: false,
            record: None,
            profile: None,
            host: None,
            snapshot: None,
            scope: None,
            advanced_ms: 0,
            turn: Arc::default(),
            hooked: None,
        });
    }

    /// Whether the pane is isolated right now.
    pub(super) fn holds(&self, pane: PaneId) -> bool {
        self.panes().get(&pane).is_some_and(|watched| !watched.ending)
    }

    /// Says where a pane that is isolated is, so that the work for it can
    /// begin. `false` if it has begun already, or the pane is not noted.
    fn start(&self, pane: PaneId, profile: Option<String>, host: Option<Arc<dyn Host>>) -> bool {
        let mut panes = self.panes();
        match panes.get_mut(&pane) {
            Some(watched) if !watched.begun => {
                watched.begun = true;
                watched.profile = profile;
                watched.host = host;
                true
            }
            _ => false,
        }
    }

    /// Says that the isolation of a pane ended or the pane went. `true` if
    /// its last step is to follow; `false` if it was not isolated, or its
    /// last step is under way already. A pane the work never began for is
    /// forgotten at once: nothing was written for it.
    fn end(&self, pane: PaneId) -> bool {
        let mut panes = self.panes();
        let state = panes.get(&pane).map(|watched| (watched.begun, watched.ending));
        match state {
            Some((true, false)) => {
                if let Some(watched) = panes.get_mut(&pane) {
                    watched.ending = true;
                }
                true
            }
            Some((false, _)) => {
                panes.remove(&pane);
                false
            }
            _ => false,
        }
    }

    /// What a pane that began is to be begun with.
    #[allow(clippy::type_complexity)]
    pub(super) fn begun(
        &self,
        pane: PaneId,
    ) -> Option<(u64, Option<String>, Option<Arc<dyn Host>>, Arc<tokio::sync::Mutex<()>>)> {
        let panes = self.panes();
        let watched = panes.get(&pane)?;
        Some((
            watched.since_ms,
            watched.profile.clone(),
            watched.host.clone(),
            Arc::clone(&watched.turn),
        ))
    }

    pub(super) fn watched(&self, pane: PaneId) -> Option<Watched> {
        self.panes().get(&pane).cloned()
    }

    /// Takes in what a step found for a pane that is still watched.
    pub(super) fn listed(
        &self,
        pane: PaneId,
        record: Option<String>,
        snapshot: Option<Arc<Snapshot>>,
        scope: Option<String>,
        advanced_ms: u64,
    ) {
        if let Some(watched) = self.panes().get_mut(&pane) {
            watched.record = record;
            watched.snapshot = snapshot;
            watched.scope = scope;
            watched.advanced_ms = advanced_ms;
        }
    }

    /// Whether a hook names this file for the pane for the first time
    /// since the last other one; `false` for a pane that is not watched.
    fn hook_names_anew(&self, pane: PaneId, file: &str) -> bool {
        match self.panes().get_mut(&pane) {
            Some(watched) if watched.hooked.as_deref() != Some(file) => {
                watched.hooked = Some(file.to_owned());
                true
            }
            _ => false,
        }
    }

    /// Forgets a pane after its last step.
    pub(super) fn gone(&self, pane: PaneId) {
        self.panes().remove(&pane);
    }

    /// The one who may resolve open entries now; `None` while another
    /// does, while the vault takes no mark, and for [`RESOLVE_EVERY_MS`]
    /// after the last try: resolving lists a machine, and a round comes
    /// every two seconds.
    pub(super) fn resolving(&self) -> Option<Resolving> {
        if !self.records.can_mark() {
            return None;
        }
        let now_ms = crate::hook_server::now_ms();
        let last_ms = self.resolved_ms.load(Ordering::SeqCst);
        if last_ms != 0 && now_ms.saturating_sub(last_ms) < RESOLVE_EVERY_MS {
            return None;
        }
        if self.resolving.swap(true, Ordering::SeqCst) {
            return None;
        }
        self.resolved_ms.store(now_ms.max(1), Ordering::SeqCst);
        Some(Resolving(Arc::clone(&self.resolving)))
    }

    /// The panes that are watched, in the order of their numbers, the ones
    /// in their last step included.
    fn all(&self) -> Vec<(PaneId, Watched)> {
        let panes = self.panes();
        let mut all: Vec<(PaneId, Watched)> =
            panes.iter().map(|(pane, watched)| (*pane, watched.clone())).collect();
        all.sort_by_key(|(pane, _)| *pane);
        all
    }
}

/// The sessions of one machine that a client is told nothing of because a
/// pane there is isolated right now: whatever changed against the listing
/// that pane's last step took, by the rule the next step will mark by.
pub(super) struct Hidden {
    /// For each isolated pane of the machine its last listing and scope.
    panes: Vec<(Option<Arc<Snapshot>>, Option<String>)>,
    exempt: BTreeSet<(String, String)>,
}

impl Hidden {
    /// Whether a session is kept from a client.
    pub(super) fn holds(&self, session: &PastSession) -> bool {
        let named = (session.project.clone(), session.session.clone());
        if self.exempt.contains(&named) {
            return false;
        }
        let state = (session.modified_ms, session.size);
        self.panes.iter().any(|(snapshot, scope)| match snapshot {
            // Not listed yet, or not to be listed: nothing is known.
            None => true,
            Some(snapshot) => {
                scope.as_ref().is_none_or(|project| *project == session.project)
                    && snapshot.get(&named) != Some(&state)
            }
        })
    }
}

impl State {
    /// The session a pane shows right now: the file its agent writes into,
    /// as the core knows it for the agent panel. A hook of the agent names
    /// the file itself; without one it is the file the last round over the
    /// agents read, the newest of the directory the agent works in.
    pub(super) fn shown_in(&self, pane: PaneId) -> Option<Shown> {
        let (project, file) = self.hooked_in(pane).or_else(|| {
            let read = self.agent_states.get(&pane)?;
            let project = self
                .last_agents
                .get(&pane)
                .and_then(|agent| agent.directory.as_deref())
                .map(project_directory_name);
            Some((project, read.stamp.file.clone()))
        })?;
        Some(Shown {
            pane,
            project,
            file,
        })
    }

    /// The session file a hook of the agent in a pane named, with its
    /// project directory: `~/.claude/projects/<project>/<file>`.
    fn hooked_in(&self, pane: PaneId) -> Option<(Option<String>, String)> {
        let file = self.hook_states.get(&pane)?.transcript.as_ref()?;
        match file.names() {
            [_, _, project, file] => Some((Some(project.clone()), file.clone())),
            _ => None,
        }
    }

    /// The id of the profile of the host of a pane; `None` on this machine.
    fn profile_of(&self, pane: PaneId) -> Option<&str> {
        self.pane_hosts.get(&pane).map(|host| host.profile_id())
    }

    /// The host of a machine, where the core has one: this machine, or the
    /// host of a profile a pane of this run has reached.
    fn host_of_machine(&self, profile: Option<&str>) -> Option<Arc<dyn Host>> {
        match profile {
            None => Some(Arc::clone(&self.host)),
            Some(profile) => {
                let (_, host) = self.ssh_hosts.get(profile)?;
                Some(Arc::clone(host) as Arc<dyn Host>)
            }
        }
    }

    /// The sessions a hook attributes exactly to a pane on this machine
    /// that is not isolated: they are no session of an isolated pane,
    /// whatever changed in them.
    fn exempt_on(&self, profile: Option<&str>) -> BTreeSet<(String, String)> {
        self.hook_states
            .keys()
            .filter(|pane| !self.isolated_panes.holds(**pane) && self.profile_of(**pane) == profile)
            .filter_map(|pane| {
                let (project, file) = self.hooked_in(*pane)?;
                Some((project?, session_id(&file)?.to_owned()))
            })
            .collect()
    }

    /// Begins the work for an isolated pane that is there and for which it
    /// has not begun: its entry, and the first listing of its machine.
    fn watch(&self, pane: PaneId) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        let profile = self.profile_of(pane).map(str::to_owned);
        let host = self.host_of_machine(profile.as_deref());
        if !self.isolated_panes.start(pane, profile, host) {
            return;
        }
        let held_in = self
            .sessions
            .get(&pane)
            .or_else(|| self.remote_sessions.get(&pane))
            .cloned();
        let panes = self.isolated_panes.clone();
        tokio::spawn(async move { panes.begin(pane, held_in).await });
    }

    /// What a step for a pane is told: where the agent the last round
    /// found in it works, and what is another pane's for certain.
    fn told(&self, pane: PaneId, profile: Option<&str>, last: bool) -> Told {
        let scope = self
            .last_agents
            .get(&pane)
            .and_then(|agent| agent.directory.as_deref())
            .map(project_directory_name);
        Told {
            scope,
            exempt: self.exempt_on(profile),
            last,
        }
    }

    /// A round over the agents of all panes came to its end: every pane
    /// that is isolated gets its step, and the open entries of earlier
    /// isolations are resolved where they can be.
    pub(super) fn agents_looked_at(&self) {
        for (pane, watched) in self.isolated_panes.all() {
            if watched.ending || !self.panes.contains_key(&pane) {
                continue;
            }
            if !watched.begun {
                self.watch(pane);
                continue;
            }
            let told = self.told(pane, watched.profile.as_deref(), false);
            let panes = self.isolated_panes.clone();
            tokio::spawn(async move { panes.step(pane, told).await });
        }
        self.resolve_open_entries();
    }

    /// Resolves the open entries of earlier isolations, away from the
    /// core, on every machine the core has a host for.
    pub(super) fn resolve_open_entries(&self) {
        let mut hosts: Vec<(Option<String>, Arc<dyn Host>)> = vec![(None, Arc::clone(&self.host))];
        for (profile, (_, host)) in &self.ssh_hosts {
            hosts.push((Some(profile.clone()), Arc::clone(host) as Arc<dyn Host>));
        }
        let panes = self.isolated_panes.clone();
        tokio::spawn(async move { panes.resolve_open(hosts).await });
    }

    /// The window said that a pane is isolated, or that it is not any
    /// more; or the pane goes. The end of an isolation gets its last step
    /// before the pane leaves the set: what changed up to now is marked.
    pub(super) fn isolation_changed(&self, pane: PaneId, isolated: bool) {
        if isolated {
            self.isolated_panes.note(pane, true);
            self.watch(pane);
        } else if self.isolated_panes.end(pane) {
            let profile = self.isolated_panes.watched(pane).and_then(|watched| watched.profile);
            let told = self.told(pane, profile.as_deref(), true);
            let panes = self.isolated_panes.clone();
            tokio::spawn(async move { panes.step(pane, told).await });
        }
    }

    /// A hook named the session of the agent in a pane. If the pane is
    /// isolated, that session is marked now, not at the next round.
    pub(super) fn hook_named_session(&self, pane: PaneId) {
        let Some(watched) = self.isolated_panes.watched(pane) else {
            return;
        };
        let Some((Some(project), file)) = self.hooked_in(pane) else {
            return;
        };
        if !self.isolated_panes.hook_names_anew(pane, &file) {
            return;
        }
        let Some(session) = session_id(&file).map(str::to_owned) else {
            return;
        };
        let session = SessionRef {
            profile: self.profile_of(pane).map(str::to_owned),
            project,
            session,
        };
        let owed = vec![(session, watched.record.unwrap_or_default())];
        let records = Arc::clone(&self.isolated_panes.records);
        tokio::task::spawn_blocking(move || records.owe(owed));
    }

    /// What is kept from a client of the sessions of one machine because
    /// a pane there is isolated right now. `profile` is the id of the
    /// profile of the machine, `None` for this one.
    pub(super) fn hidden_on(&self, profile: Option<&str>) -> Hidden {
        let panes = self
            .isolated_panes
            .all()
            .into_iter()
            .filter(|(pane, watched)| {
                // A pane the work has not begun for is where the core
                // says it is; one in its last step where it was.
                let of = if watched.begun { watched.profile.as_deref() } else { self.profile_of(*pane) };
                of == profile
            })
            .map(|(_, watched)| (watched.snapshot, watched.scope))
            .collect();
        Hidden {
            panes,
            exempt: self.exempt_on(profile),
        }
    }

    /// Answers `Request::LiftIsolatedMark` and
    /// `Request::IsolatedPaneRecords`: the user's word and the user's look.
    /// Neither is a client's.
    pub(super) fn isolation_request(
        &self,
        request: Request,
        stamp: Stamp,
        reply: oneshot::Sender<Response>,
    ) {
        if stamp.is_client() {
            let _ = reply.send(error(
                ErrorCode::Invalid,
                "only the user reads the record of the isolated panes and lifts a mark, in Mimir's window",
            ));
            return;
        }
        match request {
            Request::LiftIsolatedMark {
                profile,
                project,
                session,
            } => self.lift_isolated_mark(profile, project, session, reply),
            _ => {
                let records = Arc::clone(&self.isolated_panes.records);
                tokio::spawn(async move {
                    let shown = tokio::task::spawn_blocking(move || records.shown()).await;
                    let (records, more) = shown.unwrap_or_default();
                    let _ = reply.send(Response::IsolatedPaneRecords { records, more });
                });
            }
        }
    }

    /// The user's word that a session which ran in an isolated pane may be
    /// told to clients again. The core looks first whether it carries a
    /// mark at all; then the entry of the log comes, and without it
    /// nothing is lifted.
    fn lift_isolated_mark(
        &self,
        profile: Option<String>,
        project: String,
        session: String,
        reply: oneshot::Sender<Response>,
    ) {
        let named = plain_name(&project) && is_agent_session_id(&session);
        let Some(file) = session_file_name(&session).filter(|_| named) else {
            let _ = reply.send(error(ErrorCode::Invalid, "this names no session of an agent"));
            return;
        };
        // It would be marked again with the next look at the agents.
        let shown_isolated = self
            .isolated_panes
            .all()
            .into_iter()
            .filter(|(pane, _)| self.profile_of(*pane) == profile.as_deref())
            .filter_map(|(pane, _)| self.shown_in(pane))
            .any(|shown| {
                shown.file == file && shown.project.as_ref().is_none_or(|of| *of == project)
            });
        if shown_isolated {
            let _ = reply.send(error(
                ErrorCode::Invalid,
                "a pane that is isolated right now shows this session: its mark stays",
            ));
            return;
        }
        let log = self.way_log();
        let records = Arc::clone(&self.isolated_panes.records);
        tokio::spawn(async move {
            let lifting = tokio::task::spawn_blocking(move || {
                use crate::audit::AuditSink;
                let unknown = || {
                    error(
                        ErrorCode::Locked,
                        "which sessions ran isolated cannot be told right now: nothing was lifted",
                    )
                };
                match records.has_mark(profile.as_deref(), &project, &session) {
                    // Nothing to lift, and nothing for the log to say.
                    Ok(false) => return Response::Done,
                    Ok(true) => {}
                    Err(_) => return unknown(),
                }
                let Some(log) = log else {
                    return not_logged();
                };
                if log.record(&crate::vault_lock::vault_entry(MARK_LIFTED)).is_err() {
                    return not_logged();
                }
                let now_ms = crate::hook_server::now_ms();
                match records.lift(profile.as_deref(), &project, &session, now_ms) {
                    Ok(true) => Response::Done,
                    _ => {
                        // The log said "lifted": it says that it was not.
                        let _ = log.record(&crate::vault_lock::vault_entry(MARK_NOT_LIFTED));
                        unknown()
                    }
                }
            });
            let answer = lifting.await.unwrap_or_else(|_| super::stopped());
            let _ = reply.send(answer);
        });
    }
}

fn not_logged() -> Response {
    error(
        ErrorCode::LogNotWritten,
        "the log cannot be written, so the mark of the session was not lifted",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(project: &str, id: &str, modified_ms: u64, size: u64) -> PastSession {
        PastSession {
            project: project.to_owned(),
            session: id.to_owned(),
            modified_ms,
            size,
            directory: None,
            last_prompt: None,
            pane: None,
            resume_line: None,
            ran_isolated: false,
        }
    }

    const ID: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
    const OTHER: &str = "11111111-2222-4333-8444-555555555555";

    fn listed(sessions: &[(&str, &str, u64, u64)]) -> Option<Arc<Snapshot>> {
        let listed = sessions
            .iter()
            .map(|(project, id, time, size)| (((*project).to_owned(), (*id).to_owned()), (*time, *size)))
            .collect();
        Some(Arc::new(listed))
    }

    // Fails if `Hidden::holds` tells a client a session that is new or has
    // another time or size than in the last listing of an isolated pane
    // (compare by the name alone), keeps one that did not change, or takes
    // "not listed" for "nothing changed" (answer `false` for `None`).
    #[test]
    fn what_changed_against_the_last_listing_of_an_isolated_pane_is_kept() {
        let exempt = BTreeSet::new();
        let whole = Hidden {
            panes: vec![(listed(&[("-a", ID, 10, 5)]), None)],
            exempt: exempt.clone(),
        };
        assert!(!whole.holds(&session("-a", ID, 10, 5)));
        assert!(whole.holds(&session("-a", ID, 11, 5)));
        assert!(whole.holds(&session("-a", ID, 10, 6)));
        // New, in whichever project: nobody found where the agent works.
        assert!(whole.holds(&session("-b", OTHER, 1, 1)));

        // The agent was found in `-a`: only that project is its own.
        let scoped = Hidden {
            panes: vec![(listed(&[("-a", ID, 10, 5)]), Some("-a".to_owned()))],
            exempt: exempt.clone(),
        };
        assert!(scoped.holds(&session("-a", OTHER, 1, 1)));
        assert!(!scoped.holds(&session("-b", OTHER, 1, 1)));

        // Not listed yet: nothing of the machine is told.
        let unknown = Hidden {
            panes: vec![(None, Some("-a".to_owned()))],
            exempt,
        };
        assert!(unknown.holds(&session("-b", OTHER, 1, 1)));

        // What a hook gave to another pane that is not isolated is told.
        let others = Hidden {
            panes: vec![(listed(&[]), None)],
            exempt: [("-b".to_owned(), OTHER.to_owned())].into_iter().collect(),
        };
        assert!(!others.holds(&session("-b", OTHER, 1, 1)));
        assert!(others.holds(&session("-a", ID, 1, 1)));
        // No pane is isolated: nothing is kept.
        let none = Hidden {
            panes: Vec::new(),
            exempt: BTreeSet::new(),
        };
        assert!(!none.holds(&session("-a", ID, 1, 1)));
    }

    // Fails if `IsolatedPanes::end` forgets a pane before its last step
    // (remove it where `ending` is set), so that what changed up to the
    // end of the isolation is never marked (finding R3-H3); or if `holds`
    // still calls a pane isolated whose isolation ended.
    #[test]
    fn a_pane_stays_watched_until_its_last_step_and_is_not_isolated_any_more() {
        let panes = IsolatedPanes::new(None, None);
        let pane = PaneId(7);
        assert!(!panes.holds(pane));
        panes.note(pane, true);
        assert!(panes.holds(pane));
        // Saying "not isolated" is no end by itself.
        panes.note(pane, false);
        assert!(panes.holds(pane));
        assert!(panes.start(pane, None, None));
        assert!(!panes.start(pane, None, None));

        assert!(panes.end(pane));
        assert!(!panes.holds(pane));
        assert!(panes.watched(pane).is_some());
        // The last step is under way: no second one.
        assert!(!panes.end(pane));
        panes.gone(pane);
        assert!(panes.watched(pane).is_none());

        // A pane the work never began for leaves nothing behind.
        panes.note(PaneId(8), true);
        assert!(!panes.end(PaneId(8)));
        assert!(panes.watched(PaneId(8)).is_none());
    }
}
