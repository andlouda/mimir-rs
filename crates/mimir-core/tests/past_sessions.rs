//! The earlier sessions of an agent through the core (`docs/SPEC.md`,
//! "Seite Sitzungen: frühere Sitzungen fortsetzen"): the list of this
//! machine from session directories on the disk, hostile ones included,
//! and the line that resumes a session typed into a pane.
//!
//! The session files are made up for each test, below a home directory of
//! its own; nothing of the user's is read. Above each test stands the line
//! of the program to revert to see it fail.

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
    let opened = core
        .request(Request::OpenPane {
            command: Some(vec![
                "/bin/sh".into(),
                "-c".into(),
                format!("{WATCHDOG}sleep 600"),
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

// Fails if `State::agent_sessions` in `src/core/past_sessions.rs` asks
// another host than this machine where no profile is named, or if
// `past_sessions::list` stops reading the ends of the files.
#[tokio::test]
async fn the_sessions_of_this_machine_are_listed_newest_first() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{OLDER}.jsonl"),
        typed("/home/u/proj", "the first thing").as_bytes(),
        1_700_000_000,
    );
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        (typed("/home/u/proj", "one") + &typed("/home/u/proj", "now fix\nthe test")).as_bytes(),
        1_700_000_600,
    );
    let core = core_on(&Scripted::at(home.path()));

    let (connected, readable, sessions, more) = sessions_of(&core, None).await;

    assert!(connected && readable);
    assert_eq!(more, 0);
    let told: Vec<_> = sessions
        .iter()
        .map(|session| {
            (
                session.session.as_str(),
                session.project.as_str(),
                session.modified_ms,
                session.directory.as_deref(),
                session.last_prompt.as_ref().map(|said| said.as_str()),
                session.pane,
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            (
                ID,
                PROJECT,
                1_700_000_600_000,
                Some("/home/u/proj"),
                Some("now fix the test"),
                None
            ),
            (
                OLDER,
                PROJECT,
                1_700_000_000_000,
                Some("/home/u/proj"),
                Some("the first thing"),
                None
            ),
        ]
    );
    core.stop().await;
}

// Fails if the listing follows a link (`entry.metadata()` replaced by
// `std::fs::metadata` in `src/host/one_below.rs`), lists a name that is not
// plain, or if `past_sessions::newest` takes a file whose name is no
// session.
#[tokio::test]
async fn a_hostile_session_directory_lists_only_what_is_a_session() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let good = typed("/home/u/proj", "hello");
    write_session(home.path(), PROJECT, &format!("{ID}.jsonl"), good.as_bytes(), 100);
    let project = home.path().join(".claude/projects").join(PROJECT);
    // Names that would be more than a word on a command line.
    for name in [
        "0b7d1c9e;reboot.jsonl",
        "0b7d1c9e reboot.jsonl",
        "$(reboot).jsonl",
        "`reboot`.jsonl",
        "0b7d1c9e\nreboot.jsonl",
        "--dangerously-skip-permissions.jsonl",
        "-0b7d1c9e.jsonl",
        "agent-0b7d1c9e.jsonl",
        "0b7d1c9e.txt",
        "short.jsonl",
    ] {
        std::fs::write(project.join(name), good.as_bytes()).unwrap();
    }
    // A project that is a link out of the home, a session that is a link,
    // and a directory with the name of a session.
    std::fs::create_dir_all(outside.path().join("project")).unwrap();
    std::fs::write(
        outside.path().join(format!("project/{OLDER}.jsonl")),
        good.as_bytes(),
    )
    .unwrap();
    symlink(
        outside.path().join("project"),
        home.path().join(".claude/projects/-linked"),
    )
    .unwrap();
    symlink(
        outside.path().join(format!("project/{OLDER}.jsonl")),
        project.join(format!("{OLDER}.jsonl")),
    )
    .unwrap();
    std::fs::create_dir(project.join("22222222-2222-4333-8444-555555555555.jsonl")).unwrap();
    // A project whose name is not plain.
    for hostile in ["a b", "a;reboot", "$(id)"] {
        write_session(home.path(), hostile, &format!("{ID}.jsonl"), good.as_bytes(), 100);
    }
    let core = core_on(&Scripted::at(home.path()));

    let (_, readable, sessions, more) = sessions_of(&core, None).await;

    assert!(readable);
    assert_eq!(more, 0);
    let told: Vec<_> = sessions
        .iter()
        .map(|session| (session.project.as_str(), session.session.as_str()))
        .collect();
    assert_eq!(told, [(PROJECT, ID)]);
    core.stop().await;
}

// Fails if `past_sessions::read_ends` reads a file whole instead of its
// last `SUMMARY_END_BYTES`, or if `mimir_agents::summary` fails on what it
// is given instead of telling nothing.
#[tokio::test]
async fn an_oversized_or_broken_file_costs_only_what_it_would_have_said() {
    let home = tempfile::tempdir().unwrap();
    // One line of 3 MiB at the end: what is read of the file lies inside
    // that line, and says nothing.
    let mut huge = typed("/home/u/proj", "before the flood").into_bytes();
    huge.extend_from_slice(br#"{"type":"user","cwd":"/home/u/proj","message":{"content":""#);
    huge.extend(std::iter::repeat_n(b'x', 3 << 20));
    huge.extend_from_slice(b"\"}}\n");
    write_session(home.path(), PROJECT, &format!("{ID}.jsonl"), &huge, 300);
    // Broken lines around a good one, bytes that are no text, a prompt of
    // a length nobody shows, and a directory that does not fit the place.
    let mut broken = b"{\"type\":\"user\",\"cwd\":\n\xff\xfe\n[1,2,3]\n".to_vec();
    broken.extend_from_slice(typed("/etc", &"word ".repeat(20_000)).as_bytes());
    broken.extend_from_slice(b"{\"cwd\":\"/home/u/proj\"");
    write_session(home.path(), PROJECT, &format!("{OLDER}.jsonl"), &broken, 200);
    write_session(
        home.path(),
        PROJECT,
        "33333333-2222-4333-8444-555555555555.jsonl",
        b"",
        100,
    );
    let core = core_on(&Scripted::at(home.path()));

    let (_, _, sessions, _) = sessions_of(&core, None).await;

    assert_eq!(sessions.len(), 3);
    assert_eq!(sessions[0].size, huge.len() as u64);
    assert_eq!(sessions[0].directory, None);
    assert_eq!(sessions[0].last_prompt, None);
    // The file names `/etc`, which is not the directory of its project.
    assert_eq!(sessions[1].directory, None);
    let prompt = sessions[1].last_prompt.as_ref().expect("a prompt").as_str();
    assert!(prompt.starts_with("word word"));
    assert!(prompt.chars().count() <= MAX_PAST_PROMPT_CHARS);
    assert_eq!(sessions[2].directory, None);
    assert_eq!(sessions[2].last_prompt, None);
    core.stop().await;
}

// Fails if `State::agent_sessions` hands `true` for `with_content` whoever
// asks (drop `!stamp.is_client()`): the directory and the prompt out of a
// session file would reach a client of the control interface.
#[tokio::test]
async fn a_client_is_told_nothing_out_of_a_session_file() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "a secret prompt").as_bytes(),
        100,
    );
    let core = core_on(&Scripted::at(home.path()));

    let answer = core
        .send_for_client(Request::AgentSessions { profile: None })
        .await;

    let Response::AgentSessions {
        readable, sessions, ..
    } = &answer
    else {
        panic!("no list: {answer:?}");
    };
    assert!(*readable);
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].session, ID);
    assert_eq!(sessions[0].directory, None);
    assert_eq!(sessions[0].last_prompt, None);
    // Nor does printing the user's own answer show what was typed.
    let own = core.request(Request::AgentSessions { profile: None }).await;
    assert!(!format!("{own:?}").contains("a secret prompt"));
    core.stop().await;
}

// Fails if `State::agent_sessions` asks this machine for a profile it has
// no host for (`Asked::Nowhere` answered like `Asked::Here`), or if a host
// without a home is taken for one that can list files.
#[tokio::test]
async fn a_profile_without_a_connection_and_a_machine_without_a_home_say_so() {
    let home = tempfile::tempdir().unwrap();
    write_session(home.path(), PROJECT, &format!("{ID}.jsonl"), b"", 100);
    let core = core_on(&Scripted::at(home.path()));
    let unknown = "0123456789abcdef0123456789abcdef";

    let (connected, readable, sessions, more) = sessions_of(&core, Some(unknown)).await;

    assert!(!connected && !readable);
    assert!(sessions.is_empty());
    assert_eq!(more, 0);
    core.stop().await;

    // The core as it starts without being told where the home is: the
    // machine is there, and says that it lets no files be read.
    let (core, mut events) = Core::start(CoreOptions::default());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let (connected, readable, sessions, _) = sessions_of(&core, None).await;
    assert!(connected && !readable);
    assert!(sessions.is_empty());
    core.stop().await;
}

// Fails if `State::shown_sessions` in `src/core/past_sessions.rs` no longer
// names the pane whose agent writes into a session (return an empty list),
// or names it for a session of another file.
#[tokio::test]
async fn a_session_that_a_pane_shows_names_that_pane() {
    let home = tempfile::tempdir().unwrap();
    let content = typed("/home/u/proj", "hello");
    write_session(home.path(), PROJECT, &format!("{OLDER}.jsonl"), content.as_bytes(), 100);
    write_session(home.path(), PROJECT, &format!("{ID}.jsonl"), content.as_bytes(), 200);
    let host = Scripted::at(home.path());
    // Claude Code (41) runs below the shell of the pane, in `/home/u/proj`.
    *host.processes.lock().unwrap() = "40 1 -bash\n41 40 claude\n".to_owned();
    let core = core_on(&host);
    let pane = open_pane(&core).await;
    // The round over the agents finds it and reads the newest session of
    // its directory.
    let found = timeout(PATIENCE, core.request(Request::Agents {}))
        .await
        .expect("an answer");
    assert!(
        matches!(&found, Response::Agents { agents, .. } if agents.len() == 1),
        "{found:?}"
    );

    let (_, _, sessions, _) = sessions_of(&core, None).await;

    let panes: Vec<_> = sessions
        .iter()
        .map(|session| (session.session.as_str(), session.pane))
        .collect();
    assert_eq!(panes, [(ID, Some(pane)), (OLDER, None)]);
    core.stop().await;
}

// Fails if `State::type_resume` in `src/core/past_sessions.rs` types
// anything but the line of `past_sessions::resume_line`, or sends Enter
// after it (add `\r` to the bytes).
#[tokio::test]
async fn the_line_that_resumes_a_session_is_typed_and_not_sent() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane(&core).await;

    let answer = type_resume(&core, pane, PROJECT, ID).await;

    assert_eq!(answer, Response::Done);
    let line = format!("cd '/home/u/proj' && claude --resume {ID}");
    let screen = screen_shows(&core, pane, &line).await;
    // The terminal shows what was typed, once, and the cursor stays behind
    // it: no line break was typed.
    assert_eq!(screen.matches("claude --resume").count(), 1, "{screen}");
    assert_eq!(screen.trim_end(), line);
    core.stop().await;
}

// Fails if `State::type_resume` types although the shell does not wait or
// the host cannot tell (drop either call of `waits`), or answers with a
// code that tells the window to stop asking.
#[tokio::test]
async fn nothing_is_typed_into_a_pane_whose_shell_does_not_wait() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane(&core).await;

    // Something else holds the terminal (a question of `ssh`, an editor),
    // the host cannot say, or the host cannot be asked.
    for said in [Ok(Some(false)), Ok(None), Err(())] {
        host.shell_says(said);
        let answer = type_resume(&core, pane, PROJECT, ID).await;
        assert_eq!(code_of(&answer), Some(ErrorCode::Unavailable), "{said:?}: {answer:?}");
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!screen_of(&core, pane).await.contains("claude"));

    // Once it waits, the same request types the line.
    host.shell_says(Ok(Some(true)));
    assert_eq!(type_resume(&core, pane, PROJECT, ID).await, Response::Done);
    screen_shows(&core, pane, "claude --resume").await;
    core.stop().await;
}

// Fails if `State::type_resume` takes the directory or the id from the
// request as they are (build the line without `resume_line`), or answers a
// session that can never be resumed with a code that makes the window ask
// again.
#[tokio::test]
async fn a_session_that_cannot_be_resumed_is_refused_and_nothing_is_typed() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    // A session whose file names a place that is not that of its project.
    write_session(
        home.path(),
        PROJECT,
        &format!("{OLDER}.jsonl"),
        typed("/tmp; reboot", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane(&core).await;

    let refused = [
        // Not there.
        (PROJECT, "99999999-2222-4333-8444-555555555555"),
        ("-no-such-project", ID),
        // The file lies about where it ran.
        (PROJECT, OLDER),
        // Names that are no session and no project.
        (PROJECT, "0b7d1c9e;reboot"),
        (PROJECT, "0b7d1c9e\rreboot"),
        (PROJECT, "$(reboot)"),
        (PROJECT, "--dangerously-skip-permissions"),
        (PROJECT, "../../../etc/passwd"),
        ("../../etc", ID),
        ("a b", ID),
        ("", ID),
    ];
    for (project, session) in refused {
        let answer = type_resume(&core, pane, project, session).await;
        assert_eq!(
            code_of(&answer),
            Some(ErrorCode::Invalid),
            "{project:?} {session:?}: {answer:?}"
        );
    }
    // The directory of the session is gone.
    host.gone.lock().unwrap().push("/home/u/proj".to_owned());
    let answer = type_resume(&core, pane, PROJECT, ID).await;
    assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");

    // A pane that is not there.
    let answer = type_resume(&core, PaneId(9999), PROJECT, ID).await;
    assert_eq!(code_of(&answer), Some(ErrorCode::UnknownPane), "{answer:?}");

    tokio::time::sleep(Duration::from_millis(300)).await;
    let screen = screen_of(&core, pane).await;
    assert!(!screen.contains("claude") && !screen.contains("reboot"), "{screen}");
    core.stop().await;
}

// Fails if `State::type_resume` in `src/core/past_sessions.rs` loses the
// second call of `waits`, the one after the session file was read: the
// shell that waited when the request came in may run something by the
// time the directory is known (finding RS-6).
#[tokio::test]
async fn the_shell_is_asked_once_more_right_before_the_line_is_typed() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane(&core).await;

    // It waits at the first look and holds something else at the second.
    host.shell_says(Ok(Some(false)));
    host.shell_next.lock().unwrap().push_back(Some(true));
    let answer = type_resume(&core, pane, PROJECT, ID).await;

    assert_eq!(code_of(&answer), Some(ErrorCode::Unavailable), "{answer:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!screen_of(&core, pane).await.contains("claude"));
    // Both looks were taken: the one that was queued is used up.
    assert!(host.shell_next.lock().unwrap().is_empty());
    core.stop().await;
}

async fn isolate(core: &Core, pane: PaneId, isolated: bool) {
    let told = core.request(Request::SealRecord { pane, isolated }).await;
    assert_eq!(told, Response::Done);
}

// Fails if `State::type_resume` no longer looks at who asks
// (`stamp.is_client()` taken out of `kept_from_asker`), or if the core no
// longer notes an isolation it is told (`isolated_panes.note` in the arm of
// `Request::SealRecord` in `src/core.rs`): finding RS-3.
#[tokio::test]
async fn for_a_client_nothing_is_typed_into_an_isolated_pane() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane(&core).await;
    let asked = || Request::TypeResume {
        pane,
        project: PROJECT.to_owned(),
        session: ID.to_owned(),
    };
    isolate(&core, pane, true).await;

    // The same answer as for a pane that is not there.
    let answer = core.send_for_client(asked()).await;
    assert_eq!(code_of(&answer), Some(ErrorCode::UnknownPane), "{answer:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!screen_of(&core, pane).await.contains("claude"));

    // Once the user has lifted the isolation, a client's request types.
    isolate(&core, pane, false).await;
    assert_eq!(core.send_for_client(asked()).await, Response::Done);
    screen_shows(&core, pane, "claude --resume").await;
    core.stop().await;
}

// Fails if `State::type_resume` loses the look right before the line is
// sent (the second `kept_from_asker()`): a pane the user isolates while
// the host is asked would get the line all the same (finding RS-3).
#[tokio::test]
async fn a_pane_isolated_while_the_host_is_asked_gets_no_line_from_a_client() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    *host.read_takes.lock().unwrap() = Duration::from_millis(1500);
    let core = core_on(&host);
    let pane = open_pane(&core).await;

    let typing = core.send_for_client(Request::TypeResume {
        pane,
        project: PROJECT.to_owned(),
        session: ID.to_owned(),
    });
    // The request is in the core and waits for the host; now the user
    // isolates the pane.
    tokio::time::sleep(Duration::from_millis(300)).await;
    isolate(&core, pane, true).await;
    let answer = timeout(PATIENCE, typing).await.expect("an answer");

    assert_eq!(code_of(&answer), Some(ErrorCode::UnknownPane), "{answer:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!screen_of(&core, pane).await.contains("claude"));
    core.stop().await;
}

// Fails if the user's own request is held to what holds for a client
// (`stamp.is_client()` taken out of `kept_from_asker`, the other way
// round): the user resumes into a pane of their own, isolated or not.
#[tokio::test]
async fn the_users_own_resume_types_into_an_isolated_pane() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane(&core).await;
    isolate(&core, pane, true).await;

    assert_eq!(type_resume(&core, pane, PROJECT, ID).await, Response::Done);
    screen_shows(&core, pane, "claude --resume").await;
    core.stop().await;
}
