//! What the core last read of Mimir's checking hook on a host, and how it
//! stands against what the profile says now (finding S4 of the second
//! review of 24 December 2026; [`crate::remote_hooks::SeenChecks`]).
//!
//! The settings file of a host is read over the side channel of the
//! connection that stands ([`Host::read_claude_settings`]) and nowhere
//! else. What it held is noted each time it is read: when the hooks of the
//! host are forwarded after a connect, when the page "Hooks" asks for the
//! file, when a plan is made, and after a plan was carried out. The
//! comparison itself is made when the window asks, with the mode, the list
//! and the kind of agents the profile has at that moment, so that a change
//! of the profile shows at once that the host was not set up anew.

use std::sync::PoisonError;

use mimir_proto::HostCheckEntry;

use super::{SshHost, CHECK_HOOK_SOCKET, NOT_THERE};
use crate::host::{Host, HostError};
use crate::remote_hooks::{HostSettings, SeenChecks, WantedCheck};

impl SshHost {
    /// Notes what these settings, read on the host just now, hold of
    /// Mimir's checking hook. A file that cannot be judged leaves nothing
    /// known.
    pub(crate) fn note_checks(&self, settings: &HostSettings) {
        *self
            .seen_checks
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = SeenChecks::of(settings);
        // Every reading of the file goes through here: the whole of what it
        // holds of Mimir's is noted with it (finding H1 of the audit of
        // 25 December 2026, `standing.rs`).
        self.note_standing(Some(settings), false);
    }

    /// [`SshHost::note_checks`] for a reading right after a write of
    /// Mimir's own: what changed is what Mimir wrote, and gets no entry
    /// "changed on the host" in the log.
    pub(crate) async fn look_after_write(&self) {
        match self.read_claude_settings().await {
            Ok(settings) => {
                *self
                    .seen_checks
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = SeenChecks::of(&settings);
                self.note_standing(Some(&settings), true);
            }
            Err(failure) => self.note_unread(&failure),
        }
    }

    /// Reads the settings file of the host over the connection that stands
    /// and notes what it holds. A host that does not answer leaves what was
    /// known: the page says what Mimir last read.
    pub(crate) async fn look_at_checks(&self) {
        match self.read_claude_settings().await {
            Ok(settings) => self.note_checks(&settings),
            // What was known of the checking entry stays; of the file as a
            // whole nothing is said until it is read again.
            Err(failure) => self.note_unread(&failure),
        }
    }

    /// Whether a hook of Mimir's may check on this host: the profile asks for
    /// it, a checking entry stood in the settings of the host when they were
    /// last read, or nobody can say what stands there.
    pub(crate) fn may_check(&self) -> bool {
        let seen = self
            .seen_checks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.check_wanted() || seen.as_ref().is_none_or(SeenChecks::any)
    }

    /// The same without the case that nobody can say: the profile asks for it,
    /// or a checking entry was read there.
    pub(crate) fn is_known_to_check(&self) -> bool {
        let seen = self
            .seen_checks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.check_wanted() || seen.as_ref().is_some_and(SeenChecks::any)
    }

    /// Whether a checking hook of Mimir's may stand on this host while
    /// nothing of it can reach the core: the profile has the hooks report
    /// nothing and a checking entry was read there all the same (one from
    /// before, or of another device; finding L2 of the review of
    /// `43d38de9..c481c9e0`), or the way for their lines is known to be gone.
    /// Its questions are then never told.
    pub(crate) fn checks_unheard(&self) -> bool {
        if self.hooks_wanted() {
            return self.may_check() && matches!(self.forwarding().state, Some(Err(_)));
        }
        let seen = self
            .seen_checks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        seen.as_ref().is_some_and(SeenChecks::any)
    }

    /// Whether the socket of the hooks on the host is still the one that
    /// leads here, as the host says it now; `None` where it does not say. One
    /// that was moved away and back is another one: it has another time of
    /// its last change. Without a socket of Mimir's nothing can have gone
    /// ([`SshHost::checks_unheard`] is the word about that).
    pub(crate) async fn hook_socket_stands(&self) -> Option<bool> {
        let (carrier, remote, which) = {
            let forwarding = self.forwarding();
            let Some(Ok(forwarded)) = &forwarding.state else {
                return Some(true);
            };
            let which = forwarded.which.clone();
            (forwarding.carrier, forwarded.remote.clone(), which)
        };
        let now = self
            .side_on(carrier?, CHECK_HOOK_SOCKET, &[remote.as_str()], None)
            .await;
        match now {
            Ok(now) => Some(which.is_empty() || now.is_empty() || now == which),
            Err(HostError::Failed(NOT_THERE)) => Some(false),
            Err(_) => None,
        }
    }

    /// How the checking entry last read on the host stands against what a
    /// setup would write now, by the profile as it is at this moment: the
    /// switches, the kind of agents, and the bar list under the seal of the
    /// profile ([`SshHost::bar_list`], the same reading the plan uses).
    pub(crate) async fn check_entry(&self) -> HostCheckEntry {
        let seen = self
            .seen_checks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(seen) = seen else {
            return HostCheckEntry::Unknown;
        };
        if !(self.hooks_wanted() && self.check_wanted()) {
            return seen.against(None);
        }
        let bar = self.bar_list().await;
        let checker = self.hooks_state().checker;
        seen.against(Some(WantedCheck {
            checker: checker.as_ref(),
            agents: self.agents(),
            bar: bar.as_deref(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use mimir_proto::ssh::{HookMode, HostAgents, SshProfile};
    use mimir_proto::{HookSenderKind, HostCheckEntry, HostHooksChange};

    use super::super::{SshClient, SshHost};
    use crate::remote_hooks::{plan_checked, Checking, HookSender, HostFile, HostSettings};

    const HOME: &str = "/home/agent";

    fn sender(kind: HookSenderKind, path: &str) -> HookSender {
        HookSender {
            kind,
            path: path.to_owned(),
        }
    }

    /// The settings of a host as they are after a setup with this checking.
    fn set_up(checking: Checking<'_>) -> HostSettings {
        let nothing = HostSettings {
            home: HOME.to_owned(),
            claude_found: true,
            file: HostFile::Missing,
            backup: HostFile::Missing,
        };
        let planned = plan_checked(
            "p",
            "t",
            HostHooksChange::SetUp,
            &nothing,
            Some(&sender(HookSenderKind::Perl, "/usr/bin/perl")),
            checking,
        )
        .expect("a plan");
        HostSettings {
            file: HostFile::Regular(planned.after.expect("a file")),
            ..nothing
        }
    }

    fn host() -> SshHost {
        let profile = SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "runner.invalid".to_owned(),
            user: "agent".to_owned(),
            agents: HostAgents::Autonomous,
            hooks: true,
            hooks_check: true,
            ..SshProfile::default()
        };
        SshHost::new(profile, SshClient::for_user("/nonexistent/control".into()))
            .expect("a good profile")
    }

    /// Finding S4, the scenario of the review, as the core answers it: an
    /// autonomous host set up in the usual mode; the user switches "only
    /// bar" on in the profile and saves. The host was not set up anew.
    ///
    /// Guards [`SshHost::check_entry`] and the field `entry` of what the
    /// core lists (`Request::ListChecks`): if the entry were compared with
    /// the usual command whatever the profile says (as `is_checking_on` did
    /// before), or not at all, the assertion after `switch_mode` would say
    /// `AsProfile`, and the page would go on to say "only bar" for a host
    /// where `rm` is not barred while Mimir is away.
    #[tokio::test]
    async fn a_profile_changed_to_only_bar_shows_that_the_host_was_not_set_up_anew() {
        let checker = sender(HookSenderKind::Python3, "/usr/bin/python3");
        let bar = mimir_judge::bar::destructive();
        let host = host();
        // Nothing read yet: nothing is said.
        assert_eq!(host.check_entry().await, HostCheckEntry::Unknown);

        host.note_checks(&set_up(Checking::With(&checker, HostAgents::Autonomous)));
        assert_eq!(host.check_entry().await, HostCheckEntry::AsProfile);

        // The profile now says "only bar" (without a store: Mimir's list).
        host.switch_mode(HookMode::OnlyBar, None);
        assert_eq!(host.check_entry().await, HostCheckEntry::Other);

        // Set up anew: the entry carries the list, and the two agree.
        host.note_checks(&set_up(Checking::OnlyBar(
            &checker,
            HostAgents::Autonomous,
            &bar,
        )));
        assert_eq!(host.check_entry().await, HostCheckEntry::AsProfile);

        // The other way round, and a profile that stops checking.
        host.switch_mode(HookMode::AskAtDangers, None);
        assert_eq!(host.check_entry().await, HostCheckEntry::Other);
        host.switch_mode(HookMode::OnlyBar, None);
        host.switch_agents(HostAgents::Personal);
        assert_eq!(host.check_entry().await, HostCheckEntry::Other);
        host.switch_agents(HostAgents::Autonomous);
        host.switch_check(false);
        assert_eq!(host.check_entry().await, HostCheckEntry::Other);

        // A host that was only ever set up to report, and a profile that
        // asks for checking.
        host.switch_check(true);
        host.note_checks(&set_up(Checking::Off));
        assert_eq!(host.check_entry().await, HostCheckEntry::Missing);
    }
}
