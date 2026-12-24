//! The question about the agents of all panes, for panes on an SSH host:
//! asked over the connection the pane made, and only if the profile of the
//! host says so.
//!
//! As in `tests/ssh.rs`, every test has an SSH server of its own: the
//! system's `sshd`, run as this user on 127.0.0.1 and a free port, with
//! keys made for the test and thrown away with it, and with a temporary
//! home on the "host". Nothing of the user's own SSH files is read or
//! written, and no other machine is contacted. Without `sshd` or `tmux` on
//! the machine the tests say so and do nothing.
//!
//! The `ssh` of these tests is a program of the test that writes down that
//! it was called and then is the system's `ssh`. So a test can tell
//! whether anything at all went to the host.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use mimir_core::ssh::SshClient;
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshAuth, SshProfile, SshPurpose};
use mimir_proto::{AgentKind, AgentState, Event, PaneAgent, PaneId, PaneLoad, Request, Response};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(30);
const SSHD: &str = "/usr/sbin/sshd";

/// What stands in the place of `ssh`: a line for each call in a file
/// beside itself, and then the system's `ssh` with the same words.
const COUNTING_SSH: &str = r#"#!/bin/sh
echo called >> "$0.calls"
exec ssh "$@"
"#;

/// The session file of the tests.
const SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl";

/// A prompt, an answer with a tool call, and the result of the tool: the
/// agent has called a tool and the file ends with its result.
const WORKING: &str = r#"{"type":"user","timestamp":"2026-09-15T10:00:00Z","message":{"role":"user","content":"find the bug"}}
{"type":"assistant","timestamp":"2026-09-15T10:00:05Z","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test"}}]}}
{"type":"user","timestamp":"2026-09-15T10:00:09Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}
"#;

/// The "agent" of the tests: a script that is called like Claude Code. It
/// says that it runs and then does nothing for a while; it ends with the
/// session of its pane, and by itself if the test run is cut off.
const AGENT: &str = "echo agent-$((40 + 2))-runs\nsleep 300\n";

/// An SSH server for one test, with its host key known to the client.
struct Server {
    directory: tempfile::TempDir,
    port: u16,
    user: String,
    /// The server, which is also the first of a process group of its own.
    sshd: std::process::Child,
}

impl Server {
    fn start() -> Option<Self> {
        if !Path::new(SSHD).exists() || Command::new("ssh-keygen").arg("-?").output().is_err() {
            eprintln!("skipped: sshd or ssh-keygen is not installed");
            return None;
        }
        if Command::new("tmux").arg("-V").output().is_err() {
            eprintln!("skipped: tmux is not installed");
            return None;
        }
        let directory = tempfile::tempdir().expect("a temporary directory");
        let at = |name: &str| directory.path().join(name);
        // Written first, long before anything runs it.
        std::fs::write(at("ssh"), COUNTING_SSH).unwrap();
        std::fs::set_permissions(at("ssh"), std::fs::Permissions::from_mode(0o700)).unwrap();
        for (key, comment) in [("host_key", "test-host"), ("user_key", "test-user")] {
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", comment, "-f"])
                .arg(at(key))
                .status()
                .expect("ssh-keygen runs");
            assert!(made.success());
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
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let d = directory.path().display();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host_key\nPidFile {d}/sshd.pid\n\
             AuthorizedKeysFile {d}/authorized_keys\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPrintMotd no\n\
             PrintLastLog no\nSetEnv HOME={d}/home TMUX_TMPDIR={d}/tmux \
             PATH=/usr/local/bin:/usr/bin:/bin\n"
        );
        std::fs::write(at("sshd_config"), config).unwrap();
        let log = std::fs::File::create(at("sshd.log")).unwrap();
        // A group of its own, with something in it that ends the group
        // after ten minutes in case the test run is cut off.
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
            sshd,
        };
        for _ in 0..100 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                server.know_host_key();
                return Some(server);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!(
            "sshd does not answer: {}",
            std::fs::read_to_string(server.path("sshd.log")).unwrap_or_default()
        );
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

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    /// An ssh client that reads and writes nothing of the user's, and that
    /// counts how often it is called.
    fn client(&self) -> SshClient {
        SshClient {
            program: self.path("ssh"),
            config: Some("/dev/null".into()),
            known_hosts: Some(self.path("known_hosts")),
            own_known_hosts: None,
            agent: false,
            control_directory: self.path("control"),
        }
    }

    /// How often somebody logged in so far.
    fn logins(&self) -> usize {
        std::fs::read_to_string(self.path("sshd.log"))
            .unwrap_or_default()
            .matches("Accepted publickey")
            .count()
    }

    /// How often the `ssh` of the test was called so far, for whatever: a
    /// session, a command beside it, a look at the connection.
    fn calls(&self) -> usize {
        std::fs::read_to_string(self.path("ssh.calls"))
            .unwrap_or_default()
            .lines()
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
        // Sessions on the "host" outlive their connection, as they should:
        // the tmux server of this test is ended by its own socket.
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

/// Stores the profile of the test server in the core: its panes get a
/// session on the host, and agents are looked for there or are not.
async fn stored(core: &Core, server: &Server, agent_host: bool) -> SshProfile {
    let profile = Box::new(SshProfile {
        host: "127.0.0.1".to_owned(),
        port: server.port,
        user: server.user.clone(),
        auth: SshAuth::Key,
        key_path: server.path("user_key").to_string_lossy().into_owned(),
        tmux: true,
        agent_host,
        // A new profile needs a kind; one that does not look for agents
        // is a server.
        purpose: Some(if agent_host {
            SshPurpose::AgentHost
        } else {
            SshPurpose::Server
        }),
        ..SshProfile::default()
    });
    match core.request(Request::SaveProfile { profile }).await {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    }
}

/// Reads the events of the core until this pane says that it is in a
/// session on its host.
async fn kept(events: &mut tokio::sync::mpsc::Receiver<Event>, pane: PaneId) {
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneKept {
                pane: of,
                session,
                resumed: _,
            })) if of == pane => {
                assert!(session.is_some(), "the pane has a session on the host");
                return;
            }
            Ok(Some(Event::PaneExited { pane: of, exit })) if of == pane => {
                panic!("the pane ended before it had a session: {exit:?}")
            }
            Ok(Some(_)) => {}
            other => panic!("the core never said whether the pane is kept: {other:?}"),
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

/// The agents of all panes, as the core lists them.
async fn agents_of(core: &Core) -> Vec<PaneAgent> {
    match timeout(PATIENCE, core.request(Request::Agents {})).await {
        Ok(Response::Agents { agents }) => agents,
        other => panic!("no answer about the agents: {other:?}"),
    }
}

/// Opens a pane on the host of a profile with the search for agents on or
/// off, and starts the "agent" of the tests in it: in the home on the
/// "host", where a session file of Claude Code for that directory is.
/// Gives back the pane and the directory the agent works in, as the system
/// names it.
async fn pane_with_an_agent(
    server: &Server,
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    agent_host: bool,
) -> (PaneId, String) {
    let profile = stored(core, server, agent_host).await;
    let request = Request::OpenSshPane {
        profile: profile.id.clone(),
        session: None,
        columns: 100,
        rows: 30,
        for_client: false,
        isolated: false,
    };
    let opened = timeout(PATIENCE, core.request(request)).await;
    let Ok(Response::PaneOpened { pane }) = opened else {
        panic!("no pane: {opened:?}");
    };
    kept(events, pane).await;

    // A temporary directory may be reached through a link: the system
    // names the directory of a process by where it really is.
    let home = server.path("home").canonicalize().unwrap();
    let directory = home.to_str().expect("a path that is text").to_owned();
    std::fs::write(home.join("claude"), AGENT).unwrap();
    let project = mimir_agents::project_directory_name(&directory);
    let sessions = home.join(".claude").join("projects").join(project);
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join(SESSION), WORKING).unwrap();

    // Through the shell by name, as a user starts it.
    let typed = format!("cd '{directory}' && sh ./claude\n");
    let typed = Request::Input {
        pane,
        bytes: typed.into_bytes(),
    };
    assert_eq!(core.request(typed).await, Response::Done);
    printed(events, pane, "agent-42-runs").await;
    (pane, directory)
}

#[tokio::test]
async fn an_agent_in_a_pane_on_a_host_is_found_over_the_connection_of_the_pane() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let (pane, directory) = pane_with_an_agent(&server, &core, &mut events, true).await;
    let before = server.calls();

    let agents = agents_of(&core).await;

    assert_eq!(
        agents,
        [PaneAgent {
            pane,
            kind: AgentKind::ClaudeCode,
            directory: Some(directory),
            // It called a tool and has its result: it works on.
            state: AgentState::Working,
            running: None,
            from_hooks: false,
            subagents: 0,
            waits_for: None,
        }]
    );
    // The host was asked, beside the session and over the connection the
    // pane made: nobody logged in for it.
    assert!(server.calls() > before, "the host was asked");
    assert_eq!(server.logins(), 1, "nobody logged in beside the session");

    // The session file is as it was: the next round lists the same and
    // does not read it again. (That it is not read is counted with the
    // scripted host of `tests/agent.rs`; here the answer has to stay.)
    assert_eq!(agents_of(&core).await, agents);
    assert_eq!(server.logins(), 1);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_host_whose_profile_does_not_ask_for_it_is_not_asked_about_agents() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let (pane, _directory) = pane_with_an_agent(&server, &core, &mut events, false).await;
    let before = settled(&server).await;

    // The agent runs in the pane, and the question about all panes does
    // not find it, because it does not look: no command went to the host
    // beside the session, the connection was not even looked at, and
    // nobody logged in.
    assert_eq!(agents_of(&core).await, Vec::<PaneAgent>::new());
    assert_eq!(server.calls(), before, "nothing went to the host");
    assert_eq!(server.logins(), 1, "nobody logged in beside the session");

    // The panel of the pane the user looks at asks whatever the profile
    // says, and it finds the agent: it is there.
    let asked = Request::Agent { pane, known: None };
    match timeout(PATIENCE, core.request(asked)).await {
        Ok(Response::Agent {
            agent: Some(report),
        }) => assert_eq!(report.kind, AgentKind::ClaudeCode),
        other => panic!("the agent of the pane was not found: {other:?}"),
    }
    assert!(server.calls() > before, "the host was asked for the panel");
    assert_eq!(server.logins(), 1);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// How often the host was asked, once what opening the panes still asks it
/// is through: read when the count has stood still for half a second. A
/// count read at once meets the end of the opening on a busy machine.
async fn settled(server: &Server) -> usize {
    let mut before = server.calls();
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let now = server.calls();
        if now == before {
            break;
        }
        before = now;
    }
    before
}

/// Opens a pane on the host of a stored profile and waits until it is in
/// its session there.
async fn pane_on_host(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    profile: &SshProfile,
) -> PaneId {
    let request = Request::OpenSshPane {
        profile: profile.id.clone(),
        session: None,
        columns: 100,
        rows: 30,
        for_client: false,
        isolated: false,
    };
    let opened = timeout(PATIENCE, core.request(request)).await;
    let Ok(Response::PaneOpened { pane }) = opened else {
        panic!("no pane: {opened:?}");
    };
    kept(events, pane).await;
    pane
}

/// The load of the hosts of all panes, as the core tells it.
async fn loads_of(core: &Core) -> Vec<PaneLoad> {
    match timeout(PATIENCE, core.request(Request::PaneLoads {})).await {
        Ok(Response::PaneLoads { loads }) => loads,
        other => panic!("no answer about the load: {other:?}"),
    }
}

#[tokio::test]
async fn the_load_of_a_host_is_told_for_its_panes_over_the_connection_that_stands() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, true).await;
    let first = pane_on_host(&core, &mut events, &profile).await;
    let second = pane_on_host(&core, &mut events, &profile).await;
    let before = settled(&server).await;

    let loads = loads_of(&core).await;

    // Both panes, with the one answer of their host.
    let panes: Vec<PaneId> = loads.iter().map(|load| load.pane).collect();
    assert_eq!(panes, [first, second]);
    assert_eq!(loads[0].load, loads[1].load);
    let cpu = loads[0].load.cpu.expect("the load on the processors");
    assert!(cpu.cpus >= 1);
    assert!(loads[0]
        .load
        .memory_percent
        .is_some_and(|share| share <= 100));
    // The host was asked once for both panes, beside the sessions and over
    // the connection they made: nobody logged in for it.
    assert_eq!(server.calls() - before, 1, "one question for the host");
    assert_eq!(server.logins(), 1, "nobody logged in beside the session");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

#[tokio::test]
async fn a_host_whose_profile_does_not_ask_for_agents_is_not_asked_for_its_load() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = core_for(&server, data.path());
    let profile = stored(&core, &server, false).await;
    let _pane = pane_on_host(&core, &mut events, &profile).await;
    let before = settled(&server).await;

    // The question is asked all the time: on a host only by the user's
    // wish, as the question about the agents. Nothing went to the host.
    assert_eq!(loads_of(&core).await, Vec::<PaneLoad>::new());
    assert_eq!(server.calls(), before, "nothing went to the host");
    assert_eq!(server.logins(), 1);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

// The directory of a pane on a host follows `cd` (`docs/SPEC.md`, "Panes",
// "Arbeitsverzeichnis über SSH").

/// How long the window waits between two questions about the panes
/// (`BRANCHES_EVERY` in `crates/mimir-ui/src/workspace/branch.rs`), the
/// same for panes of this machine: a `cd` is to be known by the next one.
const ROUND: Duration = Duration::from_secs(10);

/// Stores the profile of the test server as a host for agents, with or
/// without sessions in tmux.
async fn stored_agent_host(core: &Core, server: &Server, tmux: bool) -> SshProfile {
    let profile = Box::new(SshProfile {
        host: "127.0.0.1".to_owned(),
        port: server.port,
        user: server.user.clone(),
        auth: SshAuth::Key,
        key_path: server.path("user_key").to_string_lossy().into_owned(),
        tmux,
        agent_host: true,
        purpose: Some(SshPurpose::AgentHost),
        ..SshProfile::default()
    });
    match core.request(Request::SaveProfile { profile }).await {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    }
}

/// Reads the events of the core until this pane says whether it is in a
/// session on its host, and gives that back.
async fn kept_or_not(events: &mut tokio::sync::mpsc::Receiver<Event>, pane: PaneId) -> bool {
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneKept {
                pane: of, session, ..
            })) if of == pane => return session.is_some(),
            Ok(Some(Event::PaneExited { pane: of, exit })) if of == pane => {
                panic!("the pane ended before it was there: {exit:?}")
            }
            Ok(Some(_)) => {}
            other => panic!("the core never said whether the pane is kept: {other:?}"),
        }
    }
}

/// Asks the core, as the window does every round, until it tells this
/// directory for the pane; the answer has to come within one round.
async fn directory_told(core: &Core, pane: PaneId, ends_with: &str) {
    let deadline = tokio::time::Instant::now() + ROUND;
    let mut last = None;
    loop {
        let answer = timeout(PATIENCE, core.request(Request::PaneForegrounds {})).await;
        let Ok(Response::PaneForegrounds { foregrounds }) = answer else {
            panic!("no answer about the panes: {answer:?}");
        };
        last = foregrounds
            .into_iter()
            .find(|front| front.pane == pane)
            .and_then(|front| front.directory)
            .or(last);
        if last
            .as_deref()
            .is_some_and(|directory| directory.ends_with(ends_with))
        {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{ends_with} was not told within a round; the core said {last:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test]
async fn the_directory_of_a_pane_on_a_host_follows_cd_with_and_without_tmux() {
    for tmux in [true, false] {
        let Some(server) = Server::start() else {
            return;
        };
        let data = tempfile::tempdir().unwrap();
        let (core, mut events) = core_for(&server, data.path());
        let profile = stored_agent_host(&core, &server, tmux).await;
        let request = Request::OpenSshPane {
            profile: profile.id.clone(),
            session: None,
            columns: 100,
            rows: 30,
            for_client: false,
            isolated: false,
        };
        let opened = timeout(PATIENCE, core.request(request)).await;
        let Ok(Response::PaneOpened { pane }) = opened else {
            panic!("no pane: {opened:?}");
        };
        assert_eq!(kept_or_not(&mut events, pane).await, tmux);

        // A temporary directory may be reached through a link: the system
        // names the directory of a process by where it really is.
        let home = server.path("home").canonicalize().unwrap();
        let places = ["first-place", "second-place"];
        for place in places {
            std::fs::create_dir(home.join(place)).unwrap();
        }
        let files_on_host = || {
            let mut found: Vec<PathBuf> = Vec::new();
            let mut open = vec![home.clone()];
            while let Some(directory) = open.pop() {
                for entry in std::fs::read_dir(&directory)
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let path = entry.path();
                    if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                        open.push(path.clone());
                    }
                    found.push(path);
                }
            }
            found.sort();
            found
        };
        let before = files_on_host();

        for place in places {
            // The shell prints the end of the line only when it ran it, not
            // as it echoes what was typed.
            let typed = format!(
                "cd '{}' && echo now-in-$((40 + 2))-{place}\n",
                home.join(place).display()
            );
            let typed = Request::Input {
                pane,
                bytes: typed.into_bytes(),
            };
            assert_eq!(core.request(typed).await, Response::Done);
            printed(&mut events, pane, &format!("now-in-42-{place}")).await;

            // "~/…" where the host reports its home, the path otherwise.
            directory_told(&core, pane, &format!("/{place}")).await;
        }
        // Over the connection the pane made: nobody logged in for it, and
        // asking wrote nothing on the host.
        assert_eq!(server.logins(), 1, "tmux {tmux}");
        assert_eq!(files_on_host(), before, "tmux {tmux}");
        timeout(PATIENCE, core.stop()).await.expect("stops in time");
    }
}
