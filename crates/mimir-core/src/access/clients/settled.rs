//! What the user took from clients while the vault was locked, settled once it
//! is open (`docs/SPEC.md`, "Schlüssel je KI-Client";
//! [`crate::seal::beside::clients`] keeps it until then).
//!
//! The seal of a removed client goes, and a lowered one gets a seal over what
//! it has now. None of it gives: a client is sealed anew only where its seal
//! was made over the very same entry with a higher level.

use mimir_proto::control::Level;
use serde_json::Value;

use crate::access::{Clicked, Gate, Widening};
use crate::client_keys::{ClientValue, CLIENT_KIND};
use crate::seal::beside::clients::ClientNos;
use crate::seal::{Opened, Reading};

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

impl Gate {
    /// Brings the seals of clients in line with what the user took away.
    /// Nothing while the vault is not open. Part of [`Gate::settle_seals`].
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
            let nos = turn.now();
            let mut settled = true;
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
                    settled &= store.put(CLIENT_KIND, &entry.id, &value).is_ok()
                        && serde_json::to_value(&value).is_ok_and(|content| {
                            seals.seal_written(CLIENT_KIND, &entry.id, &content)
                        });
                }
            }
            // While it is in doubt the user has the word.
            if settled && !nos.doubt && !nos.is_empty() {
                let _ = turn.clear_settled(&nos);
            }
            settled.then_some(nos)
        })
    }

    /// The user has looked at the list of clients and says that those on it
    /// may connect again, after it could not be told which they had removed
    /// ([`Gate::clients_in_doubt`]). Gives, so it needs its ticket
    /// ([`Widening::ClientsChecked`]) and the open vault.
    pub fn clients_are_checked(&self, clicked: Clicked) -> bool {
        if !self.use_grants(&[Widening::ClientsChecked]) || self.rights_wait_for_vault() {
            return false;
        }
        // What is known to have been taken goes with its seals first, and the
        // list only if all of it did (finding N7).
        let Some(settled) = self.settle_clients() else {
            return false;
        };
        let done = self.note_user(CLIENTS_CHECKED)
            && self.gives(clicked.seen, || {
                self.client_nos.turn(|turn| turn.clear_settled(&settled))
            }) == Some(true);
        self.look_at_clients();
        done
    }
}
