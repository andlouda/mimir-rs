//! The bar lists of the checking hook in the gate (`docs/SPEC.md`, "Was der
//! prüfende Hook auf einem Host tut"; [`crate::bar_sets`] has their form and
//! the one reading of them).
//!
//! # The other way round than a set of approvals
//!
//! A bar list only takes away. So putting a rule in is what the user can
//! always do: at the click, with the vault locked, with a log that keeps its
//! writers waiting ([`Gate::add_bar_rule`]). Taking a rule or a whole list
//! out is what gives: it waits for the vault, stands in the log first, is
//! made only from a list that carries its seal, and is not written if the
//! user took something away since ([`Gate::gives`]).
//!
//! # What nobody sealed
//!
//! A list without its seal holds, and so does what the seal of a changed or
//! removed one keeps. The page "AI" lists both with everything they say
//! ([`unconfirmed_bars`]). A rule put into such a list holds as well, and
//! seals nothing: the rest of the list is not the user's word.
//!
//! Only the window calls the functions that change anything here: there is
//! no tool for one, and there must never be one.

use std::sync::Arc;

use serde_json::Value;

use super::at_click::Click;
use super::named_list::under_its_seal;
use super::{live_value, Clicked, Gate, SealedKind, Unconfirmed, UserChange, Yes};
use crate::audit::AuditEntry;
use crate::bar_sets::{named_in_log, read_bar, rules_known_in, BarValue, BAR_KIND, MAX_BAR_LISTS};
use crate::seal::{Opened, Reading};
use crate::sets::{one_line, MAX_NAME};
use crate::store::Store;

/// The words of the log for what the user does with bar lists
/// (`crate::audit::BAR_ACTIONS`). Each entry says which list.
pub const BAR_SAVED: &str = "bar_list_saved";
pub const BAR_REMOVED: &str = "bar_list_removed";

/// How the seal of a bar list stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarStanding {
    /// It carries its seal, or there is no vault.
    Stands,
    /// Nobody sealed it as it is: it waits on the page "AI", and holds.
    Waits,
    /// The seals cannot be checked right now.
    Untold,
    /// It carries its seal and is no list Mimir can use (no name, no rule, too
    /// many): sealed by a version that did not look. It holds beside Mimir's
    /// own, and the user can only delete it.
    Unusable,
}

/// A bar list as the page "Hooks" shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedBar {
    pub id: String,
    /// Its name, or its id where the entry has none. Read from a file: data.
    pub name: String,
    /// The rules that hold where a profile names it ([`read_bar`]).
    pub rules: Vec<Vec<String>>,
    pub standing: BarStanding,
}

/// The name in an entry, whatever else it says.
pub(super) fn name_in(value: &Value, id: &str) -> String {
    let name = value.get("name").and_then(Value::as_str);
    match one_line(name.unwrap_or_default(), MAX_NAME) {
        name if name.is_empty() => id.to_owned(),
        name => name,
    }
}

/// The rules an entry says, each in its words, for the page to show: also
/// what is no rule, so that nothing is confirmed unseen.
fn rules_in(value: &Value) -> String {
    let Some(rules) = value.get("rules").and_then(Value::as_array) else {
        return String::new();
    };
    let rules: Vec<String> = rules
        .iter()
        .map(
            |rule| match serde_json::from_value::<Vec<String>>(rule.clone()) {
                Ok(words) => words.join(" "),
                Err(_) => rule.to_string(),
            },
        )
        .collect();
    rules.join(", ")
}

/// The bar lists nobody sealed as they are, and those whose seal stands while
/// their entry is gone or says something else, for the page "AI". Each with
/// everything it says; a changed one with what it said before as well.
pub(super) fn unconfirmed_bars(
    store: &Store,
    reading: &Reading,
    opened: &Opened,
) -> Vec<Unconfirmed> {
    let said = |id: &str, value: &Value| format!("{}: {}", name_in(value, id), rules_in(value));
    let entries = reading.entries(store, BAR_KIND).unwrap_or_default();
    let mut found: Vec<Unconfirmed> = entries
        .iter()
        .filter(|read| !read.counts())
        .map(|read| {
            let kind = if opened.has_seal(BAR_KIND, read.id()) {
                SealedKind::BarListRemoved
            } else {
                SealedKind::BarList
            };
            let value = read.shown_only();
            Unconfirmed::of(kind, read.id().to_owned(), said(read.id(), value), value)
                .compared(reading, BAR_KIND)
        })
        .collect();
    for (id, kept) in opened.kept(BAR_KIND) {
        if !entries.iter().any(|read| read.id() == id) {
            let what = said(&id, &kept);
            found.push(Unconfirmed::of(
                SealedKind::BarListRemoved,
                id,
                what,
                &Value::Null,
            ));
        }
    }
    found
}

impl Gate {
    /// The user's bar lists, by their names, with the rules that hold. One
    /// that was removed outside the window is among them while its seal
    /// stands. The one that comes with Mimir is not.
    pub fn bar_lists(&self) -> Vec<ListedBar> {
        let Some(store) = self.store() else {
            return Vec::new();
        };
        let seals = self.seals();
        let reading = seals.reading();
        let withheld = matches!(reading, Reading::Withheld(_));
        let standing = |counts: bool, value: &Value| match (withheld, counts) {
            (true, _) => BarStanding::Untold,
            (false, true) if BarValue::sound_in(value).is_none() => BarStanding::Unusable,
            (false, true) => BarStanding::Stands,
            (false, false) => BarStanding::Waits,
        };
        let mut known: Vec<(String, String, BarStanding)> = reading
            .entries(&store, BAR_KIND)
            .unwrap_or_default()
            .iter()
            .map(|read| {
                let name = name_in(read.shown_only(), read.id());
                let stands = standing(read.counts(), read.shown_only());
                (read.id().to_owned(), name, stands)
            })
            .collect();
        let kept = match &reading {
            Reading::Open(opened) => opened.kept(BAR_KIND),
            Reading::Withheld(_) => seals.remembered_of(BAR_KIND).unwrap_or_default(),
            Reading::Unsealed | Reading::Held(_) => Vec::new(),
        };
        for (id, value) in kept {
            if !known.iter().any(|(listed, ..)| *listed == id) {
                let name = name_in(&value, &id);
                known.push((id, name, standing(false, &value)));
            }
        }
        known.sort_by(|a, b| (&a.1, &a.0).cmp(&(&b.1, &b.0)));
        known
            .into_iter()
            .map(|(id, name, standing)| ListedBar {
                rules: read_bar(&store, &seals, Some(&id)),
                id,
                name,
                standing,
            })
            .collect()
    }

    /// Makes a bar list of this name, a copy of the one that comes with
    /// Mimir. Its id; `None` if the name is none, there are
    /// [`MAX_BAR_LISTS`], or it could not be kept or logged.
    ///
    /// It gives nothing: no profile names it yet, and one that does bars
    /// what it barred before. So it can be made while the vault is locked,
    /// and gets its seal at the next opening in this run.
    pub fn add_bar_list(&self, name: &str) -> Option<String> {
        let list = BarValue::named(name)?;
        let store = self.store()?;
        if self.bar_lists().len() >= MAX_BAR_LISTS {
            return None;
        }
        let id = Store::new_id().ok()?;
        if !self.note_bar(BAR_SAVED, &id) {
            return None;
        }
        store.put(BAR_KIND, &id, &list).ok()?;
        let _ = self.sealed_now_or_at_opening(&store, BAR_KIND, &id, &list);
        Some(id)
    }

    /// Puts a rule into a bar list. Done at the click, whatever the vault or
    /// the log says ([`Gate::begin`]): it only takes away. `true` if this
    /// put it there.
    pub fn add_bar_rule(&self, list: &str, rule: &[String]) -> bool {
        self.finish(self.begin(UserChange::BarRuleAdded {
            list: list.to_owned(),
            rule: rule.to_vec(),
        }))
    }

    /// The click of [`Gate::add_bar_rule`]: the entry is written with the
    /// rule in it, and gets its seal by the rule of the window's writes, so
    /// only if what it held before carried its own; else the seal that
    /// stands stays as it is (`crate::seal`, `decide`). Called by
    /// [`Gate::begin`], with the turn at the disk.
    pub(super) fn lengthen_bar(
        &self,
        store: &Arc<Store>,
        id: &str,
        rule: &[String],
        click: &mut Click,
    ) {
        let stored = live_value(store, BAR_KIND, id);
        let read = stored
            .as_ref()
            .and_then(|value| serde_json::from_value::<BarValue>(value.clone()).ok())
            .filter(BarValue::is_sound);
        let Some(mut list) = read else {
            click.failed = true;
            return;
        };
        let there = list.rules.iter().any(|known| known == rule);
        if !there {
            list.rules.push(rule.to_vec());
        }
        // Said to no register either: what the window calls refused must not
        // hold there.
        if !list.is_sound() {
            click.failed = true;
            return;
        }
        self.restrict_bar(id, list.name.clone(), rule);
        if there {
            return;
        }
        let _ = self.lower_entry(store, BAR_KIND, id, stored.as_ref(), &list, true, click);
    }

    /// The log for a rule the click put into a bar list.
    pub(super) fn finish_bar_rule_added(&self, id: &str, click: &Click) -> bool {
        if click.lowered {
            self.or_missing(self.note_bar(BAR_SAVED, id));
        }
        click.lowered && !click.failed
    }

    /// Takes a rule out of a bar list, which gives. `false`, and nothing
    /// written, while the vault has to be opened first, for a list that does
    /// not carry its seal, for the last rule, and if the log does not take
    /// it. One that only a register still holds goes the same way.
    pub fn remove_bar_rule(&self, clicked: Clicked, id: &str, rule: &[String]) -> bool {
        self.change_bar(clicked, id, Some(rule), |list| {
            let before = list.rules.len();
            list.rules.retain(|known| known != rule);
            list.rules.len() < before
        })
    }

    /// Gives a bar list another name; `false` as for
    /// [`Gate::remove_bar_rule`].
    pub fn name_bar_list(&self, clicked: Clicked, id: &str, name: &str) -> bool {
        self.change_bar(clicked, id, None, |list| {
            let name = one_line(name, MAX_NAME);
            let other = name != list.name;
            list.name = name;
            other
        })
    }

    /// Removes a bar list that carries its seal. A profile that names it has
    /// the one that comes with Mimir from then on. That gives, so not while
    /// the vault has to be opened first, nor without its entry in the log, nor
    /// for a list that was changed outside the window: that one is confirmed
    /// or put back on the page "AI" first, where the user sees what was
    /// sealed (finding M2 of the review of 25 December 2026). One that carries
    /// its seal and is no list goes as well: it is all that can be done with it
    /// ([`BarStanding::Unusable`]).
    pub fn remove_bar_list(&self, clicked: Clicked, id: &str) -> bool {
        if self.rights_wait_for_vault() {
            return false;
        }
        let Some(store) = self.store() else {
            return false;
        };
        let says = || under_its_seal(&store, &self.seals().reading(), id);
        let Some(list) = says() else {
            return false;
        };
        if !self.note_bar(BAR_REMOVED, id) {
            return false;
        }
        // The entry first: what stays behind if that or the next step fails is
        // the seal, and what it keeps bars on. The other way round a failed
        // write left an entry nobody vouches for as all there was of the list.
        // The register last, which bars until then, also where the run breaks
        // off; one that cannot be lifted has the whole list again.
        let remove = |yes: Yes<'_>| {
            let gone = says().as_ref() == Some(&list)
                && self.end_yes(yes, &store, BAR_KIND, id)
                && self.seals().unseal(BAR_KIND, id);
            if !gone || self.lift_bar_list(id, yes) {
                return gone;
            }
            for rule in rules_known_in(&list) {
                self.restrict_bar(id, name_in(&list, id), &rule);
            }
            false
        };
        self.gives_whole(clicked.seen, remove)
    }

    /// Changes a bar list that carries its seal the way `change` says, and
    /// seals what comes of it. If one of the two cannot be, the entry and its
    /// seal stay as they were ([`Gate::put_yes`]). `gone`: the rule that leaves
    /// the list, also where only a register has it still.
    fn change_bar(
        &self,
        clicked: Clicked,
        id: &str,
        gone: Option<&[String]>,
        change: impl FnOnce(&mut BarValue) -> bool,
    ) -> bool {
        if self.rights_wait_for_vault() {
            return false;
        }
        let Some(store) = self.store() else {
            return false;
        };
        let read = match self.seals().reading().entry(&store, BAR_KIND, id) {
            Ok(Some(read)) => read,
            _ => return false,
        };
        let Some(mut list) = read.counted_as::<BarValue>().filter(BarValue::is_sound) else {
            return false;
        };
        let changed = change(&mut list) || gone.is_some_and(|rule| self.register_bars(id, rule));
        if !changed || !list.is_sound() || !self.note_bar(BAR_SAVED, id) {
            return false;
        }
        // The register last: it bars on by itself until then, also where the run
        // breaks off, and the page offers the rule once more.
        let write = |yes: Yes<'_>| {
            let is_the_same = |from: &Value| self.still_says(&store, BAR_KIND, id, from);
            if !read.counted().is_some_and(is_the_same) {
                return false;
            }
            if !self.put_yes(yes, &store, BAR_KIND, id, &list) {
                return false;
            }
            let Some(rule) = gone.filter(|rule| !self.lift_bar(id, rule, yes)) else {
                return true;
            };
            self.restrict_bar(id, list.name.clone(), rule);
            false
        };
        self.gives_whole(clicked.seen, write)
    }

    /// Writes an entry of the user's about a bar list. `false` if the log
    /// does not take it.
    fn note_bar(&self, action: &'static str, list: &str) -> bool {
        let entry = AuditEntry {
            pane: None,
            allowed_by: Some(named_in_log(list)),
            ..self.pane_entry(0, action)
        };
        self.is_logged(self.audit.record(&entry))
    }
}
