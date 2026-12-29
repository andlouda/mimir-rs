//! What stands on a host for the checking hook, against what its profile
//! says, in words (docs/SPEC.md, "Was der prüfende Hook auf einem Host
//! tut"; finding S4 of the second review of 24 December 2026).
//!
//! How the hook decides, by which bar list and for which kind of agents is
//! the wish of the profile until a setup wrote it into the entry on the
//! host. The page showed that wish as the fact. The core now says how the
//! entry it last read on the host stands against the profile
//! ([`HostCheckEntry`]); here that becomes a row of its own, and the wish is
//! called a wish wherever the host is not known to say the same.

use mimir_proto::ssh::{HookMode, HostAgents};
use mimir_proto::{CheckState, HostCheckEntry, HostChecking, HostHooksPlan};
use rust_i18n::t;

use super::{FAILED_MARK, MISSING_MARK, ON_MARK};

/// The row "On the host": how the entry there stands against the profile,
/// with its mark.
pub fn entry_text(entry: HostCheckEntry) -> (&'static str, String) {
    match entry {
        HostCheckEntry::AsProfile => (ON_MARK, t!("hooks.entry_as_profile").into_owned()),
        HostCheckEntry::Unknown => (MISSING_MARK, t!("hooks.entry_unknown").into_owned()),
        HostCheckEntry::Missing => (FAILED_MARK, t!("hooks.entry_missing").into_owned()),
        HostCheckEntry::Other => (FAILED_MARK, t!("hooks.entry_other").into_owned()),
    }
}

/// What the profile says (`wish`: how the hook decides, or what it does
/// without Mimir) as the page may say it: as it is where the host is known
/// to say the same, and marked as the word of the profile everywhere else.
pub fn as_wish(entry: HostCheckEntry, wish: String) -> String {
    match entry {
        HostCheckEntry::AsProfile => wish,
        HostCheckEntry::Unknown => t!("hooks.profile_says_unread", wish = wish).into_owned(),
        HostCheckEntry::Missing | HostCheckEntry::Other => {
            t!("hooks.profile_says_not_on_host", wish = wish).into_owned()
        }
    }
}

/// Whether a checking hook of Mimir's decides anything on a host, as far as
/// the page knows: not where the profile does not check and the host was
/// read and has no entry. How it decides, and what it does without Mimir,
/// is said only then; the rows stood there as facts for hosts nothing
/// checks on.
pub fn has_a_say(checking: &HostChecking) -> bool {
    checking.state != CheckState::Off || checking.entry != HostCheckEntry::AsProfile
}

/// What the checking hook of a host does for its agents while Mimir cannot
/// be reached, by how it decides ("Wenn Mimir fehlt"). In "only bar" a
/// personal host does not ask about every checked call: the row said so all
/// the same, beside a row that said the opposite (finding S7 of the second
/// review of 24 December 2026).
pub fn agents_text_in(agents: HostAgents, mode: HookMode) -> String {
    let directory = mimir_core::remote_hooks::remote_directory();
    match (mode, agents) {
        (HookMode::AskAtDangers, _) => super::agents_text(agents),
        (HookMode::OnlyBar, HostAgents::Personal) => {
            t!("hooks.agents_personal_only_bar", directory = directory).into_owned()
        }
        (HookMode::OnlyBar, HostAgents::Autonomous) => {
            t!("hooks.agents_autonomous_only_bar", directory = directory).into_owned()
        }
    }
}

/// "Checking on" where the host has no checking entry at all is not on:
/// the sentence that says so, with its mark. `None` wherever the state the
/// core told stands as it is.
pub fn not_set_up_text(checking: &HostChecking) -> Option<(&'static str, String)> {
    (checking.state == CheckState::On && checking.entry == HostCheckEntry::Missing).then(|| {
        (
            FAILED_MARK,
            t!("hooks.host_checking_not_set_up").into_owned(),
        )
    })
}

/// The row of a plan that names how the hook it writes decides, and that
/// the bar list goes into the entry; `None` for a plan that writes no
/// checking hook.
pub fn plan_mode_text(plan: &HostHooksPlan) -> Option<String> {
    Some(match plan.checking_mode? {
        HookMode::AskAtDangers => t!("hooks.host_plan_mode_ask").into_owned(),
        HookMode::OnlyBar => t!(
            "hooks.host_plan_mode_only_bar",
            count = plan.bar_rules.unwrap_or(0)
        )
        .into_owned(),
    })
}

/// What the tag of a host in the overview says beside how its hooks stand:
/// that the host still has the old entry, or that it only bars (as a fact
/// only where the host is known to say so).
pub fn overview_state(state: String, entry: HostCheckEntry, only_bar: bool) -> String {
    if entry.differs() {
        t!("overview.host_hooks_old_entry", state = state).into_owned()
    } else if only_bar && entry == HostCheckEntry::AsProfile {
        t!("overview.host_hooks_only_bar", state = state).into_owned()
    } else if only_bar {
        t!("overview.host_hooks_only_bar_unread", state = state).into_owned()
    } else {
        state
    }
}
