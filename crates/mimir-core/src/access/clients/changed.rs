//! What the user changes about the clients of the control interface, on the
//! page "AI" (`docs/SPEC.md`, "Schlüssel je KI-Client"): making one, its
//! highest level, the program it is pinned to, and removing it. Who is let
//! in is in the module above.

use std::sync::Arc;

use mimir_proto::control::Level;

use super::{
    usable_client_name, ClientNotMade, ListedClient, MadeClient, CLIENT_LEVEL, CLIENT_MADE,
    CLIENT_PINNED, CLIENT_REMOVED, CLIENT_UNPINNED,
};
use crate::access::at_click::{Click, Seen};
use crate::access::{live_value, Clicked, Gate, UserChange, Widening};
use crate::audit::AuditEntry;
use crate::client_keys::{named_in_log, ClientKey, ClientValue, CLIENT_KIND, MAX_CLIENTS};
use crate::store::Store;

impl Gate {
    /// Makes a client of this name, as the user confirmed it a moment ago
    /// ([`Widening::ClientMade`], for exactly this name and level). The key
    /// is in the answer and nowhere else. Only the window calls this: there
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
        let there = self.ai_clients();
        if there.len() >= MAX_CLIENTS {
            return Err(ClientNotMade::Full);
        }
        let same = |client: &ListedClient| client.name.to_lowercase() == name.to_lowercase();
        if there.iter().any(same) {
            return Err(ClientNotMade::NameTaken);
        }
        let id = Store::new_id().map_err(|_| ClientNotMade::NotKept)?;
        let key = ClientKey::make().ok_or(ClientNotMade::NotKept)?;
        let value = ClientValue::new(name.clone(), &key, highest, (self.clock)());
        if !self.note_client(CLIENT_MADE, &id, Some(highest)) {
            return Err(ClientNotMade::NotKept);
        }
        let write = || {
            store.put(CLIENT_KIND, &id, &value).is_ok() && self.sealed_now(CLIENT_KIND, &id, &value)
        };
        let why = match self.gives(clicked.seen, write) {
            Some(true) => return Ok(MadeClient { id, name, key }),
            Some(false) => {
                // Without its seal it lets nobody in, and nobody has its
                // key: nothing of it stays.
                let _ = store.delete(CLIENT_KIND, &id);
                ClientNotMade::NotKept
            }
            None => ClientNotMade::NotConfirmed,
        };
        // The log said it was made.
        let _ = self.note_client(CLIENT_REMOVED, &id, None);
        Err(why)
    }

    /// Removes a client, as the user did on the page "AI": whole when the
    /// click returns, with every connection of it ([`Gate::begin`]).
    pub fn remove_client(&self, client: &str) -> bool {
        self.finish(self.begin(UserChange::ClientRemoved(client.to_owned())))
    }

    /// The level and the program an entry says, sealed or not: what a change
    /// is compared with.
    pub(in crate::access) fn client_as_written(&self, client: &str) -> Option<ClientValue> {
        let value = live_value(self.store()?.as_ref(), CLIENT_KIND, client)?;
        serde_json::from_value(value)
            .ok()
            .filter(ClientValue::is_sound)
    }

    /// The click that takes something from a client: `change` makes the
    /// entry say less, or says that there is nothing to do. It gets its seal
    /// by the rule of the window's writes: only if what it held before
    /// carried one ([`Gate::lower_entry`]).
    pub(in crate::access) fn lower_client(
        &self,
        store: &Arc<Store>,
        client: &str,
        click: &mut Click,
        change: impl FnOnce(&mut ClientValue) -> bool,
    ) {
        let stored = live_value(store, CLIENT_KIND, client);
        let read = stored
            .as_ref()
            .and_then(|value| serde_json::from_value::<ClientValue>(value.clone()).ok())
            .filter(ClientValue::is_sound);
        let Some(mut value) = read else {
            click.failed = true;
            return;
        };
        if change(&mut value) {
            let before = stored.as_ref();
            let _ = self.lower_entry(store, CLIENT_KIND, client, before, &value, true, click);
        }
    }

    /// The log for a client that went at the click.
    pub(in crate::access) fn finish_client_removed(&self, client: &str, click: &Click) -> bool {
        if click.removed > 0 {
            let _ = self.note_client(CLIENT_REMOVED, client, None);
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
            return false;
        };
        if highest > before {
            return self.give_client(client, CLIENT_LEVEL, Some(highest), seen, |value| {
                value.highest = highest;
            });
        }
        if click.lowered {
            let _ = self.note_client(CLIENT_LEVEL, client, Some(highest));
        }
        !click.failed
    }

    /// The log for a client that was pinned at the click, or letting go of
    /// its program, which came with its ticket.
    pub(in crate::access) fn finish_client_pin(
        &self,
        client: &str,
        program: Option<&str>,
        seen: Seen,
        click: &Click,
    ) -> bool {
        if program.is_none() {
            return self.give_client(client, CLIENT_UNPINNED, None, seen, |value| {
                value.program = None;
            });
        }
        if click.lowered {
            let _ = self.note_client(CLIENT_PINNED, client, None);
        }
        click.lowered && !click.failed
    }

    /// Gives a client more than it had: only over an entry that counts, with
    /// its entry in the log first, and not if the user took something away
    /// since.
    fn give_client(
        &self,
        client: &str,
        action: &'static str,
        level: Option<Level>,
        seen: Seen,
        change: impl FnOnce(&mut ClientValue),
    ) -> bool {
        if self.rights_wait_for_vault() {
            return false;
        }
        let Some(store) = self.store() else {
            return false;
        };
        let read = match self.seals().reading().entry(&store, CLIENT_KIND, client) {
            Ok(Some(read)) => read,
            _ => return false,
        };
        let Some(mut value) = read
            .counted_as::<ClientValue>()
            .filter(ClientValue::is_sound)
        else {
            return false;
        };
        change(&mut value);
        let write = || {
            store.put(CLIENT_KIND, client, &value).is_ok()
                && self.sealed_now(CLIENT_KIND, client, &value)
        };
        let done = self.note_client(action, client, level) && self.gives(seen, write) == Some(true);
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
        self.audit.record(&entry).is_ok()
    }
}
