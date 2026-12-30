//! What the seals still vouch for beyond their entries, settled while the
//! vault is open (`docs/SPEC.md`, "Was der Nutzer am Zugang der KI ändert").
//!
//! A click that takes a right away while the vault is locked writes the
//! entry and cannot touch its seal (`super::at_click`). In the same run the
//! seals keep what is to be done at the next opening. If the run ends
//! first, the seal of before stands: it gives nothing as long as the entry
//! is gone or says less, but the old file, put back, would fit it. So at
//! the start and at every opening of the vault such seals are settled here
//! (the window asks for it, in the run that keeps the window).
//!
//! Nothing depends on this being called: until it is, the entry alone
//! decides, and it gives nothing or less. It only ends the time in which
//! putting an old file back would bring a right back.
//!
//! # What it does, and why none of it gives
//!
//! - **A seal without its entry goes** (a rule, a set, the switch of a pane,
//!   the developer mode, the mode of this machine's hook, a client). Dropping a seal gives nothing. Whoever deletes an
//!   entry from outside makes Mimir drop its seal with it: that takes a
//!   right the user gave, as deleting the file did already.
//! - **The seal of a developer mode whose entry says "off" goes** where it
//!   does not fit the entry: what it vouched for was on.
//! - **A lower level and a smaller choice of sets get the seal** of the
//!   entry they stand in for, if they are no more than what that seal kept
//!   ([`is_no_more`]). Only a seal that is there is replaced, never one
//!   added, so nothing planted can use the seals up, and what is sealed is
//!   never more than the user sealed.
//!
//! A set of approvals with one rule less is not among them: its seal keeps
//! no content to compare with. It allows nothing until the user confirms it
//! on the page "AI", once.
//!
//! The kinds whose seals stand for something while the entry is gone are
//! left alone: a level, a choice of sets, a pattern and a session kept
//! isolated all hold on by their seal, and that only takes.

use serde_json::Value;

use super::sets::PaneSetsValue;
use super::{
    live_value, DeveloperMode, Gate, LevelValue, DEVELOPER_KIND, PANE_LEVEL_KIND, RULE_KIND,
    SWITCH_KIND,
};
use crate::bar_sets::LOCAL_MODE_KIND;
use crate::client_keys::CLIENT_KIND;
use crate::presets::PRESET_KIND;
use crate::seal::Reading;
use crate::sets::{PANE_SETS_KIND, SET_KIND};
use crate::store::Store;

/// What the audit log calls it (`crate::audit::SEAL_ACTIONS`).
pub const SEALS_SETTLED: &str = "seals_settled";

/// The kinds whose seal says nothing once the entry is gone.
pub(super) const GONE_WITH_ENTRY: [&str; 7] = [
    RULE_KIND,
    SET_KIND,
    SWITCH_KIND,
    DEVELOPER_KIND,
    LOCAL_MODE_KIND,
    PRESET_KIND,
    CLIENT_KIND,
];

/// Whether an entry as it stands on the disk says no more than what its
/// seal was made over: the one comparison by which Mimir seals something it
/// read from a file. `false` for every kind but the two that can be
/// compared, and for an entry that is not exactly what Mimir writes.
///
/// - A level: the same session, and a level that is no higher.
/// - A choice of sets: the same session of the same making, and no set that
///   was not in it.
pub(super) fn is_no_more(kind: &str, entry: &Value, sealed: &Value) -> bool {
    match kind {
        PANE_LEVEL_KIND => {
            let (Some(now), Some(was)) = (strict_level(entry), strict_level(sealed)) else {
                return false;
            };
            now.profile == was.profile && now.session == was.session && now.highest <= was.highest
        }
        PANE_SETS_KIND => {
            let read = |value: &Value| serde_json::from_value::<PaneSetsValue>(value.clone()).ok();
            match (read(entry), read(sealed)) {
                (Some(now), Some(was)) => now.is_no_more_than(&was),
                _ => false,
            }
        }
        _ => false,
    }
}

/// The level an entry holds, if the entry is exactly what Mimir writes for
/// it: read strictly here, where the lenient reading of
/// [`LevelValue::read`] (a level that cannot be told is the lowest) would
/// seal a guess.
fn strict_level(value: &Value) -> Option<LevelValue> {
    let level = LevelValue::read(value)?;
    (serde_json::to_value(&level).ok().as_ref() == Some(value)).then_some(level)
}

/// Whether a value is a developer mode that is off.
fn says_off(value: &Value) -> bool {
    serde_json::from_value::<DeveloperMode>(value.clone()).is_ok_and(|mode| !mode.on)
}

impl Gate {
    /// The seals that still stand for an entry that is gone, or for a
    /// developer mode that says "off" by now: what [`Gate::settle_seals`]
    /// drops. Kind and id of each. Empty while the vault is not open.
    fn seals_to_drop(&self) -> Vec<(&'static str, String)> {
        let Some(store) = self.store() else {
            return Vec::new();
        };
        let Reading::Open(opened) = self.seals().reading() else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for kind in GONE_WITH_ENTRY {
            for id in opened.sealed_ids(kind) {
                let goes = match store.get::<Value>(kind, &id) {
                    Ok(None) => true,
                    Ok(Some(entry)) => match &entry.value {
                        None => true,
                        Some(value) => {
                            kind == DEVELOPER_KIND
                                && !opened.holds(kind, &id, value)
                                && says_off(value)
                        }
                    },
                    // What does not read is not known to be gone.
                    Err(_) => false,
                };
                if goes {
                    found.push((kind, id));
                }
            }
        }
        found
    }

    /// How many seals stand for an entry that is gone, right now, for the
    /// page "AI": more than none only while the vault did not take the
    /// write that drops them. Until it does, the old file put back would
    /// count again.
    pub fn seals_left(&self) -> usize {
        self.seals_to_drop().len()
    }

    /// Whether there is no room for one more seal ([`Seals::is_full`]), for
    /// the page "AI".
    ///
    /// [`Seals::is_full`]: crate::seal::Seals::is_full
    pub fn seals_full(&self) -> bool {
        self.seals().is_full()
    }

    /// Settles what the seals vouch for beyond their entries, see the
    /// description of this module. How many seals were dropped or made
    /// anew. Nothing while the vault is not open. Only the window calls
    /// this (at the start, and whenever the vault opened or locked): there
    /// is no tool for it.
    ///
    /// It may write the vault and the log, so it is for the thread that
    /// finishes the user's changes.
    pub fn settle_seals(&self) -> usize {
        // The vault opened or locked: whether each client on a connection
        // still counts is looked at with it.
        self.look_at_clients();
        // Before the seals of entries that are gone: a client the user removed
        // has its entry taken with the seal, whoever put it back.
        let _ = self.settle_clients();
        let Some(store) = self.store() else {
            return 0;
        };
        // Also without a vault: a yes breaks off there as well.
        self.settle_drafts(&store);
        if !matches!(self.seals().reading(), Reading::Open(_)) {
            return 0;
        }
        let settled = self.settle_entries(&store);
        self.settle_limits();
        if settled > 0 {
            // It holds whether the entry can be written or not.
            self.or_missing(self.note_user(SEALS_SETTLED));
        }
        settled
    }

    /// The seals of entries, in one step against a click in any window. A seal
    /// goes without the turn of all windows as well: that gives nothing. What
    /// gets one is read from a file, and another window may be writing less
    /// into it right now: not without that turn, and by the seals as the vault
    /// has them in it. Until the next time the entry holds alone.
    fn settle_entries(&self, store: &Store) -> usize {
        let _turn = self.kept_turn();
        let takes = self.state().takes;
        self.all_windows_unless_a_no(takes, |alone| {
            let seals = self.seals();
            // Reading them again already drops what the vault did not let go
            // before, and that is settled now as well.
            let waited = self.seals_to_drop();
            let Reading::Open(opened) = seals.read_again() else {
                return 0;
            };
            let gone = |(kind, id): &&(&'static str, String)| !opened.has_seal(kind, id);
            let mut settled = waited.iter().filter(gone).count();
            for (kind, id) in self.seals_to_drop() {
                if seals.unseal(kind, &id) {
                    settled += 1;
                }
            }
            if alone.is_none() {
                return settled;
            }
            // Once there is a register the level of a pane is in it, and its
            // notes are taken in after this.
            let lowered: &[&str] = if seals.limits_marked() {
                &[PANE_SETS_KIND]
            } else {
                &[PANE_LEVEL_KIND, PANE_SETS_KIND]
            };
            for kind in lowered {
                for (id, sealed) in opened.kept(kind) {
                    let Some(now) = live_value(store, kind, &id) else {
                        continue;
                    };
                    if now != sealed
                        && is_no_more(kind, &now, &sealed)
                        && self.seal_no(kind, &id, &now)
                    {
                        settled += 1;
                    }
                }
            }
            settled
        })
    }
}

#[cfg(test)]
mod no_more_tests;
