//! `mimir mcp`: an agent hears that the user is asked while its call waits
//! (`docs/SPEC.md`, "Automodus eines Panes", "Ein Aufruf, der fragt, sagt
//! das sofort"). A fake Mimir on a real socket; the rest of the protocol is
//! in `tests/mcp.rs`.

use std::io::{BufRead, BufReader, Cursor, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::thread::{self, JoinHandle};

use mimir_core::mcp::{serve, SocketConnection};
use mimir_proto::control::{Levels, RefusalCode, ServerMessage, PROTOCOL};
use serde_json::{json, Value};

fn line_of(message: &ServerMessage) -> String {
    format!("{}\n", serde_json::to_string(message).unwrap())
}

fn welcome() -> String {
    line_of(&ServerMessage::Welcome {
        protocol: PROTOCOL,
        levels: Levels::default(),
        guide: "Read first.".into(),
    })
}

fn done(id: u64) -> String {
    line_of(&ServerMessage::Done { id, changed: None })
}

fn asking(id: u64) -> String {
    line_of(&ServerMessage::Asking { id, pane: Some(3) })
}

/// Plays Mimir: each connection answers its lines with these, one each.
/// Returns the lines it read.
fn play(listener: UnixListener, connections: Vec<Vec<String>>) -> JoinHandle<Vec<Value>> {
    thread::spawn(move || {
        let mut read = Vec::new();
        for answers in connections {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            for answer in answers {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                read.push(serde_json::from_str(&line).unwrap());
                writer.write_all(answer.as_bytes()).unwrap();
            }
        }
        read
    })
}

/// Lets an agent call `send_enter` once, with this token or none. What the
/// agent reads, and what Mimir read.
fn one_call(token: Option<Value>, connections: Vec<Vec<String>>) -> (Vec<Value>, Vec<Value>) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = directory.path().join("control.sock");
    let listener = UnixListener::bind(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mimir = play(listener, connections);

    let mut meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": "new-client", "version": "1.0"},
    });
    if let Some(token) = token {
        meta["progressToken"] = token;
    }
    let call = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {"name": "send_enter", "arguments": {"pane": 3}, "_meta": meta},
    });
    let mut output = Vec::new();
    serve(Cursor::new(format!("{call}\n")), &mut output, || {
        SocketConnection::connect(&path)
    })
    .expect("the server ends when its input ends");
    let told = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (told, mimir.join().unwrap())
}

/// The production change this fails for: the word that the user is asked
/// being held back until the answer, or standing in its place.
#[test]
fn an_agent_with_a_token_hears_that_the_user_is_asked_before_the_answer() {
    let answers = vec![welcome(), format!("{}{}", asking(1), done(1))];
    let (told, read) = one_call(Some(json!("t-1")), vec![answers]);
    assert_eq!(read[1]["type"], "call_with_notice");
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(told[0]["method"], "notifications/progress");
    assert_eq!(told[0]["params"]["progressToken"], "t-1");
    let message = told[0]["params"]["message"].as_str().unwrap();
    assert!(message.contains("pane 3"), "{message}");
    assert_eq!(told[1]["id"], 1);
    assert_eq!(told[1]["result"]["structuredContent"]["done"], "send_enter");
}

/// The production change this fails for: a notification to a client that did
/// not ask for one, or a notice where nobody was asked.
#[test]
fn without_a_token_or_a_question_there_is_only_the_answer() {
    let (told, read) = one_call(None, vec![vec![welcome(), done(1)]]);
    assert_eq!(read[1]["type"], "call");
    assert_eq!(told.len(), 1, "{told:?}");
    let (told, _) = one_call(Some(json!(7)), vec![vec![welcome(), done(1)]]);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["id"], 1);
}

/// The production change this fails for: a word about another call, or a
/// second one, passing for the answer to this one.
#[test]
fn a_word_out_of_step_is_no_answer() {
    for lines in [
        format!("{}{}", asking(9), done(1)),
        format!("{}{}{}", asking(1), asking(1), done(1)),
    ] {
        let (told, _) = one_call(Some(json!(1)), vec![vec![welcome(), lines]]);
        let last = told.last().expect("an answer");
        assert_eq!(last["id"], 1);
        assert_ne!(last["result"]["structuredContent"]["done"], "send_enter");
    }
}

/// The production change this fails for: an older Mimir, which does not read
/// the new line, being of no use to an agent with a token.
#[test]
fn a_mimir_that_does_not_read_the_line_gets_the_call_in_the_old_form() {
    let not_read = line_of(&ServerMessage::Refused {
        id: None,
        code: RefusalCode::Protocol,
        message: "not a message".into(),
        level: None,
    });
    let (told, read) = one_call(
        Some(json!(1)),
        vec![vec![welcome(), not_read], vec![welcome(), done(2)]],
    );
    assert_eq!(read[1]["type"], "call_with_notice");
    assert_eq!(read[3]["type"], "call");
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["result"]["structuredContent"]["done"], "send_enter");
}
