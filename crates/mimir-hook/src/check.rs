//! `mimir-hook check`: the checking hook of `PreToolUse` on this machine
//! (`docs/SPEC.md`, "Hooks prüfen (PreToolUse)").
//!
//! Claude Code starts it before a call of one of the checked tools. It
//! judges the call itself, by the rules the core has ([`mimir_judge`], the
//! same code), and then asks the Mimir of the pane, which also knows the
//! user's own patterns and writes the log. Claude Code gets the stricter of
//! the two: `deny` or `ask` with a fixed reason, nothing at all for `none`.
//! It never says `allow`.
//!
//! - **Its own verdict stands whatever the socket says** (finding Q1 of the
//!   sixth review). The socket is named by a variable, and an agent can
//!   start another one with a variable of its choice, or without it: a
//!   `none` from there lifts neither a denial nor a question.
//! - **Every Mimir of this user that listens on this machine is asked,**
//!   with or without `MIMIR_HOOK_SOCKET`: the one the variable names, and
//!   each in the place the system gives this user, which no variable moves.
//!   The strictest answer holds. Before, a socket named by the variable was
//!   the only one asked, so an agent that started another one with a socket
//!   of its own kept the call from the real Mimir, which knows the user's
//!   own patterns and writes the log (finding R20 of the seventh review).
//!   Where none listens, its own verdict is all there is. They are asked
//!   side by side, so that one that never answers takes no time from the
//!   others.
//! - **What is refused by a name written out is found first,** in one pass
//!   over the call, before the judge reads it in every form: a call that
//!   keeps the judge busy past the three seconds is denied all the same,
//!   and not merely asked about (finding R21 of the seventh review).
//! - Every failure is `ask`, unless its own verdict denies: no socket (or
//!   one others could reach), no answer within 2.5 seconds, an answer that
//!   is not one of the fixed lines, input that is no event or larger than
//!   8 MiB, a call too large for a line. Claude Code then asks its user. An
//!   emptied `MIMIR_HOOK_SOCKET` is no socket, not a missing variable.
//! - The working directory of the event (`cwd`) goes into the judgment and
//!   on to Mimir: a relative path is read from there, and a call from
//!   inside an SSH directory or one of Mimir's is denied (finding R3 of
//!   the seventh review).
//! - It gets no more of the agent's environment than Mimir's two variables
//!   (`mimir_core::guard::CHECK_SHELL`).
//! - It ends with 0 and writes nothing to standard error, within three
//!   seconds whatever happens.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

use mimir_judge::call::{self, Call, Verdict, MAX_CHECK_LINE};
use mimir_judge::command;
use mimir_judge::names;
use serde_json::Value;

/// The most bytes of input that are read.
const MAX_INPUT: u64 = call::MAX_INPUT as u64;
/// How long the whole run may take.
const PATIENCE: Duration = Duration::from_millis(3000);
/// How long Mimir may take to answer.
const ANSWER_PATIENCE: Duration = Duration::from_millis(2500);
/// The most bytes of an answer that are read.
const MAX_ANSWER: u64 = 64;
/// The switch that names the directory in which the runtime directories of
/// every Mimir of this user lie. For tests: no entry Mimir writes has it.
const RUNTIME_SWITCH: &str = "--runtime";
/// The socket in each of them.
const SOCKET: &str = "hook.sock";

/// How many Mimirs are asked at most. Where more directories of Mimir's
/// name lie in the place of the sockets than that, the call is asked about:
/// what was not asked is never "nothing".
const MAX_MIMIRS: usize = 16;

/// The verdict of this program itself, once it has one: it stands also if
/// what comes after it takes too long or fails.
static OWN: OnceLock<Verdict> = OnceLock::new();
/// What one pass over the call found before the judge began: a denial for
/// a name that is written out. It stands where the judge itself does not
/// come to its end in time.
static FIRST: OnceLock<Verdict> = OnceLock::new();

/// The program as `mimir-hook check`, with the words after that.
pub(crate) fn main(mut words: impl Iterator<Item = String>) {
    let runtime = match words.next() {
        Some(switch) if switch == RUNTIME_SWITCH => words.next().map(PathBuf::from),
        _ => None,
    };
    let (done, finished) = mpsc::channel::<Verdict>();
    let worker = std::thread::Builder::new().spawn(move || {
        let verdict = std::panic::catch_unwind(|| run(runtime.as_deref()))
            .unwrap_or_else(|_| Verdict::ask("check_failed"));
        let _ = done.send(verdict);
    });
    // Whatever the work waits for, the answer comes in time; returning
    // ends the worker with the program.
    let told = match worker {
        Ok(_) => finished
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|_| Verdict::ask("mimir_late")),
        Err(_) => Verdict::ask("check_failed"),
    };
    let verdict = match OWN.get().or_else(|| FIRST.get()) {
        Some(own) => own.or_stricter(told),
        None => told,
    };
    // Exactly one line, also for no decision: the shell around the hook
    // (`mimir_core::guard::CHECK_SHELL`) takes no output for a failure.
    let line = call::hook_output(&verdict).unwrap_or_else(|| "none".to_owned());
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(format!("{line}\n").as_bytes());
    let _ = stdout.flush();
}

/// The work of one run.
fn run(runtime: Option<&Path>) -> Verdict {
    let mut input = Vec::new();
    if std::io::stdin()
        .lock()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut input)
        .is_err()
    {
        return Verdict::ask("check_failed");
    }
    if input.len() as u64 > MAX_INPUT {
        return Verdict::ask("too_long");
    }
    let Ok(Value::Object(event)) = serde_json::from_slice::<Value>(&input) else {
        return Verdict::ask("check_failed");
    };
    let Some(tool) = event.get("tool_name").and_then(Value::as_str) else {
        return Verdict::ask("check_failed");
    };
    if !call::TOOLS.contains(&tool) {
        // A tool that is not checked: Claude Code's own rules.
        return Verdict::NONE;
    }
    let Some(call) = event
        .get("tool_input")
        .filter(|input| input.is_object())
        .and_then(|input| Call::from_tool_input(tool, input))
    else {
        return Verdict::ask("check_failed");
    };
    // Where the call runs: a relative path in it is read from there
    // (finding R3 of the seventh review).
    // And the home of this user, as the account database has it: no
    // spelling tells a home that lies elsewhere (finding J4 of the review
    // of 24 December 2026).
    let homes = super::home::homes();
    let call = call
        .in_directory(event.get(call::DIRECTORY).and_then(Value::as_str))
        .at_homes(homes.iter().map(String::as_str));
    // And which file this very program is: a call that can change it is
    // asked about, wherever it was installed (finding J5).
    let program = std::env::current_exe()
        .ok()
        .and_then(|path| path.to_str().map(str::to_owned));
    let call = call.judged_by(program.as_deref());
    // First what one pass finds, at any length: the judge reads a call in
    // many forms, and a call can be made to keep it busy.
    if spells_what_is_refused(&call) {
        let _ = FIRST.set(Verdict::deny("ssh_files"));
    }
    // Then the judge, before anything is asked of anybody.
    let own = *OWN.get_or_init(|| call::verdict(&call, &[]));

    let mark = std::env::var(super::MARK_VARIABLE)
        .ok()
        .filter(|mark| super::is_mark(mark))
        .unwrap_or_default();
    // For a core that reads no line that says where the call runs: the
    // same call without that (finding J8 of the review of 24 December
    // 2026).
    let plain = call.plain_check_line(Some(&mark));
    if plain.len() > MAX_CHECK_LINE + 1 {
        return Verdict::ask("too_long");
    }
    let placed = Some(call.check_line(Some(&mark)))
        .filter(|line| call.is_placed() && line.len() <= MAX_CHECK_LINE + 1);
    let started = Instant::now();
    let named = std::env::var_os(super::SOCKET_VARIABLE).map(PathBuf::from);
    let (sockets, more) = sockets_to_ask(named.as_deref(), runtime);
    // Side by side: each has the whole patience, and one that never
    // answers holds up none of the others.
    let (said, answers) = mpsc::channel::<Verdict>();
    for (socket, is_named) in sockets {
        let (said, plain, placed) = (said.clone(), plain.clone(), placed.clone());
        let asked = std::thread::Builder::new().spawn(move || {
            let ask = |line: &[u8]| match reach(&socket) {
                Some(stream) => Some(verdict_from(stream, line, started)),
                // The socket of the pane must be there; another one where
                // nothing listens is a run that ended.
                None if is_named => Some(Verdict::ask("mimir_unreachable")),
                None => None,
            };
            // First with where the call runs. A core that does not read
            // that says so, and is asked once more without.
            let verdict = match placed.as_deref() {
                None => ask(&plain),
                Some(line) => match ask(line) {
                    Some(told) if is_not_read(&told) => ask(&plain),
                    told => told,
                },
            };
            if let Some(verdict) = verdict {
                let _ = said.send(verdict);
            }
        });
        if asked.is_err() {
            let _ = said.send(Verdict::ask("check_failed"));
        }
    }
    drop(said);
    let mut strictest = own;
    if more {
        strictest = strictest.or_stricter(Verdict::ask("check_failed"));
    }
    // Ends when every one has answered or given up; each gives up within
    // the patience for an answer.
    for verdict in answers {
        strictest = strictest.or_stricter(verdict);
    }
    strictest
}

/// Whether an answer says that the core did not read the line for its
/// form: `unreadable` from one that knows version 1 only, `newer` from one
/// that knows of versions above its own.
fn is_not_read(told: &Verdict) -> bool {
    told.decision == call::Decision::Ask && matches!(told.rule, "unreadable" | call::NEWER)
}

/// Whether a call spells what is refused, by one pass over its fields: a
/// command by the names written out in it, a path as it stands, and the
/// directory it runs in. Never more than the judge refuses for a path; for
/// a command it is the look the judge itself takes at one too long to be
/// read.
fn spells_what_is_refused(call: &Call) -> bool {
    call.directory()
        .is_some_and(command::directory_is_protected)
        || call.judged().any(|(name, value)| {
            if name == "command" {
                command::spells_barred_name(value)
            } else {
                command::path_names_ssh_files(value)
            }
        })
}

/// The sockets to ask, each with whether it is the one the variable of the
/// pane names: that one first, then every one in the place of the system,
/// none twice, [`MAX_MIMIRS`] at most. And whether there were more.
fn sockets_to_ask(named: Option<&Path>, runtime: Option<&Path>) -> (Vec<(PathBuf, bool)>, bool) {
    // The same file by another spelling is the same socket.
    let same = |one: &Path, other: &Path| {
        one == other
            || match (std::fs::canonicalize(one), std::fs::canonicalize(other)) {
                (Ok(one), Ok(other)) => one == other,
                _ => false,
            }
    };
    let mut sockets: Vec<(PathBuf, bool)> = Vec::new();
    if let Some(named) = named {
        sockets.push((named.to_path_buf(), true));
    }
    let mut more = false;
    for socket in every_socket(runtime) {
        if named.is_some_and(|named| same(named, &socket)) {
            continue;
        }
        if sockets.len() >= MAX_MIMIRS {
            more = true;
            break;
        }
        sockets.push((socket, false));
    }
    (sockets, more)
}

/// The socket every Mimir of this user would listen on here, of whichever
/// instance, whether one does or not.
fn every_socket(runtime: Option<&Path>) -> Vec<PathBuf> {
    // The shell around this program hands it no `XDG_RUNTIME_DIR`: an agent
    // could set that as well. This is where the system puts it.
    let system = PathBuf::from("/run/user").join(rustix::process::getuid().as_raw().to_string());
    let Ok(found) = std::fs::read_dir(runtime.unwrap_or(&system)) else {
        return Vec::new();
    };
    let mut sockets: Vec<PathBuf> = found
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(names::is_a_directory)
        })
        .map(|entry| entry.path().join(SOCKET))
        .collect();
    sockets.sort();
    sockets
}

/// A connection to a socket that only this user can have made, if somebody
/// listens there.
fn reach(socket: &Path) -> Option<UnixStream> {
    if !super::is_private_socket(socket) {
        return None;
    }
    UnixStream::connect(socket).ok()
}

/// What the Mimir at the other end says of the call in `line`.
fn verdict_from(mut stream: UnixStream, line: &[u8], started: Instant) -> Verdict {
    let left = ANSWER_PATIENCE
        .saturating_sub(started.elapsed())
        .max(Duration::from_millis(1));
    if stream.set_write_timeout(Some(left)).is_err() || stream.set_read_timeout(Some(left)).is_err()
    {
        return Verdict::ask("check_failed");
    }
    if stream.write_all(line).is_err() || stream.shutdown(std::net::Shutdown::Write).is_err() {
        return Verdict::ask("mimir_unreachable");
    }
    let mut answer = Vec::new();
    let read = BufReader::new(&stream)
        .take(MAX_ANSWER)
        .read_until(b'\n', &mut answer);
    if read.is_err() {
        return Verdict::ask(if started.elapsed() >= ANSWER_PATIENCE {
            "mimir_late"
        } else {
            "mimir_unreadable"
        });
    }
    // Exactly one of the fixed lines, or a question.
    Verdict::parse_answer(&answer).unwrap_or_else(|| Verdict::ask("mimir_unreadable"))
}
