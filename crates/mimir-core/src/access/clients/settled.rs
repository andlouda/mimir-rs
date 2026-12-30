//! What the user took from clients while the vault was locked, settled once it
//! is open (`docs/SPEC.md`, "Schlüssel je KI-Client";
//! [`crate::seal::beside::clients`] keeps it until then).
//!
//! The seal of a removed client goes, and a lowered one gets a seal over what
//! it has now. None of it gives: a client is sealed anew only where its seal
//! was made over the very same entry with a higher level. A lowered one whose
//! entry fits no seal loses its seal, and has to be made anew.

use std::collections::BTreeSet;

use mimir_proto::control::Level;
use serde_json::Value;

use crate::access::{Clicked, Gate, VoidReason, Widening};
use crate::client_keys::{ClientValue, CLIENT_KIND};
use crate::seal::beside::clients::{ClientNo, ClientNos, InTurn};
use crate::seal::{Opened, Reading};
use crate::store::{Store, StoreError};

/// The word of the log for the user having looked at the list.
const CLIENTS_CHECKED: &str = "ai_clients_checked";

/// The level the seal of this entry was made over, if it was made over this
/// entry with the level it has or a higher one.
fn sealed_level(opened: &Opened, id: &str, entry: &Value) -> Option<Level> {
    let value: ClientValue = serde_json::from_value(entry.clone()).ok()?;
    if !value.is_sound() {
        return None;
    }
    Level::ALL
        .into_iter()
        .filter(|level| *level >= value.highest)
        .find(|level| {
            let mut was = value.clone();
            was.highest = *level;
            serde_json::to_value(was).is_ok_and(|was| opened.holds(CLIENT_KIND, id, &was))
        })
}

/// Whether the seal of this client stands over a level that is no higher than
/// `lower`: told by its entry, which has to fit the seal as it is. `None` if
/// the entry cannot be opened right now (its rights, too many open files): that
/// says nothing of it, and a seal that goes is gone for good (finding L9 of the
/// review of `9e941716`).
fn sealed_at_most(reading: &Reading, store: &Store, client: &str, lower: Level) -> Option<bool> {
    let Reading::Open(opened) = reading else {
        return Some(false);
    };
    let entry = match store.get::<Value>(CLIENT_KIND, client) {
        Ok(entry) => entry.and_then(|entry| entry.value),
        Err(StoreError::Damaged { .. }) => None,
        Err(_) => return None,
    };
    Some(entry.is_some_and(|entry| {
        opened.holds(CLIENT_KIND, client, &entry)
            && serde_json::from_value::<ClientValue>(entry)
                .is_ok_and(|value| value.highest <= lower)
    }))
}

impl Gate {
    /// Brings the seals of clients in line with what the user took away.
    /// Nothing while the vault is not open, nor without the turn of all
    /// windows. Part of [`Gate::settle_seals`].
    /// What of the list is in the seals now; `None` if not all of it is.
    pub(in crate::access) fn settle_clients(&self) -> Option<ClientNos> {
        // One step against a click.
        let _turn = self.kept_turn();
        let store = self.store()?;
        let seals = self.seals();
        let Reading::Open(opened) = seals.reading() else {
            return None;
        };
        self.client_nos.turn(|turn| {
            // Another window may be lowering one of them right now, and what is
            // sealed here from its entry would be more than the user left. The
            // list holds on until the next time.
            if !turn.is_alone() {
                return None;
            }
            let listed = turn.now();
            let nos = turn.with_those_alone(&listed)?;
            let mut settled = true;
            // Lowered, and the vault did not take the seal: tried again at the
            // next opening, and not unsealed for it.
            let mut waits = BTreeSet::new();
            for id in &nos.removed {
                // The entry goes with its seal; without the seal one that stays
                // lets nobody in.
                settled &= seals.unseal(CLIENT_KIND, id);
                let _ = store.delete(CLIENT_KIND, id);
            }
            let entries = store.list::<Value>(CLIENT_KIND);
            settled &= entries.is_ok();
            for entry in entries.iter().flat_map(|listing| listing.live()) {
                let Some(written) = entry.value.as_ref() else {
                    continue;
                };
                if nos.removed.contains(&entry.id) {
                    continue;
                }
                let Some(sealed) = sealed_level(&opened, &entry.id, written) else {
                    continue;
                };
                let Ok(mut value) = serde_json::from_value::<ClientValue>(written.clone()) else {
                    continue;
                };
                value.highest = nos.at_most(&entry.id, value.highest);
                if value.highest < sealed {
                    let followed = store.put(CLIENT_KIND, &entry.id, &value).is_ok()
                        && serde_json::to_value(&value).is_ok_and(|content| {
                            seals.seal_written(CLIENT_KIND, &entry.id, &content)
                        });
                    if !followed {
                        settled = false;
                        waits.insert(entry.id.clone());
                    }
                }
            }
            // By the list and not by the files: an entry somebody changed, or
            // one that does not read, was passed over above, and the seal over
            // the higher level still stands. Forgetting the lower one then
            // would have the old file count again (finding M1 of the review of
            // 28 December 2026). Such an entry is nobody's word: its seal goes.
            for (client, lower) in &nos.highest {
                if waits.contains(client) || nos.removed.contains(client) {
                    continue;
                }
                settled &= match sealed_at_most(&seals.reading(), &store, client, *lower) {
                    Some(stands) => stands || seals.unseal(CLIENT_KIND, client),
                    // The lower level is kept, and it is asked again.
                    None => false,
                };
            }
            if !settled {
                return None;
            }
            // What was said without the turn is in the entries and seals now.
            for (client, lower) in &nos.highest {
                let _ = turn.forget_alone(client, ClientNo::AtMost(*lower));
            }
            for client in &nos.removed {
                let _ = turn.forget_alone(client, ClientNo::Removed);
            }
            // While it is in doubt the user has the word.
            if !listed.doubt && !listed.is_empty() {
                let _ = turn.clear_settled(&listed);
            }
            Some(listed)
        })
    }

    /// The user has looked at the list of clients and says that those on it
    /// may connect again, after it could not be told which they had removed
    /// ([`Gate::clients_in_doubt`]). Gives, so it needs its ticket
    /// ([`Widening::ClientsChecked`]) and the open vault.
    pub fn clients_are_checked(&self, clicked: Clicked) -> bool {
        if !self.use_grants(&[Widening::ClientsChecked]) || self.yes_waits_for_vault() {
            return false;
        }
        // What is known to have been taken goes with its seals first, and the
        // list only if all of it did (finding N7).
        let Some(settled) = self.settle_clients() else {
            self.seal_is_missing();
            return false;
        };
        let clear = |turn: &InTurn<'_>| {
            let is_cleared = turn.clear_settled(&settled);
            if !is_cleared {
                // Another window took something meanwhile, or the list could not
                // be written.
                self.yes_is_void(if turn.now() == settled {
                    VoidReason::EntryNotWritten
                } else {
                    VoidReason::ClientsTaken
                });
            }
            is_cleared
        };
        let done = self.note_user(CLIENTS_CHECKED)
            && self.gives(clicked.seen, |_| self.client_nos.turn(clear)) == Some(true);
        self.look_at_clients();
        done
    }
}
