//! The pin with the real `mimir mcp` (`docs/SPEC.md`, "Schlüssel je
//! KI-Client"; finding H1 of the review of 27 December 2026).
//!
//! The adapter protects its memory in its first line, and the system then
//! hides its program from every other process of the user. A test with any
//! other process does not see that: this one starts the built program, as an
//! agent does, and stands itself for the agent.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

use mimir_core::access::{AccessSettings, Gate, MadeClient};
use mimir_core::client_keys::KEY_DIRECTORY;
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels};
use mimir_ui::access::Access;
use serde_json::{json, Value};
use tokio::sync::mpsc;

/// `mimir mcp` as an agent starts it.
struct Adapter(Child);

impl Adapter {
    /// As the child of this test, or of a shell that stays.
    fn starts(runtime: &Path, made: &MadeClient, in_a_shell: bool) -> Self {
        let mimir = env!("CARGO_BIN_EXE_mimir");
        let mut command = if in_a_shell {
            let mut shell = Command::new("/bin/sh");
            shell.args(["-c", r#""$@"; exit $?"#, "sh", mimir]);
            shell
        } else {
            Command::new(mimir)
        };
        let child = command
            .args(["mcp", "--key-file"])
            .arg(made.file.as_ref().expect("a key file"))
            .env_clear()
            .env("XDG_RUNTIME_DIR", runtime)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the program starts");
        Self(child)
    }

    /// What the adapter says of Mimir: its guide, or why there is none.
    fn asks(&mut self) -> String {
        let initialize = json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "an-agent", "version": "1"},
            },
        });
        let input = self.0.stdin.as_mut().expect("a pipe");
        writeln!(input, "{initialize}").expect("it reads");
        let mut line = String::new();
        BufReader::new(self.0.stdout.as_mut().expect("a pipe"))
            .read_line(&mut line)
            .expect("it answers");
        let answer: Value = serde_json::from_str(&line).expect("JSON");
        answer["result"]["instructions"]
            .as_str()
            .expect("instructions")
            .to_owned()
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        // The end of its input ends it, and the shell around it.
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

/// Starts one, asks once and ends it: away from the threads of the server.
async fn asked(runtime: &Path, made: &MadeClient, in_a_shell: bool) -> String {
    let (runtime, made) = (runtime.to_owned(), made.clone());
    tokio::task::spawn_blocking(move || Adapter::starts(&runtime, &made, in_a_shell).asks())
        .await
        .unwrap()
}

fn private(directory: &Path) {
    std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// Fails if the gate asks for the program of `mimir mcp` itself, which no
/// other process may read: then nothing is offered, and every pinned client
/// is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pin_names_the_program_that_started_the_real_adapter() {
    let place = tempfile::tempdir().unwrap();
    private(place.path());
    let runtime = place.path().join("run");
    std::fs::create_dir(&runtime).unwrap();
    private(&runtime);
    let instance = mimir_core::instance::current();
    let socket = runtime
        .join(instance.directory())
        .join(mimir_core::mcp::SOCKET_NAME);
    let (asks, _window) = mpsc::channel(8);
    let access = Access::start(asks, &place.path().join("log"), &socket).expect("it starts");
    let gate = &access.gate;
    let data = place.path().join("data");
    gate.use_store(Arc::new(Store::open(&data).unwrap()), data);
    gate.use_key_files(place.path().join(KEY_DIRECTORY));
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels::default(),
    });
    let made = gate
        .make_client_unticketed("agent", Level::Read)
        .expect("a client");

    // Not pinned: it is let in, and this test is offered as its agent.
    assert_eq!(asked(&runtime, &made, false).await, Gate::guide());
    let me = std::fs::read_link("/proc/self/exe").unwrap();
    let spoke = gate.ai_clients()[0].spoke.clone();
    assert_eq!(spoke.as_deref(), me.to_str(), "who started the adapter");

    let shown = spoke.clone().unwrap();
    let (pinning, id, clicked) = (Arc::clone(gate), made.id.clone(), gate.clicked());
    let pinned = tokio::task::spawn_blocking(move || pinning.pin_client(clicked, &id, &shown));
    assert!(pinned.await.unwrap());

    // From this program still, and not where another one started it.
    assert_eq!(asked(&runtime, &made, false).await, Gate::guide());
    assert_ne!(asked(&runtime, &made, true).await, Gate::guide());
    let last = access.log.recent(10).unwrap().entries.pop().unwrap();
    assert_eq!(last.tool, "hello_wrong_program");
    access.close().await;
}
