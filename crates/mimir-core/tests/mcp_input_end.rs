//! `mimir mcp` whose agent is gone while a call waits for the user
//! (finding L2 of the review of `w-auto6`; `docs/SPEC.md`, "Text und Enter
//! an einen Agenten", "Geht der Agent, geht auch sein Adapter"). A fake
//! Mimir on a real socket.

use std::io::{BufRead, BufReader, Cursor, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::thread;
use std::time::Duration;

use mimir_core::mcp::{serve, SocketConnection};
use mimir_proto::control::{Levels, ServerMessage, PROTOCOL};
use serde_json::{json, Value};

fn line_of(message: &ServerMessage) -> String {
    format!("{}\n", serde_json::to_string(message).unwrap())
}

fn call(id: u64) -> String {
    let call = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {
            "name": "send_enter",
            "arguments": {"pane": 3},
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo": {"name": "new-client", "version": "1.0"},
            },
        },
    });
    format!("{call}\n")
}

/// The input holds one call and ends, as it does when the agent ends. Mimir
/// answers after `takes`, or never. Whether Mimir saw the connection go
/// before it answered, and what the agent would have read.
fn one_call_and_the_end(takes: Option<Duration>) -> (bool, Vec<Value>) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = directory.path().join("control.sock");
    let listener = UnixListener::bind(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mimir = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let welcome = ServerMessage::Welcome {
            protocol: PROTOCOL,
            levels: Levels::default(),
            guide: "Read first.".into(),
        };
        writer.write_all(line_of(&welcome).as_bytes()).unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        // The question stands before the user now.
        let waits = takes.unwrap_or(Duration::from_secs(20));
        reader.get_ref().set_read_timeout(Some(waits)).unwrap();
        line.clear();
        let gone = matches!(reader.read_line(&mut line), Ok(0));
        if !gone {
            let done = line_of(&ServerMessage::Done {
                id: 1,
                changed: None,
            });
            writer.write_all(done.as_bytes()).unwrap();
        }
        gone
    });
    let mut output = Vec::new();
    serve(Cursor::new(call(1)), &mut output, || {
        SocketConnection::connect(&path)
    })
    .expect("the server ends when its input ends");
    let told = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (mimir.join().unwrap(), told)
}

/// The production change this fails for: the adapter outliving its agent in
/// a call, so that its question stays in the window and a yes is carried out
/// for nobody.
#[test]
fn a_call_that_waits_for_the_user_ends_with_its_agent() {
    let (gone, _) = one_call_and_the_end(None);
    assert!(gone, "Mimir sees the client go and drops the question");
}

/// The production change this fails for: a list of requests that is piped
/// in losing the answers nobody has to be asked for.
#[test]
fn an_answer_that_comes_at_once_is_still_given() {
    let (gone, told) = one_call_and_the_end(Some(Duration::from_millis(200)));
    assert!(!gone);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["result"]["structuredContent"]["done"], "send_enter");
}
