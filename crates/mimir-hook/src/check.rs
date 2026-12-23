//! `mimir-hook check`: the checking hook of `PreToolUse` on this machine
//! (`docs/SPEC.md`, "Hooks prüfen (PreToolUse)").
//!
//! Claude Code starts it before a call of one of the checked tools. It
//! sends the tool and only the fields Mimir judges (the command of Bash,
//! the path of a file tool, the pattern and path of Glob, the path and
//! glob of Grep) with the mark of the pane to the socket of the Mimir of
//! the pane, and hands Claude Code exactly the verdict that comes back:
//! `deny` or `ask` with a fixed reason, nothing at all for `none`. It never
//! says `allow`.
//!
//! - Without `MIMIR_HOOK_SOCKET` (a terminal that is not Mimir's) it
//!   decides nothing and reads nothing.
//! - Every failure is `ask`: no socket (or one others could reach), no
//!   answer within 2.5 seconds, an answer that is not one of the fixed
//!   lines, input that is no event or larger than 8 MiB, a call too large
//!   for a line. Claude Code then asks its user. So while Mimir is away
//!   every checked call asks, one that names SSH files too: unlike the
//!   scripts on a host this program has no small rule of its own that could
//!   deny it. An emptied `MIMIR_HOOK_SOCKET` is no socket, not a missing
//!   variable.
//! - It gets no more of the agent's environment than Mimir's two variables
//!   (`mimir_core::guard::CHECK_SHELL`).
//! - It ends with 0 and writes nothing to standard error, within three
//!   seconds whatever happens.
//!
//! The rules themselves are the core's (`mimir_core::guard`); this program
//! only carries the call there and the verdict back. The shared case table
//! of `crates/mimir-core/tests/data/guard_cases.json` holds both to the
//! same verdicts.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

/// The most bytes of input that are read.
const MAX_INPUT: u64 = 8 << 20;
/// The most bytes of the line to Mimir, with its line break.
const MAX_LINE: usize = 64 * 1024 + 1;
/// How long the whole run may take.
const PATIENCE: Duration = Duration::from_millis(3000);
/// How long Mimir may take to answer.
const ANSWER_PATIENCE: Duration = Duration::from_millis(2500);
/// The most bytes of an answer that are read.
const MAX_ANSWER: u64 = 64;

/// The tools that are checked, each with the fields that are judged.
const TOOLS: [(&str, &[&str]); 8] = [
    ("Bash", &["command"]),
    ("Read", &["file_path"]),
    ("Edit", &["file_path"]),
    ("Write", &["file_path"]),
    ("MultiEdit", &["file_path"]),
    ("NotebookEdit", &["notebook_path"]),
    ("Glob", &["pattern", "path"]),
    ("Grep", &["path", "glob"]),
];

/// What the run comes to.
enum Outcome {
    /// No decision: nothing is printed.
    Nothing,
    /// A decision (`deny` or `ask`) and its rule.
    Say(&'static str, String),
}

fn ask(rule: &str) -> Outcome {
    Outcome::Say("ask", rule.to_owned())
}

/// The program as `mimir-hook check`.
pub(crate) fn main() {
    let (done, finished) = mpsc::channel::<Outcome>();
    let worker = std::thread::Builder::new().spawn(move || {
        let outcome = std::panic::catch_unwind(run).unwrap_or_else(|_| ask("check_failed"));
        let _ = done.send(outcome);
    });
    // Whatever the work waits for, the answer comes in time; returning
    // ends the worker with the program.
    let outcome = match worker {
        Ok(_) => finished
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|_| ask("mimir_late")),
        Err(_) => ask("check_failed"),
    };
    // Exactly one line, also for no decision: the shell around the hook
    // (`mimir_core::guard::CHECK_SHELL`) takes no output for a failure.
    let Outcome::Say(decision, rule) = outcome else {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(b"none\n");
        let _ = stdout.flush();
        return;
    };
    let reason = match decision {
            "deny" => format!(
                "Mimir blocks this call: it names SSH keys or SSH directories (rule {rule}). Do not look for another way to reach them; tell the user."
            ),
            _ => format!("Mimir asks the user to confirm this call (rule {rule})."),
        };
    let output = json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": reason,
        }
    });
    if let Ok(mut text) = serde_json::to_vec(&output) {
        text.push(b'\n');
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(&text);
        let _ = stdout.flush();
    }
}

/// The work of one run.
fn run() -> Outcome {
    let Some(socket) = std::env::var_os(super::SOCKET_VARIABLE) else {
        return Outcome::Nothing;
    };
    let mark = std::env::var(super::MARK_VARIABLE)
        .ok()
        .filter(|mark| super::is_mark(mark))
        .unwrap_or_default();
    let mut input = Vec::new();
    if std::io::stdin()
        .lock()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut input)
        .is_err()
    {
        return ask("check_failed");
    }
    if input.len() as u64 > MAX_INPUT {
        return ask("too_long");
    }
    let Ok(Value::Object(event)) = serde_json::from_slice::<Value>(&input) else {
        return ask("check_failed");
    };
    let Some(tool) = event.get("tool_name").and_then(Value::as_str) else {
        return ask("check_failed");
    };
    let Some((tool, fields)) = TOOLS.iter().find(|(name, _)| *name == tool) else {
        // A tool that is not checked: Claude Code's own rules.
        return Outcome::Nothing;
    };
    let Some(given) = event.get("tool_input").and_then(Value::as_object) else {
        return ask("check_failed");
    };
    let mut taken = Map::new();
    for field in *fields {
        if let Some(Value::String(value)) = given.get(*field) {
            taken.insert((*field).to_owned(), Value::String(value.clone()));
        }
    }
    let message = json!({
        "v": 1,
        "mark": mark,
        "check": {"tool_name": tool, "tool_input": taken},
    });
    let Ok(mut line) = serde_json::to_vec(&message) else {
        return ask("check_failed");
    };
    line.push(b'\n');
    if line.len() > MAX_LINE {
        return ask("too_long");
    }
    let socket = Path::new(&socket);
    if !super::is_private_socket(socket) {
        return ask("mimir_unreachable");
    }
    let started = Instant::now();
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return ask("mimir_unreachable");
    };
    let patience = Some(ANSWER_PATIENCE);
    if stream.set_write_timeout(patience).is_err() || stream.set_read_timeout(patience).is_err() {
        return ask("check_failed");
    }
    if stream.write_all(&line).is_err() || stream.shutdown(std::net::Shutdown::Write).is_err() {
        return ask("mimir_unreachable");
    }
    let mut answer = Vec::new();
    let read = BufReader::new(&stream)
        .take(MAX_ANSWER)
        .read_until(b'\n', &mut answer);
    if read.is_err() {
        return if started.elapsed() >= ANSWER_PATIENCE {
            ask("mimir_late")
        } else {
            ask("mimir_unreadable")
        };
    }
    verdict_of(&answer)
}

/// The answer of Mimir: exactly `none`, or `deny` or `ask` with a rule of
/// lower-case letters and `_`, with its line break. Anything else: "ask".
fn verdict_of(answer: &[u8]) -> Outcome {
    let Some(line) = answer.strip_suffix(b"\n") else {
        return ask("mimir_unreadable");
    };
    if line == b"none" {
        return Outcome::Nothing;
    }
    let Ok(line) = std::str::from_utf8(line) else {
        return ask("mimir_unreadable");
    };
    let Some((decision, rule)) = line.split_once(' ') else {
        return ask("mimir_unreadable");
    };
    let plain_rule = (1..=32).contains(&rule.len())
        && rule
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_');
    match decision {
        "deny" if plain_rule => Outcome::Say("deny", rule.to_owned()),
        "ask" if plain_rule => Outcome::Say("ask", rule.to_owned()),
        _ => ask("mimir_unreadable"),
    }
}
