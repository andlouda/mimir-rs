//! `mimir mcp` as an agent starts it: the built program with its standard
//! input and output, no window, no display.
//!
//! These tests have no running Mimir to talk to: the runtime directory is
//! an empty temporary one. What the adapter says then is part of what an
//! agent sees, and it must never hang or print anything but answers.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const PATIENCE: Duration = Duration::from_secs(30);

/// What a client of revision 2026-07-28 says about itself in every request.
fn about_the_client() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": "test-client", "version": "1"},
    })
}

struct Served {
    answers: Vec<Value>,
    errors: String,
    success: bool,
}

/// Starts `mimir mcp` with nothing in its environment but the runtime
/// directory, gives it the lines, closes its input and waits for its end.
fn serve(lines: &[Value], runtime: &Path) -> Served {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mimir"))
        .arg("mcp")
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the program starts");
    {
        let mut input = child.stdin.take().expect("a pipe");
        for line in lines {
            writeln!(input, "{line}").expect("it reads");
        }
        // Dropped here: the end of the input is the end of the session.
    }
    let mut output = child.stdout.take().expect("a pipe");
    let mut errors = child.stderr.take().expect("a pipe");
    let read_output = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = output.read_to_string(&mut text);
        text
    });
    let read_errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = errors.read_to_string(&mut text);
        text
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait().expect("it can be waited for") {
            Some(status) => break status,
            None if started.elapsed() > PATIENCE => {
                // Only the program this test started.
                let _ = child.kill();
                let _ = child.wait();
                panic!("mimir mcp did not end with its input");
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let output = read_output.join().expect("read");
    Served {
        answers: output
            .lines()
            .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("no JSON: {line}")))
            .collect(),
        errors: read_errors.join().expect("read"),
        success: status.success(),
    }
}

#[test]
fn without_a_display_and_without_a_running_mimir_it_says_what_it_offers() {
    let runtime = tempfile::tempdir().unwrap();
    let discover = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "server/discover",
        "params": {"_meta": about_the_client()},
    });

    let served = serve(&[discover], runtime.path());

    assert!(served.success);
    assert_eq!(served.errors, "", "nothing but answers is printed");
    assert_eq!(served.answers.len(), 1);
    let answer = &served.answers[0];
    assert_eq!(answer["id"], 1);
    assert_eq!(answer["result"]["resultType"], "complete", "{answer}");
    assert_eq!(answer["result"]["supportedVersions"][0], "2026-07-28");
    assert_eq!(
        answer["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "mimir"
    );
}

#[test]
fn a_tool_called_without_a_running_mimir_gets_a_sentence_and_no_hang() {
    let runtime = tempfile::tempdir().unwrap();
    let call = json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "tools/call",
        "params": {"name": "list_panes", "arguments": {}, "_meta": about_the_client()},
    });

    let served = serve(&[call], runtime.path());

    assert!(served.success);
    assert_eq!(served.errors, "");
    assert_eq!(served.answers.len(), 1);
    let result = &served.answers[0]["result"];
    // The tool did not work, and the agent is told why in words.
    assert_eq!(result["isError"], true, "{}", served.answers[0]);
    let said = result["content"][0]["text"].as_str().unwrap_or_default();
    assert!(said.contains("Mimir"), "{said}");
    // Nothing was made in the runtime directory on the way.
    assert_eq!(std::fs::read_dir(runtime.path()).unwrap().count(), 0);
}

#[test]
fn a_client_of_an_older_revision_is_served_too() {
    let runtime = tempfile::tempdir().unwrap();
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 0,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "older-client", "version": "1"},
        },
    });
    let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});

    let served = serve(&[initialize, initialized, list], runtime.path());

    assert!(served.success);
    assert_eq!(served.errors, "");
    assert_eq!(served.answers.len(), 2, "the notification gets no answer");
    assert_eq!(served.answers[0]["result"]["protocolVersion"], "2025-06-18");
    let tools = served.answers[1]["result"]["tools"]
        .as_array()
        .expect("a list of tools");
    assert_eq!(tools.len(), mimir_proto::control::Tool::NAMES.len());
    // 48 since the tools for arranging the window (21 December 2026), 49
    // since what a client may do in each pane (23 December 2026), 51 since the
    // earlier sessions of an agent (24 December 2026), 52 since `end_auto_mode`
    // (30 December 2026), 53 since `held_call` (1 January 2027).
    assert_eq!(tools.len(), 53);
}

/// Finding Q14 of the sixth review: a name in the environment that is none
/// of an instance is refused in the language of the user, with the rule for
/// names. Before, the English words of the core's own error reached them.
#[test]
fn a_name_that_is_no_instance_is_refused_in_the_language_of_the_user() {
    let runtime = tempfile::tempdir().unwrap();
    for (language, locale) in [("de_DE.UTF-8", "de"), ("en_US.UTF-8", "en")] {
        let output = Command::new(env!("CARGO_BIN_EXE_mimir"))
            .arg("mcp")
            .env_clear()
            .env("XDG_RUNTIME_DIR", runtime.path())
            .env("LANG", language)
            .env(mimir_core::instance::VARIABLE, "../x")
            .stdin(Stdio::null())
            .output()
            .expect("the program starts");
        assert_eq!(output.status.code(), Some(2), "{locale}");
        let said = String::from_utf8(output.stderr).unwrap();
        let wanted = mimir_ui::text("cli.not_an_instance_name", locale)
            .replace("%{variable}", mimir_core::instance::VARIABLE)
            .replace("%{most}", &mimir_core::instance::MAX_NAME.to_string());
        assert!(!wanted.contains("%{") && wanted.len() > 40, "{wanted}");
        assert_eq!(said.trim_end(), format!("mimir: {wanted}"), "{locale}");
    }
    // The other reason, which no command line can bring about.
    let words = |locale| mimir_ui::text("cli.instance_already_fixed", locale);
    assert!(words("en").contains("another instance"));
    assert_ne!(words("de"), words("en"));
}
