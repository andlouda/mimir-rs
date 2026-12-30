//! The hooks of Claude Code on an SSH host ("Hooks über SSH" in
//! `docs/SPEC.md`): the setup and the removal of Mimir's entries in
//! `~/.claude/settings.json` of the host, the socket forwarded over the
//! connection, and what the lines that reach it do.
//!
//! As in `tests/ssh.rs` and `tests/agent_ssh.rs`, every test has an SSH
//! server of its own: the system's `sshd`, run as this user on 127.0.0.1
//! and a free port, with keys made for the test and thrown away with it,
//! and with a temporary home on the "host" (`SetEnv HOME=…`). Every test
//! makes sure that the host's home is inside its temporary directory
//! before anything is written there. Nothing of the user's own SSH files,
//! `~/.claude` or `~/.config` is read or written, and no other machine is
//! contacted. Without `sshd` (or `tmux` for the tests in a session, or
//! `perl` and `python3` for the tests that send) a test says so and does
//! nothing.

use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use mimir_core::audit::{AuditLog, ReadEntry, ReadOutcome};
use mimir_core::hook_server::HookListener;
use mimir_core::host::Host;
use mimir_core::remote_hooks::{self, HookSender};
use mimir_core::ssh::{SshClient, SshHost};
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshAuth, SshProfile, SshPurpose};
use mimir_proto::{
    AgentKind, AgentReport, AgentState, Event, HookSenderKind, HostFileAfter, HostHooks,
    HostHooksChange, HostHooksForward, HostHooksPlan, HostSettingsFile, PaneAgent, PaneId, Request,
    Response, WaitsFor,
};
use serde_json::Value;
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

#[path = "hooks_ssh/left.rs"]
mod left;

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
    sshd: mimir_testkit::sshd::Daemon,
}

impl Server {
    fn start(tmux: bool) -> Option<Self> {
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
        for private in ["home", "control", "tmux", "run", "data"] {
            std::fs::create_dir(at(private)).unwrap();
            std::fs::set_permissions(at(private), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let d = directory.path().display();
        let config = format!(
            "HostKey {d}/host_key\nPidFile {d}/sshd.pid\n\
             AuthorizedKeysFile {d}/authorized_keys\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPrintMotd no\n\
             PrintLastLog no\nSetEnv HOME={d}/home TMUX_TMPDIR={d}/tmux \
             PATH=/usr/local/bin:/usr/bin:/bin\n"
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

    /// The home of the "host", as `sshd` sets it.
    fn home(&self) -> PathBuf {
        self.path("home")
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

    /// Ends every shared connection of the test: what a lost connection
    /// leaves behind on the host stays.
    fn cut_connections(&self) {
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
    }
}

/// The shared connections of a test, stopped (`SIGSTOP`) as a host that
/// does not answer looks from here: every question over them waits. They
/// go on (`SIGCONT`) when this is dropped, also when a test fails.
struct Frozen(Vec<u32>);

impl Frozen {
    fn signal(&self, signal: &str) {
        for pid in &self.0 {
            let _ = Command::new("kill")
                .args([signal, "--", &pid.to_string()])
                .stderr(Stdio::null())
                .status();
        }
    }
}

impl Drop for Frozen {
    fn drop(&mut self) {
        self.signal("-CONT");
    }
}

impl Server {
    /// The process numbers of the masters of the shared connections of the
    /// test, as `ssh -O check` says them.
    fn masters(&self) -> Vec<u32> {
        let sockets = std::fs::read_dir(self.path("control"))
            .into_iter()
            .flatten()
            .flatten();
        let mut masters = Vec::new();
        for socket in sockets {
            let checked = Command::new("ssh")
                .args(["-F", "/dev/null", "-o"])
                .arg(format!("ControlPath={}", socket.path().display()))
                .args(["-O", "check", "--", "127.0.0.1"])
                .output();
            let Ok(checked) = checked else {
                continue;
            };
            // "Master running (pid=1234)"
            let said = String::from_utf8_lossy(&checked.stderr).into_owned();
            let pid = said
                .split("(pid=")
                .nth(1)
                .and_then(|rest| rest.split(')').next())
                .and_then(|pid| pid.trim().parse().ok());
            if let Some(pid) = pid {
                masters.push(pid);
            }
        }
        masters
    }

    /// Stops every shared connection of the test until the answer is
    /// dropped.
    fn freeze(&self) -> Frozen {
        let masters = self.masters();
        assert!(!masters.is_empty(), "no shared connection to stop");
        let frozen = Frozen(masters);
        frozen.signal("-STOP");
        frozen
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.cut_connections();
        // With it goes what its sessions left running in tmux.
        self.sshd.end();
    }
}

/// A core with a socket for hooks and its log in the test's directory.
struct Setup {
    server: Server,
    core: Core,
    events: Receiver<Event>,
}

impl Setup {
    fn start(tmux: bool) -> Option<Self> {
        Self::start_with_ssh_config(tmux, None)
    }

    /// The same, with these lines as the ssh configuration of the client
    /// in the place of an empty one: the user's own, as it were.
    fn start_with_ssh_config(tmux: bool, ssh_config: Option<String>) -> Option<Self> {
        let server = Server::start(tmux)?;
        let socket = server.path("run").join("hook.sock");
        let hooks = HookListener::bind(&socket, &server.path("audit")).expect("a socket for hooks");
        let mut client = server.client();
        if let Some(lines) = ssh_config {
            let file = server.path("ssh_config");
            std::fs::write(&file, lines).unwrap();
            client.config = Some(file);
        }
        let (core, events) = Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            data: Some(server.path("data")),
            ssh: Some(client),
            hooks: Some(hooks),
            // The record of the agents, as the program has it ("Aufzeichnung
            // der Agenten"); beside the logs, never in them.
            record: Some(server.path("record")),
            ..CoreOptions::default()
        });
        Some(Self {
            server,
            core,
            events,
        })
    }

    async fn request(&self, request: Request) -> Response {
        timeout(PATIENCE, self.core.request(request))
            .await
            .expect("the core answers in time")
    }

    /// Stores a profile for the test server: agents are looked for on it,
    /// its panes are in tmux or not, its hooks are reported or not.
    async fn store(&self, name: &str, tmux: bool, hooks: bool) -> SshProfile {
        let profile = Box::new(SshProfile {
            name: name.to_owned(),
            host: "127.0.0.1".to_owned(),
            port: self.server.port,
            user: self.server.user.clone(),
            auth: SshAuth::Key,
            key_path: self.server.path("user_key").to_string_lossy().into_owned(),
            tmux,
            agent_host: true,
            hooks,
            purpose: Some(SshPurpose::AgentHost),
            ..SshProfile::default()
        });
        match self.request(Request::SaveProfile { profile }).await {
            Response::ProfileSaved { profile } => *profile,
            other => panic!("not saved: {other:?}"),
        }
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
        // The pane takes input once the connection stands and the core has
        // said whether it is kept in a session.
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
        // The line the shell printed, not the one that was typed.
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

    /// The settings file of the host, read by the core. Before a test
    /// writes anything on the host, this makes sure the home there is the
    /// test's.
    async fn settings_file(&self, profile: &SshProfile) -> HostSettingsFile {
        let asked = Request::HostHooksFile {
            profile: profile.id.clone(),
        };
        match self.request(asked).await {
            Response::HostHooksFile { file } => {
                let inside = self.server.directory.path().display().to_string();
                assert!(
                    file.path.starts_with(&format!("{inside}/")),
                    "the home of the host is not the test's: {}",
                    file.path
                );
                assert_eq!(
                    file.path,
                    format!("{}/.claude/settings.json", self.server.home().display())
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

    /// Sets Mimir's hooks up on the host of a profile, as the user does:
    /// shown first, then confirmed.
    async fn set_up(&self, profile: &SshProfile) -> HostHooksPlan {
        self.settings_file(profile).await;
        let plan = self.plan(profile, HostHooksChange::SetUp).await;
        assert_eq!(self.apply(&plan).await, Response::Done);
        plan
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

    /// The host of a profile as a test reaches it: over the connection the
    /// core made.
    fn side(&self, profile: &SshProfile) -> SshHost {
        SshHost::new(profile.clone(), self.server.client()).expect("a host")
    }

    /// The socket of the hooks of a profile on the host, for this core:
    /// its name holds the id of the device of the core's data.
    fn socket_of(&self, profile: &SshProfile) -> PathBuf {
        let device = std::fs::read_to_string(self.server.path("data").join("device"))
            .expect("the core made the id of its device");
        self.server
            .home()
            .join(".mimir-rs")
            .join(remote_hooks::socket_name(&profile.id, device.trim()))
    }

    /// Starts the "agent" of the tests in a pane, in the home of the host,
    /// with a session file of Claude Code for that directory.
    async fn start_agent(&mut self, pane: PaneId) {
        let home = self.server.home().canonicalize().unwrap();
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

    /// What the agent panel is told about the agent of a pane.
    async fn panel(&self, pane: PaneId) -> AgentReport {
        match self.request(Request::Agent { pane, known: None }).await {
            Response::Agent { agent: Some(agent) } => agent,
            other => panic!("the panel has no agent for pane {pane}: {other:?}"),
        }
    }

    /// The agent of a pane as one round over all panes lists it, if it
    /// does.
    async fn listed(&self, pane: PaneId) -> Option<PaneAgent> {
        match self.request(Request::Agents {}).await {
            Response::Agents { agents } => agents.into_iter().find(|agent| agent.pane == pane),
            other => panic!("no answer about the agents: {other:?}"),
        }
    }

    /// The entries of the log of hooks.
    fn hook_log(&self) -> Vec<ReadEntry> {
        AuditLog::open(&self.server.path("audit").join("hooks"))
            .expect("the log of hooks")
            .recent(1000)
            .expect("the log can be read")
            .entries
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
async fn send_event(
    host: &SshHost,
    sender: &HookSender,
    mark: &str,
    socket: &Path,
    event: &str,
    notice: Option<&str>,
) {
    let command = remote_hooks::hook_command(sender, event, notice).expect("a command");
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

/// The events of one pane, sent as Mimir's command on the host sends them.
struct Sending {
    host: SshHost,
    sender: HookSender,
    mark: String,
    socket: PathBuf,
}

impl Sending {
    async fn send(&self, event: &str, notice: Option<&str>) {
        send_event(
            &self.host,
            &self.sender,
            &self.mark,
            &self.socket,
            event,
            notice,
        )
        .await;
    }
}

/// Sends lines to the socket on the host as they are, without Mimir's
/// command: `count` connections with `line` each, and with `wait` each
/// waits for its answer.
async fn send_raw(
    host: &SshHost,
    sender: &HookSender,
    socket: &Path,
    line: &str,
    count: u32,
    wait: bool,
) {
    let program = match sender.kind {
        HookSenderKind::Perl => "use IO::Socket::UNIX; my ($p, $l, $n, $w) = @ARGV; for (1..$n) { my $s = IO::Socket::UNIX->new(Peer => $p) or next; print {$s} $l . \"\\n\"; shutdown($s, 1); if ($w) { my $b; sysread($s, $b, 1); } close($s); }",
        HookSenderKind::Python3 => "import socket, sys; p, l, n, w = sys.argv[1], sys.argv[2].encode() + b\"\\n\", int(sys.argv[3]), sys.argv[4] == \"1\"; [(lambda s: (s.connect(p), s.sendall(l), s.shutdown(socket.SHUT_WR), w and s.recv(1), s.close()))(socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)) for _ in range(n)]",
    };
    let flag = match sender.kind {
        HookSenderKind::Perl => "-e",
        HookSenderKind::Python3 => "-c",
    };
    let words = [
        sender.path.clone(),
        flag.to_owned(),
        program.to_owned(),
        socket.display().to_string(),
        line.to_owned(),
        count.to_string(),
        if wait { "1" } else { "0" }.to_owned(),
    ];
    // Whether every line got through is not this sender's to say: a socket
    // that drops a connection may make it fail.
    let _ = host.run(&words).await;
}

fn is_socket(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|found| found.file_type().is_socket())
}

#[tokio::test]
async fn with_the_switch_off_nothing_is_made_on_the_host() {
    let Some(mut setup) = Setup::start(false) else {
        return;
    };
    let profile = setup.store("plain", false, false).await;
    let pane = setup.open(&profile).await;
    // Read, nothing written: the file is not there, and nothing of Mimir's.
    let file = setup.settings_file(&profile).await;
    assert!(!file.exists);
    assert_eq!(file.hooks, None);

    let (mark, socket) = setup.environment_of(pane).await;
    assert_eq!(mark.len(), 32, "{mark}");
    assert_eq!(socket, "none");
    let home = setup.server.home();
    assert!(!home.join(".mimir-rs").exists());
    assert!(!home.join(".claude").exists());
    let hooks = setup.hooks_of(&profile).await;
    assert!(!hooks.switched_on);
    assert!(!hooks.active);
    assert_eq!(hooks.forward, HostHooksForward::Off);
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
    // Nor when the core has gone.
    assert!(!home.join(".mimir-rs").exists());
    assert!(!home.join(".claude").exists());
}

#[tokio::test]
async fn the_setup_shows_then_writes_and_the_removal_gives_the_file_back_byte_for_byte() {
    if !has_sender() {
        return;
    }
    let Some(mut setup) = Setup::start(false) else {
        return;
    };
    let profile = setup.store("plain", false, false).await;
    let _pane = setup.open(&profile).await;
    // The home of the host is the test's: checked before anything is
    // written there.
    setup.settings_file(&profile).await;
    let home = setup.server.home();
    let claude = home.join(".claude");
    let file = claude.join("settings.json");
    let backup = claude.join("settings.json.mimir-backup");
    let without_hooks = b"{\n    \"model\":   \"opus\",\n\t\"zeta\": [1, 2]\n}\n".to_vec();
    let foreign = br#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"notify-send done"}]}]},"model":"opus"}"#;
    let prefix = remote_hooks::command_prefix();
    for start in [None, Some(without_hooks), Some(foreign.to_vec())] {
        let _ = std::fs::remove_file(&backup);
        match &start {
            None => {
                let _ = std::fs::remove_file(&file);
            }
            Some(bytes) => {
                std::fs::create_dir_all(&claude).unwrap();
                std::fs::write(&file, bytes).unwrap();
            }
        }

        // Shown first: where, what, and the directory of the socket.
        let plan = setup.plan(&profile, HostHooksChange::SetUp).await;
        assert_eq!(plan.path, file.display().to_string());
        assert_eq!(
            plan.socket_directory,
            home.join(".mimir-rs").display().to_string()
        );
        assert_eq!(plan.file_after, HostFileAfter::Written);
        let shown: Value = serde_json::from_str(plan.hooks_after.as_deref().unwrap()).unwrap();
        // Nothing is written by showing.
        assert_eq!(std::fs::read(&file).ok(), start, "a plan wrote");
        assert!(!home.join(".mimir-rs").exists());

        assert_eq!(setup.apply(&plan).await, Response::Done);
        let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        // Exactly the hooks that were shown, and every other member as it
        // was.
        assert_eq!(written["hooks"], shown);
        if let Some(bytes) = &start {
            let before: Value = serde_json::from_slice(bytes).unwrap();
            for (key, value) in before.as_object().unwrap() {
                if key != "hooks" {
                    assert_eq!(&written[key], value, "{key}");
                }
            }
            // The file as it was is beside it, for the user alone.
            assert_eq!(std::fs::read(&backup).unwrap(), *bytes);
            assert_eq!(std::fs::metadata(&backup).unwrap().mode() & 0o777, 0o600);
        } else {
            assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        }
        for (event, notice) in remote_hooks::recommended_entries() {
            let groups = written["hooks"][event].as_array().expect(event);
            let ours = groups.iter().any(|group| {
                group.get("matcher").and_then(Value::as_str) == notice
                    && group["hooks"][0]["command"]
                        .as_str()
                        .is_some_and(|command| command.starts_with(&prefix))
            });
            assert!(ours, "{event} {notice:?}");
        }
        if start
            .as_ref()
            .is_some_and(|bytes| bytes.starts_with(b"{\"hooks\""))
        {
            // The foreign hook is there still, first in its event.
            assert_eq!(
                written["hooks"]["Stop"][0]["hooks"][0]["command"],
                "notify-send done"
            );
        }
        // Switched on, and forwarded over the connection that stands.
        let directory = std::fs::symlink_metadata(home.join(".mimir-rs")).unwrap();
        assert!(directory.is_dir());
        assert_eq!(directory.mode() & 0o777, 0o700);
        assert!(is_socket(&setup.socket_of(&profile)));
        let hooks = setup.hooks_of(&profile).await;
        assert!(hooks.switched_on && hooks.active, "{hooks:?}");
        assert_eq!(hooks.forward, HostHooksForward::Up);
        assert!(hooks.sender.is_some());
        let read = setup.settings_file(&profile).await;
        assert!(read.entries.iter().all(|entry| entry.on), "{read:?}");

        // And taken out again: exactly as before.
        let with_hooks = std::fs::read(&file).unwrap();
        let plan = setup.plan(&profile, HostHooksChange::Remove).await;
        let expected = match start {
            None => HostFileAfter::Removed,
            Some(_) => HostFileAfter::Restored,
        };
        assert_eq!(plan.file_after, expected);
        assert!(plan.hooks_before.is_some());
        assert_eq!(std::fs::read(&file).unwrap(), with_hooks, "a plan wrote");
        assert_eq!(setup.apply(&plan).await, Response::Done);
        assert_eq!(std::fs::read(&file).ok(), start, "not given back as it was");
        assert!(!home.join(".mimir-rs").exists(), "the directory stayed");
        let hooks = setup.hooks_of(&profile).await;
        assert!(!hooks.switched_on && !hooks.active, "{hooks:?}");
    }
    // Every write is in the log, by the user, with the profile.
    let words: Vec<(String, Option<String>)> = setup
        .hook_log()
        .into_iter()
        .filter(|entry| entry.role == "user")
        .map(|entry| (entry.tool, entry.profile))
        .collect();
    let on = (
        "hooks_host_recommended_on".to_owned(),
        Some(profile.id.clone()),
    );
    let off = (
        "hooks_host_recommended_off".to_owned(),
        Some(profile.id.clone()),
    );
    // What a removal clears away beside the file (the backup that is the file
    // again, a `~/.claude` that held nothing else) has an entry of its own.
    let cleared = ("hooks_host_cleared".to_owned(), Some(profile.id.clone()));
    let round = [on, off, cleared];
    assert_eq!(words, [&round[..], &round[..], &round[..]].concat());
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

#[tokio::test]
async fn a_link_an_invalid_or_a_changed_file_on_the_host_is_never_written() {
    if !has_sender() {
        return;
    }
    let Some(mut setup) = Setup::start(false) else {
        return;
    };
    let profile = setup.store("plain", false, false).await;
    let _pane = setup.open(&profile).await;
    setup.settings_file(&profile).await;
    let home = setup.server.home();
    let claude = home.join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    let file = claude.join("settings.json");

    // A link, as a dotfile manager makes it: shown, never written.
    let target = home.join("dotfiles-settings.json");
    std::fs::write(&target, b"{}").unwrap();
    std::os::unix::fs::symlink(&target, &file).unwrap();
    let read = setup.settings_file(&profile).await;
    assert_eq!(read.read_only, Some(mimir_proto::HostFileReadOnly::Link));
    let refused = setup
        .request(Request::PlanHostHooks {
            profile: profile.id.clone(),
            change: HostHooksChange::SetUp,
        })
        .await;
    assert!(matches!(refused, Response::Error { .. }), "{refused:?}");
    assert_eq!(std::fs::read(&target).unwrap(), b"{}");
    assert!(std::fs::symlink_metadata(&file)
        .unwrap()
        .file_type()
        .is_symlink());
    std::fs::remove_file(&file).unwrap();

    // No JSON, and two members `hooks`.
    for invalid in [&b"{ not json"[..], br#"{"hooks":{},"hooks":{}}"#] {
        std::fs::write(&file, invalid).unwrap();
        let refused = setup
            .request(Request::PlanHostHooks {
                profile: profile.id.clone(),
                change: HostHooksChange::SetUp,
            })
            .await;
        assert!(matches!(refused, Response::Error { .. }), "{refused:?}");
        assert_eq!(std::fs::read(&file).unwrap(), invalid);
    }

    // Changed between the plan and the yes: not written.
    std::fs::write(&file, b"{}\n").unwrap();
    let plan = setup.plan(&profile, HostHooksChange::SetUp).await;
    std::fs::write(&file, b"{\"model\":\"opus\"}\n").unwrap();
    let refused = setup.apply(&plan).await;
    assert!(matches!(refused, Response::Error { .. }), "{refused:?}");
    assert_eq!(std::fs::read(&file).unwrap(), b"{\"model\":\"opus\"}\n");
    assert!(!claude.join("settings.json.mimir-backup").exists());
    // A plan is carried out once, and only the one shown last.
    let again = setup.apply(&plan).await;
    assert!(matches!(again, Response::Error { .. }), "{again:?}");
    let first = setup.plan(&profile, HostHooksChange::SetUp).await;
    let second = setup.plan(&profile, HostHooksChange::SetUp).await;
    assert!(matches!(setup.apply(&first).await, Response::Error { .. }));
    assert_eq!(std::fs::read(&file).unwrap(), b"{\"model\":\"opus\"}\n");
    assert_eq!(setup.apply(&second).await, Response::Done);
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

/// Lines of Mimir's command change what the agent of a pane on the host
/// does: with or without a session in tmux.
async fn lines_change_the_state_of_their_pane(tmux: bool) {
    if !has_sender() {
        return;
    }
    let Some(mut setup) = Setup::start(tmux) else {
        return;
    };
    let profile = setup.store("work", tmux, false).await;
    let _first = setup.open(&profile).await;
    setup.set_up(&profile).await;
    // A pane opened since has the socket in its environment.
    let pane = setup.open(&profile).await;
    let (mark, socket) = setup.environment_of(pane).await;
    let expected = setup.socket_of(&profile);
    assert_eq!(socket, expected.display().to_string());
    assert!(is_socket(&expected));
    setup.start_agent(pane).await;

    let host = setup.side(&profile);
    let sending = Sending {
        sender: sender_of(&host).await,
        host,
        mark,
        socket: expected.clone(),
    };
    sending.send("SessionStart", None).await;
    sending.send("UserPromptSubmit", None).await;
    let agent = setup
        .agent_until(pane, |agent| {
            agent.from_hooks && agent.state == AgentState::Working
        })
        .await;
    assert_eq!(agent.kind, AgentKind::ClaudeCode);
    sending
        .send("Notification", Some("permission_prompt"))
        .await;
    let agent = setup
        .agent_until(pane, |agent| agent.state == AgentState::Waiting)
        .await;
    assert_eq!(agent.waits_for, Some(WaitsFor::Permission));
    assert!(agent.from_hooks);
    // Without ids a `Stop` proves nothing about an open question (finding
    // AS2-1 of 25 December 2026); until then it ended the wait here. The
    // answer of the user does, once the pane has taken it.
    setup.type_in(pane, "\r").await;
    setup
        .agent_until(pane, |agent| agent.state == AgentState::Working)
        .await;
    sending.send("SubagentStart", None).await;
    sending.send("SubagentStart", None).await;
    sending.send("Stop", None).await;
    let agent = setup
        .agent_until(pane, |agent| agent.waits_for == Some(WaitsFor::Subagents))
        .await;
    assert_eq!(agent.state, AgentState::Working);
    assert_eq!(agent.subagents, 2);
    sending.send("SubagentStop", None).await;
    sending.send("SubagentStop", None).await;
    sending.send("SubagentStop", None).await;
    let agent = setup
        .agent_until(pane, |agent| agent.state == AgentState::Done)
        .await;
    assert_eq!(agent.subagents, 0);
    assert_eq!(agent.waits_for, None);

    // Every line is in the log with the pane and the profile of its host.
    let taken: Vec<ReadEntry> = setup
        .hook_log()
        .into_iter()
        .filter(|entry| entry.role == "hook" && entry.pane == Some(pane.0))
        .collect();
    // Nine lines were sent, each is one entry.
    assert_eq!(taken.len(), 9, "{taken:?}");
    for entry in &taken {
        assert_eq!(entry.profile.as_deref(), Some(profile.id.as_str()));
        assert_eq!(entry.outcome, ReadOutcome::Done);
    }
    assert!(taken
        .iter()
        .any(|entry| entry.tool == "hook_subagent_start"));
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
    // The socket left the host with the connection.
    assert!(!is_socket(&expected));
}

#[tokio::test]
async fn lines_of_the_hooks_change_the_state_of_a_pane_without_tmux() {
    lines_change_the_state_of_their_pane(false).await;
}

#[tokio::test]
async fn lines_of_the_hooks_change_the_state_of_a_pane_in_tmux() {
    lines_change_the_state_of_their_pane(true).await;
}

/// The hooks of a pane on the host tell the round and the agent panel
/// what its agent does, with or without a session in tmux: the state, what
/// it waits for and its subagents in the round, and the state in the
/// panel before that of the session file (which says it works).
async fn hooks_tell_the_round_and_the_panel(tmux: bool) {
    if !has_sender() {
        return;
    }
    let Some(mut setup) = Setup::start(tmux) else {
        return;
    };
    let profile = setup.store("work", tmux, false).await;
    let _first = setup.open(&profile).await;
    setup.set_up(&profile).await;
    let pane = setup.open(&profile).await;
    let (mark, _) = setup.environment_of(pane).await;
    setup.start_agent(pane).await;
    let host = setup.side(&profile);
    let sending = Sending {
        sender: sender_of(&host).await,
        host,
        mark,
        socket: setup.socket_of(&profile),
    };
    sending.send("SessionStart", None).await;
    sending.send("UserPromptSubmit", None).await;
    sending.send("SubagentStart", None).await;
    sending
        .send("Notification", Some("permission_prompt"))
        .await;
    let agent = setup
        .agent_until(pane, |agent| {
            agent.from_hooks
                && agent.state == AgentState::Waiting
                && agent.waits_for == Some(WaitsFor::Permission)
        })
        .await;
    assert_eq!(agent.kind, AgentKind::ClaudeCode);
    assert_eq!(agent.subagents, 1);
    // The panel answers for the pane, with the state of the hooks.
    let report = setup.panel(pane).await;
    assert_eq!(report.kind, AgentKind::ClaudeCode);
    let session = report.session.expect("the session file is read");
    assert_eq!(session.state, AgentState::Waiting);
    assert!(!session.turns.is_empty());

    sending.send("SubagentStop", None).await;
    // The user answers: only that ends a question told without ids.
    setup.type_in(pane, "\r").await;
    sending.send("Stop", None).await;
    setup
        .agent_until(pane, |agent| {
            agent.from_hooks && agent.state == AgentState::Done && agent.subagents == 0
        })
        .await;
    let session = setup.panel(pane).await.session.expect("the session file");
    assert_eq!(session.state, AgentState::Done);
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

#[tokio::test]
async fn hooks_tell_the_round_and_the_panel_of_a_pane_without_tmux() {
    hooks_tell_the_round_and_the_panel(false).await;
}

#[tokio::test]
async fn hooks_tell_the_round_and_the_panel_of_a_pane_in_tmux() {
    hooks_tell_the_round_and_the_panel(true).await;
}

/// Without hooks the round and the agent panel find the agent of a pane on
/// the host by its session file, with or without a session in tmux: a
/// shell without a session is found by its mark.
async fn without_hooks_the_session_file_tells(tmux: bool) {
    let Some(mut setup) = Setup::start(tmux) else {
        return;
    };
    let profile = setup.store("work", tmux, false).await;
    let pane = setup.open(&profile).await;
    setup.start_agent(pane).await;
    let agent = setup
        .agent_until(pane, |agent| agent.kind == AgentKind::ClaudeCode)
        .await;
    assert!(!agent.from_hooks);
    // The last entry of the file is a prompt: the agent works.
    assert_eq!(agent.state, AgentState::Working);
    let report = setup.panel(pane).await;
    assert_eq!(report.kind, AgentKind::ClaudeCode);
    let session = report.session.expect("the session file is read");
    assert_eq!(session.state, AgentState::Working);
    assert!(!session.turns.is_empty());
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

#[tokio::test]
async fn without_hooks_the_session_file_tells_of_a_pane_without_tmux() {
    without_hooks_the_session_file_tells(false).await;
}

#[tokio::test]
async fn without_hooks_the_session_file_tells_of_a_pane_in_tmux() {
    without_hooks_the_session_file_tells(true).await;
}

/// A host that does not answer a round in time keeps what the hooks of its
/// panes said: the agent is listed as they told, and still after the host
/// answers again.
async fn a_slow_host_keeps_what_the_hooks_said(tmux: bool) {
    if !has_sender() {
        return;
    }
    let Some(mut setup) = Setup::start(tmux) else {
        return;
    };
    let profile = setup.store("work", tmux, false).await;
    let _first = setup.open(&profile).await;
    setup.set_up(&profile).await;
    let pane = setup.open(&profile).await;
    let (mark, _) = setup.environment_of(pane).await;
    setup.start_agent(pane).await;
    let host = setup.side(&profile);
    let sending = Sending {
        sender: sender_of(&host).await,
        host,
        mark,
        socket: setup.socket_of(&profile),
    };
    sending.send("UserPromptSubmit", None).await;
    sending
        .send("Notification", Some("permission_prompt"))
        .await;
    let waits = |agent: &PaneAgent| {
        agent.from_hooks
            && agent.kind == AgentKind::ClaudeCode
            && agent.state == AgentState::Waiting
            && agent.waits_for == Some(WaitsFor::Permission)
    };
    setup.agent_until(pane, waits).await;

    // Every question over the connection waits: the round gives up on the
    // host after its patience.
    let frozen = setup.server.freeze();
    let during = setup.listed(pane).await;
    drop(frozen);
    let agent = during.expect("a slow host does not take what the hooks said away");
    assert!(waits(&agent), "{agent:?}");
    // The host answers again: still what the hooks said.
    let agent = setup.agent_until(pane, |agent| agent.from_hooks).await;
    assert!(waits(&agent), "{agent:?}");
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

#[tokio::test]
async fn a_slow_host_keeps_what_the_hooks_of_a_pane_without_tmux_said() {
    a_slow_host_keeps_what_the_hooks_said(false).await;
}

#[tokio::test]
async fn a_slow_host_keeps_what_the_hooks_of_a_pane_in_tmux_said() {
    a_slow_host_keeps_what_the_hooks_said(true).await;
}

#[tokio::test]
async fn forged_lines_are_dropped_logged_and_never_reach_another_profile() {
    if !has_sender() {
        return;
    }
    let Some(mut setup) = Setup::start(false) else {
        return;
    };
    // Two profiles to the same host, each with its own socket.
    let one = setup.store("one", false, false).await;
    let _first = setup.open(&one).await;
    setup.set_up(&one).await;
    let two = setup.store("two", false, false).await;
    let _second = setup.open(&two).await;
    setup.set_up(&two).await;
    let (socket_one, socket_two) = (setup.socket_of(&one), setup.socket_of(&two));
    assert_ne!(socket_one, socket_two);
    assert!(is_socket(&socket_one) && is_socket(&socket_two));

    let pane_one = setup.open(&one).await;
    let (mark_one, _) = setup.environment_of(pane_one).await;
    setup.start_agent(pane_one).await;
    let pane_two = setup.open(&two).await;
    let (mark_two, _) = setup.environment_of(pane_two).await;
    setup.start_agent(pane_two).await;

    let host = setup.side(&one);
    let sender = sender_of(&host).await;
    for (mark, socket) in [(&mark_one, &socket_one), (&mark_two, &socket_two)] {
        send_event(&host, &sender, mark, socket, "UserPromptSubmit", None).await;
    }
    for pane in [pane_one, pane_two] {
        setup
            .agent_until(pane, |agent| {
                agent.from_hooks && agent.state == AgentState::Working
            })
            .await;
    }
    let working = |agent: &PaneAgent| agent.state == AgentState::Working;

    // A mark no pane has, and the mark of the other profile's pane through
    // this profile's socket: dropped.
    let unknown = "0123456789abcdef0123456789abcdef";
    send_event(&host, &sender, unknown, &socket_one, "Stop", None).await;
    send_event(&host, &sender, &mark_two, &socket_one, "Stop", None).await;
    // Through its own socket the other pane's line counts, for that pane.
    send_event(&host, &sender, &mark_two, &socket_two, "Stop", None).await;
    setup
        .agent_until(pane_two, |agent| agent.state == AgentState::Done)
        .await;
    setup.agent_until(pane_one, working).await;

    // Too long, of another form, no JSON, with a session: dropped whole.
    let long = format!(
        "{{\"v\":1,\"mark\":\"{mark_one}\",\"event\":{{\"hook_event_name\":\"Stop\",\"x\":\"{}\"}}}}",
        "x".repeat(5000)
    );
    // A tool name is a text of the agent's making: never taken from a
    // host. (Until 25 December 2026 this line carried a session id; ids
    // are plain tokens and are taken now, review finding AS-2.)
    let with_session = format!(
        "{{\"v\":1,\"mark\":\"{mark_one}\",\"event\":{{\"hook_event_name\":\"Stop\",\"tool_name\":\"Bash\"}}}}"
    );
    for line in [long.as_str(), "garbage", with_session.as_str()] {
        send_raw(&host, &sender, &socket_one, line, 1, true).await;
    }
    setup.agent_until(pane_one, working).await;
    // Whether a host sends ids is a fact about its entries: counted for a
    // line that is refused as well. Fails if it is counted behind the filter.
    assert_eq!(setup.hooks_of(&one).await.lines.with_session, 0);
    let refused = format!(
        "{{\"v\":1,\"mark\":\"{mark_one}\",\"event\":{{\"hook_event_name\":\"Stop\",\"tool_name\":\"Bash\",\"session_id\":\"s-1\"}}}}"
    );
    send_raw(&host, &sender, &socket_one, &refused, 1, true).await;
    assert_eq!(setup.hooks_of(&one).await.lines.with_session, 1);
    setup.agent_until(pane_one, working).await;

    // Lines a pane sends beyond its second are lost for it, and it says how
    // many: the state shown of its agent may be wrong. Fails if the core does
    // not count them (finding M4 of the hooks on hosts).
    let many = format!(
        "{{\"v\":1,\"mark\":\"{mark_one}\",\"event\":{{\"hook_event_name\":\"PreCompact\"}}}}"
    );
    // How fast the lines arrive is up to the machine: on one with much to do
    // three hundred may take more seconds than there is room for in them. So
    // they are sent again until a second was too full.
    let mut lost = 0;
    for _ in 0..12 {
        tokio::join!(
            send_raw(&host, &sender, &socket_one, &many, 300, false),
            send_raw(&host, &sender, &socket_one, &many, 300, false),
        );
        for _ in 0..30 {
            let (_, panes) = setup.checks().await;
            assert!(panes
                .iter()
                .all(|one| one.pane != pane_two || one.lost_lines == 0));
            lost = panes
                .iter()
                .find(|one| one.pane == pane_one)
                .map_or(0, |one| one.lost_lines);
            if lost > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if lost > 0 {
            break;
        }
    }
    assert!(lost > 0, "the pane does not say that it lost lines");

    // More than a second takes: dropped and counted.
    let flood =
        format!("{{\"v\":1,\"mark\":\"{unknown}\",\"event\":{{\"hook_event_name\":\"Stop\"}}}}");
    let before = setup.hooks_of(&one).await.dropped;
    let mut dropped = before;
    for _ in 0..12 {
        send_raw(&host, &sender, &socket_one, &flood, 300, false).await;
        for _ in 0..30 {
            dropped = setup.hooks_of(&one).await.dropped;
            if dropped > before {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if dropped > before {
            break;
        }
    }
    assert!(dropped > before, "nothing was dropped");
    assert_eq!(setup.hooks_of(&two).await.dropped, 0);
    setup.agent_until(pane_one, working).await;

    // The count is there before the entry about it: the log is written away
    // from the runtime.
    let mut log = setup.hook_log();
    for _ in 0..50 {
        let busy = ReadOutcome::Refused("busy".to_owned());
        if log.iter().any(|entry| entry.outcome == busy) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        log = setup.hook_log();
    }
    let of_one = |tool: &str, code: &str| {
        log.iter().any(|entry| {
            entry.role == "hook"
                && entry.tool == tool
                && entry.profile.as_deref() == Some(one.id.as_str())
                && entry.pane.is_none()
                && entry.outcome == ReadOutcome::Refused(code.to_owned())
        })
    };
    assert!(of_one("hook_stop", "unknown_pane"), "{log:?}");
    assert!(of_one("hook_invalid", "protocol"), "{log:?}");
    assert!(of_one("hook_invalid", "busy"), "{log:?}");
    // Nothing of one profile was taken for a pane of the other.
    for entry in &log {
        if entry.pane == Some(pane_two.0) {
            assert_eq!(entry.profile.as_deref(), Some(two.id.as_str()));
        }
        if entry.pane == Some(pane_one.0) {
            assert_eq!(entry.profile.as_deref(), Some(one.id.as_str()));
        }
    }
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

#[tokio::test]
async fn after_a_lost_connection_the_old_socket_goes_and_the_hooks_work_again() {
    if !has_sender() {
        return;
    }
    let Some(mut setup) = Setup::start(false) else {
        return;
    };
    let profile = setup.store("work", false, false).await;
    let first = setup.open(&profile).await;
    setup.set_up(&profile).await;
    let socket = setup.socket_of(&profile);
    assert!(is_socket(&socket));

    // The connection is lost: the pane goes with it, and what was on the
    // host stays there. (If `sshd` took the socket away, an old one is put
    // in its place: the next connect has to deal with one.)
    setup.server.cut_connections();
    loop {
        match timeout(PATIENCE, setup.events.recv()).await {
            Ok(Some(Event::PaneExited { pane, .. })) if pane == first => break,
            Ok(Some(_)) => {}
            other => panic!("the pane did not end with its connection: {other:?}"),
        }
    }
    if !is_socket(&socket) {
        drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    }
    // Nobody listens on the old socket, once the server's side of the lost
    // connection has ended too: the pane ends with the client, and `sshd`
    // may hold the forwarded socket a moment longer (seen under load).
    let mut listened = true;
    for _ in 0..100 {
        listened = std::os::unix::net::UnixStream::connect(&socket).is_ok();
        if !listened {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!listened, "the old socket is still listened on after 10 s");

    // The next pane connects anew, and the hooks are forwarded again.
    let pane = setup.open(&profile).await;
    let (mark, said) = setup.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());
    assert!(is_socket(&socket));
    // The socket there now is a new one that is listened on. (Its inode
    // number tells nothing: the system may give the freed one again.)
    assert!(std::os::unix::net::UnixStream::connect(&socket).is_ok());
    let hooks = setup.hooks_of(&profile).await;
    assert_eq!(hooks.forward, HostHooksForward::Up);
    assert!(hooks.active);
    setup.start_agent(pane).await;
    let host = setup.side(&profile);
    let sender = sender_of(&host).await;
    send_event(&host, &sender, &mark, &socket, "UserPromptSubmit", None).await;
    setup
        .agent_until(pane, |agent| {
            agent.from_hooks && agent.state == AgentState::Working
        })
        .await;
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

// Checking (docs/SPEC.md, "Hooks prüfen (PreToolUse)"): the hook of
// `PreToolUse` on the host asks the core over the forwarded socket.

/// Whether this machine (the "host") has a checker: python3 with what the
/// checker imports, or perl with `JSON::PP`, as the list of the tests
/// finds them (`ci/test-programs.txt`). Where it has none this says the
/// skip, and the caller only returns.
#[track_caller]
fn has_checker() -> bool {
    let found = mimir_testkit::programs::find("python3").is_some()
        || mimir_testkit::programs::find("perl").is_some();
    if !found {
        mimir_testkit::skip("neither python3 nor perl with JSON::PP is installed: no checker");
    }
    found
}

impl Setup {
    /// Stores a profile whose hooks, once set up, also check.
    async fn store_checking(&self, name: &str, tmux: bool) -> SshProfile {
        let profile = Box::new(SshProfile {
            name: name.to_owned(),
            host: "127.0.0.1".to_owned(),
            port: self.server.port,
            user: self.server.user.clone(),
            auth: SshAuth::Key,
            key_path: self.server.path("user_key").to_string_lossy().into_owned(),
            tmux,
            agent_host: true,
            hooks: false,
            hooks_check: true,
            // A new profile says what it is for.
            purpose: Some(mimir_proto::ssh::SshPurpose::AgentHost),
            ..SshProfile::default()
        });
        match self.request(Request::SaveProfile { profile }).await {
            Response::ProfileSaved { profile } => *profile,
            other => panic!("not saved: {other:?}"),
        }
    }

    /// What the window is told about checking.
    async fn checks(&self) -> (Vec<mimir_proto::HostChecking>, Vec<mimir_proto::PaneChecks>) {
        match self.request(Request::ListChecks {}).await {
            Response::Checks { hosts, panes } => (hosts, panes),
            other => panic!("no answer about checking: {other:?}"),
        }
    }

    /// Every byte of every file below the directory of the logs.
    fn all_logs(&self) -> String {
        fn walk(path: &Path, into: &mut Vec<u8>) {
            let Ok(entries) = std::fs::read_dir(path) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, into);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    into.extend_from_slice(&bytes);
                }
            }
        }
        let mut all = Vec::new();
        walk(&self.server.path("audit"), &mut all);
        String::from_utf8_lossy(&all).into_owned()
    }
}

/// The command of the checking entry in the settings file of the host, as
/// Mimir wrote it.
fn check_command_on(home: &Path) -> String {
    let written: Value =
        serde_json::from_slice(&std::fs::read(home.join(".claude/settings.json")).unwrap())
            .unwrap();
    let groups = written["hooks"]["PreToolUse"]
        .as_array()
        .expect("PreToolUse");
    groups
        .iter()
        .find(|group| {
            group.get("matcher").and_then(Value::as_str) == Some(mimir_core::guard::MATCHER)
        })
        .and_then(|group| group["hooks"][0]["command"].as_str())
        .expect("the checking entry")
        .to_owned()
}

/// Runs the checking hook on the host as Claude Code does: the event on
/// its input, the mark and the socket of the pane in its environment.
/// What it printed and how long it took.
async fn check_on_host(
    host: &SshHost,
    command: &str,
    mark: &str,
    socket: &str,
    tool: &str,
    input: Value,
) -> (Option<(String, String)>, Duration) {
    let event = serde_json::json!({
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "transcript_path": "",
        "cwd": "/tmp",
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
        "tool_use_id": "toolu_1",
    });
    let words = [
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        r#"printf '%s' "$1" | MIMIR_PANE_MARK="$2" MIMIR_HOOK_SOCKET="$3" /bin/sh -c "$4""#
            .to_owned(),
        "check".to_owned(),
        event.to_string(),
        mark.to_owned(),
        socket.to_owned(),
        command.to_owned(),
    ];
    let started = std::time::Instant::now();
    let said = host.run(&words).await.expect("the hook ends with 0");
    let took = started.elapsed();
    if said.is_empty() {
        return (None, took);
    }
    let said: Value = serde_json::from_slice(&said).expect("JSON for Claude Code");
    let specific = &said["hookSpecificOutput"];
    (
        Some((
            specific["permissionDecision"].as_str().unwrap().to_owned(),
            specific["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .to_owned(),
        )),
        took,
    )
}

/// The bound a check takes on the host, with room for the side channel.
const CHECK_BOUND: Duration = Duration::from_secs(6);

async fn checking_over_ssh(tmux: bool) {
    if !has_sender() || !has_checker() {
        return;
    }
    let Some(mut setup) = Setup::start(tmux) else {
        return;
    };
    let profile = setup.store_checking("checked", tmux).await;
    let _first = setup.open(&profile).await;
    setup.settings_file(&profile).await;
    // The plan says that it checks, and shows the rules for permissions.
    let plan = setup.plan(&profile, HostHooksChange::SetUp).await;
    assert!(plan.checking);
    let hooks: Value = serde_json::from_str(plan.hooks_after.as_deref().unwrap()).unwrap();
    assert!(hooks["PreToolUse"]
        .as_array()
        .unwrap()
        .iter()
        .any(|group| group["matcher"] == mimir_core::guard::MATCHER));
    let permissions: Value =
        serde_json::from_str(plan.permissions_after.as_deref().expect("deny rules")).unwrap();
    assert_eq!(
        permissions["deny"].as_array().unwrap().len(),
        mimir_core::guard::DENY_RULES.len()
    );
    assert_eq!(setup.apply(&plan).await, Response::Done);
    let pane = setup.open(&profile).await;
    let (mark, socket) = setup.environment_of(pane).await;
    let home = setup.server.home();
    let command = check_command_on(&home);
    let host = setup.side(&profile);

    let (said, took) = check_on_host(
        &host,
        &command,
        &mark,
        &socket,
        "Bash",
        serde_json::json!({"command": "cat ~/.ssh/id_ed25519"}),
    )
    .await;
    let (decision, reason) = said.expect("a decision");
    assert_eq!(decision, "deny");
    assert!(reason.contains("ssh_files"));
    assert!(took < CHECK_BOUND, "{took:?}");
    let (said, _) = check_on_host(
        &host,
        &command,
        &mark,
        &socket,
        "Bash",
        serde_json::json!({"command": "rm -rf x"}),
    )
    .await;
    assert_eq!(said.map(|(decision, _)| decision).as_deref(), Some("ask"));
    let (said, _) = check_on_host(
        &host,
        &command,
        &mark,
        &socket,
        "Bash",
        serde_json::json!({"command": "ls"}),
    )
    .await;
    assert_eq!(said, None);
    let (said, _) = check_on_host(
        &host,
        &command,
        &mark,
        &socket,
        "Read",
        serde_json::json!({"file_path": format!("{}/.ssh/id_rsa", home.display())}),
    )
    .await;
    assert_eq!(said.map(|(decision, _)| decision).as_deref(), Some("deny"));

    // The window hears of it, by the pane: counts and the rule, no text.
    let (hosts, panes) = setup.checks().await;
    let checking = hosts
        .iter()
        .find(|host| host.profile == profile.id)
        .expect("the host is listed");
    assert_eq!(checking.state, mimir_proto::CheckState::On);
    let seen = panes
        .iter()
        .find(|seen| seen.pane == pane)
        .expect("the pane is listed");
    assert_eq!(seen.denied, 2);
    assert_eq!(seen.asked, 1);
    assert_eq!(seen.rule.as_deref(), Some("ssh_files"));

    // The log has each check with tool, verdict and rule, and nothing of
    // what the commands said.
    let checked: Vec<ReadEntry> = setup
        .hook_log()
        .into_iter()
        .filter(|entry| entry.tool == "hook_check")
        .collect();
    assert_eq!(checked.len(), 4, "{checked:?}");
    for entry in &checked {
        assert_eq!(entry.pane, Some(pane.0));
        assert_eq!(entry.profile.as_deref(), Some(profile.id.as_str()));
        assert!(entry.check.is_some(), "{entry:?}");
    }
    let logs = setup.all_logs();
    for needle in ["id_ed25519", "rm -rf", "id_rsa"] {
        assert!(!logs.contains(needle), "{needle} stands in a log");
    }

    // Mimir gone (the socket of the connection with it): Claude Code asks,
    // in time. The "host" is this machine, so the hook runs here.
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
    let event = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": "ls"},
    });
    let started = std::time::Instant::now();
    let mut hook = Command::new("/bin/sh")
        .arg("-c")
        .arg(&command)
        .env("MIMIR_PANE_MARK", &mark)
        .env("MIMIR_HOOK_SOCKET", &socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = hook.stdin.take().unwrap();
        stdin.write_all(event.to_string().as_bytes()).unwrap();
    }
    let output = hook.wait_with_output().unwrap();
    let took = started.elapsed();
    assert_eq!(output.status.code(), Some(0));
    let said: Value = serde_json::from_slice(&output.stdout).expect("a decision");
    assert_eq!(said["hookSpecificOutput"]["permissionDecision"], "ask");
    assert!(said["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap()
        .contains("mimir_"));
    assert!(took < CHECK_BOUND, "{took:?}");
}

#[tokio::test]
async fn checking_over_ssh_judges_in_the_core_without_tmux() {
    checking_over_ssh(false).await;
}

#[tokio::test]
async fn checking_over_ssh_judges_in_the_core_in_tmux() {
    checking_over_ssh(true).await;
}

#[tokio::test]
async fn the_setup_with_checking_and_its_removal_give_every_file_back_byte_for_byte() {
    if !has_sender() || !has_checker() {
        return;
    }
    let Some(mut setup) = Setup::start(false) else {
        return;
    };
    let profile = setup.store_checking("checked", false).await;
    let _pane = setup.open(&profile).await;
    setup.settings_file(&profile).await;
    let home = setup.server.home();
    let claude = home.join(".claude");
    let file = claude.join("settings.json");
    let backup = claude.join("settings.json.mimir-backup");
    // The user's own file with permissions of their own, in a form serde
    // would not write; with and without hooks of their own; and none.
    let with_permissions = b"{\n  \"permissions\": { \"allow\": [\"Bash(git status)\"],\n    \"deny\": [\"Read(./.env)\"] },\n  \"model\":\"opus\"\n}\n".to_vec();
    let with_hooks = br#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"guard"}]}]},"permissions":{"deny":["Read(./secrets/**)"]}}"#.to_vec();
    for start in [None, Some(with_permissions), Some(with_hooks)] {
        let _ = std::fs::remove_file(&backup);
        match &start {
            None => {
                let _ = std::fs::remove_file(&file);
            }
            Some(bytes) => {
                std::fs::create_dir_all(&claude).unwrap();
                std::fs::write(&file, bytes).unwrap();
            }
        }
        let plan = setup.plan(&profile, HostHooksChange::SetUp).await;
        assert!(plan.checking);
        assert_eq!(setup.apply(&plan).await, Response::Done);
        let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let deny = written["permissions"]["deny"].as_array().unwrap();
        for rule in mimir_core::guard::DENY_RULES {
            assert!(deny.iter().any(|one| one == rule), "{rule}");
        }
        // Removed again: byte for byte what was there.
        let plan = setup.plan(&profile, HostHooksChange::Remove).await;
        assert_eq!(setup.apply(&plan).await, Response::Done);
        assert_eq!(std::fs::read(&file).ok(), start, "not given back as it was");
        // And without the backup: only the members change, and back, for the
        // note beside the file says which rules were the user's (finding
        // HT-M4). Without the note as well nobody can say it any more: then
        // none of the rules that equal Mimir's is taken (finding M1 of the
        // audit of the hooks on hosts, 25 December 2026).
        let note = claude.join("settings.json.mimir-rules");
        for noted in [true, false] {
            let Some(bytes) = &start else {
                continue;
            };
            std::fs::write(&file, bytes).unwrap();
            let _ = std::fs::remove_file(&backup);
            let plan = setup.plan(&profile, HostHooksChange::SetUp).await;
            assert_eq!(setup.apply(&plan).await, Response::Done);
            std::fs::remove_file(&backup).unwrap();
            if !noted {
                std::fs::remove_file(&note).unwrap();
            }
            let plan = setup.plan(&profile, HostHooksChange::Remove).await;
            let why = plan.kept_rules.as_ref().map(|kept| kept.why);
            assert_eq!(setup.apply(&plan).await, Response::Done);
            let left: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            let mut expected: Value = serde_json::from_slice(bytes).unwrap();
            if noted {
                assert_eq!(why, None);
            } else {
                assert_eq!(why, Some(mimir_proto::KeptRulesWhy::NotKnown));
                let deny = expected["permissions"]["deny"].as_array_mut().unwrap();
                for rule in mimir_core::guard::DENY_RULES {
                    deny.push(Value::from(rule));
                }
            }
            assert_eq!(left, expected, "noted: {noted}");
            assert!(!note.exists(), "the note goes with the rules");
        }
    }
    // A setup with the switch off takes the checking part out again and
    // leaves the reporting.
    std::fs::write(&file, b"{}\n").unwrap();
    let plan = setup.plan(&profile, HostHooksChange::SetUp).await;
    assert_eq!(setup.apply(&plan).await, Response::Done);
    let mut off = profile.clone();
    off.hooks = true;
    off.hooks_check = false;
    let saved = setup
        .request(Request::SaveProfile {
            profile: Box::new(off),
        })
        .await;
    assert!(matches!(saved, Response::ProfileSaved { .. }), "{saved:?}");
    let plan = setup.plan(&profile, HostHooksChange::SetUp).await;
    assert!(!plan.checking);
    assert_eq!(setup.apply(&plan).await, Response::Done);
    let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert!(written.get("permissions").is_none(), "{written}");
    assert!(!std::fs::read_to_string(&file)
        .unwrap()
        .contains("mimir-check"));
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("mimir-hook"));
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

// The record of the agents (docs/SPEC.md, "Aufzeichnung der Agenten"): the
// recording entries on the host send over the forwarded socket of this
// device; the core keeps what the level of the profile lets it keep.

/// The command of Mimir's recording entry for an event in the settings
/// file of the host, as Mimir wrote it.
fn record_command_on(home: &Path, event: &str) -> String {
    let written: Value =
        serde_json::from_slice(&std::fs::read(home.join(".claude/settings.json")).unwrap())
            .unwrap();
    written["hooks"][event]
        .as_array()
        .expect("the event")
        .iter()
        .flat_map(|group| group["hooks"].as_array().cloned().unwrap_or_default())
        .find(remote_hooks::is_mimirs_record)
        .and_then(|handler| handler["command"].as_str().map(str::to_owned))
        .expect("the recording entry")
}

/// Runs a recording entry on the host as Claude Code does: the event on
/// its input, the mark and the socket of the pane in its environment.
async fn record_on_host(host: &SshHost, command: &str, mark: &str, socket: &str, event: Value) {
    let words = [
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        r#"printf '%s' "$1" | MIMIR_PANE_MARK="$2" MIMIR_HOOK_SOCKET="$3" /bin/sh -c "$4""#
            .to_owned(),
        "record".to_owned(),
        event.to_string(),
        mark.to_owned(),
        socket.to_owned(),
        command.to_owned(),
    ];
    let said = host.run(&words).await.expect("the hook ends with 0");
    assert!(said.is_empty(), "the hook printed {said:?}");
}

impl Setup {
    /// The record of a pane, as the window or a client gets it.
    async fn record(&self, pane: PaneId, for_client: bool) -> Vec<mimir_proto::RecordEntry> {
        let asked = Request::ReadRecord {
            scope: mimir_proto::RecordScope::Pane { pane },
            most: 1000,
            for_client,
        };
        match self.request(asked).await {
            Response::Record { entries, .. } => entries,
            other => panic!("no record: {other:?}"),
        }
    }

    /// Waits until the record of a pane has `count` entries.
    async fn record_until(&self, pane: PaneId, count: usize) -> Vec<mimir_proto::RecordEntry> {
        for _ in 0..100 {
            let entries = self.record(pane, false).await;
            if entries.len() >= count {
                return entries;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the record of pane {pane} never had {count} entries");
    }
}

async fn recording_over_ssh(tmux: bool) {
    if !has_sender() || !has_checker() {
        return;
    }
    let Some(mut setup) = Setup::start(tmux) else {
        return;
    };
    let profile = setup.store("recorded", tmux, false).await;
    assert_eq!(profile.hooks_record, mimir_proto::RecordLevel::Actions);
    let _first = setup.open(&profile).await;
    let home = setup.server.home();
    let file = home.join(".claude").join("settings.json");
    let before = std::fs::read(&file).ok();

    // Part of the recommended setup, and named in the plan.
    let plan = setup.set_up(&profile).await;
    assert_eq!(plan.recording, Some(mimir_proto::RecordLevel::Actions));
    let hooks: Value = serde_json::from_str(plan.hooks_after.as_deref().unwrap()).unwrap();
    assert_eq!(
        remote_hooks::recorded_level(&hooks),
        Some(mimir_proto::RecordLevel::Actions)
    );
    assert!(hooks.get("UserPromptSubmit").is_none_or(|groups| groups
        .as_array()
        .unwrap()
        .iter()
        .all(|group| !group["hooks"][0]["command"]
            .as_str()
            .unwrap_or_default()
            .starts_with(&remote_hooks::record_prefix()))));

    let pane = setup.open(&profile).await;
    let (mark, socket) = setup.environment_of(pane).await;
    let host = setup.side(&profile);
    let post = record_command_on(&home, "PostToolUse");
    record_on_host(
        &host,
        &post,
        &mark,
        &socket,
        serde_json::json!({
            "hook_event_name": "PostToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": "make deploy"},
            "tool_response": {"stdout": "output-never-kept"},
            "tool_use_id": "toolu_9",
            "duration_ms": 42,
        }),
    )
    .await;
    let entries = setup.record_until(pane, 1).await;
    let entry = &entries[0];
    assert_eq!(entry.event, "PostToolUse");
    assert_eq!(entry.subject.as_deref(), Some("make deploy"));
    assert_eq!(entry.duration_ms, Some(42));
    assert!(entry.from_host, "a host proves nothing");
    assert_eq!(entry.profile.as_deref(), Some(profile.id.as_str()));
    // A prompt sent by a host at the level of what was done is not kept,
    // even when the host sends it by hand.
    let line = serde_json::json!({
        "v": 1,
        "mark": mark,
        "record": {"event": "UserPromptSubmit", "text": "forged-prompt"},
    });
    let sender = sender_of(&host).await;
    send_raw(
        &host,
        &sender,
        Path::new(&socket),
        &line.to_string(),
        1,
        true,
    )
    .await;
    // A line for a mark of no pane of this host is dropped.
    let stranger = serde_json::json!({
        "v": 1,
        "mark": "fedcba9876543210fedcba9876543210",
        "record": {"event": "PostToolUse", "tool_name": "Bash", "subject": "forged-command"},
    });
    send_raw(
        &host,
        &sender,
        Path::new(&socket),
        &stranger.to_string(),
        1,
        true,
    )
    .await;
    // That neither was kept is not waited out with a clock (finding TQ-4
    // of the audit of the tests). A line that is kept follows them the
    // same way. Each sender waited for its answer, and a line is in the
    // core's queue before it is answered, so the core decided about the
    // two forged lines before this one: once it is in the record, they
    // would stand before it. (Each entry is written by a task of its own;
    // the disk is looked at again further down, after more requests.)
    //
    // Fails if a prompt is kept at the level of what was done
    // (`AgentRecord::entry` in `src/record.rs` without the look at the
    // level for `UserPromptSubmit`), or if a line for a mark of no pane is
    // kept (`take_record` in `src/hook_server.rs` without `find_pane`):
    // the record then has three or four entries.
    record_on_host(
        &host,
        &post,
        &mark,
        &socket,
        serde_json::json!({
            "hook_event_name": "PostToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": "make behind-the-forged"},
            "tool_use_id": "toolu_10",
            "duration_ms": 7,
        }),
    )
    .await;
    let entries = setup.record_until(pane, 2).await;
    let subjects: Vec<Option<&str>> = entries
        .iter()
        .map(|entry| entry.subject.as_deref())
        .collect();
    assert_eq!(
        subjects,
        [Some("make deploy"), Some("make behind-the-forged")],
        "{entries:?}"
    );
    let all = |path: &Path| {
        fn walk(path: &Path, into: &mut Vec<u8>) {
            let Ok(entries) = std::fs::read_dir(path) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, into);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    into.extend_from_slice(&bytes);
                }
            }
        }
        let mut bytes = Vec::new();
        walk(path, &mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let kept = all(&setup.server.path("record"));
    for never in ["forged-prompt", "forged-command", "output-never-kept"] {
        assert!(!kept.contains(never), "{never}");
    }
    // Nothing of it in the logs.
    assert!(!setup.all_logs().contains("make deploy"));

    // Isolated: recorded, never told to a client.
    setup
        .request(Request::SealRecord {
            pane,
            isolated: true,
            how: mimir_proto::IsolatedHow::User,
        })
        .await;
    assert!(setup.record(pane, true).await.is_empty());

    // Deleted: gone from the disk.
    let deleted = setup
        .request(Request::DeleteRecord {
            scope: mimir_proto::RecordScope::Host {
                profile: Some(profile.id.clone()),
            },
        })
        .await;
    assert!(
        matches!(deleted, Response::RecordDeleted { .. }),
        "{deleted:?}"
    );
    let left = all(&setup.server.path("record"));
    for never in ["make deploy", "forged-prompt", "forged-command"] {
        assert!(!left.contains(never), "{never}");
    }

    // Removed: the file on the host is what it was, byte for byte.
    let plan = setup.plan(&profile, HostHooksChange::Remove).await;
    assert_eq!(setup.apply(&plan).await, Response::Done);
    assert_eq!(std::fs::read(&file).ok(), before);
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

#[tokio::test]
async fn recording_over_ssh_keeps_what_the_level_of_the_profile_lets_it_without_tmux() {
    recording_over_ssh(false).await;
}

#[tokio::test]
async fn recording_over_ssh_keeps_what_the_level_of_the_profile_lets_it_in_tmux() {
    recording_over_ssh(true).await;
}

// The user's own forwards (`docs/BLOCKED.md`, "Port-Weiterleitung", item
// 14): `ssh -O forward|cancel` sends every `LocalForward` the configuration
// it reads names for the host. The forward of the socket of the hooks
// reads none, so it neither sends nor ends one of the user's.

/// A TCP service on this machine that sends back what it gets.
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

/// What comes back from this port of this machine; `None` if nothing
/// takes the connection.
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

#[tokio::test]
async fn the_forward_of_the_hooks_neither_sends_nor_ends_the_users_own_forwards() {
    if !has_sender() {
        return;
    }
    // One forward of the user's that the connection makes, and one whose
    // port something else has: the connection goes on without it, but a
    // request that sent it again would fail as a whole.
    // A port nothing listens on, held for this test until its end: one
    // that was bound and let go again was another test's a moment later,
    // and the user's forward could not be made (finding TQ-6).
    let users = mimir_testkit::ports::lease();
    let own = users.port();
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = busy.local_addr().unwrap().port();
    let service = echo_service();
    let config = format!(
        "Host *\n    LocalForward 127.0.0.1:{own} 127.0.0.1:{service}\n    \
         LocalForward 127.0.0.1:{taken} 127.0.0.1:{service}\n"
    );
    let Some(mut setup) = Setup::start_with_ssh_config(false, Some(config)) else {
        return;
    };
    let profile = setup.store("work", false, false).await;
    setup.open(&profile).await;
    assert_eq!(echoed_at(own, "own").as_deref(), Some("own"));

    setup.set_up(&profile).await;

    // Forwarded, although the configuration names a forward that fails.
    let hooks = setup.hooks_of(&profile).await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    assert!(is_socket(&setup.socket_of(&profile)));

    // Taken away again, and the user's own forward is still there.
    let plan = setup.plan(&profile, HostHooksChange::Remove).await;
    assert_eq!(setup.apply(&plan).await, Response::Done);
    assert!(!setup.hooks_of(&profile).await.active);
    assert_eq!(echoed_at(own, "still").as_deref(), Some("still"));
    drop(busy);
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}
