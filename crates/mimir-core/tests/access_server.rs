//! The control interface on its Unix socket: one JSON object per line, a
//! hello first, then calls that are answered one at a time. A fake gate
//! records what reaches it and answers from a script; the server under test
//! only moves the messages and keeps the rules of a connection.

use std::collections::VecDeque;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mimir_core::access::{ClientInfo, Knock, Reply, Role, Service};
use mimir_core::access_server::{AccessError, AccessServer, Connected, Limits};
use mimir_core::mcp::{socket_path, Connection, SocketConnection};
use mimir_proto::control::{
    AgentInfo, ClientMessage, Levels, RefusalCode, ServerMessage, Side, Tool, WaitingInfo,
    MAX_LINE, PROTOCOL,
};
use mimir_proto::AgentKind;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{sleep, timeout};

const PATIENCE: Duration = Duration::from_secs(20);
/// Long enough for the server to have done what it is going to do, where a
/// test shows that something does not happen.
const A_WHILE: Duration = Duration::from_millis(300);

/// The guide the fake gate hands out.
const GUIDE: &str = "Read first.";
/// A hello and the welcome to it, as they are on the wire.
const HELLO: &str = r#"{"type":"hello","protocol":1,"role":"mcp","name":"claude-code"}"#;
const WELCOME: &str = concat!(
    r#"{"type":"welcome","protocol":1,"#,
    r#""levels":{"read":true,"navigate":true,"write":false,"run":false},"#,
    r#""guide":"Read first."}"#,
    "\n"
);

// Tools as they stand inside a call.
const LIST: &str = r#"{"type":"list_panes"}"#;
const ENTER: &str = r#"{"type":"send_enter","pane":3}"#;
const READ: &str = r#"{"type":"read_pane","pane":3,"what":"screen"}"#;

/// What the clock of the tests says first; every further time it is asked
/// it says a second more.
const T0: u64 = 1_800_000_000_000;

// ---------------------------------------------------------------------------
// The fake gate.
// ---------------------------------------------------------------------------

/// What the gate was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    Hello {
        protocol: u32,
        role: String,
        name: String,
    },
    Call {
        client: ClientInfo,
        id: u64,
        tool: Tool,
    },
}

/// How the gate answers the next call. Without a step it answers `Done`
/// with the id of the call.
enum Step {
    /// With this message, whatever the id of the call.
    Say(ServerMessage),
    /// With what arrives here: not before, and never while the other end is
    /// kept and silent.
    Hold(oneshot::Receiver<ServerMessage>),
}

/// What happens to a call that is held.
#[derive(Debug, PartialEq, Eq)]
enum Held {
    /// The call with this id has begun to wait.
    Waiting(u64),
    /// Its future was dropped before it had an answer.
    Dropped(u64),
}

struct Gate {
    asked: Mutex<Vec<Asked>>,
    steps: Mutex<VecDeque<Step>>,
    /// What every hello is refused with, if anything.
    refusal: Mutex<Option<ServerMessage>>,
    /// What a hello that is admitted hears in place of the welcome, if
    /// anything.
    greeting: Mutex<Option<ServerMessage>>,
    held: mpsc::UnboundedSender<Held>,
    /// The connections the server said gave their place, in order.
    gave_way: Mutex<Vec<u64>>,
    /// How many connections it was told of that said no hello.
    no_hellos: AtomicUsize,
}

impl Gate {
    fn new() -> (Arc<Self>, mpsc::UnboundedReceiver<Held>) {
        let (held, events) = mpsc::unbounded_channel();
        let gate = Self {
            asked: Mutex::new(Vec::new()),
            steps: Mutex::new(VecDeque::new()),
            refusal: Mutex::new(None),
            greeting: Mutex::new(None),
            held,
            gave_way: Mutex::new(Vec::new()),
            no_hellos: AtomicUsize::new(0),
        };
        (Arc::new(gate), events)
    }

    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    fn gave_way(&self) -> Vec<u64> {
        self.gave_way.lock().unwrap().clone()
    }

    /// The ids of the calls that reached the gate, in order.
    fn calls(&self) -> Vec<u64> {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .filter_map(|asked| match asked {
                Asked::Call { id, .. } => Some(*id),
                Asked::Hello { .. } => None,
            })
            .collect()
    }

    fn say(&self, message: ServerMessage) {
        self.steps.lock().unwrap().push_back(Step::Say(message));
    }

    /// The next call waits until something is sent through what this
    /// returns.
    fn hold(&self) -> oneshot::Sender<ServerMessage> {
        let (release, held) = oneshot::channel();
        self.steps.lock().unwrap().push_back(Step::Hold(held));
        release
    }

    fn refuse(&self, refusal: ServerMessage) {
        *self.refusal.lock().unwrap() = Some(refusal);
    }

    fn greet_with(&self, greeting: ServerMessage) {
        *self.greeting.lock().unwrap() = Some(greeting);
    }
}

/// Tells the test when the future of a held call is dropped without an
/// answer.
struct Watched<'a> {
    held: &'a mpsc::UnboundedSender<Held>,
    id: u64,
    answered: bool,
}

impl Drop for Watched<'_> {
    fn drop(&mut self) {
        if !self.answered {
            let _ = self.held.send(Held::Dropped(self.id));
        }
    }
}

impl Service for Gate {
    fn hello(
        &self,
        protocol: u32,
        role: &str,
        name: &str,
    ) -> Result<(ClientInfo, ServerMessage), ServerMessage> {
        self.asked.lock().unwrap().push(Asked::Hello {
            protocol,
            role: role.to_owned(),
            name: name.to_owned(),
        });
        let refusal = self.refusal.lock().unwrap().clone();
        if let Some(refusal) = refusal {
            return Err(refusal);
        }
        let greeting = self.greeting.lock().unwrap().clone();
        Ok((admitted(role, name), greeting.unwrap_or_else(welcome)))
    }

    fn hello_from<'a>(
        &'a self,
        knock: &'a Knock<'a>,
    ) -> Reply<'a, Result<(ClientInfo, ServerMessage), ServerMessage>> {
        Box::pin(async move { self.hello(knock.protocol, knock.role, knock.name) })
    }

    fn no_place(&self, _connection: u64, _client: &ClientInfo) -> ServerMessage {
        ServerMessage::Refused {
            id: None,
            code: RefusalCode::Busy,
            message: "no place".into(),
            level: None,
        }
    }

    fn ended(&self, _connection: u64) -> Reply<'_, ()> {
        Box::pin(std::future::pending())
    }

    fn no_hello(&self) {
        self.no_hellos.fetch_add(1, Ordering::SeqCst);
    }

    fn gave_way(&self, connection: u64, _client: &ClientInfo) {
        self.gave_way.lock().unwrap().push(connection);
    }

    /// Every call that wants to hear of it is one the user is asked about.
    fn call_telling<'a>(
        &'a self,
        _connection: u64,
        client: &'a ClientInfo,
        id: u64,
        tool: Tool,
        told: oneshot::Sender<()>,
    ) -> Reply<'a, ServerMessage> {
        let _ = told.send(());
        self.call(client, id, tool)
    }

    fn call<'a>(&'a self, client: &'a ClientInfo, id: u64, tool: Tool) -> Reply<'a, ServerMessage> {
        Box::pin(async move {
            self.asked.lock().unwrap().push(Asked::Call {
                client: client.clone(),
                id,
                tool,
            });
            let step = self.steps.lock().unwrap().pop_front();
            match step {
                None => ServerMessage::Done { id, changed: None },
                Some(Step::Say(message)) => message,
                Some(Step::Hold(release)) => {
                    let mut watched = Watched {
                        held: &self.held,
                        id,
                        answered: false,
                    };
                    let _ = self.held.send(Held::Waiting(id));
                    let answer = release
                        .await
                        .unwrap_or(ServerMessage::Done { id, changed: None });
                    watched.answered = true;
                    answer
                }
            }
        })
    }
}

/// The client as the fake gate knows it: the name is not the one the client
/// sent, so that a test can tell the two apart.
fn admitted(role: &str, name: &str) -> ClientInfo {
    let role = match role {
        "built_in" => Role::BuiltIn,
        "voice" => Role::Voice,
        "test" => Role::Test,
        _ => Role::Mcp,
    };
    ClientInfo {
        role,
        name: format!("gate:{name}"),
    }
}

fn welcome() -> ServerMessage {
    ServerMessage::Welcome {
        protocol: PROTOCOL,
        levels: Levels::default(),
        guide: GUIDE.into(),
    }
}

/// The next thing that happened to a held call.
async fn next_held(held: &mut mpsc::UnboundedReceiver<Held>) -> Held {
    timeout(PATIENCE, held.recv())
        .await
        .expect("something happens to the call in time")
        .expect("the gate is there")
}

// ---------------------------------------------------------------------------
// The server and its clients.
// ---------------------------------------------------------------------------

struct Setup {
    server: AccessServer,
    gate: Arc<Gate>,
    held: mpsc::UnboundedReceiver<Held>,
    path: PathBuf,
    directory: tempfile::TempDir,
}

/// A directory only this user can enter, like the runtime directory of a
/// login session.
fn private_directory() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    directory
}

fn serve() -> Setup {
    serve_with(Limits::default())
}

fn serve_with(limits: Limits) -> Setup {
    let directory = private_directory();
    let path = directory.path().join("control.sock");
    let (gate, held) = Gate::new();
    let server = AccessServer::bind_with(&path, gate.clone(), limits).expect("the server starts");
    Setup {
        server,
        gate,
        held,
        path,
        directory,
    }
}

/// Limits with a clock that says `T0` first and a second more each time.
fn ticking() -> Limits {
    let asked = AtomicU64::new(0);
    Limits {
        clock: Some(Arc::new(move || {
            T0 + 1000 * asked.fetch_add(1, Ordering::SeqCst)
        })),
        ..Limits::default()
    }
}

struct Client {
    reader: BufReader<tokio::net::unix::OwnedReadHalf>,
    writer: tokio::net::unix::OwnedWriteHalf,
}

impl Client {
    async fn connect(path: &Path) -> Self {
        let stream = UnixStream::connect(path)
            .await
            .expect("the socket is there");
        let (reader, writer) = stream.into_split();
        Self {
            reader: BufReader::new(reader),
            writer,
        }
    }

    /// Connects and says hello. The welcome has arrived when this returns.
    async fn admitted(path: &Path) -> Self {
        let mut client = Self::connect(path).await;
        client.send_line(HELLO).await;
        assert_eq!(client.line().await.as_deref(), Some(WELCOME));
        client
    }

    async fn send_line(&mut self, line: &str) {
        // The server may have closed the connection already. What it
        // answered is what the tests look at.
        let _ = self.writer.write_all(format!("{line}\n").as_bytes()).await;
    }

    /// The next line as it came, with its line break. `None` if the server
    /// closed the connection.
    async fn line(&mut self) -> Option<String> {
        let mut line = String::new();
        let read = timeout(PATIENCE, self.reader.read_line(&mut line))
            .await
            .expect("an answer or the end in time");
        match read {
            Ok(read) if read > 0 => Some(line),
            // End of file, or a reset because the server closed with unread
            // data of this client still on its way.
            _ => None,
        }
    }

    /// The next message of the server.
    async fn answer(&mut self) -> Value {
        let line = self.line().await.expect("the connection stays open");
        assert!(line.ends_with('\n'), "half a line: {line:?}");
        serde_json::from_str(&line).expect("a line of JSON")
    }

    async fn ask(&mut self, line: &str) -> Value {
        self.send_line(line).await;
        self.answer().await
    }

    /// Whether the server has closed the connection without a further word.
    async fn is_closed(&mut self) -> bool {
        self.line().await.is_none()
    }
}

/// A call as a line.
fn call(id: u64, tool: &str) -> String {
    format!(r#"{{"type":"call","id":{id},"tool":{tool}}}"#)
}

fn done(id: u64) -> Value {
    json!({"type": "done", "id": id})
}

/// `answer` is a refusal with this id and this code.
fn assert_refused(answer: &Value, id: Option<u64>, code: &str) {
    assert_eq!(answer["type"], "refused", "{answer}");
    assert_eq!(answer["id"], json!(id), "{answer}");
    assert_eq!(answer["code"], code, "{answer}");
    let message = answer["message"].as_str().expect("a message");
    assert!(!message.is_empty(), "{answer}");
}

/// Waits until the list of clients is as `wanted` says and returns it.
async fn list_becomes(
    watch: &mut watch::Receiver<Vec<Connected>>,
    wanted: impl Fn(&[Connected]) -> bool,
) -> Vec<Connected> {
    let found = timeout(PATIENCE, watch.wait_for(|list| wanted(list)))
        .await
        .expect("the list changes in time")
        .expect("the server is there");
    found.to_vec()
}

/// Connects and says hello until there is a place. The server needs a
/// moment to see that a client has left.
async fn admitted_in_time(path: &Path) -> Client {
    for _ in 0..400 {
        let mut client = Client::connect(path).await;
        client.send_line(HELLO).await;
        if client.line().await.as_deref() == Some(WELCOME) {
            return client;
        }
        sleep(Duration::from_millis(25)).await;
    }
    panic!("no place became free");
}

/// The names of what is in `directory`, sorted.
fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

// ---------------------------------------------------------------------------
// Where the server listens.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_relative_path_is_refused() {
    let (gate, _held) = Gate::new();

    let result = AccessServer::bind(Path::new("control.sock"), gate);

    assert!(
        matches!(result, Err(AccessError::PathNotAbsolute(_))),
        "{:?}",
        result.err()
    );
}

#[tokio::test]
async fn a_directory_that_others_can_enter_is_refused() {
    for mode in [0o755, 0o750, 0o701] {
        let directory = private_directory();
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        let path = directory.path().join("control.sock");
        let (gate, _held) = Gate::new();

        let result = AccessServer::bind(&path, gate);

        assert!(
            matches!(result, Err(AccessError::DirectoryNotPrivate(_))),
            "mode {mode:o}: {:?}",
            result.err()
        );
        assert!(!path.exists());
    }
}

#[tokio::test]
async fn what_is_at_the_path_already_is_not_taken_over() {
    // A file.
    let directory = private_directory();
    let path = directory.path().join("control.sock");
    std::fs::write(&path, "someone else's").unwrap();
    let (gate, _held) = Gate::new();
    let result = AccessServer::bind(&path, gate);
    assert!(
        matches!(result, Err(AccessError::PathExists(_))),
        "{:?}",
        result.err()
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "someone else's");

    // A socket that nobody listens on any more.
    let directory = private_directory();
    let path = directory.path().join("control.sock");
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    let (gate, _held) = Gate::new();
    let result = AccessServer::bind(&path, gate);
    assert!(
        matches!(result, Err(AccessError::PathExists(_))),
        "{:?}",
        result.err()
    );
    assert!(path.exists());

    // A link that leads nowhere.
    let directory = private_directory();
    let path = directory.path().join("control.sock");
    std::os::unix::fs::symlink(directory.path().join("nowhere"), &path).unwrap();
    let (gate, _held) = Gate::new();
    let result = AccessServer::bind(&path, gate);
    assert!(
        matches!(result, Err(AccessError::PathExists(_))),
        "{:?}",
        result.err()
    );
    assert!(path.symlink_metadata().unwrap().file_type().is_symlink());
}

#[test]
fn outside_of_a_runtime_nothing_is_bound() {
    let directory = private_directory();
    let path = directory.path().join("control.sock");
    let (gate, _held) = Gate::new();

    let result = AccessServer::bind(&path, gate);

    assert!(
        matches!(result, Err(AccessError::NoRuntime)),
        "{:?}",
        result.err()
    );
    assert!(!path.exists());
}

#[tokio::test]
async fn the_socket_is_for_its_owner_only() {
    let setup = serve();

    let mode = std::fs::metadata(&setup.path).unwrap().permissions().mode();

    assert_eq!(mode & 0o777, 0o600, "mode {mode:o}");
    assert_eq!(setup.server.path(), setup.path);
}

#[tokio::test]
async fn closing_the_server_removes_the_socket_and_ends_the_connections() {
    let setup = serve();
    let mut client = Client::admitted(&setup.path).await;
    let mut unknown = Client::connect(&setup.path).await;
    assert_eq!(client.ask(&call(1, LIST)).await, done(1));

    timeout(PATIENCE, setup.server.close())
        .await
        .expect("closes in time");

    assert!(!setup.path.exists());
    assert!(client.is_closed().await);
    assert!(unknown.is_closed().await);
    assert!(UnixStream::connect(&setup.path).await.is_err());
}

#[tokio::test]
async fn closing_the_server_ends_a_call_that_waits() {
    let mut setup = serve();
    let _never = setup.gate.hold();
    let mut client = Client::admitted(&setup.path).await;
    client.send_line(&call(7, ENTER)).await;
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(7));

    timeout(PATIENCE, setup.server.close())
        .await
        .expect("closes in time, also with a call that waits");

    assert_eq!(next_held(&mut setup.held).await, Held::Dropped(7));
    assert!(client.is_closed().await);
    assert!(!setup.path.exists());
}

#[tokio::test]
async fn dropping_the_server_removes_the_socket_and_ends_the_connections() {
    let mut setup = serve();
    let _never = setup.gate.hold();
    let mut waiting = Client::admitted(&setup.path).await;
    let mut idle = Client::admitted(&setup.path).await;
    waiting.send_line(&call(7, ENTER)).await;
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(7));

    drop(setup.server);

    assert!(!setup.path.exists());
    assert_eq!(next_held(&mut setup.held).await, Held::Dropped(7));
    assert!(waiting.is_closed().await);
    assert!(idle.is_closed().await);
}

#[tokio::test]
async fn what_took_the_place_of_the_socket_is_not_removed() {
    let setup = serve();
    std::fs::remove_file(&setup.path).unwrap();
    std::fs::write(&setup.path, "someone else's").unwrap();

    drop(setup.server);

    assert_eq!(
        std::fs::read_to_string(&setup.path).unwrap(),
        "someone else's"
    );
}

#[tokio::test]
async fn nothing_but_the_socket_is_put_into_the_directory() {
    let setup = serve();
    let mut client = Client::admitted(&setup.path).await;
    assert_eq!(client.ask(&call(1, READ)).await, done(1));
    let mut wrong = Client::admitted(&setup.path).await;
    assert_refused(&wrong.ask("not json").await, None, "protocol");

    assert_eq!(names(setup.directory.path()), ["control.sock"]);

    timeout(PATIENCE, setup.server.close())
        .await
        .expect("closes in time");
    assert!(names(setup.directory.path()).is_empty());
}

// ---------------------------------------------------------------------------
// Hello.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn hello_and_welcome_on_the_wire() {
    let setup = serve();
    let mut client = Client::connect(&setup.path).await;

    client.send_line(HELLO).await;

    assert_eq!(client.line().await.as_deref(), Some(WELCOME));
    assert_eq!(
        setup.gate.asked(),
        [Asked::Hello {
            protocol: 1,
            role: "mcp".into(),
            name: "claude-code".into(),
        }]
    );
}

#[tokio::test]
async fn a_refused_hello_is_told_and_the_connection_closed() {
    let setup = serve();
    setup.gate.refuse(ServerMessage::Refused {
        id: None,
        code: RefusalCode::Disabled,
        message: "switched off".into(),
        level: None,
    });
    let mut client = Client::connect(&setup.path).await;

    client.send_line(HELLO).await;

    assert_eq!(
        client.line().await.as_deref(),
        Some(concat!(
            r#"{"type":"refused","id":null,"code":"disabled","message":"switched off"}"#,
            "\n"
        ))
    );
    assert!(client.is_closed().await);
    assert_eq!(setup.gate.asked().len(), 1);
}

#[tokio::test]
async fn what_the_gate_says_to_a_hello_is_passed_on_only_if_it_fits() {
    // A refusal that is none, or one that names a call.
    for unfit in [
        ServerMessage::Done {
            id: 1,
            changed: None,
        },
        welcome(),
        ServerMessage::Refused {
            id: Some(3),
            code: RefusalCode::Level,
            message: "of another call".into(),
            level: None,
        },
    ] {
        let setup = serve();
        setup.gate.refuse(unfit);
        let mut client = Client::connect(&setup.path).await;

        let answer = client.ask(HELLO).await;

        assert_refused(&answer, None, "busy");
        assert!(!answer.to_string().contains("another"), "{answer}");
        assert!(client.is_closed().await);
        assert!(setup.server.clients().is_empty());
    }

    // An admission without a welcome.
    let setup = serve();
    setup.gate.greet_with(ServerMessage::Done {
        id: 1,
        changed: None,
    });
    let mut client = Client::connect(&setup.path).await;

    let answer = client.ask(HELLO).await;

    assert_refused(&answer, None, "busy");
    assert!(client.is_closed().await);
    assert!(setup.server.clients().is_empty());
}

#[tokio::test]
async fn before_the_hello_nothing_but_a_hello_is_taken() {
    let setup = serve();
    let early = call(3, LIST);
    let cases = [
        (early.as_str(), Some(3)),
        ("not json", None),
        ("[]", None),
        (r#"{"type":"shutdown","id":2}"#, Some(2)),
    ];

    for (line, id) in cases {
        let mut client = Client::connect(&setup.path).await;

        let answer = client.ask(line).await;

        assert_refused(&answer, id, "protocol");
        assert!(client.is_closed().await, "{line}");
    }
    assert!(setup.gate.asked().is_empty());
}

#[tokio::test]
async fn a_second_hello_is_refused_and_the_connection_closed() {
    let setup = serve();
    let mut client = Client::admitted(&setup.path).await;

    let answer = client.ask(HELLO).await;

    assert_refused(&answer, None, "protocol");
    assert!(client.is_closed().await);
    assert_eq!(setup.gate.asked().len(), 1);
}

#[tokio::test]
async fn a_client_without_a_hello_in_time_is_disconnected() {
    let setup = serve_with(Limits {
        hello_patience: Duration::from_millis(300),
        ..Limits::default()
    });
    let started = Instant::now();
    let mut silent = Client::connect(&setup.path).await;
    let mut slow = Client::connect(&setup.path).await;
    // Empty lines and half a hello do not count.
    slow.writer
        .write_all(b"\n\n{\"type\":\"hello\",")
        .await
        .unwrap();

    // Without a word.
    assert!(silent.is_closed().await);
    assert!(slow.is_closed().await);

    assert!(started.elapsed() >= Duration::from_millis(300));
    assert!(setup.gate.asked().is_empty());
    // The gate heard of each, for the log.
    assert_eq!(setup.gate.no_hellos.load(Ordering::SeqCst), 2);
    // The server is still there for a client that says hello.
    Client::admitted(&setup.path).await;
}

// ---------------------------------------------------------------------------
// Calls.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn calls_are_answered_one_at_a_time_in_the_order_they_came() {
    let mut setup = serve();
    let release = setup.gate.hold();
    setup.gate.say(ServerMessage::Opened {
        id: 2,
        pane: 9,
        auto_mode: false,
        boxed: false,
    });
    let mut client = Client::admitted(&setup.path).await;

    // Three calls in one go.
    let burst = [
        call(1, ENTER),
        call(2, r#"{"type":"open_pane"}"#),
        call(7, LIST),
    ]
    .join("\n");
    client.send_line(&burst).await;
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(1));

    // While the first one waits the others are not even looked at.
    sleep(A_WHILE).await;
    assert_eq!(setup.gate.calls(), [1]);

    release
        .send(ServerMessage::Done {
            id: 1,
            changed: None,
        })
        .unwrap();
    assert_eq!(client.answer().await, done(1));
    assert_eq!(
        client.answer().await,
        json!({"type": "opened", "id": 2, "pane": 9})
    );
    assert_eq!(client.answer().await, done(7));
    assert_eq!(setup.gate.calls(), [1, 2, 7]);
    // The gate is asked in the name it gave the client itself.
    assert_eq!(
        setup.gate.asked()[1],
        Asked::Call {
            client: ClientInfo {
                role: Role::Mcp,
                name: "gate:claude-code".into(),
            },
            id: 1,
            tool: Tool::SendEnter { pane: 3 },
        }
    );
}

/// The production change this fails for: a client that asked to hear of a
/// question hearing of it only with the answer, a client that did not ask
/// hearing of it, or the call outliving a client that goes.
#[tokio::test]
async fn a_client_that_wants_to_hears_that_the_user_is_asked_before_the_answer() {
    let mut setup = serve();
    let release = setup.gate.hold();
    let mut client = Client::admitted(&setup.path).await;
    let telling = |id: u64| {
        let tool: Value = serde_json::from_str(ENTER).unwrap();
        json!({"type": "call_with_notice", "id": id, "tool": tool}).to_string()
    };
    client.send_line(&telling(1)).await;
    assert_eq!(
        client.answer().await,
        json!({"type": "asking", "id": 1, "pane": 3})
    );
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(1));
    release
        .send(ServerMessage::Done {
            id: 1,
            changed: None,
        })
        .unwrap();
    assert_eq!(client.answer().await, done(1));

    // The plain form has the one answer, as ever.
    assert_eq!(client.ask(&call(2, ENTER)).await, done(2));

    // Whoever goes takes the call along.
    let _release = setup.gate.hold();
    client.send_line(&telling(3)).await;
    assert_eq!(client.answer().await["type"], "asking");
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(3));
    drop(client);
    assert_eq!(next_held(&mut setup.held).await, Held::Dropped(3));
}

#[tokio::test]
async fn a_call_that_waits_does_not_keep_another_client_waiting() {
    let mut setup = serve();
    let release = setup.gate.hold();
    let mut first = Client::admitted(&setup.path).await;
    let mut second = Client::admitted(&setup.path).await;
    first.send_line(&call(1, ENTER)).await;
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(1));

    assert_eq!(second.ask(&call(1, LIST)).await, done(1));
    assert_eq!(second.ask(&call(2, READ)).await, done(2));

    release
        .send(ServerMessage::Done {
            id: 1,
            changed: None,
        })
        .unwrap();
    assert_eq!(first.answer().await, done(1));
}

#[tokio::test]
async fn a_message_may_arrive_in_pieces() {
    let setup = serve();
    let mut first = Client::admitted(&setup.path).await;
    let mut second = Client::admitted(&setup.path).await;
    let line = call(1, LIST);
    let (start, end) = line.split_at(20);

    // The first client has sent a part of a line and keeps the server
    // waiting for the rest.
    first.writer.write_all(start.as_bytes()).await.unwrap();
    assert_eq!(second.ask(&call(1, LIST)).await, done(1));
    sleep(A_WHILE).await;
    first.send_line(end).await;

    assert_eq!(first.answer().await, done(1));
}

#[tokio::test]
async fn an_id_that_is_not_greater_than_the_one_before_is_refused() {
    let setup = serve();
    let mut client = Client::admitted(&setup.path).await;
    assert_eq!(client.ask(&call(5, LIST)).await, done(5));

    for id in [5, 3, 0] {
        let answer = client.ask(&call(id, ENTER)).await;

        assert_refused(&answer, Some(id), "protocol");
        let message = answer["message"].as_str().unwrap();
        assert!(message.contains("greater"), "{message}");
    }

    // The connection goes on, and what was refused has changed nothing.
    assert_eq!(client.ask(&call(6, LIST)).await, done(6));
    assert_eq!(setup.gate.calls(), [5, 6]);
}

#[tokio::test]
async fn the_first_call_may_have_any_id() {
    let setup = serve();

    let mut client = Client::admitted(&setup.path).await;
    assert_eq!(client.ask(&call(0, LIST)).await, done(0));
    assert_eq!(client.ask(&call(1, LIST)).await, done(1));

    // After the greatest id there is none left on that connection.
    let mut other = Client::admitted(&setup.path).await;
    assert_eq!(other.ask(&call(u64::MAX, LIST)).await, done(u64::MAX));
    let answer = other.ask(&call(u64::MAX, LIST)).await;
    assert_refused(&answer, Some(u64::MAX), "protocol");
    assert_eq!(setup.gate.calls(), [0, 1, u64::MAX]);
}

#[tokio::test]
async fn a_line_that_is_no_message_is_refused_and_the_connection_closed() {
    let setup = serve();
    let cases: &[(&str, Option<u64>)] = &[
        // No JSON.
        ("not json", None),
        (r#"{"type":"call","id":3"#, None),
        (
            r#"{"type":"call","id":3,"tool":{"type":"list_panes"}} trailing"#,
            None,
        ),
        // JSON, but no object. serde would read the second one.
        ("[1,2,3]", None),
        (r#"["hello",1,"mcp","x"]"#, None),
        (r#""hello""#, None),
        ("7", None),
        ("null", None),
        // An object, but no message, without an id that can be used.
        ("{}", None),
        (r#"{"type":"format_disk"}"#, None),
        (r#"{"type":"call","tool":{"type":"list_panes"}}"#, None),
        (
            r#"{"type":"call","id":-1,"tool":{"type":"list_panes"}}"#,
            None,
        ),
        (
            r#"{"type":"call","id":1.5,"tool":{"type":"list_panes"}}"#,
            None,
        ),
        (
            r#"{"type":"call","id":"9","tool":{"type":"list_panes"}}"#,
            None,
        ),
        (
            r#"{"type":"call","id":null,"tool":{"type":"list_panes"}}"#,
            None,
        ),
        (
            r#"{"type":"call","id":18446744073709551616,"tool":{"type":"list_panes"}}"#,
            None,
        ),
        // An object, but no message, with an id.
        (r#"{"id":12}"#, Some(12)),
        (r#"{"type":"shutdown","id":12}"#, Some(12)),
        (
            r#"{"type":"call","id":9,"tool":{"type":"format_disk"}}"#,
            Some(9),
        ),
        (
            r#"{"type":"call","id":9,"tool":{"type":"focus_pane","pane":1,"force":true}}"#,
            Some(9),
        ),
        (
            r#"{"type":"call","id":9,"tool":{"type":"list_panes"},"confirmed":true}"#,
            Some(9),
        ),
        (
            r#"{"type":"call","id":18446744073709551615,"tool":"list_panes"}"#,
            Some(u64::MAX),
        ),
        // The tool as a list with its fields in order.
        (r#"{"type":"call","id":4,"tool":["focus_pane",1]}"#, Some(4)),
        // A key that is none of the closed list is a message that is not
        // understood, like an unknown tool.
        (
            r#"{"type":"call","id":5,"tool":{"type":"send_key","pane":1,"key":"enter"}}"#,
            Some(5),
        ),
        (
            r#"{"type":"call","id":6,"tool":{"type":"send_key","pane":1,"key":"Up"}}"#,
            Some(6),
        ),
        (
            r#"{"type":"call","id":7,"tool":{"type":"send_key","pane":1}}"#,
            Some(7),
        ),
        // A text size is a number, a name is given with the pane it is
        // for, and who waits is read without arguments.
        (
            r#"{"type":"call","id":8,"tool":{"type":"set_text_size","size":"16"}}"#,
            Some(8),
        ),
        (
            r#"{"type":"call","id":10,"tool":{"type":"name_pane","name":"x"}}"#,
            Some(10),
        ),
        (
            r#"{"type":"call","id":11,"tool":{"type":"read_inbox","pane":1}}"#,
            Some(11),
        ),
    ];

    for &(line, id) in cases {
        let mut client = Client::admitted(&setup.path).await;

        let answer = client.ask(line).await;

        assert_refused(&answer, id, "protocol");
        // Nothing of the line comes back.
        let message = answer["message"].as_str().unwrap();
        for piece in ["format_disk", "shutdown", "force", "trailing", "not json"] {
            assert!(!message.contains(piece), "{message}");
        }
        assert!(client.is_closed().await, "{line}");
    }
    assert!(setup.gate.calls().is_empty());
}

#[tokio::test]
async fn a_line_of_many_values_is_refused_without_being_read_as_json() {
    let setup = serve();
    // Sixty-five commas outside of strings, in a line that is no JSON at
    // all: the answer says "no message", not "no JSON object".
    let crowded = format!("{}!", "1,".repeat(65));
    let mut client = Client::admitted(&setup.path).await;
    let no_message = client.ask(&crowded).await;
    assert_refused(&no_message, None, "protocol");
    assert!(client.is_closed().await);

    let mut client = Client::admitted(&setup.path).await;
    let no_object = client.ask("1,!").await;
    assert_refused(&no_object, None, "protocol");
    assert_ne!(no_message["message"], no_object["message"]);

    // Commas inside of a text do not count.
    let text = ",".repeat(1000);
    let written = serde_json::to_string(&ClientMessage::Call {
        id: 1,
        tool: Tool::WriteText {
            pane: 1,
            text: format!("say \"{text}\" \\"),
        },
    })
    .unwrap();
    let mut client = Client::admitted(&setup.path).await;
    assert_eq!(client.ask(&written).await, done(1));
}

#[tokio::test]
async fn an_empty_line_is_ignored() {
    let setup = serve();
    let mut client = Client::connect(&setup.path).await;

    client.send_line("").await;
    client.send_line("\r").await;
    client.send_line(HELLO).await;
    assert_eq!(client.line().await.as_deref(), Some(WELCOME));

    client.send_line("").await;
    client.send_line(" \t").await;
    assert_eq!(client.ask(&call(1, LIST)).await, done(1));
    // A client may end its lines with a carriage return and a line feed.
    assert_eq!(client.ask(&format!("{}\r", call(2, LIST))).await, done(2));
    assert_eq!(setup.gate.calls(), [1, 2]);
}

/// A call of `write_text` that is `length` bytes long as a line, with its
/// line break, and the length of its text.
fn write_text_of(id: u64, length: usize) -> (Vec<u8>, usize) {
    let start =
        format!(r#"{{"type":"call","id":{id},"tool":{{"type":"write_text","pane":1,"text":""#);
    let end = r#""}}"#;
    let text = length - start.len() - end.len();
    let mut line = Vec::with_capacity(length + 1);
    line.extend_from_slice(start.as_bytes());
    line.resize(start.len() + text, b'x');
    line.extend_from_slice(end.as_bytes());
    assert_eq!(line.len(), length);
    line.push(b'\n');
    (line, text)
}

#[tokio::test]
async fn the_longest_line_is_taken_and_one_byte_more_is_not() {
    // Needs about 30 MiB: a line of 4 MiB here, the same in the server
    // (whose buffer may have grown to twice that), its text once more while
    // it is parsed and for as long as the fake gate keeps it.
    let setup = serve();
    let mut client = Client::admitted(&setup.path).await;

    let (longest, text_length) = write_text_of(1, MAX_LINE);
    client.writer.write_all(&longest).await.unwrap();
    drop(longest);

    assert_eq!(client.answer().await, done(1));
    {
        let asked = setup.gate.asked.lock().unwrap();
        let Some(Asked::Call {
            tool: Tool::WriteText { text, .. },
            ..
        }) = asked.last()
        else {
            panic!("the text did not reach the gate");
        };
        assert_eq!(text.len(), text_length);
        assert!(text.bytes().all(|byte| byte == b'x'));
    }

    let (too_long, _) = write_text_of(2, MAX_LINE + 1);
    // The server stops reading as soon as the line is too long, so its end
    // may not be taken any more.
    let _ = timeout(PATIENCE, client.writer.write_all(&too_long))
        .await
        .expect("taken or refused in time");
    drop(too_long);

    let answer = client.answer().await;
    assert_refused(&answer, None, "protocol");
    assert!(client.is_closed().await);
    assert_eq!(setup.gate.calls(), [1]);
    // The server is still there for others.
    Client::admitted(&setup.path).await;
}

#[tokio::test]
async fn a_line_without_end_is_refused_before_the_hello_as_well() {
    // Needs about 10 MiB. The patience for the hello is long here, so that
    // the line is refused for its length and not for its time.
    let setup = serve_with(Limits {
        hello_patience: PATIENCE,
        ..Limits::default()
    });
    let mut client = Client::connect(&setup.path).await;
    let flood = vec![b'x'; MAX_LINE + 1];

    let _ = timeout(PATIENCE, client.writer.write_all(&flood))
        .await
        .expect("taken or refused in time");

    let answer = client.answer().await;
    assert_refused(&answer, None, "protocol");
    assert!(client.is_closed().await);
    assert!(setup.gate.asked().is_empty());
}

#[tokio::test]
async fn an_answer_of_the_gate_that_does_not_carry_the_id_is_not_passed_on() {
    let setup = serve();
    let wrong = [
        ServerMessage::Done {
            id: 99,
            changed: None,
        },
        ServerMessage::Content {
            id: 0,
            pane: 1,
            text: "what another call has read".into(),
            complete: true,
            marker: None,
            blanked: 0,
        },
        ServerMessage::Refused {
            id: None,
            code: RefusalCode::Level,
            message: "of another call".into(),
            level: None,
        },
        // What another call has learned of an agent.
        ServerMessage::Agent {
            id: 0,
            pane: 1,
            known: true,
            agent: Some(AgentInfo {
                kind: AgentKind::ClaudeCode,
                directory: Some("/home/u/another".into()),
            }),
        },
        // Who waits, as another call was told.
        ServerMessage::Inbox {
            id: 0,
            waiting: vec![WaitingInfo {
                pane: 1,
                agent: AgentKind::ClaudeCode,
                host: "another".into(),
            }],
        },
        welcome(),
    ];
    let mut client = Client::admitted(&setup.path).await;

    for (id, answer) in (1..).zip(wrong) {
        setup.gate.say(answer);

        let got = client.ask(&call(id, READ)).await;

        assert_refused(&got, Some(id), "busy");
        assert!(!got.to_string().contains("another"), "{got}");
    }

    // The connection goes on.
    assert_eq!(client.ask(&call(10, LIST)).await, done(10));
    assert_eq!(setup.gate.calls(), [1, 2, 3, 4, 5, 6, 10]);
}

#[tokio::test]
async fn an_answer_that_is_longer_than_a_line_may_be_is_not_sent() {
    // Needs about 30 MiB: an answer of 4 MiB in the gate, as a line in the
    // server and as a line here, twice in a row.
    let setup = serve();
    let content = |id, length| ServerMessage::Content {
        id,
        pane: 3,
        text: "x".repeat(length),
        complete: true,
        marker: None,
        blanked: 0,
    };
    let frame = serde_json::to_string(&content(1, 0)).unwrap().len();
    let mut client = Client::admitted(&setup.path).await;

    // A line of exactly the greatest length goes out.
    setup.gate.say(content(1, MAX_LINE - frame));
    client.send_line(&call(1, READ)).await;
    let line = client.line().await.expect("an answer");
    assert_eq!(line.len(), MAX_LINE + 1);
    assert!(line.ends_with("\"complete\":true}\n"));
    drop(line);

    // One byte more does not. The client is told so under the id of its
    // call, and the connection goes on.
    setup.gate.say(content(2, MAX_LINE - frame + 1));
    let answer = client.ask(&call(2, READ)).await;
    assert_refused(&answer, Some(2), "busy");
    assert_eq!(client.ask(&call(3, LIST)).await, done(3));
}

#[tokio::test]
async fn the_content_of_a_pane_stays_one_line() {
    let setup = serve();
    let text = "$ ls\nCargo.toml\r\n\"quoted\" back\\slash\ttab\u{2028}line\u{2029}paragraph\
        \u{85}next\u{0}nul\u{1b}[0m \u{7f} end\n";
    let content = ServerMessage::Content {
        id: 1,
        pane: 3,
        text: text.into(),
        complete: true,
        marker: None,
        blanked: 0,
    };
    setup.gate.say(content.clone());
    let mut client = Client::admitted(&setup.path).await;

    client.send_line(&call(1, READ)).await;
    let line = client.line().await.expect("an answer");

    assert!(line.ends_with('\n'));
    assert_eq!(line.matches('\n').count(), 1, "{line:?}");
    assert!(!line.contains('\r'), "{line:?}");
    assert_eq!(
        serde_json::from_str::<ServerMessage>(&line).unwrap(),
        content
    );
    // The next message begins where it should.
    assert_eq!(client.ask(&call(2, LIST)).await, done(2));

    // The same on the way in: the text of a call reaches the gate as the
    // client meant it.
    let tool = Tool::WriteText {
        pane: 3,
        text: text.into(),
    };
    let written = serde_json::to_string(&ClientMessage::Call {
        id: 3,
        tool: tool.clone(),
    })
    .unwrap();
    assert!(!written.contains('\n'));
    assert_eq!(client.ask(&written).await, done(3));
    let asked = setup.gate.asked();
    assert!(
        matches!(asked.last(), Some(Asked::Call { id: 3, tool: reached, .. }) if *reached == tool),
        "{:?}",
        asked.last()
    );
}

// ---------------------------------------------------------------------------
// The limits of a connection.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_client_beyond_the_limit_is_told_and_turned_away() {
    let setup = serve_with(Limits {
        connections: 2,
        ..Limits::default()
    });
    let mut first = Client::admitted(&setup.path).await;
    // One that has not said hello has no place, and takes nobody's.
    let _silent = Client::connect(&setup.path).await;
    let second = Client::admitted(&setup.path).await;

    let mut third = Client::connect(&setup.path).await;
    let answer = third.ask(HELLO).await;

    assert_refused(&answer, None, "busy");
    assert!(third.is_closed().await);
    // Those who are in are served as before.
    assert_eq!(first.ask(&call(1, LIST)).await, done(1));

    // A place is free again when a client has left.
    drop(second);
    let mut fourth = admitted_in_time(&setup.path).await;
    assert_eq!(fourth.ask(&call(1, LIST)).await, done(1));
    assert_eq!(setup.gate.calls(), [1, 1]);
}

/// Finding M2 of the review of 27 December 2026: four connections that said
/// nothing kept every client out, and each newcomer without a key could send
/// one away. Fails if a place is taken before the hello, if a silent
/// connection asks a client to leave, or if a full room turns the newcomer
/// away in the place of the oldest.
#[tokio::test]
async fn connections_that_say_nothing_keep_nobody_out_and_send_nobody_away() {
    let setup = serve_with(Limits {
        connections: 1,
        knocking: 3,
        // Long: what goes here goes for a newcomer.
        hello_patience: PATIENCE,
        ..yielding_at_once()
    });
    let mut silent = Vec::new();
    for _ in 0..3 {
        silent.push(Client::connect(&setup.path).await);
    }
    let mut inside = Client::admitted(&setup.path).await;
    // The one that stood there longest went for it.
    assert!(silent.remove(0).is_closed().await);
    for _ in 0..10 {
        silent.push(Client::connect(&setup.path).await);
    }
    // Although it has never called and is silent, it was asked by nobody.
    assert_eq!(inside.ask(&call(1, LIST)).await, done(1));
    assert_eq!(setup.gate.gave_way(), Vec::<u64>::new());
    assert!(setup.gate.no_hellos.load(Ordering::SeqCst) >= 1);
}

/// Limits under which a client that never called gives way at once and one
/// that has called never does: what decides is then the order of what the
/// test did, not how long anything took.
fn yielding_at_once() -> Limits {
    Limits {
        yield_after: Duration::ZERO,
        yield_after_calls: Duration::from_secs(3600),
        yield_pause: Duration::ZERO,
        ..Limits::default()
    }
}

/// Finding L5 of the audit of 24 December 2026: a silent client kept its
/// place for ever, and four of them kept everybody else out. Finding GF-M3
/// of the review: only a client that never made a call gives way after a
/// short silence; one that has worked keeps its place much longer. Fails
/// if `accept` no longer asks `Seats::ask_one_to_leave` when no place is
/// free, or if `Seats` asks a client that has called as soon as one that
/// has not.
#[tokio::test]
async fn a_client_that_never_called_gives_its_place_and_one_that_has_called_keeps_it() {
    let setup = serve_with(Limits {
        connections: 2,
        ..yielding_at_once()
    });
    let mut idle = Client::admitted(&setup.path).await;
    let mut working = Client::admitted(&setup.path).await;
    // The second one has made a call: it is no longer one that never did.
    assert_eq!(working.ask(&call(1, LIST)).await, done(1));

    let mut third = Client::admitted(&setup.path).await;

    // The one that never called went without a word, and the gate was told
    // that it gave way: connection 1.
    assert!(idle.is_closed().await);
    assert_eq!(setup.gate.gave_way(), [1]);
    assert_eq!(working.ask(&call(2, LIST)).await, done(2));
    assert_eq!(third.ask(&call(1, LIST)).await, done(1));

    // Both that are left have called: nobody gives way for a fourth.
    let mut fourth = Client::connect(&setup.path).await;
    assert_refused(&fourth.ask(HELLO).await, None, "busy");
    assert!(fourth.is_closed().await);
    assert_eq!(setup.gate.gave_way(), [1]);
    assert_eq!(working.ask(&call(3, LIST)).await, done(3));
}

/// At most one client is asked to give way in the pause: a process that
/// connects again and again does not empty the places. Fails if
/// `Seats::ask_one_to_leave` forgets when it last asked.
#[tokio::test]
async fn only_one_client_gives_way_within_the_pause() {
    let setup = serve_with(Limits {
        connections: 2,
        yield_pause: Duration::from_secs(3600),
        ..yielding_at_once()
    });
    let mut first = Client::admitted(&setup.path).await;
    let mut second = Client::admitted(&setup.path).await;

    let _third = Client::admitted(&setup.path).await;
    let mut fourth = Client::connect(&setup.path).await;

    // The first gave way for the third; the second keeps its place although
    // it never called, and the fourth is turned away.
    assert_refused(&fourth.ask(HELLO).await, None, "busy");
    assert!(first.is_closed().await);
    assert_eq!(setup.gate.gave_way(), [1]);
    assert_eq!(second.ask(&call(1, LIST)).await, done(1));
}

/// A client inside a call never gives way, however long the call takes.
#[tokio::test]
async fn a_client_inside_a_call_keeps_its_place() {
    let mut setup = serve_with(Limits {
        connections: 1,
        yield_after_calls: Duration::ZERO,
        ..yielding_at_once()
    });
    let release = setup.gate.hold();
    let mut busy = Client::admitted(&setup.path).await;
    busy.send_line(&call(1, ENTER)).await;
    // The call has reached the gate and waits there.
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(1));

    let mut late = Client::connect(&setup.path).await;
    assert_refused(&late.ask(HELLO).await, None, "busy");

    release
        .send(ServerMessage::Done {
            id: 1,
            changed: None,
        })
        .unwrap();
    assert_eq!(busy.answer().await, done(1));
    assert_eq!(setup.gate.gave_way(), Vec::<u64>::new());
}

/// `mimir mcp` finds that Mimir closed its connection before it sends the
/// next call, and opens a new one: giving way costs an agent no call.
/// Fails if `SocketConnection::is_open` says yes for a closed socket.
#[tokio::test]
async fn the_adapter_sees_that_its_connection_was_closed_before_it_sends() {
    let setup = serve_with(Limits {
        connections: 1,
        yield_after_calls: Duration::ZERO,
        ..yielding_at_once()
    });
    let path = setup.path.clone();
    let mut silent = tokio::task::spawn_blocking(move || {
        let mut connection = SocketConnection::connect(&path).expect("connected");
        let hello = ClientMessage::Hello {
            protocol: PROTOCOL,
            role: "mcp".to_owned(),
            name: "claude-code".to_owned(),
            key: None,
        };
        connection.send(&hello).expect("welcome");
        connection
    })
    .await
    .unwrap();
    assert!(silent.is_open());
    // Open still means usable: the socket blocks again afterwards.
    let (answered, mut silent) = tokio::task::spawn_blocking(move || {
        let list = ClientMessage::Call {
            id: 1,
            tool: Tool::ListPanes {},
        };
        let answered = silent.send(&list).is_ok();
        (answered, silent)
    })
    .await
    .unwrap();
    assert!(answered);

    // The newcomer has its welcome only once the place was given: by then
    // the server has closed the other connection.
    let mut newcomer = Client::admitted(&setup.path).await;

    // The silent one gave its place, and can tell without sending.
    let open = tokio::task::spawn_blocking(move || silent.is_open())
        .await
        .unwrap();
    assert!(!open);
    assert_eq!(newcomer.ask(&call(1, LIST)).await, done(1));
}

#[tokio::test]
async fn a_client_that_is_silent_for_too_long_is_disconnected() {
    let mut setup = serve_with(Limits {
        idle_patience: Duration::from_millis(500),
        ..Limits::default()
    });
    let release = setup.gate.hold();
    let mut client = Client::admitted(&setup.path).await;

    // The time a call takes is the gate's and not the client's.
    client.send_line(&call(1, ENTER)).await;
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(1));
    sleep(Duration::from_millis(1000)).await;
    release
        .send(ServerMessage::Done {
            id: 1,
            changed: None,
        })
        .unwrap();
    assert_eq!(client.answer().await, done(1));

    // Silent from here on: disconnected without a word.
    let silent_since = Instant::now();
    assert!(client.is_closed().await);
    assert!(silent_since.elapsed() >= Duration::from_millis(250));
}

#[tokio::test]
async fn a_client_that_does_not_read_is_disconnected() {
    // Takes a little longer than the ten seconds a client has to accept a
    // line. Needs about 10 MiB.
    let setup = serve();
    let length = 2 << 20;
    setup.gate.say(ServerMessage::Content {
        id: 1,
        pane: 3,
        text: "x".repeat(length),
        complete: true,
        marker: None,
        blanked: 0,
    });
    let mut client = Client::admitted(&setup.path).await;
    client.send_line(&call(1, READ)).await;

    // Far more than fits between the two without being read, and nobody
    // reads.
    sleep(Duration::from_secs(12)).await;

    let mut rest = Vec::new();
    let _ = timeout(PATIENCE, client.reader.read_to_end(&mut rest))
        .await
        .expect("the server has closed the connection");
    assert!(rest.len() < length, "the whole answer arrived");
    assert!(!rest.contains(&b'\n'));
    // The server is still there for others.
    let mut other = Client::admitted(&setup.path).await;
    assert_eq!(other.ask(&call(1, LIST)).await, done(1));
}

// ---------------------------------------------------------------------------
// A client that is gone.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_client_that_disappears_takes_its_waiting_call_with_it() {
    let mut setup = serve();
    let _never = setup.gate.hold();
    let mut client = Client::admitted(&setup.path).await;
    client.send_line(&call(7, ENTER)).await;
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(7));

    drop(client);

    assert_eq!(next_held(&mut setup.held).await, Held::Dropped(7));
}

#[tokio::test]
async fn a_client_that_has_sent_ahead_and_disappears_takes_its_call_with_it() {
    let mut setup = serve();
    let _never = setup.gate.hold();
    let mut client = Client::admitted(&setup.path).await;
    client.send_line(&call(7, ENTER)).await;
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(7));

    // A further call arrives while the first one waits. It is not read,
    // and the server still notices when the client goes.
    client.send_line(&call(8, ENTER)).await;
    sleep(A_WHILE).await;
    assert_eq!(setup.gate.calls(), [7]);
    drop(client);

    assert_eq!(next_held(&mut setup.held).await, Held::Dropped(7));
    sleep(A_WHILE).await;
    assert_eq!(setup.gate.calls(), [7]);
}

#[tokio::test]
async fn a_client_that_closes_its_writing_side_is_gone() {
    let mut setup = serve();
    let _never = setup.gate.hold();
    let mut client = Client::admitted(&setup.path).await;
    client.send_line(&call(7, ENTER)).await;
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(7));

    client.writer.shutdown().await.unwrap();

    assert_eq!(next_held(&mut setup.held).await, Held::Dropped(7));
    assert!(client.is_closed().await);
}

// ---------------------------------------------------------------------------
// Who is connected.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_clients_that_are_connected_are_listed() {
    let setup = serve_with(ticking());
    let mut watch = setup.server.watch_clients();
    assert!(setup.server.clients().is_empty());
    assert!(watch.borrow().is_empty());

    // A client that has not said hello is not in the list.
    let mut agent = Client::connect(&setup.path).await;
    sleep(A_WHILE).await;
    assert!(setup.server.clients().is_empty());
    assert!(!watch.has_changed().unwrap());

    // An admitted one is, in the name and role the gate gave it and with
    // the time of its admission.
    agent
        .send_line(r#"{"type":"hello","protocol":1,"role":"built_in","name":"agent"}"#)
        .await;
    assert_eq!(agent.line().await.as_deref(), Some(WELCOME));
    let first = Connected {
        client: ClientInfo {
            role: Role::BuiltIn,
            name: "gate:agent".into(),
        },
        since: T0,
    };
    assert_eq!(setup.server.clients(), std::slice::from_ref(&first));
    timeout(PATIENCE, watch.changed())
        .await
        .expect("the list changes in time")
        .expect("the server is there");
    assert_eq!(*watch.borrow_and_update(), std::slice::from_ref(&first));

    // In the order they came.
    let mut adapter = Client::admitted(&setup.path).await;
    let second = Connected {
        client: ClientInfo {
            role: Role::Mcp,
            name: "gate:claude-code".into(),
        },
        since: T0 + 1000,
    };
    assert_eq!(setup.server.clients(), [first, second.clone()]);
    assert_eq!(setup.server.watch_clients().borrow().len(), 2);

    // A client that goes leaves the list.
    drop(agent);
    let left = list_becomes(&mut watch, |list| list.len() == 1).await;
    assert_eq!(left, [second]);
    assert_eq!(setup.server.clients(), left);

    // One that the server disconnects leaves it as well.
    assert_refused(&adapter.ask(HELLO).await, None, "protocol");
    assert!(adapter.is_closed().await);
    assert!(list_becomes(&mut watch, |list| list.is_empty())
        .await
        .is_empty());
    assert!(setup.server.clients().is_empty());
}

#[tokio::test]
async fn a_client_that_was_not_admitted_is_never_listed() {
    let setup = serve_with(Limits {
        connections: 1,
        ..ticking()
    });
    let mut watch = setup.server.watch_clients();
    setup.gate.refuse(ServerMessage::Refused {
        id: None,
        code: RefusalCode::Disabled,
        message: "switched off".into(),
        level: None,
    });

    // Refused by the gate.
    let mut refused = Client::connect(&setup.path).await;
    assert_refused(&refused.ask(HELLO).await, None, "disabled");
    assert!(refused.is_closed().await);
    // No message at all.
    let mut wrong = Client::connect(&setup.path).await;
    assert_refused(&wrong.ask("not json").await, None, "protocol");
    assert!(wrong.is_closed().await);

    assert!(setup.server.clients().is_empty());
    assert!(!watch.has_changed().unwrap());
    assert!(watch.borrow_and_update().is_empty());
}

#[tokio::test]
async fn the_list_is_empty_after_the_server_was_closed() {
    let setup = serve();
    let mut watch = setup.server.watch_clients();
    let _first = Client::admitted(&setup.path).await;
    let _second = Client::admitted(&setup.path).await;
    assert_eq!(setup.server.clients().len(), 2);

    timeout(PATIENCE, setup.server.close())
        .await
        .expect("closes in time");

    assert!(watch.borrow_and_update().is_empty());
}

#[tokio::test]
async fn disconnecting_all_ends_every_connection_and_the_server_goes_on() {
    let mut setup = serve();
    let mut watch = setup.server.watch_clients();
    let _never = setup.gate.hold();
    let mut waiting = Client::admitted(&setup.path).await;
    let mut idle = Client::admitted(&setup.path).await;
    let mut unknown = Client::connect(&setup.path).await;
    waiting.send_line(&call(4, ENTER)).await;
    assert_eq!(next_held(&mut setup.held).await, Held::Waiting(4));
    assert_eq!(setup.server.clients().len(), 2);

    setup.server.disconnect_all();

    // The call that waits is dropped, and every client is disconnected
    // without a word: the one in a call, the idle one and the one that has
    // not said hello.
    assert_eq!(next_held(&mut setup.held).await, Held::Dropped(4));
    assert!(waiting.is_closed().await);
    assert!(idle.is_closed().await);
    assert!(unknown.is_closed().await);
    assert!(list_becomes(&mut watch, |list| list.is_empty())
        .await
        .is_empty());
    assert!(setup.server.clients().is_empty());

    // The server goes on listening, and a new client is asked at the gate
    // like anyone.
    let mut next = Client::admitted(&setup.path).await;
    assert_eq!(next.ask(&call(1, LIST)).await, done(1));
    assert_eq!(setup.server.clients().len(), 1);
    assert_eq!(setup.gate.calls(), [4, 1]);

    // And it can be done again.
    setup.server.disconnect_all();
    assert!(next.is_closed().await);
    assert!(list_becomes(&mut watch, |list| list.is_empty())
        .await
        .is_empty());
}

// ---------------------------------------------------------------------------
// The whole way.
// ---------------------------------------------------------------------------

/// The client of `mimir mcp` reads and writes on its own thread without
/// tokio, so the server needs threads of its own here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_adapter_of_an_agent_reaches_the_gate() {
    // The socket where the adapter looks for it.
    let directory = private_directory();
    let runtime_directory = directory
        .path()
        .to_str()
        .expect("a path in UTF-8")
        .to_owned();
    let path = socket_path(|name| (name == "XDG_RUNTIME_DIR").then(|| runtime_directory.clone()))
        .expect("a path for the socket");
    let home = path.parent().unwrap();
    std::fs::create_dir(home).unwrap();
    std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (gate, _held) = Gate::new();
    let opened = ServerMessage::Opened {
        id: 1,
        pane: 5,
        auto_mode: false,
        boxed: false,
    };
    gate.say(opened.clone());
    let server = AccessServer::bind(&path, gate.clone()).expect("the server starts");

    let hello = ClientMessage::Hello {
        protocol: PROTOCOL,
        role: "mcp".into(),
        name: "claude-code".into(),
        key: None,
    };
    let tool = Tool::OpenPane {
        beside: Some(3),
        side: Some(Side::Right),
        name: None,
    };
    let open = ClientMessage::Call {
        id: 1,
        tool: tool.clone(),
    };
    let where_to = path.clone();
    let client = tokio::task::spawn_blocking(move || {
        let mut connection = SocketConnection::connect(&where_to)?;
        let welcomed = connection.send(&hello)?;
        let answer = connection.send(&open)?;
        Ok::<_, std::io::Error>((welcomed, answer))
    });
    let (welcomed, answer) = timeout(PATIENCE, client)
        .await
        .expect("the client is done in time")
        .expect("the client does not panic")
        .expect("the client reaches the server");

    assert_eq!(welcomed, welcome());
    assert_eq!(answer, opened);
    assert_eq!(
        gate.asked(),
        [
            Asked::Hello {
                protocol: PROTOCOL,
                role: "mcp".into(),
                name: "claude-code".into(),
            },
            Asked::Call {
                client: ClientInfo {
                    role: Role::Mcp,
                    name: "gate:claude-code".into(),
                },
                id: 1,
                tool,
            },
        ]
    );
    timeout(PATIENCE, server.close())
        .await
        .expect("closes in time");
    assert!(!path.exists());
}

/// A gate that notes on which connection each call came and which ended.
#[derive(Default)]
struct Numbers {
    calls: Mutex<Vec<u64>>,
    left: Mutex<Vec<u64>>,
}

impl Service for Numbers {
    fn hello(
        &self,
        _protocol: u32,
        role: &str,
        name: &str,
    ) -> Result<(ClientInfo, ServerMessage), ServerMessage> {
        Ok((admitted(role, name), welcome()))
    }

    fn hello_from<'a>(
        &'a self,
        knock: &'a Knock<'a>,
    ) -> Reply<'a, Result<(ClientInfo, ServerMessage), ServerMessage>> {
        Box::pin(async move { self.hello(knock.protocol, knock.role, knock.name) })
    }

    fn no_place(&self, _connection: u64, _client: &ClientInfo) -> ServerMessage {
        ServerMessage::Refused {
            id: None,
            code: RefusalCode::Busy,
            message: "no place".into(),
            level: None,
        }
    }

    fn ended(&self, _connection: u64) -> Reply<'_, ()> {
        Box::pin(std::future::pending())
    }

    fn call<'a>(&'a self, client: &'a ClientInfo, id: u64, tool: Tool) -> Reply<'a, ServerMessage> {
        // No client of the server comes without its connection.
        self.call_from(0, client, id, tool)
    }

    fn call_from<'a>(
        &'a self,
        connection: u64,
        _client: &'a ClientInfo,
        id: u64,
        _tool: Tool,
    ) -> Reply<'a, ServerMessage> {
        self.calls.lock().unwrap().push(connection);
        Box::pin(async move { ServerMessage::Done { id, changed: None } })
    }

    fn left(&self, connection: u64) {
        self.left.lock().unwrap().push(connection);
    }
}

/// Two clients say the same of themselves. The gate tells them apart by
/// their connections, and hears of the end of each.
#[tokio::test]
async fn the_gate_is_told_the_connection_of_each_call_and_when_it_ends() {
    let directory = private_directory();
    let path = directory.path().join("control.sock");
    let gate = Arc::new(Numbers::default());
    let server = AccessServer::bind(&path, gate.clone()).expect("the server starts");
    let mut watch = server.watch_clients();

    let list = r#"{"type":"list_panes"}"#;
    let mut first = Client::admitted(&path).await;
    let mut second = Client::admitted(&path).await;
    assert_eq!(first.ask(&call(1, list)).await, done(1));
    assert_eq!(second.ask(&call(1, list)).await, done(1));
    assert_eq!(first.ask(&call(2, list)).await, done(2));
    let calls = gate.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0], calls[2]);
    assert_ne!(calls[0], calls[1]);
    assert!(!calls.contains(&0), "zero is no connection: {calls:?}");
    assert!(gate.left.lock().unwrap().is_empty());

    drop(first);
    list_becomes(&mut watch, |list| list.len() == 1).await;
    // A new one never gets the number of one that ended.
    let mut third = Client::admitted(&path).await;
    assert_eq!(third.ask(&call(1, list)).await, done(1));
    let third_is = *gate.calls.lock().unwrap().last().unwrap();
    assert!(!calls.contains(&third_is), "{third_is}: {calls:?}");

    drop(second);
    drop(third);
    timeout(PATIENCE, server.close())
        .await
        .expect("closes in time");
    let mut left = gate.left.lock().unwrap().clone();
    left.sort_unstable();
    let mut all = vec![calls[0], calls[1], third_is];
    all.sort_unstable();
    assert_eq!(left, all);
}

// ---------------------------------------------------------------------------
// The process at the other end (`mimir_core::peer_lineage`; docs/SPEC.md,
// "Isolation: was über ein Terminal hinaus gilt", T10).
// ---------------------------------------------------------------------------

/// A look at the peers that says what the test tells it to, and keeps who
/// was looked at.
struct Peers {
    isolations: AtomicU64,
    away: std::sync::atomic::AtomicBool,
    looked_at: Mutex<Vec<Option<u32>>>,
}

impl Peers {
    fn new(away: bool) -> Arc<Self> {
        Arc::new(Self {
            isolations: AtomicU64::new(0),
            away: std::sync::atomic::AtomicBool::new(away),
            looked_at: Mutex::new(Vec::new()),
        })
    }

    fn looked_at(&self) -> Vec<Option<u32>> {
        self.looked_at.lock().unwrap().clone()
    }
}

impl mimir_core::peer_lineage::PeerCheck for Peers {
    fn isolations(&self) -> u64 {
        self.isolations.load(Ordering::SeqCst)
    }

    fn turns_away(&self, pid: Option<u32>) -> mimir_core::peer_lineage::Checked<'_> {
        self.looked_at.lock().unwrap().push(pid);
        let away = self.away.load(Ordering::SeqCst);
        Box::pin(async move { away })
    }
}

fn serve_looking_at(peers: &Arc<Peers>) -> Setup {
    serve_with(Limits {
        peers: Some(peers.clone()),
        ..Limits::default()
    })
}

/// Fails if the server greets a client before it has looked at its
/// process (in `serve`, take out the look before `greet`), or looks at
/// another process than the one at the other end.
#[tokio::test]
async fn a_peer_that_is_turned_away_is_closed_without_a_word_and_never_reaches_the_gate() {
    let peers = Peers::new(true);
    let setup = serve_looking_at(&peers);
    let mut client = Client::connect(&setup.path).await;

    client.send_line(HELLO).await;

    assert!(client.is_closed().await);
    assert_eq!(setup.gate.asked(), []);
    // The process at the other end is this test.
    assert_eq!(peers.looked_at(), [Some(std::process::id())]);
}

/// Fails if a client is looked at once, when it connects, and never again
/// (in `serve`, take out the look before a call): a program whose pane the
/// user isolates afterwards went on as a client.
#[tokio::test]
async fn a_client_is_looked_at_again_before_its_next_call_once_a_pane_was_isolated() {
    let peers = Peers::new(false);
    let setup = serve_looking_at(&peers);
    let mut client = Client::admitted(&setup.path).await;
    assert_eq!(client.ask(&call(1, LIST)).await, done(1));
    assert_eq!(client.ask(&call(2, LIST)).await, done(2));
    // Looked at once: nothing was isolated in between.
    assert_eq!(peers.looked_at().len(), 1);

    // The user isolates the pane the client runs in.
    peers.away.store(true, Ordering::SeqCst);
    peers.isolations.fetch_add(1, Ordering::SeqCst);
    client.send_line(&call(3, LIST)).await;

    assert!(client.is_closed().await);
    assert_eq!(setup.gate.calls(), [1, 2], "the call reached the gate");
    assert_eq!(peers.looked_at().len(), 2);
}

/// Another pane was isolated, not the client's: it is looked at again and
/// stays.
#[tokio::test]
async fn a_client_outside_of_the_isolated_pane_stays_after_the_second_look() {
    let peers = Peers::new(false);
    let setup = serve_looking_at(&peers);
    let mut client = Client::admitted(&setup.path).await;

    peers.isolations.fetch_add(1, Ordering::SeqCst);

    assert_eq!(client.ask(&call(1, LIST)).await, done(1));
    assert_eq!(client.ask(&call(2, LIST)).await, done(2));
    assert_eq!(peers.looked_at().len(), 2);
    assert_eq!(setup.gate.calls(), [1, 2]);
}

/// A look that takes until the test lets it go.
struct Slow(tokio::sync::Semaphore);

impl mimir_core::peer_lineage::PeerCheck for Slow {
    fn isolations(&self) -> u64 {
        0
    }

    fn turns_away(&self, _pid: Option<u32>) -> mimir_core::peer_lineage::Checked<'_> {
        Box::pin(async move {
            let _ = self.0.acquire().await;
            false
        })
    }
}

/// Finding M5 of the review of 27 December 2026: while a client was looked
/// at it stood among those that had said nothing, and a crowd of silent
/// connections sent it away at once. Fails if the look runs before the hello
/// is read, or in the room of those that have not said it.
#[tokio::test]
async fn a_client_that_is_being_looked_at_is_not_sent_away_by_a_crowd() {
    let slow = Arc::new(Slow(tokio::sync::Semaphore::new(0)));
    let setup = serve_with(Limits {
        peers: Some(slow.clone()),
        knocking: 1,
        ..Limits::default()
    });
    let mut client = Client::connect(&setup.path).await;
    client.send_line(HELLO).await;
    // Its hello is read, and the look at it has begun.
    tokio::time::sleep(A_WHILE).await;
    let mut crowd = Vec::new();
    for _ in 0..5 {
        crowd.push(Client::connect(&setup.path).await);
    }
    // The first of the crowd has gone for the ones after it.
    assert!(crowd[0].is_closed().await);
    assert_eq!(setup.gate.asked(), [], "the gate heard before the look");

    slow.0.add_permits(1);
    assert_eq!(client.line().await.as_deref(), Some(WELCOME));
}

/// Lets everybody in, and says of a client that is in already what the test
/// lets it say, once it does.
#[derive(Default)]
struct Later {
    isolations: AtomicU64,
    /// Whether the client is to go; `None` while nobody can say yet.
    away: watch::Sender<Option<bool>>,
}

impl mimir_core::peer_lineage::PeerCheck for Later {
    fn isolations(&self) -> u64 {
        self.isolations.load(Ordering::SeqCst)
    }

    fn turns_away(&self, _pid: Option<u32>) -> mimir_core::peer_lineage::Checked<'_> {
        Box::pin(async { false })
    }

    fn turns_away_admitted(&self, _pid: Option<u32>) -> mimir_core::peer_lineage::Checked<'_> {
        let mut away = self.away.subscribe();
        Box::pin(async move {
            let said = away.wait_for(Option::is_some).await;
            !said.is_ok_and(|away| *away == Some(false))
        })
    }
}

/// Finding N8 of the second review of 27 December 2026: those that are looked
/// at for the first time have a bound, and whoever comes too much goes. A
/// client that is in has shown its key and must not go for them. Fails if the
/// server asks for it as for a newcomer (`turns_away` in the look before a
/// call).
#[tokio::test]
async fn a_client_that_is_in_is_looked_at_as_one() {
    let later = Arc::new(Later::default());
    let setup = serve_with(Limits {
        peers: Some(later.clone()),
        ..Limits::default()
    });
    let mut client = Client::admitted(&setup.path).await;
    later.away.send_replace(Some(true));
    // Nothing was isolated since: nobody looks.
    assert_eq!(client.ask(&call(1, LIST)).await, done(1));
    later.isolations.fetch_add(1, Ordering::SeqCst);
    client.send_line(&call(2, LIST)).await;
    assert!(client.is_closed().await);
    assert_eq!(setup.gate.calls(), [1]);
}

/// Finding N9 of the same review: a client kept its place for as long as the
/// look before its call took, however long it had been silent, and a client
/// with a key found no place. Fails if the client counts as inside a call
/// from the line on (`seat.heard()` before the look in `attend`), or if
/// nobody can ask it for its place while it is looked at.
#[tokio::test]
async fn a_client_that_is_looked_at_before_its_call_gives_its_place_like_a_silent_one() {
    let later = Arc::new(Later::default());
    let setup = serve_with(Limits {
        connections: 1,
        yield_after_calls: Duration::ZERO,
        peers: Some(later.clone()),
        ..yielding_at_once()
    });
    let mut waiting = Client::admitted(&setup.path).await;
    assert_eq!(waiting.ask(&call(1, LIST)).await, done(1));
    later.isolations.fetch_add(1, Ordering::SeqCst);
    waiting.send_line(&call(2, LIST)).await;
    // The line is read, and the look has begun.
    sleep(A_WHILE).await;

    let mut newcomer = Client::admitted(&setup.path).await;
    assert!(waiting.is_closed().await);
    assert_eq!(setup.gate.gave_way(), [1], "and the gate hears of it");
    assert_eq!(setup.gate.calls(), [1], "its call was not carried out");
    assert_eq!(newcomer.ask(&call(1, LIST)).await, done(1));

    // A look that ends lets the call through as ever.
    later.isolations.fetch_add(1, Ordering::SeqCst);
    newcomer.send_line(&call(2, LIST)).await;
    sleep(A_WHILE).await;
    later.away.send_replace(Some(false));
    assert_eq!(newcomer.answer().await, done(2));
}
