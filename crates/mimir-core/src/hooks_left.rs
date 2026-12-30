//! What stays of Mimir's hooks on an SSH host when its profile is deleted or
//! its switch goes off, and that the log says so (`docs/SPEC.md`, "Hooks
//! ausschalten, Profil löschen").
//!
//! This is the one place that decides whether something stays. A profile is
//! deleted by [`crate::profiles::Profiles::delete`] alone, and that takes a
//! [`HooksLeft`]: a new way to delete one cannot forget the question. Before,
//! the log was silent where the host was not reached in the run and where the
//! switch was off already.
//!
//! The line (`hooks_host_left`) is one of a change ([`crate::audit::change`]):
//! it stands before the profile goes, and a second one says if the deletion
//! failed.

use std::sync::Arc;

use mimir_proto::ssh::SshProfile;
use mimir_proto::{ErrorCode, Response};

use crate::audit::change::{Intent, UsersChange};
use crate::audit::{AuditLog, AuditSink};
use crate::security_log::SecurityLog;
use crate::store::Store;

/// What this run knows of Mimir's entries on a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KnownThere {
    /// The settings file was not read in this run, or cannot be read.
    NotKnown,
    /// It was read, and holds nothing of Mimir's.
    Nothing,
    /// It was read and holds entries of Mimir's, or a write of Mimir's was
    /// under way when the connection ended.
    MayStand,
}

/// What the stored profile says of its hooks, as `crate::profiles` reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stored {
    /// There is no such profile: nothing is deleted.
    NoProfile,
    /// Its entry does not read.
    Unreadable,
    /// The switch "report the hooks of this host".
    Switch { on: bool },
}

/// Whether entries of Mimir's stay on the host of a profile, or may. `noted`:
/// the digest of an earlier reading says that something of Mimir's stood
/// there.
fn stay(known: KnownThere, stored: Stored, noted: bool) -> bool {
    if stored == Stored::NoProfile {
        return false;
    }
    match known {
        KnownThere::MayStand => true,
        KnownThere::Nothing => false,
        // An entry that does not read counts as one with hooks.
        KnownThere::NotKnown => noted || stored != Stored::Switch { on: false },
    }
}

/// What a deletion has to know of the hooks on the host, and where it says
/// that they stay.
#[derive(Debug, Clone)]
pub(crate) struct HooksLeft {
    known: KnownThere,
    log: Option<Arc<AuditLog>>,
    /// The run has a log, or was to have one: without a line in it no
    /// profile goes whose hooks stay.
    needs_log: bool,
}

impl HooksLeft {
    /// `hooks`: the log of the hook events, where the other lines about hosts
    /// stand; without it the core's own.
    pub(crate) fn of(known: KnownThere, hooks: Option<Arc<AuditLog>>, core: &SecurityLog) -> Self {
        let log = hooks.or_else(|| core.log());
        Self {
            known,
            needs_log: log.is_some() || core.state().audit.is_some(),
            log,
        }
    }

    /// Deletes the profile, with the line first where hooks stay on its host.
    pub(crate) fn deleting(
        &self,
        store: &Store,
        id: &str,
        stored: Stored,
        delete: impl FnOnce() -> Response,
    ) -> Response {
        if !stay(self.known, stored, crate::ssh::noted_on_host(store, id)) {
            return delete();
        }
        let Some(log) = &self.log else {
            return if self.needs_log {
                not_logged()
            } else {
                delete()
            };
        };
        let deleted = left(id).carry_out(Arc::clone(log), || match delete() {
            Response::Done => Ok(()),
            refused => Err(refused),
        });
        match deleted {
            Ok(Ok(())) => Response::Done,
            Ok(Err(refused)) => refused,
            Err(_) => not_logged(),
        }
    }

    /// The user saved the profile, and no connection of this run is there to
    /// be switched off (`SshHost::log_left` says it for one that is): says
    /// that the hooks stay, where the save switched them off.
    pub(crate) fn switched_off(&self, store: &Store, before: &SshProfile, saved: &SshProfile) {
        let off = !saved.hooks || (saved.is_server() && !before.is_server());
        let noted = || crate::ssh::noted_on_host(store, &saved.id);
        let stored = Stored::Switch { on: before.hooks };
        if !before.hooks || !off || !stay(self.known, stored, noted()) {
            return;
        }
        if let Some(log) = &self.log {
            say_left(log, &saved.id);
        }
    }
}

fn left(profile: &str) -> Intent {
    Intent::new(UsersChange::HooksHostLeft).of_profile(Some(profile.to_owned()))
}

/// The line for hooks that were switched off and stay on the host. Switching
/// off only takes away, so a log that cannot be written does not hold it up:
/// the line that is missing is counted. It waits for the disk.
pub(crate) fn say_left(log: &AuditLog, profile: &str) {
    match left(profile).begin(log) {
        Ok(begun) => begun.succeeded(),
        Err(_) => log.missing(),
    }
}

fn not_logged() -> Response {
    Response::Error {
        code: ErrorCode::LogNotWritten,
        message: "the audit log cannot be written: the profile was not deleted, because Mimir's \
                  hooks stay on its host and nothing would say so"
            .to_owned(),
    }
}

#[cfg(test)]
#[path = "hooks_left_tests.rs"]
mod tests;
