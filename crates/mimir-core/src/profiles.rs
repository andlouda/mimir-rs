//! The SSH profiles the core keeps: one entry each in the store, checked on
//! the way in and again on the way out.
//!
//! What is on disk is data. A file may have been changed behind the core's
//! back, so a profile that would not pass the check any more is not handed
//! out, however it got there. A profile never holds a secret.

use std::path::Path;
use std::sync::Arc;

use mimir_proto::ssh::{SshField, SshFieldProblem, SshLogin, SshProblem, SshProfile, SshPurpose};
use mimir_proto::{ErrorCode, Response};

use crate::seal::{Reading, Seals};
use crate::ssh_keys::{KeyKind, KeyStore};
use crate::ssh_profile::{check, valid_secret_source};
use crate::store::{Store, StoreError};

/// Why a pane for an AI client is not opened on the host of a profile that
/// does not reach clients as it stands on the disk now.
pub const NOT_FOR_CLIENTS: &str = "this profile is a server, or what it is for and where it leads \
    carries no valid seal: no AI client reaches its host";

/// Why a profile that reaches more is not saved while the vault is locked.
pub const VAULT_FOR_PROFILE: &str = "the vault is locked: what a profile that is no server is \
    for, where it leads, how it logs in and what it lets the host do is kept with a seal of the \
    vault, so open the vault first";

/// The kind of the entries in the store.
const KIND: &str = "ssh_profile";

/// The profiles, or why there are none to be had.
#[derive(Clone)]
pub(crate) struct Profiles {
    store: Result<Arc<Store>, String>,
    /// Where a profile the user saves is sealed (`crate::seal`): what it
    /// is for and where it leads count for AI clients only with its seal.
    seals: Seals,
}

impl Profiles {
    /// Opens the profiles below the data directory of the core.
    pub(crate) fn open(data: Option<&Path>) -> Self {
        let store = match data {
            None => Err("the core was started without a place for its data".to_owned()),
            Some(directory) => Store::open(directory)
                .map(Arc::new)
                .map_err(|failure| failure.to_string()),
        };
        Self {
            store,
            seals: Seals::none(),
        }
    }

    /// The same profiles, sealed with these seals when the user saves one.
    pub(crate) fn sealed_by(self, seals: Seals) -> Self {
        Self { seals, ..self }
    }

    /// The seals the profiles are sealed with: those of the core's vault.
    pub(crate) fn seals(&self) -> &Seals {
        &self.seals
    }

    fn store(&self) -> Result<&Store, Response> {
        self.store
            .as_deref()
            .map_err(|reason| unavailable(reason.clone()))
    }
    /// The profiles that can be used, in the order of what they are called.
    pub(crate) fn list(&self) -> Response {
        let store = match self.store() {
            Ok(store) => store,
            Err(response) => return response,
        };
        let listing = match store.list::<SshProfile>(KIND) {
            Ok(listing) => listing,
            Err(failure) => return unavailable(failure.to_string()),
        };
        let mut damaged = listing.damaged.len();
        let mut profiles = Vec::new();
        for entry in listing.live() {
            // The name of the file says which profile it is, and what it
            // holds has to pass the check as if it came from a client.
            let stored = entry.value.clone().map(|profile| SshProfile {
                id: entry.id.clone(),
                ..profile
            });
            match stored.as_ref().map(check) {
                Some(Ok(profile)) if stored.as_ref() == Some(&profile) => profiles.push(profile),
                _ => damaged += 1,
            }
        }
        profiles.sort_by_cached_key(|profile| (profile.label().to_lowercase(), profile.id.clone()));
        Response::Profiles {
            profiles,
            damaged: u32::try_from(damaged).unwrap_or(u32::MAX),
        }
    }

    /// The profile with this id, checked as if it came from a client. One
    /// that is not there, was deleted or would not pass the check is
    /// refused: nothing of it reaches a command line.
    pub(crate) fn get(&self, id: &str) -> Result<SshProfile, Response> {
        let store = self.store()?;
        let missing = || invalid("there is no profile with this id");
        let entry = match store.get::<SshProfile>(KIND, id) {
            Ok(Some(entry)) if entry.deleted.is_none() => entry,
            Ok(_) | Err(StoreError::InvalidId) | Err(StoreError::Damaged { .. }) => {
                return Err(missing())
            }
            Err(failure) => return Err(unavailable(failure.to_string())),
        };
        let stored = entry.value.map(|profile| SshProfile {
            id: entry.id,
            ..profile
        });
        match stored.as_ref().map(check) {
            Some(Ok(profile)) if stored.as_ref() == Some(&profile) => Ok(profile),
            _ => Err(missing()),
        }
    }

    /// The profile with this id for a pane an AI client asked for, from
    /// one read of its entry ([`for_clients`]): only one that reaches its
    /// host for clients, as its entry stands now, and exactly the profile
    /// whose seal was checked. What the gate checked a moment before is
    /// not taken on trust: the file may have changed since (finding M1 of
    /// the third review).
    pub(crate) fn get_for_client(&self, id: &str) -> Result<SshProfile, Response> {
        let store = self.store()?;
        match for_clients(store, &self.seals.reading(), id) {
            ForClients::Reachable(profile) => Ok(*profile),
            ForClients::Absent | ForClients::Unreadable => {
                Err(invalid("there is no profile with this id"))
            }
            ForClients::Server | ForClients::WithoutSeal => Err(invalid(NOT_FOR_CLIENTS)),
        }
    }

    /// Stores a profile after checking it. A new profile has to say what
    /// it is for.
    pub(crate) fn save(&self, profile: &SshProfile) -> Response {
        self.store_checked(profile, true)
    }

    /// Stores a profile taken over from the Go version, which knew no
    /// kinds: it is stored without one, "not chosen", and behaves as
    /// before until the user chooses.
    pub(crate) fn save_imported(&self, profile: &SshProfile) -> Response {
        self.store_checked(profile, false)
    }

    /// Stores a profile after checking it; `needs_kind`: a new profile
    /// without a kind is refused.
    fn store_checked(&self, profile: &SshProfile, needs_kind: bool) -> Response {
        let store = match self.store() {
            Ok(store) => store,
            Err(response) => return response,
        };
        // A new profile says what it is for, and one that said it once
        // keeps saying it (`docs/SPEC.md`, "Wofür ein Profil ist"): only an
        // old entry or an import is without. Named after every other
        // problem, as the field comes last.
        let had_a_kind = !profile.id.is_empty()
            && matches!(
                store.get::<SshProfile>(KIND, &profile.id),
                Ok(Some(entry)) if entry.deleted.is_none()
                    && entry.value.as_ref().is_some_and(|stored| stored.purpose.is_some())
            );
        let kind_missing =
            profile.purpose.is_none() && ((needs_kind && profile.id.is_empty()) || had_a_kind);
        // A way with a key of Mimir's names a key that is there, of the
        // kind of the way (`docs/SPEC.md`, "SSH-Schlüssel"). Asked only of
        // a key whose id has the form: the check names any other.
        let key_problem = profile
            .login
            .key()
            .filter(|key| crate::ssh_profile::is_key_id(key))
            .and_then(|_| login_key_problem(store, &profile.login));
        let checked = match (check(profile), kind_missing, key_problem) {
            (Ok(checked), false, None) => checked,
            (Ok(_), missing, key) => {
                let mut problems: Vec<SshFieldProblem> = key.into_iter().collect();
                if missing {
                    problems.push(kind_missing_problem());
                }
                return Response::ProfileRefused { problems };
            }
            (Err(mut problems), missing, key) => {
                problems.extend(key);
                if missing {
                    problems.push(kind_missing_problem());
                }
                return Response::ProfileRefused { problems };
            }
        };
        if let Some(source) = &checked.secret_source {
            if !valid_secret_source(source) {
                return invalid("the source of the secrets has no usable name");
            }
        }
        let id = if checked.id.is_empty() {
            match Store::new_id() {
                Ok(id) => id,
                Err(failure) => return unavailable(failure.to_string()),
            }
        } else {
            // Only a profile that is there is replaced: a client does not
            // choose ids, and what was deleted does not come back.
            match store.get::<SshProfile>(KIND, &checked.id) {
                Ok(Some(entry)) if entry.deleted.is_none() => checked.id.clone(),
                Ok(_) | Err(StoreError::InvalidId) | Err(StoreError::Damaged { .. }) => {
                    return invalid("there is no profile with this id")
                }
                Err(failure) => return unavailable(failure.to_string()),
            }
        };
        let profile = SshProfile { id, ..checked };
        // What the profile was before, and whether this save changes the
        // part the seal is made over (`crate::seal::PROFILE_SEALED`; what it
        // is for, where it leads, how it logs in, what it lets the host do,
        // what its hooks check and record: `docs/SPEC.md`, "Siegel über
        // Einträge, die Rechte geben oder etwas verbergen").
        let before = store
            .get::<serde_json::Value>(KIND, &profile.id)
            .ok()
            .flatten()
            .filter(|entry| entry.deleted.is_none())
            .and_then(|entry| entry.value);
        let after = serde_json::to_value(&profile).unwrap_or_default();
        let changed = before
            .as_ref()
            .map(|before| crate::seal::sealed_content(KIND, before))
            != Some(crate::seal::sealed_content(KIND, &after));
        let reaches_clients = profile.purpose != Some(SshPurpose::Server);
        // While the vault cannot be opened for seals, a save that changes
        // the sealed part of a profile that is no server is refused, with
        // what to do: it would count as a server until the vault opens,
        // unlike what the user chose.
        if needs_kind && reaches_clients && changed && self.seals.state().waits_for_vault() {
            return Response::Error {
                code: ErrorCode::Locked,
                message: VAULT_FOR_PROFILE.to_owned(),
            };
        }
        match store.put(KIND, &profile.id, &profile) {
            Ok(_) => {
                // What the user saved in the window is sealed by the rule
                // of `Seals::after_write`. An import is not: the old file is
                // not the user's word in the window, so it waits for the
                // user to confirm it on the page "AI".
                //
                // Every profile grants something its seal vouches for (a
                // login, a key, the clipboard), a server too: so a save is
                // sealed only where the profile is new or what it was
                // before carried its seal. A save is never taken as the
                // user's word for the whole sealed part: the window saves
                // what it read, with whatever was changed by hand beside
                // the one switch the user moved (the third review, M10).
                if let (true, Ok(shared)) = (needs_kind, self.store.as_ref()) {
                    self.seals.after_write(
                        shared,
                        KIND,
                        &profile.id,
                        before.as_ref(),
                        Some(&after),
                        true,
                        false,
                    );
                }
                Response::ProfileSaved {
                    profile: Box::new(profile),
                }
            }
            Err(failure) => unavailable(failure.to_string()),
        }
    }

    /// Deletes a profile; one that is not there is gone already.
    pub(crate) fn delete(&self, id: &str) -> Response {
        let store = match self.store() {
            Ok(store) => store,
            Err(response) => return response,
        };
        match store.delete(KIND, id) {
            Ok(_) => {
                // A copy of the file put back counts for nothing.
                self.seals.dropped(KIND, id);
                Response::Done
            }
            Err(StoreError::InvalidId) => invalid("this is no id of a profile"),
            Err(failure) => unavailable(failure.to_string()),
        }
    }
}

/// What is wrong with the key of a way with a key of Mimir's, as the store
/// has the keys: there is none of that id (missing), or it is one of the
/// other kind (invalid). `None` for a way without a key and for a key that
/// fits.
fn login_key_problem(store: &Store, login: &SshLogin) -> Option<SshFieldProblem> {
    let (key, hardware) = match login {
        SshLogin::Configured => return None,
        SshLogin::HardwareKey { key } => (key, true),
        SshLogin::VaultKey { key, .. } => (key, false),
    };
    let problem = match KeyStore::new(store).get(key) {
        Ok(entry) => match (entry.kind, hardware) {
            (KeyKind::HardwareKey { .. }, true) | (KeyKind::VaultKey, false) => return None,
            _ => SshProblem::Invalid,
        },
        Err(_) => SshProblem::Missing,
    };
    Some(SshFieldProblem {
        field: SshField::LoginKey,
        problem,
    })
}

/// What a profile without a kind is refused for.
fn kind_missing_problem() -> SshFieldProblem {
    SshFieldProblem {
        field: SshField::Purpose,
        problem: SshProblem::Missing,
    }
}

/// How a stored profile stands for AI clients, from one read of its entry
/// ([`for_clients`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ForClients {
    /// The store has no live entry of this id: there never was one, it
    /// was deleted (its tombstone), or the id is no id. Nothing can be
    /// said for it; what of it still lives (a pane, a forward) is kept
    /// from clients, as for a server.
    Absent,
    /// The entry cannot be read or would not pass the check: nothing can
    /// be said for it, and the gate refuses as for a server.
    Unreadable,
    /// It says it is a server.
    Server,
    /// It says it is no server, and its seal does not fit what was read or
    /// cannot be checked: it counts as a server until the seal reads.
    WithoutSeal,
    /// It says it is no server and counts: this is the profile as it was
    /// read and checked, and the only one a pane for a client is opened
    /// with.
    Reachable(Box<SshProfile>),
}

/// How the stored profile with this id stands for AI clients under this
/// reading of the seals: the one place that reads a profile for clients,
/// for the gate of the control interface (`crate::access`) and for the
/// pane a client asked for. The entry is read once; its seal is checked
/// over that value, and the profile is parsed from the same value
/// ([`crate::seal::Verified`]). Absence is said as such, never as "no
/// kind": a reader that forgot it would read a deleted profile as one that
/// reaches its host.
pub(crate) fn for_clients(store: &Store, reading: &Reading, id: &str) -> ForClients {
    let read = match reading.entry(store, KIND, id) {
        Ok(None) | Err(StoreError::InvalidId) => return ForClients::Absent,
        Ok(Some(read)) => read,
        Err(_) => return ForClients::Unreadable,
    };
    let stored = read.parse::<SshProfile>().map(|profile| SshProfile {
        id: read.id().to_owned(),
        ..profile
    });
    let profile = match stored.as_ref().map(check) {
        Some(Ok(profile)) if stored.as_ref() == Some(&profile) => profile,
        _ => return ForClients::Unreadable,
    };
    if profile.purpose == Some(SshPurpose::Server) {
        ForClients::Server
    } else if read.counts() {
        ForClients::Reachable(Box::new(profile))
    } else {
        ForClients::WithoutSeal
    }
}

fn invalid(message: &str) -> Response {
    Response::Error {
        code: ErrorCode::Invalid,
        message: message.to_owned(),
    }
}

fn unavailable(message: String) -> Response {
    Response::Error {
        code: ErrorCode::Unavailable,
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seal::MemorySeals;

    /// An agent host as the page SSH saves it.
    fn agent_host() -> SshProfile {
        SshProfile {
            name: "Build box".to_owned(),
            host: "10.0.0.5".to_owned(),
            user: "dev".to_owned(),
            agent_host: true,
            purpose: Some(SshPurpose::AgentHost),
            ..SshProfile::default()
        }
    }

    fn profiles(place: &Arc<MemorySeals>, directory: &Path) -> Profiles {
        Profiles::open(Some(directory)).sealed_by(Seals::new(place.clone()))
    }

    fn sealed(profiles: &Profiles, id: &str) -> bool {
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        match profiles.seals().reading() {
            reading @ Reading::Open(_) => reading
                .entry(store, KIND, id)
                .ok()
                .flatten()
                .is_some_and(|read| read.counts()),
            _ => false,
        }
    }

    /// The lead's decision 6: while the vault is locked, a save that makes
    /// a profile reach more is refused with a word of what to do, and
    /// nothing is written; a server is saved (it grants nothing).
    #[test]
    fn a_profile_that_reaches_more_waits_for_the_vault() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::locked();
        let profiles = profiles(&place, directory.path());

        let refused = profiles.save(&agent_host());
        assert!(
            matches!(
                refused,
                Response::Error {
                    code: ErrorCode::Locked,
                    ..
                }
            ),
            "{refused:?}"
        );
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        assert_eq!(store.list::<SshProfile>(KIND).unwrap().entries.len(), 0);

        let server = SshProfile {
            purpose: Some(SshPurpose::Server),
            agent_host: false,
            ..agent_host()
        };
        assert!(matches!(
            profiles.save(&server),
            Response::ProfileSaved { .. }
        ));
    }

    #[test]
    fn a_profile_the_user_saves_with_the_vault_open_carries_its_seal() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());

        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        assert!(sealed(&profiles, &profile.id));
        // Its name changes: the seal stays, nothing was written into the
        // vault for it.
        let writes = place.writes();
        let renamed = SshProfile {
            name: "Builds".to_owned(),
            ..*profile.clone()
        };
        assert!(matches!(
            profiles.save(&renamed),
            Response::ProfileSaved { .. }
        ));
        assert!(sealed(&profiles, &profile.id));
        assert_eq!(place.writes(), writes);
    }

    #[test]
    fn a_profile_taken_over_from_the_go_version_is_not_sealed() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let old = SshProfile {
            purpose: None,
            ..agent_host()
        };

        let Response::ProfileSaved { profile } = profiles.save_imported(&old) else {
            panic!("saved");
        };
        assert!(!sealed(&profiles, &profile.id));
    }

    /// A profile changed by hand to an agent host is not sealed by a save
    /// of the window that leaves that part as it is (a switch of its hooks).
    #[test]
    fn a_save_that_carries_a_change_by_hand_over_does_not_seal_it() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let server = SshProfile {
            purpose: Some(SshPurpose::Server),
            agent_host: false,
            ..agent_host()
        };
        let Response::ProfileSaved { profile } = profiles.save(&server) else {
            panic!("saved");
        };
        // By hand: an agent host now.
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        let by_hand = SshProfile {
            purpose: Some(SshPurpose::AgentHost),
            agent_host: true,
            ..*profile.clone()
        };
        store.put(KIND, &profile.id, &by_hand).unwrap();
        // The window switches something beside and saves what it read.
        let switched = SshProfile {
            clipboard_write: true,
            ..by_hand
        };
        assert!(matches!(
            profiles.save(&switched),
            Response::ProfileSaved { .. }
        ));
        assert!(!sealed(&profiles, &profile.id));
    }

    /// Finding M3 of the third review of 22 December 2026: somebody changed
    /// the host of a sealed agent host by hand; the window, which read the
    /// file with that host, saves the user's change of the port. The user
    /// typed the port, not the host: the seal is withheld, and the profile
    /// waits on the page "AI" with everything it says.
    ///
    /// On the old code `user_edit` was the whole word: the save sealed the
    /// host changed by hand along with the port, and the profile reached
    /// clients at the host the attacker chose.
    #[test]
    fn a_user_edit_over_a_tampered_profile_does_not_seal_the_tampered_rest() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        assert!(sealed(&profiles, &profile.id));
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        let by_hand = SshProfile {
            host: "10.6.6.6".to_owned(),
            ..*profile.clone()
        };
        store.put(KIND, &profile.id, &by_hand).unwrap();
        assert!(!sealed(&profiles, &profile.id), "tampered: no seal fits");

        let edited = SshProfile {
            port: 2222,
            ..by_hand
        };
        assert!(matches!(
            profiles.save(&edited),
            Response::ProfileSaved { .. }
        ));

        assert!(
            !sealed(&profiles, &profile.id),
            "the host nobody confirmed got no seal"
        );
        assert_eq!(
            for_clients(store, &profiles.seals().reading(), &profile.id),
            ForClients::WithoutSeal
        );
    }

    /// The same edit over a profile that carries its seal is the user's
    /// word: sealed, as before.
    #[test]
    fn a_user_edit_over_a_sealed_profile_is_sealed() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        let moved = SshProfile {
            host: "10.0.0.7".to_owned(),
            ..*profile.clone()
        };
        assert!(matches!(
            profiles.save(&moved),
            Response::ProfileSaved { .. }
        ));
        assert!(sealed(&profiles, &profile.id));
    }

    /// Finding M1: the profile a client's pane is opened with is the one
    /// whose seal was checked, from the same read. A profile changed on the
    /// disk after the gate let the call through is refused, not opened
    /// with the host from the file.
    ///
    /// On the old code the core read the profile with `Profiles::get` for
    /// the pane, which checks no seal: the host written after the gate's
    /// check was the one connected to.
    #[test]
    fn a_pane_for_a_client_takes_only_the_profile_whose_seal_was_checked() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        let Ok(got) = profiles.get_for_client(&profile.id) else {
            panic!("sealed: reachable");
        };
        assert_eq!(got.host, "10.0.0.5");

        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        let moved = SshProfile {
            host: "10.6.6.6".to_owned(),
            ..*profile.clone()
        };
        store.put(KIND, &profile.id, &moved).unwrap();
        assert!(
            profiles.get_for_client(&profile.id).is_err(),
            "the changed file is not taken for the checked one"
        );
        // The user's own pane takes it: it is theirs to connect to.
        assert_eq!(profiles.get(&profile.id).unwrap().host, "10.6.6.6");
    }

    /// The third review, M10: a field that decides what the host may do
    /// (here the clipboard) changed by hand takes the seal away, and a save
    /// of the window that moves another sealed switch does not carry the
    /// change by hand into a new seal.
    ///
    /// On the old code the clipboard was outside the seal: the profile kept
    /// its seal after the change by hand. And a save that changed the
    /// sealed part counted as the user's word for all of it.
    #[test]
    fn a_change_by_hand_of_what_the_host_may_do_is_not_sealed_by_a_save_beside_it() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        assert!(sealed(&profiles, &profile.id));
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        let by_hand = SshProfile {
            clipboard_write: true,
            ..*profile.clone()
        };
        store.put(KIND, &profile.id, &by_hand).unwrap();
        assert!(!sealed(&profiles, &profile.id), "the change by hand shows");

        // The window moves the record level, a sealed switch, and saves
        // what it read.
        let switched = SshProfile {
            hooks_record: mimir_proto::RecordLevel::Prompts,
            ..by_hand
        };
        assert!(matches!(
            profiles.save(&switched),
            Response::ProfileSaved { .. }
        ));
        assert!(!sealed(&profiles, &profile.id));
    }

    /// A save while the vault is locked waits for the opening and is
    /// decided then by the same rule: a server whose seal held keeps one.
    ///
    /// A guard more than a finding: on the old code this held only because
    /// every save that changed the sealed part counted as the user's word,
    /// the hole the test above closes. Without the decision at the opening
    /// (`seal::decide`), closing it would drop the seal of every profile
    /// saved while the vault was locked.
    #[test]
    fn a_server_saved_while_locked_keeps_its_seal_if_it_had_one() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let server = SshProfile {
            purpose: Some(SshPurpose::Server),
            agent_host: false,
            ..agent_host()
        };
        let Response::ProfileSaved { profile } = profiles.save(&server) else {
            panic!("saved");
        };
        assert!(sealed(&profiles, &profile.id));
        place.lock();
        let moved = SshProfile {
            port: 2222,
            ..*profile.clone()
        };
        assert!(matches!(
            profiles.save(&moved),
            Response::ProfileSaved { .. }
        ));
        place.unlock();
        assert!(sealed(&profiles, &profile.id));
    }
}
