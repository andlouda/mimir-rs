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
//! the id of the profile and nothing of the file).
//!
//! The answer for the pages is made when they ask, from what was read and
//! the profile as it is at that moment ([`SshHost::standing`]).

use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Instant;

use mimir_proto::HostStanding;

use super::{socket_check_due, SshHost, SSH_FAILED};
use crate::audit::{AuditEntry, AuditOutcome, AuditSink, HOST_HOOK_EVENTS, USER};
use crate::host::{Host, HostError};
use crate::remote_hooks::{HostRead, HostSettings, Wanted, WantedCheck};

/// What a host keeps of its settings file between two readings.
#[derive(Debug, Default)]
pub(super) struct Kept {
    /// What the last reading came to.
    read: HostRead,
    /// When the window's question last had the file read again.
    looked: Option<Instant>,
    /// A write of Mimir's may still be under way there.
    writing: bool,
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
        let changed = {
            let mut kept = self.kept();
            let changed = now.changed_from(&kept.read);
            kept.read = now;
            changed
        };
        if changed && !own {
            self.log_host_event(HOST_HOOK_EVENTS[0]);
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
        self.kept().read = HostRead::CannotBeRead;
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

    /// Whether anything of Mimir's is known to stand in the settings file
    /// of the host.
    pub(crate) fn has_mimirs_entries(&self) -> bool {
        self.kept().read.has_mimirs()
    }

    /// What stands on the host against what its profile says at this
    /// moment: the switches, the kind of agents, the level of the record,
    /// and the bar list under the seal of the profile (the reading the plan
    /// uses).
    pub(crate) async fn standing(&self) -> HostStanding {
        let (read, writing) = {
            let kept = self.kept();
            (kept.read.clone(), kept.writing)
        };
        let reports = self.hooks_wanted();
        let checks = reports && self.check_wanted();
        let bar = if checks { self.bar_list().await } else { None };
        let checker = self.hooks_state().checker;
        let check = checks.then(|| WantedCheck {
            checker: checker.as_ref(),
            agents: self.agents(),
            bar: bar.as_deref(),
        });
        let mut standing = read.against(Wanted {
            reports,
            check,
            record: self.record_wanted(),
        });
        standing.writing = writing;
        standing
    }

    /// Writes an entry about the hooks of this host into the log, away from
    /// the runtime: one of the fixed words of [`HOST_HOOK_EVENTS`] and the
    /// id of the profile. Without a log (a host without the serving of
    /// hooks) nothing is written.
    pub(crate) fn log_host_event(&self, word: &'static str) {
        let Some(serving) = &self.serving else {
            return;
        };
        let entry = AuditEntry {
            time: crate::hook_server::now_ms(),
            role: USER,
            client: crate::access::WINDOW.to_owned(),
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
            drop(runtime.spawn_blocking(move || {
                let _ = log.record(&entry);
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use mimir_proto::ssh::{HostAgents, SshProfile};
    use mimir_proto::{HookSenderKind, HostFileRead, HostHooksChange, PartStanding, RecordLevel};

    use super::super::{SshClient, SshHost};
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
        assert!(!host.has_mimirs_entries());

        host.note_checks(&set_up(Checking::Off));
        let found = host.standing().await;
        assert_eq!(found.read, HostFileRead::Read);
        assert_eq!(found.reporting, PartStanding::AsWanted);
        assert_eq!(found.checking, PartStanding::WantedNotOnHost);
        assert!(host.has_mimirs_entries());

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
