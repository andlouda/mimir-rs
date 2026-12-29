// The made-up host and the helpers of the tests of the earlier sessions
// (`tests/past_sessions.rs`, `tests/earlier_sessions_clients.rs` and the
// others that name it), taken in with `include!`: each of them is a
// program of its own.

use std::collections::VecDeque;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::host::{
    Answer, Capabilities, FileBelow, FileInfo, HomePath, Host, HostError, LocalHost, Session,
    SessionSpec,
};
use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::{
    ErrorCode, PaneId, PastSession, ReadScope, Request, Response, Said, MAX_PAST_PROMPT_CHARS,
};
use tokio::sync::oneshot;
use tokio::time::timeout;

/// A process of the test that ends by itself if the test does not end it.
const WATCHDOG: &str = "(sleep 120; kill $$) & ";
const PATIENCE: Duration = Duration::from_secs(30);

const ID: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10";
const OLDER: &str = "11111111-2222-4333-8444-555555555555";
const PROJECT: &str = "-home-u-proj";

/// This machine for the files and the programs, and a script for what a
/// test cannot have for real: a shell that waits or does not, an agent in
/// a pane, a directory `/home/u/proj`.
struct Scripted {
    machine: LocalHost,
    /// What the host says when asked whether the shell of a pane waits.
    shell_waits: Mutex<Result<Option<bool>, ()>>,
    /// Directories that are gone.
    gone: Mutex<Vec<String>>,
    /// What `ps` would print.
    processes: Mutex<String>,
    /// The sessions its tmux has.
    running: Mutex<Vec<String>>,
    /// What the host says the next times it is asked whether the shell
    /// waits, before it says `shell_waits` again.
    shell_next: Mutex<VecDeque<Option<bool>>>,
    /// How long reading the end of a file takes.
    read_takes: Mutex<Duration>,
    /// The next reading of the end of a file says that it has begun and
    /// waits for the test's word ([`Scripted::hold_next_read`]).
    read_held: Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
    /// How often the host was asked for its sessions, for the end of a
    /// file, or whether a shell waits: everything the earlier sessions ask
    /// of a host.
    asked: std::sync::atomic::AtomicUsize,
}

impl Scripted {
    fn at(home: &Path) -> Arc<Self> {
        let tmux = TmuxServer {
            program: "tmux".into(),
            socket: TmuxSocket::Name("mimir-test-never-started".to_owned()),
        };
        let machine = LocalHost::new("/bin/sh".into(), tmux, Vec::new()).home(home.to_owned());
        Arc::new(Self {
            machine,
            shell_waits: Mutex::new(Ok(Some(true))),
            gone: Mutex::new(Vec::new()),
            processes: Mutex::new("40 1 -bash\n".to_owned()),
            running: Mutex::new(Vec::new()),
            shell_next: Mutex::new(VecDeque::new()),
            read_takes: Mutex::new(Duration::ZERO),
            read_held: Mutex::new(None),
            asked: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    /// Holds the next reading of the end of a file: the first of the two
    /// ends tells when that reading has begun, the second lets it go on.
    /// A test that has something happen "while the host is asked" waits
    /// for the one and then gives the other; nothing depends on a clock.
    fn hold_next_read(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (begun, has_begun) = oneshot::channel();
        let (go_on, may_go_on) = oneshot::channel();
        *self.read_held.lock().unwrap() = Some((begun, may_go_on));
        (has_begun, go_on)
    }

    /// How often the host was asked anything about earlier sessions.
    fn asked(&self) -> usize {
        self.asked.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn note_asked(&self) {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    fn shell_says(&self, waits: Result<Option<bool>, ()>) {
        *self.shell_waits.lock().unwrap() = waits;
    }
}

impl Host for Scripted {
    fn name(&self) -> String {
        "scripted".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        self.machine.capabilities()
    }

    fn open(&self, mut spec: SessionSpec) -> Result<Session, HostError> {
        // The session of a pane is only a name here: the program runs in
        // a terminal of its own.
        spec.session = None;
        self.machine.open(spec)
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async move { self.running.lock().unwrap().clone() })
    }

    fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Ok(()) })
    }

    fn first_process<'a>(&'a self, _session: &'a str) -> Answer<'a, Result<Option<u32>, HostError>> {
        Box::pin(async { Ok(Some(40)) })
    }

    fn processes(&self) -> Answer<'_, Result<String, HostError>> {
        Box::pin(async move { Ok(self.processes.lock().unwrap().clone()) })
    }

    fn working_directory(&self, process: u32) -> Answer<'_, Result<Option<String>, HostError>> {
        Box::pin(async move { Ok((process == 41).then(|| "/home/u/proj".to_owned())) })
    }

    fn shell_waits(&self, _process: u32) -> Answer<'_, Result<Option<bool>, HostError>> {
        Box::pin(async move {
            self.note_asked();
            if let Some(next) = self.shell_next.lock().unwrap().pop_front() {
                return Ok(next);
            }
            let said = *self.shell_waits.lock().unwrap();
            said.map_err(|()| HostError::NotSupported("say whether a shell waits"))
        })
    }

    fn is_directory<'a>(&'a self, path: &'a str) -> Answer<'a, Option<bool>> {
        Box::pin(async move { Some(!self.gone.lock().unwrap().iter().any(|gone| gone == path)) })
    }

    fn list_files<'a>(
        &'a self,
        directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileInfo>, HostError>> {
        self.machine.list_files(directory)
    }

    fn file_born_ms<'a>(
        &'a self,
        file: &'a HomePath,
    ) -> Answer<'a, Result<Option<u64>, HostError>> {
        self.machine.file_born_ms(file)
    }

    fn list_files_one_below<'a>(
        &'a self,
        directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileBelow>, HostError>> {
        self.note_asked();
        self.machine.list_files_one_below(directory)
    }

    fn read_file_end<'a>(
        &'a self,
        file: &'a HomePath,
        most: u64,
    ) -> Answer<'a, Result<Option<Vec<u8>>, HostError>> {
        Box::pin(async move {
            self.note_asked();
            let takes = *self.read_takes.lock().unwrap();
            tokio::time::sleep(takes).await;
            let held = self.read_held.lock().unwrap().take();
            if let Some((begun, may_go_on)) = held {
                let _ = begun.send(());
                let _ = may_go_on.await;
            }
            self.machine.read_file_end(file, most).await
        })
    }
}

/// A line of a session file: the user typed `prompt` in `directory`.
fn typed(directory: &str, prompt: &str) -> String {
    serde_json::json!({
        "type": "user",
        "cwd": directory,
        "message": {"role": "user", "content": prompt},
    })
    .to_string()
        + "\n"
}

/// Writes a session file that was last changed `modified_s` seconds after
/// the Unix epoch.
fn write_session(home: &Path, project: &str, name: &str, content: &[u8], modified_s: u64) {
    let directory = home.join(".claude/projects").join(project);
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join(name);
    std::fs::write(&file, content).unwrap();
    let handle = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
    handle
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(modified_s))
        .unwrap();
}

fn core_on(host: &Arc<Scripted>) -> Core {
    let options = CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start_on(options, host.clone());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    core
}

/// A pane in the session `pane-1` whose program only waits, and which the
/// core was told is isolated.
async fn open_pane(core: &Core) -> PaneId {
    open_pane_with(core, "sleep 600").await
}

/// A pane in the session `pane-1` with this program in it, isolated as the
/// window isolates the pane of a session that resumes isolated: while the
/// records of the isolated panes cannot be read that is every session, and
/// the core sends the line into no other pane (finding R5-M2).
async fn open_pane_with(core: &Core, program: &str) -> PaneId {
    let pane = open_plain_pane_with(core, program).await;
    isolate(core, pane, true).await;
    pane
}

/// Tells the core that the pane is isolated, or not any more, as the
/// window does.
async fn isolate(core: &Core, pane: PaneId, isolated: bool) {
    let how = mimir_proto::IsolatedHow::User;
    let request = Request::SealRecord {
        pane,
        isolated,
        how,
    };
    let told = core.request(request).await;
    assert_eq!(told, Response::Done);
}

/// The same pane without a word to the core that it is isolated.
async fn open_plain_pane_with(core: &Core, program: &str) -> PaneId {
    let opened = core
        .request(Request::OpenPane {
            command: Some(vec![
                "/bin/sh".into(),
                "-c".into(),
                format!("{WATCHDOG}{program}"),
            ]),
            directory: None,
            session: Some("pane-1".to_owned()),
            columns: 200,
            rows: 24,
        })
        .await;
    match opened {
        Response::PaneOpened { pane } => pane,
        other => panic!("no pane: {other:?}"),
    }
}

async fn sessions_of(core: &Core, profile: Option<&str>) -> (bool, bool, Vec<PastSession>, u32) {
    let asked = Request::AgentSessions {
        profile: profile.map(str::to_owned),
    };
    match timeout(PATIENCE, core.request(asked)).await.expect("an answer") {
        Response::AgentSessions {
            connected,
            readable,
            sessions,
            more,
            ..
        } => (connected, readable, sessions, more),
        other => panic!("no list: {other:?}"),
    }
}

async fn screen_of(core: &Core, pane: PaneId) -> String {
    let asked = Request::ReadPane {
        pane,
        scope: ReadScope::Screen,
        lines: None,
        since: None,
    };
    match core.request(asked).await {
        Response::PaneContent { text, .. } => text,
        other => panic!("no content: {other:?}"),
    }
}

/// Waits until the screen of the pane shows `text`.
async fn screen_shows(core: &Core, pane: PaneId, text: &str) -> String {
    let shown = async {
        loop {
            let screen = screen_of(core, pane).await;
            if screen.contains(text) {
                return screen;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(PATIENCE, shown)
        .await
        .unwrap_or_else(|_| panic!("the screen never showed {text:?}"))
}

/// The user's request for a row that showed no line.
async fn type_resume(core: &Core, pane: PaneId, project: &str, session: &str) -> Response {
    timeout(PATIENCE, core.request(resuming(pane, project, session, None)))
        .await
        .expect("an answer")
}

/// The request to type the line that resumes a session, with the line the
/// asker was shown.
fn resuming(pane: PaneId, project: &str, session: &str, shown: Option<&str>) -> Request {
    Request::TypeResume {
        pane,
        project: project.to_owned(),
        session: session.to_owned(),
        expected: shown.map(|line| Said::new(line.to_owned())),
    }
}

/// The line that resumes a session in `/home/u/proj`, as the core shows
/// and sends it.
fn line_of(session: &str) -> String {
    format!("cd '/home/u/proj' && claude --resume {session}")
}

fn code_of(response: &Response) -> Option<ErrorCode> {
    match response {
        Response::Error { code, .. } => Some(*code),
        _ => None,
    }
}
