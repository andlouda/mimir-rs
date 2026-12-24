//! What the tests of a login with stored secrets have in common
//! (`askpass_ssh.rs`, `askpass_chain.rs`): an SSH server of the test's own on
//! 127.0.0.1 with throwaway keys, and a core whose password helper is the
//! built program.

// Each of the two uses a part of it.
#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use mimir_core::askpass::{self, AskpassListener};
use mimir_core::audit::{AuditLog, ReadOutcome};
use mimir_core::ssh::SshClient;
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{ConnectFailure, SshAuth, SshProfile, SshPurpose};
use mimir_proto::{Event, Exit, PaneId, Request, Response, SecretSlot, SecretText};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

pub const PATIENCE: Duration = Duration::from_secs(30);
pub const SSHD: &str = "/usr/sbin/sshd";
pub const MASTER: &str = "a master password of the test";

/// An SSH server for one test whose user key has a passphrase.
pub struct Server {
    pub directory: tempfile::TempDir,
    pub port: u16,
    pub user: String,
    pub passphrase: String,
    pub sshd: std::process::Child,
}

impl Server {
    pub fn start(passphrase: &str) -> Option<Self> {
        Self::start_configured(passphrase, |_, _| String::new())
    }

    /// With more lines for the configuration of the server, made from the
    /// directory of the server and the name of the user.
    pub fn start_configured(
        passphrase: &str,
        more: impl Fn(&Path, &str) -> String,
    ) -> Option<Self> {
        if !Path::new(SSHD).exists() || Command::new("ssh-keygen").arg("-?").output().is_err() {
            eprintln!("skipped: sshd or ssh-keygen is not installed");
            return None;
        }
        let directory = tempfile::tempdir().expect("a temporary directory");
        let at = |name: &str| directory.path().join(name);
        for (key, secret) in [("host_key", ""), ("user_key", passphrase)] {
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-C", "test", "-N", secret, "-f"])
                .arg(at(key))
                .status()
                .expect("ssh-keygen runs");
            assert!(made.success());
        }
        std::fs::copy(at("user_key.pub"), at("authorized_keys")).unwrap();
        for private in ["home", "control", "tmux", "run"] {
            std::fs::create_dir(at(private)).unwrap();
            std::fs::set_permissions(at(private), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let user = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout)
            .unwrap()
            .trim()
            .to_owned();
        let log = std::fs::File::create(at("sshd.log")).unwrap();
        let d = directory.path().display().to_string();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host_key\nPidFile {d}/sshd.pid\n\
             AuthorizedKeysFile {d}/authorized_keys\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPrintMotd no\n\
             PrintLastLog no\nSetEnv HOME={d}/home TMUX_TMPDIR={d}/tmux \
             PATH=/usr/local/bin:/usr/bin:/bin\n{}",
            more(directory.path(), &user)
        );
        std::fs::write(at("sshd_config"), config).unwrap();
        let sshd = Command::new("/bin/sh")
            .arg("-c")
            .arg(format!(
                "(sleep 600; kill -TERM 0) >/dev/null 2>&1 & exec {SSHD} -D -e -f \"$0\""
            ))
            .arg(at("sshd_config"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .process_group(0)
            .spawn()
            .expect("sshd starts");
        let server = Self {
            directory,
            port,
            user,
            passphrase: passphrase.to_owned(),
            sshd,
        };
        server.know_host_key();
        for _ in 0..100 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Some(server);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("sshd does not answer");
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    pub fn know_host_key(&self) {
        let host_key = std::fs::read_to_string(self.path("host_key.pub")).unwrap();
        let mut words = host_key.split_whitespace();
        let line = format!(
            "[127.0.0.1]:{} {} {}\n",
            self.port,
            words.next().unwrap(),
            words.next().unwrap()
        );
        std::fs::write(self.path("known_hosts"), line).unwrap();
    }

    pub fn client(&self) -> SshClient {
        SshClient {
            program: "ssh".into(),
            config: Some("/dev/null".into()),
            known_hosts: Some(self.path("known_hosts")),
            own_known_hosts: None,
            agent: false,
            control_directory: self.path("control"),
        }
    }

    pub fn profile(&self, tmux: bool) -> SshProfile {
        SshProfile {
            id: String::new(),
            host: "127.0.0.1".to_owned(),
            port: self.port,
            user: self.user.clone(),
            auth: SshAuth::Key,
            key_path: self.path("user_key").to_string_lossy().into_owned(),
            tmux,
            // A new profile says what it is for; a host for agents, so
            // that its panes are not isolated.
            purpose: Some(SshPurpose::AgentHost),
            ..SshProfile::default()
        }
    }

    pub fn logins(&self) -> usize {
        std::fs::read_to_string(self.path("sshd.log"))
            .unwrap_or_default()
            .matches("Accepted publickey")
            .count()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let sockets = std::fs::read_dir(self.path("control"))
            .into_iter()
            .flatten()
            .flatten();
        for socket in sockets {
            let _ = Command::new("ssh")
                .args(["-F", "/dev/null", "-o"])
                .arg(format!("ControlPath={}", socket.path().display()))
                .args(["-O", "exit", "--", "127.0.0.1"])
                .stderr(Stdio::null())
                .status();
        }
        let _ = Command::new("tmux")
            .args(["-L", "mimir", "-f", "/dev/null", "kill-server"])
            .env("TMUX_TMPDIR", self.path("tmux"))
            .env_remove("TMUX")
            .stderr(Stdio::null())
            .status();
        let _ = Command::new("kill")
            .args(["-TERM", "--", &format!("-{}", self.sshd.id())])
            .stderr(Stdio::null())
            .status();
        let _ = self.sshd.wait();
    }
}

/// The program `mimir`, which `ssh` starts as its helper.
pub fn program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mimir"))
}

/// A core with a vault and the socket of the helper, beside the server.
pub struct Mimir {
    pub core: Core,
    pub events: Receiver<Event>,
    pub data: tempfile::TempDir,
}

impl Mimir {
    pub fn audit(&self) -> PathBuf {
        self.data.path().join("audit")
    }

    /// What the log of the logins holds: the tool, the profile and the
    /// outcome of each entry, the oldest first.
    pub fn logged(&self) -> Vec<(String, Option<String>, ReadOutcome)> {
        let directory = self.audit().join(askpass::LOG_DIRECTORY);
        if !directory.exists() {
            return Vec::new();
        }
        AuditLog::open(&directory)
            .and_then(|log| log.recent(100))
            .expect("the log reads")
            .entries
            .into_iter()
            .map(|entry| (entry.tool, entry.profile, entry.outcome))
            .collect()
    }
}

pub fn mimir_for(server: &Server) -> Mimir {
    mimir_with(server, server.client())
}

/// The same with this SSH client.
pub fn mimir_with(server: &Server, client: SshClient) -> Mimir {
    let data = tempfile::tempdir().unwrap();
    let listener = AskpassListener::bind(
        &server.path("run").join("askpass.sock"),
        &data.path().join("audit"),
        &program(),
    )
    .expect("the socket of the helper is bound");
    let (core, events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.path().join("data")),
        vault: Some(data.path().join("vault")),
        ssh: Some(client),
        askpass: Some(listener),
        ..CoreOptions::default()
    });
    Mimir { core, events, data }
}

pub async fn done(core: &Core, request: Request) {
    let answer = timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time");
    assert_eq!(answer, Response::Done);
}

/// Sets up the vault, stores the profile and puts this secret for it into
/// the vault; the profile as the core keeps it.
pub async fn stored_with_secret(mimir: &Mimir, profile: SshProfile, secret: &str) -> SshProfile {
    done(
        &mimir.core,
        Request::SetUpVault {
            master: SecretText::new(MASTER.to_owned()),
        },
    )
    .await;
    let saved = mimir
        .core
        .request(Request::SaveProfile {
            profile: Box::new(profile),
        })
        .await;
    let Response::ProfileSaved { profile } = saved else {
        panic!("not saved: {saved:?}");
    };
    done(
        &mimir.core,
        Request::StoreSecret {
            profile: profile.id.clone(),
            slot: SecretSlot::Login,
            secret: SecretText::new(secret.to_owned()),
        },
    )
    .await;
    *profile
}

pub async fn open_on_host(core: &Core, profile: &str) -> PaneId {
    let request = Request::OpenSshPane {
        profile: profile.to_owned(),
        session: None,
        columns: 100,
        rows: 30,
        for_client: false,
        isolated: false,
    };
    match timeout(PATIENCE, core.request(request)).await {
        Ok(Response::PaneOpened { pane }) => pane,
        other => panic!("no pane: {other:?}"),
    }
}

/// What a pane printed until it said whether it is kept (its shell or
/// session is there), or until it ended.
pub async fn until_there(events: &mut Receiver<Event>, pane: PaneId) -> (String, Option<Exit>) {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: of, bytes })) if of == pane => {
                output.extend_from_slice(&bytes);
            }
            Ok(Some(Event::PaneKept { pane: of, .. })) if of == pane => {
                return (String::from_utf8_lossy(&output).into_owned(), None);
            }
            Ok(Some(Event::PaneExited { pane: of, exit })) if of == pane => {
                return (String::from_utf8_lossy(&output).into_owned(), Some(exit));
            }
            Ok(Some(_)) => {}
            other => panic!(
                "the pane never got there: {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

/// What a pane printed until it contains `needle`.
pub async fn printed(events: &mut Receiver<Event>, pane: PaneId, needle: &str) -> String {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: of, bytes })) if of == pane => {
                output.extend_from_slice(&bytes);
                let text = String::from_utf8_lossy(&output).into_owned();
                if text.contains(needle) {
                    return text;
                }
            }
            Ok(Some(Event::PaneExited { pane: of, exit })) if of == pane => panic!(
                "the pane ended with {exit:?} before {needle:?}: {:?}",
                String::from_utf8_lossy(&output)
            ),
            Ok(Some(_)) => {}
            other => panic!(
                "waiting for {needle:?}, got {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

pub fn given(profile: &str) -> (String, Option<String>, ReadOutcome) {
    (
        "login_secret_given".to_owned(),
        Some(profile.to_owned()),
        ReadOutcome::Done,
    )
}

pub fn withheld(profile: &str, code: &str) -> (String, Option<String>, ReadOutcome) {
    (
        "login_secret_withheld".to_owned(),
        Some(profile.to_owned()),
        ReadOutcome::Refused(code.to_owned()),
    )
}

pub fn tmux_is_installed() -> bool {
    Command::new("tmux").arg("-V").output().is_ok()
}

pub fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

pub fn files_below(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut waiting = vec![directory.to_owned()];
    while let Some(next) = waiting.pop() {
        for entry in std::fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => waiting.push(path),
                Ok(kind) if kind.is_file() => files.push(path),
                _ => {}
            }
        }
    }
    files
}

/// What the core said about a pane whose connection was not made.
pub async fn unreached(events: &mut Receiver<Event>, pane: PaneId) -> ConnectFailure {
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneUnreached { pane: of, failure })) if of == pane => return failure,
            Ok(Some(_)) => {}
            other => panic!("nothing was said about the connection: {other:?}"),
        }
    }
}
