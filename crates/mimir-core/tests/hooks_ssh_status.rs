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

#[path = "hooks_ssh_status/connections.rs"]
mod connections;
#[path = "hooks_ssh_status/sockets.rs"]
mod sockets;

const PATIENCE: Duration = Duration::from_secs(30);

/// The session file of the tests, and one prompt in it.
const SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl";
const PROMPT: &str = r#"{"type":"user","timestamp":"2026-09-15T10:00:00Z","message":{"role":"user","content":"find the bug"}}
"#;
/// The "agent" of the tests: called like Claude Code, it says that it runs
/// and waits.
const AGENT: &str = "echo agent-$((40 + 2))-runs\nsleep 300\n";

/// Whether this machine (which is the "host") has a sender for the hooks:
/// perl or python3 as the list of the tests finds them
/// (`ci/test-programs.txt`, the places the script on a host looks at).
/// Where it has none the test that asked checks nothing, which is said
/// here as a skip: the caller only returns.
#[track_caller]
fn has_sender() -> bool {
    let found = mimir_testkit::programs::find("perl").is_some()
        || mimir_testkit::programs::find("python3").is_some();
    if !found {
        mimir_testkit::skip("neither perl nor python3 is installed: no sender for the hooks");
    }
    found
}

/// An SSH server for one test, with its host key known to the client.
struct Server {
    directory: tempfile::TempDir,
    port: u16,
    user: String,
    /// The name of the home of the "host" in the test's directory.
    home: String,
    sshd: mimir_testkit::sshd::Daemon,
}

impl Server {
    /// A server; `extra` are more lines of its configuration, `home` the
    /// name of the home of the "host".
    fn start(tmux: bool, extra: &str, home: &str) -> Option<Self> {
        if !mimir_testkit::sshd::installed() {
            return None;
        }
        if tmux && mimir_testkit::programs::need("tmux").is_none() {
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
        let d = directory.path().display();
        let config = format!(
            "HostKey {d}/host_key\nPidFile {d}/sshd.pid\n\
             AuthorizedKeysFile {d}/authorized_keys\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPrintMotd no\n\
             PrintLastLog no\nSetEnv HOME={d}/{home} TMUX_TMPDIR={d}/tmux \
             PATH=/usr/local/bin:/usr/bin:/bin\n{extra}"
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
            home: home.to_owned(),
            sshd,
        })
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
        self.sshd.end();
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
