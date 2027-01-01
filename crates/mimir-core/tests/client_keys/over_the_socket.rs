//! The same through the server, with the log on the disk: a client that is
//! removed while its question stands, and a key that is nowhere afterwards.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use mimir_core::access_server::AccessServer;
use mimir_core::audit::{ReadEntry, ReadOutcome};
use serde_json::json;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::UnixStream;
use tokio::time::timeout;

use super::*;

const PATIENCE: Duration = Duration::from_secs(20);

struct Client(BufReader<UnixStream>);

impl Client {
    /// Connects and says hello as `mimir mcp` does.
    async fn knocks(path: &Path, key: Option<&HelloKey>) -> (Self, String) {
        let stream = UnixStream::connect(path).await.unwrap();
        let mut client = Self(BufReader::new(stream));
        let mut hello = json!({
            "type": "hello", "protocol": PROTOCOL, "role": "mcp", "name": "claude-code",
        });
        if let Some(key) = key {
            hello["key"] = json!(key.reveal());
        }
        client.says(&hello.to_string()).await;
        let answer = client.hears().await;
        (client, answer)
    }

    async fn says(&mut self, line: &str) {
        let line = format!("{line}\n");
        let stream = self.0.get_mut();
        stream.write_all(line.as_bytes()).await.unwrap();
    }

    /// The next line; empty once Mimir closed the connection.
    async fn hears(&mut self) -> String {
        let mut line = String::new();
        timeout(PATIENCE, self.0.read_line(&mut line))
            .await
            .expect("in time")
            .unwrap();
        line
    }
}

/// A directory only this user can enter, and the socket in it.
fn place() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let private = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(directory.path(), private).unwrap();
    let path = directory.path().join("control.sock");
    (directory, path)
}

/// Fails if the server asks `hello` in the place of `hello_from`, which asks
/// nobody for a key.
#[tokio::test]
async fn the_socket_lets_nobody_in_without_a_key() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Read);
    let (_directory, path) = place();
    let server = AccessServer::bind(&path, setup.gate.clone()).unwrap();
    for key in [None, Some(other_key())] {
        let (mut client, answer) = Client::knocks(&path, key.as_ref()).await;
        assert!(answer.contains(r#""code":"key""#), "{answer}");
        assert_eq!(client.hears().await, "", "the connection is over");
    }
    assert!(server.clients().is_empty());

    let (_client, answer) = Client::knocks(&path, Some(&made.key.for_hello())).await;
    assert!(answer.contains(r#""type":"welcome""#), "{answer}");
    assert_eq!(server.clients()[0].client.name, "laptop");
    server.close().await;
}

/// Finding N9: a client has said its hello, and before the server looked a
/// flood of others connects. Fails if it is sent away for one of them.
#[tokio::test]
async fn who_has_said_hello_is_not_sent_away_for_a_flood() {
    use std::io::Write as _;
    use std::os::unix::net::UnixStream as Plain;
    let setup = setup();
    let made = setup.makes("laptop", Level::Read);
    let (_directory, path) = place();
    let server = AccessServer::bind(&path, setup.gate.clone()).unwrap();
    // Nothing here waits, so the server sees all of it at once.
    let mut first = Plain::connect(&path).unwrap();
    let hello = json!({
        "type": "hello", "protocol": PROTOCOL, "role": "mcp", "name": "claude-code",
        "key": made.key.for_hello().reveal(),
    });
    writeln!(first, "{hello}").unwrap();
    let silent: Vec<Plain> = (0..30).map(|_| Plain::connect(&path).unwrap()).collect();
    first.set_nonblocking(true).unwrap();
    let mut client = Client(BufReader::new(UnixStream::from_std(first).unwrap()));
    let answer = client.hears().await;
    assert!(answer.contains(r#""type":"welcome""#), "{answer}");
    drop(silent);
    server.close().await;
}

/// Finding N2: the key of another client stands in a pane, in a prompt that
/// was recorded, in a title a program set, in a name. Fails if any answer
/// carries it to a client that may only read: with it that one would be the
/// other. Every answer passes one place (`access_server`, `encode`).
#[tokio::test]
async fn no_answer_carries_the_key_of_another_client() {
    let setup = setup();
    let reads = setup.makes("laptop", Level::Read);
    let other = setup.makes("builder", Level::Run);
    let key = other.key.reveal();
    let (_directory, path) = place();
    let server = AccessServer::bind(&path, setup.gate.clone()).unwrap();
    let (mut client, _) = Client::knocks(&path, Some(&reads.key.for_hello())).await;
    // Whole, and cut short as a long text is.
    for (round, part) in [key, &key[..40]].into_iter().enumerate() {
        *setup.window.shows.lock().unwrap() = format!("KEY=\"{part}\" claude");
        for (at, tool) in [
            json!({"type": "read_pane", "pane": 1, "what": "screen"}),
            json!({"type": "read_pane", "pane": 1, "what": "scrollback"}),
            json!({"type": "read_pane", "pane": 1, "what": "last_output"}),
            json!({"type": "read_record", "pane": 1}),
            json!({"type": "list_panes"}),
            json!({"type": "list_folders"}),
        ]
        .iter()
        .enumerate()
        {
            // A name is shorter than a key: only the beginning of one fits.
            if round == 0 && tool["type"] == "list_folders" {
                continue;
            }
            let id = round * 10 + at + 1;
            let call = json!({"type": "call", "id": id, "tool": tool});
            client.says(&call.to_string()).await;
            let answer = client.hears().await;
            let read: Value = serde_json::from_str(&answer).expect("still a message");
            assert_ne!(read["type"], "refused", "{answer}");
            assert!(answer.contains("KEY="), "{answer}");
            assert!(!answer.contains(&key[..20]), "{answer}");
        }
    }
    server.close().await;
}

/// Fails if removing a client leaves its connection open, leaves its
/// question standing, or touches another client.
#[tokio::test]
async fn a_client_removed_in_the_middle_of_a_call_is_cut_off() {
    let setup = setup();
    *setup.window.silent.lock().unwrap() = true;
    let stands = Arc::new(AtomicBool::new(false));
    let told = Arc::clone(&stands);
    *setup.window.meanwhile.lock().unwrap() =
        Some(Box::new(move || told.store(true, Ordering::SeqCst)));
    let (one, two) = (
        setup.makes("one", Level::Run),
        setup.makes("two", Level::Read),
    );
    let (_directory, path) = place();
    let server = AccessServer::bind(&path, setup.gate.clone()).unwrap();
    let (mut first, _) = Client::knocks(&path, Some(&one.key.for_hello())).await;
    let (mut second, _) = Client::knocks(&path, Some(&two.key.for_hello())).await;
    first
        .says(r#"{"type":"call","id":1,"tool":{"type":"close_pane","pane":1}}"#)
        .await;
    // The question itself, and not the first entry of the call: that one is
    // written before, and a client that goes in between only "left" (red on
    // x86-64 on 1 January 2027).
    timeout(PATIENCE, async {
        while !stands.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the call reaches the gate");
    let entries = setup.entries();
    assert!(entries.iter().any(|entry| entry.tool == "close_pane"));

    assert!(setup.gate.remove_client(&one.id));

    assert_eq!(first.hears().await, "", "closed, and nothing was said");
    let mut clients = server.watch_clients();
    let left = timeout(PATIENCE, clients.wait_for(|list| list.len() == 1))
        .await
        .expect("in time")
        .expect("the server runs")
        .clone();
    assert_eq!(left[0].client.name, "two");
    assert!(setup.window.carried.lock().unwrap().is_empty());
    // The entry of what became of the call is written aside.
    let outcome = AuditOutcome::Refused(RefusalCode::NotConfirmed);
    timeout(PATIENCE, async {
        let said = |entry: &AuditEntry| {
            entry.tool == "close_pane" && entry.outcome == outcome && entry.client == "one"
        };
        while !setup.entries().iter().any(said) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the log says what became of the call");
    second
        .says(r#"{"type":"call","id":1,"tool":{"type":"list_panes"}}"#)
        .await;
    assert!(second.hears().await.contains("panes"));
    let (_, answer) = Client::knocks(&path, Some(&one.key.for_hello())).await;
    assert!(answer.contains(r#""code":"key""#), "{answer}");
    server.close().await;
}

/// Every file below a directory, whole.
fn contents(directory: &Path, found: &mut Vec<u8>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            contents(&path, found);
        } else if path.is_file() {
            found.extend(std::fs::read(&path).unwrap());
        }
    }
}

/// Finding L4: a program says its key where a name belongs, and one puts it
/// into the address of a link. Both are texts the log takes. Fails if a line on
/// the disk has the key or a part of it, or if the line is damaged for it.
#[tokio::test]
async fn a_key_said_as_a_name_or_in_an_address_is_not_in_the_log() {
    let setup = setup();
    let logs = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(&logs.path().join("audit")).unwrap());
    let gate = Gate::new(setup.window.clone(), log.clone());
    gate.use_seals(Seals::new(setup.place.clone()));
    gate.use_store(setup.store.clone(), setup.directory.path().to_owned());
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: ALL,
    });
    let made = gate.make_client_unticketed("laptop", Level::Run).unwrap();
    let key = made.key.reveal();
    fn knock<'a>(name: &'a str, key: Option<&'a HelloKey>) -> Knock<'a> {
        Knock {
            connection: 1,
            peer: None,
            protocol: PROTOCOL,
            role: "mcp",
            name,
            key,
        }
    }
    // A name that begins like Mimir's own is none; this one is written.
    let name = format!("agent {key}");
    assert!(gate.hello_from(&knock(&name, None)).await.is_err());
    let said = made.key.for_hello();
    let (client, _) = gate
        .hello_from(&knock("claude-code", Some(&said)))
        .await
        .expect("let in");
    let url = format!("https://example.com/?key={key}&next=1");
    let _ = gate.call_from(1, &client, 1, Tool::OpenLink { url }).await;

    let read = log.recent(100).unwrap();
    assert_eq!(read.damaged, 0);
    let hidden = "[key hidden by Mimir]";
    // Refused, and by the name it gave itself.
    let mut names = read.entries.iter().map(|entry| entry.client.as_str());
    let shown = format!("agent {hidden}");
    assert!(names.any(|name| name.starts_with(&shown)), "{read:?}");
    let has_link = |entry: &ReadEntry| {
        let address = entry.address.as_ref();
        address.is_some_and(|address| {
            address.site() == Some("https://example.com") && address.has_query()
        })
    };
    assert!(read.entries.iter().any(has_link), "where it led stays");
    let mut all = Vec::new();
    contents(logs.path(), &mut all);
    let all = String::from_utf8_lossy(&all);
    assert!(!all.contains(&key[..20]), "{all}");
}

/// Fails if a key, right or wrong, stands in the log on the disk or beside
/// the entries, or if the log takes one of the new entries for damaged.
#[tokio::test]
async fn no_key_is_ever_on_the_disk_and_every_line_names_the_client() {
    let setup = setup();
    let logs = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(&logs.path().join("audit")).unwrap());
    let gate = Arc::new(Gate::new(setup.window.clone(), log.clone()));
    gate.use_seals(Seals::new(setup.place.clone()));
    gate.use_store(setup.store.clone(), setup.directory.path().to_owned());
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: ALL,
    });
    let made = gate.make_client_unticketed("laptop", Level::Read).unwrap();
    let (_directory, path) = place();
    let server = AccessServer::bind(&path, gate.clone()).unwrap();
    let wrong = other_key();
    let _ = Client::knocks(&path, Some(&wrong)).await;
    let (mut client, _) = Client::knocks(&path, Some(&made.key.for_hello())).await;
    client
        .says(r#"{"type":"call","id":1,"tool":{"type":"list_panes"}}"#)
        .await;
    assert!(client.hears().await.contains("panes"));
    assert!(gate.remove_client(&made.id));
    server.close().await;

    let read = log.recent(100).unwrap();
    assert_eq!(read.damaged, 0);
    let said: Vec<(&str, &str)> = read
        .entries
        .iter()
        .map(|entry| (entry.client.as_str(), entry.tool.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            ("window", "ai_client_made"),
            ("claude-code", "hello"),
            ("laptop", "hello"),
            ("laptop", "list_panes"),
            ("laptop", "list_panes"),
            ("window", "ai_client_removed"),
        ]
    );
    assert_eq!(
        read.entries[1].outcome,
        ReadOutcome::Refused("key".to_owned())
    );
    let mut all = Vec::new();
    contents(logs.path(), &mut all);
    contents(setup.directory.path(), &mut all);
    let all = String::from_utf8_lossy(&all);
    for key in [made.key.reveal(), wrong.reveal()] {
        assert!(!all.contains(key.trim_start_matches("mimir_")));
    }
}
