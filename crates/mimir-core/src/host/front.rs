//! Who is in the foreground of the terminal of a pane, as a host over SSH
//! lists it: the other reading of the listing that says whether a shell
//! waits at its prompt ([`super::shell_waits_in`]). No question of its own to
//! the host, and no second script.

use super::{has_ended, MAX_SHELL_LISTING};

/// The foreground of a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Front {
    /// The processes of the foreground group that have not ended, each with
    /// its start in clock ticks.
    pub members: Vec<(u32, u64)>,
    /// Whether the terminal reads lines itself; `None` where the host cannot
    /// say it.
    pub reads_lines: Option<bool>,
}

/// What is needed of a `stat` line.
struct Line {
    process: u32,
    ended: bool,
    stopped: bool,
    group: i64,
    terminal_group: i64,
    started: u64,
}

impl Line {
    /// The name stands in brackets and may hold anything, brackets too: it
    /// runs to the last closing bracket.
    fn read(line: &str) -> Option<Self> {
        let (process, _) = line.split_once('(')?;
        let (_, behind) = line.rsplit_once(')')?;
        // From field 3, the state, on; the start is field 22.
        let fields: Vec<&str> = behind.split_whitespace().take(20).collect();
        let state = *fields.first()?;
        Some(Self {
            process: process.trim_end().parse().ok()?,
            ended: has_ended(state),
            stopped: matches!(state, "T" | "t"),
            group: fields.get(2)?.parse().ok()?,
            terminal_group: fields.get(5)?.parse().ok()?,
            started: fields.get(19)?.parse().ok()?,
        })
    }
}

/// Reads the listing. `None` for everything that does not read so from its
/// first line to its last: a host that cannot say who is in front, a process
/// that is gone, a member that is stopped and reads nothing.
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
    let mut members = Vec::new();
    for line in lines.by_ref() {
        if let Some(words) = line.strip_prefix("termios") {
            let words: Vec<&str> = words.split_whitespace().collect();
            let reads_lines = match (words.contains(&"icanon"), words.contains(&"-icanon")) {
                (true, false) => Some(true),
                (false, true) => Some(false),
                _ => None,
            };
            return lines.all(str::is_empty).then_some(Front {
                members,
                reads_lines,
            });
        }
        let member = Line::read(line)?;
        // Only processes of the foreground group were asked for.
        if member.group != first.terminal_group || member.stopped {
            return None;
        }
        if !member.ended {
            members.push((member.process, member.started));
        }
    }
    // Cut off before the word about the terminal.
    None
}

#[cfg(test)]
mod tests {
    use super::front_in;

    /// A `stat` line of a process of this group, with that group in front.
    fn stat(process: u32, name: &str, state: &str, group: u32, front: u32) -> String {
        format!(
            "{process} ({name}) {state} 1 {group} 7 34816 {front} 4194304 1 2 3 4 5 6 7 8 20 0 1 0 9{process} 10 11"
        )
    }

    /// The production change this fails for: the start read from another
    /// field (then the same agent is another one at the second look), or an
    /// ended process counted.
    #[test]
    fn the_members_of_the_foreground_are_named_with_their_start() {
        let shell = stat(40, "bash", "S", 40, 50);
        let agent = stat(50, "node (x) y", "S", 50, 50);
        let ended = stat(51, "git", "Z", 50, 50);
        let told = format!("{shell}\nfront\n{agent}\n{ended}\ntermios speed -icanon -echo\n");
        let front = front_in(told.as_bytes()).expect("a listing");
        assert_eq!(front.members, [(50, 950)]);
        assert_eq!(front.reads_lines, Some(false));

        let lines = format!("{shell}\nfront\n{agent}\ntermios icanon echo\n");
        assert_eq!(front_in(lines.as_bytes()).unwrap().reads_lines, Some(true));
        let silent = format!("{shell}\nfront\n{agent}\ntermios?\n");
        assert_eq!(front_in(silent.as_bytes()).unwrap().reads_lines, None);
    }

    /// The production change this fails for: a host that cannot say it, a
    /// listing that was cut, or a stopped agent read as an answer.
    #[test]
    fn what_does_not_read_as_a_listing_says_nothing() {
        let shell = stat(40, "bash", "S", 40, 50);
        let agent = stat(50, "claude", "S", 50, 50);
        let stopped = stat(50, "claude", "T", 50, 50);
        let elsewhere = stat(50, "claude", "S", 60, 50);
        for told in [
            String::new(),
            format!("{shell}\nfront?\ntermios?\n"),
            format!("{shell}\nfront\n{agent}\n"),
            format!("{shell}\nfront\n{stopped}\ntermios -icanon\n"),
            format!("{shell}\nfront\n{elsewhere}\ntermios -icanon\n"),
            format!("{shell}\nfront\nno process\ntermios -icanon\n"),
            format!("{shell}\nfront\n{agent}\ntermios -icanon\nmore\n"),
        ] {
            assert_eq!(front_in(told.as_bytes()), None, "{told}");
        }
    }
}
