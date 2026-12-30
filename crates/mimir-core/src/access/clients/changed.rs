//! What the user changes about the clients of the control interface, on the
//! page "AI" (`docs/SPEC.md`, "Schlüssel je KI-Client"): making one, its
//! highest level, the program it is pinned to, and removing it. Who is let
//! in is in the module above.

use std::sync::Arc;

use mimir_proto::control::Level;

use super::{
    usable_client_name, ClientNotMade, MadeClient, CLIENT_LEVEL, CLIENT_MADE, CLIENT_PINNED,
    CLIENT_REMOVED, CLIENT_UNPINNED,
};
use crate::access::at_click::{Click, Seen};
use crate::access::{live_value, Clicked, Gate, UserChange, VoidReason, Widening, Yes};
use crate::audit::{is_profile_id, AuditEntry};
use crate::client_keys::{
    is_shell, named_in_log, remove_key_file, write_key_file, ClientKey, ClientValue, CLIENT_KIND,
    MAX_CLIENTS,
};
use crate::seal::beside::clients::{ClientNo, InTurn};
use crate::seal::Reading;
use crate::store::Store;

impl Gate {
    /// Makes a client of this name, as the user confirmed it a moment ago
    /// ([`Widening::ClientMade`], for exactly this name and level). The key
    /// is in the file of the client ([`Gate::use_key_files`]) and in the
    /// answer, and nowhere else. Only the window calls this: there
    /// is no tool for it, and there must never be one. May wait for the log.
    pub fn make_client(
        &self,
        clicked: Clicked,
        name: &str,
        highest: Level,
    ) -> Result<MadeClient, ClientNotMade> {
        let name = usable_client_name(name).ok_or(ClientNotMade::Name)?;
        let wanted = Widening::ClientMade {
            name: name.clone(),
            highest,
        };
        if !self.use_grants(&[wanted]) {
            return Err(ClientNotMade::NotConfirmed);
        }
        self.write_client(clicked, name, highest)
    }

    /// Logs, writes and seals a new client. No client without its entry in
    /// the log, and none if the user took something away since `clicked`.
    pub(in crate::access) fn write_client(
        &self,
        clicked: Clicked,
        name: String,
        highest: Level,
    ) -> Result<MadeClient, ClientNotMade> {
        if self.rights_wait_for_vault() {
            return Err(ClientNotMade::VaultLocked);
        }
        let store = self.store().ok_or(ClientNotMade::NotKept)?;
        self.has_room_for(&store, &name)?;
        let id = Store::new_id().map_err(|_| ClientNotMade::NotKept)?;
        let key = ClientKey::make().ok_or(ClientNotMade::NotKept)?;
        let value = ClientValue::new(name.clone(), &key, highest, (self.clock)());
        // The file first: a client whose key is nowhere is of no use, and a
        // key without its client lets nobody in.
        let directory = self.state().clients.key_files.clone();
        let file = match &directory {
            Some(directory) => {
                let written = write_key_file(directory, &id, &key);
                Some(written.map_err(|_| ClientNotMade::KeyFile)?)
            }
            None => None,
        };
        let take_back = || {
            if let Some(directory) = &directory {
                remove_key_file(directory, &id);
            }
        };
        if !self.note_client(CLIENT_MADE, &id, Some(highest)) {
            take_back();
            return Err(ClientNotMade::NotKept);
        }
        // In the turn of all windows, and looked at again in it: another one
        // may have made a client of this name since (finding L3 of the review
        // of 28 December 2026).
        let write = |turn: &InTurn<'_>, yes: Yes<'_>| {
            if !turn.is_alone() {
                return Err(ClientNotMade::NotKept);
            }
            if turn.overtaken() != clicked.seen.clients {
                return Err(ClientNotMade::NotConfirmed);
            }
            self.has_room_for(&store, &name)?;
            if self.put_yes(yes, &store, CLIENT_KIND, &id, &value) {
                return Ok(());
            }
            // Without its seal it lets nobody in, and nobody has its key:
            // nothing of it stays.
            let _ = store.delete(CLIENT_KIND, &id);
            Err(ClientNotMade::NotKept)
        };
        let written = self.gives(clicked.seen, |yes| {
            self.client_nos.turn(|turn| write(turn, yes))
        });
        let why = match written {
            Some(Ok(())) => {
                return Ok(MadeClient {
                    id,
                    name,
                    key,
                    file,
                })
            }
            Some(Err(why)) => why,
            None => ClientNotMade::NotConfirmed,
        };
        take_back();
        // The log said it was made.
        self.or_missing(self.note_client(CLIENT_REMOVED, &id, None));
        Err(why)
    }

    /// Whether one more client of this name can be made, by the entries as
    /// they stand on the disk, also those that do not count. Asked inside the
    /// turn of all windows as well, so it looks at nothing that takes it.
    fn has_room_for(&self, store: &Store, name: &str) -> Result<(), ClientNotMade> {
        let there = self
            .seals()
            .reading()
            .entries(store, CLIENT_KIND)
            .map_err(|_| ClientNotMade::NotKept)?;
        if there.len() >= MAX_CLIENTS {
            return Err(ClientNotMade::Full);
        }
        let name = name.to_lowercase();
        let is_taken = there.iter().any(|read| {
            read.shown_as::<ClientValue>()
                .filter(ClientValue::is_sound)
                .is_some_and(|value| value.name.to_lowercase() == name)
        });
        if is_taken {
            return Err(ClientNotMade::NameTaken);
        }
        Ok(())
    }

    /// Removes a client, as the user did on the page "AI": whole when the
    /// click returns, with every connection of it ([`Gate::begin`]).
    pub fn remove_client(&self, client: &str) -> bool {
        self.finish(self.begin(UserChange::ClientRemoved(client.to_owned())))
    }

    /// What an entry says, for a change to be compared with: only one that
    /// counts, so that nobody who writes a file decides whether a change
    /// needs the user's yes (finding L5). While the seals cannot be checked
    /// the entry as it is written: nothing is given then anyway.
    pub(in crate::access) fn client_to_change(&self, client: &str) -> Option<ClientValue> {
        let store = self.store()?;
        // One that another window changed does not fit the copy of its seal.
        self.seals().look_again();
        let reading = self.seals().reading();
        let read = reading.entry(&store, CLIENT_KIND, client).ok()??;
        let value = if matches!(reading, Reading::Withheld(_)) {
            read.shown_as::<ClientValue>()
        } else {
            read.counted_as::<ClientValue>()
        };
        let mut value = value.filter(ClientValue::is_sound)?;
        // An entry that was put back says more than the user left it.
        value.highest = self.client_level(&self.client_nos.now(), client, value.highest);
        Some(value)
    }

    /// The click that removes a client. What the vault does not take now is
    /// kept beside it, before the entry goes: a run that breaks off between
    /// the two has removed the client. In the turn of all windows, and they
    /// hear of it either way ([`crate::seal::beside::clients::InTurn::took`]).
    pub(in crate::access) fn drop_client(&self, store: &Store, client: &str, click: &mut Click) {
        self.client_nos.turn(|turn| {
            let remove = || turn.keep(client, ClientNo::Removed);
            let withheld = matches!(self.seals().reading(), Reading::Withheld(_));
            // Without the turn in any case: another window may be in the middle
            // of a yes that writes the entry once more.
            let kept = (withheld || !turn.is_alone()) && remove();
            if withheld && !kept {
                click.failed = true;
            }
            self.drop_and_delete(store, CLIENT_KIND, client, click);
            if withheld {
                return;
            }
            if !click.seal_left {
                turn.took();
            } else if !kept && !remove() {
                click.failed = true;
            }
        });
    }

    /// The click that gives a client no more than this level; nothing where
    /// its entry says no more already. The entry gets its seal by the rule of
    /// the window's writes: only if what it held before carried one
    /// ([`Gate::lower_entry`]). In the turn of all windows.
    pub(in crate::access) fn lower_client(
        &self,
        store: &Arc<Store>,
        client: &str,
        highest: Level,
        click: &mut Click,
    ) {
        if !is_profile_id(client) {
            click.failed = true;
            return;
        }
        self.client_nos.turn(|turn| {
            let keep_beside = || turn.keep(client, ClientNo::AtMost(highest));
            let stored = live_value(store, CLIENT_KIND, client);
            let read = stored
                .as_ref()
                .and_then(|value| serde_json::from_value::<ClientValue>(value.clone()).ok())
                .filter(ClientValue::is_sound);
            let Some(mut value) = read else {
                // Nothing to write it into, but the one of before can be put
                // back: the level is kept beside the vault, and the seal goes
                // when that is settled (finding M1 of the review of 28
                // December 2026).
                click.failed = true;
                let _ = keep_beside();
                return;
            };
            if highest >= value.highest {
                return;
            }
            // Another window may be lowering it in this very moment, and the
            // entry that was read here would be written over that. What is kept
            // beside holds the client down, whatever its entry says; the entry
            // follows once the seals are settled.
            if !turn.is_alone() {
                click.lowered = keep_beside();
                click.failed |= !click.lowered;
                return;
            }
            value.highest = highest;
            let counted = match self.seals().reading() {
                Reading::Withheld(_) => {
                    // Its seal cannot follow now: kept beside the vault, first.
                    if !keep_beside() {
                        click.failed = true;
                    }
                    false
                }
                Reading::Open(opened) => stored
                    .as_ref()
                    .is_some_and(|before| opened.holds(CLIENT_KIND, client, before)),
                Reading::Unsealed | Reading::Held(_) => false,
            };
            let before = stored.as_ref();
            let _ = self.lower_entry(store, CLIENT_KIND, client, before, &value, true, click);
            // The vault is open and did not take the seal: the old one would
            // make the old entry count again, also where the one that was
            // lowered did not count. Kept beside it until the seals are
            // settled, and not said to be done (finding N6).
            let followed = match self.seals().reading() {
                Reading::Open(opened) => {
                    !opened.has_seal(CLIENT_KIND, client)
                        || serde_json::to_value(&value)
                            .is_ok_and(|value| opened.holds(CLIENT_KIND, client, &value))
                }
                _ => !counted,
            };
            if followed {
                turn.took();
            } else {
                click.failed = true;
                let _ = keep_beside();
            }
        });
    }

    /// The log for a client that went at the click.
    pub(in crate::access) fn finish_client_removed(&self, client: &str, click: &Click) -> bool {
        if click.removed > 0 {
            self.or_missing(self.note_client(CLIENT_REMOVED, client, None));
        }
        let directory = self.state().clients.key_files.clone();
        if let Some(directory) = directory {
            remove_key_file(&directory, client);
        }
        click.removed > 0 && !click.failed && !click.seal_left
    }

    /// The log for a level that was lowered at the click, or the raising of
    /// one, which came with its ticket.
    pub(in crate::access) fn finish_client_level(
        &self,
        client: &str,
        highest: Level,
        seen: Seen,
        click: &Click,
    ) -> bool {
        let Some(before) = click.level_before else {
            return self.no_yes(VoidReason::Changed);
        };
        if highest > before {
            let levels = (click.asked_from.or(Some(before)), Some(highest));
            return self.give_client(client, CLIENT_LEVEL, levels, seen, |value| {
                value.highest = highest;
                true
            });
        }
        if click.lowered {
            self.or_missing(self.note_client(CLIENT_LEVEL, client, Some(highest)));
        }
        !click.failed
    }

    /// The user let go of the program a client is pinned to, which came with
    /// its ticket.
    pub(in crate::access) fn finish_client_unpinned(&self, client: &str, seen: Seen) -> bool {
        self.give_client(client, CLIENT_UNPINNED, (None, None), seen, |value| {
            value.program.take().is_some()
        })
    }

    /// Pins a client to the program that last used its key in this run, as
    /// the user chose on the page "AI": to the file it is now, with its
    /// digest. `shown` is the program the page named: whoever used the key
    /// since then is not what the user clicked (finding N8). `false`, and
    /// nothing changes, for another one, for a client that is pinned already, for a shell, where the file at that path is another one by
    /// now, and while the vault has to be opened first. Reads the whole
    /// program and may wait for the log: not for the window's own thread.
    pub fn pin_client(&self, clicked: Clicked, client: &str, shown: &str) -> bool {
        let seen = self.state().clients.spoke.get(client).cloned();
        let Some(pin) = seen
            .filter(|seen| seen.path.to_str() == Some(shown) && !is_shell(shown))
            .and_then(|seen| self.pin_of(&seen))
        else {
            return false;
        };
        self.give_client(client, CLIENT_PINNED, (None, None), clicked.seen, |value| {
            let is_free = value.program.is_none();
            value.program.get_or_insert(pin);
            is_free
        })
    }

    /// Changes a client that counts, with its entry in the log first, and not
    /// if the user took something away since. `level` is the one it goes to and
    /// `from` the one the user saw it at, where its level is what changes.
    /// `change` says whether there is anything to do.
    fn give_client(
        &self,
        client: &str,
        action: &'static str,
        (from, level): (Option<Level>, Option<Level>),
        seen: Seen,
        change: impl FnOnce(&mut ClientValue) -> bool,
    ) -> bool {
        if self.yes_waits_for_vault() {
            return false;
        }
        let Some(store) = self.store() else {
            return self.no_yes(VoidReason::NoPlace);
        };
        let read = match self.seals().reading().entry(&store, CLIENT_KIND, client) {
            Ok(Some(read)) => read,
            _ => return self.no_yes(VoidReason::Changed),
        };
        let Some(before) = read
            .counted_as::<ClientValue>()
            .filter(ClientValue::is_sound)
        else {
            return self.no_yes(VoidReason::Changed);
        };
        let mut value = before.clone();
        if !change(&mut value) {
            return self.no_yes(VoidReason::Changed);
        }
        let mut write = |turn: &InTurn<'_>, yes: Yes<'_>| {
            // Another window may have lowered or removed it since the click,
            // and up to this very moment (block K1b).
            let there = self.seals().reading().entry(&store, CLIENT_KIND, client);
            let is_the_same = matches!(there, Ok(Some(read))
                if read.counted_as::<ClientValue>().as_ref() == Some(&before));
            if !turn.is_alone() {
                return self.no_yes(VoidReason::DataLock);
            }
            if turn.overtaken() != seen.clients {
                return self.no_yes(VoidReason::ClientsTaken);
            }
            if !is_the_same {
                return self.no_yes(VoidReason::Changed);
            }
            let nos = turn.now();
            if self.client_nos.is_removed(&nos, client) {
                return self.no_yes(VoidReason::ClientsTaken);
            }
            // Another window raised it since the user was asked: this older yes
            // does not go past that (L1 of the review of `9f0e38b7`).
            let now = self.client_nos.at_most(&nos, client, before.highest);
            if from.is_some_and(|from| from != now) {
                return self.no_yes(VoidReason::Changed);
            }
            let raised = value.highest;
            let kept = self.client_nos.at_most(&nos, client, raised);
            if action != CLIENT_LEVEL {
                value.highest = kept;
            }
            // A lower level that is still kept beside the vault is lifted by
            // this click with the rest, and by nothing else, not by a pin
            // (finding N5). Last: until the new entry has its seal the old one
            // may count, and the lower level is what holds it down (finding L2
            // of the review of 28 December 2026).
            self.put_yes(yes, &store, CLIENT_KIND, client, &value)
                && (action != CLIENT_LEVEL
                    || kept == raised
                    || turn.lift(client, kept)
                    || self.no_yes(VoidReason::EntryNotWritten))
        };
        let done = self.note_client(action, client, level)
            && self.gives(seen, |yes| self.client_nos.turn(|turn| write(turn, yes))) == Some(true);
        self.look_at_clients();
        done
    }

    /// Writes an entry of the user's about a client. `false` if the log does
    /// not take it.
    fn note_client(&self, action: &'static str, client: &str, level: Option<Level>) -> bool {
        let entry = AuditEntry {
            pane: None,
            level: level.map(Level::number),
            allowed_by: Some(named_in_log(client)),
            ..self.pane_entry(0, action)
        };
        self.is_logged(self.audit.record(&entry))
    }
}
