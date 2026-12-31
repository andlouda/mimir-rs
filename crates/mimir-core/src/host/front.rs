//! Who is in the foreground of the terminal of a pane, as a host over SSH
//! lists it: the other reading of the listing that says whether a shell
//! waits at its prompt ([`super::shell_waits_in`]). And which file one
//! process there executes, as its system says it.

use super::{directory_text, has_ended, MAX_SHELL_LISTING};
use crate::lineage::DELETED;

/// The foreground of a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Front {
    /// The leader of the foreground group, with its start in clock ticks:
    /// what is typed is for it.
    pub leader: (u32, u64),
    /// The names the system has for the other processes of the group that
    /// have not ended. A process chooses its own.
    pub others: Vec<String>,
    /// The terminal hands on keys as they come: no lines, no echo, no
    /// signals. `false` as well where the host cannot say it.
    pub reads_keys: bool,
}

/// Which file a process executes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunsFile {
    /// The whole path, as the system says it.
    pub executable: String,
    /// The second word of its command line with its links followed, where it
    /// is a path from the root: the script, if the file is an interpreter.
    pub script: Option<String>,
}

/// What is needed of a `stat` line.
struct Line<'a> {
    process: u32,
    name: &'a str,
    ended: bool,
    stopped: bool,
    group: i64,
    terminal_group: i64,
    started: u64,
}

impl<'a> Line<'a> {
    /// The name stands in brackets and may hold anything, brackets too: it
    /// runs to the last closing bracket.
    fn read(line: &'a str) -> Option<Self> {
        let (process, _) = line.split_once('(')?;
        let (before, behind) = line.rsplit_once(')')?;
        let (_, name) = before.split_once('(')?;
        // From field 3, the state, on; the start is field 22.
        let fields: Vec<&str> = behind.split_whitespace().take(20).collect();
        let state = *fields.first()?;
        Some(Self {
            process: process.trim_end().parse().ok()?,
            name,
            ended: has_ended(state),
            stopped: matches!(state, "T" | "t"),
            group: fields.get(2)?.parse().ok()?,
            terminal_group: fields.get(5)?.parse().ok()?,
            started: fields.get(19)?.parse().ok()?,
        })
    }
}

/// Whether the words of `stty -a` say that the terminal hands on keys:
/// `-icanon`, `-echo` and `-isig`, and none of them contradicted.
fn hands_on_keys(words: &str) -> bool {
    let words: Vec<&str> = words.split_whitespace().collect();
    [("icanon", "-icanon"), ("echo", "-echo"), ("isig", "-isig")]
        .iter()
        .all(|(on, off)| words.contains(off) && !words.contains(on))
}

/// Reads the listing. `None` for everything that does not read so from its
/// first line to its last: a host that cannot say who is in front, a process
/// that is gone, a group without its leader, a member that is stopped and
/// reads nothing.
pub(crate) fn front_in(told: &[u8]) -> Option<Front> {
    if told.len() > MAX_SHELL_LISTING {
        return None;
    }
    let text = std::str::from_utf8(told).ok()?;
    let mut lines = text.split('\n');
    let first = Line::read(lines.next()?)?;
    if lines.next() != Some("front") || first.terminal_group <= 0 {
        return None;
    }
    let mut leader = None;
    let mut others = Vec::new();
    for line in lines.by_ref() {
        if let Some(words) = line.strip_prefix("termios") {
            let front = Front {
                leader: leader?,
                others,
                reads_keys: hands_on_keys(words),
            };
            return lines.all(str::is_empty).then_some(front);
        }
        let member = Line::read(line)?;
        // Only processes of the foreground group were asked for.
        if member.group != first.terminal_group || member.stopped {
            return None;
        }
        if member.ended {
            continue;
        }
        // The group has the number of its leader.
        if i64::from(member.process) == first.terminal_group {
            leader = Some((member.process, member.started));
        } else {
            others.push(member.name.to_owned());
        }
    }
    // Cut off before the word about the terminal.
    None
}

/// Reads which file a process executes: one path, and perhaps that of its
/// script. `None` for everything that does not read so.
pub(crate) fn runs_in(told: &[u8]) -> Option<RunsFile> {
    let told = told.strip_suffix(b"\n")?;
    let mut lines = told.split(|byte| *byte == b'\n');
    let executable = directory_text(lines.next()?)?;
    let script = match lines.next() {
        Some(script) => Some(directory_text(script)?),
        None => None,
    };
    if lines.next().is_some() {
        return None;
    }
    // An update may have replaced it since; the path still says which
    // program it is.
    let executable = executable
        .strip_suffix(DELETED)
        .map_or_else(|| executable.clone(), str::to_owned);
    Some(RunsFile { executable, script })
}

#[cfg(test)]
mod tests {
    use super::{front_in, runs_in, RunsFile};

    const KEYS: &str = "termios speed -isig -icanon -echo";

    /// A `stat` line of a process of this group, with that group in front.
    fn stat(process: u32, name: &str, state: &str, group: u32, front: u32) -> String {
        format!(
            "{process} ({name}) {state} 1 {group} 7 34816 {front} 4194304 1 2 3 4 5 6 7 8 20 0 1 0 9{process} 10 11"
        )
    }

    /// The production change this fails for: the start read from another
    /// field (then the same agent is another one at the second look), an
    /// ended process counted, or another member taken for the leader.
    #[test]
    fn the_leader_of_the_foreground_is_named_with_its_start() {
        let shell = stat(40, "bash", "S", 40, 50);
        let agent = stat(50, "node (x) y", "S", 50, 50);
        let tool = stat(49, "ssh", "S", 50, 50);
        let ended = stat(51, "git", "Z", 50, 50);
        let told = format!("{shell}\nfront\n{tool}\n{agent}\n{ended}\n{KEYS}\n");
        let front = front_in(told.as_bytes()).expect("a listing");
        assert_eq!(front.leader, (50, 950));
        assert_eq!(front.others, ["ssh"]);
        assert!(front.reads_keys);

        // Lines, an echo, signals (a line editor of a shell leaves them on),
        // and a host that cannot say it.
        for modes in [
            "termios -isig icanon -echo",
            "termios -isig -icanon echo",
            "termios isig -icanon -echo",
            "termios?",
        ] {
            let told = format!("{shell}\nfront\n{agent}\n{modes}\n");
            assert!(!front_in(told.as_bytes()).unwrap().reads_keys, "{modes}");
        }
    }

    /// The production change this fails for: a host that cannot say it, a
    /// listing that was cut, a group whose leader is gone or a stopped agent
    /// read as an answer.
    #[test]
    fn what_does_not_read_as_a_listing_says_nothing() {
        let shell = stat(40, "bash", "S", 40, 50);
        let agent = stat(50, "claude", "S", 50, 50);
        let stopped = stat(50, "claude", "T", 50, 50);
        let elsewhere = stat(50, "claude", "S", 60, 50);
        let member = stat(51, "claude", "S", 50, 50);
        for told in [
            String::new(),
            format!("{shell}\nfront?\ntermios?\n"),
            format!("{shell}\nfront\n{agent}\n"),
            format!("{shell}\nfront\n{KEYS}\n"),
            format!("{shell}\nfront\n{member}\n{KEYS}\n"),
            format!("{shell}\nfront\n{stopped}\n{KEYS}\n"),
            format!("{shell}\nfront\n{elsewhere}\n{KEYS}\n"),
            format!("{shell}\nfront\nno process\n{KEYS}\n"),
            format!("{shell}\nfront\n{agent}\n{KEYS}\nmore\n"),
        ] {
            assert_eq!(front_in(told.as_bytes()), None, "{told}");
        }
    }

    /// The production change this fails for: a cut or strange answer about
    /// the file of a process read as one.
    #[test]
    fn the_file_of_a_process_is_one_path_and_perhaps_a_script() {
        let runs = |executable: &str, script: Option<&str>| {
            Some(RunsFile {
                executable: executable.to_owned(),
                script: script.map(str::to_owned),
            })
        };
        assert_eq!(runs_in(b"/bin/bash\n"), runs("/bin/bash", None));
        assert_eq!(
            runs_in(b"/usr/bin/node\n/usr/lib/x/cli.js\n"),
            runs("/usr/bin/node", Some("/usr/lib/x/cli.js"))
        );
        assert_eq!(
            runs_in(b"/usr/bin/claude (deleted)\n"),
            runs("/usr/bin/claude", None)
        );
        for told in [
            &b""[..],
            b"\n",
            b"/usr/bin/claude",
            b"claude\n",
            b"/usr/bin/claude\nx\n",
            b"/usr/bin/node\n/a\n/b\n",
            b"/usr/bin/cl\taude\n",
        ] {
            assert_eq!(runs_in(told), None, "{told:?}");
        }
    }
}
