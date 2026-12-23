//! Hosts whose profile has changed since their connection was made.
//!
//! A changed profile gets a host value and connections of its own; the
//! panes that were open go on over the old ones. Once the last of them is
//! gone nobody can use the old connections any more, so they are ended then
//! and the value goes. Until 23 December 2026 every edit of a profile left
//! one behind until Mimir ended, with its connection to the host.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::ssh::SshHost;

/// How often it is looked whether an old host is still used.
const LOOK_EVERY: Duration = Duration::from_millis(500);

pub(crate) struct RetiredHosts {
    /// One task for each: it waits until nobody else holds the host, and
    /// ends its connections.
    ending: JoinSet<()>,
    /// The connections of the hosts in use now, by profile. A profile that
    /// is changed and changed back connects as before the first change: the
    /// connections of that name are the new host's then.
    current: Arc<Mutex<HashMap<String, String>>>,
    /// The core ends: nobody is waited for any more.
    stopping: watch::Sender<bool>,
}

impl RetiredHosts {
    pub(crate) fn new() -> Self {
        Self {
            ending: JoinSet::new(),
            current: Arc::default(),
            stopping: watch::Sender::new(false),
        }
    }

    /// This is the host of its profile from now on.
    pub(crate) fn now_in_use(&self, host: &SshHost) {
        lock(&self.current).insert(
            host.profile_id().to_owned(),
            host.connection_name().to_owned(),
        );
    }

    /// Ends the connections of a host nothing new is opened on, once whoever
    /// still uses it has let go of it. Must be called on the runtime, after
    /// [`Self::now_in_use`] for the host that takes its place.
    pub(crate) fn retire(&mut self, host: Arc<SshHost>) {
        // Those that are done leave nothing here.
        while self.ending.try_join_next().is_some() {}
        let current = Arc::clone(&self.current);
        let mut stopping = self.stopping.subscribe();
        self.ending.spawn(async move {
            let unused = async {
                while Arc::strong_count(&host) > 1 {
                    tokio::time::sleep(LOOK_EVERY).await;
                }
            };
            // The core ends, or is gone.
            let stopped = async {
                let _ = stopping.wait_for(|stopping| *stopping).await;
            };
            tokio::select! {
                () = unused => {}
                () = stopped => {}
            }
            let taken_over = lock(&current)
                .values()
                .any(|name| name == host.connection_name());
            if !taken_over {
                host.disconnect().await;
            }
        });
    }

    /// Ends the connections of all of them now. For the end of the core.
    pub(crate) async fn end_all(&mut self) {
        self.stopping.send_replace(true);
        while self.ending.join_next().await.is_some() {}
    }

    /// How many are not done yet.
    #[cfg(test)]
    fn left(&mut self) -> usize {
        while self.ending.try_join_next().is_some() {}
        self.ending.len()
    }
}

fn lock(current: &Mutex<HashMap<String, String>>) -> MutexGuard<'_, HashMap<String, String>> {
    current.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use mimir_proto::ssh::SshProfile;

    use super::*;
    use crate::ssh::SshClient;

    /// A host of one profile whose `ssh` is a script that writes down how
    /// it was called and says that no connection stands.
    fn host(place: &Path, user: &str) -> Arc<SshHost> {
        let program = place.join("ssh");
        // Written by another process: a program this one has open for
        // writing while another test forks cannot be started for a moment.
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\nexit 255\n",
            log(place).display()
        );
        let written = std::process::Command::new("/bin/sh")
            .args(["-c", "printf %s \"$1\" > \"$0\" && chmod 700 \"$0\""])
            .arg(&program)
            .arg(script)
            .status()
            .unwrap();
        assert!(written.success());
        let profile = SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "target.invalid".to_owned(),
            user: user.to_owned(),
            ..SshProfile::default()
        };
        let client = SshClient {
            program,
            config: Some("/dev/null".into()),
            known_hosts: Some("/nonexistent/known_hosts".into()),
            own_known_hosts: None,
            agent: false,
            control_directory: place.join("c"),
        };
        Arc::new(SshHost::new(profile, client).expect("a good profile"))
    }

    fn log(place: &Path) -> std::path::PathBuf {
        place.join("calls")
    }

    /// How often the shared connection of a host was told to end.
    fn told_to_end(place: &Path, host: &SshHost) -> usize {
        std::fs::read_to_string(log(place))
            .unwrap_or_default()
            .lines()
            .filter(|call| call.contains("-O exit") && call.contains(host.connection_name()))
            .count()
    }

    async fn until_none_left(retired: &mut RetiredHosts) {
        let done = async {
            while retired.left() > 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), done)
            .await
            .expect("nothing is left of a host nobody uses");
    }

    /// Finding S9: every edit of a profile left a host behind for good.
    #[tokio::test]
    async fn a_host_goes_with_its_connection_when_its_last_pane_has_gone() {
        let place = tempfile::tempdir().unwrap();
        let mut retired = RetiredHosts::new();
        let old = host(place.path(), "before");
        let pane = Arc::clone(&old);
        retired.now_in_use(&host(place.path(), "after"));

        retired.retire(old);
        tokio::time::sleep(LOOK_EVERY * 2).await;
        assert_eq!(retired.left(), 1, "a pane still uses it");
        assert_eq!(told_to_end(place.path(), &pane), 0);

        let name = pane.connection_name().to_owned();
        drop(pane);
        until_none_left(&mut retired).await;
        assert_eq!(
            told_to_end(place.path(), &host(place.path(), "before")),
            1,
            "{name}"
        );
    }

    #[tokio::test]
    async fn a_profile_changed_back_keeps_the_connection_it_has_again() {
        let place = tempfile::tempdir().unwrap();
        let mut retired = RetiredHosts::new();
        let first = host(place.path(), "dev");
        let again = host(place.path(), "dev");
        assert_eq!(first.connection_name(), again.connection_name());
        retired.now_in_use(&again);

        retired.retire(first);

        until_none_left(&mut retired).await;
        assert_eq!(told_to_end(place.path(), &again), 0);
    }

    #[tokio::test]
    async fn the_end_of_the_core_waits_for_no_pane() {
        let place = tempfile::tempdir().unwrap();
        let mut retired = RetiredHosts::new();
        let old = host(place.path(), "before");
        retired.retire(Arc::clone(&old));

        tokio::time::timeout(Duration::from_secs(20), retired.end_all())
            .await
            .expect("ended in time");
        assert_eq!(told_to_end(place.path(), &old), 1);
    }
}
