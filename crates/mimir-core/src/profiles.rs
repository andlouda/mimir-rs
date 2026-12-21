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

use crate::ssh_keys::{KeyKind, KeyStore};
use crate::ssh_profile::{check, valid_secret_source};
use crate::store::{Store, StoreError};

/// The kind of the entries in the store.
const KIND: &str = "ssh_profile";

/// The profiles, or why there are none to be had.
#[derive(Clone)]
pub(crate) struct Profiles {
    store: Result<Arc<Store>, String>,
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
        Self { store }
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
        match store.put(KIND, &profile.id, &profile) {
            Ok(_) => Response::ProfileSaved {
                profile: Box::new(profile),
            },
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
            Ok(_) => Response::Done,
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

/// What the stored profile with this id is for, as the gate of the control
/// interface reads it (`crate::access`): `Ok(None)` for a profile that is
/// not there (or was deleted) and for one without a kind; `Err(())` where
/// the entry cannot be read or would not pass the check. Then nothing can
/// be said for it, and the gate refuses as for a server.
pub(crate) fn purpose_in(store: &Store, id: &str) -> Result<Option<SshPurpose>, ()> {
    match store.get::<SshProfile>(KIND, id) {
        Ok(None) | Err(StoreError::InvalidId) => Ok(None),
        Ok(Some(entry)) if entry.deleted.is_some() => Ok(None),
        Ok(Some(entry)) => {
            let stored = entry.value.map(|profile| SshProfile {
                id: entry.id,
                ..profile
            });
            match stored.as_ref().map(check) {
                Some(Ok(profile)) if stored.as_ref() == Some(&profile) => Ok(profile.purpose),
                _ => Err(()),
            }
        }
        Err(_) => Err(()),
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
