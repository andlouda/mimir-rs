//! Which agent program sits at the terminal of a pane, proven by the system
//! of this machine (`docs/SPEC.md`, "Mit dem Programm im Pane sprechen").
//!
//! What is typed into a pane goes into the input of its terminal, and
//! whoever of the foreground group reads next gets it: a program that does
//! not read leaves it to the shell behind it, and a second program in the
//! group may take it from the agent. So "the shell does not wait at its
//! prompt" says nothing about who will read (findings H1 to H3 of the review
//! of `w-auto5`). [`InFront::Agent`] is said only if all of this was seen:
//!
//! - the leader of the foreground group of the terminal executes a file at a
//!   path an agent is installed at (`mimir_agents::front`), and has the
//!   terminal open;
//! - no other program of that group has the terminal open. One that nobody
//!   may look into (`sudo`, `ssh`) counts as one that has;
//! - the terminal hands on keys as they come: no lines, no echo, no signals
//!   (`-icanon -echo -isig`). A build, `sleep` and `cat` leave it reading
//!   lines, a shell at its prompt leaves the signals on;
//! - the same group is still in front, and its leader the same process, when
//!   all of that was read.
//!
//! Everything else is [`InFront::Unknown`], but for one: where the leader is
//! seen for certain and is no agent, it is [`InFront::Other`]. Neither lets
//! anything through.
//!
//! Of a pane on an SSH host none of this can be seen; what the host says
//! there instead is in [`on_host`], and is named as that.

use std::os::unix::fs::{FileTypeExt, MetadataExt};

use mimir_agents::front::{agent_installed, script_of};
use mimir_proto::{AgentEvidence, AgentInFront, AgentProgram, InFront, Response};
use tokio::time::timeout;

use crate::agent::{first_of, Root, REMOTE_PATIENCE};
use crate::host::{pts_number, stat_fields, terminal_modes, Host, StatFields, TerminalModes};
use crate::lineage::{seen_in_proc, ProcessId, DELETED};

pub(crate) mod on_host;

/// How many words of a command line are looked at: the interpreter and its
/// script are the first two.
const WORDS: usize = 4;
/// The most processes a foreground group may have to be looked through.
const MOST_IN_FRONT: usize = 256;
/// The major number of pseudo terminals (`/dev/pts/<n>`).
const PTS_MAJOR: u32 = 136;
/// `/dev/tty`, the terminal of whoever opens it.
const OWN_TERMINAL: (u32, u32) = (5, 0);

/// Whether a process has the terminal of the pane open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Holds {
    Yes,
    No,
    /// Nobody may look: it may.
    Unreadable,
}

/// A process of the foreground group that has not ended.
#[derive(Debug, Clone)]
pub(crate) struct Member {
    pub(crate) number: u32,
    pub(crate) started: u64,
    /// The file it executes; `None` where that cannot be read.
    pub(crate) executable: Option<String>,
    /// The script it runs, with its links followed; `None` where it is no
    /// interpreter, or where nobody can say which file that is.
    pub(crate) script: Option<String>,
    pub(crate) holds: Holds,
}

impl Member {
    /// The agent it is, and the path that says so.
    fn agent(&self) -> Option<(AgentProgram, &str)> {
        agent_installed(self.executable.as_deref()?, self.script.as_deref())
    }
}

/// What was seen at the terminal of a pane.
#[derive(Debug, Clone)]
pub(crate) struct Seen {
    /// The number of the foreground group, which is that of its leader.
    pub(crate) group: u32,
    pub(crate) members: Vec<Member>,
    pub(crate) modes: Option<TerminalModes>,
}

/// The rule, over what was seen.
pub(crate) fn who(seen: &Seen) -> InFront {
    let Some(leader) = seen
        .members
        .iter()
        .find(|member| member.number == seen.group)
    else {
        return InFront::Unknown;
    };
    if leader.executable.is_none() {
        return InFront::Unknown;
    }
    let Some((program, path)) = leader.agent() else {
        return InFront::Other;
    };
    // What lies in a place every program may write to is not taken for the
    // agent, however it is installed there (finding M3 of the review of
    // `w-auto6`): asked instead.
    let in_scratch = |member: &Member| member.executable.as_deref().is_some_and(is_scratch);
    if is_scratch(path) || seen.members.iter().any(in_scratch) {
        return InFront::Unknown;
    }
    let alone = seen.members.iter().all(|member| match member.holds {
        Holds::No => true,
        // A start script and the program it runs are one agent.
        Holds::Yes => member.agent().is_some_and(|(other, _)| other == program),
        Holds::Unreadable => false,
    });
    let keys = seen
        .modes
        .is_some_and(|modes| !modes.reads_lines && !modes.echoes && !modes.signals);
    if leader.holds != Holds::Yes || !alone || !keys {
        return InFront::Unknown;
    }
    InFront::Agent(AgentInFront {
        program,
        process: leader.number,
        started: leader.started,
        evidence: AgentEvidence::Proof,
        path: Some(path.to_owned()),
    })
}

/// The places every program of the machine may write to. A program that
/// runs from one of them is no agent anybody installed.
const SCRATCH: [&str; 3] = ["/tmp/", "/var/tmp/", "/dev/shm/"];

fn is_scratch(executable: &str) -> bool {
    SCRATCH.iter().any(|place| executable.starts_with(place))
}

/// Whether a `stat` line says that its process is stopped (`T`) or held by
/// a tracer (`t`): it reads nothing then, and the shell behind it takes the
/// terminal back a moment later (finding M1 of the review of `w-auto6`).
fn is_stopped(stat: &[u8]) -> bool {
    let Some(close) = stat.iter().rposition(|byte| *byte == b')') else {
        return false;
    };
    let state = stat[close + 1..].iter().find(|byte| **byte != b' ');
    matches!(state, Some(b'T' | b't'))
}

/// How many bytes wait unread in the input of the terminal of this process,
/// which is the first one of a pane; `None` if that cannot be asked.
pub(crate) fn unread(process: u32, terminals: &str) -> Option<u64> {
    let fields = fields_of(process)?;
    crate::host::terminal_unread(terminals, fields.terminal)
}

/// Looks at the terminal of this process, which is the first one of a pane.
/// `terminals` is the directory its number counts in. `None` if something
/// could not be read that has to be.
pub(crate) fn look(process: u32, terminals: &str) -> Option<InFront> {
    // Where the system hides the processes of other users (`hidepid`), a
    // `sudo` in the group would not be seen: nothing can be said there. The
    // first process is another user's.
    std::fs::read("/proc/1/stat").ok()?;
    let before = fields_of(process)?;
    let group = u32::try_from(before.terminal_group)
        .ok()
        .filter(|group| *group > 0)?;
    let terminal = pts_number(before.terminal)?;
    let mut members = Vec::new();
    for entry in std::fs::read_dir("/proc").ok()? {
        let name = entry.ok()?.file_name();
        let Some(number) = name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        match member(number, before.terminal_group, terminal) {
            Looked::Member(member) => members.push(member),
            Looked::NotInFront => {}
            Looked::Unclear => return None,
        }
        if members.len() > MOST_IN_FRONT {
            return None;
        }
    }
    let modes = terminal_modes(terminals, before.terminal);
    let found = who(&Seen {
        group,
        members,
        modes,
    });
    // Looked at last: all of the above was read one after the other.
    let after = fields_of(process)?;
    let same_front =
        after.terminal_group == before.terminal_group && after.terminal == before.terminal;
    let same_agent = match &found {
        InFront::Agent(agent) => {
            seen_in_proc(agent.process).is_some_and(|seen| seen.started == agent.started)
        }
        InFront::Other | InFront::Unknown => true,
    };
    (same_front && same_agent).then_some(found)
}

fn fields_of(process: u32) -> Option<StatFields> {
    stat_fields(&std::fs::read(format!("/proc/{process}/stat")).ok()?)
}

enum Looked {
    Member(Member),
    /// Of another group, or ended.
    NotInFront,
    /// It runs and does not read as a process.
    Unclear,
}

/// Looks at one process. One that ends meanwhile is none.
fn member(number: u32, group: i64, terminal: u32) -> Looked {
    let unless_gone = || {
        if has_gone(number) {
            Looked::NotInFront
        } else {
            Looked::Unclear
        }
    };
    let Ok(stat) = std::fs::read(format!("/proc/{number}/stat")) else {
        return unless_gone();
    };
    let Some(fields) = stat_fields(&stat) else {
        return unless_gone();
    };
    if fields.group != group || fields.ended {
        return Looked::NotInFront;
    }
    // One of the group that is stopped does not read: nothing is proven.
    if is_stopped(&stat) {
        return Looked::Unclear;
    }
    let Some(seen) = seen_in_proc(number) else {
        return unless_gone();
    };
    let executable = executable_of(number);
    let script = executable
        .as_deref()
        .and_then(|executable| script_file(executable, &words_of(number)));
    let member = Member {
        number,
        started: seen.started,
        executable,
        script,
        holds: holds(number, terminal),
    };
    // What could not be read of one that has just ended says nothing.
    if has_gone(number) {
        return Looked::NotInFront;
    }
    Looked::Member(member)
}

/// Whether there is no such process any more, or only what is left of it.
fn has_gone(number: u32) -> bool {
    match std::fs::read(format!("/proc/{number}/stat")) {
        Ok(stat) => stat_fields(&stat).is_some_and(|fields| fields.ended),
        // A process that ends while its file is read answers `ESRCH`.
        Err(failure) => {
            failure.kind() == std::io::ErrorKind::NotFound
                || failure.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error())
        }
    }
}

/// The file a process executes, as the system says it. An update may have
/// replaced it since; the path still says which program it is.
fn executable_of(number: u32) -> Option<String> {
    let path = std::fs::read_link(format!("/proc/{number}/exe")).ok()?;
    let path = path.to_str()?;
    Some(path.strip_suffix(DELETED).unwrap_or(path).to_owned())
}

/// The file of the script an interpreter runs: `/usr/bin/codex` is a link
/// into the package, and only where it leads says whose it is.
fn script_file(executable: &str, words: &[String]) -> Option<String> {
    let script = script_of(executable, words)?;
    let file = std::fs::canonicalize(script).ok()?;
    Some(file.to_str()?.to_owned())
}

/// The first words of its command line; none where it cannot be read.
fn words_of(number: u32) -> Vec<String> {
    let line = std::fs::read(format!("/proc/{number}/cmdline")).unwrap_or_default();
    line.split(|byte| *byte == 0)
        .take(WORDS)
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect()
}

/// Whether a process has the terminal with this number open, by any of its
/// file descriptors. A terminal of the same number elsewhere counts too: it
/// errs towards asking.
fn holds(number: u32, terminal: u32) -> Holds {
    let Ok(open) = std::fs::read_dir(format!("/proc/{number}/fd")) else {
        return Holds::Unreadable;
    };
    for entry in open {
        let Ok(entry) = entry else {
            return Holds::Unreadable;
        };
        // Only what is named as a device is asked about: a file of a file
        // system that never answers would hold this look up, and with it
        // every other one (finding M4 of the review of `w-auto6`). A
        // terminal is named below `/dev` in the view of its process.
        match std::fs::read_link(entry.path()) {
            Ok(named) if named.starts_with("/dev") => {}
            Ok(_) => continue,
            // Closed since it was listed.
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Holds::Unreadable,
        }
        // What the descriptor leads to, not the link itself.
        let about = match std::fs::metadata(entry.path()) {
            Ok(about) => about,
            // Closed since it was listed.
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Holds::Unreadable,
        };
        if !about.file_type().is_char_device() {
            continue;
        }
        let device = (
            rustix::fs::major(about.rdev()),
            rustix::fs::minor(about.rdev()),
        );
        if device == (PTS_MAJOR, terminal) || device == OWN_TERMINAL {
            return Holds::Yes;
        }
    }
    Holds::No
}

/// The agent that is proven to be in front of a pane of this machine, by its
/// process. `None` for every other answer.
pub(crate) async fn process_in_front(host: &dyn Host, root: Root) -> Option<ProcessId> {
    match front_of(host, root).await {
        InFront::Agent(agent) => Some(ProcessId::seen(agent.process, agent.started)),
        _ => None,
    }
}

/// Answers [`mimir_proto::Request::AgentInFront`] for a pane whose first
/// process is `root`. No first process, a host that fails, cannot say it or
/// does not answer in time: unknown, and never anything else.
pub(crate) async fn answer(host: &dyn Host, root: Root) -> Response {
    let front = front_of(host, root).await;
    Response::AgentInFront { front }
}

async fn front_of(host: &dyn Host, root: Root) -> InFront {
    let asked = async {
        let first = first_of(host, root).await.ok().flatten()?;
        host.agent_in_front(first).await.ok()
    };
    let front = timeout(REMOTE_PATIENCE, asked).await;
    front.ok().flatten().unwrap_or_default()
}
