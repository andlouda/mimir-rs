//! How the hooks of an SSH host stand when things go wrong ("Hooks über
//! SSH" in `docs/SPEC.md`): two devices with the same profile on the same
//! host, a lost connection, a host that was started anew, an old socket or
//! something else in its place, a server that refuses to forward, a socket
//! that went while the connection stood, and a home too long for a socket.
//! Every case ends in a clear state of the host, the session files as the
//! fallback, and never in a loop of tries.
//!
//! As in `tests/hooks_ssh.rs`, every test has an SSH server of its own: the
//! system's `sshd`, run as this user on 127.0.0.1 and a free port, with
//! keys made for the test and thrown away with it, and with a temporary
//! home on the "host" (`SetEnv HOME=…`). Every test makes sure that the
//! host's home is inside its temporary directory before Mimir writes
//! anything there: its profiles start with the switch of the hooks off,
//! and are switched on after the check. Nothing of the user's own SSH
//! files, `~/.claude` or `~/.config` is read or written, and no other
//! machine is contacted. Without `sshd` (or `tmux` for the test in a
//! session, or `perl` and `python3` for the tests that send) a test says so
//! and does nothing.

use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use mimir_core::hook_server::HookListener;
use mimir_core::host::Host;
use mimir_core::remote_hooks::{self, HookSender};
use mimir_core::ssh::{SshClient, SshHost};
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshAuth, SshProfile, SshPurpose};
use mimir_proto::{
    AgentKind, AgentState, Event, HostFileAfter, HostHooks, HostHooksChange, HostHooksForward,
    HostHooksPlan, HostHooksProblem, HostSettingsFile, PaneAgent, PaneId, Request, Response,
};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(30);
const SSHD: &str = "/usr/sbin/sshd";

/// The session file of the tests, and one prompt in it.
const SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl";
const PROMPT: &str = r#"{"type":"user","timestamp":"2026-09-15T10:00:00Z","message":{"role":"user","content":"find the bug"}}
"#;
/// The "agent" of the tests: called like Claude Code, it says that it runs
/// and waits.
const AGENT: &str = "echo agent-$((40 + 2))-runs\nsleep 300\n";

/// Whether this machine (which is the "host") has a sender for the hooks.
fn has_sender() -> bool {
    [
        "/usr/bin/perl",
        "/bin/perl",
        "/usr/local/bin/perl",
        "/usr/bin/python3",
        "/bin/python3",
        "/usr/local/bin/python3",
    ]
    .iter()
    .any(|program| Path::new(program).exists())
}

/// An SSH server for one test, with its host key known to the client.
struct Server {
    directory: tempfile::TempDir,
    port: u16,
    user: String,
    /// The name of the home of the "host" in the test's directory.
    home: String,
    sshd: std::process::Child,
}

impl Server {
    /// A server; `extra` are more lines of its configuration, `home` the
    /// name of the home of the "host".
    fn start(tmux: bool, extra: &str, home: &str) -> Option<Self> {
        if !Path::new(SSHD).exists() || Command::new("ssh-keygen").arg("-?").output().is_err() {
            eprintln!("skipped: sshd or ssh-keygen is not installed");
            return None;
        }
        if tmux && Command::new("tmux").arg("-V").output().is_err() {
            eprintln!("skipped: tmux is not installed");
            return None;
        }
        let directory = tempfile::tempdir().expect("a temporary directory");
        let at = |name: &str| directory.path().join(name);
        for (key, comment) in [("host_key", "test-host"), ("user_key", "test-user")] {
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", comment, "-f"])
                .arg(at(key))
                .status()
                .expect("ssh-keygen runs");
            assert!(made.success());
        }
        std::fs::copy(at("user_key.pub"), at("authorized_keys")).unwrap();
        for private in [home, "tmux"] {
            std::fs::create_dir(at(private)).unwrap();
            std::fs::set_permissions(at(private), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let d = directory.path().display();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host_key\nPidFile {d}/sshd.pid\n\
             AuthorizedKeysFile {d}/authorized_keys\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPrintMotd no\n\
             PrintLastLog no\nSetEnv HOME={d}/{home} TMUX_TMPDIR={d}/tmux \
             PATH=/usr/local/bin:/usr/bin:/bin\n{extra}"
        );
        std::fs::write(at("sshd_config"), config).unwrap();
        let log = std::fs::File::create(at("sshd.log")).unwrap();
        // A group of its own, ended after ten minutes in case the test run
        // is cut off.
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
        let user = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout)
            .unwrap()
            .trim()
            .to_owned();
        let server = Self {
            directory,
            port,
            user,
            home: home.to_owned(),
            sshd,
        };
        for _ in 0..100 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                let host_key = std::fs::read_to_string(server.path("host_key.pub")).unwrap();
                let mut words = host_key.split_whitespace();
                let line = format!(
                    "[127.0.0.1]:{} {} {}\n",
                    port,
                    words.next().unwrap(),
                    words.next().unwrap()
                );
                std::fs::write(server.path("known_hosts"), line).unwrap();
                return Some(server);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!(
            "sshd does not answer: {}",
            std::fs::read_to_string(server.path("sshd.log")).unwrap_or_default()
        );
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    /// The home of the "host", as `sshd` sets it.
    fn home(&self) -> PathBuf {
        self.path(&self.home)
    }

    /// A program that writes down every call of `ssh` and then is `ssh`:
    /// how often Mimir asked a connection to forward is counted from it.
    fn logging_ssh(&self) -> PathBuf {
        let found = Command::new("/bin/sh")
            .args(["-c", "command -v ssh"])
            .output()
            .expect("sh runs");
        let real = String::from_utf8(found.stdout).unwrap().trim().to_owned();
        assert!(real.starts_with('/'), "ssh is not on the search path");
        let program = self.path("logging-ssh");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{real}' \"$@\"\n",
            self.path("ssh-calls").display()
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    /// How often a connection was asked to forward the socket of the hooks.
    fn forwards_asked(&self) -> usize {
        std::fs::read_to_string(self.path("ssh-calls"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains(" -O forward -R "))
            .count()
    }
}

/// Ends every shared connection whose socket is in this directory: what a
/// lost connection leaves behind on the host stays.
fn cut_connections(control: &Path) {
    let sockets = std::fs::read_dir(control).into_iter().flatten().flatten();
    for socket in sockets {
        let _ = Command::new("ssh")
            .args(["-F", "/dev/null", "-o"])
            .arg(format!("ControlPath={}", socket.path().display()))
            .args(["-O", "exit", "--", "127.0.0.1"])
            .stderr(Stdio::null())
            .status();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let controls = std::fs::read_dir(self.directory.path())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with("-control"));
        for control in controls {
            cut_connections(&control.path());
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

/// One Mimir, as on one device: a core with data, a socket for hooks, a
/// log and shared connections of its own, all in the test's directory.
struct Mimir {
    core: Core,
    events: Receiver<Event>,
    /// The directory of the test, which the home of the "host" is in.
    root: PathBuf,
    home: PathBuf,
    port: u16,
    user: String,
    key: PathBuf,
    data: PathBuf,
    control: PathBuf,
    known_hosts: PathBuf,
}

impl Mimir {
    /// A Mimir named `name` for this server; `program` is its `ssh`.
    fn start(server: &Server, name: &str, program: Option<PathBuf>) -> Self {
        let at = |part: &str| server.path(&format!("{name}-{part}"));
        for private in ["run", "data", "control"] {
            std::fs::create_dir(at(private)).unwrap();
            std::fs::set_permissions(at(private), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let socket = at("run").join("hook.sock");
        let hooks = HookListener::bind(&socket, &at("audit")).expect("a socket for hooks");
        let mimir_client = SshClient {
            program: program.unwrap_or_else(|| "ssh".into()),
            config: Some("/dev/null".into()),
            known_hosts: Some(server.path("known_hosts")),
            own_known_hosts: None,
            agent: false,
            control_directory: at("control"),
        };
        let (core, events) = Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            data: Some(at("data")),
            ssh: Some(mimir_client),
            hooks: Some(hooks),
            ..CoreOptions::default()
        });
        Self {
            core,
            events,
            root: server.directory.path().to_owned(),
            home: server.home(),
            port: server.port,
            user: server.user.clone(),
            key: server.path("user_key"),
            data: at("data"),
            control: at("control"),
            known_hosts: server.path("known_hosts"),
        }
    }

    /// The id of this Mimir's device, as its data keeps it.
    fn device(&self) -> String {
        std::fs::read_to_string(self.data.join("device"))
            .expect("the core made the id of its device")
            .trim()
            .to_owned()
    }

    /// The socket of the hooks of a profile on the host, for this device.
    fn socket_of(&self, profile: &SshProfile) -> PathBuf {
        self.home
            .join(".mimir-rs")
            .join(remote_hooks::socket_name(&profile.id, &self.device()))
    }

    /// An ssh client over this Mimir's shared connections, for the tests'
    /// own commands on the host.
    fn client(&self) -> SshClient {
        SshClient {
            program: "ssh".into(),
            config: Some("/dev/null".into()),
            known_hosts: Some(self.known_hosts.clone()),
            own_known_hosts: None,
            agent: false,
            control_directory: self.control.clone(),
        }
    }

    /// The host of a profile as a test reaches it: over the connection
    /// this Mimir made.
    fn side(&self, profile: &SshProfile) -> SshHost {
        SshHost::new(profile.clone(), self.client()).expect("a host")
    }

    /// Ends this Mimir's connections to the host.
    fn cut(&self) {
        cut_connections(&self.control);
    }

    async fn request(&self, request: Request) -> Response {
        timeout(PATIENCE, self.core.request(request))
            .await
            .expect("the core answers in time")
    }

    /// Stores a profile for the test server, its hooks off: agents are
    /// looked for on it, its panes are in tmux or not.
    async fn store(&self, name: &str, tmux: bool) -> SshProfile {
        let profile = Box::new(SshProfile {
            name: name.to_owned(),
            host: "127.0.0.1".to_owned(),
            port: self.port,
            user: self.user.clone(),
            auth: SshAuth::Key,
            key_path: self.key.to_string_lossy().into_owned(),
            tmux,
            agent_host: true,
            hooks: false,
            purpose: Some(SshPurpose::AgentHost),
            ..SshProfile::default()
        });
        match self.request(Request::SaveProfile { profile }).await {
            Response::ProfileSaved { profile } => *profile,
            other => panic!("not saved: {other:?}"),
        }
    }

    /// Switches the hooks of a profile on, as the user does in the profile.
    /// If the connection stands, the socket is forwarded over it.
    async fn switch_on(&self, profile: &SshProfile) -> SshProfile {
        let profile = Box::new(SshProfile {
            hooks: true,
            ..profile.clone()
        });
        match self.request(Request::SaveProfile { profile }).await {
            Response::ProfileSaved { profile } => *profile,
            other => panic!("not saved: {other:?}"),
        }
    }

    /// Puts the stored entry of a profile into the data of another Mimir,
    /// byte for byte: the same profile, with the same id, on another
    /// device.
    fn give_profile_to(&self, other: &Mimir, profile: &SshProfile) {
        let entry = format!("{}.json", profile.id);
        let from = self.data.join("ssh_profile").join(&entry);
        let to = other.data.join("ssh_profile");
        std::fs::create_dir_all(&to).unwrap();
        std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::copy(&from, to.join(&entry)).expect("the entry of the profile");
    }

    /// Opens a pane on the host of a profile and waits until its shell
    /// answers.
    async fn open(&mut self, profile: &SshProfile) -> PaneId {
        let request = Request::OpenSshPane {
            profile: profile.id.clone(),
            session: None,
            // Wide enough for the longest line a test reads back.
            columns: 250,
            rows: 30,
            for_client: false,
            isolated: false,
        };
        let Response::PaneOpened { pane } = self.request(request).await else {
            panic!("no pane");
        };
        loop {
            match timeout(PATIENCE, self.events.recv()).await {
                Ok(Some(Event::PaneKept { pane: of, .. })) if of == pane => break,
                Ok(Some(Event::PaneExited { pane: of, exit })) if of == pane => {
                    panic!("the pane ended before it stood: {exit:?}")
                }
                Ok(Some(_)) => {}
                other => panic!("the core never said whether the pane is kept: {other:?}"),
            }
        }
        self.type_in(pane, "echo shell-$((20 + 1))-ready\n").await;
        self.printed(pane, "shell-21-ready").await;
        pane
    }

    /// Waits until each of these panes has ended.
    async fn ended(&mut self, panes: &[PaneId]) {
        let mut left: Vec<PaneId> = panes.to_vec();
        while !left.is_empty() {
            match timeout(PATIENCE, self.events.recv()).await {
                Ok(Some(Event::PaneExited { pane, .. })) => left.retain(|one| *one != pane),
                Ok(Some(_)) => {}
                other => panic!("the panes {left:?} did not end: {other:?}"),
            }
        }
    }

    async fn type_in(&self, pane: PaneId, text: &str) {
        let typed = Request::Input {
            pane,
            bytes: text.as_bytes().to_vec(),
        };
        assert_eq!(self.request(typed).await, Response::Done);
    }

    /// Reads the events of the core until this pane has printed `needle`,
    /// and gives back what it printed.
    async fn printed(&mut self, pane: PaneId, needle: &str) -> String {
        let mut output = Vec::new();
        loop {
            match timeout(PATIENCE, self.events.recv()).await {
                Ok(Some(Event::Output { pane: from, bytes })) if from == pane => {
                    output.extend_from_slice(&bytes);
                    let text = String::from_utf8_lossy(&output).into_owned();
                    if text.contains(needle) {
                        return text;
                    }
                }
                Ok(Some(Event::PaneExited { pane: from, exit })) if from == pane => {
                    panic!(
                        "the pane ended while waiting for {needle:?}: {exit:?} after {:?}",
                        String::from_utf8_lossy(&output)
                    )
                }
                Ok(Some(_)) => {}
                other => panic!(
                    "waiting for {needle:?}, got {other:?} after {:?}",
                    String::from_utf8_lossy(&output)
                ),
            }
        }
    }

    /// The mark of a pane and the socket of the hooks in its environment
    /// (`none` for none), as its shell says them.
    async fn environment_of(&mut self, pane: PaneId) -> (String, String) {
        self.type_in(
            pane,
            "echo \"mark=[${MIMIR_PANE_MARK-none}] socket=[${MIMIR_HOOK_SOCKET-none}] end-$((1 + 1))\"\n",
        )
        .await;
        let said = self.printed(pane, "] end-2").await;
        let line = said
            .lines()
            .find(|line| line.contains("] end-2") && !line.contains("$("))
            .expect("the line of the shell");
        let between = |start: &str| {
            let from = line.find(start).unwrap() + start.len();
            let to = line[from..].find(']').unwrap() + from;
            line[from..to].to_owned()
        };
        (between("mark=["), between("socket=["))
    }

    /// The settings file of the host, read by the core: makes sure the home
    /// there is the test's, before anything is written there.
    async fn check_home(&self, profile: &SshProfile) -> HostSettingsFile {
        let asked = Request::HostHooksFile {
            profile: profile.id.clone(),
        };
        match self.request(asked).await {
            Response::HostHooksFile { file } => {
                let inside = self.root.display().to_string();
                assert!(
                    file.path.starts_with(&format!("{inside}/")),
                    "the home of the host is not the test's: {}",
                    file.path
                );
                assert_eq!(
                    file.path,
                    format!("{}/.claude/settings.json", self.home.display())
                );
                *file
            }
            other => panic!("the file was not read: {other:?}"),
        }
    }

    async fn plan(&self, profile: &SshProfile, change: HostHooksChange) -> HostHooksPlan {
        let asked = Request::PlanHostHooks {
            profile: profile.id.clone(),
            change,
        };
        match self.request(asked).await {
            Response::HostHooksPlan { plan } => *plan,
            other => panic!("no plan: {other:?}"),
        }
    }

    async fn apply(&self, plan: &HostHooksPlan) -> Response {
        self.request(Request::ApplyHostHooks {
            profile: plan.profile.clone(),
            plan: plan.token.clone(),
        })
        .await
    }

    async fn hooks_of(&self, profile: &SshProfile) -> HostHooks {
        match self.request(Request::ListHostHooks {}).await {
            Response::HostHooksList { hosts } => hosts
                .into_iter()
                .find(|host| host.profile == profile.id)
                .expect("the host of the profile is listed"),
            other => panic!("no list: {other:?}"),
        }
    }

    /// Asks how the hooks of a profile stand until they are as `wanted`
    /// says.
    async fn hooks_until(
        &self,
        profile: &SshProfile,
        wanted: impl Fn(&HostHooks) -> bool,
    ) -> HostHooks {
        let mut last = None;
        for _ in 0..100 {
            let hooks = self.hooks_of(profile).await;
            if wanted(&hooks) {
                return hooks;
            }
            last = Some(hooks);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the hooks never were as wanted: {last:?}");
    }

    /// Starts the "agent" of the tests in a pane, in the home of the host,
    /// with a session file of Claude Code for that directory.
    async fn start_agent(&mut self, pane: PaneId) {
        let home = self.home.canonicalize().unwrap();
        let directory = home.to_str().unwrap().to_owned();
        std::fs::write(home.join("claude"), AGENT).unwrap();
        let project = mimir_agents::project_directory_name(&directory);
        let sessions = home.join(".claude").join("projects").join(project);
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(sessions.join(SESSION), PROMPT).unwrap();
        self.type_in(pane, &format!("cd '{directory}' && sh ./claude\n"))
            .await;
        self.printed(pane, "agent-42-runs").await;
    }

    /// Waits until the agent of a pane is as `wanted` says.
    async fn agent_until(&self, pane: PaneId, wanted: impl Fn(&PaneAgent) -> bool) -> PaneAgent {
        let mut last = None;
        for _ in 0..100 {
            if let Response::Agents { agents } = self.request(Request::Agents {}).await {
                let found = agents.into_iter().find(|agent| agent.pane == pane);
                if let Some(agent) = found.as_ref().filter(|agent| wanted(agent)) {
                    return agent.clone();
                }
                last = found;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("the agent of pane {pane} never was as wanted: {last:?}");
    }

    async fn stop(self) {
        timeout(PATIENCE, self.core.stop()).await.expect("stops");
    }
}

/// The sender of the host, asked over the connection.
async fn sender_of(host: &SshHost) -> HookSender {
    host.hook_sender()
        .await
        .expect("the host answers")
        .expect("the host has a sender")
}

/// Runs the command of Mimir's hook for an event on the host, over the
/// side channel, with this mark and this socket in its environment.
async fn send_event(host: &SshHost, sender: &HookSender, mark: &str, socket: &Path, event: &str) {
    let command = remote_hooks::hook_command(sender, event, None).expect("a command");
    let words = [
        "env".to_owned(),
        format!("MIMIR_PANE_MARK={mark}"),
        format!("MIMIR_HOOK_SOCKET={}", socket.display()),
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        command,
    ];
    let said = host.run(&words).await.expect("the command ends with 0");
    assert!(said.is_empty(), "the command printed {said:?}");
}

fn is_socket(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|found| found.file_type().is_socket())
}

/// Whether something listens on a socket.
fn listened_on(path: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(path).is_ok()
}

fn failed(problem: HostHooksProblem) -> HostHooksForward {
    HostHooksForward::Failed { problem }
}

fn from_hooks_working(agent: &PaneAgent) -> bool {
    agent.from_hooks && agent.state == AgentState::Working
}

/// Two devices with the same profile on the same host: each has a socket
/// of its own there, the events of a pane go to the Mimir that opened it,
/// and the one that connects later takes nothing from the other. A removal
/// on one device leaves the other's socket, and the directory with it.
#[tokio::test]
async fn two_devices_with_the_same_profile_each_get_the_events_of_their_own_panes() {
    if !has_sender() {
        eprintln!("skipped: neither perl nor python3 is installed");
        return;
    }
    let Some(server) = Server::start(false, "", "home") else {
        return;
    };
    let mut one = Mimir::start(&server, "one", None);
    let mut two = Mimir::start(&server, "two", None);
    assert_ne!(one.device(), two.device());

    let profile = one.store("vm", false).await;
    let _first = one.open(&profile).await;
    one.check_home(&profile).await;
    let profile = one.switch_on(&profile).await;
    one.give_profile_to(&two, &profile);

    // One socket per device, each named after its device.
    let (socket_one, socket_two) = (one.socket_of(&profile), two.socket_of(&profile));
    assert_ne!(socket_one, socket_two);
    for (mimir, socket) in [(&one, &socket_one), (&two, &socket_two)] {
        let name = socket.file_name().unwrap().to_str().unwrap().to_owned();
        assert_eq!(
            name,
            format!("hook-{}-{}.sock", &profile.id[..16], &mimir.device()[..16])
        );
    }

    let pane_one = one.open(&profile).await;
    let (mark_one, said) = one.environment_of(pane_one).await;
    assert_eq!(said, socket_one.display().to_string());
    one.start_agent(pane_one).await;

    // The second device connects later, with the same profile.
    let pane_two = two.open(&profile).await;
    let (mark_two, said) = two.environment_of(pane_two).await;
    assert_eq!(said, socket_two.display().to_string());
    two.start_agent(pane_two).await;

    // The first device's socket is still there and still listened on.
    assert!(is_socket(&socket_one) && listened_on(&socket_one));
    assert!(is_socket(&socket_two) && listened_on(&socket_two));
    for mimir in [&one, &two] {
        let hooks = mimir.hooks_of(&profile).await;
        assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
        assert!(hooks.active, "{hooks:?}");
    }

    // Each pane's events reach the Mimir that opened it.
    let host = one.side(&profile);
    let sender = sender_of(&host).await;
    send_event(&host, &sender, &mark_one, &socket_one, "UserPromptSubmit").await;
    send_event(&host, &sender, &mark_two, &socket_two, "UserPromptSubmit").await;
    let agent = one.agent_until(pane_one, from_hooks_working).await;
    assert_eq!(agent.kind, AgentKind::ClaudeCode);
    two.agent_until(pane_two, from_hooks_working).await;
    // And the first still gets them after the second connected.
    send_event(&host, &sender, &mark_one, &socket_one, "Stop").await;
    one.agent_until(pane_one, |agent| {
        agent.from_hooks && agent.state == AgentState::Done
    })
    .await;
    two.agent_until(pane_two, from_hooks_working).await;

    // The second device removes its hooks. An old socket of the earlier
    // build (one per profile) goes with them; the first device's socket
    // stays, and the directory with it.
    let old = server
        .home()
        .join(".mimir-rs")
        .join(format!("hook-{}.sock", profile.id));
    drop(std::os::unix::net::UnixListener::bind(&old).unwrap());
    assert!(is_socket(&old));
    two.check_home(&profile).await;
    let plan = two.plan(&profile, HostHooksChange::Remove).await;
    assert_eq!(plan.file_after, HostFileAfter::Unchanged);
    assert_eq!(two.apply(&plan).await, Response::Done);
    assert!(!socket_two.exists(), "this device's socket stayed");
    assert!(!old.exists(), "the socket of the earlier build stayed");
    assert!(is_socket(&socket_one), "the other device's socket went");
    assert!(server.home().join(".mimir-rs").is_dir());
    let hooks = two.hooks_of(&profile).await;
    assert!(!hooks.switched_on && !hooks.active, "{hooks:?}");

    // The first device still gets its events.
    send_event(&host, &sender, &mark_one, &socket_one, "UserPromptSubmit").await;
    one.agent_until(pane_one, from_hooks_working).await;

    two.stop().await;
    assert!(is_socket(&socket_one));
    one.stop().await;
    // The socket left the host with the connection.
    assert!(!is_socket(&socket_one));
}

/// While the connection is lost the host says so; the next pane connects
/// anew and forwards again, also after the host was started anew and its
/// directory for the sockets is gone.
#[tokio::test]
async fn a_lost_connection_is_said_and_the_next_pane_forwards_again_even_after_a_restart() {
    if !has_sender() {
        eprintln!("skipped: neither perl nor python3 is installed");
        return;
    }
    let Some(server) = Server::start(false, "", "home") else {
        return;
    };
    let mut mimir = Mimir::start(&server, "one", None);
    let profile = mimir.store("vm", false).await;
    let first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    let profile = mimir.switch_on(&profile).await;
    let hooks = mimir
        .hooks_until(&profile, |hooks| hooks.forward != HostHooksForward::Off)
        .await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    let socket = mimir.socket_of(&profile);
    assert!(is_socket(&socket));

    mimir.cut();
    mimir.ended(&[first]).await;
    // Without a connection: switched on, not connected, nothing reaches
    // Mimir.
    let hooks = mimir.hooks_of(&profile).await;
    assert!(hooks.switched_on, "{hooks:?}");
    assert!(!hooks.connected, "{hooks:?}");
    assert!(!hooks.active, "{hooks:?}");

    // The host starts anew meanwhile: its directory for the sockets is
    // gone.
    std::fs::remove_dir_all(server.home().join(".mimir-rs")).unwrap();

    let pane = mimir.open(&profile).await;
    let (mark, said) = mimir.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());
    let directory = std::fs::symlink_metadata(server.home().join(".mimir-rs")).unwrap();
    assert!(directory.is_dir());
    assert_eq!(directory.mode() & 0o777, 0o700);
    assert!(is_socket(&socket) && listened_on(&socket));
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    assert!(hooks.connected && hooks.active, "{hooks:?}");

    mimir.start_agent(pane).await;
    let host = mimir.side(&profile);
    let sender = sender_of(&host).await;
    send_event(&host, &sender, &mark, &socket, "UserPromptSubmit").await;
    mimir.agent_until(pane, from_hooks_working).await;
    mimir.stop().await;
}

/// An old socket nobody listens on at this device's place is replaced.
/// Anything else at that place: the host says why, and Mimir does not try
/// again on the same connection, however often it is asked and however
/// many panes are opened; only on the next connect.
#[tokio::test]
async fn an_old_socket_is_replaced_and_anything_else_is_tried_once_per_connection() {
    if !has_sender() {
        eprintln!("skipped: neither perl nor python3 is installed");
        return;
    }
    let Some(server) = Server::start(false, "", "home") else {
        return;
    };
    let mut mimir = Mimir::start(&server, "one", None);
    let profile = mimir.store("vm", false).await;
    let first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    mimir.cut();
    mimir.ended(&[first]).await;
    // Switched on without a connection: nothing is tried yet.
    let profile = mimir.switch_on(&profile).await;
    let socket = mimir.socket_of(&profile);
    let directory = server.home().join(".mimir-rs");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();

    // An old socket that nobody listens on.
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    assert!(is_socket(&socket) && !listened_on(&socket));
    let pane = mimir.open(&profile).await;
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    assert!(listened_on(&socket), "the old socket was not replaced");
    mimir.cut();
    mimir.ended(&[pane]).await;

    // Something that is no socket at its place.
    std::fs::remove_file(&socket).unwrap();
    std::fs::write(&socket, b"not a socket").unwrap();
    let blocked = mimir.open(&profile).await;
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::DirectoryUnsafe),
        "{hooks:?}"
    );
    assert!(
        hooks.switched_on && hooks.connected && !hooks.active,
        "{hooks:?}"
    );
    let (_, said) = mimir.environment_of(blocked).await;
    assert_eq!(said, "none");
    // Left as it is.
    assert_eq!(std::fs::read(&socket).unwrap(), b"not a socket");

    // The obstacle goes. On this connection nothing is tried again: asked
    // several times, and with another pane, the place stays empty.
    std::fs::remove_file(&socket).unwrap();
    for _ in 0..3 {
        let hooks = mimir.hooks_of(&profile).await;
        assert_eq!(
            hooks.forward,
            failed(HostHooksProblem::DirectoryUnsafe),
            "{hooks:?}"
        );
    }
    let another = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(another).await;
    assert_eq!(said, "none");
    assert!(!socket.exists(), "tried again on the same connection");
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::DirectoryUnsafe),
        "{hooks:?}"
    );

    // The next connect tries again, and it works.
    mimir.cut();
    mimir.ended(&[blocked, another]).await;
    let pane = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    assert!(is_socket(&socket) && listened_on(&socket));
    mimir.stop().await;
}

/// A server that refuses to forward (`AllowStreamLocalForwarding no`): the
/// host says so, Mimir asks the connection exactly once, and an agent in a
/// session on the host is still found, from its session file.
#[tokio::test]
async fn a_refused_forward_is_asked_once_per_connection_and_the_session_file_is_read() {
    let Some(server) = Server::start(true, "AllowStreamLocalForwarding no\n", "home") else {
        return;
    };
    let logging = server.logging_ssh();
    let mut mimir = Mimir::start(&server, "one", Some(logging));
    let profile = mimir.store("vm", true).await;
    let _first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    assert_eq!(server.forwards_asked(), 0, "forwarded with the switch off");
    let profile = mimir.switch_on(&profile).await;
    let hooks = mimir
        .hooks_until(&profile, |hooks| hooks.forward != HostHooksForward::Off)
        .await;
    if !has_sender() {
        // Without a sender nothing is forwarded at all.
        assert_eq!(hooks.forward, failed(HostHooksProblem::NoSender));
        mimir.stop().await;
        return;
    }
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::ForwardRefused),
        "{hooks:?}"
    );
    assert!(
        hooks.switched_on && hooks.connected && !hooks.active,
        "{hooks:?}"
    );
    assert_eq!(server.forwards_asked(), 1);

    // Asked again, and another pane on the same connection: not again.
    for _ in 0..3 {
        let hooks = mimir.hooks_of(&profile).await;
        assert_eq!(hooks.forward, failed(HostHooksProblem::ForwardRefused));
    }
    let pane = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, "none");
    assert_eq!(
        server.forwards_asked(),
        1,
        "asked again on the same connection"
    );

    // The agent in the session is found all the same: from its session
    // file, not from hooks.
    mimir.start_agent(pane).await;
    let agent = mimir
        .agent_until(pane, |agent| {
            agent.kind == AgentKind::ClaudeCode && !agent.from_hooks
        })
        .await;
    assert!(!agent.from_hooks);
    assert_eq!(server.forwards_asked(), 1);
    mimir.stop().await;
}

/// The socket on the host goes while the connection stands: the first
/// question about the hooks after that finds it, the host says so, and
/// nothing is tried again on this connection; the next connect sets it up
/// anew.
#[tokio::test]
async fn a_socket_that_went_while_connected_is_found_and_set_up_on_the_next_connect() {
    if !has_sender() {
        eprintln!("skipped: neither perl nor python3 is installed");
        return;
    }
    let Some(server) = Server::start(false, "", "home") else {
        return;
    };
    let logging = server.logging_ssh();
    let mut mimir = Mimir::start(&server, "one", Some(logging));
    let profile = mimir.store("vm", false).await;
    let first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    let profile = mimir.switch_on(&profile).await;
    // A pane waits for the forward: once it stands, the pane has the
    // socket. (Nothing asks about the hooks before the socket goes.)
    let pane = mimir.open(&profile).await;
    let socket = mimir.socket_of(&profile);
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());
    assert!(is_socket(&socket));
    assert_eq!(server.forwards_asked(), 1);

    // Somebody takes the socket away.
    std::fs::remove_file(&socket).unwrap();
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::SocketGone),
        "{hooks:?}"
    );
    assert!(
        hooks.switched_on && hooks.connected && !hooks.active,
        "{hooks:?}"
    );

    // Not again on this connection.
    for _ in 0..3 {
        let hooks = mimir.hooks_of(&profile).await;
        assert_eq!(hooks.forward, failed(HostHooksProblem::SocketGone));
    }
    let later = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(later).await;
    assert_eq!(said, "none");
    assert!(!socket.exists());
    assert_eq!(
        server.forwards_asked(),
        1,
        "asked again on the same connection"
    );

    // The next connect sets it up anew.
    mimir.cut();
    mimir.ended(&[first, pane, later]).await;
    let pane = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());
    assert!(is_socket(&socket) && listened_on(&socket));
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    assert_eq!(server.forwards_asked(), 2);
    mimir.stop().await;
}

/// Finding M7 of the council: a program on the host puts a socket of its
/// own in the place of the forwarded one and would get every event and
/// answer every check. The next question finds it, the host says so, and
/// the foreign socket is gone.
#[tokio::test]
async fn a_socket_that_was_replaced_while_connected_is_found_and_taken_away() {
    if !has_sender() {
        eprintln!("skipped: neither perl nor python3 is installed");
        return;
    }
    let Some(server) = Server::start(false, "", "home") else {
        return;
    };
    let logging = server.logging_ssh();
    let mut mimir = Mimir::start(&server, "one", Some(logging));
    let profile = mimir.store("vm", false).await;
    let _first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    let profile = mimir.switch_on(&profile).await;
    let pane = mimir.open(&profile).await;
    let socket = mimir.socket_of(&profile);
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());

    // Made beside and renamed into place: another file for certain.
    let beside = socket.with_file_name("other");
    let foreign = std::os::unix::net::UnixListener::bind(&beside).unwrap();
    std::fs::rename(&beside, &socket).unwrap();
    assert!(is_socket(&socket));
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::SocketReplaced),
        "{hooks:?}"
    );
    assert!(!hooks.active, "{hooks:?}");
    assert!(!socket.exists(), "the foreign socket stayed");
    let later = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(later).await;
    assert_eq!(said, "none");
    assert_eq!(server.forwards_asked(), 1);
    drop(foreign);
    mimir.stop().await;
}

/// A home on the host so long that the path of the socket would not do
/// for a Unix socket: the host says so, and nothing is forwarded.
#[tokio::test]
async fn a_home_too_long_for_the_path_of_a_socket_is_said() {
    if !has_sender() {
        eprintln!("skipped: neither perl nor python3 is installed");
        return;
    }
    let long = format!("home-{}", "h".repeat(60));
    let Some(server) = Server::start(false, "", &long) else {
        return;
    };
    let mut mimir = Mimir::start(&server, "one", None);
    let profile = mimir.store("vm", false).await;
    let _first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    let socket = mimir.socket_of(&profile);
    assert!(
        socket.as_os_str().len() > remote_hooks::MAX_SOCKET_PATH,
        "the home of the test is not long enough: {}",
        socket.display()
    );
    let profile = mimir.switch_on(&profile).await;
    let hooks = mimir
        .hooks_until(&profile, |hooks| hooks.forward != HostHooksForward::Off)
        .await;
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::PathUnusable),
        "{hooks:?}"
    );
    assert!(!hooks.active);
    assert!(!socket.exists());
    let pane = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, "none");
    mimir.stop().await;
}
