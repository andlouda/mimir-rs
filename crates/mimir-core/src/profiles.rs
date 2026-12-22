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

use crate::seal::Seals;
use crate::ssh_keys::{KeyKind, KeyStore};
use crate::ssh_profile::{check, valid_secret_source};
use crate::store::{Store, StoreError};

/// Why a profile that reaches more is not saved while the vault is locked.
pub const VAULT_FOR_PROFILE: &str = "the vault is locked: what a profile that is no server is \
    for and where it leads is kept with a seal of the vault, so open the vault first";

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
        // What the profile was before, and whether this save changes what
        // it is for, where it leads or what its agents are: the part the
        // seal is made over (`docs/SPEC.md`, "Siegel über Einträge, die
        // Rechte geben oder etwas verbergen").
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
        let grants = profile.purpose != Some(SshPurpose::Server);
        // While the vault cannot be opened for seals, a save that makes a
        // profile reach more is refused, with what to do: it would count
        // as a server until the vault opens, unlike what the user chose.
        if needs_kind && grants && changed && self.seals.state().waits_for_vault() {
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
                if let (true, Ok(shared)) = (needs_kind, self.store.as_ref()) {
                    self.seals.after_write(
                        shared,
                        KIND,
                        &profile.id,
                        before.as_ref(),
                        grants,
                        changed,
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

/// How the gate of the control interface finds a stored profile
/// (`crate::access`), from one read of its entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoredPurpose {
    /// The store has no live entry of this id: there never was one, it
    /// was deleted (its tombstone), or the id is no id. Nothing can be
    /// said for it; what of it still lives (a pane, a forward) is kept
    /// from clients, as for a server.
    Absent,
    /// The entry cannot be read or would not pass the check: nothing can
    /// be said for it, and the gate refuses as for a server.
    Unreadable,
    /// A live entry that passes the check, with what it says it is for
    /// (`None`: no kind chosen).
    Live(Option<SshPurpose>),
}

/// What the stored profile with this id is for, as the gate of the control
/// interface reads it (`crate::access`). Absence is said as such, never as
/// "no kind": a reader that forgot it would read a deleted profile as one
/// that reaches its host.
pub(crate) fn purpose_in(store: &Store, id: &str) -> StoredPurpose {
    match store.get::<SshProfile>(KIND, id) {
        Ok(None) | Err(StoreError::InvalidId) => StoredPurpose::Absent,
        Ok(Some(entry)) if entry.deleted.is_some() => StoredPurpose::Absent,
        Ok(Some(entry)) => {
            let stored = entry.value.map(|profile| SshProfile {
                id: entry.id,
                ..profile
            });
            match stored.as_ref().map(check) {
                Some(Ok(profile)) if stored.as_ref() == Some(&profile) => {
                    StoredPurpose::Live(profile.purpose)
                }
                _ => StoredPurpose::Unreadable,
            }
        }
        Err(_) => StoredPurpose::Unreadable,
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
    use crate::seal::{MemorySeals, Reading};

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
            Reading::Open(opened) => opened.entry_holds(store, KIND, id),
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
}
