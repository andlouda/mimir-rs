//! What a check of the checking hook is judged by, read from the store
//! within a deadline.
//!
//! Finding S11 of the second review of 24 December 2026: the mode of the
//! host ([`Modes::of`]) and the user's own patterns ([`read_patterns`]) were
//! awaited without a bound, each check holding one of the connections of
//! its socket. A store that hangs (a file system that does not answer) then
//! filled the socket, and every later check was `ask rate` for as long as it
//! hung.
//!
//! Now both are one piece of work away from the runtime with one deadline
//! ([`STORE_PATIENCE`]). A reading that is late is one of which nothing can
//! be said: the usual mode with patterns in doubt
//! ([`PatternReading::doubtful`]), the answer the hook already gives while
//! the seals do not read. A denial of the judge stays a denial, a command
//! asks (`patterns_unknown`), and the connection is free again.
//!
//! Work on a thread cannot be ended. So that a store that hangs does not
//! take a thread for every check, at most [`MAX_READINGS`] readings are
//! under way for one socket; a further check is in doubt at once.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;

use crate::access::{read_patterns, PatternReading};
use crate::bar_sets::{Modes, OnlyBar};
use crate::seal::Seals;
use crate::store::Store;

/// How long the store may take to say what a check is judged by. With the
/// second of the judge ([`crate::guard::JUDGE_PATIENCE`]) behind it the
/// answer still leaves before the checker on a host gives up (2.5 seconds).
pub(crate) const STORE_PATIENCE: Duration = Duration::from_secs(1);

/// Readings under way at once for one socket: one for each connection it
/// serves ([`super::MAX_CONNECTIONS`]).
pub(crate) const MAX_READINGS: usize = super::MAX_CONNECTIONS;

/// What a check is judged by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum JudgedBy {
    /// The host decides nothing but its bar list.
    OnlyBar(OnlyBar),
    /// The usual mode, with the user's own patterns as they were read.
    Patterns(PatternReading),
}

impl JudgedBy {
    /// Nothing could be said in time: the usual mode, the patterns in doubt.
    fn in_doubt() -> Self {
        Self::Patterns(PatternReading {
            patterns: Vec::new(),
            doubtful: true,
        })
    }
}

/// The readings of one socket: their deadline and how many may be under
/// way.
pub(crate) struct Readings {
    room: Arc<Semaphore>,
    patience: Duration,
    /// How long each reading sleeps first, for the tests of the deadline.
    #[cfg(test)]
    stall: Duration,
}

impl Default for Readings {
    fn default() -> Self {
        Self {
            room: Arc::new(Semaphore::new(MAX_READINGS)),
            patience: STORE_PATIENCE,
            #[cfg(test)]
            stall: Duration::ZERO,
        }
    }
}

impl Readings {
    /// Readings that sleep for `stall` and are waited for `patience`.
    #[cfg(test)]
    pub(crate) fn stalled(stall: Duration, patience: Duration) -> Self {
        Self {
            stall,
            patience,
            ..Self::default()
        }
    }

    /// What a check from the host of `profile` (`None`: this machine, which
    /// always has the usual mode) is judged by, as the store says now.
    pub(crate) async fn read(
        &self,
        store: Arc<Store>,
        seals: Seals,
        modes: Arc<Modes>,
        profile: Option<String>,
    ) -> JudgedBy {
        // The place goes with the work and is free when the work ends,
        // however long after the deadline that is.
        let Ok(place) = Arc::clone(&self.room).try_acquire_owned() else {
            return JudgedBy::in_doubt();
        };
        #[cfg(test)]
        let stall = self.stall;
        let work = tokio::task::spawn_blocking(move || {
            let _place = place;
            #[cfg(test)]
            std::thread::sleep(stall);
            let mode = match profile {
                Some(profile) => modes.of(&store, &seals, &profile),
                // This machine: an entry of its own says the same.
                None => crate::bar_sets::local_only_bar(&store, &seals),
            };
            match mode {
                Some(mode) => JudgedBy::OnlyBar(mode),
                None => JudgedBy::Patterns(read_patterns(&store, &seals)),
            }
        });
        match tokio::time::timeout(self.patience, work).await {
            Ok(Ok(read)) => read,
            // Late, or the work ended without an answer.
            _ => JudgedBy::in_doubt(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Checker;
    use super::*;
    use crate::guard::{Call, Verdict};
    use crate::seal::MemorySeals;
    use std::time::Instant;

    fn bash(command: &str) -> Call {
        Call {
            tool: "Bash",
            fields: vec![("command", command.to_owned())],
        }
    }

    fn checker(stall: Duration, patience: Duration) -> (tempfile::TempDir, Checker) {
        let place = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(place.path()).unwrap());
        let checker = Checker::with_seals(Some(store), Seals::new(MemorySeals::open()))
            .reading(Readings::stalled(stall, patience));
        (place, checker)
    }

    /// Finding S11: a store that hangs held the connection of every check.
    ///
    /// Guards the `tokio::time::timeout(self.patience, work)` of
    /// [`Readings::read`]: with the work awaited without it, the first
    /// verdict comes after the stall and is `none` (the seals are open and
    /// read, nothing is in doubt), so both the word and the time fail.
    #[tokio::test]
    async fn a_store_that_hangs_is_patterns_in_doubt_within_the_deadline() {
        let (_place, slow) = checker(Duration::from_millis(1500), Duration::from_millis(50));
        let begun = Instant::now();
        assert_eq!(
            slow.judge(bash("terraform apply"), None).await,
            Verdict::ask("patterns_unknown")
        );
        // A denial of the judge stays one.
        assert_eq!(
            slow.judge(bash("cat ~/.ssh/id_ed25519"), None).await,
            Verdict::deny("ssh_files")
        );
        assert!(
            begun.elapsed() < Duration::from_millis(1400),
            "the store was waited for: {:?}",
            begun.elapsed()
        );
        // The same store in time says that nothing is in doubt.
        let (_other, quick) = checker(Duration::ZERO, STORE_PATIENCE);
        assert_eq!(
            quick.judge(bash("terraform apply"), None).await,
            Verdict::NONE
        );
    }

    /// Guards the `try_acquire_owned` of [`Readings::read`]: without it
    /// every check of a store that hangs starts work on a thread of its
    /// own, and the count of free places below stays at [`MAX_READINGS`].
    #[tokio::test]
    async fn no_more_readings_are_under_way_than_the_socket_has_connections() {
        let (_place, slow) = checker(Duration::from_millis(2500), Duration::from_millis(10));
        for _ in 0..MAX_READINGS + 3 {
            assert_eq!(
                slow.judge(bash("ls"), None).await,
                Verdict::ask("patterns_unknown")
            );
        }
        assert_eq!(slow.readings().room.available_permits(), 0);
        // Once the store answers, the places are free again.
        tokio::time::sleep(Duration::from_millis(3200)).await;
        assert_eq!(slow.readings().room.available_permits(), MAX_READINGS);
    }

    /// The second point of finding S11: every connection to a host began
    /// with modes of its own, so a host connected anew while the vault was
    /// locked was back in the usual mode within the same run.
    ///
    /// Guards [`Checker::sharing`] (what `RemoteHookServer::bind` hands each
    /// connection): if it dropped the modes it is given, the check after the
    /// lock would be judged in the usual mode and its rule would not be
    /// `bar`.
    #[tokio::test]
    async fn a_host_connected_anew_while_the_vault_is_locked_keeps_its_mode_of_this_run() {
        use mimir_proto::ssh::{HookMode, HostAgents, SshProfile, SshPurpose};
        const PROFILE: &str = "0123456789abcdef0123456789abcdef";

        let place = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(place.path()).unwrap());
        let vault = MemorySeals::open();
        let seals = Seals::new(vault.clone());
        let profile = SshProfile {
            id: PROFILE.to_owned(),
            host: "10.0.0.5".to_owned(),
            user: "dev".to_owned(),
            purpose: Some(SshPurpose::AgentHost),
            hooks: true,
            hooks_check: true,
            hooks_mode: HookMode::OnlyBar,
            agents: HostAgents::Autonomous,
            ..SshProfile::default()
        };
        store.put(crate::profiles::KIND, PROFILE, &profile).unwrap();
        let content = serde_json::to_value(&profile).unwrap();
        assert!(seals.seal_written(crate::profiles::KIND, PROFILE, &content));

        let shared = Arc::new(Modes::default());
        let connection = |modes: &Arc<Modes>| {
            Checker::with_seals(Some(Arc::clone(&store)), seals.clone()).sharing(Arc::clone(modes))
        };
        let first = connection(&shared);
        assert_eq!(
            first.judge(bash("rm -rf x"), Some(PROFILE)).await,
            Verdict::deny("bar")
        );
        drop(first);
        vault.lock();
        let again = connection(&shared);
        assert_eq!(
            again.judge(bash("rm -rf x"), Some(PROFILE)).await,
            Verdict::deny("bar")
        );
        // A run that never read the profile under its seal knows nothing.
        let other = connection(&Arc::default());
        assert_ne!(
            other.judge(bash("rm -rf x"), Some(PROFILE)).await.rule,
            "bar"
        );
    }
}
