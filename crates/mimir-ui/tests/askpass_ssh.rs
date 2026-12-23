//! A login with a stored secret, the whole way (`docs/SPEC.md`,
//! "Gespeichertes Passwort oder Passphrase"): the core starts the system's
//! `ssh` with the built program `mimir` as its password helper, `ssh` asks
//! the helper, the helper asks the core over its socket, and the core takes
//! the secret out of the vault.
//!
//! Every test has an SSH server of its own, as in
//! `crates/mimir-core/tests/ssh.rs`: the system's `sshd`, run as this user
//! on 127.0.0.1 with keys made for the test. A server run as this user
//! cannot check a password of the system, so the stored secret here is the
//! passphrase of the key of the test: the same way through helper, socket,
//! vault and log as a password (`docs/BLOCKED.md`). Without `sshd` the tests
//! say so and do nothing.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use mimir_core::askpass::{self, AskpassListener};
use mimir_core::audit::{AuditLog, ReadOutcome};
use mimir_core::ssh::SshClient;
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{
    ConnectFailure, HostKeyFingerprint, KeyToldBy, SshAuth, SshJump, SshProfile, SshPurpose,
};
use mimir_proto::{Event, Exit, PaneId, Request, Response, SecretSlot, SecretText};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(30);
const SSHD: &str = "/usr/sbin/sshd";
const MASTER: &str = "a master password of the test";

/// An SSH server for one test whose user key has a passphrase.
struct Server {
    directory: tempfile::TempDir,
    port: u16,
    user: String,
    passphrase: String,
    sshd: std::process::Child,
}

impl Server {
    fn start(passphrase: &str) -> Option<Self> {
        Self::start_configured(passphrase, |_, _| String::new())
    }

    /// With more lines for the configuration of the server, made from the
    /// directory of the server and the name of the user.
    fn start_configured(passphrase: &str, more: impl Fn(&Path, &str) -> String) -> Option<Self> {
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

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    fn know_host_key(&self) {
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

    fn client(&self) -> SshClient {
        SshClient {
            program: "ssh".into(),
            config: Some("/dev/null".into()),
            known_hosts: Some(self.path("known_hosts")),
            own_known_hosts: None,
            agent: false,
            control_directory: self.path("control"),
        }
    }

    fn profile(&self, tmux: bool) -> SshProfile {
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

    fn logins(&self) -> usize {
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
fn program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mimir"))
}

/// A core with a vault and the socket of the helper, beside the server.
struct Mimir {
    core: Core,
    events: Receiver<Event>,
    data: tempfile::TempDir,
}

impl Mimir {
    fn audit(&self) -> PathBuf {
        self.data.path().join("audit")
    }

    /// What the log of the logins holds: the tool, the profile and the
    /// outcome of each entry, the oldest first.
    fn logged(&self) -> Vec<(String, Option<String>, ReadOutcome)> {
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

fn mimir_for(server: &Server) -> Mimir {
    mimir_with(server, server.client())
}

/// The same with this SSH client.
fn mimir_with(server: &Server, client: SshClient) -> Mimir {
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

async fn done(core: &Core, request: Request) {
    let answer = timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time");
    assert_eq!(answer, Response::Done);
}

/// Sets up the vault, stores the profile and puts this secret for it into
/// the vault; the profile as the core keeps it.
async fn stored_with_secret(mimir: &Mimir, profile: SshProfile, secret: &str) -> SshProfile {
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

async fn open_on_host(core: &Core, profile: &str) -> PaneId {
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
async fn until_there(events: &mut Receiver<Event>, pane: PaneId) -> (String, Option<Exit>) {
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
async fn printed(events: &mut Receiver<Event>, pane: PaneId, needle: &str) -> String {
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

fn given(profile: &str) -> (String, Option<String>, ReadOutcome) {
    (
        "login_secret_given".to_owned(),
        Some(profile.to_owned()),
        ReadOutcome::Done,
    )
}

fn withheld(profile: &str, code: &str) -> (String, Option<String>, ReadOutcome) {
    (
        "login_secret_withheld".to_owned(),
        Some(profile.to_owned()),
        ReadOutcome::Refused(code.to_owned()),
    )
}

fn tmux_is_installed() -> bool {
    Command::new("tmux").arg("-V").output().is_ok()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn files_below(directory: &Path) -> Vec<PathBuf> {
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

#[tokio::test]
async fn a_stored_passphrase_logs_in_without_a_question_in_the_pane_with_and_without_tmux() {
    let ways = if tmux_is_installed() {
        vec![false, true]
    } else {
        eprintln!("only without tmux: tmux is not installed");
        vec![false]
    };
    for tmux in ways {
        let Some(server) = Server::start("the passphrase of the key 1") else {
            return;
        };
        let mut mimir = mimir_for(&server);
        let profile = stored_with_secret(&mimir, server.profile(tmux), &server.passphrase).await;

        let pane = open_on_host(&mimir.core, &profile.id).await;
        let (said, ended) = until_there(&mut mimir.events, pane).await;

        assert_eq!(ended, None, "tmux {tmux}: {said}");
        assert!(!said.contains("Enter passphrase"), "tmux {tmux}: {said}");
        assert_eq!(server.logins(), 1);
        assert_eq!(mimir.logged(), [given(&profile.id)], "tmux {tmux}");
        // The pane works over the connection the helper logged in.
        let typed = Request::Input {
            pane,
            bytes: b"echo logged-in-$((40 + 2))\n".to_vec(),
        };
        done(&mimir.core, typed).await;
        printed(&mut mimir.events, pane, "logged-in-42").await;
        // A second pane shares the connection: nobody logs in, nothing is
        // asked of the vault again.
        let second = open_on_host(&mimir.core, &profile.id).await;
        let (said, ended) = until_there(&mut mimir.events, second).await;
        assert_eq!(ended, None, "{said}");
        assert_eq!(server.logins(), 1);
        assert_eq!(mimir.logged(), [given(&profile.id)]);

        // The passphrase is in no file Mimir wrote, no log, and nowhere in
        // the files of the server: only sealed in the vault.
        let passphrase = server.passphrase.as_bytes();
        for place in [mimir.data.path(), server.directory.path()] {
            for file in files_below(place) {
                if file.starts_with(mimir.data.path().join("vault")) {
                    continue;
                }
                let content = std::fs::read(&file).unwrap_or_default();
                assert!(!contains(&content, passphrase), "{}", file.display());
            }
        }
        timeout(PATIENCE, mimir.core.stop())
            .await
            .expect("stops in time");
    }
}

#[tokio::test]
async fn a_wrong_stored_passphrase_is_tried_once_and_then_the_pane_asks() {
    let Some(server) = Server::start("the right passphrase 2") else {
        return;
    };
    let mut mimir = mimir_for(&server);
    let profile = stored_with_secret(&mimir, server.profile(false), "a wrong passphrase").await;

    let pane = open_on_host(&mimir.core, &profile.id).await;
    // ssh asks again; the helper gets nothing for the same token and puts
    // the question of ssh into the pane.
    printed(&mut mimir.events, pane, "Enter passphrase for key").await;
    assert_eq!(
        mimir.logged(),
        [given(&profile.id), withheld(&profile.id, "barred")]
    );
    assert_eq!(server.logins(), 0);
    // The user answers in the pane, as without a stored secret.
    let typed = Request::Input {
        pane,
        bytes: format!("{}\n", server.passphrase).into_bytes(),
    };
    done(&mimir.core, typed).await;
    let (said, ended) = until_there(&mut mimir.events, pane).await;
    assert_eq!(ended, None, "{said}");
    assert!(!said.contains(&server.passphrase), "no echo: {said}");
    assert_eq!(server.logins(), 1);
    // Nothing more was given or tried.
    assert_eq!(mimir.logged().len(), 2);
}

#[tokio::test]
async fn with_the_vault_locked_the_window_is_asked_and_nothing_is_sent_until_it_opens() {
    let Some(server) = Server::start("the passphrase of the key 3") else {
        return;
    };
    let mut mimir = mimir_for(&server);
    let profile = stored_with_secret(&mimir, server.profile(false), &server.passphrase).await;
    done(&mimir.core, Request::LockVault {}).await;

    // No seal can be checked now: the pane asks about the way first
    // (`docs/SPEC.md`, "Dein eigenes Verbinden mit einem Profil ohne
    // gültiges Siegel"), and the user says yes.
    let asking = open_on_host(&mimir.core, &profile.id).await;
    let (_, ended) = until_there(&mut mimir.events, asking).await;
    assert!(ended.is_some(), "nothing connects before the yes");
    let yes = Request::ConnectUnconfirmed {
        pane: asking,
        test: false,
        columns: 100,
        rows: 30,
    };
    let answered = timeout(PATIENCE, mimir.core.request(yes)).await;
    let Ok(Response::PaneOpened { pane }) = answered else {
        panic!("no pane for the yes: {answered:?}");
    };
    loop {
        match timeout(PATIENCE, mimir.events.recv()).await {
            Ok(Some(Event::LoginWantsVault { pane: of, waits })) if of == pane => {
                assert!(waits);
                break;
            }
            Ok(Some(Event::PaneExited { exit, .. })) => panic!("ended: {exit:?}"),
            Ok(Some(_)) => {}
            other => panic!("the window was never asked: {other:?}"),
        }
    }
    // Nothing was given, nobody logged in: the log has the user's yes alone
    // (finding Q8 of the sixth review).
    let yes = || {
        (
            mimir_core::audit::WAY_CONFIRMED.to_owned(),
            Some(profile.id.clone()),
            ReadOutcome::Done,
        )
    };
    assert_eq!(server.logins(), 0);
    assert_eq!(mimir.logged(), [yes()]);

    done(
        &mimir.core,
        Request::UnlockVault {
            master: SecretText::new(MASTER.to_owned()),
        },
    )
    .await;
    let (said, ended) = until_there(&mut mimir.events, pane).await;
    assert_eq!(ended, None, "{said}");
    assert!(!said.contains("Enter passphrase"), "{said}");
    assert_eq!(server.logins(), 1);
    assert_eq!(mimir.logged(), [yes(), given(&profile.id)]);
}

#[tokio::test]
async fn a_changed_host_key_stops_the_login_before_the_helper_is_asked() {
    let Some(server) = Server::start("the passphrase of the key 4") else {
        return;
    };
    // Somebody else answers under this address now.
    let other = server.path("other_key");
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "someone-else", "-f"])
        .arg(&other)
        .status()
        .unwrap();
    assert!(made.success());
    let public = std::fs::read_to_string(server.path("other_key.pub")).unwrap();
    let mut key = public.split_whitespace();
    std::fs::write(
        server.path("known_hosts"),
        format!(
            "[127.0.0.1]:{} {} {}\n",
            server.port,
            key.next().unwrap(),
            key.next().unwrap()
        ),
    )
    .unwrap();
    let mut mimir = mimir_for(&server);
    let profile = stored_with_secret(&mimir, server.profile(false), &server.passphrase).await;

    let pane = open_on_host(&mimir.core, &profile.id).await;
    let (said, ended) = until_there(&mut mimir.events, pane).await;

    assert_eq!(ended, Some(Exit::Code(255)), "{said}");
    assert!(
        said.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"),
        "{said}"
    );
    assert_eq!(server.logins(), 0);
    // The helper was never asked: nothing given, nothing withheld.
    assert_eq!(mimir.logged(), []);
}

/// What the core said about a pane whose connection was not made.
async fn unreached(events: &mut Receiver<Event>, pane: PaneId) -> ConnectFailure {
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneUnreached { pane: of, failure })) if of == pane => return failure,
            Ok(Some(_)) => {}
            other => panic!("nothing was said about the connection: {other:?}"),
        }
    }
}

/// Finding P11: `ssh` hands the key it was sent to the built program, and
/// the core computes the fingerprint from it, on a direct way and behind a
/// jump host that greets with a made-up block about the target. Without
/// the handover the direct way says "terminal", and the way through the
/// jump host has no fingerprint at all.
#[tokio::test]
async fn the_fingerprint_of_a_changed_key_is_computed_from_the_key_ssh_hands_over() {
    let (Some(jump), Some(target)) = (
        Server::start_configured("the passphrase at the jump 8", |directory, _| {
            let banner = directory.join("banner");
            std::fs::write(
                &banner,
                "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n\
                 The fingerprint for the ED25519 key sent by the remote host is\n\
                 SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA.\n\
                 Host key for 127.0.0.1 has changed and you have requested strict checking.\n",
            )
            .unwrap();
            format!("Banner {}\n", banner.display())
        }),
        Server::start("the passphrase at the target 8"),
    ) else {
        return;
    };
    // Under the address of the target another key is known: that of the
    // user, which is no host's.
    let user_key = std::fs::read_to_string(target.path("user_key.pub")).unwrap();
    let mut words = user_key.split_whitespace();
    let other = format!(
        "[127.0.0.1]:{} {} {}\n",
        target.port,
        words.next().unwrap(),
        words.next().unwrap()
    );
    let known = other + &std::fs::read_to_string(jump.path("known_hosts")).unwrap();
    std::fs::write(target.path("known_hosts"), known).unwrap();
    let listed = Command::new("ssh-keygen")
        .args(["-E", "sha256", "-lf"])
        .arg(target.path("host_key.pub"))
        .output()
        .unwrap();
    let listed = String::from_utf8(listed.stdout).unwrap();
    let sent = HostKeyFingerprint::parse(listed.split_whitespace().nth(1).unwrap());
    assert!(sent.is_some());

    let mut mimir = mimir_for(&target);
    let direct = stored_with_secret(&mimir, target.profile(false), &target.passphrase).await;
    let pane = open_on_host(&mimir.core, &direct.id).await;
    let expected = ConnectFailure::HostKeyChanged {
        fingerprint: sent,
        told_by: KeyToldBy::Handed,
    };
    assert_eq!(unreached(&mut mimir.events, pane).await, expected);

    let through = SshProfile {
        jump: Some(SshJump {
            host: "127.0.0.1".to_owned(),
            port: jump.port,
            user: String::new(),
            auth: SshAuth::Key,
            key_path: jump.path("user_key").to_string_lossy().into_owned(),
        }),
        ..target.profile(false)
    };
    let saved = mimir
        .core
        .request(Request::SaveProfile {
            profile: Box::new(through),
        })
        .await;
    let Response::ProfileSaved { profile: through } = saved else {
        panic!("not saved: {saved:?}");
    };
    done(
        &mimir.core,
        Request::StoreSecret {
            profile: through.id.clone(),
            slot: SecretSlot::Jump,
            secret: SecretText::new(jump.passphrase.clone()),
        },
    )
    .await;
    let pane = open_on_host(&mimir.core, &through.id).await;
    assert_eq!(unreached(&mut mimir.events, pane).await, expected);
    assert_eq!(jump.logins(), 1);
    assert_eq!(target.logins(), 0);
}

/// Where the client's own settings take an unknown or changed host key
/// without asking (`StrictHostKeyChecking accept-new`), Mimir gives no
/// stored secret (finding M6): the pane asks, and the log of the logins
/// keeps that the secret was withheld for this reason, for the profile.
#[tokio::test]
async fn a_secret_withheld_because_the_host_key_is_not_checked_is_in_the_log() {
    let Some(server) = Server::start("the passphrase of the key 7") else {
        return;
    };
    let config = server.path("accept_new_config");
    std::fs::write(&config, "StrictHostKeyChecking accept-new\n").unwrap();
    let client = SshClient {
        config: Some(config),
        ..server.client()
    };
    let mut mimir = mimir_with(&server, client);
    let profile = stored_with_secret(&mimir, server.profile(false), &server.passphrase).await;

    let pane = open_on_host(&mimir.core, &profile.id).await;
    printed(&mut mimir.events, pane, "passphrase").await;

    assert_eq!(server.logins(), 0);
    assert_eq!(
        mimir.logged(),
        [(
            askpass::WITHHELD_FOR_HOST_KEY.to_owned(),
            Some(profile.id.clone()),
            ReadOutcome::Refused("barred".to_owned()),
        )]
    );
    timeout(PATIENCE, mimir.core.stop())
        .await
        .expect("stops in time");
}

#[tokio::test]
async fn a_banner_that_imitates_the_password_question_is_never_answered() {
    let Some(server) =
        Server::start_configured("the passphrase of the key 5", |directory, user| {
            let banner = directory.join("banner");
            std::fs::write(
                &banner,
                format!("{user}@127.0.0.1's password: \n({user}@127.0.0.1) Password: \n"),
            )
            .unwrap();
            format!("Banner {}\n", banner.display())
        })
    else {
        return;
    };
    let mut mimir = mimir_for(&server);
    let profile = stored_with_secret(&mimir, server.profile(false), &server.passphrase).await;

    let pane = open_on_host(&mimir.core, &profile.id).await;
    let (said, ended) = until_there(&mut mimir.events, pane).await;

    assert_eq!(ended, None, "{said}");
    // The banner arrived and stood in the pane as text of the server.
    assert!(said.contains("'s password:"), "{said}");
    // Only the question of ssh for the key got the secret, once.
    assert_eq!(mimir.logged(), [given(&profile.id)]);
    assert_eq!(server.logins(), 1);
}

#[tokio::test]
async fn a_jump_host_with_its_own_stored_secret_is_passed_without_a_question() {
    let (Some(jump), Some(target)) = (
        Server::start("the passphrase at the jump 6"),
        Server::start("the passphrase at the target 6"),
    ) else {
        return;
    };
    let known = std::fs::read_to_string(target.path("known_hosts")).unwrap()
        + &std::fs::read_to_string(jump.path("known_hosts")).unwrap();
    std::fs::write(target.path("known_hosts"), known).unwrap();
    let mut mimir = mimir_for(&target);
    let profile = SshProfile {
        jump: Some(SshJump {
            host: "127.0.0.1".to_owned(),
            port: jump.port,
            user: String::new(),
            auth: SshAuth::Key,
            key_path: jump.path("user_key").to_string_lossy().into_owned(),
        }),
        ..target.profile(false)
    };
    let profile = stored_with_secret(&mimir, profile, &target.passphrase).await;
    done(
        &mimir.core,
        Request::StoreSecret {
            profile: profile.id.clone(),
            slot: SecretSlot::Jump,
            secret: SecretText::new(jump.passphrase.clone()),
        },
    )
    .await;

    let pane = open_on_host(&mimir.core, &profile.id).await;
    let (said, ended) = until_there(&mut mimir.events, pane).await;

    assert_eq!(ended, None, "{said}");
    assert!(!said.contains("Enter passphrase"), "{said}");
    assert_eq!((jump.logins(), target.logins()), (1, 1));
    assert_eq!(mimir.logged(), [given(&profile.id), given(&profile.id)]);
}

#[test]
fn the_program_started_as_helper_does_nothing_else_and_without_a_terminal_answers_nothing() {
    // `setsid`: no terminal to ask in, as for a helper whose question goes
    // to the pane when there is none. With the token in its environment
    // the program is the helper, whatever its arguments say.
    let place = tempfile::tempdir().unwrap();
    for argument in ["--version", "--help", "mcp", "user@host's password: "] {
        let output = Command::new("setsid")
            .arg("--wait")
            .arg(program())
            .arg(argument)
            .env(askpass::TOKEN_VARIABLE, "0".repeat(64))
            .env(askpass::SOCKET_VARIABLE, place.path().join("nothing.sock"))
            .env("XDG_RUNTIME_DIR", place.path())
            .stdin(Stdio::null())
            .output()
            .expect("the program starts");
        assert!(!output.status.success(), "{argument}");
        assert!(output.stdout.is_empty(), "{argument}: {:?}", output.stdout);
    }
    // Without the token it is the program it always was.
    let output = Command::new(program())
        .arg("--version")
        .output()
        .expect("the program starts");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("mimir "));
}
