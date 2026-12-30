//! What stands on this host of Mimir's hooks, as the core last read it, and
//! when it reads again (finding H1 of the audit of the hooks on hosts,
//! 25 December 2026; [`crate::remote_hooks::OnHost`]).
//!
//! The settings file of a host is read over the side channel of the
//! connection that stands and nowhere else. It is read when the hooks are
//! forwarded after a connect, whenever a page or a plan asks for it, after
//! every write of Mimir's, and again at most once every
//! [`SOCKET_CHECK_INTERVAL`] while the window asks how the hosts stand
//! ([`SshHost::look_again`]): an agent that takes Mimir's entry out of the
//! file, or a second device that sets the host up another way, shows within
//! half a minute and gets an entry in the log (`hooks_host_changed`, with
//! the id of the profile and nothing of the file). What a reading is held
//! against is the digest of Mimir's part as Mimir last wrote or read it,
//! kept through a reading that failed and, in the store, through a restart
//! ([`SEEN_KIND`]; finding HT-M2 of the review of 25 December 2026).
//!
//! The answer for the pages is made when they ask, from what was read and
//! the profile as it is at that moment ([`SshHost::standing`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use mimir_proto::HostStanding;

use super::{socket_check_due, SshHost, SSH_FAILED};
use serde::{Deserialize, Serialize};

use crate::audit::{AuditEntry, AuditOutcome, AuditSink, CORE, CORE_CLIENT, HOST_SEEN_EVENTS};
use crate::hooks_left::KnownThere;
use crate::host::{Host, HostError};
use crate::remote_hooks::{
    holds_something, HostRead, HostSettings, LastSeen, Noticed, Wanted, WantedCheck, AGENT,
};
use crate::store::Store;

/// The kind of the entry that keeps, per profile, the digest of Mimir's
/// part of the settings file of its host as Mimir last wrote or read it
/// (`docs/SPEC.md`, "Was auf einem Host steht"). Its id is the id of the
/// profile. It gives no right and holds nothing of the file: by it a change
/// made while Mimir did not run is seen at the next reading.
pub const SEEN_KIND: &str = "host_hooks_seen";

/// What that entry holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SeenOnHost {
    /// For each agent, by its id, the SHA-256 of Mimir's part of its file,
    /// 64 lowercase hex digits: a host can have the hooks of more than one,
    /// and what stands for one says nothing of another (`docs/SPEC.md`,
    /// "Agenten über Adapter").
    digests: BTreeMap<String, String>,
}

/// What is kept for the agents of this profile; nothing where the entry is
/// not there or does not read.
fn digests_in(store: &Store, profile: &str) -> BTreeMap<String, String> {
    store
        .get::<SeenOnHost>(SEEN_KIND, profile)
        .ok()
        .flatten()
        .and_then(|entry| entry.value)
        .map(|seen| seen.digests)
        .unwrap_or_default()
}

/// Whether what is kept for this profile says that something of Mimir's stood
/// on its host at the last reading of any run.
pub(crate) fn noted_on_host(store: &Store, profile: &str) -> bool {
    digests_in(store, profile)
        .values()
        .any(|digest| holds_something(digest))
}

/// Keeps the digest of one agent, and what is kept for the others with it.
fn keep_digest_of(store: &Store, profile: &str, agent: &str, digest: String) {
    let mut digests = digests_in(store, profile);
    digests.insert(agent.to_owned(), digest);
    let _ = store.put(SEEN_KIND, profile, &SeenOnHost { digests });
}

/// What a host keeps of its settings file between two readings.
#[derive(Debug, Default)]
pub(super) struct Kept {
    /// What the last reading came to.
    read: HostRead,
    /// When that was, in milliseconds since the Unix epoch.
    read_at: Option<u64>,
    /// What Mimir last wrote or read there, to hold the next reading
    /// against; `None` until the first reading of this run has looked up
    /// what the run before kept.
    seen: Option<LastSeen>,
    /// When the window's question last had the file read again.
    looked: Option<Instant>,
    /// A write of Mimir's may still be under way there.
    writing: bool,
    /// The connection ended in a write of Mimir's, and the file was not read
    /// since: nobody knows what stands there.
    cut_off: bool,
}

/// The digest on its way into the store. Two readings close to each other
/// start two jobs, and nothing says which runs first: each writes what is the
/// latest by then, one at a time, so an older digest never ends up over a
/// newer one (the next run would call that a change nobody made).
#[derive(Debug, Default)]
pub(super) struct Keeping {
    turn: Mutex<()>,
    latest: Mutex<Option<String>>,
}

impl Keeping {
    fn hand_over(&self, digest: String) {
        *lock(&self.latest) = Some(digest);
    }

    /// Writes the latest digest, if no other job has written it.
    fn write(&self, put: impl FnOnce(String)) {
        let _turn = lock(&self.turn);
        let latest = lock(&self.latest).take();
        if let Some(digest) = latest {
            put(digest);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SshHost {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.on_host.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes what a reading of the settings file came to: the settings, or
    /// `None` where the host answered and what it said is no settings file.
    /// A part of Mimir's that is another one than at the reading before
    /// gets an entry in the log, unless Mimir wrote it itself (`own`).
    pub(crate) fn note_standing(&self, read: Option<&HostSettings>, own: bool) {
        let now = HostRead::of(read);
        // What the run before kept, looked up once and outside the lock.
        let stored = if self.kept().seen.is_none() {
            Some(self.stored_digest())
        } else {
            None
        };
        let (noticed, keep) = {
            let mut kept = self.kept();
            let seen = kept
                .seen
                .get_or_insert_with(|| LastSeen::of(stored.flatten()));
            let before = seen.digest.clone();
            let noticed = seen.note(&now, own);
            let after = seen.digest.clone();
            if matches!(now, HostRead::Read(_)) {
                kept.cut_off = false;
            }
            kept.read = now;
            kept.read_at = Some(crate::hook_server::now_ms());
            (
                noticed,
                after.filter(|after| Some(after) != before.as_ref()),
            )
        };
        if let Some(digest) = keep {
            self.keep_digest(digest);
        }
        match noticed {
            Noticed::Nothing => {}
            Noticed::Changed => self.log_host_seen(HOST_SEEN_EVENTS[0]),
            Noticed::Unreadable => self.log_host_seen(HOST_SEEN_EVENTS[1]),
        }
    }

    /// The digest the run before kept for this profile, if it kept one that
    /// has the form of one.
    fn stored_digest(&self) -> Option<String> {
        let store = self.serving.as_ref()?.store()?;
        let mut digests = digests_in(&store, &self.profile.id);
        let digest = digests.remove(AGENT.id())?;
        (digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
        .then_some(digest)
    }

    /// Keeps the digest of Mimir's part as last written or read, away from
    /// the runtime. Where it cannot be kept, a change between two runs goes
    /// unseen, as before; within a run nothing depends on it.
    fn keep_digest(&self, digest: String) {
        let Some(store) = self.serving.as_ref().and_then(|serving| serving.store()) else {
            return;
        };
        let id = self.profile.id.clone();
        self.keeping.hand_over(digest);
        let keeping = Arc::clone(&self.keeping);
        let keep = move || {
            keeping.write(|digest| keep_digest_of(&store, &id, AGENT.id(), digest));
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(keep)),
            Err(_) => keep(),
        }
    }

    /// Notes that a reading failed while the connection stood: nothing is
    /// said of the file until it is read again. A host that cannot be
    /// reached leaves what was known, and the page says that it is not
    /// connected.
    pub(crate) fn note_unread(&self, failure: &HostError) {
        if matches!(
            failure,
            HostError::NotConnected | HostError::Failed(SSH_FAILED)
        ) {
            return;
        }
        self.note_standing(None, false);
    }

    /// Notes that a write of Mimir's was cut off by the end of the
    /// connection: until the file is read again its entries may stand there.
    pub(crate) fn note_cut_off(&self) {
        self.kept().cut_off = true;
    }

    /// What this run knows of Mimir's entries on the host, for whoever has
    /// to say that they stay there ([`crate::hooks_left`]).
    pub(crate) fn known_there(&self) -> KnownThere {
        let kept = self.kept();
        match &kept.read {
            _ if kept.cut_off => KnownThere::MayStand,
            HostRead::Read(found) if found.has_mimirs() => KnownThere::MayStand,
            HostRead::Read(_) => KnownThere::Nothing,
            HostRead::Never | HostRead::CannotBeRead => KnownThere::NotKnown,
        }
    }

    /// Reads the settings file again if the last look of this kind is
    /// [`super::SOCKET_CHECK_INTERVAL`] ago or more, and whether a write of
    /// Mimir's is still under way beside it. Asked for by the window's
    /// question how the hosts stand; it never makes a connection.
    pub(crate) async fn look_again(&self) {
        {
            let mut kept = self.kept();
            let now = Instant::now();
            if !socket_check_due(kept.looked, now) {
                return;
            }
            kept.looked = Some(now);
        }
        self.look_at_checks().await;
        let writing = self
            .write_pending()
            .await
            .is_some_and(|pending| pending.committing > 0);
        self.kept().writing = writing;
    }

    /// What stands on the host against what its profile says at this
    /// moment: the switches, the kind of agents, the level of the record,
    /// and the bar list under the seal of the profile (the reading the plan
    /// uses).
    pub(crate) async fn standing(&self) -> HostStanding {
        let (read, read_at, writing) = {
            let kept = self.kept();
            (kept.read.clone(), kept.read_at, kept.writing)
        };
        let reports = self.hooks_wanted();
        let checks = reports && self.check_wanted();
        let bar = if checks { self.bar_list().await } else { None };
        let state = self.hooks_state();
        let checker = state.checker;
        let check = checks.then(|| WantedCheck {
            checker: checker.as_ref(),
            agents: self.agents(),
            bar: bar.as_deref(),
        });
        let mut standing = read.against(Wanted {
            reports,
            sender: state.sender.as_ref(),
            reader: checker.as_ref(),
            check,
            record: self.record_wanted(),
        });
        standing.writing = writing;
        standing.read_at = read_at;
        standing
    }

    /// Writes into the log, away from the runtime, that Mimir's hooks were
    /// switched off and stay on this host ([`crate::hooks_left::say_left`]).
    /// Without a log (a host without the serving of hooks) nothing is
    /// written.
    pub(crate) fn log_left(&self) {
        let Some(serving) = &self.serving else {
            return;
        };
        let (log, profile) = (Arc::clone(&serving.log), self.profile.id.clone());
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            drop(runtime.spawn_blocking(move || crate::hooks_left::say_left(&log, &profile)));
        }
    }

    /// Writes an entry about what the core saw by itself on the host, which
    /// nobody did through Mimir: the role of the core, one of the fixed words
    /// of `audit::HOST_SEEN_EVENTS` and the id of the profile (finding HT-M2 of
    /// the review of 25 December 2026).
    fn log_host_seen(&self, word: &'static str) {
        let Some(serving) = &self.serving else {
            return;
        };
        let entry = AuditEntry {
            time: crate::hook_server::now_ms(),
            role: CORE,
            client: CORE_CLIENT.to_owned(),
            tool: word,
            level: None,
            pane: None,
            profile: Some(self.profile.id.clone()),
            key: None,
            size: None,
            address: None,
            allowed_by: None,
            named: false,
            outcome: AuditOutcome::Done,
            local_port: None,
            remote_port: None,
            ssh_key: None,
        };
        let log = Arc::clone(&serving.log);
        // Outside a runtime (a test that builds a host by hand) nothing is
        // logged; the state is kept all the same.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            drop(runtime.spawn_blocking(move || log.record_or_count(&entry)));
        }
    }
}

#[cfg(test)]
mod tests {
    use mimir_proto::ssh::{HostAgents, SshProfile};
    use mimir_proto::{HookSenderKind, HostFileRead, HostHooksChange, PartStanding, RecordLevel};

    use super::super::{SshClient, SshHost};
    use crate::hooks_left::KnownThere;
    use crate::host::HostError;
    use crate::remote_hooks::{plan_checked, Checking, HookSender, HostFile, HostSettings};

    const HOME: &str = "/home/agent";

    fn host(check: bool) -> SshHost {
        let profile = SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "runner.invalid".to_owned(),
            user: "agent".to_owned(),
            agents: HostAgents::Personal,
            hooks: true,
            hooks_check: check,
            ..SshProfile::default()
        };
        SshHost::new(profile, SshClient::for_user("/nonexistent/control".into()))
            .expect("a good profile")
    }

    fn nothing() -> HostSettings {
        HostSettings {
            home: HOME.to_owned(),
            claude_found: true,
            file: HostFile::Missing,
            backup: HostFile::Missing,
        }
    }

    fn set_up(checking: Checking<'_>) -> HostSettings {
        let sender = HookSender {
            kind: HookSenderKind::Perl,
            path: "/usr/bin/perl".to_owned(),
        };
        let planned = plan_checked(
            "p",
            "t",
            HostHooksChange::SetUp,
            &nothing(),
            Some(&sender),
            checking,
        )
        .expect("a plan");
        HostSettings {
            file: HostFile::Regular(planned.after.expect("a file")),
            ..nothing()
        }
    }

    /// Two digests are handed over, and their jobs run the other way round:
    /// the later one stands. Fails if a job writes the digest it was started
    /// with.
    #[test]
    fn the_latest_digest_is_the_one_that_is_kept() {
        let keeping = super::Keeping::default();
        let mut written = Vec::new();
        keeping.hand_over("older".to_owned());
        keeping.hand_over("newer".to_owned());
        for _ in 0..2 {
            keeping.write(|digest| written.push(digest));
        }
        assert_eq!(written, ["newer"]);
    }

    /// What Mimir saw of one agent on a host stays when it sees something of
    /// another, and after a restart. Fails if the entry holds one digest
    /// for the profile, or if keeping one writes over the rest.
    #[test]
    fn what_is_kept_of_two_agents_on_one_host_stays_apart() {
        use super::{digests_in, keep_digest_of};
        let directory = tempfile::tempdir().unwrap();
        let profile = "0123456789abcdef0123456789abcdef";
        let store = crate::store::Store::open(directory.path()).unwrap();
        assert!(digests_in(&store, profile).is_empty());
        for (agent, digit) in [("claude", "a"), ("opencode", "b"), ("claude", "c")] {
            keep_digest_of(&store, profile, agent, digit.repeat(64));
        }
        let store = crate::store::Store::open(directory.path()).unwrap();
        let kept = digests_in(&store, profile);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept["claude"], "c".repeat(64));
        assert_eq!(kept["opencode"], "b".repeat(64));
    }

    /// A write that was cut off may have left entries where nothing stood, and
    /// only a reading that understood the file says otherwise. Fails without
    /// `note_cut_off` in `known_there`, or if any later try clears it. And what
    /// the digest says after a restart: something of Mimir's, or nothing.
    #[tokio::test]
    async fn what_nobody_knows_of_the_host_may_stand_there() {
        use super::{keep_digest_of, noted_on_host};
        let host = host(false);
        host.note_checks(&nothing());
        assert_eq!(host.known_there(), KnownThere::Nothing);
        host.note_cut_off();
        assert_eq!(host.known_there(), KnownThere::MayStand);
        host.note_unread(&HostError::Failed(1));
        assert_eq!(host.known_there(), KnownThere::MayStand);
        host.note_checks(&nothing());
        assert_eq!(host.known_there(), KnownThere::Nothing);

        let directory = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(directory.path()).unwrap();
        let profile = "0123456789abcdef0123456789abcdef";
        assert!(!noted_on_host(&store, profile));
        for (settings, stands) in [(set_up(Checking::Off), true), (nothing(), false)] {
            host.note_checks(&settings);
            let digest = host.kept().seen.clone().and_then(|seen| seen.digest);
            keep_digest_of(&store, profile, "claude", digest.expect("it was read"));
            assert_eq!(noted_on_host(&store, profile), stands);
        }
    }

    /// Finding H1 as the core answers it (`Request::ListChecks`, field
    /// `standing`): the profile says "check as well" and the host was set
    /// up to report only. Guards [`SshHost::standing`] and that every
    /// reading reaches it through `note_checks`: if the answer came from
    /// the switches, or `note_checks` did not note the standing, checking
    /// would be `AsWanted` or `Unknown` below.
    #[tokio::test]
    async fn what_the_core_says_of_a_host_is_what_it_read_there() {
        let checker = HookSender {
            kind: HookSenderKind::Python3,
            path: "/usr/bin/python3".to_owned(),
        };
        let host = host(true);
        // Nothing read: nothing is said.
        let unread = host.standing().await;
        assert_eq!(unread.read, HostFileRead::NotRead);
        assert_eq!(unread.checking, PartStanding::Unknown);
        assert_eq!(host.known_there(), KnownThere::NotKnown);

        host.note_checks(&set_up(Checking::Off));
        let found = host.standing().await;
        assert_eq!(found.read, HostFileRead::Read);
        assert_eq!(found.reporting, PartStanding::AsWanted);
        assert_eq!(found.checking, PartStanding::WantedNotOnHost);
        assert_eq!(host.known_there(), KnownThere::MayStand);

        host.note_checks(&set_up(Checking::With(&checker, HostAgents::Personal)));
        let found = host.standing().await;
        assert_eq!(found.checking, PartStanding::AsWanted);
        assert_eq!(found.deny, PartStanding::AsWanted);

        // The switch goes off; the entry still stands there and runs.
        host.switch_check(false);
        let found = host.standing().await;
        assert_eq!(found.checking, PartStanding::OnHostNotWanted);
        host.switch_hooks(false);
        assert_eq!(
            host.standing().await.reporting,
            PartStanding::OnHostNotWanted
        );
        // The record is on by default and was never set up.
        host.switch_hooks(true);
        host.switch_record(RecordLevel::Actions);
        assert_eq!(
            host.standing().await.recording,
            PartStanding::WantedNotOnHost
        );

        // A reading that failed while the host answered says nothing; one
        // that had no connection leaves what was known.
        host.note_unread(&HostError::NotConnected);
        assert_eq!(host.standing().await.read, HostFileRead::Read);
        host.note_unread(&HostError::Failed(1));
        let failed = host.standing().await;
        assert_eq!(failed.read, HostFileRead::CannotBeRead);
        assert_eq!(failed.checking, PartStanding::Unknown);
    }
}
