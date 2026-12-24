//! The test interface on a Unix socket: one line of JSON per request, one
//! per response. Only the user who started the program can reach it.
//!
//! The server is part of the test mode (`docs/SPEC.md`, "Testmodus"): it is
//! compiled, and so are these tests, only with the feature `test-mode`.
//! `ci/check.sh` runs them with it.
#![cfg(feature = "test-mode")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mimir_core::control::{ControlError, ControlServer, Handler};
use mimir_core::{Core, CoreOptions};
use mimir_proto::{ControlRequest, ControlResponse, Response, UiRequest, UiResponse};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);

/// A handler like the one of the program: requests for the core go to a
/// real core, requests for the window get a fixed answer.
fn handler() -> Handler {
    let (core, mut events) = Core::start(CoreOptions::default());
    // Nobody shows the panes here; the events still have to be taken.
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    Arc::new(move |request| {
        let core = core.clone();
        Box::pin(async move {
            match request {
                ControlRequest::Core(request) => ControlResponse::Core(core.request(request).await),
                ControlRequest::Ui(UiRequest::ReadClipboard { primary }) => {
                    ControlResponse::Ui(UiResponse::Clipboard {
                        text: Some(if primary { "primary" } else { "clipboard" }.to_owned()),
                    })
                }
                ControlRequest::Ui(_) => ControlResponse::Core(Response::Done),
            }
        })
    })
}

struct Setup {
    _directory: tempfile::TempDir,
    path: PathBuf,
    server: ControlServer,
}

/// A directory only this user can enter, like the runtime directory of a
/// login session.
fn private_directory() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    directory
}

fn serve() -> Setup {
    let directory = private_directory();
    let path = directory.path().join("control.sock");
    let server = ControlServer::bind(&path, handler()).expect("the server starts");
    Setup {
        _directory: directory,
        path,
        server,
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

    async fn send_line(&mut self, line: &str) {
        self.writer.write_all(line.as_bytes()).await.unwrap();
        self.writer.write_all(b"\n").await.unwrap();
    }

    /// The next response; `None` if the server closed the connection.
    async fn response(&mut self) -> Option<Value> {
        let mut line = String::new();
        let read = timeout(PATIENCE, self.reader.read_line(&mut line))
            .await
            .expect("a response in time");
        match read {
            Ok(read) if read > 0 => Some(serde_json::from_str(&line).expect("a line of JSON")),
            // End of file, or a reset because the server closed with unread
            // data of this client still on its way.
            _ => None,
        }
    }

    async fn request(&mut self, request: Value) -> Value {
        self.send_line(&request.to_string()).await;
        self.response().await.expect("the connection stays open")
    }
    /// Reads the screen of a pane until it contains `needle`; the program
    /// writes in its own time.
    async fn screen_shows(&mut self, pane: &Value, needle: &str) -> String {
        let mut text = String::new();
        for _ in 0..400 {
            let content = self
                .request(json!({"type": "read_pane", "pane": pane, "scope": "screen"}))
                .await;
            text = content["text"].as_str().expect("a text").to_owned();
            if text.contains(needle) {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the screen never showed {needle:?}, but {text:?}");
    }
}

#[tokio::test]
async fn a_pane_can_be_opened_written_to_and_read() {
    let setup = serve();
    let mut client = Client::connect(&setup.path).await;

    let script = "stty -echo; printf ready; read line; printf ' got:%s.' \"$line\"; read x";
    let opened = client
        .request(json!({
            "type": "open_pane",
            "command": ["/bin/sh", "-c", script],
            "columns": 80,
            "rows": 24,
        }))
        .await;
    assert_eq!(opened["type"], "pane_opened");
    let pane = opened["pane"].clone();
    assert_eq!(
        client.request(json!({"type": "list_panes"})).await,
        json!({"type": "panes", "panes": [pane]})
    );

    client.screen_shows(&pane, "ready").await;
    assert_eq!(
        client
            .request(json!({"type": "input", "pane": pane, "bytes": [104, 105, 10]}))
            .await,
        json!({"type": "done"})
    );

    assert_eq!(client.screen_shows(&pane, "got:hi.").await, "ready got:hi.");
}

#[tokio::test]
async fn requests_for_the_window_reach_the_handler() {
    let setup = serve();
    let mut client = Client::connect(&setup.path).await;

    assert_eq!(
        client.request(json!({"type": "read_clipboard"})).await,
        json!({"type": "clipboard", "text": "clipboard"})
    );
    assert_eq!(
        client
            .request(json!({"type": "read_clipboard", "primary": true}))
            .await,
        json!({"type": "clipboard", "text": "primary"})
    );
}

#[tokio::test]
async fn a_line_that_is_no_request_gets_an_error_and_the_connection_goes_on() {
    let setup = serve();
    let mut client = Client::connect(&setup.path).await;

    for line in [
        "not json",
        r#"{"type": "format_disk"}"#,
        r#"{"type": "close_pane"}"#,
        r#"[1, 2, 3]"#,
        "",
    ] {
        client.send_line(line).await;
        let response = client.response().await.expect("still connected");
        assert_eq!(response["type"], "error", "for {line:?}: {response}");
        assert_eq!(response["code"], "invalid", "for {line:?}: {response}");
    }

    assert_eq!(
        client.request(json!({"type": "list_panes"})).await,
        json!({"type": "panes", "panes": []})
    );
}

#[tokio::test]
async fn several_clients_are_served_at_once() {
    let setup = serve();
    let mut first = Client::connect(&setup.path).await;
    let mut second = Client::connect(&setup.path).await;

    // The first client has sent half a line and keeps the server waiting.
    first.writer.write_all(br#"{"type": "list_"#).await.unwrap();

    assert_eq!(
        second.request(json!({"type": "list_panes"})).await,
        json!({"type": "panes", "panes": []})
    );
    first.send_line(r#"panes"}"#).await;
    assert_eq!(
        first.response().await,
        Some(json!({"type": "panes", "panes": []}))
    );
}

#[tokio::test]
async fn a_line_without_end_is_refused_and_the_connection_closed() {
    let setup = serve();
    let mut client = Client::connect(&setup.path).await;
    // More than any request may have, and no line break.
    let chunk = vec![b'x'; 1 << 20];
    let flood = async {
        for _ in 0..40 {
            if client.writer.write_all(&chunk).await.is_err() {
                break;
            }
        }
    };
    let _ = timeout(PATIENCE, flood).await;

    let response = client.response().await;

    if let Some(response) = response {
        assert_eq!(response["code"], "invalid", "{response}");
        let mut rest = Vec::new();
        let closed = timeout(PATIENCE, client.reader.read_to_end(&mut rest)).await;
        assert!(closed.is_ok(), "the server closes the connection");
    }
    // Either way the server is still there for others.
    let mut other = Client::connect(&setup.path).await;
    assert_eq!(
        other.request(json!({"type": "list_panes"})).await,
        json!({"type": "panes", "panes": []})
    );
}

#[tokio::test]
async fn the_socket_is_for_its_owner_only() {
    let setup = serve();

    let mode = std::fs::metadata(&setup.path).unwrap().permissions().mode();

    assert_eq!(mode & 0o777, 0o600, "mode {mode:o}");
}

#[tokio::test]
async fn a_directory_that_others_can_enter_is_refused() {
    let directory = private_directory();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = directory.path().join("control.sock");

    let result = ControlServer::bind(&path, handler());

    assert!(
        matches!(result, Err(ControlError::DirectoryNotPrivate(_))),
        "{:?}",
        result.err()
    );
    assert!(!path.exists());
}

#[tokio::test]
async fn an_existing_file_is_not_taken_over() {
    let directory = private_directory();
    let path = directory.path().join("control.sock");
    std::fs::write(&path, "someone else's").unwrap();

    let result = ControlServer::bind(&path, handler());

    assert!(
        matches!(result, Err(ControlError::PathExists(_))),
        "{:?}",
        result.err()
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "someone else's");
}

#[tokio::test]
async fn a_relative_path_is_refused() {
    let result = ControlServer::bind(Path::new("control.sock"), handler());

    assert!(
        matches!(result, Err(ControlError::PathNotAbsolute(_))),
        "{:?}",
        result.err()
    );
}

#[tokio::test]
async fn closing_the_server_removes_the_socket_and_ends_the_connections() {
    let setup = serve();
    let mut client = Client::connect(&setup.path).await;
    assert_eq!(
        client.request(json!({"type": "list_panes"})).await["type"],
        "panes"
    );

    timeout(PATIENCE, setup.server.close())
        .await
        .expect("closes in time");

    assert!(!setup.path.exists());
    assert_eq!(client.response().await, None);
    assert!(UnixStream::connect(&setup.path).await.is_err());
}
