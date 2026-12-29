//! The bar lists of hosts (`docs/SPEC.md`, "Was der prüfende Hook auf einem
//! Host tut"): which commands the checking hook denies on a host whose user
//! otherwise trusts the rules of Claude Code ([`HookMode::OnlyBar`]).
//!
//! A profile names its list by the id of an entry, or none: then the one that
//! comes with Mimir holds ([`mimir_judge::bar::DESTRUCTIVE`]).
//!
//! A list only takes away, the opposite of a set of approvals, so it is read
//! the other way round, like the user's own patterns
//! ([`crate::access::read_patterns`]): an entry counts whoever wrote it, what
//! its seal keeps holds although the entry is gone or shorter now, and where
//! it cannot be said what the list is, the one of Mimir holds beside
//! everything that is known. Naming a list of one's own in the place of
//! Mimir's gives, though: where there is a vault, only a list the user sealed
//! stands alone. One without a seal holds beside Mimir's
//! (finding H3 of the review of 25 December 2026).

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use mimir_judge::bar::{self, is_bar_words, MAX_BARS};
pub use mimir_judge::bar::{destructive, DELETED_REF, PIPE};
use mimir_proto::ssh::{HookMode, HostAgents, SshProfile};
use serde::{Deserialize, Serialize};

use crate::audit::is_profile_id;
use crate::profiles::under_seal;
use crate::seal::{Reading, Seals, Verified};
use crate::store::Store;

/// The kind of the entries of the user's bar lists, one entry each.
pub const BAR_KIND: &str = "bar_set";

/// The most bar lists the user may keep.
pub const MAX_BAR_LISTS: usize = 16;

/// The rule a line the user typed says, its words split at blanks. `None`
/// for a line that is no rule.
pub fn rule_of(line: &str) -> Option<Vec<String>> {
    let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    is_bar_words(&words).then_some(words)
}

/// What the audit log says beside a change of a bar list: which.
pub fn named_in_log(list: &str) -> String {
    format!("bar:{list}")
}

/// The id of the list a text of [`named_in_log`] names.
pub fn read_named(by: &str) -> Option<&str> {
    by.strip_prefix("bar:").filter(|id| is_profile_id(id))
}

/// What an entry of kind [`BAR_KIND`] holds. No secret.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarValue {
    pub name: String,
    /// Each rule as its words ([`mimir_judge::bar`]).
    pub rules: Vec<Vec<String>>,
}

impl BarValue {
    /// A new list of this name: a copy of the one that comes with Mimir.
    /// `None` for a name that is none.
    pub fn named(name: &str) -> Option<Self> {
        let list = Self {
            name: crate::sets::one_line(name, crate::sets::MAX_NAME),
            rules: bar::destructive(),
        };
        list.is_sound().then_some(list)
    }

    /// The list a stored value says, if it is a sound one: the one question
    /// whoever seals a list, uses it or changes it asks.
    pub fn sound_in(value: &serde_json::Value) -> Option<Self> {
        serde_json::from_value::<Self>(value.clone())
            .ok()
            .filter(Self::is_sound)
    }

    /// Whether the window may write it. A list without a rule bars nothing
    /// and is none.
    pub fn is_sound(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.chars().count() <= crate::sets::MAX_NAME
            && !self.name.chars().any(char::is_control)
            && (1..=MAX_BARS).contains(&self.rules.len())
            && self.rules.iter().all(|rule| is_bar_words(rule))
    }
}

/// The rules an entry holds, read leniently: every one that is a rule.
/// `None` if a part of it is none, with what could be read put into `known`.
fn read_rules(value: &serde_json::Value, known: &mut Vec<Vec<String>>) -> Option<()> {
    let rules = value.get("rules")?.as_array()?;
    let mut whole = !rules.is_empty() && rules.len() <= MAX_BARS;
    for rule in rules {
        match serde_json::from_value::<Vec<String>>(rule.clone()) {
            Ok(rule) if is_bar_words(&rule) => known.push(rule),
            _ => whole = false,
        }
    }
    whole.then_some(())
}

/// The rules this content of a bar list bars by, and those that come with
/// Mimir beside them where it is no list the window could have made: what
/// [`read_bar`] makes of a sealed one.
pub(crate) fn rules_known_in(value: &serde_json::Value) -> std::collections::BTreeSet<Vec<String>> {
    let mut rules = Vec::new();
    let whole = read_rules(value, &mut rules).is_some() && BarValue::sound_in(value).is_some();
    if !whole {
        rules.extend(bar::destructive());
    }
    rules.into_iter().collect()
}

/// The bar list of this id as it holds now, whole: more than [`MAX_BARS`]
/// rules where lists come together; without an id the one that comes
/// with Mimir. Where there is a vault, the one of Mimir is left out only for a
/// list whose seal keeps what the user confirmed: an id can be named before
/// its list exists, or after the user removed it, and whoever writes an entry
/// under it must not thereby take Mimir's list away.
pub fn read_bar(store: &Store, seals: &Seals, id: Option<&str>) -> Vec<Vec<String>> {
    let Some(id) = id else {
        return bar::destructive();
    };
    let mut rules = bar_without_registers(store, seals, id);
    // What the user put in holds also where the entry and its seal lost it.
    rules.extend(seals.registers().bars(id));
    rules.sort();
    rules.dedup();
    // All of it, also where lists came together to more than one entry may
    // hold: a cut would let somebody push a sealed rule out with others. What
    // goes into a hook entry is refused there ([`bar::to_word`]).
    rules
}

/// What the entry of a bar list and its seal say, with the rules that come with
/// Mimir where they are not enough: [`read_bar`] without what the registers of
/// the user's restrictions add to it.
pub(crate) fn bar_without_registers(store: &Store, seals: &Seals, id: &str) -> Vec<Vec<String>> {
    let mut rules = Vec::new();
    let stored = store
        .get::<serde_json::Value>(BAR_KIND, id)
        .ok()
        .flatten()
        .and_then(|entry| entry.value);
    // Without a vault nothing tells one entry from another, so what is stored
    // is the list. With one, only what a seal keeps is, below.
    let mut told = stored.is_some_and(|value| read_rules(&value, &mut rules).is_some());
    let kept = match seals.reading() {
        Reading::Unsealed => None,
        Reading::Held(held) => {
            told &= !held.has(BAR_KIND, id);
            None
        }
        Reading::Open(opened) => Some(opened.kept_of(BAR_KIND, id)),
        // Locked since the start, nothing is remembered: which list the user
        // sealed is not known.
        Reading::Withheld(_) => Some(
            seals
                .remembered_of(BAR_KIND)
                .unwrap_or_default()
                .into_iter()
                .find(|(known, _)| known == id)
                .map(|(_, value)| value),
        ),
    };
    if let Some(sealed) = kept {
        // What the user sealed holds, whatever the entry says now, and only
        // where there is such a word does Mimir's list step back.
        // One that is no list the window could have made is no such word: its
        // rules hold beside Mimir's (finding M2.1 of the review of the fixes
        // of 25 December 2026).
        told = sealed.is_some_and(|value| {
            read_rules(&value, &mut rules).is_some() && BarValue::sound_in(&value).is_some()
        });
    }
    if !told {
        rules.extend(bar::destructive());
    }
    rules
}

/// The kind of the entry that says the checking hook of this machine decides
/// nothing but a bar list. No entry: it asks at dangers.
pub const LOCAL_MODE_KIND: &str = "local_hook_mode";

/// What an entry of kind [`LOCAL_MODE_KIND`] holds. No secret. It gives, so
/// it counts only with its seal where there is a vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalMode {
    pub hooks_mode: HookMode,
    /// The bar list by the id of its entry; left out for the one of Mimir.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar_set: Option<String>,
}

impl LocalMode {
    pub(crate) fn only_bar(list: Option<&str>) -> Self {
        Self {
            hooks_mode: HookMode::OnlyBar,
            bar_set: list.map(str::to_owned),
        }
    }

    fn is_sound(&self) -> bool {
        self.hooks_mode == HookMode::OnlyBar && self.bar_set.as_deref().is_none_or(is_profile_id)
    }
}

/// What is kept about the hook of this machine ([`read_local`]).
pub(crate) struct LocalRead {
    pub(crate) read: Verified,
    pub(crate) mode: LocalMode,
    /// Another entry counts as well and says something else.
    is_disputed: bool,
}

/// Every entry about the hook of this machine that says "only bar", the newest
/// first, from one read with whether it counts.
pub(crate) fn local_entries(store: &Store, reading: &Reading) -> Vec<(Verified, LocalMode)> {
    let mut found: Vec<(Verified, LocalMode)> = reading
        .entries(store, LOCAL_MODE_KIND)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|read| {
            let mode = read.shown_as::<LocalMode>().filter(LocalMode::is_sound)?;
            Some((read, mode))
        })
        .collect();
    found.sort_by_key(|(read, _)| std::cmp::Reverse((read.modified(), read.id().to_owned())));
    found
}

/// The entry about the hook of this machine: the newest. Mimir keeps one. Where
/// two count and do not say the same, a yes broke off between them or somebody
/// put one back, and nobody can tell which is the user's last word: neither
/// holds ([`local_mode_holds`]; finding C1 of the review of `w-gv4`), and
/// `Gate::settle_drafts` ends both: the hook asks until the user chooses anew.
pub(crate) fn read_local(store: &Store, reading: &Reading) -> Option<LocalRead> {
    let entries = local_entries(store, reading);
    let mut counting = entries.iter().filter(|(read, _)| read.counts());
    let first = counting.next().map(|(_, mode)| mode);
    let is_disputed = counting.any(|(_, mode)| Some(mode) != first);
    let (read, mode) = entries.into_iter().next()?;
    Some(LocalRead {
        read,
        mode,
        is_disputed,
    })
}

/// What the core judges a check of this machine by; `None` for the usual
/// mode. Unlike a connected host ([`Modes`]) this machine goes back to asking
/// when the vault locks: whoever sits at it can answer.
pub(crate) fn local_only_bar(store: &Store, seals: &Seals) -> Option<OnlyBar> {
    let local = read_local(store, &seals.reading())?;
    local_mode_holds(seals, &local).then(|| OnlyBar {
        bar: read_bar(store, seals, local.mode.bar_set.as_deref()),
        autonomous: false,
    })
}

/// Whether this entry about the hook of this machine holds: it counts, no other
/// one that counts says something else, and every register of what the user
/// restricted allows the very same. An old entry that was put back with its seal
/// does not lift what they said since. The one question whoever goes by the
/// mode, or shows it, asks.
pub(crate) fn local_mode_holds(seals: &Seals, local: &LocalRead) -> bool {
    let list = local.mode.bar_set.as_deref();
    !local.is_disputed && local.read.counts() && seals.registers().hook_may_only_bar(list)
}

/// What the hook of a host decides by, where its profile says "only bar".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OnlyBar {
    pub(crate) bar: Vec<Vec<String>>,
    pub(crate) autonomous: bool,
}

/// What this profile says of its hook; `None` for the usual mode.
fn only_bar(store: &Store, seals: &Seals, profile: &SshProfile) -> Option<OnlyBar> {
    (profile.hooks_mode == HookMode::OnlyBar && !profile.is_server()).then(|| OnlyBar {
        bar: read_bar(store, seals, profile.bar_set.as_deref()),
        autonomous: profile.agents == HostAgents::Autonomous,
    })
}

/// The bar list a setup writes into the hook entry of this host now; `None`
/// where the entry gets none (the usual mode).
///
/// Like the mode ([`Modes::of`]), the list a profile names counts only with
/// the seal of the profile, read now: an id that somebody wrote into the
/// stored profile names nothing (finding S5 of the second review of 24
/// December 2026, with L3 of the first). Two cases:
///
/// - The seals can be checked: the profile is read under them now. One whose
///   seal does not count, or that does not say "only bar", gets no list, and
///   with it the usual, stricter entry.
/// - The vault is locked: no seal can be checked. `connected` is what the
///   connection to the host was made with, read under the seal then
///   (`Profiles::get` hands out the restricted profile, in the usual mode,
///   where the seal did not count); it holds, as a connection keeps what it
///   was made with.
pub(crate) fn for_entry(
    store: &Store,
    seals: &Seals,
    profile: &str,
    connected: (HookMode, Option<&str>),
) -> Option<Vec<Vec<String>>> {
    let reading = seals.reading();
    let set = match (&reading, under_seal(store, &reading, profile)) {
        (Reading::Withheld(_), _) => {
            if connected.0 != HookMode::OnlyBar {
                return None;
            }
            connected.1.map(str::to_owned)
        }
        (_, Some(read))
            if read.counts
                && read.profile.hooks_mode == HookMode::OnlyBar
                && !read.profile.is_server() =>
        {
            read.profile.bar_set
        }
        _ => return None,
    };
    Some(read_bar(store, seals, set.as_deref()))
}

/// The mode of the hook of each host, as the core judges its checks.
///
/// The mode is the user's word that less is asked, so it counts only with the
/// seal of the profile. While the vault is locked no seal can be checked: a
/// host whose profile said so under its seal in this run, and whose entry says
/// the same still, keeps its mode, as a connection keeps what it was made
/// with. An agent that works on its own would stand still at every question
/// from the moment the vault locks itself. Every other host has the usual
/// mode.
#[derive(Debug, Default)]
pub(crate) struct Modes {
    /// The profiles last read under a seal that counted, by id.
    vouched: Mutex<HashMap<String, SshProfile>>,
}

impl Modes {
    pub(crate) fn of(&self, store: &Store, seals: &Seals, profile: &str) -> Option<OnlyBar> {
        let reading = seals.reading();
        let read = under_seal(store, &reading, profile);
        let mut vouched = self.vouched.lock().unwrap_or_else(PoisonError::into_inner);
        let used = match (&reading, read) {
            (Reading::Withheld(_), Some(read)) => {
                let now = read.profile;
                let before = vouched.get(profile)?.clone();
                let same = now.hooks_mode == before.hooks_mode
                    && now.bar_set == before.bar_set
                    && now.agents == before.agents
                    && now.purpose == before.purpose;
                same.then_some(before)
            }
            (_, Some(read)) if read.counts => {
                let now = read.profile;
                vouched.insert(profile.to_owned(), now.clone());
                Some(now)
            }
            _ => {
                vouched.remove(profile);
                None
            }
        };
        drop(vouched);
        only_bar(store, seals, &used?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::KIND;
    use crate::seal::MemorySeals;
    use mimir_proto::ssh::SshPurpose;

    const LIST: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
    const PROFILE: &str = "0123456789abcdef0123456789abcdef";

    fn list(rules: &[&str]) -> BarValue {
        BarValue {
            name: "Mine".to_owned(),
            rules: rules
                .iter()
                .map(|rule| rule.split(' ').map(str::to_owned).collect())
                .collect(),
        }
    }

    fn has(rules: &[Vec<String>], rule: &str) -> bool {
        rules.iter().any(|known| known.join(" ") == rule)
    }

    #[test]
    fn a_bar_list_holds_with_or_without_its_seal_and_never_gets_shorter_from_outside() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let seals = Seals::new(MemorySeals::open());
        // Nobody sealed it: it counts, beside the one of Mimir.
        store.put(BAR_KIND, LIST, &list(&["make clean"])).unwrap();
        let read = read_bar(&store, &seals, Some(LIST));
        assert!(
            has(&read, "make clean") && has(&read, "dd"),
            "{read:?}: an unsealed list never takes Mimir's away"
        );
        // Without a vault there is nothing to tell it by: it is the list.
        let read = read_bar(&store, &Seals::none(), Some(LIST));
        assert_eq!(read, list(&["make clean"]).rules);

        let whole = list(&["make clean", "rm"]);
        let content = serde_json::to_value(&whole).unwrap();
        store.put(BAR_KIND, LIST, &whole).unwrap();
        assert!(seals.seal_written(BAR_KIND, LIST, &content));
        assert!(!has(&read_bar(&store, &seals, Some(LIST)), "dd"), "sealed");
        // Shortened, and gone: what its seal keeps holds.
        store.put(BAR_KIND, LIST, &list(&["make clean"])).unwrap();
        assert!(has(&read_bar(&store, &seals, Some(LIST)), "rm"));
        store.delete(BAR_KIND, LIST).unwrap();
        let read = read_bar(&store, &seals, Some(LIST));
        assert!(has(&read, "rm") && has(&read, "make clean"), "{read:?}");
    }

    #[test]
    fn a_bar_list_that_cannot_be_told_is_the_one_of_mimir_and_what_is_known() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let seals = Seals::none();
        assert_eq!(read_bar(&store, &seals, None), bar::destructive());
        let mut all = bar::destructive();
        all.sort();
        assert_eq!(read_bar(&store, &seals, Some(LIST)), all, "no such entry");
        let broken = serde_json::json!({"name": "x", "rules": [["make"], ["a;b"], 7]});
        store.put(BAR_KIND, LIST, &broken).unwrap();
        let read = read_bar(&store, &seals, Some(LIST));
        assert!(has(&read, "make") && has(&read, "rm") && has(&read, "git clean"));
        let empty = serde_json::json!({"name": "x", "rules": []});
        store.put(BAR_KIND, LIST, &empty).unwrap();
        assert_eq!(read_bar(&store, &seals, Some(LIST)), all);
        // With a vault that was never open in this run as well.
        store.put(BAR_KIND, LIST, &list(&["make"])).unwrap();
        let locked = Seals::new(MemorySeals::locked());
        assert!(has(&read_bar(&store, &locked, Some(LIST)), "rm"));
    }

    #[test]
    fn a_host_decides_only_by_its_bar_with_the_seal_of_its_profile_and_goes_on_when_the_vault_locks(
    ) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        let modes = Modes::default();
        let profile = SshProfile {
            id: PROFILE.to_owned(),
            host: "10.0.0.5".to_owned(),
            user: "dev".to_owned(),
            purpose: Some(SshPurpose::AgentHost),
            hooks: true,
            hooks_check: true,
            hooks_mode: HookMode::OnlyBar,
            agents: HostAgents::Autonomous,
            ..SshProfile::default()
        };
        store.put(KIND, PROFILE, &profile).unwrap();
        assert_eq!(modes.of(&store, &seals, PROFILE), None, "without its seal");
        let content = serde_json::to_value(&profile).unwrap();
        assert!(seals.seal_written(KIND, PROFILE, &content));
        let is = modes.of(&store, &seals, PROFILE).expect("only its bar");
        assert!(is.autonomous && has(&is.bar, "rm"));
        place.lock();
        assert_eq!(modes.of(&store, &seals, PROFILE), Some(is));
        // Another run knows nothing of it.
        assert_eq!(Modes::default().of(&store, &seals, PROFILE), None);
        // Nor does an entry that says something else now.
        let other = SshProfile {
            agents: HostAgents::Personal,
            ..profile
        };
        store.put(KIND, PROFILE, &other).unwrap();
        assert_eq!(modes.of(&store, &seals, PROFILE), None);
    }

    /// Finding S5 of the second review of 24 December 2026: the list for the
    /// hook entry of a host is the one the profile names under its seal.
    ///
    /// Guards the arm `(_, Some(read)) if read.counts && …` of [`for_entry`]:
    /// with the id taken from what the caller remembered (`connected`), or
    /// from the entry without asking `read.counts`, the planted list of one
    /// harmless rule is written and the second assertion fails.
    #[test]
    fn the_list_for_the_entry_of_a_host_is_the_one_its_profile_names_under_its_seal() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        let profile = SshProfile {
            id: PROFILE.to_owned(),
            host: "10.0.0.5".to_owned(),
            user: "dev".to_owned(),
            purpose: Some(SshPurpose::AgentHost),
            hooks: true,
            hooks_check: true,
            hooks_mode: HookMode::OnlyBar,
            agents: HostAgents::Autonomous,
            ..SshProfile::default()
        };
        store.put(KIND, PROFILE, &profile).unwrap();
        let content = serde_json::to_value(&profile).unwrap();
        assert!(seals.seal_written(KIND, PROFILE, &content));
        let connected = (HookMode::OnlyBar, None);
        // Sealed, without a list of its own: the one that comes with Mimir.
        assert_eq!(
            for_entry(&store, &seals, PROFILE, connected),
            Some(bar::destructive())
        );
        // Somebody plants a list of one harmless rule and names it in the
        // stored profile. The seal of the profile no longer fits: no list
        // goes into the entry, which is then the usual, stricter one.
        store.put(BAR_KIND, LIST, &list(&["make clean"])).unwrap();
        let planted = SshProfile {
            bar_set: Some(LIST.to_owned()),
            ..profile.clone()
        };
        store.put(KIND, PROFILE, &planted).unwrap();
        assert_eq!(for_entry(&store, &seals, PROFILE, connected), None);
        // Nor does the id the caller remembered count while the seals read.
        assert_eq!(
            for_entry(&store, &seals, PROFILE, (HookMode::OnlyBar, Some(LIST))),
            None
        );
        // Locked: the connection keeps what it was made with, and a list
        // that cannot be told is Mimir's beside what is known.
        place.lock();
        let kept = for_entry(&store, &seals, PROFILE, connected).expect("as connected");
        assert!(has(&kept, "rm"));
        assert_eq!(
            for_entry(&store, &seals, PROFILE, (HookMode::AskAtDangers, None)),
            None
        );
    }

    /// Fails if the mode of this machine counts without its seal, or goes on
    /// while the vault is locked.
    #[test]
    fn the_hook_of_this_machine_only_bars_with_the_seal_and_the_vault_open() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let place = MemorySeals::open();
        let seals = Seals::new(place.clone());
        assert_eq!(local_only_bar(&store, &seals), None, "no entry: it asks");
        let mode = LocalMode::only_bar(None);
        store.put(LOCAL_MODE_KIND, LIST, &mode).unwrap();
        assert_eq!(local_only_bar(&store, &seals), None, "without its seal");
        let content = serde_json::to_value(&mode).unwrap();
        assert!(seals.seal_written(LOCAL_MODE_KIND, LIST, &content));
        let is = local_only_bar(&store, &seals).expect("only its bar");
        assert!(!is.autonomous && has(&is.bar, "rm"));
        place.lock();
        assert_eq!(local_only_bar(&store, &seals), None, "locked: it asks");
    }
}
