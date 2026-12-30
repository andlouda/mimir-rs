//! A change Mimir makes for the user, as the log tells of it
//! (`docs/SPEC.md`, "Das Protokoll des Kerns").
//!
//! Nothing happens that the log does not know of: the entry stands before
//! the change is made. But then it says "done" of a change that may still
//! fail. So whoever writes one of these words owes the log a second entry
//! with the same word if the change came to nothing.
//!
//! The words are a type of their own, [`UsersChange`], and the ordinary way
//! into the log refuses them ([`super::AuditSink::record`]). What writes them
//! is a [`ChangeLine`], which only this module can make, and it makes one for
//! an [`Intent`] whose first entry is on disk. What comes back, [`Begun`],
//! writes the second entry when it is dropped, unless it was told that the
//! change was made: an early return, a panic or a task that is dropped
//! cannot leave it out.
//!
//! A second entry that cannot be written is counted, and the window says so
//! ([`super::AuditSink::missing`]).

use std::ops::Deref;
use std::sync::Arc;

use mimir_proto::control::RefusalCode;
use tokio::runtime::Handle;

use super::{AuditEntry, AuditError, AuditLog, AuditOutcome, AuditSink, LOGIN, LOGIN_CLIENT, USER};

/// The words, each once: the type, its list and its words cannot differ.
macro_rules! users_changes {
    ($($(#[$about:meta])* $name:ident = $word:expr,)*) => {
        /// A change of the user's whose entry stands before the change is
        /// made.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum UsersChange {
            $($(#[$about])* $name,)*
        }

        impl UsersChange {
            /// Every one of them.
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];

            /// Its word in the log.
            pub const fn word(self) -> &'static str {
                match self {
                    $(Self::$name => $word,)*
                }
            }
        }
    };
}

users_changes! {
    /// A settings file of Claude Code on this machine was written
    /// (`crate::claude_hooks`): the user's or Mimir's own.
    HooksUserWritten = "hooks_user_written",
    HooksMimirWritten = "hooks_mimir_written",
    HooksUserRecommendedOn = "hooks_user_recommended_on",
    HooksUserRecommendedOff = "hooks_user_recommended_off",
    HooksMimirRecommendedOn = "hooks_mimir_recommended_on",
    HooksMimirRecommendedOff = "hooks_mimir_recommended_off",
    HooksUserCheckingOn = "hooks_user_checking_on",
    HooksUserCheckingOff = "hooks_user_checking_off",
    HooksMimirCheckingOn = "hooks_mimir_checking_on",
    HooksMimirCheckingOff = "hooks_mimir_checking_off",
    /// The same on an SSH host, with its profile; and what a removal takes
    /// away beside the file.
    HooksHostRecommendedOn = "hooks_host_recommended_on",
    HooksHostRecommendedOff = "hooks_host_recommended_off",
    HooksHostCleared = "hooks_host_cleared",
    /// A profile was deleted, or its switch went off, and Mimir's hooks stay
    /// on its host (`crate::hooks_left`).
    HooksHostLeft = "hooks_host_left",
    /// The record of the agents (`crate::record`).
    RecordDeleted = "record_deleted",
    RecordLocalOff = "record_local_off",
    RecordLocalActions = "record_local_actions",
    RecordLocalPrompts = "record_local_prompts",
    RecordPlainSealed = crate::record::PLAIN_SEALED_WORD,
    RecordPlainRemoved = crate::record::PLAIN_REMOVED_WORD,
    /// The vault, the key of the record in it, and the seals.
    VaultExported = "vault_exported",
    VaultImported = "vault_imported",
    VaultAutoLockChanged = "vault_auto_lock_changed",
    VaultRecordKeyAnew = crate::record::KEY_ANEW_WORD,
    SealsStartedAnew = "seals_started_anew",
    /// In the log of the logins: a key of Mimir's was deleted, and a stored
    /// secret was given to `ssh`.
    SshKeyDeleted = "ssh_key_deleted",
    LoginSecretGiven = "login_secret_given",
}

impl UsersChange {
    /// The one with this word.
    pub fn of_word(word: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|change| change.word() == word)
    }

    /// The role and the client of its entries.
    fn whose(self) -> (&'static str, &'static str) {
        match self {
            Self::SshKeyDeleted | Self::LoginSecretGiven => (LOGIN, LOGIN_CLIENT),
            _ => (USER, crate::access::WINDOW),
        }
    }
}

/// A line about one of these changes. Only this module makes one.
#[derive(Debug, Clone)]
pub struct ChangeLine {
    entry: AuditEntry,
    keyring: Option<String>,
}

impl ChangeLine {
    pub fn entry(&self) -> &AuditEntry {
        &self.entry
    }

    /// The program that answered as the system's keyring, beside a secret
    /// that was given from there.
    pub fn keyring(&self) -> Option<&str> {
        self.keyring.as_deref()
    }
}

/// A change that is about to be made, with what stands beside its word.
/// Nothing is written before [`Intent::begin`].
#[derive(Debug, Clone)]
pub struct Intent(ChangeLine);

impl Intent {
    pub fn new(change: UsersChange) -> Self {
        let (role, client) = change.whose();
        Self(ChangeLine {
            entry: AuditEntry {
                time: crate::hook_server::now_ms(),
                role,
                client: client.to_owned(),
                tool: change.word(),
                level: None,
                pane: None,
                profile: None,
                key: None,
                size: None,
                address: None,
                allowed_by: None,
                named: false,
                outcome: AuditOutcome::Done,
                local_port: None,
                remote_port: None,
                ssh_key: None,
            },
            keyring: None,
        })
    }

    /// With the time of the user's action.
    pub fn at(mut self, time: u64) -> Self {
        self.0.entry.time = time;
        self
    }

    pub fn of_pane(mut self, pane: Option<u64>) -> Self {
        self.0.entry.pane = pane;
        self
    }

    /// The id of an SSH profile.
    pub fn of_profile(mut self, profile: Option<String>) -> Self {
        self.0.entry.profile = profile;
        self
    }

    /// The id of an SSH key of Mimir's.
    pub fn of_key(mut self, key: &str) -> Self {
        self.0.entry.ssh_key = Some(key.to_owned());
        self
    }

    pub fn answered_by(mut self, keyring: Option<String>) -> Self {
        self.0.keyring = keyring;
        self
    }

    /// Writes the first entry. Where that fails nothing may be changed. It
    /// waits for the disk.
    pub fn begin<S>(self, log: S) -> Result<Begun<S>, AuditError>
    where
        S: Deref,
        S::Target: AuditSink,
    {
        log.record_change(&self.0)?;
        // What stands if nobody says what came of it.
        let mut second = self.0;
        second.entry.outcome = AuditOutcome::Unknown;
        Ok(Begun {
            log,
            second: Some(second),
        })
    }

    /// Writes the first entry, makes the change, and says so if it failed.
    /// The outer error: the entry could not be written, and nothing was done.
    pub fn carry_out<S, T, E>(
        self,
        log: S,
        change: impl FnOnce() -> Result<T, E>,
    ) -> Result<Result<T, E>, AuditError>
    where
        S: Deref,
        S::Target: AuditSink,
    {
        let begun = self.begin(log)?;
        let done = change();
        match &done {
            Ok(_) => begun.succeeded(),
            Err(_) => begun.failed(),
        }
        Ok(done)
    }
}

/// A change whose first entry stands. Dropped, it writes the second one:
/// "failed" after [`Begun::failed`], "not known" where nobody said anything,
/// and none after [`Begun::succeeded`].
#[must_use = "dropped at once, the log says that nobody knows what came of the change"]
pub struct Begun<S>
where
    S: Deref,
    S::Target: AuditSink,
{
    log: S,
    second: Option<ChangeLine>,
}

impl<S> Begun<S>
where
    S: Deref,
    S::Target: AuditSink,
{
    /// The change was made: the first entry says so already.
    pub fn succeeded(mut self) {
        self.second = None;
    }

    /// The change came to nothing, or not to all it was to be.
    pub fn failed(mut self) {
        if let Some(second) = &mut self.second {
            // As for a host key that could not be removed.
            second.entry.outcome = AuditOutcome::Refused(RefusalCode::Busy);
        }
    }

    /// Nobody can say what came of it.
    pub fn not_known(self) {}
}

impl<S> Drop for Begun<S>
where
    S: Deref,
    S::Target: AuditSink,
{
    fn drop(&mut self) {
        if let Some(mut second) = self.second.take() {
            second.entry.time = crate::hook_server::now_ms();
            if self.log.record_change(&second).is_err() {
                self.log.missing();
            }
        }
    }
}

/// The same for a change made on a task of the runtime: no entry is written
/// on a thread of the core.
#[must_use = "dropped at once, the log says that nobody knows what came of the change"]
pub(crate) struct BegunAside(Option<Begun<Arc<AuditLog>>>);

impl BegunAside {
    /// Writes the first entry. `None` where that failed, and then nothing may
    /// be changed.
    pub(crate) async fn begin(intent: Intent, log: &Arc<AuditLog>) -> Option<Self> {
        let log = Arc::clone(log);
        // Where nobody waits for it any more, what it gives back is dropped
        // and writes the second entry.
        tokio::task::spawn_blocking(move || intent.begin(log))
            .await
            .ok()?
            .ok()
            .map(|begun| Self(Some(begun)))
    }

    pub(crate) fn succeeded(mut self) {
        if let Some(begun) = self.0.take() {
            begun.succeeded();
        }
    }

    /// Done once the log has heard of it.
    pub(crate) async fn failed(mut self) {
        if let Some(begun) = self.0.take() {
            let _ = tokio::task::spawn_blocking(move || begun.failed()).await;
        }
    }

    pub(crate) async fn not_known(mut self) {
        if let Some(begun) = self.0.take() {
            let _ = tokio::task::spawn_blocking(move || begun.not_known()).await;
        }
    }
}

impl Drop for BegunAside {
    fn drop(&mut self) {
        let Some(begun) = self.0.take() else {
            return;
        };
        match Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(move || drop(begun))),
            // The runtime is gone: here and now.
            Err(_) => drop(begun),
        }
    }
}

#[cfg(test)]
#[path = "change_tests.rs"]
mod tests;
