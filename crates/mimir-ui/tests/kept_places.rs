//! What Mimir keeps on this machine, and what it never keeps
//! (`docs/SPEC.md`, "Offenlegung" and "Terminal-Inhalt steht in keinem
//! Log").
//!
//! The tests put Mimir together as the program does, from the places
//! [`Paths`] works out of the environment, in a fresh directory that stands
//! in for `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`,
//! `XDG_RUNTIME_DIR` and `TMUX_TMPDIR`. Nothing of the user's own files is
//! read or written: the environment of this process is never changed, the
//! places come from a table of the test. Then Mimir does what writes files:
//! panes on this machine without and with tmux, a hook that reports what an
//! agent did, the level of the record, an AI client that lists, reads and
//! writes, the arrangement, the settings, names and folders, and, where
//! `sshd` is installed, a login over the private test server with a
//! passphrase from the vault (as in `tests/askpass_ssh.rs`).
//!
//! Three marks, random for every run, tell what came from where:
//!
//! - the **shown** mark is only ever output of a program in a pane: it is
//!   printed with `printf` and octal escapes, so the text that is typed or
//!   stands in a script is another sequence than what the pane shows;
//! - the **typed** mark only goes into panes as input, from the user and
//!   from an AI client (`write_text`); the terminal echoes it, and it is
//!   terminal content too;
//! - the **recorded** mark is in the command of a tool call that the hook
//!   of an agent reports (`PostToolUse`, Bash): what the record of the
//!   agents keeps at the level "what was done".

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mimir_core::access::{AccessSettings, Carried, Verdict};
use mimir_core::mcp::{Connection, SocketConnection};
use mimir_core::ssh::SshClient;
use mimir_core::store::Store;
use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::control::{
    ClientMessage, HelloKey, Level, Levels, PaneInfo, ReadWhat, ServerMessage, Tool, PROTOCOL,
};
use mimir_proto::ssh::{SshAuth, SshProfile, SshPurpose};
use mimir_proto::{
    Event, PaneId, ReadScope, RecordLevel, RecordScope, Request, Response, SecretSlot, SecretText,
};
use mimir_testkit::tmux::Guard;
use mimir_ui::access::Access;
use mimir_ui::layout::{Kept, Layout, PanelPlace, WindowPlace, VERSION};
use mimir_ui::only_run::OnlyRun;
use mimir_ui::pane_folders::PaneFolders;
use mimir_ui::pane_names::{PaneNames, SessionKey};
use mimir_ui::places::{
    self, is_listed, listen_for_hooks, listen_for_logins, KeptIn, Paths, Running,
};
use mimir_ui::session_list::{self, KeepAt, TakeOver};
use mimir_ui::settings_entries::{self, SettingsEntries};
use mimir_ui::settings_page::{Place, PlaceKind};
use mimir_ui::split::Node;
use mimir_ui::startup::{tmux_socket, Settings};
use mimir_ui::theme::TextSize;
use mimir_ui::workspace::Ask;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(30);
const MASTER: &str = "a master password of the test";
const PASSPHRASE: &str = "the passphrase of the key of the places";
/// The variable that tells this test binary, started by the program in a
/// pane, where its order is.
const ORDER: &str = "MIMIR_TEST_KEPT_ORDER";
/// Ends what a test leaves running, also if the test fails.
const WATCHDOG: &str = "(sleep 600; kill -HUP 0) >/dev/null 2>&1 & ";
/// The tmux session of the local pane that is kept in tmux.
const SESSION: &str = "kept-1";

/// Not a test of its own: the program in the local pane starts this test
/// binary with this test alone, and with [`ORDER`] in its environment, to
/// send one line as `mimir-hook record` would.
#[test]
fn record_client() {
    let Some(order) = std::env::var_os(ORDER) else {
        return;
    };
    let record: Value = serde_json::from_slice(&std::fs::read(order).unwrap()).unwrap();
    let socket = std::env::var_os("MIMIR_HOOK_SOCKET").expect("the pane has the socket");
    let mark = std::env::var("MIMIR_PANE_MARK").expect("the pane has a mark");
    let line = json!({"v": 1, "mark": mark, "record": record});
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    writeln!(stream, "{line}").unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut ack = [0_u8; 1];
    stream.read_exact(&mut ack).unwrap();
}

// ---------------------------------------------------------------------------
// The marks.

struct Marks {
    shown: String,
    typed: String,
    recorded: String,
}

impl Marks {
    fn new() -> Self {
        let random = || Store::new_id().expect("a random id");
        Self {
            shown: format!("MIMIR-SHOWN-{}", random()),
            typed: format!("MIMIR-TYPED-{}", random()),
            recorded: format!("mimir-recorded-{}", random()),
        }
    }

    /// The two marks that are terminal content.
    fn terminal(&self) -> [&str; 2] {
        [&self.shown, &self.typed]
    }
}

/// `printf` with the text as octal escapes, for a shell: what is typed or
/// written down is another sequence of characters than what it prints.
fn print_in_octal(text: &str) -> String {
    let escaped: String = text.bytes().map(|byte| format!("\\{byte:03o}")).collect();
    format!("printf '{escaped}\\n'")
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

// ---------------------------------------------------------------------------
// The machine: a fresh directory for every place of the environment.

struct Machine {
    /// Before the directory: it ends the server whose socket lies there.
    _tmux: Guard,
    /// Removed with the machine.
    _root: tempfile::TempDir,
    /// The environment Mimir sees, instead of the one of this process.
    environment: HashMap<&'static str, String>,
    paths: Paths,
    /// Where the program of the local pane and its orders are: the user's
    /// project, not one of Mimir's places, and not searched.
    work: PathBuf,
    tmux_socket: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a temporary directory");
        let base = std::fs::canonicalize(root.path()).unwrap();
        let mut environment = HashMap::new();
        for (variable, directory) in [
            ("HOME", "home"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_RUNTIME_DIR", "run"),
            ("TMUX_TMPDIR", "tmux"),
        ] {
            let path = base.join(directory);
            std::fs::create_dir(&path).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            environment.insert(variable, path.to_str().unwrap().to_owned());
        }
        let work = base.join("work");
        std::fs::create_dir(&work).unwrap();
        let variable = |name: &str| environment.get(name).cloned();
        let paths = Paths::from_environment(variable);
        let user = std::fs::metadata("/proc/self").unwrap().uid();
        let tmux_socket = tmux_socket(variable, user);
        // tmux makes this directory itself for `-L`; with `-S` it has to
        // be there.
        let tmux_directory = tmux_socket.parent().unwrap();
        std::fs::create_dir(tmux_directory).unwrap();
        std::fs::set_permissions(tmux_directory, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            _tmux: Guard::at(&tmux_socket),
            _root: root,
            environment,
            paths,
            work,
            tmux_socket,
        }
    }

    /// The directories of the environment: all of them are searched.
    fn searched(&self) -> Vec<PathBuf> {
        self.environment.values().map(PathBuf::from).collect()
    }

    /// Every file, socket or other thing that is no directory in the
    /// searched directories, without following a link.
    fn everything(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut waiting = self.searched();
        while let Some(next) = waiting.pop() {
            for entry in std::fs::read_dir(&next).into_iter().flatten().flatten() {
                let path = entry.path();
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => waiting.push(path),
                    _ => found.push(path),
                }
            }
        }
        found.sort();
        found
    }

    /// The program of the local pane: prints the shown mark without
    /// typing it, then sends what the test orders, as a hook would.
    fn program(&self, marks: &Marks) -> PathBuf {
        let work = self.work.to_str().unwrap();
        let test = std::env::current_exe().unwrap();
        let test = test.to_str().unwrap();
        for text in [work, test] {
            assert!(!text.contains('\''), "{text}");
        }
        let print = print_in_octal(&marks.shown);
        let script = format!(
            "(sleep 300; kill $$) &\n\
             {print}\n\
             while :; do\n\
             if [ -f '{work}/order' ]; then\n\
             mv '{work}/order' '{work}/taken'\n\
             {ORDER}='{work}/taken' '{test}' --exact record_client --test-threads=1 >/dev/null 2>&1\n\
             rm -f '{work}/taken'\n\
             fi\n\
             sleep 0.05\n\
             done\n"
        );
        assert!(!script.contains(&marks.shown));
        let program = self.work.join("agent");
        std::fs::write(&program, script).unwrap();
        program
    }

    /// Has the program of the local pane send one line of the record and
    /// waits until it was answered.
    async fn send_record(&self, record: Value) {
        let (order, taken) = (self.work.join("order"), self.work.join("taken"));
        let draft = self.work.join("order.draft");
        let free = || !order.exists() && !taken.exists();
        until("a free place for the order", free).await;
        std::fs::write(&draft, record.to_string()).unwrap();
        std::fs::rename(&draft, &order).unwrap();
        until("the order to be carried out", free).await;
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        if let Some(sockets) = &self.paths.ssh_sockets {
            for socket in std::fs::read_dir(sockets).into_iter().flatten().flatten() {
                let _ = Command::new("ssh")
                    .args(["-F", "/dev/null", "-o"])
                    .arg(format!("ControlPath={}", socket.path().display()))
                    .args(["-O", "exit", "--", "127.0.0.1"])
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < PATIENCE, "waited in vain: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Whether tmux is installed here; where it is not, the part of the test
/// that needs it does not run, which is said as a skip
/// (`mimir_testkit::skip`).
#[track_caller]
fn tmux_is_installed() -> bool {
    mimir_testkit::programs::need("tmux").is_some()
}

// ---------------------------------------------------------------------------
// The SSH server, as in `tests/askpass_ssh.rs`: the system's `sshd`, run as
// this user on 127.0.0.1 with keys made for the test; its user key has a
// passphrase that Mimir gives `ssh` out of the vault.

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
        for (key, secret) in [("host_key", ""), ("user_key", PASSPHRASE)] {
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-C", "test", "-N", secret, "-f"])
                .arg(at(key))
                .status()
                .expect("ssh-keygen runs");
            assert!(made.success());
        }
        std::fs::copy(at("user_key.pub"), at("authorized_keys")).unwrap();
        for private in ["home", "tmux"] {
            std::fs::create_dir(at(private)).unwrap();
            std::fs::set_permissions(at(private), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let user = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout)
            .unwrap()
            .trim()
            .to_owned();
        let d = directory.path().display().to_string();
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
            user,
            sshd,
        })
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    /// The `ssh` of the core, with its sockets where the settings page
    /// says they are.
    fn client(&self, paths: &Paths) -> SshClient {
        SshClient {
            program: "ssh".into(),
            config: Some("/dev/null".into()),
            known_hosts: Some(self.path("known_hosts")),
            agent: false,
            control_directory: paths.ssh_sockets.clone().expect("a place for SSH sockets"),
            own_known_hosts: None,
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
            purpose: Some(SshPurpose::AgentHost),
            ..SshProfile::default()
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // With it goes what its sessions left running in tmux.
        self.sshd.end();
    }
}

// ---------------------------------------------------------------------------
// One run of Mimir that does everything that writes files.

/// What the run left and what it said.
struct Run {
    machine: Machine,
    marks: Marks,
    /// The places the settings page lists for this run.
    places: Vec<Place>,
    /// The row of the settings page that says where the settings are.
    settings_row: Option<PathBuf>,
    /// Every file and socket found while Mimir ran, and after it ended.
    found: Vec<PathBuf>,
    /// Every event of the core, as JSON, but the output of panes: that is
    /// the way of the output to the window.
    events: Vec<String>,
    /// Every answer of the core, as JSON, but those to `ReadPane`: that is
    /// the request for reading what a pane shows.
    answers: Vec<String>,
    /// What the core gave for `ReadPane`, of every pane read.
    read_by_the_core: Vec<String>,
    /// Every message an AI client got, as JSON, with the tool it called;
    /// the welcome under `hello`.
    to_the_client: Vec<(String, String)>,
    /// Whether a pane was kept in tmux on this machine, and whether the
    /// SSH part ran (and with tmux on the host).
    tmux: bool,
    ssh: bool,
    ssh_tmux: bool,
}

/// The core with what it answered.
struct Asking {
    core: Core,
    answers: Arc<Mutex<Vec<String>>>,
}

impl Asking {
    async fn ask(&self, request: Request) -> Response {
        let reading = matches!(request, Request::ReadPane { .. });
        let answer = timeout(PATIENCE, self.core.request(request))
            .await
            .expect("the core answers in time");
        if !reading {
            let text = serde_json::to_string(&answer).unwrap();
            self.answers.lock().unwrap().push(text);
        }
        answer
    }

    async fn done(&self, request: Request) {
        let answer = self.ask(request).await;
        assert_eq!(answer, Response::Done);
    }

    async fn read_screen(&self, pane: PaneId) -> String {
        let read = Request::ReadPane {
            pane,
            scope: ReadScope::All,
            lines: None,
            since: None,
        };
        match self.ask(read).await {
            Response::PaneContent { text, .. } => text,
            other => panic!("pane {pane:?} was not read: {other:?}"),
        }
    }
}

/// All events of the core, as they came.
type Events = Arc<Mutex<Vec<Event>>>;

/// What a pane has printed so far.
fn printed(events: &Events, pane: PaneId) -> Vec<u8> {
    let mut all = Vec::new();
    for event in events.lock().unwrap().iter() {
        if let Event::Output { pane: of, bytes } = event {
            if *of == pane {
                all.extend_from_slice(bytes);
            }
        }
    }
    all
}

async fn until_printed(events: &Events, pane: PaneId, needle: &str) {
    let started = Instant::now();
    while !contains(&printed(events, pane), needle) {
        assert!(
            started.elapsed() < PATIENCE,
            "pane {pane:?} never printed {needle:?}: {:?}",
            String::from_utf8_lossy(&printed(events, pane))
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Waits until the core says whether a pane on a host is kept: then it
/// takes input.
async fn until_kept(events: &Events, pane: PaneId) {
    let started = Instant::now();
    loop {
        {
            let events = events.lock().unwrap();
            for event in events.iter() {
                match event {
                    Event::PaneKept { pane: of, .. } if *of == pane => return,
                    Event::PaneExited { pane: of, exit } if *of == pane => {
                        panic!("pane {pane:?} ended before it stood: {exit:?}")
                    }
                    _ => {}
                }
            }
        }
        assert!(started.elapsed() < PATIENCE, "pane {pane:?} never stood");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The window as the gate of the control interface sees it, played by the
/// test: it carries `read_pane` and `write_text` out with the core as the
/// window does, says yes to every question, and has the local pane alone.
fn window(core: Core, local: PaneId, mut asks: mpsc::Receiver<Ask>) {
    tokio::spawn(async move {
        while let Some(ask) = asks.recv().await {
            match ask {
                Ask::Panes(reply) => {
                    let _ = reply.send(vec![PaneInfo {
                        pane: local.0,
                        title: "agent".into(),
                        host: "this machine".into(),
                        active: true,
                        minimized: false,
                        zoomed: false,
                        name: None,
                        agent: None,
                        tmux: false,
                        folder: None,
                        simple_commands_unasked: false,
                    }]);
                }
                Ask::CarryOut(tool, reply) => {
                    let carried = match tool {
                        Tool::ReadPane { pane, .. } => {
                            let read = Request::ReadPane {
                                pane: PaneId(pane),
                                scope: ReadScope::Screen,
                                lines: None,
                                since: None,
                            };
                            match core.request(read).await {
                                Response::PaneContent {
                                    text,
                                    complete,
                                    marker,
                                    ..
                                } => Carried::Content {
                                    pane,
                                    text,
                                    complete,
                                    marker,
                                    blanked: 0,
                                },
                                other => panic!("the core did not read: {other:?}"),
                            }
                        }
                        Tool::WriteText { pane, text } => {
                            let typed = Request::Input {
                                pane: PaneId(pane),
                                bytes: text.into_bytes(),
                            };
                            assert_eq!(core.request(typed).await, Response::Done);
                            Carried::Done
                        }
                        _ => Carried::Done,
                    };
                    let _ = reply.send(Ok(carried));
                }
                Ask::Confirm {
                    answer, mut shown, ..
                } => {
                    shown.now();
                    let _ = answer.send(true);
                }
                Ask::ConfirmOffer {
                    answer, mut shown, ..
                } => {
                    shown.now();
                    let _ = answer.send(Verdict::Once);
                }
                Ask::ShellWaits { answer, .. } => {
                    let _ = answer.send(None);
                }
                Ask::CursorLine { answer, .. } => {
                    let _ = answer.send(None);
                }
                // Nobody can tell: the gate asks the user, who says yes.
                Ask::BracketedPaste { answer, .. } => {
                    let _ = answer.send(None);
                }
                Ask::AlternateScreen { answer, .. } => {
                    let _ = answer.send(None);
                }
                Ask::OpenIn { reply, .. } => {
                    let _ = reply.send(Err(mimir_core::access::Refusal {
                        code: mimir_proto::control::RefusalCode::Busy,
                        message: "not here".to_owned(),
                    }));
                }
                Ask::WriteAsPaste { reply, .. } => {
                    let _ = reply.send(Err(mimir_core::access::Refusal {
                        code: mimir_proto::control::RefusalCode::Busy,
                        message: "not here".to_owned(),
                    }));
                }
                Ask::Remotes { answer, .. } => {
                    let _ = answer.send(Vec::new());
                }
                // No forward here was opened by a client.
                Ask::ForwardOfAClient { answer, .. } => {
                    let _ = answer.send(false);
                }
                Ask::Withdraw { .. } | Ask::NoMoreThanOnce(_) | Ask::Talked { .. } => {}
            }
        }
    });
}

/// An AI client, as the adapter behind `mimir mcp`: says hello, lists the
/// panes, reads the local pane and writes the typed mark into it. What it
/// is told, with the name of what it called.
async fn client(
    socket: PathBuf,
    key: HelloKey,
    pane: PaneId,
    typed: String,
) -> Vec<(String, String)> {
    tokio::task::spawn_blocking(move || {
        let mut connection = SocketConnection::connect(&socket).expect("the socket is there");
        let mut told = Vec::new();
        let welcome = connection
            .send(&ClientMessage::Hello {
                protocol: PROTOCOL,
                role: "mcp".into(),
                name: "claude-code".into(),
                key: Some(key),
            })
            .expect("a welcome");
        assert!(
            matches!(welcome, ServerMessage::Welcome { .. }),
            "{welcome:?}"
        );
        told.push(("hello".to_owned(), serde_json::to_string(&welcome).unwrap()));
        let calls = [
            ("list_panes", Tool::ListPanes {}),
            (
                "read_pane",
                Tool::ReadPane {
                    pane: pane.0,
                    what: ReadWhat::Screen,
                    lines: None,
                    since: None,
                },
            ),
            (
                "write_text",
                Tool::WriteText {
                    pane: pane.0,
                    text: typed,
                },
            ),
        ];
        for (id, (name, tool)) in calls.into_iter().enumerate() {
            let answer = connection
                .send(&ClientMessage::Call {
                    id: id as u64 + 1,
                    tool,
                })
                .expect("an answer");
            told.push((name.to_owned(), serde_json::to_string(&answer).unwrap()));
        }
        told
    })
    .await
    .unwrap()
}

async fn run_everything() -> Run {
    let machine = Machine::new();
    let marks = Marks::new();
    let paths = machine.paths.clone();
    let data = paths.data.clone().expect("a data directory");
    let audit = paths.audit.clone().expect("a place for the audit log");
    let program = PathBuf::from(env!("CARGO_BIN_EXE_mimir"));
    // The lock of the run, before anything of the window is read.
    let only = OnlyRun::start(&paths, Duration::ZERO);
    assert!(only.keeps_the_window(), "nobody else runs in this place");

    // The sockets and logs, as the program starts them.
    let hooks = listen_for_hooks(paths.hook_socket.as_ref().unwrap(), &audit)
        .expect("the socket of the hooks is bound");
    let askpass = listen_for_logins(paths.askpass_socket.as_ref().unwrap(), &audit, &program)
        .expect("the socket of the password helper is bound");
    let (asks, window_asks) = mpsc::channel(32);
    let access = Access::start(asks, &audit, paths.control_socket.as_ref().unwrap())
        .expect("the control socket is bound");
    access
        .gate
        .use_store(Arc::new(Store::open(&data).unwrap()), data.clone());

    let server = Server::start();
    let tmux = tmux_is_installed();
    let (core, mut core_events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.clone()),
        home: Some(PathBuf::from(&machine.environment["HOME"])),
        vault: paths.vault.clone(),
        record: paths.record.clone(),
        go_profiles: paths.old_profiles.clone(),
        hooks: Some(hooks),
        askpass: Some(askpass),
        ssh: server.as_ref().map(|server| server.client(&paths)),
        last_ways: paths.last_ways.clone(),
        tmux: TmuxServer {
            socket: TmuxSocket::Path(machine.tmux_socket.clone()),
            ..TmuxServer::default()
        },
        ..CoreOptions::default()
    });
    let events = Events::default();
    {
        let events = Arc::clone(&events);
        tokio::spawn(async move {
            while let Some(event) = core_events.recv().await {
                events.lock().unwrap().push(event);
            }
        });
    }
    let answers = Arc::new(Mutex::new(Vec::new()));
    let core = Asking {
        core,
        answers: Arc::clone(&answers),
    };
    let mut read_by_the_core = Vec::new();

    // The level of the record for this machine, as the user sets it.
    core.ask(Request::SetLocalRecordLevel {
        level: RecordLevel::Actions,
    })
    .await;

    // A pane on this machine whose program prints the shown mark and then
    // acts as an agent whose hooks report.
    let agent = machine.program(&marks);
    let opened = core
        .ask(Request::OpenPane {
            command: Some(vec!["/bin/sh".into(), agent.to_str().unwrap().to_owned()]),
            directory: Some(machine.work.to_str().unwrap().to_owned()),
            session: None,
            columns: 100,
            rows: 30,
        })
        .await;
    let Response::PaneOpened { pane: local } = opened else {
        panic!("no local pane: {opened:?}");
    };
    until_printed(&events, local, &marks.shown).await;
    // The user types into it.
    core.done(Request::Input {
        pane: local,
        bytes: format!(": {}\n", marks.typed).into_bytes(),
    })
    .await;
    until_printed(&events, local, &marks.typed).await;
    // The hook of the agent reports a command it ran.
    machine
        .send_record(json!({
            "event": "PostToolUse",
            "tool_name": "Bash",
            "subject": format!("ls {}", marks.recorded),
            "duration_ms": 5,
        }))
        .await;
    let started = Instant::now();
    loop {
        let asked = Request::ReadRecord {
            scope: RecordScope::Pane { pane: local },
            most: 100,
            for_client: false,
        };
        match core.ask(asked).await {
            Response::Record { entries, .. } if !entries.is_empty() => break,
            Response::Record { .. } => {}
            other => panic!("no record: {other:?}"),
        }
        assert!(started.elapsed() < PATIENCE, "nothing was recorded");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // A pane on this machine in a session of Mimir's tmux.
    if tmux {
        let opened = core
            .ask(Request::OpenPane {
                command: Some(vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    format!("{WATCHDOG}{}; exec cat", print_in_octal(&marks.shown)),
                ]),
                directory: None,
                session: Some(SESSION.to_owned()),
                columns: 100,
                rows: 30,
            })
            .await;
        let Response::PaneOpened { pane } = opened else {
            panic!("no pane in tmux: {opened:?}");
        };
        until_printed(&events, pane, &marks.shown).await;
        core.done(Request::Input {
            pane,
            bytes: format!("{}\n", marks.typed).into_bytes(),
        })
        .await;
        until_printed(&events, pane, &marks.typed).await;
        read_by_the_core.push(core.read_screen(pane).await);
    }

    // An AI client lists, reads and writes.
    window(core.core.clone(), local, window_asks);
    access.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    let made = access
        .gate
        .make_client_unticketed("claude-code", Level::Run)
        .expect("a client");
    let to_the_client = client(
        paths.control_socket.clone().unwrap(),
        made.key.for_hello(),
        local,
        marks.typed.clone(),
    )
    .await;
    read_by_the_core.push(core.read_screen(local).await);

    // A pane on an SSH host that logs in with a passphrase from the vault.
    let ssh_tmux = server.is_some() && tmux;
    if let Some(server) = &server {
        core.done(Request::SetUpVault {
            master: SecretText::new(MASTER.to_owned()),
        })
        .await;
        let saved = core
            .ask(Request::SaveProfile {
                profile: Box::new(server.profile(ssh_tmux)),
            })
            .await;
        let Response::ProfileSaved { profile } = saved else {
            panic!("not saved: {saved:?}");
        };
        core.done(Request::StoreSecret {
            profile: profile.id.clone(),
            slot: SecretSlot::Login,
            secret: SecretText::new(PASSPHRASE.to_owned()),
        })
        .await;
        let opened = core
            .ask(Request::OpenSshPane {
                profile: profile.id.clone(),
                session: None,
                columns: 100,
                rows: 30,
                for_client: false,
                isolated: false,
            })
            .await;
        let Response::PaneOpened { pane } = opened else {
            panic!("no pane on the host: {opened:?}");
        };
        until_kept(&events, pane).await;
        core.done(Request::Input {
            pane,
            bytes: format!(": {}; {}\n", marks.typed, print_in_octal(&marks.shown)).into_bytes(),
        })
        .await;
        until_printed(&events, pane, &marks.shown).await;
        read_by_the_core.push(core.read_screen(pane).await);
        // What the window asks about the panes now and then.
        core.ask(Request::Agents {}).await;
        core.ask(Request::ListHostSessions {}).await;
    }
    core.ask(Request::ListSessions {}).await;

    // What the window writes: the arrangement, the settings, a name and a
    // folder, with the functions the window writes them with. The
    // arrangement and the settings are first written the old way, into
    // `layout.json` and `settings.json`, and then taken over as the program
    // does at its start: into entries and the geometry file, with the old
    // files renamed beside them.
    let layout = Kept {
        layout: Some(Layout {
            version: VERSION,
            tree: Some(Node::Pane(SESSION.to_owned())),
            minimized: Vec::new(),
            isolated: Vec::new(),
            sidebar_width: 240.,
            sidebar_shown: true,
            directories: Default::default(),
        }),
        window: WindowPlace::default(),
        panel: PanelPlace::default(),
    };
    layout
        .save(paths.layout.as_ref().unwrap())
        .expect("the layout is written");
    Settings::save_text_size(paths.settings.as_ref().unwrap(), TextSize::default())
        .expect("the settings are written");
    let store = Arc::new(Store::open(&data).unwrap());
    let kept_settings = SettingsEntries::new(Arc::clone(&store));
    let taken = settings_entries::take_over(paths.settings.as_ref().unwrap(), &kept_settings);
    assert!(
        matches!(taken, TakeOver::Done { .. }),
        "the settings are taken over: {taken:?}"
    );
    kept_settings
        .fill_missing()
        .expect("every setting has an entry");
    let place = mimir_core::data_place::DataPlace::of_program(Some(data.as_path()));
    let hosts: HashMap<String, String> = mimir_core::remembered_host_sessions(&place)
        .into_iter()
        .map(|remembered| (remembered.session, remembered.profile))
        .collect();
    let geometry = paths.geometry.clone().expect("a place for the geometry");
    let taken = session_list::take_over(paths.layout.as_ref().unwrap(), &geometry, &store, &hosts);
    assert!(
        matches!(taken, TakeOver::Done { .. }),
        "the arrangement is taken over: {taken:?}"
    );
    // And written again, as the window does while it runs.
    let hosts_now = hosts.clone();
    KeepAt::Entries {
        geometry,
        store: Arc::clone(&store),
        hosts: Arc::new(move || hosts_now.clone()),
    }
    .save(&layout)
    .expect("the arrangement is kept");
    kept_settings
        .save_text_size(TextSize::default())
        .expect("the text size is kept");
    let key = SessionKey::local(SESSION);
    PaneNames::new(Store::open(&data).unwrap())
        .put(&key, "builds")
        .expect("the name is kept");
    let folders = PaneFolders::new(Store::open(&data).unwrap());
    let folder = folders.create("agents").expect("the folder is kept");
    folders
        .put_member(&key, &folder.id)
        .expect("the pane is put into the folder");

    // Everything there is while Mimir runs: the sockets are there now.
    let mut found = machine.everything();

    let running = Running {
        access: true,
        hooks: true,
        askpass: true,
        tmux_socket: tmux.then(|| machine.tmux_socket.clone()),
        // Both takeovers above were done.
        sessions: KeptIn::Entries,
        settings: KeptIn::Entries,
    };
    let places = places::places(&paths, &running);
    let settings_row = places::settings_row(&paths, &running);

    timeout(PATIENCE, core.core.stop())
        .await
        .expect("the core stops in time");
    access.close().await;
    // What the end left.
    for path in machine.everything() {
        if !found.contains(&path) {
            found.push(path);
        }
    }

    let events = events
        .lock()
        .unwrap()
        .iter()
        .filter(|event| !matches!(event, Event::Output { .. }))
        .map(|event| serde_json::to_string(event).unwrap())
        .collect();
    let answers = answers.lock().unwrap().clone();
    let ssh = server.is_some();
    drop(server);
    Run {
        machine,
        marks,
        places,
        settings_row,
        found,
        events,
        answers,
        read_by_the_core,
        to_the_client,
        tmux,
        ssh,
        ssh_tmux,
    }
}

// ---------------------------------------------------------------------------
// The tests.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_terminal_content_is_in_any_file_or_message_mimir_writes() {
    let run = run_everything().await;
    let marks = &run.marks;
    let record = run.machine.paths.record.clone().unwrap();

    // The marks were in the panes: reading a pane is the one way to get
    // them, for the core and for an AI client.
    for read in &run.read_by_the_core {
        assert!(read.contains(&marks.shown), "{read}");
    }
    let (_, read_pane) = run
        .to_the_client
        .iter()
        .find(|(tool, _)| tool == "read_pane")
        .expect("the client read the pane");
    assert!(read_pane.contains(&marks.shown), "{read_pane}");

    // No file has what a pane showed or what was typed into one. The
    // command an agent's hook reported is in the record of the agents and
    // nowhere else.
    let mut recorded_in = Vec::new();
    for path in &run.found {
        let Ok(kind) = std::fs::symlink_metadata(path) else {
            continue;
        };
        if !kind.file_type().is_file() {
            continue;
        }
        let content = std::fs::read(path).unwrap_or_default();
        for mark in marks.terminal() {
            assert!(
                !contains(&content, mark),
                "terminal content in {}",
                path.display()
            );
        }
        if contains(&content, &marks.recorded) {
            assert!(
                path.starts_with(&record),
                "the command of a tool call outside the record: {}",
                path.display()
            );
            recorded_in.push(path.clone());
        }
    }
    assert!(
        !recorded_in.is_empty(),
        "the record holds the command the hook reported"
    );

    // No event of the core but the output of a pane carries what a pane
    // showed or what was typed; no answer of the core but the one to
    // reading a pane; no message to an AI client but the answer to
    // `read_pane`.
    for event in &run.events {
        for mark in marks.terminal() {
            assert!(
                !event.contains(mark),
                "terminal content in an event: {event}"
            );
        }
    }
    for answer in &run.answers {
        for mark in marks.terminal() {
            assert!(
                !answer.contains(mark),
                "terminal content in an answer: {answer}"
            );
        }
    }
    for (tool, message) in &run.to_the_client {
        if tool == "read_pane" {
            continue;
        }
        for mark in marks.terminal() {
            assert!(
                !message.contains(mark),
                "terminal content in the answer to {tool}: {message}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_file_and_socket_mimir_makes_is_on_the_settings_page() {
    let run = run_everything().await;
    let paths = &run.machine.paths;

    let unlisted: Vec<String> = run
        .found
        .iter()
        .filter(|path| !is_listed(run.settings_row.as_deref(), &run.places, path))
        .map(|path| path.display().to_string())
        .collect();
    assert!(
        unlisted.is_empty(),
        "Mimir made these, and the settings page does not list them: {unlisted:#?}"
    );

    // The run made something at every place it had to: the list is not
    // complete by having nothing to hold.
    let mut wanted = vec![
        PlaceKind::Layout,
        PlaceKind::OpenSessions,
        PlaceKind::Settings,
        PlaceKind::TakenOver,
        PlaceKind::PaneNames,
        PlaceKind::Folders,
        PlaceKind::PaneFolders,
        PlaceKind::PaneNumbers,
        PlaceKind::Device,
        PlaceKind::RunLock,
        PlaceKind::RecordLevel,
        PlaceKind::Record,
        PlaceKind::AuditLog,
        PlaceKind::HookLog,
        PlaceKind::HookSocket,
        PlaceKind::AskpassSocket,
        PlaceKind::ControlSocket,
    ];
    if run.tmux {
        wanted.push(PlaceKind::TmuxSocket);
    }
    if run.ssh {
        wanted.extend([
            PlaceKind::Profiles,
            PlaceKind::LastWays,
            PlaceKind::Vault,
            PlaceKind::VaultMarker,
            PlaceKind::LoginLog,
            PlaceKind::SshSockets,
        ]);
    }
    if run.ssh_tmux {
        wanted.push(PlaceKind::HostSessions);
    }
    for kind in wanted {
        let holding = run
            .places
            .iter()
            .filter(|place| place.kind == kind)
            .any(|place| run.found.iter().any(|path| place.holds(path)));
        assert!(holding, "nothing was made at the place {kind:?}");
    }

    // After the takeover the window keeps its geometry in the file of this
    // device, and the settings page says so.
    let geometry = paths.geometry.clone().expect("a place for the geometry");
    assert!(run.found.contains(&geometry), "the geometry was written");
    assert!(run
        .places
        .iter()
        .any(|place| place.kind == PlaceKind::Layout && place.path == geometry));
    // The settings are entries: the row of the settings page names their
    // directory, and the settings file of before is gone.
    let data = paths.data.clone().expect("a data directory");
    assert_eq!(
        run.settings_row.as_deref(),
        Some(data.join(settings_entries::KIND).as_path())
    );
    // Both files of before were taken over: they are no longer where they
    // were, each is listed by its new name, and none is listed as a file
    // that was not taken over.
    for old in [&paths.layout, &paths.settings] {
        let old = old.clone().expect("a place for a file of before");
        assert!(
            !run.found.contains(&old),
            "{} is still there",
            old.display()
        );
        let taken = session_list::taken_over_files(&old);
        assert_eq!(taken.len(), 1, "{} was taken over once", old.display());
        assert!(run
            .places
            .iter()
            .any(|place| place.kind == PlaceKind::TakenOver && place.path == taken[0]));
    }
    assert!(!run
        .places
        .iter()
        .any(|place| place.kind == PlaceKind::NotTakenOver));
}

#[test]
fn a_place_holds_what_its_kind_reaches_and_nothing_beside() {
    let place = |kind: PlaceKind, path: &str| Place {
        kind,
        path: PathBuf::from(path),
    };
    // A file, with what Mimir writes beside it.
    let layout = place(PlaceKind::Layout, "/s/mimir-rs/layout.json");
    assert!(layout.holds(Path::new("/s/mimir-rs/layout.json")));
    assert!(layout.holds(Path::new("/s/mimir-rs/layout.json.new")));
    assert!(!layout.holds(Path::new("/s/mimir-rs/layout.jsonx")));
    assert!(!layout.holds(Path::new("/s/mimir-rs/other.json")));
    assert!(!layout.holds(Path::new("/s/mimir-rs/layout.json/inside")));
    // The files directly in a directory, not deeper.
    let audit = place(PlaceKind::AuditLog, "/s/mimir-rs/audit");
    assert!(audit.holds(Path::new("/s/mimir-rs/audit/audit.log")));
    assert!(!audit.holds(Path::new("/s/mimir-rs/audit/hooks/audit.log")));
    assert!(!audit.holds(Path::new("/s/mimir-rs/audit")));
    // Everything below a directory.
    let record = place(PlaceKind::Record, "/d/mimir-rs-record");
    assert!(record.holds(Path::new("/d/mimir-rs-record/local/pane-1.jsonl")));
    assert!(!record.holds(Path::new("/d/mimir-rs-record")));
    assert!(!record.holds(Path::new("/d/mimir-rs-records/x")));
    // A pattern for the files of one directory.
    let hosts = place(PlaceKind::HostHookSockets, "/r/mimir-rs/hook-*.sock");
    assert!(hosts.holds(Path::new("/r/mimir-rs/hook-0a1b2c3d-4e5f.sock")));
    assert!(!hosts.holds(Path::new("/r/mimir-rs/hook.sock")));
    assert!(!hosts.holds(Path::new("/r/mimir-rs/ssh/hook-0a-1b.sock")));
    assert!(!hosts.holds(Path::new("/r/mimir-rs/hook-.sock")));
    // The places of what the window keeps itself: a directory of entries
    // holds its entries and nothing deeper; a file of before, taken over or
    // not, is a file.
    let sessions = place(PlaceKind::OpenSessions, "/d/mimir-rs/open_session");
    assert!(sessions.holds(Path::new("/d/mimir-rs/open_session/ab.json")));
    assert!(!sessions.holds(Path::new("/d/mimir-rs/open_session/x/ab.json")));
    assert!(!sessions.holds(Path::new("/d/mimir-rs/open_sessions/ab.json")));
    let settings = place(PlaceKind::Settings, "/d/mimir-rs/setting");
    assert!(settings.holds(Path::new("/d/mimir-rs/setting/ab.json")));
    assert!(!settings.holds(Path::new("/d/mimir-rs/ssh_profile/ab.json")));
    let taken = place(PlaceKind::TakenOver, "/s/mimir-rs/layout.json.taken-over");
    assert!(taken.holds(Path::new("/s/mimir-rs/layout.json.taken-over")));
    assert!(!taken.holds(Path::new("/s/mimir-rs/layout.json")));
    assert!(!taken.holds(Path::new("/s/mimir-rs/geometry.json")));
    let left = place(PlaceKind::NotTakenOver, "/c/mimir-rs/settings.json");
    assert!(left.holds(Path::new("/c/mimir-rs/settings.json")));
    assert!(!left.holds(Path::new("/c/mimir-rs/other.json")));
    // Mimir's SSH keys: their entries, and everything below the short-lived
    // directory of a login with one of them.
    let keys = place(PlaceKind::SshKeys, "/d/mimir-rs/ssh_key");
    assert!(keys.holds(Path::new("/d/mimir-rs/ssh_key/ab.json")));
    assert!(!keys.holds(Path::new("/d/mimir-rs/ssh_key/x/ab.json")));
    let logins = place(PlaceKind::SshKeyLogins, "/r/mimir-rs/ssh-keys");
    assert!(logins.holds(Path::new("/r/mimir-rs/ssh-keys/0a1b/agent.sock")));
    assert!(!logins.holds(Path::new("/r/mimir-rs/ssh/agent.sock")));
    // The kinds say what they reach; every kind has a reach. Four came
    // with the known hosts and the SSH keys of 22 December 2026, one with
    // the marker that a vault existed (finding H5 of the third review), one
    // with the entries that wait for a confirmation (finding N6 of the
    // fourth), one with the kept switches of panes and one with their
    // highest levels (owner's decision D7). One came with the installation
    // per user of 23 December 2026, and one with the lock of a run
    // (finding S1). Two came with the sets of approvals: the sets, and which
    // are on in a pane. One came with finding R6 of the seventh review: the
    // note of an end that was missed, since 26 December 2026 the marks of
    // the runs in its place. One came with finding R3: which
    // entries the user wrote or confirmed without a vault. One came with
    // finding C6 of the review of it: the marker of what was taken over
    // once. Two came with the user's own bar lists of the checking hook: the
    // lists, and that the hook of this machine goes by one. One came on 27
    // December 2026: what the user restricted and the vault cannot keep. And
    // two with the keys per AI client: the clients the user made, and the
    // files with their keys.
    // One came with the port of the audit of the vault: the note that seals
    // were made for it.
    // Two came with the core's own log: the log, and how much of it is
    // missing.
    // And two with the settings presets: the user's own, and which one was
    // chosen last.
    // One came on 29 December 2026: how the hooks last stood on each SSH
    // host, which Mimir had kept without saying so.
    // And one on 30 December 2026 for the same reason: what the limits of
    // the record left out.
    // And the reports of Mimir's own errors, on the same day.
    // One came on 31 December 2026: which levels the switch "AI may work"
    // has to take on this machine again (finding L4 of the review of
    // `d5067bfd..52146341`).
    assert_eq!(PlaceKind::ALL.len(), 61);
    let keys = place(PlaceKind::AiClientKeys, "/c/mimir-rs/client-keys");
    assert!(keys.holds(Path::new("/c/mimir-rs/client-keys/ab.key")));
    let clients = place(PlaceKind::AiClients, "/d/mimir-rs/ai_client");
    assert!(clients.holds(Path::new("/d/mimir-rs/ai_client/ab.json")));
    let sealed = place(PlaceKind::SealsMade, "/d/mimir-rs/seals-made");
    assert!(sealed.holds(Path::new("/d/mimir-rs/seals-made")));
    assert!(!sealed.holds(Path::new("/d/mimir-rs/vault-ended")));
    let core = place(PlaceKind::CoreLog, "/s/mimir-rs/audit/core");
    assert!(core.holds(Path::new("/s/mimir-rs/audit/core/audit.log")));
    assert!(!audit.holds(Path::new("/s/mimir-rs/audit/core/audit.log")));
    let missing = place(PlaceKind::CoreUnwritten, "/s/mimir-rs/audit/core-unwritten");
    assert!(missing.holds(Path::new("/s/mimir-rs/audit/core-unwritten")));
    let limits = place(PlaceKind::LimitsBeside, "/d/mimir-rs/limits_beside_vault");
    assert!(limits.holds(Path::new("/d/mimir-rs/limits_beside_vault/ab.json")));
    assert!(!limits.holds(Path::new("/d/mimir-rs/pane_level/ab.json")));
    let marks = place(PlaceKind::RunMarks, "/s/mimir-rs/runs");
    assert!(marks.holds(Path::new("/s/mimir-rs/runs/ab.json")));
    let reports = place(PlaceKind::CrashReports, "/s/mimir-rs/crash-reports");
    assert!(reports.holds(Path::new("/s/mimir-rs/crash-reports/ab.txt")));
    let mode = place(PlaceKind::LocalHookMode, "/d/mimir-rs/local_hook_mode");
    assert!(mode.holds(Path::new("/d/mimir-rs/local_hook_mode/ab.json")));
    let bars = place(PlaceKind::BarLists, "/d/mimir-rs/bar_set");
    assert!(bars.holds(Path::new("/d/mimir-rs/bar_set/ab.json")));
    let sets = place(PlaceKind::ApprovalSets, "/d/mimir-rs/approval_set");
    assert!(sets.holds(Path::new("/d/mimir-rs/approval_set/ab.json")));
    let chosen = place(PlaceKind::PaneSets, "/d/mimir-rs/pane_sets");
    assert!(chosen.holds(Path::new("/d/mimir-rs/pane_sets/ab.json")));
    assert!(!chosen.holds(Path::new("/d/mimir-rs/pane_switch/ab.json")));
    let levels = place(PlaceKind::PaneLevels, "/d/mimir-rs/pane_level");
    assert!(levels.holds(Path::new("/d/mimir-rs/pane_level/ab.json")));
    assert!(!levels.holds(Path::new("/d/mimir-rs/pane_switch/ab.json")));
    let switches = place(PlaceKind::PaneSwitches, "/d/mimir-rs/pane_switch");
    assert!(switches.holds(Path::new("/d/mimir-rs/pane_switch/ab.json")));
    assert!(!switches.holds(Path::new("/d/mimir-rs/pane_name/ab.json")));
    // What the installer keeps: the manifest and the version before.
    let installation = place(PlaceKind::Installation, "/d/mimir-rs-install");
    assert!(installation.holds(Path::new("/d/mimir-rs-install/manifest.json")));
    assert!(installation.holds(Path::new("/d/mimir-rs-install/previous/content/ab")));
    assert!(!installation.holds(Path::new("/d/mimir-rs/manifest.json")));
}

#[test]
fn the_places_come_from_the_environment_and_the_data_directory_is_no_place_of_its_own() {
    let environment: HashMap<&str, &str> =
        [("HOME", "/home/u"), ("XDG_RUNTIME_DIR", "/run/user/1000")]
            .into_iter()
            .collect();
    let variable = |name: &str| environment.get(name).map(|value| (*value).to_owned());
    let paths = Paths::from_environment(variable);
    assert_eq!(
        paths.data.as_deref(),
        Some(Path::new("/home/u/.local/share/mimir-rs"))
    );
    assert_eq!(
        paths.audit.as_deref(),
        Some(Path::new("/home/u/.local/state/mimir-rs/audit"))
    );
    assert_eq!(
        paths.ssh_sockets.as_deref(),
        Some(Path::new("/run/user/1000/mimir-rs/ssh"))
    );
    let running = Running {
        access: true,
        hooks: true,
        askpass: true,
        tmux_socket: None,
        sessions: KeptIn::Entries,
        settings: KeptIn::Entries,
    };
    let places = places::places(&paths, &running);
    // The geometry of this device beside the arrangement of before, the
    // list of sessions and the settings as entries.
    assert_eq!(
        paths.geometry.as_deref(),
        Some(Path::new("/home/u/.local/state/mimir-rs/geometry.json"))
    );
    assert!(is_listed(
        None,
        &places,
        Path::new("/home/u/.local/state/mimir-rs/geometry.json")
    ));
    assert!(is_listed(
        None,
        &places,
        Path::new("/home/u/.local/share/mimir-rs/open_session/ab.json")
    ));
    assert!(is_listed(
        None,
        &places,
        Path::new("/home/u/.local/share/mimir-rs/setting/ab.json")
    ));
    assert_eq!(
        places::settings_row(&paths, &running).as_deref(),
        Some(Path::new("/home/u/.local/share/mimir-rs/setting"))
    );
    // The files of before are not there, so they are not listed.
    assert!(!is_listed(
        None,
        &places,
        Path::new("/home/u/.local/state/mimir-rs/layout.json")
    ));
    assert!(!is_listed(
        None,
        &places,
        Path::new("/home/u/.config/mimir-rs/settings.json")
    ));
    // A file nobody listed in the directory of the entries is not covered
    // by any place: every kind of entry has its own.
    assert!(!is_listed(
        None,
        &places,
        Path::new("/home/u/.local/share/mimir-rs/something_new/1.json")
    ));
    assert!(is_listed(
        None,
        &places,
        Path::new("/home/u/.local/share/mimir-rs/ssh_profile/ab.json")
    ));
    assert!(is_listed(
        None,
        &places,
        Path::new("/home/u/.local/share/mimir-rs/device")
    ));
    // The installation of this user is listed, and is no part of the data.
    assert_eq!(
        paths.installation.as_deref(),
        Some(Path::new("/home/u/.local/share/mimir-rs-install"))
    );
    assert!(is_listed(
        None,
        &places,
        Path::new("/home/u/.local/share/mimir-rs-install/manifest.json")
    ));
    // Without the services of a run, their places are not listed.
    let quiet = places::places(&paths, &Running::default());
    assert!(!quiet
        .iter()
        .any(|place| matches!(place.kind, PlaceKind::ControlSocket | PlaceKind::HookLog)));
}

/// The run above sets up no hooks on a host, so it never saw that Mimir
/// keeps an entry about them: the page did not list it.
///
/// Fails if the place goes from `places`, or if the core gives the kind
/// another name than the one the page looks under.
#[test]
fn what_is_kept_about_the_hooks_on_a_host_is_listed() {
    let core = include_str!("../../mimir-core/src/ssh/standing.rs");
    assert!(core.contains("pub const SEEN_KIND: &str = \"host_hooks_seen\";"));
    let paths = Paths::from_environment(|name| (name == "HOME").then(|| "/home/u".to_owned()));
    // Also in a run without hooks: the entry of an earlier one is still there.
    let places = places::places(&paths, &Running::default());
    let entry = Path::new("/home/u/.local/share/mimir-rs/host_hooks_seen/ab.json");
    let holding: Vec<PlaceKind> = places
        .iter()
        .filter(|place| place.holds(entry))
        .map(|place| place.kind)
        .collect();
    assert_eq!(holding, [PlaceKind::HostHooksSeen]);
}

/// The file with what the limits of the record left out lies beside the
/// directory of the record, and is written only once something was left out:
/// the run above never saw it, and the page did not list it.
///
/// Fails if the place goes from `places`, or if the core keeps the file
/// somewhere else than where the page looks.
#[test]
fn what_the_limits_of_the_record_left_out_is_listed() {
    let paths = Paths::from_environment(|name| (name == "HOME").then(|| "/home/u".to_owned()));
    let places = places::places(&paths, &Running::default());
    let record = paths.record.as_deref().expect("a place for the record");
    let file = mimir_core::record::kept_notes::place(record);
    assert_eq!(
        file,
        Path::new("/home/u/.local/share/mimir-rs-record.limits.json")
    );
    // And the name it is written under first.
    let beside = Path::new("/home/u/.local/share/mimir-rs-record.limits.json.1a2b");
    for path in [file.as_path(), beside] {
        let holding: Vec<PlaceKind> = places
            .iter()
            .filter(|place| place.holds(path))
            .map(|place| place.kind)
            .collect();
        assert_eq!(holding, [PlaceKind::RecordLimits], "{}", path.display());
    }
}

#[test]
fn the_files_of_before_are_listed_as_this_run_uses_them() {
    let root = tempfile::tempdir().expect("a temporary directory");
    let base = root.path().to_str().unwrap().to_owned();
    let variable = |name: &str| (name == "HOME").then(|| base.clone());
    let paths = Paths::from_environment(variable);
    let (layout, settings, geometry, data) = (
        paths.layout.clone().unwrap(),
        paths.settings.clone().unwrap(),
        paths.geometry.clone().unwrap(),
        paths.data.clone().unwrap(),
    );
    for file in [&layout, &settings] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"{}").unwrap();
    }
    fn kinds_at(places: &[Place], path: &Path) -> Vec<PlaceKind> {
        places
            .iter()
            .filter(|place| place.path == path)
            .map(|place| place.kind)
            .collect()
    }

    // A run whose takeovers failed uses the files of before: the
    // arrangement is the place of the window, the settings file is the row.
    let old = Running {
        sessions: KeptIn::OldFile,
        settings: KeptIn::OldFile,
        ..Running::default()
    };
    let places = places::places(&paths, &old);
    assert_eq!(kinds_at(&places, &layout), vec![PlaceKind::Layout]);
    assert!(kinds_at(&places, &settings).is_empty());
    assert_eq!(places::settings_row(&paths, &old), Some(settings.clone()));
    assert!(!places.iter().any(|place| matches!(
        place.kind,
        PlaceKind::OpenSessions | PlaceKind::Settings | PlaceKind::NotTakenOver
    )));

    // A run that keeps entries, while the files of before are still there
    // (damaged, or of another version): they are listed as not taken over,
    // and nothing else of the run points at them.
    let entries = Running {
        sessions: KeptIn::Entries,
        settings: KeptIn::Entries,
        ..Running::default()
    };
    let places = places::places(&paths, &entries);
    assert_eq!(kinds_at(&places, &layout), vec![PlaceKind::NotTakenOver]);
    assert_eq!(kinds_at(&places, &settings), vec![PlaceKind::NotTakenOver]);
    assert_eq!(kinds_at(&places, &geometry), vec![PlaceKind::Layout]);
    assert_eq!(
        places::settings_row(&paths, &entries),
        Some(data.join(settings_entries::KIND))
    );

    // Once taken over, each is listed by its new name while it is there,
    // and the old name no more.
    let mut taken = Vec::new();
    for file in [&layout, &settings] {
        let mut name = file.as_os_str().to_owned();
        name.push(".taken-over");
        let name = PathBuf::from(name);
        std::fs::rename(file, &name).unwrap();
        taken.push(name);
    }
    let places = places::places(&paths, &entries);
    for name in &taken {
        assert_eq!(kinds_at(&places, name), vec![PlaceKind::TakenOver]);
    }
    assert!(!places
        .iter()
        .any(|place| place.kind == PlaceKind::NotTakenOver));
    for name in &taken {
        std::fs::remove_file(name).unwrap();
    }
    assert!(!places::places(&paths, &entries)
        .iter()
        .any(|place| place.kind == PlaceKind::TakenOver));
}
