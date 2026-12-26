//! Whose rules of `permissions.deny` a plan takes, through the days of a
//! host (findings HT-M3 and HT-M4 of the review of 25 December 2026).

use mimir_proto::ssh::HostAgents;
use mimir_proto::{HookSenderKind, HostFileAfter, HostHooksChange, KeptRulesWhy};
use serde_json::{json, Value};

use super::{
    plan_marked, Checking, HookSender, HostFile, HostSettings, MarkWrite, Planned, Recording,
    RulesMark,
};
use crate::claude_hooks;

fn perl() -> HookSender {
    HookSender {
        kind: HookSenderKind::Perl,
        path: "/usr/bin/perl".to_owned(),
    }
}

/// A host with its note, as the core keeps both through a plan.
struct Host {
    settings: HostSettings,
    mark: RulesMark,
}

impl Host {
    fn new(file: HostFile) -> Self {
        Self {
            settings: HostSettings {
                home: "/home/agent".to_owned(),
                claude_found: true,
                file,
                backup: HostFile::Missing,
            },
            mark: RulesMark::None,
        }
    }

    fn plan(&self, change: HostHooksChange, check: bool) -> Planned {
        let checker = perl();
        let checking = if check {
            Checking::With(&checker, HostAgents::Personal)
        } else {
            Checking::Off
        };
        plan_marked(
            "p",
            "t",
            change,
            &self.settings,
            Some(&perl()),
            checking,
            Recording::Off,
            self.mark,
        )
        .expect("a plan")
    }

    /// Carries a plan out as the host does: the file, the backup (never
    /// of a file with Mimir's entries), then the note.
    fn carry_out(&mut self, planned: &Planned) {
        let old = match &self.settings.file {
            HostFile::Regular(bytes) => Some(bytes.clone()),
            _ => None,
        };
        match planned.plan.file_after {
            HostFileAfter::Unchanged => {}
            HostFileAfter::Removed => self.settings.file = HostFile::Missing,
            _ => {
                self.settings.file =
                    HostFile::Regular(planned.after.clone().expect("a write has bytes"));
            }
        }
        if planned.plan.file_after != HostFileAfter::Unchanged {
            if let Some(old) = old.filter(|old| !claude_hooks::has_entries_of_mimir(old)) {
                self.settings.backup = HostFile::Regular(old);
            }
        }
        match planned.mark {
            MarkWrite::Leave => {}
            MarkWrite::Set(bits) => self.mark = RulesMark::Listed(bits),
            MarkWrite::Remove => self.mark = RulesMark::None,
        }
    }

    fn go(&mut self, change: HostHooksChange, check: bool) -> Planned {
        let planned = self.plan(change, check);
        self.carry_out(&planned);
        planned
    }

    fn object(&self) -> Value {
        match &self.settings.file {
            HostFile::Regular(bytes) => serde_json::from_slice(bytes).unwrap(),
            _ => Value::Null,
        }
    }

    /// The user, or Claude Code, changes the file by hand.
    fn edit(&mut self, change: impl FnOnce(&mut Value)) {
        let mut object = self.object();
        change(&mut object);
        self.settings.file = HostFile::Regular(serde_json::to_vec(&object).unwrap());
    }
}

/// Finding HT-M4, the days of the review: Monday a setup without checking;
/// Tuesday the user bars `~/.ssh` by hand; Wednesday checking is set up;
/// Thursday "Remove". The backup is Monday's and has no rule.
///
/// Guards the note (`MarkWrite::Set` in `plan_marked`, read back as
/// `RulesMark::Listed`): with `rules_before` taken from the backup whatever
/// the note says, the user's rule goes with Mimir's fifteen and the last
/// assertion fails.
#[test]
fn a_rule_the_user_added_between_two_setups_stays_on_removal() {
    let mut host = Host::new(HostFile::Regular(b"{\"model\":\"opus\"}".to_vec()));
    assert_eq!(
        host.go(HostHooksChange::SetUp, false).mark,
        MarkWrite::Leave
    );
    host.edit(|object| object["permissions"] = json!({"deny": ["Read(~/.ssh/**)"]}));
    let wednesday = host.go(HostHooksChange::SetUp, true);
    assert_eq!(wednesday.mark, MarkWrite::Set(1));
    assert_eq!(host.mark, RulesMark::Listed(1));
    assert!(crate::guard::has_deny_rules(&host.object()["permissions"]));
    // A second setup with checking leaves the note as it is.
    assert_eq!(host.go(HostHooksChange::SetUp, true).mark, MarkWrite::Leave);
    let thursday = host.go(HostHooksChange::Remove, false);
    assert_eq!(thursday.mark, MarkWrite::Remove);
    assert_eq!(host.mark, RulesMark::None);
    let kept = thursday.plan.kept_rules.expect("the rule that stays");
    assert_eq!(kept.rules, ["Read(~/.ssh/**)"]);
    assert_eq!(kept.why, KeptRulesWhy::YoursBefore);
    assert_eq!(
        host.object(),
        json!({"model": "opus", "permissions": {"deny": ["Read(~/.ssh/**)"]}})
    );
}

/// The case BLOCKED named after the first round: Mimir made the file,
/// Claude Code wrote into it since, and "Remove" left Mimir's sixteen rules
/// behind for good because nobody could say whose they were. Finding HT-M3
/// with it: a host that had nothing has nothing again.
///
/// Guards `RulesBefore::Listed(0)`: without the note (`RulesMark::None`
/// handed to the plan) the file is no longer the one Mimir makes, the
/// answer is "not known", and the sixteen rules stay.
#[test]
fn on_a_host_mimir_made_the_file_on_a_removal_takes_every_rule_of_mimirs() {
    let mut host = Host::new(HostFile::Missing);
    assert_eq!(
        host.go(HostHooksChange::SetUp, true).mark,
        MarkWrite::Set(0)
    );
    assert_eq!(host.settings.backup, HostFile::Missing);
    // Removed at once: no file, no backup, no note.
    let mut clean = Host::new(HostFile::Missing);
    clean.go(HostHooksChange::SetUp, true);
    let removal = clean.go(HostHooksChange::Remove, false);
    assert_eq!(removal.plan.file_after, HostFileAfter::Removed);
    assert_eq!(
        (&clean.settings.file, &clean.settings.backup, clean.mark),
        (&HostFile::Missing, &HostFile::Missing, RulesMark::None)
    );
    // Claude Code writes its own settings into the file meanwhile.
    host.edit(|object| object["model"] = json!("opus"));
    let removal = host.go(HostHooksChange::Remove, false);
    assert_eq!(removal.plan.kept_rules, None);
    assert_eq!(host.object(), json!({"model": "opus"}));
    // Without the note nobody knows: none is taken, and the plan says so.
    let mut old = Host::new(HostFile::Missing);
    old.go(HostHooksChange::SetUp, true);
    old.mark = RulesMark::None;
    old.edit(|object| object["model"] = json!("opus"));
    let removal = old.go(HostHooksChange::Remove, false);
    let kept = removal.plan.kept_rules.expect("the rules that stay");
    assert_eq!(kept.why, KeptRulesWhy::NotKnown);
    assert_eq!(kept.rules.len(), crate::guard::DENY_RULES.len());
    // A note that cannot be read knows nothing either.
    let mut unread = Host::new(HostFile::Missing);
    unread.go(HostHooksChange::SetUp, true);
    unread.mark = RulesMark::NotKnown;
    let removal = unread.plan(HostHooksChange::Remove, false);
    assert_eq!(
        removal.plan.kept_rules.map(|kept| kept.why),
        Some(KeptRulesWhy::NotKnown)
    );
}

/// Finding HT-L7: an agent takes Mimir's checking entry out of the file and
/// leaves the rules. A removal named none of them and left all sixteen.
/// With the note they are Mimir's whatever became of the entry.
#[test]
fn rules_whose_checking_entry_is_gone_still_go_by_the_note() {
    let mut host = Host::new(HostFile::Missing);
    host.go(HostHooksChange::SetUp, true);
    host.edit(|object| {
        object["hooks"]
            .as_object_mut()
            .unwrap()
            .remove("PreToolUse");
    });
    let removal = host.go(HostHooksChange::Remove, false);
    assert_eq!(removal.plan.kept_rules, None);
    // The file was rewritten by the agent, so it is not the one Mimir made
    // and stays, with nothing of Mimir's in it.
    assert_eq!(host.object(), json!({}));
    assert_eq!(host.mark, RulesMark::None);
}
