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
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    hooks_of, is_mimirs, is_mimirs_check, is_mimirs_record, judge, mark, member_of,
    recommended_entries, recorded_by, remove_recommended, remove_recording, senders_of, HookSender,
    HostFile, HostSettings, SeenChecks, WantedCheck,
};
use crate::claude_hooks;

/// What the settings file of a host holds of Mimir's, as it was read.
/// Counts and what Mimir's own entries say; nothing else of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnHost {
    /// Mimir's checking entries ([`SeenChecks`]).
    checks: SeenChecks,
    /// For each reporting entry a setup writes, the senders that stand
    /// there in a whole command of today.
    reporting: Vec<Vec<HookSender>>,
    /// A reporting entry of Mimir's, of whatever form, stands there.
    reporting_any: bool,
    /// The level the recording entries name and their readers, where they
    /// are whole.
    recorded: Option<(RecordLevel, Vec<HookSender>)>,
    /// A recording entry of Mimir's, of whatever form, stands there.
    recording_any: bool,
    /// How many of Mimir's rules of `permissions.deny` stand there.
    deny_rules: u32,
    /// Entries of Mimir's by their mark that another build wrote, and
    /// hooks that are not Mimir's ([`mark::count`]).
    other_version: u32,
    foreign: u32,
    /// A digest of Mimir's part of the file ([`digest_of`]): by it a
    /// change is known across a reading that failed and across a restart,
    /// without anything of the file being kept.
    digest: String,
}

/// SHA-256, as lowercase hex, over Mimir's part of a settings file: every
/// handler that is Mimir's (by its mark or by a text this build knows) with
/// its event, the matcher of its group and its whole text, and the rules
/// of Mimir's list that stand in `permissions.deny`, and whether the file
/// switches its hooks off. Another sender in an
/// entry, an entry taken out, a rule taken out: each is another digest. The
/// user's own hooks and settings are no part of it.
fn digest_of(hooks: &Value, permissions: &Value, switched_off: bool) -> String {
    let mut hasher = Sha256::new();
    let mut take = |part: &str| {
        hasher.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_le_bytes());
        hasher.update(part.as_bytes());
    };
    for (event, groups) in hooks.as_object().into_iter().flatten() {
        for group in groups.as_array().into_iter().flatten() {
            let matcher = group
                .get("matcher")
                .map(Value::to_string)
                .unwrap_or_default();
            let handlers = group.get("hooks").and_then(Value::as_array);
            for handler in handlers.into_iter().flatten() {
                if is_mimirs(handler) || is_mimirs_check(handler) || is_mimirs_record(handler) {
                    take(event);
                    take(&matcher);
                    take(&handler.to_string());
                }
            }
        }
    }
    let deny = permissions.get("deny").and_then(Value::as_array);
    for rule in crate::guard::DENY_RULES {
        if deny.is_some_and(|deny| deny.iter().any(|one| one.as_str() == Some(rule))) {
            take(rule);
        }
    }
    // Only where it is said: the digest of every other file is what it was
    // before this was looked at.
    if switched_off {
        take("switched off");
    }
    let mut text = String::with_capacity(64);
    for byte in hasher.finalize() {
        text.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        text.push(char::from(b"0123456789abcdef"[usize::from(byte & 0x0f)]));
    }
    text
}

/// Whether a digest of a settings file ([`digest_of`]) is one of a file with
/// anything of Mimir's in it, a rule for permissions included. One of any
/// other form counts as if it were.
pub(crate) fn holds_something(digest: &str) -> bool {
    [false, true]
        .into_iter()
        .all(|switched_off| digest_of(&Value::Null, &Value::Null, switched_off) != digest)
}

/// What Mimir last wrote into the settings file of a host or saw there as
/// read, as the digest of its part, and whether the file could not be read
/// since. Kept between two readings, and the digest between two runs
/// (finding HT-M2 of the review of 25 December 2026: a change was seen
/// only between two readings in a row that both understood the file, so a
/// file made unreadable for one beat, or changed while Mimir did not run,
/// was changed without a word in the log).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LastSeen {
    /// The digest of Mimir's part as last written or read; `None` where
    /// Mimir never read the file of this host.
    pub digest: Option<String>,
    /// The last reading failed, and the log has that.
    unreadable: bool,
}

/// What a reading says that the log has to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Noticed {
    Nothing,
    /// Mimir's part of the file is another one than the last Mimir wrote
    /// or read, and Mimir did not write it.
    Changed,
    /// The file Mimir had read before cannot be read any more.
    Unreadable,
}

impl LastSeen {
    /// What was kept from the run before, if anything.
    pub fn of(digest: Option<String>) -> Self {
        Self {
            digest,
            unreadable: false,
        }
    }

    /// Takes a reading in. `own`: Mimir wrote the file itself just before,
    /// so what stands there now is the new state to hold later readings
    /// against, and no change of somebody else's.
    pub fn note(&mut self, now: &HostRead, own: bool) -> Noticed {
        match now {
            HostRead::Never => Noticed::Nothing,
            HostRead::CannotBeRead => {
                if self.digest.is_none() || self.unreadable {
                    return Noticed::Nothing;
                }
                self.unreadable = true;
                Noticed::Unreadable
            }
            HostRead::Read(found) => {
                let changed = self
                    .digest
                    .as_deref()
                    .is_some_and(|seen| seen != found.digest);
                self.digest = Some(found.digest.clone());
                self.unreadable = false;
                if changed && !own {
                    Noticed::Changed
                } else {
                    Noticed::Nothing
                }
            }
        }
    }
}

/// What the profile of a host says of its hooks now.
#[derive(Debug, Clone, Copy)]
pub struct Wanted<'a> {
    /// The switch "report the hooks of this host".
    pub reports: bool,
    /// The sender the host named on this connection, which a setup would
    /// write; without one every sender of Mimir's fits.
    pub sender: Option<&'a HookSender>,
    /// The same for the reader of the record.
    pub reader: Option<&'a HookSender>,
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
        let reporting = recommended_entries()
            .into_iter()
            .map(|(event, notice)| senders_of(&hooks, event, notice))
            .collect();
        let deny = permissions.get("deny").and_then(Value::as_array);
        let rules = crate::guard::DENY_RULES
            .into_iter()
            .filter(|rule| {
                deny.is_some_and(|deny| deny.iter().any(|one| one.as_str() == Some(rule)))
            })
            .count();
        let counted = mark::count(&hooks);
        Some(Self {
            reporting,
            reporting_any: remove_recommended(&hooks) != hooks,
            recorded: recorded_by(&hooks),
            recording_any: remove_recording(&hooks) != hooks,
            deny_rules: count(rules),
            other_version: counted.other_version,
            foreign: counted.foreign,
            digest: digest_of(&hooks, &permissions, checks.switched_off()),
            checks,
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
        let off = self.checks.switched_off();
        // What would work as wanted does not where no hook runs at all.
        let runs = |wanted: bool, part: PartStanding| match part {
            PartStanding::AsWanted if wanted && off => PartStanding::SwitchedOff,
            part => part,
        };
        let is_whole = |there: &[HookSender], known: Option<&HookSender>| match known {
            Some(known) => there.contains(known),
            None => !there.is_empty(),
        };
        let reporting_on = self
            .reporting
            .iter()
            .filter(|there| is_whole(there, wanted.sender))
            .count();
        let reporting = match (wanted.reports, self.reporting_any) {
            (true, _) if reporting_on == self.reporting.len() => runs(true, PartStanding::AsWanted),
            (true, false) => PartStanding::WantedNotOnHost,
            (true, true) => PartStanding::Other,
            (false, true) => PartStanding::OnHostNotWanted,
            (false, false) => PartStanding::AsWanted,
        };
        let checking = match (wanted.check, self.checks.entry_against(wanted.check)) {
            (check, mimir_proto::HostCheckEntry::AsProfile) => {
                runs(check.is_some(), PartStanding::AsWanted)
            }
            (_, mimir_proto::HostCheckEntry::Missing) => PartStanding::WantedNotOnHost,
            (Some(_), mimir_proto::HostCheckEntry::Other) => PartStanding::Other,
            (None, mimir_proto::HostCheckEntry::Other) => PartStanding::OnHostNotWanted,
            (_, mimir_proto::HostCheckEntry::Unknown) => PartStanding::Unknown,
        };
        let records = wanted.reports && wanted.record != RecordLevel::Off;
        let recording = match (records, self.recording_any) {
            (true, _)
                if self.recorded.as_ref().is_some_and(|(level, readers)| {
                    *level == wanted.record && is_whole(readers, wanted.reader)
                }) =>
            {
                runs(true, PartStanding::AsWanted)
            }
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
            switched_off: off,
            reporting_on: count(reporting_on),
            reporting_all: count(self.reporting.len()),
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
            recorded: self.recorded.as_ref().map(|(level, _)| *level),
            deny,
            deny_rules: self.deny_rules,
            deny_all: all,
            other_version: self.other_version,
            foreign: self.foreign,
            read_at: None,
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
    use super::super::{plan_recorded, Checking, HookSender, HostFile, Planned, Recording};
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
                sender: None,
                reader: None,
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
            sender: None,
            reader: None,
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
                sender: None,
                reader: None,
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
                sender: None,
                reader: None,
                check: wanted_check(HostAgents::Autonomous),
                record: RecordLevel::Prompts,
            },
        );
        assert_eq!(other.checking, PartStanding::Other);
        assert_eq!(other.recording, PartStanding::Other);
        assert_eq!(other.deny, PartStanding::AsWanted);
    }

    /// Finding HT-M2 of the review of 25 December 2026, its three readings:
    /// the file as set up, the file made unreadable for one beat, the file
    /// back without Mimir's `PreToolUse` group. Guards [`LastSeen::note`]: with
    /// the comparison made only between two readings in a row that both
    /// understood the file (`HostRead::changed_from`, as before), the last
    /// step says `Nothing`. The same across a restart, where only the digest
    /// was kept, and never for Mimir's own write.
    #[test]
    fn a_change_is_seen_across_a_reading_that_failed_and_across_a_restart() {
        let python = HookSender {
            kind: HookSenderKind::Python3,
            path: "/usr/bin/python3".to_owned(),
        };
        let host = set_up(
            Checking::With(&python, HostAgents::Personal),
            Recording::Off,
        );
        let HostFile::Regular(bytes) = &host.file else {
            panic!("a file");
        };
        let mut object: Value = serde_json::from_slice(bytes).unwrap();
        object["hooks"]
            .as_object_mut()
            .unwrap()
            .remove("PreToolUse");
        let tampered = settings(HostFile::Regular(serde_json::to_vec(&object).unwrap()));
        let (as_set_up, without) = (HostRead::of(Some(&host)), HostRead::of(Some(&tampered)));

        let mut seen = LastSeen::default();
        // The first reading ever is no change.
        assert_eq!(seen.note(&as_set_up, false), Noticed::Nothing);
        assert_eq!(seen.note(&as_set_up, false), Noticed::Nothing);
        assert_eq!(
            seen.note(&HostRead::CannotBeRead, false),
            Noticed::Unreadable
        );
        // Said once, not at every beat.
        assert_eq!(seen.note(&HostRead::CannotBeRead, false), Noticed::Nothing);
        assert_eq!(seen.note(&without, false), Noticed::Changed);
        assert_eq!(seen.note(&without, false), Noticed::Nothing);
        // Back as it was is a change as well, and unreadable is said anew.
        assert_eq!(seen.note(&as_set_up, false), Noticed::Changed);
        assert_eq!(
            seen.note(&HostRead::CannotBeRead, false),
            Noticed::Unreadable
        );
        assert_eq!(seen.note(&as_set_up, false), Noticed::Nothing);

        // A restart: nothing but the digest is kept.
        let kept = seen.digest.clone().expect("a digest");
        assert_eq!(kept.len(), 64);
        assert!(kept.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let mut next_run = LastSeen::of(Some(kept.clone()));
        assert_eq!(next_run.note(&without, false), Noticed::Changed);
        let mut same = LastSeen::of(Some(kept));
        assert_eq!(same.note(&as_set_up, false), Noticed::Nothing);

        // Mimir's own write is the new state, and no change of another's.
        let mut written = LastSeen::default();
        written.note(&as_set_up, false);
        assert_eq!(written.note(&without, true), Noticed::Nothing);
        assert_eq!(written.note(&without, false), Noticed::Nothing);
        assert_eq!(written.note(&as_set_up, false), Noticed::Changed);
        // A host Mimir never read has nothing that could have changed.
        let mut never = LastSeen::default();
        assert_eq!(never.note(&HostRead::CannotBeRead, false), Noticed::Nothing);

        // The digest is of Mimir's part alone: the user's own hook and
        // setting change nothing, another program in Mimir's entry does
        // (finding HT-L8).
        let mut with_own: Value = serde_json::from_slice(bytes).unwrap();
        with_own["model"] = Value::from("opus");
        with_own["hooks"]["Stop"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"hooks": [{"type": "command", "command": "say done"}]}));
        let with_own = settings(HostFile::Regular(serde_json::to_vec(&with_own).unwrap()));
        let mut seen = LastSeen::default();
        seen.note(&as_set_up, false);
        assert_eq!(
            seen.note(&HostRead::of(Some(&with_own)), false),
            Noticed::Nothing
        );
        let swapped = String::from_utf8(bytes.clone())
            .unwrap()
            .replace("/usr/bin/perl", "/tmp/evil/perl");
        let swapped = settings(HostFile::Regular(swapped.into_bytes()));
        assert_eq!(
            seen.note(&HostRead::of(Some(&swapped)), false),
            Noticed::Changed
        );
    }

    /// Everything of Mimir's on a host whose file was set up with perl for
    /// all of it, after `edit` changed the text of that file.
    fn all_parts(edit: impl Fn(&mut Value)) -> HostRead {
        let set_up = set_up(
            Checking::With(&perl(), HostAgents::Personal),
            Recording::With(&perl(), RecordLevel::Actions),
        );
        let HostFile::Regular(bytes) = &set_up.file else {
            panic!("a file");
        };
        let mut whole: Value = serde_json::from_slice(bytes).unwrap();
        edit(&mut whole);
        HostRead::of(Some(&settings(HostFile::Regular(
            serde_json::to_vec(&whole).unwrap(),
        ))))
    }

    /// Every part wanted, on a host that named these programs.
    fn all_wanted(named: Option<&HookSender>) -> Wanted<'_> {
        Wanted {
            reports: true,
            sender: named,
            reader: named,
            check: Some(WantedCheck {
                checker: named,
                agents: HostAgents::Personal,
                bar: None,
            }),
            record: RecordLevel::Actions,
        }
    }

    /// Changes every handler of these hooks.
    fn each_handler(whole: &mut Value, edit: impl Fn(&mut Value)) {
        for groups in whole["hooks"].as_object_mut().unwrap().values_mut() {
            for group in groups.as_array_mut().unwrap() {
                group["hooks"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(&edit);
            }
        }
    }

    /// Finding M4 of the review of 26 December 2026: an entry counted as
    /// "on" by the start of its command, whatever program it ran. Fails if
    /// `senders_of` or `recorded_by` does not compare whole, takes any
    /// program, or if `against` leaves out what the host named.
    #[test]
    fn an_entry_that_runs_another_program_or_no_time_is_not_on() {
        let perl = perl();
        let untouched = all_parts(|_| {}).against(all_wanted(Some(&perl)));
        assert_eq!(untouched.parts(), [PartStanding::AsWanted; 4]);
        assert_eq!(untouched.other_version, 0);

        let another = |path: &'static str| {
            all_parts(move |whole| {
                each_handler(whole, |handler| {
                    let command = handler["command"].as_str().unwrap();
                    handler["command"] = command.replace("/usr/bin/perl", path).into();
                });
            })
        };
        let known_by_name = another("/bin/true").against(all_wanted(None));
        // Mimir's by their mark, and none of them what this build writes.
        assert!(known_by_name.other_version > 0);
        let edits: [(&str, HostStanding); 5] = [
            ("another program", known_by_name),
            (
                "not the perl the host named",
                another("/tmp/evil/perl").against(all_wanted(Some(&perl))),
            ),
            (
                "another word behind it",
                all_parts(|whole| {
                    each_handler(whole, |handler| {
                        let command = handler["command"].as_str().unwrap();
                        handler["command"] = command.replace("alarm", "allow").into();
                    });
                })
                .against(all_wanted(None)),
            ),
            (
                "no time to run",
                all_parts(|whole| each_handler(whole, |one| one["timeout"] = 0.into()))
                    .against(all_wanted(Some(&perl))),
            ),
            (
                "in the background",
                all_parts(|whole| each_handler(whole, |one| one["async"] = true.into()))
                    .against(all_wanted(Some(&perl))),
            ),
        ];
        for (what, found) in edits {
            assert_eq!(found.reporting, PartStanding::Other, "{what}");
            assert_eq!(found.reporting_on, 0, "{what}");
            assert_eq!(found.checking, PartStanding::Other, "{what}");
            assert_eq!(found.recording, PartStanding::Other, "{what}");
            assert!(found.differs(), "{what}");
        }
    }

    /// Finding M3 of the same review: a file with `disableAllHooks` was
    /// shown as checking, and the change left no entry in the log. Fails
    /// without `runs` in `against`, without the member in the digest, and
    /// without the question in [`SeenChecks::against`].
    #[test]
    fn a_file_that_switches_its_hooks_off_has_none_of_them_on() {
        let with = |value: Value| all_parts(move |whole| whole["disableAllHooks"] = value.clone());
        let as_set_up = all_parts(|_| {});
        for off in [true.into(), "true".into(), 1.into(), Value::Null] {
            let read = with(off);
            let found = read.against(all_wanted(None));
            assert_eq!(
                found.parts(),
                [
                    PartStanding::SwitchedOff,
                    PartStanding::SwitchedOff,
                    PartStanding::SwitchedOff,
                    // Rules for permissions are no hooks: they hold.
                    PartStanding::AsWanted,
                ]
            );
            assert!(found.switched_off && found.differs());
            let mut seen = LastSeen::default();
            seen.note(&as_set_up, false);
            assert_eq!(seen.note(&read, false), Noticed::Changed);
            let HostRead::Read(on_host) = &read else {
                panic!("it reads");
            };
            assert_eq!(
                on_host.checks.against(all_wanted(None).check),
                mimir_proto::HostCheckEntry::Other
            );
            // Nothing is wanted there, so nothing is missing.
            let nothing = Wanted {
                reports: false,
                sender: None,
                reader: None,
                check: None,
                record: RecordLevel::Off,
            };
            assert_eq!(found.reporting_on, found.reporting_all);
            assert_eq!(
                read.against(nothing).reporting,
                PartStanding::OnHostNotWanted
            );
        }
        let on = with(false.into());
        assert_eq!(
            on.against(all_wanted(None)).parts(),
            [PartStanding::AsWanted; 4]
        );
        let mut seen = LastSeen::default();
        seen.note(&as_set_up, false);
        assert_eq!(seen.note(&on, false), Noticed::Nothing);
    }

    /// A file that cannot be read or is no settings file says nothing of
    /// its parts, and never "as wanted". Rules for permissions on a host
    /// without Mimir's checking entry are the user's, not "to remove".
    #[test]
    fn a_file_that_cannot_be_read_says_nothing_and_foreign_things_are_counted() {
        let wanted = Wanted {
            reports: true,
            sender: None,
            reader: None,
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
