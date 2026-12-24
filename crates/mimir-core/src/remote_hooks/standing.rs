//! What stands on a host of Mimir's hooks: the one answer every page takes
//! its words from (finding H1 of the audit of the hooks on hosts,
//! 25 December 2026; `docs/SPEC.md`, "Was auf einem Host steht").
//!
//! "Checking on", the level of the record and "14 of 14" were said from the
//! switches of the profile, or from a file the window read once in a run.
//! A profile whose switch was moved without a setup, an agent that took
//! Mimir's entry out of the file, a second device that set the host up
//! another way: none of them showed. Here the settings file of a host, as
//! the core read it, is taken apart once ([`OnHost::of`]) into what it
//! holds of Mimir's, and held against the wish of the profile part by part
//! ([`OnHost::against`]). Nothing else in the core or the window says what
//! a host has.

use mimir_proto::ssh::HookMode;
use mimir_proto::{HostFileRead, HostStanding, PartStanding, RecordLevel};

use super::{
    hooks_of, is_on, judge, mark, member_of, recommended_entries, recorded_level,
    remove_recommended, remove_recording, HostFile, HostSettings, SeenChecks, WantedCheck,
};
use crate::claude_hooks;

/// What the settings file of a host holds of Mimir's, as it was read.
/// Counts and what Mimir's own entries say; nothing else of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnHost {
    /// Mimir's checking entries ([`SeenChecks`]).
    checks: SeenChecks,
    /// How many of Mimir's reporting entries of today's form stand there,
    /// of how many a setup writes.
    reporting_on: u32,
    reporting_all: u32,
    /// A reporting entry of Mimir's, of whatever form, stands there.
    reporting_any: bool,
    /// The level the recording entries name, where they are whole.
    recorded: Option<RecordLevel>,
    /// A recording entry of Mimir's, of whatever form, stands there.
    recording_any: bool,
    /// How many of Mimir's rules of `permissions.deny` stand there.
    deny_rules: u32,
    /// Entries of Mimir's by their mark that another build wrote, and
    /// hooks that are not Mimir's ([`mark::count`]).
    other_version: u32,
    foreign: u32,
}

/// What the profile of a host says of its hooks now.
#[derive(Debug, Clone, Copy)]
pub struct Wanted<'a> {
    /// The switch "report the hooks of this host".
    pub reports: bool,
    /// What a setup would write for the checking hook; `None` where the
    /// profile does not check.
    pub check: Option<WantedCheck<'a>>,
    /// The level of the record of the agents.
    pub record: RecordLevel,
}

impl OnHost {
    /// What these settings of a host hold. `None` where that cannot be
    /// said: the file is no settings file, cannot be read, or was not
    /// looked at because `~/.claude` is a link.
    pub fn of(settings: &HostSettings) -> Option<Self> {
        let checks = SeenChecks::of(settings)?;
        if matches!(settings.file, HostFile::DirectoryLink) {
            return None;
        }
        let judged = judge(&settings.file);
        if judged.problem.is_some() {
            return None;
        }
        let hooks = hooks_of(judged.object.as_ref());
        let permissions = member_of(judged.object.as_ref(), claude_hooks::PERMISSIONS);
        let entries = recommended_entries();
        let on = entries
            .iter()
            .filter(|(event, notice)| is_on(&hooks, None, event, *notice))
            .count();
        let deny = permissions.get("deny").and_then(serde_json::Value::as_array);
        let rules = crate::guard::DENY_RULES
            .into_iter()
            .filter(|rule| {
                deny.is_some_and(|deny| deny.iter().any(|one| one.as_str() == Some(rule)))
            })
            .count();
        let counted = mark::count(&hooks);
        Some(Self {
            checks,
            reporting_on: count(on),
            reporting_all: count(entries.len()),
            reporting_any: remove_recommended(&hooks) != hooks,
            recorded: recorded_level(&hooks),
            recording_any: remove_recording(&hooks) != hooks,
            deny_rules: count(rules),
            other_version: counted.other_version,
            foreign: counted.foreign,
        })
    }

    /// Whether anything of Mimir's stands in the file: an entry of any
    /// kind and form. The rules for permissions alone do not count, they
    /// may be the user's.
    pub fn has_mimirs(&self) -> bool {
        self.reporting_any || self.recording_any || self.checks.any()
    }

    /// How what was read stands against what the profile says now.
    pub fn against(&self, wanted: Wanted<'_>) -> HostStanding {
        let reporting = match (wanted.reports, self.reporting_any) {
            (true, _) if self.reporting_on == self.reporting_all => PartStanding::AsWanted,
            (true, false) => PartStanding::WantedNotOnHost,
            (true, true) => PartStanding::Other,
            (false, true) => PartStanding::OnHostNotWanted,
            (false, false) => PartStanding::AsWanted,
        };
        let checking = match (wanted.check, self.checks.against(wanted.check)) {
            (_, mimir_proto::HostCheckEntry::AsProfile) => PartStanding::AsWanted,
            (_, mimir_proto::HostCheckEntry::Missing) => PartStanding::WantedNotOnHost,
            (Some(_), mimir_proto::HostCheckEntry::Other) => PartStanding::Other,
            (None, mimir_proto::HostCheckEntry::Other) => PartStanding::OnHostNotWanted,
            (_, mimir_proto::HostCheckEntry::Unknown) => PartStanding::Unknown,
        };
        let records = wanted.reports && wanted.record != RecordLevel::Off;
        let recording = match (records, self.recording_any) {
            (true, _) if self.recorded == Some(wanted.record) => PartStanding::AsWanted,
            (true, false) => PartStanding::WantedNotOnHost,
            (true, true) => PartStanding::Other,
            (false, true) => PartStanding::OnHostNotWanted,
            (false, false) => PartStanding::AsWanted,
        };
        let all = count(crate::guard::DENY_RULES.len());
        // The rules come and go with the checking entry. Without one of
        // Mimir's on the host, rules that stand there are the user's.
        let deny = match (wanted.check.is_some(), self.deny_rules) {
            (true, rules) if rules == all => PartStanding::AsWanted,
            (true, 0) => PartStanding::WantedNotOnHost,
            (true, _) => PartStanding::Other,
            (false, rules) if rules > 0 && self.checks.any() => PartStanding::OnHostNotWanted,
            (false, _) => PartStanding::AsWanted,
        };
        let says = self.checks.says();
        HostStanding {
            read: HostFileRead::Read,
            writing: false,
            reporting,
            reporting_on: self.reporting_on,
            reporting_all: self.reporting_all,
            checking,
            checking_mode: says.map(|(_, only_bar)| {
                if only_bar {
                    HookMode::OnlyBar
                } else {
                    HookMode::AskAtDangers
                }
            }),
            checking_agents: says.map(|(agents, _)| agents),
            recording,
            recorded: self.recorded,
            deny,
            deny_rules: self.deny_rules,
            deny_all: all,
            other_version: self.other_version,
            foreign: self.foreign,
        }
    }
}

/// A count as a message carries it.
fn count(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

/// What the core knows of the settings file of a host.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum HostRead {
    /// Not read in this run.
    #[default]
    Never,
    /// The last try failed, or what stands there is no settings file.
    CannotBeRead,
    /// Read: what it holds of Mimir's.
    Read(Box<OnHost>),
}

impl HostRead {
    /// What a reading of the host came to.
    pub fn of(read: Option<&HostSettings>) -> Self {
        match read.and_then(OnHost::of) {
            Some(found) => Self::Read(Box::new(found)),
            None => Self::CannotBeRead,
        }
    }

    /// Whether Mimir's part of the file is known to be another one than at
    /// the reading before: between two readings that both understood the
    /// file. A first reading and one that failed say nothing of a change.
    pub fn changed_from(&self, before: &Self) -> bool {
        match (before, self) {
            (Self::Read(before), Self::Read(now)) => before != now,
            _ => false,
        }
    }

    /// The answer for the pages, against the wish of the profile.
    pub fn against(&self, wanted: Wanted<'_>) -> HostStanding {
        match self {
            Self::Never => HostStanding::default(),
            Self::CannotBeRead => HostStanding {
                read: HostFileRead::CannotBeRead,
                ..HostStanding::default()
            },
            Self::Read(found) => found.against(wanted),
        }
    }

    /// Whether anything of Mimir's is known to stand in the file.
    pub fn has_mimirs(&self) -> bool {
        matches!(self, Self::Read(found) if found.has_mimirs())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        plan_recorded, Checking, HookSender, HostFile, Planned, Recording,
    };
    use super::*;
    use mimir_proto::ssh::HostAgents;
    use mimir_proto::{HookSenderKind, HostHooksChange};
    use serde_json::Value;

    const HOME: &str = "/home/agent";

    fn perl() -> HookSender {
        HookSender {
            kind: HookSenderKind::Perl,
            path: "/usr/bin/perl".to_owned(),
        }
    }

    fn settings(file: HostFile) -> HostSettings {
        HostSettings {
            home: HOME.to_owned(),
            claude_found: true,
            file,
            backup: HostFile::Missing,
        }
    }

    /// The settings of a host after a setup with this checking and record.
    fn set_up(checking: Checking<'_>, recording: Recording<'_>) -> HostSettings {
        let planned: Planned = plan_recorded(
            "p",
            "t",
            HostHooksChange::SetUp,
            &settings(HostFile::Missing),
            Some(&perl()),
            checking,
            recording,
        )
        .expect("a plan");
        settings(HostFile::Regular(planned.after.expect("a file")))
    }

    fn standing(host: &HostSettings, wanted: Wanted<'_>) -> HostStanding {
        HostRead::of(Some(host)).against(wanted)
    }

    fn wanted_check(agents: HostAgents) -> Option<WantedCheck<'static>> {
        Some(WantedCheck {
            checker: None,
            agents,
            bar: None,
        })
    }

    /// Finding H1, scenario 1: the user switches "check as well" and the
    /// record on in the profile and saves; no setup ran. Guards
    /// [`OnHost::against`]: answered from the switches (as `ListChecks`
    /// did), checking and recording would be `AsWanted`.
    #[test]
    fn a_switch_moved_without_a_setup_is_wanted_and_not_on_the_host() {
        let host = set_up(Checking::Off, Recording::Off);
        let found = standing(
            &host,
            Wanted {
                reports: true,
                check: wanted_check(HostAgents::Personal),
                record: RecordLevel::Actions,
            },
        );
        assert_eq!(found.read, HostFileRead::Read);
        assert_eq!(found.reporting, PartStanding::AsWanted);
        assert_eq!(found.reporting_on, found.reporting_all);
        assert_eq!(found.checking, PartStanding::WantedNotOnHost);
        assert_eq!(found.checking_mode, None);
        assert_eq!(found.recording, PartStanding::WantedNotOnHost);
        assert_eq!(found.deny, PartStanding::WantedNotOnHost);
        assert!(found.differs());
    }

    /// Scenario 2: an agent on the host takes Mimir's `PreToolUse` group
    /// out of the file. Guards that the answer is made from the file as
    /// read: the same wish, another file, another answer; and that
    /// [`HostRead::changed_from`] sees it, which writes the entry
    /// `hooks_host_changed` into the log.
    #[test]
    fn an_entry_taken_out_on_the_host_shows_at_the_next_reading() {
        let python = HookSender {
            kind: HookSenderKind::Python3,
            path: "/usr/bin/python3".to_owned(),
        };
        let host = set_up(
            Checking::With(&python, HostAgents::Autonomous),
            Recording::With(&python, RecordLevel::Prompts),
        );
        let wanted = Wanted {
            reports: true,
            check: wanted_check(HostAgents::Autonomous),
            record: RecordLevel::Prompts,
        };
        let whole = standing(&host, wanted);
        assert_eq!(whole.parts(), [PartStanding::AsWanted; 4]);
        assert_eq!(whole.checking_mode, Some(HookMode::AskAtDangers));
        assert_eq!(whole.checking_agents, Some(HostAgents::Autonomous));
        assert_eq!(whole.recorded, Some(RecordLevel::Prompts));
        assert!(!whole.differs());

        let HostFile::Regular(bytes) = &host.file else {
            panic!("a file");
        };
        let mut object: Value = serde_json::from_slice(bytes).unwrap();
        object["hooks"]
            .as_object_mut()
            .unwrap()
            .remove("PreToolUse");
        let tampered = settings(HostFile::Regular(serde_json::to_vec(&object).unwrap()));
        let now = standing(&tampered, wanted);
        assert_eq!(now.checking, PartStanding::WantedNotOnHost);
        assert_eq!(now.checking_mode, None);
        assert!(now.differs());
        assert!(HostRead::of(Some(&tampered)).changed_from(&HostRead::of(Some(&host))));
        assert!(!HostRead::of(Some(&host)).changed_from(&HostRead::of(Some(&host))));
        // A first reading is no change, and neither is one that failed.
        assert!(!HostRead::of(Some(&host)).changed_from(&HostRead::Never));
        assert!(!HostRead::of(None).changed_from(&HostRead::of(Some(&host))));
    }

    /// Scenario 4, the inverse: the switches are off and everything still
    /// stands on the host, where it runs on every call. Guards the arms
    /// `OnHostNotWanted`: said from the switches, every part would be "off".
    #[test]
    fn what_stands_on_the_host_although_the_profile_wants_none_is_said() {
        let python = HookSender {
            kind: HookSenderKind::Python3,
            path: "/usr/bin/python3".to_owned(),
        };
        let host = set_up(
            Checking::With(&python, HostAgents::Personal),
            Recording::With(&python, RecordLevel::Actions),
        );
        let found = standing(
            &host,
            Wanted {
                reports: false,
                check: None,
                record: RecordLevel::Actions,
            },
        );
        assert_eq!(found.parts(), [PartStanding::OnHostNotWanted; 4]);
        // What the entry says is the host's word, whatever the profile.
        assert_eq!(found.checking_mode, Some(HookMode::AskAtDangers));
        assert_eq!(found.recorded, Some(RecordLevel::Actions));
        assert!(found.has_mimirs());
        // Another level than the profile's is "other", and so is a kind of
        // agents the profile does not say.
        let other = standing(
            &host,
            Wanted {
                reports: true,
                check: wanted_check(HostAgents::Autonomous),
                record: RecordLevel::Prompts,
            },
        );
        assert_eq!(other.checking, PartStanding::Other);
        assert_eq!(other.recording, PartStanding::Other);
        assert_eq!(other.deny, PartStanding::AsWanted);
    }

    /// A file that cannot be read or is no settings file says nothing of
    /// its parts, and never "as wanted". Rules for permissions on a host
    /// without Mimir's checking entry are the user's, not "to remove".
    #[test]
    fn a_file_that_cannot_be_read_says_nothing_and_foreign_things_are_counted() {
        let wanted = Wanted {
            reports: true,
            check: None,
            record: RecordLevel::Off,
        };
        for file in [
            HostFile::Unreadable,
            HostFile::DirectoryLink,
            HostFile::Regular(b"not json".to_vec()),
        ] {
            let found = standing(&settings(file), wanted);
            assert_eq!(found.read, HostFileRead::CannotBeRead);
            assert_eq!(found.parts(), [PartStanding::Unknown; 4]);
            assert!(!found.differs());
        }
        assert_eq!(HostRead::Never.against(wanted), HostStanding::default());
        let own = br#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"say done"}]}]},"permissions":{"deny":["Read(~/.ssh/**)"]}}"#;
        let found = standing(&settings(HostFile::Regular(own.to_vec())), wanted);
        assert_eq!(found.foreign, 1);
        assert_eq!(found.deny_rules, 1);
        assert_eq!(found.deny, PartStanding::AsWanted);
        assert_eq!(found.reporting, PartStanding::WantedNotOnHost);
        assert!(!found.has_mimirs());
        // No file at all: nothing stands there, and that is known.
        let none = standing(&settings(HostFile::Missing), wanted);
        assert_eq!(none.read, HostFileRead::Read);
        assert_eq!(none.reporting, PartStanding::WantedNotOnHost);
    }
}
