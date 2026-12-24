// The made-up host and the helpers of the tests of the earlier sessions
// (`tests/past_sessions.rs`, `tests/isolated_panes.rs`), taken in with
// `include!`: each of the two is a program of its own.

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
    ErrorCode, PaneId, PastSession, ReadScope, Request, Response, MAX_PAST_PROMPT_CHARS,
};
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
    /// What the host says the next times it is asked whether the shell
    /// waits, before it says `shell_waits` again.
    shell_next: Mutex<VecDeque<Option<bool>>>,
    /// How long reading the end of a file takes.
    read_takes: Mutex<Duration>,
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
            shell_next: Mutex::new(VecDeque::new()),
            read_takes: Mutex::new(Duration::ZERO),
        })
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
        Box::pin(async { Vec::new() })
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

    fn list_files_one_below<'a>(
        &'a self,
        directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileBelow>, HostError>> {
        self.machine.list_files_one_below(directory)
    }

    fn read_file_end<'a>(
        &'a self,
        file: &'a HomePath,
        most: u64,
    ) -> Answer<'a, Result<Option<Vec<u8>>, HostError>> {
        Box::pin(async move {
            let takes = *self.read_takes.lock().unwrap();
            tokio::time::sleep(takes).await;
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

/// A pane in the session `pane-1` whose program only waits.
async fn open_pane(core: &Core) -> PaneId {
    open_pane_with(core, "sleep 600").await
}

/// A pane in the session `pane-1` with this program in it.
async fn open_pane_with(core: &Core, program: &str) -> PaneId {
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

async fn type_resume(core: &Core, pane: PaneId, project: &str, session: &str) -> Response {
    let asked = Request::TypeResume {
        pane,
        project: project.to_owned(),
        session: session.to_owned(),
    };
    timeout(PATIENCE, core.request(asked))
        .await
        .expect("an answer")
}

fn code_of(response: &Response) -> Option<ErrorCode> {
    match response {
        Response::Error { code, .. } => Some(*code),
        _ => None,
    }
}
