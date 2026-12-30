//! A host reached with the system's OpenSSH: the shared connection, the
//! side channel beside the sessions, and a shell in a terminal.
//!
//! Every test has an SSH server of its own: the system's `sshd`, run as
//! this user on 127.0.0.1 and a free port, with keys made for the test and
//! thrown away with it, and with a temporary home on the "host". Nothing
//! of the user's own SSH files is read or written, and no other machine is
//! contacted (probe 9). Without `sshd` on the machine the tests say so and
//! do nothing.

use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, UNIX_EPOCH};

use mimir_core::host::{
    Capabilities, FileBelow, FileInfo, HomePath, Host, HostError, Session, SessionSpec,
    MAX_LISTING_BYTES,
};
use mimir_core::pty::{PtyEvent, PtySize};
use mimir_core::ssh::{SshClient, SshHost};
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{
    AuthMethod, ConnectFailure, HostKeyFingerprint, SshAuth, SshJump, SshProfile, SshPurpose,
};
use mimir_proto::{
    ErrorCode, Event, Exit, ForwardProblem, HostSession, PaneId, PortForward, ReadScope, Request,
    Response, SessionOnHost, UploadSource,
};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(30);
const SIZE: PtySize = PtySize {
    columns: 100,
    rows: 30,
};

/// An SSH server for one test.
struct Server {
    directory: tempfile::TempDir,
    port: u16,
    user: String,
    /// The server, on a port that is held for it as long as it lives
    /// (`mimir_testkit::sshd`).
    sshd: mimir_testkit::sshd::Daemon,
}

impl Server {
    /// Starts the server with its host key known to the client already.
    fn start() -> Option<Self> {
        let server = Self::start_unknown()?;
        server.know_host_key();
        Some(server)
    }

    /// Lets the client know the host key of this server.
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

    /// Starts a server on a "host" without tmux: programs are looked for
    /// in a place where there are none. The shell and what it has built
    /// in still work.
    fn start_without_tmux() -> Option<Self> {
        let server = Self::start_with("/nonexistent")?;
        server.know_host_key();
        Some(server)
    }

    /// Starts the server; the client has never seen its host key.
    fn start_unknown() -> Option<Self> {
        Self::start_with("/usr/local/bin:/usr/bin:/bin")
    }

    /// Starts a server that allows only this many sessions on one
    /// connection, as a hardened host does.
    fn start_allowing(sessions: u32) -> Option<Self> {
        let server = Self::start_configured(
            "/usr/local/bin:/usr/bin:/bin",
            &format!("MaxSessions {sessions}\n"),
        )?;
        server.know_host_key();
        Some(server)
    }

    /// Starts the server with this as the `PATH` of its sessions.
    fn start_with(path: &str) -> Option<Self> {
        Self::start_configured(path, "")
    }

    /// The same, with more lines for the configuration of the server.
    fn start_configured(path: &str, more: &str) -> Option<Self> {
        if !mimir_testkit::sshd::installed() {
            return None;
        }
        let directory = tempfile::tempdir().expect("a temporary directory");
        let at = |name: &str| directory.path().join(name);
        for (key, comment) in [("host_key", "test-host"), ("user_key", "test-user")] {
            mimir_testkit::sshd::make_key(&at(key), comment);
        }
        std::fs::copy(at("user_key.pub"), at("authorized_keys")).unwrap();
        std::fs::create_dir(at("home")).unwrap();
        std::fs::create_dir(at("control")).unwrap();
        // Where tmux on the "host" keeps its sockets: never where the tmux
        // servers of the user are.
        std::fs::create_dir(at("tmux")).unwrap();
        for private in ["home", "control", "tmux"] {
            std::fs::set_permissions(at(private), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let d = directory.path().display();
        // Without `Port` and `ListenAddress`: the helper holds a port for
        // this server and writes both.
        let config = format!(
            "HostKey {d}/host_key\nPidFile {d}/sshd.pid\n\
             AuthorizedKeysFile {d}/authorized_keys\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPrintMotd no\n\
             PrintLastLog no\nSetEnv HOME={d}/home TMUX_TMPDIR={d}/tmux PATH={path}\n{more}"
        );
        // Started when it has shown this host key on its port, not when
        // anything answers there.
        let sshd = mimir_testkit::sshd::start(&mimir_testkit::sshd::Start {
            config: &config,
            config_file: &at("sshd_config"),
            log: &at("sshd.log"),
            host_key: &at("host_key.pub"),
        });
        let port = sshd.port();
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

    /// An ssh client that reads and writes nothing of the user's.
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

    fn profile(&self) -> SshProfile {
        SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: self.port,
            user: self.user.clone(),
            auth: SshAuth::Key,
            key_path: self.path("user_key").to_string_lossy().into_owned(),
            tmux: false,
            // A new profile needs a kind; a server keeps the switches for
            // agents and hooks as they are here (off).
            purpose: Some(SshPurpose::Server),
            ..SshProfile::default()
        }
    }

    fn host(&self) -> SshHost {
        SshHost::new(self.profile(), self.client()).expect("a good profile")
    }

    /// How often somebody logged in so far.
    fn logins(&self) -> usize {
        std::fs::read_to_string(self.path("sshd.log"))
            .unwrap_or_default()
            .matches("Accepted publickey")
            .count()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // The shared connections of the test, then the server and what is
        // in its group: only what this test started.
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
        // With it goes what its sessions left running in tmux.
        self.sshd.end();
    }
}

/// Reads what a session prints until it contains `needle`.
async fn output_until(session: &mut Session, needle: &str) -> String {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, mimir_core::pty::recv_plain(&mut session.events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => {
                output.extend_from_slice(&bytes);
                let text = String::from_utf8_lossy(&output).into_owned();
                if text.contains(needle) {
                    return text;
                }
            }
            other => panic!(
                "waiting for {needle:?}, got {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

/// Reads a session to its end: what it printed and how it ended.
async fn to_the_end(session: &mut Session) -> (String, Exit) {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, mimir_core::pty::recv_plain(&mut session.events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => output.extend_from_slice(&bytes),
            Ok(Some(PtyEvent::Exited(exit))) => {
                return (String::from_utf8_lossy(&output).into_owned(), exit)
            }
            other => panic!(
                "no end: {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

/// Makes the shared connection and expects it to stand.
async fn connect(host: &SshHost) {
    let mut connecting = host.connect(SIZE).await.expect("ssh starts");
    let (output, exit) = to_the_end(&mut connecting).await;
    assert_eq!(exit, Exit::Code(0), "{output}");
    assert!(host.connected().await, "{output}");
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

#[tokio::test]
async fn one_login_makes_a_connection_that_everything_else_shares() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    assert!(!host.connected().await);

    connect(&host).await;
    assert_eq!(server.logins(), 1);

    // Commands, a file and a shell go over the same connection.
    assert_eq!(
        host.run(&words(&["echo", "over the shared one"]))
            .await
            .unwrap(),
        b"over the shared one\n"
    );
    let mut shell = host
        .open(SessionSpec {
            session: None,
            command: None,
            directory: None,
            size: SIZE,
            scrollback: 1000,
            isolated: false,
        })
        .expect("ssh starts");
    shell
        .try_write(b"echo in-a-$((40 + 2))-shell\n".to_vec())
        .unwrap();
    output_until(&mut shell, "in-a-42-shell").await;
    shell.end();
    assert_eq!(server.logins(), 1, "nobody logged in a second time");
}

#[tokio::test]
async fn a_shell_on_the_host_has_a_terminal_of_the_size_of_its_pane() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    // The login comes first, in a terminal of its own; the shell rides on
    // its connection and never logs in by itself.
    connect(&host).await;
    let mut shell = host
        .open(SessionSpec {
            session: None,
            command: Some(words(&[
                "/bin/sh",
                "-c",
                "stty size; echo \"term $TERM\"; cat",
            ])),
            directory: None,
            size: SIZE,
            scrollback: 1000,
            isolated: false,
        })
        .expect("ssh starts");

    let output = output_until(&mut shell, "term xterm-256color").await;
    assert!(output.contains("30 100"), "{output:?}");

    shell
        .resize(PtySize {
            columns: 81,
            rows: 25,
        })
        .unwrap();
    shell.end();
    // Its connection stays for the next pane of this host.
    assert!(host.connected().await);
    assert_eq!(server.logins(), 1);
}

#[tokio::test]
async fn the_words_of_a_command_arrive_as_they_were_sent() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;

    let printed = host
        .run(&words(&[
            "printf",
            "[%s]",
            "two words",
            "it's",
            "$HOME",
            "*",
            "a\"b",
            "semi;colon",
            "`id`",
            "",
            "-n",
        ]))
        .await
        .unwrap();

    assert_eq!(
        String::from_utf8(printed).unwrap(),
        "[two words][it's][$HOME][*][a\"b][semi;colon][`id`][][-n]"
    );
}

#[tokio::test]
async fn a_command_that_fails_says_how_it_ended() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;

    let failed = host
        .run(&words(&["/bin/sh", "-c", "echo not-this; exit 3"]))
        .await
        .unwrap_err();

    assert!(matches!(failed, HostError::Failed(3)), "{failed:?}");
    assert!(matches!(
        host.run(&[]).await.unwrap_err(),
        HostError::Invalid(_)
    ));
}

#[tokio::test]
async fn a_file_is_put_on_the_host_for_its_owner_only_and_can_be_read_back() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    // Not text, and larger than one buffer of anything on the way.
    let picture: Vec<u8> = (0..300_000u32).map(|n| (n * 31 % 251) as u8).collect();
    let local = server.path("picture.png");
    std::fs::write(&local, &picture).unwrap();

    host.upload(&local, ".cache/mimir/paste/it's a picture.png")
        .await
        .unwrap();

    // A path without a slash in front is below the home on the host.
    let arrived = server.path("home/.cache/mimir/paste/it's a picture.png");
    assert_eq!(std::fs::read(&arrived).unwrap(), picture);
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&arrived), 0o600);
    assert_eq!(mode(&server.path("home/.cache/mimir/paste")), 0o700);
    assert_eq!(
        host.read_file(".cache/mimir/paste/it's a picture.png")
            .await
            .unwrap(),
        picture
    );
    assert_eq!(server.logins(), 1);
}

#[tokio::test]
async fn a_file_that_is_not_there_is_an_answer_and_not_an_empty_file() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;

    let missing = host.read_file("no/such/file").await.unwrap_err();
    let nothing = host
        .upload(&server.path("no-such-local-file"), "x")
        .await
        .unwrap_err();

    assert!(matches!(missing, HostError::Failed(_)), "{missing:?}");
    assert!(matches!(nothing, HostError::Invalid(_)), "{nothing:?}");
    assert!(!server.path("home/x").exists());
}

#[tokio::test]
async fn without_the_connection_the_side_channel_refuses_and_logs_in_nowhere() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();

    // The key would let it in. It must not try: only a terminal session
    // makes a connection, because only there the user sees what is asked.
    let refused = timeout(Duration::from_secs(5), host.run(&words(&["echo", "no"])))
        .await
        .expect("it answers at once")
        .unwrap_err();

    assert!(matches!(refused, HostError::NotConnected), "{refused:?}");
    assert_eq!(host.capabilities().await, Capabilities::default());
    assert_eq!(host.sessions().await, Vec::<String>::new());
    assert_eq!(server.logins(), 0);
}

#[tokio::test]
async fn a_connected_host_says_what_it_can_do() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;

    let can = host.capabilities().await;

    assert!(can.run && can.upload && can.read_files);
    // The host has `ps`: what runs on it can be asked.
    assert!(can.processes);
    // Sessions are kept by tmux on the host: there if tmux is. Hooks are
    // not built yet and not claimed.
    let tmux_there = Command::new("tmux").arg("-V").output().is_ok();
    assert_eq!(can.resume, tmux_there);
    assert!(!can.hooks);
    assert_eq!(
        host.name(),
        format!("{}@127.0.0.1:{}", server.user, server.port)
    );
}

/// Every path below a directory, sorted.
fn everything_in(directory: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut waiting = vec![directory.to_owned()];
    while let Some(next) = waiting.pop() {
        for entry in std::fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                waiting.push(path.clone());
            }
            found.push(path);
        }
    }
    found.sort();
    found
}

#[tokio::test]
async fn a_connected_host_says_how_loaded_it_is_over_the_side_channel_and_writes_nothing() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();

    // Without the connection it is not asked, and nobody logs in for it.
    let refused = timeout(Duration::from_secs(5), host.load())
        .await
        .expect("it answers at once")
        .unwrap_err();
    assert!(matches!(refused, HostError::NotConnected), "{refused:?}");
    assert_eq!(server.logins(), 0);

    connect(&host).await;
    let home = everything_in(&server.path("home"));

    let load = host
        .load()
        .await
        .expect("the host answers")
        .expect("a Linux host has all three files");

    // The "host" is this machine: as many processors as it uses.
    let online = std::fs::read_to_string("/sys/devices/system/cpu/online").unwrap();
    let here = mimir_core::host_load::load_in(
        format!("online {online}loadavg 0.00 0.00 0.00 1/1 1\n").as_bytes(),
    )
    .and_then(|load| load.cpu)
    .map(|cpu| cpu.cpus);
    let cpu = load.cpu.expect("the load on the processors");
    assert_eq!(Some(cpu.cpus), here);
    assert!(load.memory_percent.is_some_and(|share| share <= 100));
    // Over the connection that stands, and nothing was left on the host.
    assert_eq!(server.logins(), 1);
    assert_eq!(everything_in(&server.path("home")), home);
}

#[tokio::test]
async fn an_unknown_host_is_asked_about_in_the_terminal_and_nowhere_else() {
    let Some(server) = Server::start_unknown() else {
        return;
    };
    let host = server.host();
    let mut connecting = host.connect(SIZE).await.expect("ssh starts");

    // ssh asks its own question; Mimir neither answers it nor hides it.
    let question = output_until(&mut connecting, "(yes/no").await;
    assert!(
        question.contains("ED25519 key fingerprint is SHA256:"),
        "{question}"
    );
    assert!(!host.connected().await);
    assert_eq!(server.logins(), 0);

    connecting.try_write(b"yes\n".to_vec()).unwrap();
    let (_, exit) = to_the_end(&mut connecting).await;

    assert_eq!(exit, Exit::Code(0));
    assert!(host.connected().await);
    let known = std::fs::read_to_string(server.path("known_hosts")).unwrap();
    assert_eq!(known.lines().count(), 1);
}

#[tokio::test]
async fn a_host_key_that_changed_stops_the_connection() {
    let Some(server) = Server::start() else {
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
    let host = server.host();

    let mut connecting = host.connect(SIZE).await.expect("ssh starts");
    let (output, exit) = to_the_end(&mut connecting).await;

    assert!(
        output.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"),
        "{output}"
    );
    assert_ne!(exit, Exit::Code(0));
    assert!(!host.connected().await);
    assert_eq!(server.logins(), 0);
}

#[tokio::test]
async fn a_key_the_host_does_not_know_ends_the_connecting_with_ssh_s_words() {
    let Some(server) = Server::start() else {
        return;
    };
    let mut profile = server.profile();
    // A key the server has never heard of.
    profile.key_path = server.path("host_key").to_string_lossy().into_owned();
    let host = SshHost::new(profile, server.client()).unwrap();

    let mut connecting = host.connect(SIZE).await.expect("ssh starts");
    let (output, exit) = to_the_end(&mut connecting).await;

    assert!(output.contains("Permission denied"), "{output}");
    assert_eq!(exit, Exit::Code(255));
    assert!(!host.connected().await);
}

#[tokio::test]
async fn disconnecting_ends_the_shared_connection_and_what_runs_over_it() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let mut shell = host
        .open(SessionSpec {
            session: None,
            command: Some(words(&["/bin/sh", "-c", "echo started; sleep 600"])),
            directory: None,
            size: SIZE,
            scrollback: 1000,
            isolated: false,
        })
        .unwrap();
    output_until(&mut shell, "started").await;

    host.disconnect().await;

    assert!(!host.connected().await);
    let (_, exit) = to_the_end(&mut shell).await;
    assert_ne!(exit, Exit::Code(0), "the shell did not end by itself");
    // Connecting again works, and is a new login.
    connect(&host).await;
    assert_eq!(server.logins(), 2);
}

/// Finding R11 of the seventh review: the path of the socket stands on the
/// command line of the login, and whoever put a master of their own there
/// got the next pane, the hooks and the settings. Every call goes to the
/// master of this run or nowhere.
///
/// Fails where a call is given the path of the socket (`SshHost::way_over`).
#[tokio::test]
async fn a_socket_put_in_the_place_of_the_connection_is_never_used() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let socket = std::fs::read_dir(server.path("control"))
        .unwrap()
        .flatten()
        .next()
        .expect("the socket of the shared connection")
        .path();
    // Kept under another name, so that the end of the test finds it.
    std::fs::rename(&socket, server.path("control").join("moved")).unwrap();
    let another = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    another.set_nonblocking(true).unwrap();

    // The connection does not seem to stand any more, so no new pane
    // starts over it; what is asked still reaches the real master.
    assert!(!host.seems_connected());
    assert_eq!(
        host.run(&words(&["echo", "the real one"])).await.unwrap(),
        b"the real one\n"
    );
    assert!(host.connected().await);
    host.disconnect().await;
    assert!(!host.connected().await);
    assert!(host.run(&words(&["true"])).await.is_err());
    assert!(
        another.accept().is_err(),
        "somebody connected to the socket of another"
    );

    // A new login makes a new one, elsewhere.
    connect(&host).await;
    assert_eq!(server.logins(), 2);
    assert!(another.accept().is_err());
}

#[tokio::test]
async fn the_connection_outlives_the_terminal_it_was_made_in() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();

    // `ssh` moves the connection into the background and ends; the end of
    // its terminal must not take the connection along. Without care that
    // happens in one of three cases on a busy machine, so once is no proof.
    for round in 1..=10 {
        let mut connecting = host.connect(SIZE).await.expect("ssh starts");
        let (output, exit) = to_the_end(&mut connecting).await;
        assert_eq!(exit, Exit::Code(0), "round {round}: {output}");
        drop(connecting);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            host.connected().await,
            "round {round}: the connection is gone"
        );
        host.disconnect().await;
    }
    assert_eq!(server.logins(), 10);
}

#[tokio::test]
async fn connecting_twice_makes_no_second_connection() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;

    let mut again = host.connect(SIZE).await.expect("it starts");
    let (_, exit) = to_the_end(&mut again).await;

    assert_eq!(exit, Exit::Code(0));
    assert!(host.connected().await);
    assert_eq!(server.logins(), 1);
}

/// The process of the master of the one shared connection of the test, as
/// it names itself (`ssh -O check`: "Master running (pid=…)").
fn master_pid(server: &Server) -> u32 {
    let socket = std::fs::read_dir(server.path("control"))
        .unwrap()
        .flatten()
        .next()
        .expect("the socket of the shared connection")
        .path();
    let said = Command::new("ssh")
        .args(["-F", "/dev/null", "-o"])
        .arg(format!("ControlPath={}", socket.display()))
        .args(["-O", "check", "--", "127.0.0.1"])
        .stdin(Stdio::null())
        .output()
        .expect("ssh runs");
    let said = String::from_utf8_lossy(&said.stderr).into_owned();
    let from = said.find("(pid=").expect("the master names itself") + "(pid=".len();
    let digits: String = said[from..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().expect("a pid")
}

/// Ends the master of the shared connection with this signal, as a crash
/// or the system would, and waits until it is gone.
async fn kill_master(server: &Server, host: &SshHost, signal: &str) {
    let pid = master_pid(server).to_string();
    let killed = Command::new("kill")
        .args([signal, "--", pid.as_str()])
        .status()
        .expect("kill runs");
    assert!(killed.success());
    let gone = async {
        while host.connected().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(PATIENCE, gone).await.expect("the master is gone");
}

fn plain_shell(script: &str) -> SessionSpec {
    SessionSpec {
        session: None,
        command: Some(words(&["/bin/sh", "-c", script])),
        directory: None,
        size: SIZE,
        scrollback: 1000,
        isolated: false,
    }
}

#[tokio::test]
async fn a_shell_whose_master_was_killed_does_not_log_in_by_itself() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    assert_eq!(server.logins(), 1);

    // Killed hard: its socket stays behind, and a shell finds it there.
    // The key of the profile would let `ssh` in; only the login may use
    // it (docs/SPEC.md, "Nur die Anmeldung meldet sich an").
    kill_master(&server, &host, "-KILL").await;
    let mut shell = host
        .open(plain_shell("echo never-$((40 + 2))"))
        .expect("ssh itself starts");
    let (output, exit) = to_the_end(&mut shell).await;

    assert_eq!(exit, Exit::Code(255), "{output}");
    assert!(!output.contains("never-42"), "{output}");
    assert!(!host.connected().await, "no connection was made");
    assert_eq!(server.logins(), 1, "nobody logged in that Mimir did not");
}

#[tokio::test]
async fn a_shell_whose_connection_is_gone_does_not_start_and_says_why() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;

    // Ended as the system ends it: the master takes its socket along.
    kill_master(&server, &host, "-TERM").await;
    let socket_gone = async {
        while std::fs::read_dir(server.path("control")).unwrap().count() > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(PATIENCE, socket_gone)
        .await
        .expect("the master took its socket along");
    let refused = host.open(plain_shell("echo never")).err();

    match refused {
        Some(HostError::Spawn(said)) => {
            assert!(said.contains("does not log in again"), "{said}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(server.logins(), 1);
}

#[tokio::test]
async fn a_pane_whose_connection_is_killed_ends_in_mimirs_words_and_logs_in_only_anew() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_profile(&core, &server).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, pane).await;
    core.request(Request::Input {
        pane,
        bytes: b"echo before-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "before-42").await;
    assert_eq!(server.logins(), 1);

    // The connection dies under the pane. The pane ends, says why in
    // Mimir's words, and nothing logs in behind it.
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    kill_master(&server, &host, "-KILL").await;
    printed(&mut events, pane, "does not log in again").await;
    assert_ne!(ended(&mut events, pane).await, Exit::Code(0));
    assert_eq!(server.logins(), 1);

    // Opened again, the pane goes through the login: one more, and only
    // that one.
    let Response::PaneOpened { pane: again } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, again).await;
    core.request(Request::Input {
        pane: again,
        bytes: b"echo after-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, again, "after-42").await;
    assert_eq!(server.logins(), 2);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[test]
fn values_that_ssh_would_read_as_something_else_are_refused() {
    let client = || SshClient {
        program: "ssh".into(),
        config: Some("/dev/null".into()),
        known_hosts: None,
        own_known_hosts: None,
        agent: false,
        control_directory: "/nonexistent/control".into(),
    };
    let good = SshProfile {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        host: "example.invalid".to_owned(),
        user: "dev".to_owned(),
        ..SshProfile::default()
    };
    assert!(SshHost::new(good.clone(), client()).is_ok());

    type Change = fn(&mut SshProfile);
    let changes: [(&str, Change); 12] = [
        ("an option as host", |p| p.host = "-oProxyCommand=id".into()),
        ("no host", |p| p.host = String::new()),
        ("a host with a space", |p| p.host = "a b".into()),
        ("a host with a line break", |p| p.host = "a\nb".into()),
        ("a user in the host", |p| {
            p.host = "root@example.invalid".into()
        }),
        ("an option as user", |p| p.user = "-oProxyCommand=id".into()),
        ("no user", |p| p.user = String::new()),
        ("a user with a space", |p| p.user = "a b".into()),
        ("port zero", |p| p.port = 0),
        ("an option as key", |p| {
            p.auth = SshAuth::Key;
            p.key_path = "-oProxyCommand=id".into();
        }),
        ("no key for a login with a key", |p| p.auth = SshAuth::Key),
        ("an id that is no name for a socket", |p| {
            p.id = "../x".into()
        }),
    ];
    for (what, change) in changes {
        let mut profile = good.clone();
        change(&mut profile);
        let refused = SshHost::new(profile, client());
        assert!(matches!(refused, Err(HostError::Invalid(_))), "{what}");
    }

    // A directory so deep that `ssh` could not make the socket in it: said
    // here, instead of a connection that fails without a pane to say why.
    let deep = SshClient {
        control_directory: format!("/run/user/1000/{}", "x".repeat(60)).into(),
        ..client()
    };
    match SshHost::new(good.clone(), deep) {
        Err(HostError::Invalid(why)) => assert!(why.contains("too long"), "{why}"),
        other => panic!("{:?}", other.err()),
    }

    // A directory for the control sockets that ssh would take apart.
    for directory in [
        "/tmp/with space",
        "/tmp/with%h",
        "/tmp/with\"quote",
        "relative",
    ] {
        let client = SshClient {
            control_directory: directory.into(),
            ..client()
        };
        let refused = SshHost::new(good.clone(), client);
        assert!(matches!(refused, Err(HostError::Invalid(_))), "{directory}");
    }
}

/// A core that keeps its data in `data` and reaches hosts with the test's
/// own ssh client.
fn core_for(server: &Server, data: &Path) -> (Core, tokio::sync::mpsc::Receiver<Event>) {
    Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.to_owned()),
        ssh: Some(server.client()),
        ..CoreOptions::default()
    })
}

/// Stores the profile of the test server in the core; the core gives the id.
async fn stored_profile(core: &Core, server: &Server) -> SshProfile {
    stored(core, server, false).await
}

/// The same, with or without sessions in tmux on the host.
async fn stored(core: &Core, server: &Server, tmux: bool) -> SshProfile {
    let profile = Box::new(SshProfile {
        id: String::new(),
        tmux,
        ..server.profile()
    });
    match core.request(Request::SaveProfile { profile }).await {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    }
}

/// Waits until a pane on a host says that its shell is there, and that it
/// is a shell and no session: what is typed before goes to the login.
async fn shell_is_there(events: &mut tokio::sync::mpsc::Receiver<Event>, pane: PaneId) {
    assert!(!kept(events, pane).await, "a shell, not a session");
}

/// Waits until every one of these panes has said whether it is kept. The
/// panes may say so in any order.
async fn all_are_there(events: &mut tokio::sync::mpsc::Receiver<Event>, panes: &[PaneId]) {
    let mut waiting: Vec<PaneId> = panes.to_vec();
    while !waiting.is_empty() {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneKept { pane, .. })) => waiting.retain(|other| *other != pane),
            Ok(Some(Event::PaneExited { pane, exit })) if waiting.contains(&pane) => {
                panic!("pane {pane:?} ended before it was there: {exit:?}")
            }
            Ok(Some(_)) => {}
            other => panic!(
                "{} panes never said that they are there: {other:?}",
                waiting.len()
            ),
        }
    }
}

/// Reads the events of the core until this pane has printed `needle`.
async fn printed(events: &mut tokio::sync::mpsc::Receiver<Event>, pane: PaneId, needle: &str) {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                output.extend_from_slice(&bytes);
                if String::from_utf8_lossy(&output).contains(needle) {
                    return;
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

async fn open_on_host(core: &Core, profile: &str) -> Response {
    let request = Request::OpenSshPane {
        profile: profile.to_owned(),
        session: None,
        columns: 100,
        rows: 30,
        for_client: false,
        isolated: false,
    };
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

#[tokio::test]
async fn the_core_opens_panes_on_the_host_of_a_profile_over_one_connection() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_profile(&core, &server).await;

    let Response::PaneOpened { pane: first } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, first).await;
    let typed = Request::Input {
        pane: first,
        bytes: b"echo on-the-$((40 + 2))-host\n".to_vec(),
    };
    assert_eq!(core.request(typed).await, Response::Done);
    printed(&mut events, first, "on-the-42-host").await;
    assert_eq!(server.logins(), 1);

    // A second pane of the same profile shares the connection.
    let Response::PaneOpened { pane: second } = open_on_host(&core, &profile.id).await else {
        panic!("no second pane");
    };
    assert_ne!(first, second);
    shell_is_there(&mut events, second).await;
    let typed = Request::Input {
        pane: second,
        bytes: b"echo second-$((40 + 2))\n".to_vec(),
    };
    assert_eq!(core.request(typed).await, Response::Done);
    printed(&mut events, second, "second-42").await;
    assert_eq!(server.logins(), 1, "nobody logged in a second time");

    // The core does not leave a connection behind when it stops.
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
    let left = std::fs::read_dir(server.path("control")).unwrap().count();
    assert_eq!(left, 0, "no socket of a shared connection is left");
}

#[tokio::test]
async fn a_pane_for_a_profile_that_is_not_there_is_refused_and_nothing_is_started() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, _events) = core_for(&server, data.path());
    let kept = stored_profile(&core, &server).await;
    let gone = stored_profile(&core, &server).await;
    core.request(Request::DeleteProfile {
        id: gone.id.clone(),
    })
    .await;

    for id in [
        gone.id.as_str(),
        "ffffffffffffffffffffffffffffffff",
        "../../etc/passwd",
        "",
    ] {
        let refused = open_on_host(&core, id).await;
        assert!(
            matches!(
                refused,
                Response::Error {
                    code: ErrorCode::Invalid,
                    ..
                }
            ),
            "{id:?}: {refused:?}"
        );
    }
    assert_eq!(
        core.request(Request::ListPanes {}).await,
        Response::Panes { panes: vec![] }
    );
    assert_eq!(server.logins(), 0);
    // A size no terminal has is refused before anything else.
    let request = Request::OpenSshPane {
        profile: kept.id,
        session: None,
        columns: 0,
        rows: 30,
        for_client: false,
        isolated: false,
    };
    let refused = core.request(request).await;
    assert!(matches!(
        refused,
        Response::Error {
            code: ErrorCode::Invalid,
            ..
        }
    ));
}

#[tokio::test]
async fn a_profile_that_was_changed_is_not_reached_over_the_old_connection() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_profile(&core, &server).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, pane).await;
    core.request(Request::Input {
        pane,
        bytes: b"echo first-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "first-42").await;

    // The profile now names a key the server does not know. A pane opened
    // after that must log in anew and fail, not ride on the connection
    // that was made with the old key.
    let changed = Box::new(SshProfile {
        key_path: server.path("host_key").to_string_lossy().into_owned(),
        ..profile.clone()
    });
    let saved = core
        .request(Request::SaveProfile { profile: changed })
        .await;
    assert!(matches!(saved, Response::ProfileSaved { .. }), "{saved:?}");
    let Response::PaneOpened { pane: denied } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };

    printed(&mut events, denied, "Permission denied").await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_core_without_a_place_for_connections_refuses_panes_on_hosts() {
    let data = tempfile::tempdir().unwrap();
    let (core, _events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.path().to_owned()),
        ..CoreOptions::default()
    });
    let profile = Box::new(SshProfile {
        host: "example.invalid".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::Server),
        ..SshProfile::default()
    });
    let Response::ProfileSaved { profile } = core.request(Request::SaveProfile { profile }).await
    else {
        panic!("not saved");
    };

    let refused = open_on_host(&core, &profile.id).await;

    assert!(
        matches!(
            refused,
            Response::Error {
                code: ErrorCode::Unavailable,
                ..
            }
        ),
        "{refused:?}"
    );
}

#[tokio::test]
async fn the_socket_of_a_connection_may_be_as_long_as_ssh_takes_and_no_longer() {
    let Some(server) = Server::start() else {
        return;
    };
    // `ssh` takes a path of at most 90 bytes for the socket of a shared
    // connection (probe 9). The directory is made exactly so deep that the
    // socket gets there.
    let name_of_socket = 16 + 1 + 16;
    let room = mimir_core::ssh::MAX_SOCKET_PATH - 1 - name_of_socket;
    let base = server.path("control");
    let base_length = base.as_os_str().len();
    if base_length + 2 > room {
        mimir_testkit::skip(
            "the temporary directory is too deep already for a control directory at the limit",
        );
        return;
    }
    let deepest = base.join("x".repeat(room - base_length - 1));
    std::fs::create_dir(&deepest).unwrap();
    std::fs::set_permissions(&deepest, std::fs::Permissions::from_mode(0o700)).unwrap();
    let at_the_limit = SshClient {
        control_directory: deepest.clone(),
        ..server.client()
    };
    let one_more = SshClient {
        control_directory: base.join("x".repeat(room - base_length)),
        ..server.client()
    };

    let host = SshHost::new(server.profile(), at_the_limit).expect("it fits exactly");
    connect(&host).await;
    assert_eq!(
        host.run(&words(&["echo", "at the limit"])).await.unwrap(),
        b"at the limit\n"
    );
    host.disconnect().await;

    assert!(matches!(
        SshHost::new(server.profile(), one_more),
        Err(HostError::Invalid(_))
    ));
}

#[tokio::test]
async fn bytes_are_put_on_the_host_and_the_host_says_where_they_are() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;

    let stored = host
        .put(
            b"not a picture".to_vec(),
            ".cache/mimir/paste/paste-1-ab.png",
        )
        .await
        .unwrap();

    // The whole path, as a program in a pane needs it wherever it stands.
    let expected = server.path("home/.cache/mimir/paste/paste-1-ab.png");
    assert_eq!(stored, expected.to_string_lossy());
    assert_eq!(std::fs::read(&expected).unwrap(), b"not a picture");
    // A path that starts at the root stays as it is.
    let elsewhere = server.path("home/elsewhere.bin");
    let stored = host
        .put(vec![1, 2, 3], &elsewhere.to_string_lossy())
        .await
        .unwrap();
    assert_eq!(stored, elsewhere.to_string_lossy());
}

#[tokio::test]
async fn old_uploads_are_swept_and_nothing_else_is_touched() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let directory = server.path("home/.cache/mimir/paste");
    std::fs::create_dir_all(&directory).unwrap();
    let old = |name: &str| {
        let path = directory.join(name);
        std::fs::write(&path, "x").unwrap();
        let aged = Command::new("touch")
            .args(["-d", "10 days ago"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(aged.success());
        path
    };
    let old_paste = old("paste-1-aa.png");
    let old_drop = old("drop-1-bb-notes.txt");
    let old_other = old("something-of-the-users.txt");
    let fresh = directory.join("paste-2-cc.png");
    std::fs::write(&fresh, "x").unwrap();
    std::fs::create_dir(directory.join("paste-directory")).unwrap();

    host.sweep_uploads().await.unwrap();

    assert!(!old_paste.exists() && !old_drop.exists(), "old uploads go");
    assert!(fresh.exists(), "a fresh upload stays");
    assert!(old_other.exists(), "what Mimir did not put there stays");
    assert!(directory.join("paste-directory").exists());
}

/// Waits until the pane shows `needle`. A long path is broken over two
/// rows of the terminal; the content of the pane has it whole.
async fn shown(core: &Core, pane: PaneId, needle: &str) {
    let found = async {
        loop {
            let request = Request::ReadPane {
                pane,
                scope: ReadScope::All,
                lines: None,
                since: None,
            };
            if let Response::PaneContent { text, .. } = core.request(request).await {
                // Rows that the terminal broke are read as one line.
                if text.replace('\n', "").contains(needle) {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(PATIENCE, found)
        .await
        .unwrap_or_else(|_| panic!("the pane never showed {needle:?}"));
}

/// Opens a pane on the test server through the core and waits for its
/// prompt to take input.
async fn pane_on_host(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    server: &Server,
) -> PaneId {
    let profile = stored_profile(core, server).await;
    let Response::PaneOpened { pane } = open_on_host(core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(events, pane).await;
    core.request(Request::Input {
        pane,
        bytes: b"echo ready-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(events, pane, "ready-42").await;
    pane
}

#[tokio::test]
async fn a_dropped_file_is_put_on_the_host_of_the_pane_and_its_path_typed_in() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let pane = pane_on_host(&core, &mut events, &server).await;
    let local = server.path("screen shot (1).png");
    std::fs::write(&local, b"not a picture either").unwrap();

    let request = Request::UploadToPane {
        pane,
        source: UploadSource::File {
            path: local.to_string_lossy().into_owned(),
        },
    };
    let Response::Uploaded { path } = core.request(request).await else {
        panic!("not uploaded");
    };

    // On the host, under a name of Mimir's with the file's own name made
    // harmless at its end, for its owner only.
    let stored = std::path::PathBuf::from(&path);
    assert_eq!(
        stored.parent().unwrap(),
        server.path("home/.cache/mimir/paste")
    );
    let name = stored.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("drop-") && name.ends_with("-screen_shot__1_.png"),
        "{name}"
    );
    assert_eq!(std::fs::read(&stored).unwrap(), b"not a picture either");
    let mode = std::fs::metadata(&stored).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    // And its path stands at the prompt of the pane, without Enter.
    shown(&core, pane, &name).await;
    assert_eq!(server.logins(), 1, "over the connection of the pane");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_picture_from_the_clipboard_gets_a_name_by_its_kind() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let pane = pane_on_host(&core, &mut events, &server).await;

    let request = Request::UploadToPane {
        pane,
        source: UploadSource::Image {
            bytes: b"\x89PNG not really".to_vec(),
            extension: "png".to_owned(),
        },
    };
    let Response::Uploaded { path } = core.request(request).await else {
        panic!("not uploaded");
    };

    let name = std::path::Path::new(&path)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        name.starts_with("paste-") && name.ends_with(".png"),
        "{name}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"\x89PNG not really");
    shown(&core, pane, &name).await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn what_cannot_be_uploaded_is_refused_and_nothing_is_typed() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let pane = pane_on_host(&core, &mut events, &server).await;
    let invalid = |response: &Response| {
        matches!(
            response,
            Response::Error {
                code: ErrorCode::Invalid,
                ..
            }
        )
    };
    let image = |extension: &str| Request::UploadToPane {
        pane,
        source: UploadSource::Image {
            bytes: vec![1, 2, 3],
            extension: extension.to_owned(),
        },
    };

    // A kind of picture that is none, and one that is a path.
    for extension in ["exe", "", "png/../../x", "PNG "] {
        let refused = core.request(image(extension)).await;
        assert!(invalid(&refused), "{extension:?}: {refused:?}");
    }
    // A file that is not there, and a directory.
    for path in ["/nonexistent/file.png", "/tmp"] {
        let request = Request::UploadToPane {
            pane,
            source: UploadSource::File { path: path.into() },
        };
        let refused = core.request(request).await;
        assert!(invalid(&refused), "{path}: {refused:?}");
    }
    // A pane on this machine has no host to put a file on.
    let Response::PaneOpened { pane: local } = core
        .request(Request::OpenPane {
            command: Some(vec!["/bin/sh".into(), "-c".into(), "sleep 600".into()]),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        })
        .await
    else {
        panic!("no local pane");
    };
    let request = Request::UploadToPane {
        pane: local,
        source: UploadSource::Image {
            bytes: vec![1],
            extension: "png".into(),
        },
    };
    assert!(invalid(&core.request(request).await));
    let unknown = Request::UploadToPane {
        pane: PaneId(99),
        source: UploadSource::Image {
            bytes: vec![1],
            extension: "png".into(),
        },
    };
    assert!(matches!(
        core.request(unknown).await,
        Response::Error {
            code: ErrorCode::UnknownPane,
            ..
        }
    ));
    // Nothing arrived on the host.
    assert!(!server.path("home/.cache").exists());
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Ends a script and everything it started after ten minutes, in case a
/// test run is cut off and cannot end its tmux server.
const WATCHDOG: &str = "(sleep 600; kill -HUP 0) >/dev/null 2>&1 & ";

/// Whether tmux is installed here; where it is not, that is said as a
/// skip of the test that asked (`mimir_testkit::skip`).
#[track_caller]
fn tmux_is_installed() -> bool {
    mimir_testkit::programs::need("tmux").is_some()
}

fn in_session(name: &str, script: &str) -> SessionSpec {
    SessionSpec {
        session: Some(name.to_owned()),
        command: Some(words(&["/bin/sh", "-c", &format!("{WATCHDOG}{script}")])),
        directory: None,
        size: SIZE,
        scrollback: 1000,
        isolated: false,
    }
}

#[tokio::test]
async fn a_session_on_the_host_outlives_the_connection_and_is_taken_up_again() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let host = server.host();
    connect(&host).await;
    assert!(host.capabilities().await.resume, "the host has tmux");

    let mut session = host
        .open(in_session("mimir-t-1", "echo first-$((40 + 2)); cat"))
        .expect("the session starts");
    output_until(&mut session, "first-42").await;
    session.try_write(b"typed in\n".to_vec()).unwrap();
    output_until(&mut session, "typed in").await;
    assert_eq!(host.sessions().await, ["mimir-t-1"]);
    assert_eq!(
        server.logins(),
        1,
        "the session came over the shared connection"
    );

    // The connection goes away altogether. The pane ends; the program on
    // the host does not.
    host.disconnect().await;
    let (output, exit) = to_the_end(&mut session).await;
    // Not the end of the program: the way to it is gone, and the pane
    // says so.
    assert_eq!(exit, Exit::Lost);
    assert!(output.contains("lost the tmux session"), "{output}");

    // Connected again, the session is taken up: its program is the one
    // that ran, not a new one, and what stood on its screen stands there.
    connect(&host).await;
    assert_eq!(host.sessions().await, ["mimir-t-1"]);
    let mut again = host
        .open(in_session("mimir-t-1", "echo a-new-program"))
        .expect("the session is entered");
    let shown = output_until(&mut again, "typed in").await;
    assert!(!shown.contains("a-new-program"), "{shown}");
    again.try_write(b"and more\n".to_vec()).unwrap();
    output_until(&mut again, "and more").await;

    // Let go of, the session stays; it is ended by its name, without a pane.
    again.leave();
    host.end_session("mimir-t-1").await.unwrap();
    assert_eq!(host.sessions().await, Vec::<String>::new());
    // Ending what is gone is no failure.
    host.end_session("mimir-t-1").await.unwrap();
    assert_eq!(server.logins(), 2);
}

/// Waits until tmux on the "host" says that the pane of the session is
/// this wide.
async fn pane_on_host_is_wide(server: &Server, session: &str, columns: u16) {
    let target = format!("={session}:");
    let waiting = async {
        loop {
            let told = Command::new("tmux")
                .args(["-L", "mimir", "-f", "/dev/null", "display-message", "-p"])
                .args(["-t", &target, "#{pane_width}"])
                .env("TMUX_TMPDIR", server.path("tmux"))
                .env_remove("TMUX")
                .output()
                .expect("tmux runs");
            if String::from_utf8_lossy(&told.stdout).trim() == columns.to_string() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(PATIENCE, waiting)
        .await
        .unwrap_or_else(|_| panic!("the pane never became {columns} wide"));
}

#[tokio::test]
async fn a_session_on_the_host_comes_back_whole_after_its_width_changed() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let host = server.host();
    connect(&host).await;
    // A long line in the history and one on the screen, with more lines
    // than the screen has between them; the program then only waits.
    let script = "stty -echo; echo pid:$$.; seq -s '' 1 80; seq 1 300; seq -s '' 1 80; \
                  printf 'first> '; exec sleep 600";
    let mut session = host
        .open(in_session("mimir-t-w", script))
        .expect("the session starts");
    let started = output_until(&mut session, "first> ").await;
    let pid = printed_pid(&started);

    // Narrower, and wider again.
    for columns in [40, 120] {
        session.resize(PtySize { columns, rows: 30 }).unwrap();
        pane_on_host_is_wide(&server, "mimir-t-w", columns).await;
    }
    session.leave();

    // Taken up again at the width of the pane, over the same connection.
    let mut again = host
        .open(in_session("mimir-t-w", "echo a-new-program"))
        .expect("the session is entered");
    let mut terminal = mimir_term::Terminal::new(usize::from(SIZE.columns), 30, 10_000);
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while !terminal.all_text().ends_with("first>") {
        let next = mimir_core::pty::recv_plain(&mut again.events);
        match tokio::time::timeout_at(deadline, next).await {
            Ok(Some(PtyEvent::Output(bytes))) => {
                terminal.feed(&bytes);
            }
            other => panic!(
                "waiting for the earlier output, got {other:?}; shown:\n{}",
                terminal.all_text()
            ),
        }
    }

    // Every line once and in its order, each long line one line, wrapped
    // anew at the width of the pane.
    let long: String = (1..=80).map(|number| number.to_string()).collect();
    let lines: Vec<String> = (1..=300).map(|number| number.to_string()).collect();
    let earlier = format!("pid:{pid}.\n{long}\n{}\n{long}\nfirst>", lines.join("\n"));
    let shown = terminal.all_text();
    assert!(
        shown.ends_with(&earlier),
        "the history is not whole after the width changed:\n{shown}"
    );
    assert!(!shown.contains("a-new-program"), "{shown}");
    let top = -(terminal.history_size() as i32);
    let rows: Vec<i32> = (top..terminal.screen_lines() as i32)
        .filter(|row| terminal.row_text(*row).starts_with("123456789101112"))
        .collect();
    assert_eq!(rows.len(), 2, "both long lines start a row");
    for row in rows {
        assert_eq!(terminal.row_text(row), long[..100], "row {row}");
        assert!(terminal.row_wraps(row), "row {row} wraps softly");
        assert_eq!(terminal.row_text(row + 1), long[100..], "row {}", row + 1);
    }

    again.leave();
    host.end_session("mimir-t-w").await.unwrap();
    assert_eq!(server.logins(), 1);
}

/// The number in `pid:<number>.`, which the scripts print first.
fn printed_pid(output: &str) -> u32 {
    let from = output.find("pid:").expect("the pid of the program") + 4;
    let digits: String = output[from..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().expect("a pid")
}

#[tokio::test]
async fn ending_a_session_with_its_pane_ends_its_program_on_the_host() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let host = server.host();
    connect(&host).await;
    let mut session = host
        .open(in_session("mimir-t-2", "echo started; sleep 600"))
        .unwrap();
    output_until(&mut session, "started").await;
    assert_eq!(host.sessions().await, ["mimir-t-2"]);

    session.end();

    let gone = async {
        while !host.sessions().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(PATIENCE, gone).await.expect("the session is gone");
}

#[tokio::test]
async fn without_the_connection_no_session_is_opened_listed_or_ended() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let host = server.host();

    // The program starts, finds no connection and ends: nothing asks, and
    // nobody logs in for it.
    let mut session = host
        .open(in_session("mimir-t-3", "echo never"))
        .expect("ssh itself starts");
    let (output, exit) = to_the_end(&mut session).await;
    assert_eq!(exit, Exit::Lost, "{output}");
    assert!(!output.contains("never"));

    assert_eq!(host.sessions().await, Vec::<String>::new());
    assert!(matches!(
        host.end_session("mimir-t-3").await,
        Err(HostError::NotConnected)
    ));
    assert!(matches!(
        host.end_session("not a name").await,
        Err(HostError::Invalid(_))
    ));
    assert_eq!(server.logins(), 0);
}

/// Reads the events of the core until it says whether this pane is kept
/// in a session on its host.
async fn kept(events: &mut tokio::sync::mpsc::Receiver<Event>, pane: PaneId) -> bool {
    kept_in(events, pane).await.is_some()
}

/// The same, with the name of the session and whether it was there
/// already.
async fn kept_in(
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    pane: PaneId,
) -> Option<(String, bool)> {
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneKept {
                pane: of,
                session,
                resumed,
            })) if of == pane => return session.map(|session| (session, resumed)),
            Ok(Some(Event::PaneExited { pane: of, exit })) if of == pane => {
                panic!("the pane ended before it had a session: {exit:?}")
            }
            Ok(Some(_)) => {}
            other => panic!("the core never said whether the pane is kept: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_pane_of_a_profile_with_tmux_runs_in_a_session_that_outlives_the_core() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;

    // The pane logs in in its own terminal and then goes into its session.
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    assert!(kept(&mut events, pane).await);
    core.request(Request::Input {
        pane,
        bytes: b"echo kept-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "kept-42").await;
    assert_eq!(server.logins(), 1);
    // The session is Mimir's, named after the profile it belongs to.
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    let sessions = host.sessions().await;
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    let name = sessions[0].clone();
    assert!(
        name.starts_with(&format!("mimir-{}-", &profile.id[..8])),
        "{name}"
    );

    // The core stops: no connection stays, and the session does.
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
    assert!(!host.connected().await);
    connect(&host).await;
    assert_eq!(host.sessions().await, std::slice::from_ref(&name));
    host.end_session(&name).await.unwrap();
}

#[tokio::test]
async fn closing_a_pane_ends_its_session_on_the_host() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    assert!(kept(&mut events, pane).await);
    // The pane knows that it gets a session before tmux on the host has
    // made it: the test waits until it is there.
    let host = SshHost::new(profile, server.client()).unwrap();
    let there = async {
        while host.sessions().await.len() != 1 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(PATIENCE, there).await.expect("the session is made");

    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );

    let gone = async {
        while !host.sessions().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(PATIENCE, gone)
        .await
        .expect("no session is left behind");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn on_a_host_without_tmux_the_pane_gets_a_shell_and_says_that_it_is_not_kept() {
    let Some(server) = Server::start_without_tmux() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;

    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };

    // The profile asks for a session; the host cannot keep one. The pane
    // works all the same, and the core says what that means.
    assert!(!kept(&mut events, pane).await);
    core.request(Request::Input {
        pane,
        bytes: b"echo plain-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "plain-42").await;
    assert_eq!(server.logins(), 1);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// The `ssh` programs on this machine that were started for this server:
/// every one of them names a file of the server's directory in its words
/// (the known hosts, the place of the shared connections). A program that
/// has ended and is not collected yet has no words left and is not among
/// them.
fn ssh_programs_for(server: &Server) -> Vec<u32> {
    let place = server.path("");
    let place = place.to_string_lossy();
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let name = entry.file_name();
        let Some(process) = name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(line) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        let mut words = line.split(|byte| *byte == 0).map(String::from_utf8_lossy);
        let is_ssh = words.next().is_some_and(|program| {
            Path::new(&*program)
                .file_name()
                .is_some_and(|name| name == "ssh")
        });
        if is_ssh && words.any(|word| word.contains(&*place)) {
            found.push(process);
        }
    }
    found
}

/// Fails if the pane's `ssh` is not ended when a pane is closed while it
/// connects (`Backend::close` in `src/pane.rs`: the `stage.now.take()` and
/// `now.close(closing)` of a staged pane taken out): the program is then
/// still there, and the wait for its end runs out.
///
/// "Nobody logged in" is said after that end and not after a pause
/// (finding TQ-4): the `ssh` that asked is seen running first, so the look
/// at the processes is known to see it; once no `ssh` for this server is
/// left, nothing is left that could still log in, and `sshd` writes its
/// "Accepted" before it tells the client.
#[tokio::test]
async fn a_pane_closed_while_it_connects_leaves_no_session_and_no_program() {
    let Some(server) = Server::start_unknown() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    // ssh asks about the host key it has never seen; the user closes the
    // pane instead of answering.
    printed(&mut events, pane, "(yes/no").await;
    assert!(
        !ssh_programs_for(&server).is_empty(),
        "the ssh that asks is not found among the processes"
    );

    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );

    let gone = async {
        while !ssh_programs_for(&server).is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(PATIENCE, gone)
        .await
        .expect("the ssh of the closed pane ends");
    assert_eq!(server.logins(), 0);
    let host = SshHost::new(profile, server.client()).unwrap();
    assert!(!host.connected().await);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn what_ssh_asked_while_connecting_stays_readable_above_the_session() {
    let Some(server) = Server::start_unknown() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    // The question about the host key is asked in the pane and answered
    // there; nobody has logged in before the answer.
    printed(&mut events, pane, "(yes/no").await;
    assert_eq!(server.logins(), 0);
    core.request(Request::Input {
        pane,
        bytes: b"yes\n".to_vec(),
    })
    .await;
    assert!(kept(&mut events, pane).await);
    core.request(Request::Input {
        pane,
        bytes: b"echo in-the-session-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "in-the-session-42").await;

    let read = |scope| {
        core.request(Request::ReadPane {
            pane,
            scope,
            lines: None,
            since: None,
        })
    };
    let Response::PaneContent { text: screen, .. } = read(ReadScope::Screen).await else {
        panic!("the screen is not read");
    };
    let Response::PaneContent { text: all, .. } = read(ReadScope::All).await else {
        panic!("the pane is not read");
    };
    // The session starts on an empty screen, as tmux sees it; the
    // question is above it, not gone.
    assert!(!screen.contains("(yes/no"), "{screen}");
    assert!(screen.contains("in-the-session-42"), "{screen}");
    assert!(all.contains("(yes/no"), "{all}");

    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// The processes on the "host" of this server: everything a session of its
/// `sshd` starts has the directory of this test's tmux sockets in its
/// environment (`SetEnv TMUX_TMPDIR=…`), and so has what such a process
/// starts, the tmux server included.
fn processes_on_the_host(server: &Server) -> Vec<u32> {
    let mark = format!("TMUX_TMPDIR={}", server.path("tmux").display());
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let name = entry.file_name();
        let Some(process) = name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(environment) = std::fs::read(entry.path().join("environ")) else {
            continue;
        };
        if environment
            .split(|byte| *byte == 0)
            .any(|variable| variable == mark.as_bytes())
        {
            found.push(process);
        }
    }
    found
}

/// Fails if a pane that is closed right after it heard of its session does
/// not end that session (`Tmux::kill` in `src/tmux.rs` sending nothing, or
/// `Backend::close` in `src/pane.rs` leaving a tmux client with
/// `Closing::End`): the tmux server of the "host" then lives on with the
/// session, and the wait below runs out.
///
/// That no session shows up later is not waited out with a clock (finding
/// TQ-4). A session can only still be made by a process on the host: the
/// tmux client of the pane, or the server it spoke to. The test waits until
/// no process of the host is left at all, which a host whose last session
/// was ended reaches (tmux's server ends when it is empty) and a host with
/// a session left behind never does. That the look at the processes sees
/// such a process is shown first, with one of the test's own.
#[tokio::test]
async fn a_pane_closed_before_its_session_is_made_leaves_none_behind() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    // Closed at once, at the moment the pane has heard that it gets a
    // session: tmux on the host may or may not have made it by now.
    assert!(kept(&mut events, pane).await);
    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );

    // A process with the mark of the host in its environment is seen.
    let mut seen = Command::new("/bin/sleep")
        .arg("600")
        .env("TMUX_TMPDIR", server.path("tmux"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("sleep starts");
    assert!(
        processes_on_the_host(&server).contains(&seen.id()),
        "the processes of the host cannot be told on this machine"
    );
    // Nothing of the pane runs on the host any more: no client that could
    // still ask for a session, and no server that keeps one.
    let own = seen.id();
    let gone = async {
        while processes_on_the_host(&server)
            .iter()
            .any(|process| *process != own)
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let ended = timeout(PATIENCE, gone).await;
    let _ = seen.kill();
    let _ = seen.wait();
    ended.expect("nothing of the closed pane runs on the host any more");
    let host = SshHost::new(profile, server.client()).unwrap();
    assert_eq!(host.sessions().await, Vec::<String>::new());
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Reads the events of the core until this pane has ended, and gives back
/// how.
async fn ended(events: &mut tokio::sync::mpsc::Receiver<Event>, pane: PaneId) -> Exit {
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneExited { pane: of, exit })) if of == pane => return exit,
            Ok(Some(_)) => {}
            other => panic!("the pane never ended: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_pane_says_whether_its_session_ended_or_the_way_to_it_was_cut() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane: first } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    assert!(kept(&mut events, first).await);
    let Response::PaneOpened { pane: second } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    assert!(kept(&mut events, second).await);
    let host = SshHost::new(profile, server.client()).unwrap();
    let both = async {
        while host.sessions().await.len() != 2 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(PATIENCE, both)
        .await
        .expect("two sessions are made");

    // The shell of the first session is left: its session is over. tmux
    // does not say how a program ended.
    core.request(Request::Input {
        pane: first,
        bytes: b"exit\n".to_vec(),
    })
    .await;
    assert_eq!(ended(&mut events, first).await, Exit::Unknown);

    // The connection is cut: the second session runs on, and its pane
    // says that the way to it is gone, not that it has ended.
    host.disconnect().await;
    assert_eq!(ended(&mut events, second).await, Exit::Lost);
    connect(&host).await;
    let left = host.sessions().await;
    assert_eq!(left.len(), 1, "{left:?}");
    host.end_session(&left[0]).await.unwrap();
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// The sessions on hosts the core remembers.
async fn remembered(core: &Core) -> Vec<HostSession> {
    match timeout(PATIENCE, core.request(Request::ListHostSessions {})).await {
        Ok(Response::HostSessions { sessions }) => sessions,
        other => panic!("no list of the sessions: {other:?}"),
    }
}

/// Waits until the core remembers exactly these sessions.
async fn remembers(core: &Core, expected: &[HostSession]) {
    let there = async {
        while remembered(core).await != expected {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    if timeout(PATIENCE, there).await.is_err() {
        panic!(
            "the core remembers {:?}, not {expected:?}",
            remembered(core).await
        );
    }
}

/// Asks for a pane that takes up a session of the profile.
async fn take_up(core: &Core, profile: &str, session: &str) -> Response {
    let request = Request::OpenSshPane {
        profile: profile.to_owned(),
        session: Some(session.to_owned()),
        columns: 100,
        rows: 30,
        for_client: false,
        isolated: false,
    };
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

fn of(profile: &SshProfile, session: &str) -> HostSession {
    HostSession {
        profile: profile.id.clone(),
        session: session.to_owned(),
    }
}

#[tokio::test]
async fn a_session_on_a_host_is_remembered_and_taken_up_by_the_next_run() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    assert_eq!(remembered(&core).await, []);

    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (name, resumed) = kept_in(&mut events, pane).await.expect("kept");
    assert!(!resumed, "the session was just made");
    core.request(Request::Input {
        pane,
        bytes: b"marker=alive-$((3 + 4)); echo set-$marker\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "set-alive-7").await;
    assert_eq!(remembered(&core).await, [of(&profile, &name)]);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    // The next run of the program: a new core over the same data.
    let (core, mut events) = core_for(&server, data.path());
    assert_eq!(remembered(&core).await, [of(&profile, &name)]);
    let Response::PaneOpened { pane } = take_up(&core, &profile.id, &name).await else {
        panic!("no pane");
    };
    // The pane is in the session that ran on, not in a new one: the shell
    // there still has its variable.
    assert_eq!(kept_in(&mut events, pane).await, Some((name.clone(), true)));
    core.request(Request::Input {
        pane,
        bytes: b"echo still-$marker\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "still-alive-7").await;
    assert_eq!(server.logins(), 2);

    // Closing the pane ends the session, and with that it is forgotten.
    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );
    remembers(&core, &[]).await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// A session on a host that was never isolated is taken up isolated where the
/// record proves nothing: beside a vault (it carries no seal), and after a run
/// that ended without a word. Without either it comes back as it was. Fails if
/// the core asks `IsolatedPanes::begins_isolated` for a session on a host and
/// not `begins_isolated_on_host`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_on_a_host_comes_back_isolated_where_the_record_proves_nothing() {
    for (has_vault, is_lost) in [(false, false), (true, false), (false, true)] {
        let Some(server) = Server::start() else {
            return;
        };
        if !tmux_is_installed() {
            return;
        }
        let place = tempfile::tempdir().unwrap();
        let data = place.path().join("data");
        let vault = place.path().join("vault");
        let starts = || {
            Core::start(CoreOptions {
                shell: "/bin/sh".into(),
                data: Some(data.clone()),
                vault: Some(vault.clone()),
                ssh: Some(server.client()),
                ..CoreOptions::default()
            })
        };
        let master = || mimir_proto::SecretText::new("a master password of the test".to_owned());
        let (core, mut events) = starts();
        if has_vault {
            // Before the profile, so that this carries its seal.
            let set_up = core.request(Request::SetUpVault { master: master() }).await;
            assert_eq!(set_up, Response::Done);
        }
        let profile = stored(&core, &server, true).await;
        let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
            panic!("no pane");
        };
        let (name, _) = kept_in(&mut events, pane).await.expect("kept");
        timeout(PATIENCE, core.stop()).await.expect("stops in time");
        if is_lost {
            // What a run leaves that was killed.
            let left = data
                .join("isolated_pane")
                .join(format!("run-{}.open", "0a".repeat(16)));
            std::fs::write(left, b"").unwrap();
        }

        let (core, mut events) = starts();
        if has_vault {
            let opened = core
                .request(Request::UnlockVault { master: master() })
                .await;
            assert_eq!(opened, Response::Done);
        }
        let Response::PaneOpened { pane } = take_up(&core, &profile.id, &name).await else {
            panic!("no pane");
        };
        let mut is_isolated = false;
        loop {
            match timeout(PATIENCE, events.recv()).await {
                Ok(Some(Event::PaneWasIsolated { pane: of })) if of == pane => is_isolated = true,
                Ok(Some(Event::PaneKept { pane: of, .. })) if of == pane => break,
                Ok(Some(_)) => {}
                other => panic!("the pane was never kept: {other:?}"),
            }
        }
        assert_eq!(
            is_isolated,
            has_vault || is_lost,
            "a vault: {has_vault}, a lost run: {is_lost}"
        );
        let closed = core.request(Request::ClosePane { pane }).await;
        assert_eq!(closed, Response::Done);
        timeout(PATIENCE, core.stop()).await.expect("stops in time");
    }
}

#[tokio::test]
async fn a_remembered_session_that_is_gone_starts_anew_and_says_so() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (name, _) = kept_in(&mut events, pane).await.expect("kept");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    // The host loses the session while Mimir is not running, as it does
    // when it is started anew.
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    connect(&host).await;
    let there = async {
        while host.sessions().await != std::slice::from_ref(&name) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(PATIENCE, there)
        .await
        .expect("the session was made");
    host.end_session(&name).await.unwrap();
    host.disconnect().await;

    let (core, mut events) = core_for(&server, data.path());
    let Response::PaneOpened { pane } = take_up(&core, &profile.id, &name).await else {
        panic!("no pane");
    };
    // The pane has a session of that name again, and nobody is told that
    // the program in it is the one from before.
    assert_eq!(
        kept_in(&mut events, pane).await,
        Some((name.clone(), false))
    );
    assert_eq!(remembered(&core).await, [of(&profile, &name)]);
    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );
    remembers(&core, &[]).await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// The rest of owner's decision D6: a session of an agent host whose pane
/// the user had isolated, gone with the host. Its shell is made anew and
/// keeps its history in no file, as the shells of a server do. The first
/// shell of the session, whose pane was not isolated, had a history file.
#[tokio::test]
async fn the_shell_made_anew_for_an_isolated_session_keeps_its_history_in_no_file() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    // A shell that sets no `HISTFILE` says so.
    let asks = "echo \"file=<${HISTFILE-none}>\"";
    let answers = ["file=<>", "file=<none>", "file=</"];
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_as(&core, &server, |profile| {
        profile.tmux = true;
        profile.purpose = Some(SshPurpose::AgentHost);
    })
    .await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (name, _) = kept_in(&mut events, pane).await.expect("kept");
    let first = answer_in(&core, &mut events, pane, asks, &answers).await;
    assert_ne!(first, "file=<>", "a normal pane keeps its history as ever");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    connect(&host).await;
    host.end_session(&name).await.unwrap();
    host.disconnect().await;

    let (core, mut events) = core_for(&server, data.path());
    let request = Request::OpenSshPane {
        profile: profile.id.clone(),
        session: Some(name.clone()),
        columns: 100,
        rows: 30,
        for_client: false,
        isolated: true,
    };
    let opened = timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time");
    let Response::PaneOpened { pane } = opened else {
        panic!("no pane: {opened:?}");
    };
    assert_eq!(kept_in(&mut events, pane).await, Some((name, false)));
    let anew = answer_in(&core, &mut events, pane, asks, &answers).await;
    assert_eq!(anew, "file=<>");
    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );
    remembers(&core, &[]).await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn only_a_session_remembered_for_the_profile_is_taken_up() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let other = stored(&core, &server, true).await;
    assert_ne!(profile.id, other.id);

    // A name nobody remembers is no way into a session, whatever it is.
    for name in ["mimir-00000000-000000000000", "0", "", "not a name", "-t"] {
        let refused = take_up(&core, &profile.id, name).await;
        assert!(
            matches!(
                refused,
                Response::Error {
                    code: ErrorCode::Invalid,
                    ..
                }
            ),
            "{name:?}: {refused:?}"
        );
    }
    assert_eq!(server.logins(), 0);

    // A session of one profile is not entered in the name of another.
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (name, _) = kept_in(&mut events, pane).await.expect("kept");
    let refused = take_up(&core, &other.id, &name).await;
    assert!(
        matches!(
            refused,
            Response::Error {
                code: ErrorCode::Invalid,
                ..
            }
        ),
        "{refused:?}"
    );
    assert_eq!(
        core.request(Request::ListPanes {}).await,
        Response::Panes { panes: vec![pane] }
    );
    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );
    remembers(&core, &[]).await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Fails if a session whose way was cut is forgotten like one that is over
/// (`run_stages` in `src/core.rs`: `exit == Some(Exit::Unknown)` taken out
/// of the condition above `remembered.forget`).
#[tokio::test]
async fn a_session_that_is_over_is_forgotten_and_one_that_was_lost_is_not() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane: first } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (left, _) = kept_in(&mut events, first).await.expect("kept");
    let Response::PaneOpened { pane: second } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (cut, _) = kept_in(&mut events, second).await.expect("kept");
    let mut both = vec![of(&profile, &left), of(&profile, &cut)];
    both.sort_by(|a, b| a.session.cmp(&b.session));
    assert_eq!(remembered(&core).await, both);
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    let made = async {
        while host.sessions().await.len() != 2 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(PATIENCE, made)
        .await
        .expect("two sessions are made");

    // The shell of the first session is left: there is nothing to come
    // back to.
    core.request(Request::Input {
        pane: first,
        bytes: b"exit\n".to_vec(),
    })
    .await;
    assert_eq!(ended(&mut events, first).await, Exit::Unknown);
    remembers(&core, &[of(&profile, &cut)]).await;

    // The way to the second is cut: it runs on, and Mimir still knows of
    // it.
    host.disconnect().await;
    // No pause before the look (finding TQ-4): the core decides whether a
    // session is forgotten, and has written that down, before it lets the
    // pane say how it ended (`run_stages` in `src/core.rs`: the `forget`
    // is awaited above the `PtyEvent::Exited` it sends). So the end of the
    // pane is behind everything that could forget its session.
    assert_eq!(ended(&mut events, second).await, Exit::Lost);
    assert_eq!(remembered(&core).await, [of(&profile, &cut)]);

    connect(&host).await;
    host.end_session(&cut).await.unwrap();
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Fails if a session that was left is forgotten like one that was ended
/// (`run_stages` in `src/core.rs`: `&& !stages.was_left()` taken out of
/// the condition above `remembered.forget`).
#[tokio::test]
async fn a_pane_on_a_host_that_is_let_go_leaves_its_session_running_and_remembered() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane: kept_one } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (name, _) = kept_in(&mut events, kept_one).await.expect("kept");
    core.request(Request::Input {
        pane: kept_one,
        bytes: b"marker=on-$((5 + 4)); echo set-$marker\n".to_vec(),
    })
    .await;
    printed(&mut events, kept_one, "set-on-9").await;
    // A second pane stays, so that the connection stands to look with.
    let Response::PaneOpened { pane: other } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (other_name, _) = kept_in(&mut events, other).await.expect("kept");

    assert_eq!(
        timeout(
            PATIENCE,
            core.request(Request::DetachPane { pane: kept_one })
        )
        .await
        .expect("detaches in time"),
        Response::Done
    );

    // The pane is gone; its session runs on, is still remembered and is
    // listed on the host as one without a pane.
    assert_eq!(
        core.request(Request::ListPanes {}).await,
        Response::Panes { panes: vec![other] }
    );
    // No pause before the look (finding TQ-4): the answer to the request
    // comes when the pane's program has ended for it (`Pane::close` in
    // `src/pane.rs` waits for `PtyEvent::Exited`), and the core sends that
    // only after it has decided whether the session is forgotten
    // (`run_stages` in `src/core.rs`). The answer above is behind
    // everything that could forget the session.
    let mut both = vec![of(&profile, &name), of(&profile, &other_name)];
    both.sort_by(|a, b| a.session.cmp(&b.session));
    assert_eq!(remembered(&core).await, both);
    let (connected, sessions) = on_host(&core, &profile).await;
    assert!(connected);
    assert!(sessions.contains(&name), "{sessions:?}");
    // Taken up again, it has the program that ran on.
    let Response::PaneOpened { pane } = take_up(&core, &profile.id, &name).await else {
        panic!("no pane");
    };
    assert_eq!(kept_in(&mut events, pane).await, Some((name.clone(), true)));
    core.request(Request::Input {
        pane,
        bytes: b"echo still-$marker\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "still-on-9").await;
    for pane in [pane, other] {
        core.request(Request::ClosePane { pane }).await;
    }
    remembers(&core, &[]).await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_pane_on_a_host_without_a_session_is_not_let_go() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, false).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, pane).await;

    let response = core.request(Request::DetachPane { pane }).await;

    // Its shell would end with the pane: nothing is closed.
    assert!(
        matches!(
            response,
            Response::Error {
                code: ErrorCode::Invalid,
                ..
            }
        ),
        "{response:?}"
    );
    assert_eq!(
        core.request(Request::ListPanes {}).await,
        Response::Panes { panes: vec![pane] }
    );
    core.request(Request::Input {
        pane,
        bytes: b"echo alive-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "alive-42").await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_pane_without_a_session_leaves_nothing_to_remember() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, false).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, pane).await;
    core.request(Request::Input {
        pane,
        bytes: b"echo plain-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "plain-42").await;

    assert_eq!(remembered(&core).await, []);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// The sessions of a profile on its host, as the core lists them.
async fn on_host(core: &Core, profile: &SshProfile) -> (bool, Vec<String>) {
    let request = Request::ListSessionsOnHost {
        profile: profile.id.clone(),
    };
    match timeout(PATIENCE, core.request(request)).await {
        Ok(Response::SessionsOnHost {
            connected,
            sessions,
        }) => (connected, sessions),
        other => panic!("no list of the sessions on the host: {other:?}"),
    }
}

/// Makes a session of this name on the "host" behind the core's back and
/// lets go of it: a session without a pane.
async fn left_behind(host: &SshHost, name: &str) {
    let mut session = host
        .open(in_session(name, "echo left-$((40 + 2)); cat"))
        .expect("the session starts");
    output_until(&mut session, "left-42").await;
    session.leave();
}

async fn end_on_host(core: &Core, profile: &str, session: &str) -> Response {
    let request = Request::EndHostSession {
        profile: profile.to_owned(),
        session: session.to_owned(),
    };
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

#[tokio::test]
async fn the_sessions_of_a_profile_on_its_host_are_listed_with_and_without_a_pane() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;

    // Without a connection nothing is known about the host, and asking
    // makes none.
    assert_eq!(on_host(&core, &profile).await, (false, vec![]));
    assert_eq!(server.logins(), 0);

    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (shown, _) = kept_in(&mut events, pane).await.expect("kept");
    core.request(Request::Input {
        pane,
        bytes: b"echo there-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "there-42").await;
    assert_eq!(on_host(&core, &profile).await, (true, vec![shown.clone()]));

    // A session of this profile that no pane shows, and two that are not
    // this profile's: one of another profile, one of nobody's naming.
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    let orphan = format!("mimir-{}-feedfeedfeed", &profile.id[..8]);
    left_behind(&host, &orphan).await;
    left_behind(&host, "mimir-ffffffff-000000000000").await;
    left_behind(&host, "somebody-elses").await;

    let mut expected = vec![shown.clone(), orphan.clone()];
    expected.sort();
    assert_eq!(on_host(&core, &profile).await, (true, expected));
    // Seeing a session is not remembering it: the next run opens no pane
    // for what had none.
    assert_eq!(remembered(&core).await, [of(&profile, &shown)]);
    assert_eq!(server.logins(), 1);

    for name in [&orphan, "mimir-ffffffff-000000000000", "somebody-elses"] {
        host.end_session(name).await.unwrap();
    }
    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );
    remembers(&core, &[]).await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_session_without_a_pane_gets_one_and_can_be_ended_by_its_name() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (shown, _) = kept_in(&mut events, pane).await.expect("kept");
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    let orphan = format!("mimir-{}-feedfeedfeed", &profile.id[..8]);
    let other = format!("mimir-{}-beefbeefbeef", &profile.id[..8]);
    left_behind(&host, &orphan).await;
    left_behind(&host, &other).await;

    // A pane for the session that had none: it finds the program that ran
    // there, and from then on the session is remembered like any other.
    let Response::PaneOpened { pane: second } = take_up(&core, &profile.id, &orphan).await else {
        panic!("no pane");
    };
    assert_eq!(
        kept_in(&mut events, second).await,
        Some((orphan.clone(), true))
    );
    printed(&mut events, second, "left-42").await;
    assert!(remembered(&core).await.contains(&of(&profile, &orphan)));

    // A session of the profile that is not on the host and that nobody
    // remembers is not made by naming it.
    let missing = format!("mimir-{}-000000000000", &profile.id[..8]);
    let Response::PaneOpened { pane: third } = take_up(&core, &profile.id, &missing).await else {
        panic!("no pane");
    };
    assert_eq!(ended(&mut events, third).await, Exit::Lost);
    assert!(!host.sessions().await.contains(&missing));
    assert!(!remembered(&core).await.contains(&of(&profile, &missing)));

    // Ending by name: this session and no other.
    assert_eq!(
        end_on_host(&core, &profile.id, &other).await,
        Response::Done
    );
    let mut left = vec![shown.clone(), orphan.clone()];
    left.sort();
    assert_eq!(on_host(&core, &profile).await, (true, left));
    // A name that is not this profile's is not ended in its name.
    for name in ["somebody-elses", "", "mimir-ffffffff-000000000000", "-t"] {
        let refused = end_on_host(&core, &profile.id, name).await;
        assert!(
            matches!(
                refused,
                Response::Error {
                    code: ErrorCode::Invalid,
                    ..
                }
            ),
            "{name:?}: {refused:?}"
        );
    }
    // Ending the session a pane shows ends that pane's program, and the
    // session is forgotten.
    assert_eq!(
        end_on_host(&core, &profile.id, &orphan).await,
        Response::Done
    );
    assert_eq!(ended(&mut events, second).await, Exit::Unknown);
    remembers(&core, &[of(&profile, &shown)]).await;

    // Without the connection nothing is ended, and nobody is asked for
    // anything.
    let logins = server.logins();
    host.disconnect().await;
    let refused = end_on_host(&core, &profile.id, &shown).await;
    assert!(
        matches!(
            refused,
            Response::Error {
                code: ErrorCode::Unavailable,
                ..
            }
        ),
        "{refused:?}"
    );
    assert_eq!(server.logins(), logins);
    connect(&host).await;
    host.end_session(&shown).await.unwrap();
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// The profile of `target`, reached through `jump`: the same user there,
/// with the key the jump host knows.
fn through(jump: &Server, target: &Server) -> SshProfile {
    SshProfile {
        jumps: vec![SshJump {
            host: "127.0.0.1".to_owned(),
            port: jump.port,
            user: String::new(),
            auth: SshAuth::Key,
            key_path: jump.path("user_key").to_string_lossy().into_owned(),
            ..SshJump::default()
        }],
        ..target.profile()
    }
}

/// A host behind a jump host, with a client that knows the host keys of
/// both already.
fn behind(jump: &Server, target: &Server) -> SshHost {
    let known = std::fs::read_to_string(target.path("known_hosts")).unwrap()
        + &std::fs::read_to_string(jump.path("known_hosts")).unwrap();
    std::fs::write(target.path("known_hosts"), known).unwrap();
    SshHost::new(through(jump, target), target.client()).expect("a good profile")
}

#[tokio::test]
async fn a_profile_with_a_jump_host_reaches_its_host_through_it() {
    let (Some(jump), Some(target)) = (Server::start(), Server::start()) else {
        return;
    };
    let host = behind(&jump, &target);

    connect(&host).await;

    // One login at each: the way to the target went through the jump host.
    assert_eq!((jump.logins(), target.logins()), (1, 1));
    // What runs, runs on the target: its home is the target's.
    let home = host
        .run(&words(&["sh", "-c", "echo \"$HOME\""]))
        .await
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&home).trim(),
        target.path("home").to_string_lossy()
    );
    // A shell goes the same way, and nobody logs in again for it.
    let mut shell = host
        .open(SessionSpec {
            session: None,
            command: Some(words(&["sh", "-c", "echo shell-behind-the-jump"])),
            directory: None,
            size: SIZE,
            scrollback: 1000,
            isolated: false,
        })
        .expect("ssh starts");
    let (output, exit) = to_the_end(&mut shell).await;
    assert!(output.contains("shell-behind-the-jump"), "{output}");
    assert_eq!(exit, Exit::Code(0));
    assert_eq!((jump.logins(), target.logins()), (1, 1));
}

#[tokio::test]
async fn the_jump_host_and_the_target_are_asked_about_separately() {
    let (Some(jump), Some(target)) = (Server::start_unknown(), Server::start_unknown()) else {
        return;
    };
    let host = SshHost::new(through(&jump, &target), target.client()).expect("a good profile");
    let mut connecting = host.connect(SIZE).await.expect("ssh starts");

    // First the jump host, by its own address.
    let first = output_until(&mut connecting, "(yes/no").await;
    assert!(
        first.contains(&format!("[127.0.0.1]:{}", jump.port)),
        "{first}"
    );
    assert!(
        !first.contains(&format!("[127.0.0.1]:{}", target.port)),
        "{first}"
    );
    assert_eq!((jump.logins(), target.logins()), (0, 0));
    connecting.try_write(b"yes\n".to_vec()).unwrap();

    // Then the target, with its own key: a yes for the jump host is no
    // yes for what is behind it.
    let second = output_until(&mut connecting, "(yes/no").await;
    assert!(
        second.contains(&format!("[127.0.0.1]:{}", target.port)),
        "{second}"
    );
    assert_eq!((jump.logins(), target.logins()), (1, 0));
    connecting.try_write(b"no\n".to_vec()).unwrap();
    let (_, exit) = to_the_end(&mut connecting).await;

    assert_ne!(exit, Exit::Code(0));
    assert!(!host.connected().await);
    assert_eq!(target.logins(), 0);
    // Only the jump host was taken into the file of known hosts.
    let known = std::fs::read_to_string(target.path("known_hosts")).unwrap();
    assert_eq!(known.lines().count(), 1, "{known}");
    assert!(
        known.contains(&format!("[127.0.0.1]:{}", jump.port)),
        "{known}"
    );
}

#[tokio::test]
async fn without_the_shared_connection_nothing_goes_through_the_jump_host() {
    let (Some(jump), Some(target)) = (Server::start(), Server::start()) else {
        return;
    };
    let host = behind(&jump, &target);
    connect(&host).await;
    host.disconnect().await;
    assert!(!host.connected().await);

    // The side channel never makes a connection of its own, and so no
    // jump either: nobody logs in anywhere.
    assert!(host.run(&words(&["true"])).await.is_err());
    assert_eq!((jump.logins(), target.logins()), (1, 1));

    // Connecting again makes the jump anew.
    connect(&host).await;
    assert_eq!((jump.logins(), target.logins()), (2, 2));
}

#[tokio::test]
async fn a_shell_never_makes_the_connection_itself_and_the_login_goes_through_the_jump_host() {
    let (Some(jump), Some(target)) = (Server::start(), Server::start()) else {
        return;
    };
    let host = behind(&jump, &target);
    assert!(!host.connected().await);

    // Nobody made the shared connection: the shell does not make it either
    // (`docs/SPEC.md`, "Nur die Anmeldung meldet sich an"); nobody logs in
    // anywhere, not on the jump host, not on the target.
    let refused = host.open(SessionSpec {
        session: None,
        command: Some(words(&["sh", "-c", "echo made-it-myself"])),
        directory: None,
        size: SIZE,
        scrollback: 1000,
        isolated: false,
    });
    assert!(refused.is_err());
    assert_eq!((jump.logins(), target.logins()), (0, 0));

    // The login makes it, by the way the profile names, not straight to
    // the target; the shell rides on it.
    connect(&host).await;
    let mut shell = host
        .open(SessionSpec {
            session: None,
            command: Some(words(&["sh", "-c", "echo made-it-myself"])),
            directory: None,
            size: SIZE,
            scrollback: 1000,
            isolated: false,
        })
        .expect("ssh starts");
    let (output, exit) = to_the_end(&mut shell).await;

    assert!(output.contains("made-it-myself"), "{output}");
    assert_eq!(exit, Exit::Code(0));
    assert_eq!((jump.logins(), target.logins()), (1, 1));
}

#[test]
fn values_of_a_jump_host_that_ssh_or_a_shell_would_read_differently_are_refused() {
    let client = || SshClient {
        program: "ssh".into(),
        config: Some("/dev/null".into()),
        known_hosts: None,
        own_known_hosts: None,
        agent: false,
        control_directory: "/nonexistent/control".into(),
    };
    let good = SshProfile {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        host: "example.invalid".to_owned(),
        user: "dev".to_owned(),
        jumps: vec![SshJump {
            host: "bastion.invalid".to_owned(),
            port: 2222,
            user: "ops".to_owned(),
            auth: SshAuth::Key,
            // A blank is no trouble: the word is quoted.
            key_path: "~/.ssh/my key".to_owned(),
            ..SshJump::default()
        }],
        ..SshProfile::default()
    };
    assert!(SshHost::new(good.clone(), client()).is_ok());
    // Without a user of its own the jump host is asked as the target's.
    let mut same_user = good.clone();
    same_user.jumps[0].user = String::new();
    assert!(SshHost::new(same_user, client()).is_ok());

    type Change = fn(&mut SshJump);
    let changes: [(&str, Change); 14] = [
        ("an option as host", |j| j.host = "-oProxyCommand=id".into()),
        ("no host", |j| j.host = String::new()),
        ("a host with a space", |j| j.host = "a b".into()),
        ("a host with a command", |j| j.host = "a;id".into()),
        ("a host with a quote", |j| j.host = "a'b".into()),
        ("a user in the host", |j| {
            j.host = "root@bastion.invalid".into()
        }),
        ("an option as user", |j| j.user = "-oProxyCommand=id".into()),
        ("a user with a space", |j| j.user = "a b".into()),
        ("a user that ends a quote in some shells", |j| {
            j.user = "ops\\".into()
        }),
        ("port zero", |j| j.port = 0),
        ("an option as key", |j| {
            j.key_path = "-oProxyCommand=id".into()
        }),
        ("no key for a login with a key", |j| {
            j.key_path = String::new()
        }),
        ("a key with a quote", |j| j.key_path = "~/.ssh/it's".into()),
        ("a key with a token of ssh", |j| {
            j.key_path = "~/.ssh/%h".into()
        }),
    ];
    for (what, change) in changes {
        let mut profile = good.clone();
        change(&mut profile.jumps[0]);
        let refused = SshHost::new(profile, client());
        assert!(matches!(refused, Err(HostError::Invalid(_))), "{what}");
    }
}

/// Opens this many panes on the host of the profile, one after the other,
/// and expects each to say whether it is kept as `kept_expected` says.
async fn panes_on_host(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    profile: &SshProfile,
    count: usize,
    kept_expected: bool,
) -> Vec<PaneId> {
    let mut panes = Vec::new();
    for number in 1..=count {
        let Response::PaneOpened { pane } = open_on_host(core, &profile.id).await else {
            panic!("no pane {number}");
        };
        assert_eq!(kept(events, pane).await, kept_expected, "pane {number}");
        panes.push(pane);
    }
    panes
}

/// Each of the panes has a shell that answers.
async fn all_answer(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    panes: &[PaneId],
) {
    for (number, pane) in panes.iter().enumerate() {
        core.request(Request::Input {
            pane: *pane,
            bytes: format!("echo alive-$(({number} + 100))\n").into_bytes(),
        })
        .await;
        printed(events, *pane, &format!("alive-{}", number + 100)).await;
    }
}

#[tokio::test]
async fn a_host_carries_more_panes_than_its_server_allows_sessions_on_one_connection() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;

    // An SSH server allows ten sessions on one connection unless its
    // owner says otherwise (`MaxSessions`). Twelve panes are more: each
    // still gets its session in tmux, and a second connection carries
    // what the first has no room for.
    let panes = panes_on_host(&core, &mut events, &profile, 12, true).await;
    all_answer(&core, &mut events, &panes).await;
    assert_eq!(server.logins(), 2);
    // Beside the panes there is still room to ask the host something.
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    assert_eq!(host.sessions().await.len(), 12);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn panes_without_tmux_share_connections_the_same_way() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, false).await;

    // Such a pane has no session: it is a shell on the host, and says so.
    let panes = panes_on_host(&core, &mut events, &profile, 12, false).await;
    all_answer(&core, &mut events, &panes).await;
    // Not one login for each pane beyond the tenth, and none that failed.
    assert_eq!(server.logins(), 2);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn panes_that_are_opened_at_the_same_moment_share_connections_too() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, false).await;

    // Nobody waits for one pane before the next is asked for, as when
    // Mimir starts and brings back what was open.
    let mut panes = Vec::new();
    for number in 1..=12 {
        let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
            panic!("no pane {number}");
        };
        panes.push(pane);
    }
    all_are_there(&mut events, &panes).await;
    all_answer(&core, &mut events, &panes).await;
    assert_eq!(server.logins(), 2);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_server_that_allows_few_sessions_gets_more_connections_and_keeps_room_beside_them() {
    let Some(server) = Server::start_allowing(3) else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;

    // Three sessions on a connection: two panes and room for a question
    // beside them. Five panes need three connections.
    let panes = panes_on_host(&core, &mut events, &profile, 5, true).await;
    all_answer(&core, &mut events, &panes).await;
    assert_eq!(server.logins(), 3);
    // The room beside the panes is there: the core can ask the host.
    match core
        .request(Request::ListSessionsOnHost {
            profile: profile.id.clone(),
        })
        .await
    {
        Response::SessionsOnHost {
            connected,
            sessions,
        } => {
            assert!(connected);
            assert_eq!(sessions.len(), 5, "{sessions:?}");
        }
        other => panic!("{other:?}"),
    }
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_server_that_allows_one_session_on_a_connection_gets_a_connection_for_each_pane() {
    let Some(server) = Server::start_allowing(1) else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;

    // The strictest a server can be. Each pane still gets its session in
    // tmux: what is asked of the host before the session is opened goes
    // over the pane's own connection, while that still has its one place.
    let panes = panes_on_host(&core, &mut events, &profile, 3, true).await;
    all_answer(&core, &mut events, &panes).await;
    assert_eq!(server.logins(), 3);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_place_on_a_connection_is_free_again_when_its_pane_is_closed() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;

    let panes = panes_on_host(&core, &mut events, &profile, 8, true).await;
    assert_eq!(server.logins(), 1);
    // Three go, three come: the places of those that went are taken, and
    // nobody logs in again.
    for pane in &panes[..3] {
        assert_eq!(
            core.request(Request::ClosePane { pane: *pane }).await,
            Response::Done
        );
    }
    // A place is free when the session's own way to the host has ended,
    // which is a moment after the session is gone from the host.
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    let gone = async {
        while host.sessions().await.len() != 5 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(PATIENCE, gone).await.expect("three sessions end");
    // This pause is no proof of anything that must not happen (finding
    // TQ-4): it gives the core the moment between the end of a pane and
    // the freeing of its place (`run_stages` in `src/core.rs` lets go of
    // `place` when it returns, after the pane has heard of its end). Too
    // short, it makes the test fail with a second login, never pass: the
    // core has no request that says how many places are taken, which a
    // wait without a clock would need.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let more = panes_on_host(&core, &mut events, &profile, 3, true).await;
    all_answer(&core, &mut events, &more).await;
    assert_eq!(server.logins(), 1);
    // One more than a connection takes goes to a second one.
    panes_on_host(&core, &mut events, &profile, 1, true).await;
    assert_eq!(server.logins(), 2);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Stores the profile of the test server with this change; the core gives
/// the id.
async fn stored_as(
    core: &Core,
    server: &Server,
    change: impl FnOnce(&mut SshProfile),
) -> SshProfile {
    let mut profile = SshProfile {
        id: String::new(),
        ..server.profile()
    };
    change(&mut profile);
    let profile = Box::new(profile);
    match core.request(Request::SaveProfile { profile }).await {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    }
}

/// What the variable `RC_MARK` holds in the shell of a new pane on the
/// host of this profile, between brackets.
async fn mark_in_a_new_pane(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    profile: &SshProfile,
) -> String {
    let Response::PaneOpened { pane } = open_on_host(core, &profile.id).await else {
        panic!("no pane");
    };
    assert_eq!(kept(events, pane).await, profile.tmux);
    core.request(Request::Input {
        pane,
        bytes: b"echo \"mark=<$RC_MARK>\"\n".to_vec(),
    })
    .await;
    // What was typed is echoed with the name of the variable in it; what
    // the shell prints has its value there.
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                output.extend_from_slice(&bytes);
                let text = String::from_utf8_lossy(&output).into_owned();
                for value in ["from-the-host", ""] {
                    if text.contains(&format!("mark=<{value}>")) {
                        return value.to_owned();
                    }
                }
            }
            Ok(Some(_)) => {}
            other => panic!(
                "no mark: {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

#[tokio::test]
async fn a_profile_with_a_clean_shell_reads_none_of_the_settings_on_the_host() {
    use mimir_proto::ssh::SshShell;
    let Some(server) = Server::start() else {
        return;
    };
    // Whatever a shell reads at its start on this "host" leaves a mark.
    for file in [
        ".profile",
        ".bash_profile",
        ".bashrc",
        ".zshenv",
        ".zprofile",
        ".zshrc",
    ] {
        std::fs::write(
            server.path("home").join(file),
            "export RC_MARK=from-the-host\n",
        )
        .unwrap();
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let mut kinds = vec![false];
    if tmux_is_installed() {
        kinds.push(true);
    }
    for tmux in kinds {
        // The host's own settings are read, as the profile says ...
        let own = stored_as(&core, &server, |profile| profile.tmux = tmux).await;
        assert_eq!(
            mark_in_a_new_pane(&core, &mut events, &own).await,
            "from-the-host",
            "tmux: {tmux}"
        );
        // ... and none of them where the profile asks for a clean shell.
        let clean = stored_as(&core, &server, |profile| {
            profile.tmux = tmux;
            profile.shell = SshShell::Clean;
        })
        .await;
        assert_eq!(
            mark_in_a_new_pane(&core, &mut events, &clean).await,
            "",
            "tmux: {tmux}"
        );
    }
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Every file below the home of the "host", by its path from there.
fn files_on_host(server: &Server) -> Vec<String> {
    let home = server.path("home");
    let mut found = Vec::new();
    let mut left = vec![home.clone()];
    while let Some(next) = left.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else {
                found.push(path.strip_prefix(&home).unwrap().display().to_string());
            }
        }
    }
    found.sort();
    found
}

/// What the shell of a pane prints for this text, once it has printed
/// one of the answers that are expected.
async fn answer_in(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    pane: PaneId,
    typed: &str,
    answers: &[&str],
) -> String {
    core.request(Request::Input {
        pane,
        bytes: format!("{typed}\n").into_bytes(),
    })
    .await;
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                output.extend_from_slice(&bytes);
                let text = String::from_utf8_lossy(&output).into_owned();
                if let Some(answer) = answers.iter().find(|answer| text.contains(**answer)) {
                    return (*answer).to_owned();
                }
            }
            Ok(Some(_)) => {}
            other => panic!(
                "no answer: {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

/// How many processes of this machine have this text in their command
/// line, as every user of it can see.
fn command_lines_with(text: &str) -> usize {
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok())
        .filter(|line| String::from_utf8_lossy(line).contains(text))
        .count()
}

#[tokio::test]
async fn a_profile_with_own_settings_gets_them_without_a_file_on_the_host() {
    use mimir_proto::ssh::SshShell;
    let Some(server) = Server::start() else {
        return;
    };
    // The settings of the host leave a mark; the user's own leave another.
    for file in [".profile", ".bash_profile", ".bashrc"] {
        std::fs::write(
            server.path("home").join(file),
            "export RC_MARK=from-the-host\n",
        )
        .unwrap();
    }
    // Larger than tmux takes in one command, with the signs that mean
    // something to a shell, to ssh or to tmux, and with a last line that
    // only counts if all of it arrived.
    // `~.` after a line break ends an `ssh` that looks for its own signs.
    let mut own =
        String::from("-x() { :; }\n~. 2>/dev/null\nOWN_FIRST='it'\"'\"'s #{pane_id} %h $HOME;'\n");
    while own.len() < 40_000 {
        own.push_str("# a line of the user's own settings; with a semicolon;\n-y() { :; }\\\n\n");
    }
    own.push_str("OWN_LAST=all-of-it\n");
    let local = server.path("own-settings.bashrc");
    std::fs::write(&local, &own).unwrap();
    let before = files_on_host(&server);

    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let mut kinds = vec![false];
    if tmux_is_installed() {
        kinds.push(true);
    }
    for tmux in kinds {
        let profile = stored_as(&core, &server, |profile| {
            profile.tmux = tmux;
            profile.shell = SshShell::Own;
            profile.shell_settings = local.to_string_lossy().into_owned();
        })
        .await;
        let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
            panic!("no pane");
        };
        assert_eq!(kept(&mut events, pane).await, tmux);
        // In no command line, neither here nor on the "host", which is
        // this machine too (finding M17 of the council).
        assert_eq!(command_lines_with("a line of the user's own settings"), 0);
        // The user's own settings are there, whole and unchanged ...
        let last = answer_in(
            &core,
            &mut events,
            pane,
            "echo \"last=<$OWN_LAST>\"",
            &["last=<all-of-it>", "last=<>"],
        )
        .await;
        assert_eq!(last, "last=<all-of-it>", "tmux: {tmux}");
        // What is typed is echoed with the names of the variables in it;
        // what the shell prints has their values there.
        let first = answer_in(
            &core,
            &mut events,
            pane,
            "[ \"$OWN_FIRST\" = \"it's #{pane_id} %h \\$HOME;\" ]; echo \"first=<$?>\"",
            &["first=<0>", "first=<1>"],
        )
        .await;
        assert_eq!(first, "first=<0>", "tmux: {tmux}");
        // ... and they stand in the place of the host's own: nothing of
        // those reaches this shell, not even through its environment.
        let host = answer_in(
            &core,
            &mut events,
            pane,
            "echo \"mark=<$RC_MARK>\"",
            &["mark=<>", "mark=<from-the-host>"],
        )
        .await;
        assert_eq!(host, "mark=<>", "tmux: {tmux}");
    }
    // Nothing was written on the host.
    assert_eq!(files_on_host(&server), before);
    // And tmux on the host keeps nothing of the settings.
    if tmux_is_installed() {
        let buffers = Command::new("tmux")
            .args(["-L", "mimir", "-f", "/dev/null", "list-buffers"])
            .env("TMUX_TMPDIR", server.path("tmux"))
            .env_remove("TMUX")
            .output()
            .unwrap();
        let buffers = String::from_utf8_lossy(&buffers.stdout).into_owned();
        assert_eq!(buffers, "");
        let options = Command::new("tmux")
            .args(["-L", "mimir", "-f", "/dev/null", "show-options", "-s"])
            .env("TMUX_TMPDIR", server.path("tmux"))
            .env_remove("TMUX")
            .output()
            .unwrap();
        let options = String::from_utf8_lossy(&options.stdout).into_owned();
        assert!(!options.contains("@mimir-rc"), "{options}");
        assert!(options.contains("exit-empty on"), "{options}");
    }
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn own_settings_that_cannot_be_carried_end_the_pane_with_the_reason() {
    use mimir_proto::ssh::SshShell;
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let too_large = server.path("too-large.bashrc");
    std::fs::write(&too_large, "#".repeat(70_000)).unwrap();
    let cases = [
        (server.path("missing.bashrc"), "cannot be read"),
        (too_large, "65536"),
    ];
    for (file, reason) in cases {
        let profile = stored_as(&core, &server, |profile| {
            profile.tmux = false;
            profile.shell = SshShell::Own;
            profile.shell_settings = file.to_string_lossy().into_owned();
        })
        .await;
        let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
            panic!("no pane");
        };
        // No shell with other settings than those that were asked for:
        // the pane ends and says why.
        let mut output = Vec::new();
        let exit = loop {
            match timeout(PATIENCE, events.recv()).await {
                Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                    output.extend_from_slice(&bytes)
                }
                Ok(Some(Event::PaneExited { pane: from, exit })) if from == pane => break exit,
                Ok(Some(_)) => {}
                other => panic!("no end: {other:?}"),
            }
        };
        let said = String::from_utf8_lossy(&output).into_owned();
        assert_eq!(exit, Exit::Lost, "{said}");
        assert!(said.contains(reason), "{reason}: {said}");
    }
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

// What a host says about the coding agents that run on it: the first
// process of a session, the processes, where one of them works, and the
// files below the home of the user. The "host" is this machine with a
// temporary home, so the tests can put files there and start a program
// that the host then finds.

/// The directory of a made-up project below the home on the "host", named
/// the way a coding agent names it (the name starts with a dash), and the
/// path to it as the host is asked for it.
fn project_on(server: &Server) -> (PathBuf, HomePath) {
    let directory = server.path("home/.claude/projects/-srv-work");
    std::fs::create_dir_all(&directory).expect("the directory of a project");
    let path = HomePath::new([".claude", "projects", "-srv-work"]).expect("plain names");
    (directory, path)
}

/// The path of a file in the made-up project.
fn in_project(name: &str) -> HomePath {
    HomePath::new([".claude", "projects", "-srv-work", name]).expect("plain names")
}

/// Writes a file that was last changed `modified_s` seconds after the Unix
/// epoch.
fn write_at(file: &Path, content: &[u8], modified_s: u64) {
    std::fs::write(file, content).unwrap();
    let handle = std::fs::OpenOptions::new().write(true).open(file).unwrap();
    handle
        .set_modified(UNIX_EPOCH + Duration::from_secs(modified_s))
        .unwrap();
}

/// Makes a pipe nobody writes into: whoever opens it to read waits.
fn make_pipe(path: &Path) {
    let made = Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
}

/// A program of the test that does nothing for a while. It is ended with
/// the test, by the handle the test has of it and by nothing else.
struct Idle(std::process::Child);

impl Idle {
    fn start_in(directory: &Path) -> Self {
        let child = Command::new("sleep")
            .arg("600")
            .current_dir(directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("sleep starts");
        Self(child)
    }

    fn number(&self) -> u32 {
        self.0.id()
    }

    /// Ends the program and waits until the system has forgotten it.
    fn end(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Idle {
    fn drop(&mut self) {
        self.end();
    }
}

/// The number a script printed as `process <number> here`, whatever a
/// terminal wrote before it.
fn printed_process(output: &str) -> u32 {
    output
        .split("process ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|number| number.parse().ok())
        .unwrap_or_else(|| panic!("no process number in {output:?}"))
}

#[tokio::test]
async fn the_processes_of_the_host_are_listed_and_where_one_of_them_works_is_told() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    // A program the test starts is one of the processes of the "host". The
    // directory is named as the system names it: a temporary directory
    // may be reached through a link.
    let directory = server.path("home").canonicalize().unwrap();
    let mut idle = Idle::start_in(&directory);
    let number = idle.number();

    let listing = host.processes().await.unwrap();
    let told = host.working_directory(number).await.unwrap();
    idle.end();
    let gone = host.working_directory(number).await.unwrap();
    // A number no process has.
    let never = host.working_directory(u32::MAX).await.unwrap();

    // The listing is never printed here: it holds the command lines of
    // everything that runs on the machine of whoever runs the tests.
    assert!(listing.len() <= MAX_LISTING_BYTES);
    let own = number.to_string();
    let line = listing
        .lines()
        .find(|line| line.split_whitespace().next() == Some(own.as_str()))
        .expect("the program of the test is in the listing");
    let parts: Vec<&str> = line.split_whitespace().collect();
    // Number, parent, command line: the parent is this test.
    assert_eq!(parts[1], std::process::id().to_string());
    assert_eq!(&parts[2..], ["sleep", "600"]);
    assert_eq!(told.as_deref(), directory.to_str());
    assert_eq!(gone, None);
    assert_eq!(never, None);
    assert_eq!(server.logins(), 1, "all of it over the shared connection");
}

#[tokio::test]
async fn a_program_on_the_host_has_no_number_on_this_machine() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();

    // The `ssh` that makes the connection and the `ssh` that carries a
    // shell are programs of this machine. Their numbers say nothing about
    // what runs on the host, and nobody is to look for them among the
    // processes there.
    let mut connecting = host.connect(SIZE).await.expect("ssh starts");
    assert_eq!(connecting.process_id(), None);
    let (output, exit) = to_the_end(&mut connecting).await;
    assert_eq!(exit, Exit::Code(0), "{output}");
    let mut shell = host
        .open(SessionSpec {
            session: None,
            command: Some(words(&["/bin/sh", "-c", "echo there; cat"])),
            directory: None,
            size: SIZE,
            scrollback: 1000,
            isolated: false,
        })
        .expect("ssh starts");
    output_until(&mut shell, "there").await;

    assert_eq!(shell.process_id(), None);
    shell.end();
}

#[tokio::test]
async fn the_first_process_of_a_session_on_the_host_is_the_program_in_its_pane() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let host = server.host();
    connect(&host).await;
    // Before the tmux server of the host runs there is no session to ask
    // about, and asking starts none.
    assert_eq!(host.first_process("mimir-t-7").await.unwrap(), None);
    assert_eq!(host.sessions().await, Vec::<String>::new());
    let mut session = host
        .open(in_session(
            "mimir-t-7",
            "printf 'process %s here' $$; sleep 600",
        ))
        .expect("the session starts");
    let process = printed_process(&output_until(&mut session, " here").await);

    let first = host.first_process("mimir-t-7").await.unwrap();
    let missing = host.first_process("mimir-t-8").await.unwrap();
    // This session and no other whose name starts like it.
    let shorter = host.first_process("mimir-t").await.unwrap();

    assert_eq!(first, Some(process));
    assert_eq!(missing, None);
    assert_eq!(shorter, None);
    // The session itself has no number to give: the host is asked.
    assert_eq!(session.process_id(), None);
    // The name goes into a tmux target: only a plain one may.
    for name in ["", "a b", "a:b", "a.b", "=x", "-x", "x\n", "$1", "it's"] {
        assert!(
            matches!(host.first_process(name).await, Err(HostError::Invalid(_))),
            "{name:?}"
        );
    }
    session.end();
    assert_eq!(server.logins(), 1);
}

#[tokio::test]
async fn the_regular_files_of_a_directory_on_the_host_are_listed_with_size_and_time() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let (directory, path) = project_on(&server);
    write_at(&directory.join("one.jsonl"), b"12345", 1_700_000_000);
    write_at(&directory.join("two.jsonl"), b"", 1_700_000_060);
    // A name may start with a dot or a dash; neither is read as an option
    // by a program on the host.
    write_at(&directory.join(".hidden"), b"x", 1_700_000_120);
    write_at(&directory.join("-dash"), b"xy", 1_700_000_180);
    // What is no regular file is not listed, whatever it is called: not a
    // directory, not a link to a file that is listed, not a pipe.
    std::fs::create_dir(directory.join("directory.jsonl")).unwrap();
    symlink(directory.join("one.jsonl"), directory.join("link.jsonl")).unwrap();
    make_pipe(&directory.join("pipe.jsonl"));
    // A name that is not plain is left out: the listing comes from a host
    // and is data. A name with a line break in it does not become two
    // files either.
    for name in [
        "not plain.jsonl",
        "it's.jsonl",
        "line\nbreak.jsonl",
        "é.jsonl",
        "$HOME",
    ] {
        std::fs::write(directory.join(name), b"x").unwrap();
    }

    let mut files = host.list_files(&path).await.unwrap();
    files.sort_by(|one, other| one.name.cmp(&other.name));

    // The host tells the time in whole seconds.
    let file = |name: &str, modified_s: u64, size: u64| FileInfo {
        name: name.to_owned(),
        modified_ms: modified_s * 1000,
        size,
    };
    assert_eq!(
        files,
        [
            file("-dash", 1_700_000_180, 2),
            file(".hidden", 1_700_000_120, 1),
            file("one.jsonl", 1_700_000_000, 5),
            file("two.jsonl", 1_700_000_060, 0),
        ]
    );
    assert_eq!(server.logins(), 1);
}

// Fails if `LIST_ONE_BELOW` in `src/ssh/one_below.rs` loses `-mindepth 2`
// or `-maxdepth 2` (files beside or below the projects appear), `-type f`
// (the link, the pipe and the directory appear), the check `[ -L "./$name" ]`
// (the place behind a link is listed), or if `listed_file_below` takes a
// name that is not plain.
#[tokio::test]
async fn the_files_one_directory_below_are_listed_on_the_host_and_no_link_is_followed() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let (directory, _) = project_on(&server);
    let projects = directory.parent().expect("the projects").to_owned();
    write_at(&directory.join("one.jsonl"), b"12345", 1_700_000_000);
    let other = projects.join("-home-u-proj");
    std::fs::create_dir(&other).unwrap();
    write_at(&other.join("two.jsonl"), b"", 1_700_000_060);
    // Not one directory below: a file beside the projects, one a level
    // deeper.
    std::fs::write(projects.join("top.jsonl"), b"x").unwrap();
    std::fs::create_dir(directory.join("deeper")).unwrap();
    std::fs::write(directory.join("deeper/deep.jsonl"), b"x").unwrap();
    // No regular file: a directory, a link to a file that is listed, a
    // pipe. And a project that is a link to a place outside the home.
    std::fs::create_dir(directory.join("directory.jsonl")).unwrap();
    symlink(directory.join("one.jsonl"), directory.join("link.jsonl")).unwrap();
    make_pipe(&directory.join("pipe.jsonl"));
    let outside = server.path("outside");
    std::fs::create_dir_all(outside.join("project")).unwrap();
    std::fs::write(outside.join("project/secret.jsonl"), b"not for a list").unwrap();
    symlink(outside.join("project"), projects.join("linked")).unwrap();
    assert!(projects.join("linked/secret.jsonl").is_file());
    // Names that are not plain, of a file and of a project.
    for name in ["not plain.jsonl", "line\nbreak.jsonl", "$HOME", "a;b.jsonl"] {
        std::fs::write(directory.join(name), b"x").unwrap();
    }
    for name in ["with blank", "a;reboot", "line\nbreak"] {
        std::fs::create_dir(projects.join(name)).unwrap();
        std::fs::write(projects.join(name).join("inside.jsonl"), b"x").unwrap();
    }
    let at = |names: &[&str]| HomePath::new(names.iter().copied()).expect("plain names");

    // As the host hands them over: the file changed last first (finding
    // RS-7; fails if `LIST_ONE_BELOW` loses `sort -rn`).
    let files = host
        .list_files_one_below(&at(&[".claude", "projects"]))
        .await
        .unwrap();

    // The host tells the time in whole seconds.
    let file = |directory: &str, name: &str, modified_s: u64, size: u64| FileBelow {
        directory: directory.to_owned(),
        file: FileInfo {
            name: name.to_owned(),
            modified_ms: modified_s * 1000,
            size,
        },
    };
    assert_eq!(
        files,
        [
            file("-home-u-proj", "two.jsonl", 1_700_000_060, 0),
            file("-srv-work", "one.jsonl", 1_700_000_000, 5),
        ]
    );

    // A place that is a link, a file, or not there lists nothing.
    symlink(&projects, server.path("home/again")).unwrap();
    std::fs::write(server.path("home/file"), b"x").unwrap();
    let nowhere: [&[&str]; 4] = [&["again"], &["file"], &["missing"], &[".claude", "missing"]];
    for names in nowhere {
        let listed = host.list_files_one_below(&at(names)).await.unwrap();
        assert!(listed.is_empty(), "{names:?}: {listed:?}");
    }
    assert_eq!(server.logins(), 1);
}

#[tokio::test]
async fn a_directory_that_is_not_on_the_host_lists_nothing_and_a_link_leads_nowhere() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let home = server.path("home");
    // A place outside the home, with a file that is nobody's to read
    // through Mimir, and a link below the home that leads there. For the
    // host the file is below the home now.
    let outside = server.path("outside");
    std::fs::create_dir_all(outside.join("projects")).unwrap();
    std::fs::write(outside.join("projects/secret.jsonl"), b"not for a panel").unwrap();
    symlink(&outside, home.join("linked")).unwrap();
    assert!(home.join("linked/projects/secret.jsonl").is_file());
    std::fs::write(home.join("file"), b"x").unwrap();
    // An empty directory lists nothing too, and is no failure.
    std::fs::create_dir(home.join("empty")).unwrap();
    let at = |names: &[&str]| HomePath::new(names.iter().copied()).expect("plain names");

    let nowhere: [&[&str]; 7] = [
        &["no-such-directory"],
        &["no", "such", "directory"],
        // A link in the middle of the path, and a link at its end.
        &["linked", "projects"],
        &["linked"],
        // A file is no directory, and nothing is below it.
        &["file"],
        &["file", "below"],
        &["empty"],
    ];
    for names in nowhere {
        let listed = host.list_files(&at(names)).await.unwrap();
        assert!(listed.is_empty(), "{names:?}: {listed:?}");
    }
    // The file behind the link is not read either.
    let unread: [&[&str]; 2] = [&["linked", "projects", "secret.jsonl"], &["file", "below"]];
    for names in unread {
        let read = host.read_file_end(&at(names), 100).await.unwrap();
        assert_eq!(read, None, "{names:?}");
    }
}

#[tokio::test]
async fn the_end_of_a_file_on_the_host_is_read_and_all_of_a_short_file() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let (directory, _) = project_on(&server);
    // Not text, and longer than a command on the host may answer
    // otherwise: the end of a session file is.
    let content: Vec<u8> = (0..1_500_000u32).map(|n| (n * 31 % 251) as u8).collect();
    std::fs::write(directory.join("session.jsonl"), &content).unwrap();
    let file = in_project("session.jsonl");

    let end = host.read_file_end(&file, 1000).await.unwrap();
    let all = host.read_file_end(&file, 2 << 20).await.unwrap();
    let nothing = host.read_file_end(&file, 0).await.unwrap();

    // Megabytes are compared and not printed.
    assert!(
        end.as_deref() == Some(&content[content.len() - 1000..]),
        "the last thousand bytes of a file that is longer"
    );
    assert!(
        all.as_deref() == Some(&content[..]),
        "all of a file that is shorter than what was asked for"
    );
    // Nothing of a file that is there is not the same as no file.
    assert_eq!(nothing.as_deref(), Some(&b""[..]));
    assert_eq!(server.logins(), 1);
}

#[tokio::test]
async fn only_a_regular_file_on_the_host_is_read_not_a_link_a_directory_a_pipe_or_nothing() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let (directory, _) = project_on(&server);
    std::fs::write(directory.join("session.jsonl"), b"what an agent said").unwrap();
    symlink(
        directory.join("session.jsonl"),
        directory.join("link.jsonl"),
    )
    .unwrap();
    std::fs::create_dir(directory.join("directory.jsonl")).unwrap();
    make_pipe(&directory.join("pipe.jsonl"));

    for name in [
        "link.jsonl",
        "directory.jsonl",
        "pipe.jsonl",
        "missing.jsonl",
    ] {
        // Opening a pipe would wait for someone to write into it: it is
        // looked at and not opened.
        let read = timeout(PATIENCE, host.read_file_end(&in_project(name), 100))
            .await
            .unwrap_or_else(|_| panic!("{name} kept the reader waiting"))
            .unwrap();
        assert_eq!(read, None, "{name}");
    }
    // The file the link leads to is read under its own name, and a name
    // that starts with a dash is a name there too.
    std::fs::write(directory.join("-dash"), b"no option").unwrap();
    let read = host
        .read_file_end(&in_project("session.jsonl"), 100)
        .await
        .unwrap();
    let dashed = host.read_file_end(&in_project("-dash"), 100).await.unwrap();
    assert_eq!(read.as_deref(), Some(&b"what an agent said"[..]));
    assert_eq!(dashed.as_deref(), Some(&b"no option"[..]));
}

#[tokio::test]
async fn a_host_that_lacks_the_programs_says_that_it_cannot_answer() {
    // A "host" where programs are looked for in a place where there are
    // none: no tmux, no `ps`, no `stat`, no `tail`. Its shell still works.
    let Some(server) = Server::start_without_tmux() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let (directory, path) = project_on(&server);
    std::fs::write(directory.join("session.jsonl"), b"x").unwrap();

    let first = host.first_process("mimir-t-1").await;
    let processes = host.processes().await.map(|_| ());
    let listed = host.list_files(&path).await;
    let read = host.read_file_end(&in_project("session.jsonl"), 100).await;

    // Without tmux there is no session, and nothing to say about one.
    assert!(
        matches!(first, Err(HostError::NotSupported(_))),
        "{first:?}"
    );
    assert!(
        matches!(processes, Err(HostError::NotSupported(_))),
        "{processes:?}"
    );
    assert!(
        matches!(listed, Err(HostError::NotSupported(_))),
        "{listed:?}"
    );
    assert!(matches!(read, Err(HostError::NotSupported(_))), "{read:?}");
    // What is not there is found out by the shell alone: that is an
    // answer on such a host too.
    let nowhere = HomePath::new(["no-such-directory"]).unwrap();
    assert!(host.list_files(&nowhere).await.unwrap().is_empty());
    let missing = host.read_file_end(&in_project("missing.jsonl"), 100).await;
    assert_eq!(missing.unwrap(), None);
    // Where a process works is not told: no answer, and no failure.
    let own = host.working_directory(std::process::id()).await;
    assert_eq!(own.unwrap(), None);
    // The host says so before anybody asks.
    let can = host.capabilities().await;
    assert!(!can.processes && !can.resume);
    assert!(can.run && can.read_files);
}

#[tokio::test]
async fn without_the_connection_nothing_is_asked_about_agents_and_nobody_logs_in() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    let (directory, path) = project_on(&server);
    std::fs::write(directory.join("session.jsonl"), b"x").unwrap();
    let file = in_project("session.jsonl");

    // The key would let every one of them in. None may try: only a
    // terminal session makes a connection.
    let asked = async {
        [
            host.first_process("mimir-t-1").await.map(|_| ()),
            host.processes().await.map(|_| ()),
            host.working_directory(std::process::id()).await.map(|_| ()),
            host.list_files(&path).await.map(|_| ()),
            host.read_file_end(&file, 100).await.map(|_| ()),
        ]
    };
    let answers = timeout(PATIENCE, asked)
        .await
        .expect("each of them answers at once");

    for (question, refused) in answers.into_iter().enumerate() {
        assert!(
            matches!(refused, Err(HostError::NotConnected)),
            "question {question}: {refused:?}"
        );
    }
    assert_eq!(server.logins(), 0);
}

// The remote of a directory on the host.

/// Whether `git` is installed here. The "host" of these tests is this
/// machine, so it has the same programs.
/// Where it is not, that is said as a skip of the test that asked.
#[track_caller]
fn git_is_installed() -> bool {
    mimir_testkit::programs::need("git").is_some()
}

/// A throwaway repository below the home of the "host" of a test, with the
/// remote `origin` if one is named. No configuration of the user's is read.
fn repository_on_host(server: &Server, name: &str, remote: Option<&str>) -> PathBuf {
    let directory = server.path("home").join(name);
    std::fs::create_dir_all(&directory).unwrap();
    let git = |arguments: &[&str]| {
        let status = Command::new("git")
            .arg("-C")
            .arg(&directory)
            .args(arguments)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git starts");
        assert!(status.success(), "git {arguments:?}");
    };
    git(&["init", "--quiet"]);
    if let Some(remote) = remote {
        git(&["remote", "add", "origin", remote]);
    }
    directory
}

#[tokio::test]
async fn the_remote_of_a_directory_on_the_host_is_asked_over_the_shared_connection() {
    if !git_is_installed() {
        return;
    }
    let Some(server) = Server::start() else {
        return;
    };
    // With and without sessions in tmux: the question is the same.
    for tmux in [false, true] {
        let profile = SshProfile {
            tmux,
            ..server.profile()
        };
        let host = SshHost::new(profile, server.client()).expect("a good profile");
        connect(&host).await;
        let logins = server.logins();
        let directory = repository_on_host(
            &server,
            &format!("project-{tmux}"),
            Some("git@gitlab.example.org:group/project.git"),
        );

        let told = host
            .remote_origin(directory.to_str().unwrap())
            .await
            .expect("it is asked");

        assert_eq!(
            told.as_deref(),
            Some("git@gitlab.example.org:group/project.git"),
            "tmux {tmux}"
        );
        assert_eq!(server.logins(), logins, "it logged in nowhere");
    }
}

#[tokio::test]
async fn on_the_host_no_repository_and_no_remote_are_no_answer_and_no_failure() {
    if !git_is_installed() {
        return;
    }
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let without = repository_on_host(&server, "without", None);
    let plain = server.path("home/plain");
    std::fs::create_dir_all(&plain).unwrap();

    for directory in [
        without,
        plain,
        server.path("home/not-there"),
        PathBuf::from("/"),
    ] {
        let told = host.remote_origin(directory.to_str().unwrap()).await;
        assert!(matches!(told, Ok(None)), "{directory:?}: {told:?}");
    }
    // Not an absolute path of plain text: not even asked.
    for directory in ["", "relative", "/tmp/a\nb"] {
        let told = host.remote_origin(directory).await;
        assert!(matches!(told, Ok(None)), "{directory:?}: {told:?}");
    }
}

#[tokio::test]
async fn a_directory_name_with_blanks_and_quotes_reaches_the_host_as_one_word() {
    if !git_is_installed() {
        return;
    }
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    for name in [
        "with blank",
        "it's",
        "say \"hi\"",
        "dollar$HOME and `id`",
        "semi;colon && more",
    ] {
        let directory = repository_on_host(
            &server,
            name,
            Some("https://gitlab.example.org/group/project.git"),
        );

        let told = host.remote_origin(directory.to_str().unwrap()).await;

        assert_eq!(
            told.expect("it is asked").as_deref(),
            Some("https://gitlab.example.org/group/project.git"),
            "{name}"
        );
    }
}

#[tokio::test]
async fn without_the_connection_the_remote_is_not_asked_for_and_nobody_logs_in() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();

    let told = timeout(Duration::from_secs(5), host.remote_origin("/tmp"))
        .await
        .expect("it answers at once");

    assert!(matches!(told, Err(HostError::NotConnected)), "{told:?}");
    assert_eq!(server.logins(), 0);
}

/// Runs `git` in a directory on the "host" of a test, which is this
/// machine: no configuration of the user's is read.
fn git_on_host(directory: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .expect("git starts");
    assert!(output.status.success(), "git {arguments:?}");
    String::from_utf8(output.stdout)
        .expect("text")
        .trim_end()
        .to_owned()
}

/// A throwaway repository below the home of the "host", with one commit
/// on the branch `trunk`.
fn committed_on_host(server: &Server, name: &str) -> PathBuf {
    let directory = repository_on_host(server, name, None);
    git_on_host(&directory, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    git_on_host(
        &directory,
        &[
            "-c",
            "user.name=Mimir",
            "-c",
            "user.email=mimir@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "first",
        ],
    );
    directory
}

#[tokio::test]
async fn where_in_git_a_directory_on_the_host_is_is_asked_over_the_shared_connection() {
    use mimir_proto::{GitAt, GitHead};

    if !git_is_installed() {
        return;
    }
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let logins = server.logins();
    // In a directory whose name would be something else to a shell.
    let directory = committed_on_host(&server, "dollar$HOME and `id`; it's");
    let branch = |name: &str| GitHead {
        at: GitAt::Branch {
            name: name.to_owned(),
        },
        worktree: None,
    };

    // A branch, also one with odd characters in its name.
    let told = host.git_head(directory.to_str().unwrap()).await;
    assert_eq!(told.expect("it is asked"), Some(branch("trunk")));
    let odd = "feature/ä-ü-$HOME-`id`;&\"x\"";
    git_on_host(&directory, &["checkout", "--quiet", "-b", odd]);
    let told = host.git_head(directory.to_str().unwrap()).await;
    assert_eq!(told.expect("it is asked"), Some(branch(odd)));

    // A linked worktree, by its name, with its branch.
    let linked = server.path("home").join("hotfix");
    git_on_host(
        &directory,
        &[
            "worktree",
            "add",
            "-b",
            "fix/login",
            linked.to_str().unwrap(),
        ],
    );
    let told = host.git_head(linked.to_str().unwrap()).await;
    assert_eq!(
        told.expect("it is asked"),
        Some(GitHead {
            at: GitAt::Branch {
                name: "fix/login".to_owned()
            },
            worktree: Some("hotfix".to_owned()),
        })
    );

    // A detached head, by the short id of its commit.
    git_on_host(&directory, &["checkout", "--quiet", "--detach"]);
    let full = git_on_host(&directory, &["rev-parse", "HEAD"]);
    match host.git_head(directory.to_str().unwrap()).await {
        Ok(Some(GitHead {
            at: GitAt::Detached { commit },
            worktree: None,
        })) => {
            assert!(commit.len() >= 4 && commit.len() < full.len(), "{commit}");
            assert!(full.starts_with(&commit), "{commit} {full}");
        }
        other => panic!("{other:?}"),
    }

    // A name that turns the direction of writing: no branch at all.
    git_on_host(
        &directory,
        &["checkout", "--quiet", "-b", "safe\u{202e}txt.exe"],
    );
    let told = host.git_head(directory.to_str().unwrap()).await;
    assert!(matches!(told, Ok(None)), "{told:?}");

    // No repository, no such directory: nowhere, and no failure.
    let plain = server.path("home/plain");
    std::fs::create_dir_all(&plain).unwrap();
    for directory in [plain, server.path("home/not-there"), PathBuf::from("/")] {
        let told = host.git_head(directory.to_str().unwrap()).await;
        assert!(matches!(told, Ok(None)), "{directory:?}: {told:?}");
    }
    assert_eq!(server.logins(), logins, "it logged in nowhere");
}

#[tokio::test]
async fn the_top_of_a_worktree_on_the_host_is_asked_over_the_shared_connection() {
    if !git_is_installed() {
        return;
    }
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let logins = server.logins();
    // In a directory whose name would be something else to a shell.
    let directory = committed_on_host(&server, "dollar$HOME and `id`; it's");
    let top = git_on_host(&directory, &["rev-parse", "--show-toplevel"]);
    let inside = directory.join("src");
    std::fs::create_dir_all(&inside).unwrap();

    for asked in [&directory, &inside] {
        let told = host.git_top(asked.to_str().unwrap()).await;
        assert_eq!(told.expect("it is asked").as_deref(), Some(top.as_str()));
    }

    // A linked worktree has a top of its own.
    let linked = server.path("home").join("hotfix-top");
    git_on_host(
        &directory,
        &["worktree", "add", "-b", "fix/top", linked.to_str().unwrap()],
    );
    let linked_top = git_on_host(&linked, &["rev-parse", "--show-toplevel"]);
    let told = host.git_top(linked.to_str().unwrap()).await;
    assert_eq!(
        told.expect("it is asked").as_deref(),
        Some(linked_top.as_str())
    );

    // No repository, no such directory: no top, and no failure.
    let plain = server.path("home/plain-top");
    std::fs::create_dir_all(&plain).unwrap();
    for directory in [plain, server.path("home/not-there")] {
        let told = host.git_top(directory.to_str().unwrap()).await;
        assert!(matches!(told, Ok(None)), "{directory:?}: {told:?}");
    }
    assert_eq!(server.logins(), logins, "it logged in nowhere");
}

#[tokio::test]
async fn without_the_connection_git_is_not_asked_and_nobody_logs_in() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();

    let told = timeout(Duration::from_secs(5), host.git_head("/tmp"))
        .await
        .expect("it answers at once");

    assert!(matches!(told, Err(HostError::NotConnected)), "{told:?}");
    assert_eq!(server.logins(), 0);
}

#[tokio::test]
async fn without_the_connection_the_top_of_a_worktree_is_not_asked_and_nobody_logs_in() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();

    let told = timeout(Duration::from_secs(5), host.git_top("/tmp"))
        .await
        .expect("it answers at once");

    assert!(matches!(told, Err(HostError::NotConnected)), "{told:?}");
    assert_eq!(server.logins(), 0);
}

#[tokio::test]
async fn whether_a_shell_waits_on_the_host_is_no_for_a_program_and_nothing_when_gone() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let directory = server.path("home").canonicalize().unwrap();
    let mut idle = Idle::start_in(&directory);
    let number = idle.number();
    let running = host.shell_waits(number).await.unwrap();
    idle.end();
    let gone = host.shell_waits(number).await.unwrap();
    let never = host.shell_waits(u32::MAX).await.unwrap();
    assert_eq!(running, Some(false));
    assert_eq!(gone, None);
    assert_eq!(never, None);
}

/// A "host" without tmux whose package manager and `sudo` are stand-ins
/// that only write down how they were called, into `record`: nothing is
/// ever installed. `id` is the real one, so that the host says who the
/// user is, and so are `cat` and `grep`, with which the host finds the
/// shell of a pane and tells whether it waits (`stty` it takes from
/// `/bin` where the `PATH` has none).
struct PackageHost {
    /// Where the stand-ins are: the whole `PATH` of the host.
    bin: tempfile::TempDir,
    server: Server,
    record: PathBuf,
}

impl PackageHost {
    fn start() -> Option<Self> {
        let bin = tempfile::tempdir().expect("a temporary directory");
        let record = bin.path().join("record");
        let stand_in = |name: &str, script: &str| {
            let path = bin.path().join(name);
            std::fs::write(&path, script).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        let to_record = format!(">> '{}'", record.display());
        stand_in(
            "sudo",
            &format!("#!/bin/sh\nprintf 'sudo %s\\n' \"$*\" {to_record}\nexec \"$@\"\n"),
        );
        stand_in(
            "apt-get",
            &format!("#!/bin/sh\nprintf 'apt-get %s\\n' \"$*\" {to_record}\n"),
        );
        for program in ["id", "cat", "grep"] {
            let found = ["/usr/bin", "/bin"]
                .iter()
                .map(|directory| Path::new(directory).join(program))
                .find(|path| path.exists())
                .unwrap_or_else(|| panic!("{program} is not installed"));
            symlink(found, bin.path().join(program)).unwrap();
        }
        let server = Server::start_with(bin.path().to_str().unwrap())?;
        server.know_host_key();
        // A login shell on the "host" reads the settings of the system,
        // which give it the system's PATH with the real `sudo` on it. The
        // user's own settings there put the stand-ins back in its place:
        // nothing a test types may reach the real one.
        let path_again = format!("PATH='{}'; export PATH\n", bin.path().display());
        for file in [".bash_profile", ".profile", ".zprofile"] {
            std::fs::write(server.path("home").join(file), &path_again).unwrap();
        }
        Some(Self {
            bin,
            server,
            record,
        })
    }

    /// What the stand-ins wrote down so far.
    fn recorded(&self) -> String {
        std::fs::read_to_string(&self.record).unwrap_or_default()
    }
}

/// What the stand-ins of a [`PackageHost`] wrote down up to a line of the
/// test's own: `apt-get after-42` is typed into the shell of the pane, and
/// once the shell has run it, everything typed into the pane before it has
/// run as well, because a shell takes its lines in order. A command Mimir
/// typed stands above that line; no pause is needed to wait for one that
/// must not come (finding TQ-4).
async fn recorded_up_to_a_line_of_the_test(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    host: &PackageHost,
    pane: PaneId,
) -> String {
    core.request(Request::Input {
        pane,
        bytes: b"apt-get after-$((40 + 2)); echo ran-$((1 + 1))\n".to_vec(),
    })
    .await;
    printed(events, pane, "ran-2").await;
    host.recorded()
}

/// What [`recorded_up_to_a_line_of_the_test`] gives where nothing else
/// ran.
const ONLY_THE_LINE_OF_THE_TEST: &str = "apt-get after-42\n";

/// Whether the user who runs the tests is root, as the host sees them.
fn tests_run_as_root() -> bool {
    let output = Command::new("id").arg("-u").output().unwrap();
    String::from_utf8_lossy(&output.stdout).trim() == "0"
}

/// The command Mimir offers on a [`PackageHost`] for the user who runs
/// the tests.
fn offered_on_package_host() -> &'static str {
    if tests_run_as_root() {
        "apt-get install tmux"
    } else {
        "sudo apt-get install tmux"
    }
}

/// Opens a pane on the host of a profile that asks for sessions, which the
/// host cannot keep, and waits until its shell is there.
async fn pane_without_tmux(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    server: &Server,
) -> PaneId {
    let profile = stored(core, server, true).await;
    let Response::PaneOpened { pane } = open_on_host(core, &profile.id).await else {
        panic!("no pane");
    };
    assert!(!kept(events, pane).await, "the host has no tmux");
    pane
}

#[tokio::test]
async fn a_host_without_tmux_is_offered_the_command_of_its_package_manager() {
    let Some(host) = PackageHost::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&host.server, data.path());
    let pane = pane_without_tmux(&core, &mut events, &host.server).await;

    let answer = timeout(PATIENCE, core.request(Request::TmuxOffer { pane }))
        .await
        .expect("an answer in time");

    assert_eq!(
        answer,
        Response::TmuxOffer {
            offer: Some(mimir_proto::TmuxOffer {
                kind: mimir_proto::TmuxLack::Missing,
                manager: Some(mimir_proto::PackageManager::Apt),
                command: Some(offered_on_package_host().to_owned()),
            })
        }
    );
    // Asking installs nothing.
    assert_eq!(host.recorded(), "");
    assert_eq!(host.server.logins(), 1, "asked over the shared connection");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn the_yes_types_exactly_the_offered_command_into_the_pane() {
    let Some(host) = PackageHost::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&host.server, data.path());
    let pane = pane_without_tmux(&core, &mut events, &host.server).await;
    // The shell is at its prompt, and its `sudo` is the stand-in: nothing
    // here may reach the real one.
    let stand_in = format!("sudo=<{}>", host.bin.path().join("sudo").display());
    let which = answer_in(
        &core,
        &mut events,
        pane,
        "echo \"sudo=<$(command -v sudo)>\"",
        &[
            stand_in.as_str(),
            "sudo=</usr/bin/sudo>",
            "sudo=</bin/sudo>",
        ],
    )
    .await;
    assert_eq!(which, stand_in);
    // The line editor reads again before the core can prove the prompt.
    comes_to_its_prompt(&core, pane).await;

    let answer = timeout(PATIENCE, core.request(Request::InstallTmux { pane }))
        .await
        .expect("an answer in time");

    assert_eq!(answer, Response::Done);
    // The command stands in the pane, where the user sees it run.
    printed(&mut events, pane, offered_on_package_host()).await;
    let expected = if tests_run_as_root() {
        "apt-get install tmux\n"
    } else {
        "sudo apt-get install tmux\napt-get install tmux\n"
    };
    let ran = async {
        while host.recorded() != expected {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(PATIENCE, ran)
        .await
        .unwrap_or_else(|_| panic!("ran {:?}", host.recorded()));
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Whether the core says that the shell of a pane waits at its prompt.
async fn waits_at_prompt(core: &Core, pane: PaneId) -> Option<bool> {
    let answer = timeout(PATIENCE, core.request(Request::ShellWaits { pane }))
        .await
        .expect("an answer in time");
    match answer {
        Response::ShellWaits { waits } => waits,
        other => panic!("no answer about the shell: {other:?}"),
    }
}

/// Waits until the core says that the shell of a pane waits at its prompt.
/// The proof includes the state of the terminal, which the line editor
/// sets only once it reads again: right after a command has printed, the
/// shell may not be there yet.
async fn comes_to_its_prompt(core: &Core, pane: PaneId) {
    let mut last = None;
    for _ in 0..50 {
        last = waits_at_prompt(core, pane).await;
        if last == Some(true) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the shell did not come to its prompt: {last:?}");
}

/// Where it cannot be told which shell on the host is the pane's, nothing
/// is typed: here a program that left the pane carries its mark too, so
/// that two processes with the mark have a parent without it. The window
/// offers the command to copy instead.
///
/// Fails if the yes types the command although the shell cannot be told
/// (`install_tmux` in `src/core.rs` typing on `None` from the
/// question whether the shell waits): the stand-ins then wrote the install
/// down above the line of the test.
#[tokio::test]
async fn the_yes_types_nothing_where_it_cannot_be_told_that_the_shell_waits() {
    let Some(host) = PackageHost::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&host.server, data.path());
    let pane = pane_without_tmux(&core, &mut events, &host.server).await;
    core.request(Request::Input {
        pane,
        bytes: b"echo ready-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "ready-42").await;
    // The shell alone carries the mark: it is found, and it waits.
    comes_to_its_prompt(&core, pane).await;
    // A program that leaves the pane takes the mark with it.
    let left = host.server.path("home").join("left.pid");
    core.request(Request::Input {
        pane,
        bytes: b"(/bin/sleep 120 >/dev/null 2>&1 & echo $! >\"$HOME/left.pid\")\n".to_vec(),
    })
    .await;
    core.request(Request::Input {
        pane,
        bytes: b"echo left-$((40 + 2))\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "left-42").await;

    // Two processes with the mark and a parent without it: which one is
    // the pane's shell cannot be told.
    assert_eq!(waits_at_prompt(&core, pane).await, None);
    let answer = timeout(PATIENCE, core.request(Request::InstallTmux { pane }))
        .await
        .expect("an answer in time");

    match &answer {
        Response::Error { message, .. } => {
            assert!(message.contains("cannot be told"), "{message}");
        }
        other => panic!("refused: {other:?}"),
    }
    assert_eq!(
        recorded_up_to_a_line_of_the_test(&core, &mut events, &host, pane).await,
        ONLY_THE_LINE_OF_THE_TEST,
        "nothing ran before the line of the test"
    );
    // The program that left the pane is ended with the test.
    if let Ok(number) = std::fs::read_to_string(&left) {
        let _ = Command::new("kill")
            .arg("--")
            .arg(number.trim())
            .stderr(Stdio::null())
            .status();
    }
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn the_shell_of_a_pane_without_a_session_is_found_by_its_mark_however_it_starts() {
    use mimir_proto::ssh::SshShell;
    let Some(server) = Server::start() else {
        return;
    };
    let own = server.path("own-settings.bashrc");
    std::fs::write(&own, "OWN=yes\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    for shell in [SshShell::Host, SshShell::Clean, SshShell::Own] {
        let profile = stored_as(&core, &server, |profile| {
            profile.shell = shell;
            if shell == SshShell::Own {
                profile.shell_settings = own.to_string_lossy().into_owned();
            }
        })
        .await;
        let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
            panic!("no pane");
        };
        shell_is_there(&mut events, pane).await;
        // The mark is in the environment of the shell, whichever way it
        // started. What is typed is echoed with the name of the variable
        // in it; what the shell prints has the length of its value there.
        let length = answer_in(
            &core,
            &mut events,
            pane,
            "echo \"mark-length=<${#MIMIR_PANE_MARK}>\"",
            &["mark-length=<32>", "mark-length=<0>"],
        )
        .await;
        assert_eq!(length, "mark-length=<32>", "{shell:?}");
        // At its prompt the shell is found by the mark, and it waits.
        comes_to_its_prompt(&core, pane).await;
        // A program that reads what is typed holds the terminal: then it
        // does not.
        core.request(Request::Input {
            pane,
            bytes: b"echo reading-$((40 + 2)); /bin/sh -c 'read line; echo got-$line'\n".to_vec(),
        })
        .await;
        printed(&mut events, pane, "reading-42").await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(waits_at_prompt(&core, pane).await, Some(false), "{shell:?}");
        core.request(Request::Input {
            pane,
            bytes: b"mine\n".to_vec(),
        })
        .await;
        printed(&mut events, pane, "got-mine").await;
    }
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn every_pane_without_a_session_has_a_mark_of_its_own() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_profile(&core, &server).await;
    let mut marks = Vec::new();
    for _ in 0..2 {
        let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
            panic!("no pane");
        };
        shell_is_there(&mut events, pane).await;
        core.request(Request::Input {
            pane,
            bytes: b"echo \"mark=<$MIMIR_PANE_MARK>\"\n".to_vec(),
        })
        .await;
        let mut output = Vec::new();
        let mark = loop {
            match timeout(PATIENCE, events.recv()).await {
                Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                    output.extend_from_slice(&bytes);
                    let text = String::from_utf8_lossy(&output).into_owned();
                    let found = text.match_indices("mark=<").find_map(|(at, _)| {
                        let value = text.get(at + 6..at + 6 + 32)?;
                        let closed = text.get(at + 38..at + 39) == Some(">");
                        let digits = value.bytes().all(|byte| byte.is_ascii_hexdigit());
                        (closed && digits).then(|| value.to_owned())
                    });
                    if let Some(found) = found {
                        break found;
                    }
                }
                Ok(Some(_)) => {}
                other => panic!(
                    "no mark: {other:?} after {:?}",
                    String::from_utf8_lossy(&output)
                ),
            }
        };
        // Both panes' shells are told apart by their marks.
        comes_to_its_prompt(&core, pane).await;
        marks.push(mark);
    }
    assert_ne!(marks[0], marks[1]);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Fails if the yes types the command while the shell does not wait
/// (`install_tmux` in `src/core.rs` typing on `Some(false)`): the
/// program that reads then gets the command instead of the user's line,
/// and `got-mine` never comes.
#[tokio::test]
async fn nothing_is_typed_while_another_program_runs_in_the_pane() {
    let Some(host) = PackageHost::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&host.server, data.path());
    let pane = pane_without_tmux(&core, &mut events, &host.server).await;
    // A program that reads what is typed holds the terminal: a shell of
    // its own below the login shell, named by its path, as nothing else
    // is on this host's PATH.
    core.request(Request::Input {
        pane,
        bytes: b"echo reading-$((40 + 2)); /bin/sh -c 'read line; echo got-$line'\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "reading-42").await;
    // The program after the echo has started by now.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let answer = timeout(PATIENCE, core.request(Request::InstallTmux { pane }))
        .await
        .expect("an answer in time");

    assert!(
        matches!(answer, Response::Error { .. }),
        "refused: {answer:?}"
    );
    // Nothing reached the program: what the user types next is the first
    // it reads. A command Mimir had typed would be what it got instead.
    core.request(Request::Input {
        pane,
        bytes: b"mine\n".to_vec(),
    })
    .await;
    printed(&mut events, pane, "got-mine").await;
    // Nor the shell behind it, which reads again now.
    assert_eq!(
        recorded_up_to_a_line_of_the_test(&core, &mut events, &host, pane).await,
        ONLY_THE_LINE_OF_THE_TEST,
        "nothing ran before the line of the test"
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_pane_in_a_session_gets_no_install() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    assert!(kept(&mut events, pane).await);

    // The host's tmux keeps sessions: nothing to offer, nothing to do.
    let offered = timeout(PATIENCE, core.request(Request::TmuxOffer { pane }))
        .await
        .expect("an answer in time");
    assert_eq!(offered, Response::TmuxOffer { offer: None });
    let answer = timeout(PATIENCE, core.request(Request::InstallTmux { pane }))
        .await
        .expect("an answer in time");
    assert!(
        matches!(
            answer,
            Response::Error {
                code: ErrorCode::Invalid,
                ..
            }
        ),
        "{answer:?}"
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Fails if the yes is taken for a pane of a profile that asks for no
/// session (`install_tmux` in `src/core.rs` without the look at
/// the profile of the pane): the command is then typed into that pane's
/// shell and stands above the line of the test.
#[tokio::test]
async fn tmux_is_offered_only_for_a_pane_on_a_host_whose_profile_asks_for_sessions() {
    let Some(host) = PackageHost::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&host.server, data.path());
    let refused = |answer: &Response| {
        matches!(
            answer,
            Response::Error {
                code: ErrorCode::Invalid | ErrorCode::UnknownPane,
                ..
            }
        )
    };

    // A pane on this machine.
    let Response::PaneOpened { pane: local } = core
        .request(Request::OpenPane {
            command: Some(vec!["/bin/sh".into(), "-c".into(), "sleep 600".into()]),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        })
        .await
    else {
        panic!("no local pane");
    };
    // A pane on the host of a profile that asks for no session.
    let profile = stored(&core, &host.server, false).await;
    let Response::PaneOpened { pane: plain } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, plain).await;

    for pane in [local, plain, PaneId(99)] {
        let offered = core.request(Request::TmuxOffer { pane }).await;
        assert!(refused(&offered), "{pane}: {offered:?}");
        let answer = core.request(Request::InstallTmux { pane }).await;
        assert!(refused(&answer), "{pane}: {answer:?}");
    }
    // The one pane of these with a shell on the host: nothing was typed
    // into it before the line of the test.
    assert_eq!(
        recorded_up_to_a_line_of_the_test(&core, &mut events, &host, plain).await,
        ONLY_THE_LINE_OF_THE_TEST,
        "nothing ran before the line of the test"
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

// Writing to the clipboard from the host (OSC 52).

/// The clipboard writes that reach the client while a pane on the test
/// server, of a profile with `clipboard_write` as given, runs `typed`.
/// `None` without `sshd` on this machine.
async fn clipboard_writes(clipboard_write: bool, typed: &str) -> Option<Vec<(bool, String)>> {
    let server = Server::start()?;
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = Box::new(SshProfile {
        id: String::new(),
        clipboard_write,
        ..server.profile()
    });
    let Response::ProfileSaved { profile } = core.request(Request::SaveProfile { profile }).await
    else {
        panic!("not saved");
    };
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, pane).await;
    let mut writes = Vec::new();
    // A write comes after the output it came with, so the pane is asked
    // for more output after it: once that is there, everything before it
    // is in, as the events of a pane come in order.
    let steps = [
        (format!("{typed}; echo after-$((1 + 1))\n"), "after-2"),
        ("echo done-$((2 + 2))\n".to_owned(), "done-4"),
    ];
    for (line, needle) in steps {
        let typed = Request::Input {
            pane,
            bytes: line.into_bytes(),
        };
        assert_eq!(core.request(typed).await, Response::Done);
        let mut output = Vec::new();
        while !String::from_utf8_lossy(&output).contains(needle) {
            match timeout(PATIENCE, events.recv()).await {
                Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                    output.extend_from_slice(&bytes);
                }
                Ok(Some(Event::ClipboardWrite {
                    pane: from,
                    primary,
                    text,
                })) if from == pane => writes.push((primary, text.into_string())),
                Ok(Some(_)) => {}
                other => panic!(
                    "waiting for {needle:?}, got {other:?} after {:?}",
                    String::from_utf8_lossy(&output)
                ),
            }
        }
    }
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
    Some(writes)
}

/// `printf` that writes OSC 52 with this base64 to the clipboard (`c`) or
/// the primary selection (`p`).
fn osc52(target: char, base64: &str) -> String {
    format!("printf '\\033]52;{target};{base64}\\007'")
}

#[tokio::test]
async fn a_host_whose_profile_allows_it_writes_to_the_clipboard() {
    // "from the host" and "primary".
    let typed = format!(
        "{}; {}",
        osc52('c', "ZnJvbSB0aGUgaG9zdA=="),
        osc52('p', "cHJpbWFyeQ==")
    );
    let Some(writes) = clipboard_writes(true, &typed).await else {
        return;
    };

    assert_eq!(
        writes,
        [
            (false, "from the host".to_owned()),
            (true, "primary".to_owned()),
        ]
    );
}

#[tokio::test]
async fn a_host_whose_profile_does_not_allow_it_writes_nothing() {
    let Some(writes) = clipboard_writes(false, &osc52('c', "ZnJvbSB0aGUgaG9zdA==")).await else {
        return;
    };

    assert_eq!(writes, []);
}

#[tokio::test]
async fn a_write_with_an_escape_sequence_is_dropped_even_where_it_is_allowed() {
    // ESC [ 3 1 m
    let Some(writes) = clipboard_writes(true, &osc52('c', "G1szMW0=")).await else {
        return;
    };

    assert_eq!(writes, []);
}

/// Reads the events of the core until this pane has ended: what it
/// printed, Mimir's words for a connection that was not made if the core
/// said any, and how it ended. Mimir's words come before the end, once.
async fn to_the_end_of(
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    pane: PaneId,
) -> (String, Option<ConnectFailure>, Exit) {
    let mut output = Vec::new();
    let mut said = None;
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: of, bytes })) if of == pane => {
                output.extend_from_slice(&bytes);
            }
            Ok(Some(Event::PaneUnreached { pane: of, failure })) if of == pane => {
                assert_eq!(said, None, "said twice");
                said = Some(failure);
            }
            Ok(Some(Event::PaneExited { pane: of, exit })) if of == pane => {
                return (String::from_utf8_lossy(&output).into_owned(), said, exit);
            }
            Ok(Some(_)) => {}
            other => panic!(
                "the pane never ended: {other:?} after {:?}",
                String::from_utf8_lossy(&output)
            ),
        }
    }
}

/// Opens a pane on the host of this profile and reads it to its end.
async fn connecting_ends(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    profile: &SshProfile,
) -> (String, Option<ConnectFailure>, Exit) {
    let Response::PaneOpened { pane } = open_on_host(core, &profile.id).await else {
        panic!("no pane");
    };
    to_the_end_of(events, pane).await
}

#[tokio::test]
async fn a_refused_login_is_said_in_mimirs_words_and_ssh_s_own_stay_in_the_pane() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    // A key the server has never heard of.
    let profile = stored_as(&core, &server, |profile| {
        profile.key_path = server.path("host_key").to_string_lossy().into_owned();
    })
    .await;

    let (output, said, exit) = connecting_ends(&core, &mut events, &profile).await;

    assert!(output.contains("Permission denied"), "{output}");
    assert_eq!(
        said,
        Some(ConnectFailure::LoginRefused {
            methods: vec![AuthMethod::PublicKey],
            way: SshAuth::Key,
        })
    );
    assert_eq!(exit, Exit::Code(255));
    assert_eq!(server.logins(), 0);
}

#[tokio::test]
async fn a_port_where_nothing_listens_is_said_to_be_closed() {
    let Some(server) = Server::start() else {
        return;
    };
    // Held for the whole test: a port that was bound and let go again was
    // the listener of another test a moment later, and "closed" was not
    // true (finding TQ-6).
    let held = mimir_testkit::ports::lease();
    let closed = held.port();
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_as(&core, &server, |profile| profile.port = closed).await;

    let (output, said, exit) = connecting_ends(&core, &mut events, &profile).await;

    assert!(output.contains("Connection refused"), "{output}");
    assert_eq!(said, Some(ConnectFailure::PortClosed));
    assert_eq!(exit, Exit::Code(255));
}

/// The SHA256 fingerprint of a public key file, as `ssh-keygen` gives it.
fn fingerprint_of(public: &Path) -> String {
    let listed = Command::new("ssh-keygen")
        .args(["-E", "sha256", "-lf"])
        .arg(public)
        .output()
        .expect("ssh-keygen runs");
    String::from_utf8(listed.stdout)
        .unwrap()
        .split_whitespace()
        .nth(1)
        .expect("a fingerprint")
        .to_owned()
}

#[tokio::test]
async fn a_host_key_that_changed_is_said_in_mimirs_words_with_the_fingerprint_it_sent() {
    let Some(server) = Server::start() else {
        return;
    };
    // Somebody else's key is the one known for this host and port.
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "someone-else", "-f"])
        .arg(server.path("other_key"))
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
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_profile(&core, &server).await;

    let (output, said, exit) = connecting_ends(&core, &mut events, &profile).await;

    assert!(
        output.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"),
        "{output}"
    );
    // The fingerprint of the key the host really sent, not of the known one.
    let sent = fingerprint_of(&server.path("host_key.pub"));
    assert_eq!(
        said,
        Some(ConnectFailure::HostKeyChanged {
            fingerprint: Some(HostKeyFingerprint::parse(&sent).expect("its form")),
            // This core serves no socket for ssh to hand the key to.
            told_by: mimir_proto::ssh::KeyToldBy::Terminal,
            hop: None,
        })
    );
    assert_ne!(exit, Exit::Code(0));
    assert_eq!(server.logins(), 0);
    // Refusing is all that happened: the known key is still the other one.
    let known = std::fs::read_to_string(server.path("known_hosts")).unwrap();
    assert!(known.contains(public.split_whitespace().nth(1).unwrap()));
}

#[tokio::test]
async fn a_greeting_of_the_host_that_plays_ssh_s_words_does_not_decide() {
    // The host greets before the login with what looks like a changed host
    // key, a fingerprint and the end of a refused connection.
    let greeting = tempfile::tempdir().unwrap();
    let banner = greeting.path().join("banner");
    std::fs::write(
        &banner,
        "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n\
         The fingerprint for the ED25519 key sent by the remote host is\n\
         SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA.\n\
         ssh: connect to host 127.0.0.1 port 22: Connection refused\n\
         Host key verification failed.\n",
    )
    .unwrap();
    let Some(server) = Server::start_configured(
        "/usr/local/bin:/usr/bin:/bin",
        &format!("Banner {}\n", banner.display()),
    ) else {
        return;
    };
    server.know_host_key();
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_as(&core, &server, |profile| {
        profile.key_path = server.path("host_key").to_string_lossy().into_owned();
    })
    .await;

    let (output, said, _) = connecting_ends(&core, &mut events, &profile).await;

    // The greeting is in the pane as the host sent it; it decided nothing.
    assert!(output.contains("SHA256:AAAA"), "{output}");
    assert_eq!(
        said,
        Some(ConnectFailure::LoginRefused {
            methods: vec![AuthMethod::PublicKey],
            way: SshAuth::Key,
        })
    );
}

#[tokio::test]
async fn what_a_shell_prints_after_the_login_is_never_taken_for_a_failed_connection() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_profile(&core, &server).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, pane).await;

    // The shell on the host prints ssh's words for a refused login and a
    // changed host key, and ends the way ssh does when it fails.
    let typed = Request::Input {
        pane,
        bytes: b"printf '%s\\n' '@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @' \
                 'The fingerprint for the ED25519 key sent by the remote host is' \
                 'SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA.' \
                 'Host key verification failed.' 'dev@host: Permission denied (publickey).'; \
                 exit 255\n"
            .to_vec(),
    };
    assert_eq!(core.request(typed).await, Response::Done);
    let (output, said, exit) = to_the_end_of(&mut events, pane).await;

    assert!(
        output.contains("Permission denied (publickey)."),
        "{output}"
    );
    assert_eq!(said, None, "nothing is said about a connection that stood");
    assert_eq!(exit, Exit::Code(255));
}

// Sessions on a host that no pane shows, after the last pane of the host
// has gone ("Keine verlorenen Sitzungen").

/// A session of this name whose program prints a line and then is `sleep`
/// and nothing else: what runs in front of it is known for sure. It ends
/// by itself after ten minutes, in case the test is cut off.
fn sleeping_in(name: &str) -> SessionSpec {
    SessionSpec {
        session: Some(name.to_owned()),
        command: Some(words(&[
            "/bin/sh",
            "-c",
            "printf 'process %s here' $$; exec sleep 600",
        ])),
        directory: None,
        size: SIZE,
        scrollback: 1000,
        isolated: false,
    }
}

/// Makes such a session on the "host" behind the core's back, lets go of
/// it, and gives back the number of its first process.
async fn sleeping_behind(host: &SshHost, name: &str) -> u32 {
    let mut session = host.open(sleeping_in(name)).expect("the session starts");
    let process = printed_process(&output_until(&mut session, " here").await);
    session.leave();
    process
}

/// Waits until the session of this name is no longer on the host.
async fn session_gone(host: &SshHost, name: &str) {
    let gone = async {
        while host.sessions().await.iter().any(|there| there == name) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(PATIENCE, gone).await.expect("the session is gone");
}

/// Seconds since 1970 on this machine, which is the "host" as well.
fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[tokio::test]
async fn the_host_says_since_when_its_sessions_are_there_and_what_runs_first_in_them() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let host = server.host();
    connect(&host).await;
    // Before the tmux server of the host runs there is nothing to say, and
    // asking starts nothing.
    let none = host.session_details().await.expect("an answer");
    assert_eq!(none.sessions, []);
    assert_eq!(host.sessions().await, Vec::<String>::new());

    let before = now_seconds();
    let process = sleeping_behind(&host, "mimir-t-7").await;
    let other = sleeping_behind(&host, "mimir-t-8").await;
    let after = now_seconds();

    let details = host.session_details().await.expect("an answer");
    let now = details.now.expect("the clock of the host");
    assert!(now >= before && now <= after + 60, "{now} {before} {after}");
    let names: Vec<&str> = details
        .sessions
        .iter()
        .map(|detail| detail.name.as_str())
        .collect();
    assert_eq!(names, ["mimir-t-7", "mimir-t-8"]);
    let first = &details.sessions[0];
    assert_eq!(first.first, Some(process));
    let created = first.created.expect("when it was made");
    assert!(
        created >= before.saturating_sub(1) && created <= now,
        "{created}"
    );
    assert_eq!(details.sessions[1].first, Some(other));
    assert_eq!(server.logins(), 1);

    for name in ["mimir-t-7", "mimir-t-8"] {
        host.end_session(name).await.unwrap();
    }
}

/// The sessions of a profile on its host as the core describes them for
/// the sidebar.
async fn described(core: &Core, profile: &SshProfile) -> (bool, Vec<SessionOnHost>) {
    let request = Request::DescribeSessionsOnHost {
        profile: profile.id.clone(),
    };
    match timeout(PATIENCE, core.request(request)).await {
        Ok(Response::SessionsOnHostDescribed {
            connected,
            sessions,
        }) => (connected, sessions),
        other => panic!("no description of the sessions on the host: {other:?}"),
    }
}

/// Whether the core says that the connection to the host of a profile
/// stands.
async fn connection_stands(core: &Core, profile: &SshProfile) -> bool {
    let request = Request::HostConnected {
        profile: profile.id.clone(),
    };
    match timeout(PATIENCE, core.request(request)).await {
        Ok(Response::HostConnection { connected }) => connected,
        other => panic!("no word about the connection: {other:?}"),
    }
}

#[tokio::test]
async fn a_host_whose_last_pane_went_still_has_its_sessions_listed_while_the_connection_stands() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;

    // Nothing is known about a host nobody has reached, and asking reaches
    // nobody.
    assert_eq!(described(&core, &profile).await, (false, vec![]));
    assert!(!connection_stands(&core, &profile).await);
    assert_eq!(server.logins(), 0);

    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (shown, _) = kept_in(&mut events, pane).await.expect("kept");
    // A session of the profile that no pane shows, and two that are not
    // the profile's: they are never described.
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    let orphan = format!("mimir-{}-feedfeedfeed", &profile.id[..8]);
    let before = now_seconds();
    sleeping_behind(&host, &orphan).await;
    sleeping_behind(&host, "mimir-ffffffff-000000000000").await;
    sleeping_behind(&host, "somebody-elses").await;

    // The last pane of the host goes, and its session with it.
    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );
    session_gone(&host, &shown).await;

    // The connection stands for a while after its last user: the session
    // without a pane is listed, with what runs in it and since when.
    assert!(connection_stands(&core, &profile).await);
    let (connected, sessions) = described(&core, &profile).await;
    assert!(connected);
    let names: Vec<&str> = sessions.iter().map(|one| one.session.as_str()).collect();
    assert_eq!(names, [orphan.as_str()], "{sessions:?}");
    assert_eq!(sessions[0].program.as_deref(), Some("sleep"));
    let age = sessions[0].age_seconds.expect("since when");
    assert!(age <= now_seconds() - before + 60, "{age}");
    assert!(!format!("{sessions:?}").contains(&shown));
    // The names alone, as clients hear them, say the same.
    assert_eq!(on_host(&core, &profile).await, (true, vec![orphan.clone()]));

    // It can be ended over that connection, by its name.
    assert_eq!(
        end_on_host(&core, &profile.id, &orphan).await,
        Response::Done
    );
    assert_eq!(described(&core, &profile).await, (true, vec![]));
    // And nobody logged in again for any of it.
    assert_eq!(server.logins(), 1);

    // Without the connection nothing is listed, and nobody is asked.
    host.disconnect().await;
    assert!(!connection_stands(&core, &profile).await);
    assert_eq!(described(&core, &profile).await, (false, vec![]));
    assert_eq!(server.logins(), 1);
    connect(&host).await;
    for name in ["mimir-ffffffff-000000000000", "somebody-elses"] {
        host.end_session(name).await.unwrap();
    }
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Makes a session of this name on the "host" behind the core's back whose
/// program is `sleep` in `directory`, and lets go of it.
async fn sleeping_in_directory(host: &SshHost, name: &str, directory: &Path) {
    let script = format!(
        "cd '{}' || exit 1; printf 'process %s here' $$; exec sleep 600",
        directory.display()
    );
    let spec = SessionSpec {
        session: Some(name.to_owned()),
        command: Some(words(&["/bin/sh", "-c", &script])),
        directory: None,
        size: SIZE,
        scrollback: 1000,
        isolated: false,
    };
    let mut session = host.open(spec).expect("the session starts");
    output_until(&mut session, " here").await;
    session.leave();
}

/// The description of one session of the profile, once `ready` holds for
/// it: the core is asked again until then.
async fn described_until(
    core: &Core,
    profile: &SshProfile,
    session: &str,
    ready: impl Fn(&SessionOnHost) -> bool,
) -> SessionOnHost {
    // What the core said last, for the message if it never comes.
    let last = std::sync::Mutex::new(None);
    let asking = async {
        loop {
            let (connected, sessions) = described(core, profile).await;
            assert!(connected);
            if let Some(found) = sessions.iter().find(|one| one.session == session) {
                if ready(found) {
                    return found.clone();
                }
            }
            *last.lock().unwrap() = Some((Instant::now(), sessions));
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    let started = Instant::now();
    timeout(PATIENCE, asking).await.unwrap_or_else(|_| {
        let last = last.lock().unwrap().take();
        let last = last.map(|(when, sessions)| (when - started, sessions));
        panic!("{session} was never described as expected; last (after, sessions): {last:?}")
    })
}

#[tokio::test]
async fn a_session_without_a_pane_tells_its_directory_and_whether_it_is_connected_elsewhere() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (shown, _) = kept_in(&mut events, pane).await.expect("kept");

    // Two sessions of the profile that no pane shows, each with its
    // program in a directory of its own. A directory may hold the `|` that
    // parts the fields of tmux: it is asked of the process, never read out
    // of a field.
    let home = server.path("home").canonicalize().unwrap();
    let quiet_place = home.join("quiet|place");
    let busy_place = home.join("busy-place");
    std::fs::create_dir(&quiet_place).unwrap();
    std::fs::create_dir(&busy_place).unwrap();
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    let quiet = format!("mimir-{}-feedfeedfeed", &profile.id[..8]);
    let busy = format!("mimir-{}-cafecafecafe", &profile.id[..8]);
    sleeping_in_directory(&host, &quiet, &quiet_place).await;
    sleeping_in_directory(&host, &busy, &busy_place).await;

    // The clients that made the two have let go of them first: tmux 3.3a
    // also ends its server when a control client leaves while another one
    // joins (docs/BLOCKED.md, "tmux 3.3a"), and the one below is nobody's
    // that Mimir could keep apart from its own.
    for name in [&quiet, &busy] {
        described_until(&core, &profile, name, |one| !one.attached).await;
    }

    // Somebody attaches to one of them by hand on the "host", as with
    // `tmux attach` over a plain ssh: a client of Mimir's tmux server there.
    let mut elsewhere = Command::new("tmux")
        .args([
            "-L",
            "mimir",
            "-f",
            "/dev/null",
            "-C",
            "attach-session",
            "-t",
        ])
        .arg(format!("={busy}"))
        .env("TMUX_TMPDIR", server.path("tmux"))
        .env_remove("TMUX")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("tmux attaches");
    // Only once that client is in: tmux 3.3a ends its server (SIGSEGV, every
    // session gone) when a session is destroyed while a control client is
    // still joining, and closing the pane below destroys its session
    // (docs/BLOCKED.md, "tmux 3.3a"). Mimir keeps its own clients apart from
    // its own ends of sessions; a client of somebody else it cannot.
    described_until(&core, &profile, &busy, |one| one.attached).await;

    // The last pane of the host goes; the connection stands a while.
    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );
    session_gone(&host, &shown).await;

    let busy_told = described_until(&core, &profile, &busy, |one| one.attached).await;
    assert_eq!(busy_told.program.as_deref(), Some("sleep"));
    assert!(
        busy_told
            .directory
            .as_deref()
            .is_some_and(|directory| directory.ends_with("/busy-place")),
        "{busy_told:?}"
    );
    // The other one has no client since the one that made it let go.
    let quiet_told = described_until(&core, &profile, &quiet, |one| !one.attached).await;
    assert!(
        quiet_told
            .directory
            .as_deref()
            .is_some_and(|directory| directory.ends_with("/quiet|place")),
        "{quiet_told:?}"
    );
    // Clients hear the names alone, as before.
    let (_, names) = on_host(&core, &profile).await;
    assert!(names.contains(&busy) && names.contains(&quiet), "{names:?}");

    // The client elsewhere goes: the session is no longer attached.
    let _ = elsewhere.kill();
    let _ = elsewhere.wait();
    described_until(&core, &profile, &busy, |one| !one.attached).await;
    // Nobody logged in again for any of it.
    assert_eq!(server.logins(), 1);

    for name in [&quiet, &busy] {
        host.end_session(name).await.unwrap();
    }
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_pane_taken_up_on_a_host_without_panes_finds_the_program_of_its_session() {
    let Some(server) = Server::start() else {
        return;
    };
    if !tmux_is_installed() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (shown, _) = kept_in(&mut events, pane).await.expect("kept");
    let host = SshHost::new(profile.clone(), server.client()).unwrap();
    let orphan = format!("mimir-{}-beefbeefbeef", &profile.id[..8]);
    sleeping_behind(&host, &orphan).await;
    assert_eq!(
        core.request(Request::ClosePane { pane }).await,
        Response::Done
    );
    session_gone(&host, &shown).await;

    // No pane of the host is open; the session gets one over the
    // connection that stands, without a second login.
    let Response::PaneOpened { pane: again } = take_up(&core, &profile.id, &orphan).await else {
        panic!("no pane");
    };
    assert_eq!(
        kept_in(&mut events, again).await,
        Some((orphan.clone(), true))
    );
    assert_eq!(server.logins(), 1);
    // A session a pane shows is still on the host, and still described:
    // which of them have no pane is the window's to tell.
    let (_, sessions) = described(&core, &profile).await;
    assert!(sessions.iter().any(|one| one.session == orphan));

    assert_eq!(
        end_on_host(&core, &profile.id, &orphan).await,
        Response::Done
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_connection_nobody_uses_ends_while_mimir_asks_whether_it_stands() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    // The terminal the connection was made in ends; nobody uses it after.
    connect(&host).await;

    // Asked again and again whether it stands, the way the window asks
    // while it lists the sessions of a host without a pane, the connection
    // still ends after its while (60 seconds), and not much later.
    let started = std::time::Instant::now();
    let mut stood_for = None;
    while started.elapsed() < Duration::from_secs(100) {
        if !host.seems_connected() {
            stood_for = Some(started.elapsed());
            break;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    let stood_for = stood_for.expect("the connection ended by itself");
    assert!(stood_for >= Duration::from_secs(50), "{stood_for:?}");
    assert_eq!(server.logins(), 1);
}

// ---------------------------------------------------------------------------
// Port forwards over the shared connection (`docs/SPEC.md`,
// "Port-Weiterleitung"). The "host" is this machine: a service the test
// starts on 127.0.0.1 stands for the development server of an agent there.

/// A TCP service on the "host" (127.0.0.1, a free port) that sends back
/// whatever a connection sends it. It lives as long as the test program.
fn echo_service() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut back = stream;
                let Ok(mut from) = back.try_clone() else {
                    return;
                };
                let _ = std::io::copy(&mut from, &mut back);
            });
        }
    });
    port
}

/// A port on this machine that nothing listens on, and that no other test
/// gets: each is given out once, from below the range the system takes the
/// ports for `:0` from (`ip_local_port_range`, 32768 and up by default). A
/// port of that range that was let go of was the listener of another test a
/// moment later, and "nothing listens there" was not true.
fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    // Two runs of this program side by side begin at different places.
    let start = u16::try_from(std::process::id() % 8_000).unwrap();
    loop {
        let step = NEXT.fetch_add(1, Ordering::Relaxed);
        let port = 20_000 + (start + step) % 8_000;
        assert!(step < 8_000, "no free port left");
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// What comes back when `word` is sent to this port of this machine;
/// `None` if nothing takes the connection or nothing comes back.
fn echoed_at(port: u16, word: &str) -> Option<String> {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    stream.write_all(word.as_bytes()).ok()?;
    let mut back = vec![0; word.len()];
    stream.read_exact(&mut back).ok()?;
    String::from_utf8(back).ok()
}

/// The addresses something listens on at this TCP port, as the kernel
/// lists them (`/proc/net/tcp` and `/proc/net/tcp6`, in their hexadecimal
/// form: 127.0.0.1 is `0100007F`, every address `00000000`).
fn listening_on(port: u16) -> Vec<String> {
    let mut found = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let text = std::fs::read_to_string(table).unwrap_or_default();
        for line in text.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (Some(local), Some(state)) = (fields.get(1), fields.get(3)) else {
                continue;
            };
            let Some((address, hex_port)) = local.rsplit_once(':') else {
                continue;
            };
            // 0A is LISTEN.
            if *state == "0A" && u16::from_str_radix(hex_port, 16) == Ok(port) {
                found.push(address.to_owned());
            }
        }
    }
    found
}

/// A forward of the test's profile from this port here to that port of
/// the "host".
fn forward_to(server: &Server, local_port: u16, remote_port: u16) -> PortForward {
    PortForward {
        profile: server.profile().id,
        local_port,
        remote_host: "127.0.0.1".to_owned(),
        remote_port,
    }
}

#[tokio::test]
async fn a_port_here_is_forwarded_over_the_shared_connection_and_closed_again() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let service = echo_service();
    let here = free_port();
    let forward = forward_to(&server, here, service);

    assert_eq!(host.add_forward(&forward).await, Ok(()));

    // It listens on the loopback of this machine and nowhere else.
    assert_eq!(listening_on(here), ["0100007F"]);
    assert_eq!(echoed_at(here, "ping").as_deref(), Some("ping"));
    assert_eq!(host.forwards().await, std::slice::from_ref(&forward));
    assert!(host.capabilities().await.forward_ports);

    assert_eq!(host.remove_forward(here).await, Ok(()));

    assert_eq!(echoed_at(here, "ping"), None, "nothing listens any more");
    assert_eq!(listening_on(here), Vec::<String>::new());
    assert_eq!(host.forwards().await, Vec::<PortForward>::new());
    // A forward that is gone is no failure to remove twice, but it is not
    // there either.
    assert_eq!(
        host.remove_forward(here).await,
        Err(ForwardProblem::NotForwarded)
    );
    // All of it over the one connection: nobody logged in again.
    assert_eq!(server.logins(), 1);
}

#[tokio::test]
async fn the_host_on_the_other_side_is_its_localhost_unless_one_is_named() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let service = echo_service();
    let here = free_port();
    let forward = PortForward {
        remote_host: "localhost".to_owned(),
        ..forward_to(&server, here, service)
    };

    assert_eq!(host.add_forward(&forward).await, Ok(()));

    assert_eq!(
        echoed_at(here, "over localhost").as_deref(),
        Some("over localhost")
    );
    assert_eq!(host.forwards().await[0].remote_host, "localhost");
}

#[tokio::test]
async fn without_the_connection_no_port_is_forwarded_and_nobody_logs_in() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    let here = free_port();

    // The key would let it in. It must not try: only a terminal makes a
    // connection, where the user sees what is asked.
    let refused = timeout(
        Duration::from_secs(5),
        host.add_forward(&forward_to(&server, here, echo_service())),
    )
    .await
    .expect("it answers at once");

    assert_eq!(refused, Err(ForwardProblem::NotConnected));
    assert_eq!(listening_on(here), Vec::<String>::new());
    assert_eq!(host.forwards().await, Vec::<PortForward>::new());
    assert!(!host.capabilities().await.forward_ports);
    assert_eq!(server.logins(), 0);
}

#[tokio::test]
async fn a_forward_with_a_port_or_host_it_may_not_have_is_refused_before_anything_starts() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let here = free_port();
    let service = echo_service();
    let with_host = |remote_host: &str| PortForward {
        remote_host: remote_host.to_owned(),
        ..forward_to(&server, here, service)
    };

    let cases = [
        (forward_to(&server, 22, service), ForwardProblem::LocalPort),
        (
            forward_to(&server, 1023, service),
            ForwardProblem::LocalPort,
        ),
        (forward_to(&server, 0, service), ForwardProblem::LocalPort),
        (forward_to(&server, here, 0), ForwardProblem::RemotePort),
        (
            with_host("-oProxyCommand=touch /tmp/x"),
            ForwardProblem::RemoteHost,
        ),
        (with_host("a b"), ForwardProblem::RemoteHost),
        (with_host("host:22"), ForwardProblem::RemoteHost),
        (with_host("::1"), ForwardProblem::RemoteHost),
        (with_host(""), ForwardProblem::RemoteHost),
        (
            PortForward {
                profile: "ffffffffffffffffffffffffffffffff".to_owned(),
                ..forward_to(&server, here, service)
            },
            ForwardProblem::UnknownProfile,
        ),
    ];
    for (forward, problem) in cases {
        assert_eq!(
            host.add_forward(&forward).await,
            Err(problem),
            "{forward:?}"
        );
    }

    assert_eq!(listening_on(here), Vec::<String>::new());
    assert_eq!(host.forwards().await, Vec::<PortForward>::new());
    assert_eq!(server.logins(), 1);
}

#[tokio::test]
async fn a_port_here_is_forwarded_once_and_a_profile_has_at_most_sixteen() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let service = echo_service();
    let first = free_port();
    assert_eq!(
        host.add_forward(&forward_to(&server, first, service)).await,
        Ok(())
    );

    // The same port again, to the same place or another one.
    assert_eq!(
        host.add_forward(&forward_to(&server, first, service)).await,
        Err(ForwardProblem::PortTaken)
    );
    assert_eq!(
        host.add_forward(&forward_to(&server, first, 80)).await,
        Err(ForwardProblem::PortTaken)
    );

    // Up to sixteen in all, then no more.
    let mut ports = vec![first];
    while ports.len() < mimir_proto::MAX_FORWARDS_PER_PROFILE {
        let port = free_port();
        if ports.contains(&port) {
            continue;
        }
        assert_eq!(
            host.add_forward(&forward_to(&server, port, service)).await,
            Ok(())
        );
        ports.push(port);
    }
    let one_more = loop {
        let port = free_port();
        if !ports.contains(&port) {
            break port;
        }
    };
    assert_eq!(
        host.add_forward(&forward_to(&server, one_more, service))
            .await,
        Err(ForwardProblem::TooMany)
    );
    assert_eq!(listening_on(one_more), Vec::<String>::new());
    assert_eq!(
        host.forwards().await.len(),
        mimir_proto::MAX_FORWARDS_PER_PROFILE
    );
}

#[tokio::test]
async fn a_port_something_else_listens_on_is_not_taken_over() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    // Somebody else's service on this machine has the port.
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();

    let refused = host
        .add_forward(&forward_to(&server, port, echo_service()))
        .await;

    assert_eq!(refused, Err(ForwardProblem::Refused));
    assert_eq!(host.forwards().await, Vec::<PortForward>::new());
}

#[tokio::test]
async fn a_forward_ends_with_its_connection_and_is_listed_no_longer() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let here = free_port();
    assert_eq!(
        host.add_forward(&forward_to(&server, here, echo_service()))
            .await,
        Ok(())
    );

    host.disconnect().await;

    assert_eq!(echoed_at(here, "ping"), None);
    assert_eq!(host.forwards().await, Vec::<PortForward>::new());
    // A new connection does not bring it back by itself: opening a port is
    // a decision each time.
    connect(&host).await;
    assert_eq!(echoed_at(here, "ping"), None);
    assert_eq!(host.forwards().await, Vec::<PortForward>::new());
}

#[tokio::test]
async fn ending_the_forwards_of_a_host_closes_every_one() {
    let Some(server) = Server::start() else {
        return;
    };
    let host = server.host();
    connect(&host).await;
    let service = echo_service();
    let (one, two) = (free_port(), free_port());
    assert_eq!(
        host.add_forward(&forward_to(&server, one, service)).await,
        Ok(())
    );
    assert_eq!(
        host.add_forward(&forward_to(&server, two, service)).await,
        Ok(())
    );

    host.end_forwards().await;

    assert_eq!(echoed_at(one, "a"), None);
    assert_eq!(echoed_at(two, "b"), None);
    assert_eq!(host.forwards().await, Vec::<PortForward>::new());
    // The connection itself stands: only the forwards ended.
    assert!(host.connected().await);
}

async fn forwards_of(core: &Core) -> Vec<PortForward> {
    match timeout(PATIENCE, core.request(Request::ListForwards {})).await {
        Ok(Response::Forwards { forwards }) => forwards,
        other => panic!("no list of the forwards: {other:?}"),
    }
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

#[tokio::test]
async fn the_core_forwards_only_over_a_connection_a_pane_has_made() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_profile(&core, &server).await;
    let service = echo_service();
    let here = free_port();
    let forward = PortForward {
        profile: profile.id.clone(),
        local_port: here,
        remote_host: "127.0.0.1".to_owned(),
        remote_port: service,
    };

    // No pane has reached the host: nothing is forwarded, nobody logs in.
    assert_eq!(
        ask(
            &core,
            Request::AddForward {
                forward: forward.clone()
            }
        )
        .await,
        Response::ForwardRefused {
            problem: ForwardProblem::NotConnected
        }
    );
    assert_eq!(server.logins(), 0);
    assert_eq!(forwards_of(&core).await, Vec::<PortForward>::new());

    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, pane).await;

    assert_eq!(
        ask(
            &core,
            Request::AddForward {
                forward: forward.clone()
            }
        )
        .await,
        Response::Done
    );
    assert_eq!(
        echoed_at(here, "through the core").as_deref(),
        Some("through the core")
    );
    assert_eq!(forwards_of(&core).await, std::slice::from_ref(&forward));
    // What the core does not take, it says why.
    let bad = PortForward {
        local_port: 80,
        ..forward.clone()
    };
    assert_eq!(
        ask(&core, Request::AddForward { forward: bad }).await,
        Response::ForwardRefused {
            problem: ForwardProblem::LocalPort
        }
    );
    assert_eq!(
        ask(
            &core,
            Request::AddForward {
                forward: forward.clone()
            }
        )
        .await,
        Response::ForwardRefused {
            problem: ForwardProblem::PortTaken
        }
    );
    let stranger = PortForward {
        profile: "ffffffffffffffffffffffffffffffff".to_owned(),
        local_port: free_port(),
        ..forward.clone()
    };
    assert_eq!(
        ask(&core, Request::AddForward { forward: stranger }).await,
        Response::ForwardRefused {
            problem: ForwardProblem::NotConnected
        }
    );

    let remove = Request::RemoveForward {
        profile: profile.id.clone(),
        local_port: here,
    };
    assert_eq!(ask(&core, remove.clone()).await, Response::Done);
    assert_eq!(echoed_at(here, "ping"), None);
    assert_eq!(forwards_of(&core).await, Vec::<PortForward>::new());
    assert_eq!(
        ask(&core, remove).await,
        Response::ForwardRefused {
            problem: ForwardProblem::NotForwarded
        }
    );
    assert_eq!(server.logins(), 1, "nobody logged in a second time");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_port_is_forwarded_once_over_all_profiles() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let first = stored_profile(&core, &server).await;
    let second = stored_profile(&core, &server).await;
    for profile in [&first, &second] {
        let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
            panic!("no pane");
        };
        shell_is_there(&mut events, pane).await;
    }
    let here = free_port();
    let service = echo_service();
    let forward = |profile: &SshProfile| PortForward {
        profile: profile.id.clone(),
        local_port: here,
        remote_host: "127.0.0.1".to_owned(),
        remote_port: service,
    };

    assert_eq!(
        ask(
            &core,
            Request::AddForward {
                forward: forward(&first)
            }
        )
        .await,
        Response::Done
    );
    assert_eq!(
        ask(
            &core,
            Request::AddForward {
                forward: forward(&second)
            }
        )
        .await,
        Response::ForwardRefused {
            problem: ForwardProblem::PortTaken
        }
    );
    assert_eq!(forwards_of(&core).await, [forward(&first)]);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_changed_profile_takes_no_forward_of_its_old_connection_along() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_profile(&core, &server).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, pane).await;
    let here = free_port();
    let forward = PortForward {
        profile: profile.id.clone(),
        local_port: here,
        remote_host: "127.0.0.1".to_owned(),
        remote_port: echo_service(),
    };
    assert_eq!(
        ask(&core, Request::AddForward { forward }).await,
        Response::Done
    );

    // The profile now goes another way: a new connection, and the old one
    // carries nothing the user can no longer see.
    let changed = Box::new(SshProfile {
        key_path: server.path("host_key").to_string_lossy().into_owned(),
        ..profile.clone()
    });
    let saved = core
        .request(Request::SaveProfile { profile: changed })
        .await;
    assert!(matches!(saved, Response::ProfileSaved { .. }), "{saved:?}");
    let Response::PaneOpened { pane: denied } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    printed(&mut events, denied, "Permission denied").await;

    let mut closed = false;
    for _ in 0..100 {
        if echoed_at(here, "ping").is_none() {
            closed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(closed, "the forward of the old connection still listens");
    assert_eq!(forwards_of(&core).await, Vec::<PortForward>::new());
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_deleted_profile_takes_its_forwards_along() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_profile(&core, &server).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    shell_is_there(&mut events, pane).await;
    let here = free_port();
    let forward = PortForward {
        profile: profile.id.clone(),
        local_port: here,
        remote_host: "127.0.0.1".to_owned(),
        remote_port: echo_service(),
    };
    assert_eq!(
        ask(&core, Request::AddForward { forward }).await,
        Response::Done
    );
    assert_eq!(echoed_at(here, "before").as_deref(), Some("before"));

    // The pane stays open and its connection stands; the profile is gone
    // from the list, and with it every port that listened for it.
    assert_eq!(
        ask(
            &core,
            Request::DeleteProfile {
                id: profile.id.clone()
            }
        )
        .await,
        Response::Done
    );

    let mut closed = false;
    for _ in 0..100 {
        if echoed_at(here, "ping").is_none() {
            closed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(closed, "the forward of a deleted profile still listens");
    assert_eq!(listening_on(here), Vec::<String>::new());
    assert_eq!(forwards_of(&core).await, Vec::<PortForward>::new());
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_forward_neither_sends_nor_ends_a_forward_of_the_users_configuration() {
    let Some(server) = Server::start() else {
        return;
    };
    let service = echo_service();
    let own = free_port();
    // The user's configuration (here the test's) has a forward of its own,
    // which the connection makes when it is made.
    let config = server.path("ssh_config");
    std::fs::write(
        &config,
        format!("Host *\n    LocalForward 127.0.0.1:{own} 127.0.0.1:{service}\n"),
    )
    .unwrap();
    let client = SshClient {
        config: Some(config),
        ..server.client()
    };
    let host = SshHost::new(server.profile(), client).unwrap();
    connect(&host).await;
    assert_eq!(echoed_at(own, "own").as_deref(), Some("own"));
    let here = free_port();

    assert_eq!(
        host.add_forward(&forward_to(&server, here, service)).await,
        Ok(())
    );
    assert_eq!(host.remove_forward(here).await, Ok(()));

    // Only the one Mimir made came and went.
    assert_eq!(echoed_at(here, "gone"), None);
    assert_eq!(echoed_at(own, "still").as_deref(), Some("still"));
    assert_eq!(host.forwards().await, Vec::<PortForward>::new());
}

// Mimir's own file of known hosts (docs/SPEC.md, "Bekannte Hosts der
// Go-Version"): what the user took over from the old Mimir, read by ssh
// beside the user's own file and never written by it.

/// The line of the server's host key as a file of known hosts has it.
fn host_key_line(server: &Server) -> String {
    let host_key = std::fs::read_to_string(server.path("host_key.pub")).unwrap();
    let mut words = host_key.split_whitespace();
    format!(
        "[127.0.0.1]:{} {} {}\n",
        server.port,
        words.next().unwrap(),
        words.next().unwrap()
    )
}

/// Takes this file of the old Mimir over into Mimir's own file beside the
/// server, and gives back the path of Mimir's file.
fn taken_over(server: &Server, old: &str) -> PathBuf {
    let go = server.path("go_known_hosts");
    std::fs::write(&go, old).unwrap();
    let own = server.path("mimir").join("known_hosts");
    mimir_core::known_hosts::import_file(&go, &own).expect("taken over");
    own
}

#[tokio::test]
async fn a_host_known_only_from_the_old_mimir_is_known_to_ssh() {
    let Some(server) = Server::start_unknown() else {
        return;
    };
    // The test's own file of known hosts (the user's, in the program) does
    // not know the host; only what was taken over from the old Mimir does.
    let own = taken_over(&server, &host_key_line(&server));
    let client = SshClient {
        own_known_hosts: Some(own),
        ..server.client()
    };
    let host = SshHost::new(server.profile(), client).expect("a good profile");

    let mut connecting = host.connect(SIZE).await.expect("ssh starts");
    let (output, exit) = to_the_end(&mut connecting).await;

    // No question about an unknown host: the key is known.
    assert!(!output.contains("(yes/no"), "{output}");
    assert_eq!(exit, Exit::Code(0), "{output}");
    assert!(host.connected().await);
    // ssh wrote nothing into the file of the user: it knew the key.
    assert!(!server.path("known_hosts").exists());
}

#[tokio::test]
async fn a_host_whose_key_the_old_mimir_knew_otherwise_is_refused() {
    let Some(server) = Server::start_unknown() else {
        return;
    };
    // The old Mimir knew another key under this address.
    let other = server.path("other_key");
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "someone-else", "-f"])
        .arg(&other)
        .status()
        .unwrap();
    assert!(made.success());
    let public = std::fs::read_to_string(server.path("other_key.pub")).unwrap();
    let mut key = public.split_whitespace();
    let line = format!(
        "[127.0.0.1]:{} {} {}\n",
        server.port,
        key.next().unwrap(),
        key.next().unwrap()
    );
    let own = taken_over(&server, &line);
    let client = SshClient {
        own_known_hosts: Some(own),
        ..server.client()
    };
    let host = SshHost::new(server.profile(), client).expect("a good profile");

    let mut connecting = host.connect(SIZE).await.expect("ssh starts");
    let (output, exit) = to_the_end(&mut connecting).await;

    // A key that is known and does not fit is a changed key, as ever.
    assert!(
        output.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"),
        "{output}"
    );
    assert_ne!(exit, Exit::Code(0));
    assert_eq!(server.logins(), 0);
}

/// The guided way out of a changed host key (docs/SPEC.md, "Seite
/// 'Bekannte Hosts' und ein geänderter Host-Schlüssel"; owner's decision
/// D12), against a real server: the old entry is found with its line, only
/// the user's word with the end of the fingerprint the host really sent
/// removes it, and nothing else in the file changes. The new key is not
/// accepted by it: the next connection asks.
#[tokio::test]
async fn an_old_host_key_in_mimirs_file_is_removed_on_the_users_word_alone() {
    use std::os::unix::fs::DirBuilderExt;
    let Some(server) = Server::start_unknown() else {
        return;
    };
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "someone-else", "-f"])
        .arg(server.path("other_key"))
        .status()
        .unwrap();
    assert!(made.success());
    let public = std::fs::read_to_string(server.path("other_key.pub")).unwrap();
    let mut key = public.split_whitespace();
    let (kind, key) = (key.next().unwrap(), key.next().unwrap());
    let name = format!("[127.0.0.1]:{}", server.port);
    let own = server.path("mimir").join("known_hosts");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    // The old key stands in a line with another host, between lines that
    // are none of this host's.
    let before = format!("# mine\n{name},other.example {kind} {key}\nlast.example {kind} {key}\n");
    std::fs::write(&own, &before).unwrap();
    let client = SshClient {
        own_known_hosts: Some(own.clone()),
        ..server.client()
    };
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(server.path("run"))
        .unwrap();
    let listener = mimir_core::askpass::AskpassListener::bind(
        &server.path("run").join("askpass.sock"),
        &server.path("audit"),
        Path::new("/bin/false"),
    )
    .expect("the socket of the helper is bound");
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.path().to_owned()),
        ssh: Some(client),
        askpass: Some(listener),
        ..CoreOptions::default()
    });
    let profile = stored_profile(&core, &server).await;
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let (output, _, _) = to_the_end_of(&mut events, pane).await;
    assert!(output.contains("HAS CHANGED"), "{output}");

    let sent = HostKeyFingerprint::parse(&fingerprint_of(&server.path("host_key.pub"))).unwrap();
    let old = HostKeyFingerprint::parse(&fingerprint_of(&server.path("other_key.pub"))).unwrap();
    let Response::ChangedHostKey {
        host,
        sent: told,
        told_by,
        old: entries,
        complete,
    } = core.request(Request::ChangedHostKey { pane }).await
    else {
        panic!("the changed key is not told");
    };
    assert_eq!(
        (host.as_str(), &told, complete),
        (name.as_str(), &sent, true)
    );
    // The program of the helper hands over nothing here (`/bin/false`): the
    // login went on all the same, and the words on the terminal are marked.
    assert_eq!(told_by, mimir_proto::ssh::KeyToldBy::Terminal);
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(entries[0].own);
    assert_eq!((entries[0].line, &entries[0].fingerprint), (2, &old));

    let end = sent.as_str()[sent.as_str().len() - 8..].to_owned();
    let wish = |line, old: &HostKeyFingerprint, sent: &HostKeyFingerprint, typed: &str| {
        Request::RemoveHostKey {
            pane,
            line,
            old: old.clone(),
            sent: sent.clone(),
            typed: typed.to_owned(),
        }
    };
    // Another new key than the host sent, the wrong end, another line,
    // another old key: refused, and the file is as it was.
    for wrong in [
        wish(2, &old, &old, &old.as_str()[old.as_str().len() - 8..]),
        wish(2, &old, &sent, "xxxxxxxx"),
        wish(2, &old, &sent, ""),
        wish(3, &old, &sent, &end),
        wish(9, &old, &sent, &end),
        wish(2, &sent, &sent, &end),
    ] {
        let shown = format!("{wrong:?}");
        let answer = core.request(wrong).await;
        assert!(
            matches!(
                answer,
                Response::Error {
                    code: ErrorCode::Invalid,
                    ..
                }
            ),
            "{shown}: {answer:?}"
        );
        assert_eq!(std::fs::read_to_string(&own).unwrap(), before, "{shown}");
    }

    assert_eq!(
        core.request(wish(2, &old, &sent, &end)).await,
        Response::Done
    );
    assert_eq!(
        std::fs::read_to_string(&own).unwrap(),
        format!("# mine\nother.example {kind} {key}\nlast.example {kind} {key}\n")
    );
    // In the log before the write and after it, with the profile, the
    // host, the line and both fingerprints (finding P11 of the fifth
    // review; before, once and with the profile alone). What was refused
    // above is not in it.
    let log = mimir_core::audit::AuditLog::open(&server.path("audit").join("logins")).unwrap();
    let entries: Vec<_> = log
        .recent(50)
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.tool == "host_key_removed")
        .collect();
    assert_eq!(entries.len(), 2);
    for entry in &entries {
        assert_eq!(entry.role, "user");
        assert_eq!(entry.profile.as_deref(), Some(profile.id.as_str()));
        let key = entry.host_key.as_ref().expect("which key it was");
        assert_eq!((key.host.as_str(), key.line), (name.as_str(), 2));
        assert_eq!(
            (key.old.as_str(), key.sent.as_str()),
            (old.as_str(), sent.as_str())
        );
    }
    assert_eq!(entries[0].outcome, mimir_core::audit::ReadOutcome::Allowed);
    assert_eq!(entries[1].outcome, mimir_core::audit::ReadOutcome::Done);

    // Nothing was accepted: ssh asks about the key it does not know now.
    assert!(!server.path("known_hosts").exists());
    let Response::PaneOpened { pane } = open_on_host(&core, &profile.id).await else {
        panic!("no pane");
    };
    let mut asked = String::new();
    while !asked.contains("(yes/no") {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                asked.push_str(&String::from_utf8_lossy(&bytes));
            }
            Ok(Some(_)) => {}
            other => panic!("ssh never asked: {other:?}, {asked}"),
        }
    }
    assert!(asked.contains(sent.as_str()), "{asked}");
    assert_eq!(server.logins(), 0);
}

// "Verbindung testen" (docs/SPEC.md): the first step of a pane and nothing
// else.

async fn test_profile(core: &Core, profile: &str) -> Response {
    core.request(Request::TestSshProfile {
        profile: profile.to_owned(),
        columns: SIZE.columns,
        rows: SIZE.rows,
    })
    .await
}

#[tokio::test]
async fn a_connection_test_logs_in_runs_nothing_and_ends_with_zero() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    // A profile that asks for a session: the test makes none.
    let profile = stored(&core, &server, true).await;
    let home = everything_in(&server.path("home"));

    let Response::PaneOpened { pane } = test_profile(&core, &profile.id).await else {
        panic!("no pane for the test");
    };
    let (output, said, exit) = to_the_end_of(&mut events, pane).await;

    assert_eq!(exit, Exit::Code(0), "{output}");
    assert_eq!(said, None);
    assert_eq!(server.logins(), 1);
    // Nothing ran on the host: no tmux server, nothing in the home.
    assert_eq!(everything_in(&server.path("tmux")), Vec::<PathBuf>::new());
    assert_eq!(everything_in(&server.path("home")), home);
}

#[tokio::test]
async fn a_connection_test_where_the_connection_stands_opens_nothing() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored_profile(&core, &server).await;
    let Response::PaneOpened { pane } = test_profile(&core, &profile.id).await else {
        panic!("no pane for the test");
    };
    let (output, _, exit) = to_the_end_of(&mut events, pane).await;
    assert_eq!(exit, Exit::Code(0), "{output}");

    // The connection stays for its while: a second test would test no
    // login, and nobody logs in again.
    assert_eq!(
        test_profile(&core, &profile.id).await,
        Response::ConnectionStands {}
    );
    assert_eq!(server.logins(), 1);
}

#[tokio::test]
async fn a_connection_test_that_is_refused_says_why_in_mimirs_words() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    // A key the server has never heard of.
    let profile = stored_as(&core, &server, |profile| {
        profile.key_path = server.path("host_key").to_string_lossy().into_owned();
    })
    .await;

    let Response::PaneOpened { pane } = test_profile(&core, &profile.id).await else {
        panic!("no pane for the test");
    };
    let (output, said, exit) = to_the_end_of(&mut events, pane).await;

    assert!(output.contains("Permission denied"), "{output}");
    assert_eq!(
        said,
        Some(ConnectFailure::LoginRefused {
            methods: vec![AuthMethod::PublicKey],
            way: SshAuth::Key,
        })
    );
    assert_eq!(exit, Exit::Code(255));
    assert_eq!(server.logins(), 0);
}
