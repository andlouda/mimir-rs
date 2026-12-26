//! What happens when the user switches the hooks of a host off, or deletes
//! its profile, while Mimir's hooks stand on that host (docs/SPEC.md, "Was
//! auf einem Host steht"; finding M2 of the audit of 25 December 2026).
//!
//! Until then both left everything a setup had written on the host without
//! a word: the entries went on running there, and with the profile gone no
//! page could remove them any more. Now the window leads to the plan of the
//! removal on the page "Hooks", which lists what goes and what stays. The
//! profile is deleted only at the second asking, and the core then writes
//! into the log that the hooks were left on the host.
//!
//! The window decides nothing about the host here: whether Mimir's hooks
//! stand there is what the core read ([`mimir_proto::HostStanding`]); where
//! it has read nothing, the switch of the profile says that a setup ran.

use gpui::{Context, Window};
use mimir_proto::ssh::SshProfile;
use mimir_proto::{HostFileRead, HostHooksChange};
use rust_i18n::t;

use super::super::Workspace;

impl Workspace {
    /// What the core read of Mimir's hooks on the host of a profile:
    /// `Some(true)` where they stand there, `Some(false)` where the file
    /// was read and holds none, `None` where it was not read.
    fn hooks_read_on_host(&self, profile: &str) -> Option<bool> {
        let checking = self.host_hooks.checks.get(profile)?;
        (checking.standing.read == HostFileRead::Read).then(|| checking.standing.has_mimirs())
    }

    /// Whether the host of a profile is connected, as the core listed it.
    fn host_is_connected(&self, profile: &str) -> bool {
        self.host_hooks
            .listed
            .iter()
            .any(|host| host.profile == profile && host.connected)
    }

    /// The page "Hooks" with the plan of a removal for the host of this
    /// profile, where it can be asked for, and a line that says why.
    fn lead_to_removal(
        &mut self,
        profile: &str,
        notice: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.notice = Some(notice);
        self.show_hooks(window, cx);
        if self.host_is_connected(profile) {
            self.plan_host_hooks(profile.to_owned(), HostHooksChange::Remove, cx);
        }
        cx.notify();
    }

    /// The user asked to delete a profile. `true` where the window led to
    /// the removal instead and nothing was deleted: Mimir's hooks stand on
    /// the host, or the profile says that they were set up and the host was
    /// not read. The second asking for the same profile in this run goes
    /// through.
    pub(in crate::workspace) fn leads_to_removal_before_delete(
        &mut self,
        profile: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let switched_on = self
            .profiles
            .iter()
            .any(|known| known.id == profile && known.hooks);
        let stands = self.hooks_read_on_host(profile).unwrap_or(switched_on);
        if !stands || !self.host_hooks.leave_asked.insert(profile.to_owned()) {
            return false;
        }
        let host = self.profile_label(profile);
        let notice = t!("hooks.left_delete_first", host = host).into_owned();
        self.lead_to_removal(profile, notice, window, cx);
        true
    }

    /// A profile was saved. Where it does not report hooks any more and the
    /// core read Mimir's entries on its host, the window says that they
    /// still run there and leads to the removal.
    pub(in crate::workspace) fn after_profile_saved(
        &mut self,
        profile: &SshProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if profile.reports_hooks() || self.hooks_read_on_host(&profile.id) != Some(true) {
            return;
        }
        let notice = t!("hooks.left_switched_off", host = profile.label()).into_owned();
        self.lead_to_removal(&profile.id, notice, window, cx);
    }
}
