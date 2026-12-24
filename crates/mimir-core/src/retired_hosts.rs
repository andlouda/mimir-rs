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
    /// it was called and says that no connection stands. Before its words
    /// it writes which socket its `ControlPath` leads to, as device and
    /// inode: no call names a connection by a path any more, and
    /// `/proc/<holder>/fd/1` says nothing to a reader.
    fn host(place: &Path, user: &str) -> Arc<SshHost> {
        let program = place.join("ssh");
        // Written by another process: a program this one has open for
        // writing while another test forks cannot be started for a moment.
        let script = format!(
            "#!/bin/sh\npath=\nfor word; do case $word in ControlPath=*) path=${{word#ControlPath=}};; esac; done\n\
             echo \"$(stat -L -c %d:%i \"$path\" 2>/dev/null) $*\" >> '{}'\nexit 255\n",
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

    /// How often a shared connection was told to end by the `ssh` of this
    /// place, whichever it was.
    fn told_to_end(place: &Path) -> usize {
        std::fs::read_to_string(log(place))
            .unwrap_or_default()
            .lines()
            .filter(|call| call.contains("-O exit"))
            .count()
    }

    /// The socket of a connection as the script in the place of `ssh`
    /// writes it: device and inode.
    fn socket_at(path: &Path) -> String {
        use std::os::unix::fs::MetadataExt;
        let found = std::fs::metadata(path).expect("the socket stands");
        format!("{}:{}", found.dev(), found.ino())
    }

    /// How often exactly this connection was told to end: the call led to
    /// this socket. A call that leads nowhere (`ControlPath=none`) or to the
    /// socket of another host does not count.
    fn told_to_end_at(place: &Path, socket: &str) -> usize {
        std::fs::read_to_string(log(place))
            .unwrap_or_default()
            .lines()
            .filter(|call| call.contains("-O exit") && call.starts_with(&format!("{socket} ")))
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
        let new = host(place.path(), "after");
        // Each has a connection of this run: the one of the old host is to
        // be told to end, and no other (the names no longer say which; the
        // review of the patch asked for this proof back).
        let (_old_master, old_socket) = old.stand_in_connection(0).await;
        let (_new_master, new_socket) = new.stand_in_connection(0).await;
        let (old_socket, new_socket) = (socket_at(&old_socket), socket_at(&new_socket));
        assert_ne!(old_socket, new_socket);
        let pane = Arc::clone(&old);
        retired.now_in_use(&new);

        retired.retire(old);
        tokio::time::sleep(LOOK_EVERY * 2).await;
        assert_eq!(retired.left(), 1, "a pane still uses it");
        assert_eq!(told_to_end(place.path()), 0);

        drop(pane);
        until_none_left(&mut retired).await;
        assert_eq!(told_to_end(place.path()), 1);
        assert_eq!(told_to_end_at(place.path(), &old_socket), 1);
        assert_eq!(told_to_end_at(place.path(), &new_socket), 0);
        assert!(new.has_connection(0), "the host in use keeps its own");
    }

    #[tokio::test]
    async fn a_profile_changed_back_keeps_the_connection_it_has_again() {
        let place = tempfile::tempdir().unwrap();
        let mut retired = RetiredHosts::new();
        let first = host(place.path(), "dev");
        let again = host(place.path(), "dev");
        assert_eq!(first.connection_name(), again.connection_name());
        let (_master, _) = first.stand_in_connection(0).await;
        retired.now_in_use(&again);

        retired.retire(first);

        until_none_left(&mut retired).await;
        assert_eq!(told_to_end(place.path()), 0);
        assert!(again.has_connection(0), "it is the same connection");
    }

    #[tokio::test]
    async fn the_end_of_the_core_waits_for_no_pane() {
        let place = tempfile::tempdir().unwrap();
        let mut retired = RetiredHosts::new();
        let old = host(place.path(), "before");
        let (_master, socket) = old.stand_in_connection(0).await;
        let socket = socket_at(&socket);
        retired.retire(Arc::clone(&old));

        tokio::time::timeout(Duration::from_secs(20), retired.end_all())
            .await
            .expect("ended in time");
        assert_eq!(told_to_end(place.path()), 1);
        assert_eq!(told_to_end_at(place.path(), &socket), 1);
    }

    /// Review of the patch, S8: `disconnect` forgot a connection two
    /// seconds after `-O exit`, also where the master had not ended. A
    /// master that could not be told to end was then unreachable for the
    /// rest of the run. Here `ssh` fails at `-O exit` and says of `-O check`
    /// what the test tells it to.
    ///
    /// Fails where `disconnect` forgets a connection whose master still
    /// answers, or keeps one whose master does not.
    #[tokio::test]
    async fn a_master_that_was_not_told_to_end_and_still_answers_is_not_forgotten() {
        let place = tempfile::tempdir().unwrap();
        let old = host(place.path(), "before");
        // Says "it stands" to a check while this file is there.
        let answers = place.path().join("ssh.answers");
        let script = std::fs::read_to_string(place.path().join("ssh")).unwrap();
        let script = script.replace(
            "exit 255\n",
            &format!(
                "case \" $* \" in *\" -O check \"*) [ -e '{}' ] && exit 0;; esac\nexit 255\n",
                answers.display()
            ),
        );
        let written = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                "printf %s \"$1\" > \"$0.new\" && chmod 700 \"$0.new\" && mv \"$0.new\" \"$0\"",
            ])
            .arg(place.path().join("ssh"))
            .arg(script)
            .status()
            .unwrap();
        assert!(written.success());
        let (_master, socket) = old.stand_in_connection(0).await;

        std::fs::write(&answers, "").unwrap();
        old.disconnect().await;
        assert_eq!(told_to_end_at(place.path(), &socket_at(&socket)), 1);
        assert!(old.has_connection(0), "it still answers");
        assert!(socket.exists());

        // It answers no more: now nothing is left of it.
        std::fs::remove_file(&answers).unwrap();
        old.disconnect().await;
        assert!(!old.has_connection(0));
        assert!(!socket.exists(), "what it left behind is taken away");
    }
}
