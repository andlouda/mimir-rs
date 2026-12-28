//! What the core tells the system's keyring about its panes, and what it
//! writes down of a keyring that was not used
//! ([`crate::keyring::KeyringGuard`], finding KR-M1).

use std::sync::{Arc, Mutex, PoisonError};

use mimir_proto::control::RefusalCode;
use mimir_proto::{KeyringOwner, KeyringStanding};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::audit::{AuditEntry, AuditLog, AuditOutcome, KEYRING_FROM_PANE, KEYRING_UNREAD};
use crate::host::{Host, HostError};
use crate::keyring::KeyringGuard;

/// The core's side of the guard.
pub(crate) struct CoreGuard {
    /// This machine, whose tmux server keeps the sessions of panes.
    host: Arc<dyn Host>,
    /// The runtime of the core: the keyring asks from a thread of its own.
    runtime: Handle,
    /// The core's own log, if this run has one.
    log: Option<Arc<AuditLog>>,
    /// The owner written down last: pages ask every few seconds, and one
    /// owner is one entry.
    written: Mutex<Option<KeyringOwner>>,
}

impl CoreGuard {
    /// Called on the runtime of the core.
    pub(crate) fn new(host: Arc<dyn Host>, log: Option<Arc<AuditLog>>) -> Self {
        Self {
            host,
            runtime: Handle::current(),
            log,
            written: Mutex::new(None),
        }
    }
}

impl KeyringGuard for CoreGuard {
    fn session_roots(&self) -> oneshot::Receiver<Option<Vec<u32>>> {
        let (reply, answer) = oneshot::channel();
        let host = Arc::clone(&self.host);
        self.runtime.spawn(async move {
            let _ = reply.send(session_roots_on(host.as_ref()).await);
        });
        answer
    }

    fn refused(&self, owner: &KeyringOwner) {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if written.as_ref() == Some(owner) {
            return;
        }
        let Some(log) = &self.log else {
            return;
        };
        let tool = match owner.standing {
            KeyringStanding::Pane => KEYRING_FROM_PANE,
            KeyringStanding::Unread => KEYRING_UNREAD,
            KeyringStanding::Outside => return,
        };
        let entry = AuditEntry {
            outcome: AuditOutcome::Refused(RefusalCode::Barred),
            ..crate::vault_lock::vault_entry(tool)
        };
        // The keyring is not used whether the entry is written or not; one
        // that could not be written is tried again the next time.
        if log.record_with_keyring(&entry, &owner.program).is_ok() {
            *written = Some(owner.clone());
        }
    }
}

/// The first processes of the sessions this machine keeps for Mimir, and
/// the tmux server above them: a pane somebody splits inside a session
/// descends from the server and not from the first process.
///
/// A machine without tmux has no sessions. A server that does not answer,
/// or a session whose process it does not name, is `None`: then nobody can
/// say what belongs to a pane.
async fn session_roots_on(host: &dyn Host) -> Option<Vec<u32>> {
    let details = match host.session_details().await {
        Ok(details) => details,
        Err(HostError::NotSupported(_)) => return Some(Vec::new()),
        Err(_) => return None,
    };
    let mut roots = Vec::new();
    for session in details.sessions {
        let first = session.first?;
        roots.push(first);
        // Never the first process of the system or this one: a session
        // whose server ended has another parent than a server.
        let parent = crate::lineage::seen_in_proc(first).map(|seen| seen.parent);
        if let Some(server) = parent.filter(|parent| *parent > 1 && *parent != std::process::id()) {
            if !roots.contains(&server) {
                roots.push(server);
            }
        }
    }
    Some(roots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Answer, Capabilities, Session, SessionDetail, SessionDetails, SessionSpec};

    /// A machine whose tmux says this of the first processes of its
    /// sessions. Nothing runs on it.
    struct Machine(Box<dyn Fn() -> Result<Vec<Option<u32>>, HostError> + Send + Sync>);

    fn machine(
        says: impl Fn() -> Result<Vec<Option<u32>>, HostError> + Send + Sync + 'static,
    ) -> Machine {
        Machine(Box::new(says))
    }

    impl Host for Machine {
        fn name(&self) -> String {
            "machine".to_owned()
        }

        fn capabilities(&self) -> Answer<'_, Capabilities> {
            Box::pin(async { Capabilities::default() })
        }

        fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
            Err(HostError::NotSupported("open anything"))
        }

        fn sessions(&self) -> Answer<'_, Vec<String>> {
            Box::pin(async { Vec::new() })
        }

        fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
            Box::pin(async { Ok(()) })
        }

        fn session_details(&self) -> Answer<'_, Result<SessionDetails, HostError>> {
            Box::pin(async {
                let firsts = (self.0)()?;
                Ok(SessionDetails {
                    now: Some(1),
                    sessions: firsts
                        .into_iter()
                        .enumerate()
                        .map(|(number, first)| SessionDetail {
                            name: format!("mimir-{number}"),
                            created: Some(1),
                            first,
                            attached: Some(false),
                        })
                        .collect(),
                })
            })
        }
    }

    fn owner(process: u32, standing: KeyringStanding) -> KeyringOwner {
        KeyringOwner {
            process: Some(process),
            program: "/usr/bin/not-a-keyring".to_owned(),
            standing,
        }
    }

    /// The sessions are told with the server above them, a machine without
    /// tmux has none, and what cannot be said is not "none".
    ///
    /// Would fail if: `session_roots_on` told an error as an empty list.
    #[tokio::test]
    async fn sessions_that_are_not_known_are_not_taken_for_none() {
        // A process under another one: what tmux and its session are.
        let mut child = std::process::Command::new("sh")
            .args(["-c", "sleep 60 & echo $!; wait"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(
            &mut std::io::BufReader::new(child.stdout.take().unwrap()),
            &mut line,
        )
        .unwrap();
        let first: u32 = line.trim().parse().unwrap();
        let told = session_roots_on(&machine(move || Ok(vec![Some(first)]))).await;
        assert_eq!(told, Some(vec![first, child.id()]));
        let sleeper = rustix::process::Pid::from_raw(i32::try_from(first).unwrap()).unwrap();
        rustix::process::kill_process(sleeper, rustix::process::Signal::TERM).unwrap();
        child.wait().unwrap();

        let without = machine(|| Err(HostError::NotSupported("say more")));
        assert_eq!(session_roots_on(&without).await, Some(Vec::new()));
        let silent = machine(|| Err(HostError::Spawn("in time".to_owned())));
        assert_eq!(session_roots_on(&silent).await, None);
        let unnamed = machine(|| Ok(vec![Some(4_000_000_000), None]));
        assert_eq!(session_roots_on(&unnamed).await, None);
    }

    /// The same mistake as finding N3 of the review of 27 December 2026, asked
    /// of the real tmux: a socket it may not reach is no word about sessions,
    /// one that is not there is.
    ///
    /// Would fail if: every "no" of tmux counted as "no session"
    /// (`LocalHost::session_details`), and a keyring that runs in a pane were
    /// used.
    #[tokio::test]
    async fn a_tmux_that_may_not_be_reached_does_not_say_that_there_is_no_session() {
        use std::os::unix::fs::PermissionsExt;
        let Some(_) = mimir_testkit::programs::need("tmux") else {
            return;
        };
        if rustix::process::geteuid().is_root() {
            return;
        }
        let place = tempfile::tempdir().unwrap();
        let shut = place.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        let tmux = crate::TmuxServer {
            socket: crate::TmuxSocket::Path(shut.join("tmux.socket")),
            ..crate::TmuxServer::default()
        };
        let host = crate::host::LocalHost::new("/bin/sh".into(), tmux, Vec::new());
        assert_eq!(session_roots_on(&host).await, Some(Vec::new()));
        let mode = |mode| std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(mode));
        mode(0o000).unwrap();
        let told = session_roots_on(&host).await;
        mode(0o700).unwrap();
        assert_eq!(told, None);
    }

    /// A keyring that was not used is one entry with its program, however
    /// often a page asks; another owner is another entry.
    ///
    /// Would fail if: `CoreGuard::refused` wrote nothing, or an entry every
    /// time.
    #[tokio::test]
    async fn a_keyring_that_is_not_used_is_one_entry_with_its_program() {
        let place = tempfile::tempdir().unwrap();
        let log = Arc::new(AuditLog::open(&place.path().join("hooks")).unwrap());
        let guard = CoreGuard::new(Arc::new(machine(|| Ok(Vec::new()))), Some(Arc::clone(&log)));
        for _ in 0..3 {
            guard.refused(&owner(40, KeyringStanding::Pane));
        }
        guard.refused(&owner(41, KeyringStanding::Unread));
        let read = log.recent(10).unwrap();
        assert_eq!(read.damaged, 0);
        let written: Vec<(&str, Option<&str>)> = read
            .entries
            .iter()
            .map(|entry| (entry.tool.as_str(), entry.keyring.as_deref()))
            .collect();
        assert_eq!(
            written,
            [
                (KEYRING_FROM_PANE, Some("/usr/bin/not-a-keyring")),
                (KEYRING_UNREAD, Some("/usr/bin/not-a-keyring")),
            ]
        );
    }
}
