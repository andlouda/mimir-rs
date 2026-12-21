//! The mark of a shell that Mimir starts on a host without a session.
//!
//! Such a shell is not the first process of its pane: that is the local
//! `ssh`, and over the shared connection nothing says which of the shells
//! on the host is the pane's. So the shell gets a mark in its environment
//! ([`VARIABLE`]): 32 random hexadecimal digits, new for every pane. The
//! host looks for the processes of the login user that carry exactly this
//! mark, and takes as the shell the one whose parent does not carry it
//! (`marked_root_in`). Only exactly one such process is the shell: two (a
//! copy, a spoof, a program that left the pane) or none are "cannot
//! tell".
//!
//! The mark is no secret, but it is not shown either: it goes into no log,
//! no audit entry, no title and no message, and [`PaneMark`] does not
//! print it.

use std::fmt;

/// The variable that holds the mark in the environment of the shell.
pub const VARIABLE: &str = "MIMIR_PANE_MARK";
/// How many hexadecimal digits a mark has.
pub const LENGTH: usize = 32;
/// The most bytes a host may tell about the processes with a mark.
pub(crate) const MAX_MARKED_LISTING: usize = 64 << 10;

/// The mark of one pane: exactly [`LENGTH`] digits of `0-9a-f`, nothing
/// else. Only a value of this form goes to a host.
#[derive(Clone, PartialEq, Eq)]
pub struct PaneMark(String);

impl PaneMark {
    /// A new mark from the random source of the system. `None` if that
    /// cannot be read.
    pub fn new() -> Option<Self> {
        let random = crate::store::Store::new_id().ok()?;
        Self::parse(&random)
    }

    /// The mark in this text, if the text is one: exactly [`LENGTH`]
    /// digits of `0-9a-f`.
    pub fn parse(text: &str) -> Option<Self> {
        let fits = text.len() == LENGTH
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        fits.then(|| Self(text.to_owned()))
    }

    /// The digits, for the start of the shell and the question to the
    /// host. Nowhere else.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PaneMark {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PaneMark(..)")
    }
}

/// The ids of the user in a line of `/proc/<pid>/status` that starts with
/// `Uid:`: the real one and the effective one.
fn user_ids(line: &str) -> Option<(u32, u32)> {
    let mut ids = line.strip_prefix("Uid:")?.split_whitespace();
    let number = |word: &str| {
        if word.is_empty() || !word.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        word.parse::<u32>().ok()
    };
    let real = number(ids.next()?)?;
    let effective = number(ids.next()?)?;
    Some((real, effective))
}

/// The number of a process and that of its parent, from its line of
/// `/proc/<pid>/stat`. The name stands in brackets and may hold anything,
/// brackets too: it runs to the last closing bracket of the line.
pub(crate) fn process_and_parent(line: &str) -> Option<(u32, u32)> {
    let open = line.find(" (")?;
    let close = line.rfind(')')?;
    if close <= open {
        return None;
    }
    let digits = |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    let process = &line[..open];
    // state, parent.
    let parent = line[close + 1..].split_whitespace().nth(1)?;
    if !digits(process) || !digits(parent) {
        return None;
    }
    let process = process.parse::<u32>().ok().filter(|number| *number != 0)?;
    Some((process, parent.parse::<u32>().ok()?))
}

/// The shell of a pane, from what a host told about the processes with
/// its mark: first the `Uid:` line of the process that asked (the login
/// user), then for every process with the mark its `Uid:` line and its
/// `stat` line.
///
/// Of the processes of the login user (real and effective id both its
/// own) with the mark, the one whose parent is not among them. `None` if
/// there is no such process or more than one, and for everything a host
/// tells that does not read so: no text, more than
/// `MAX_MARKED_LISTING`, a line out of its form, a process told twice.
pub(crate) fn marked_root_in(told: &[u8]) -> Option<u32> {
    if told.is_empty() || told.len() > MAX_MARKED_LISTING {
        return None;
    }
    let text = std::str::from_utf8(told).ok()?;
    let text = text.strip_suffix('\n').unwrap_or(text);
    let mut lines = text.split('\n');
    let (me, _) = user_ids(lines.next()?)?;
    let rest: Vec<&str> = lines.collect();
    if !rest.len().is_multiple_of(2) {
        return None;
    }
    let mut marked: Vec<(u32, u32)> = Vec::new();
    let mut seen: Vec<u32> = Vec::new();
    for pair in rest.chunks(2) {
        let (real, effective) = user_ids(pair[0])?;
        let (process, parent) = process_and_parent(pair[1])?;
        if seen.contains(&process) {
            return None;
        }
        seen.push(process);
        // Another user's process is none of the pane's, whatever it holds.
        if real == me && effective == me {
            marked.push((process, parent));
        }
    }
    let mut roots = marked
        .iter()
        .filter(|(_, parent)| !marked.iter().any(|(process, _)| process == parent))
        .map(|(process, _)| *process);
    let root = roots.next()?;
    roots.next().is_none().then_some(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `Uid:` line of a process of this user.
    fn uid(user: u32) -> String {
        format!("Uid:\t{user}\t{user}\t{user}\t{user}\n")
    }

    /// A process with the mark: its `Uid:` line and its `stat` line.
    fn marked(user: u32, process: u32, name: &str, parent: u32) -> String {
        format!(
            "{}{process} ({name}) S {parent} {process} {process} 34816 {process} 4194560 0\n",
            uid(user)
        )
    }

    #[test]
    fn a_mark_is_exactly_thirty_two_lowercase_hexadecimal_digits() {
        let good = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            PaneMark::parse(good).map(|mark| mark.0),
            Some(good.to_owned())
        );
        for bad in [
            "",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            "0123456789ABCDEF0123456789abcdef",
            "0123456789abcdef0123456789abcdeg",
            "0123456789abcdef0123456789abcd f",
            "0123456789abcdef0123456789abc'ef",
            "0123456789abcdef0123456789abcd\n",
            "$(reboot)89abcdef0123456789abcde",
        ] {
            assert_eq!(PaneMark::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_new_mark_is_random_and_does_not_show_itself() {
        let one = PaneMark::new().expect("the system has a random source");
        let other = PaneMark::new().expect("the system has a random source");
        assert_eq!(PaneMark::parse(one.as_str()).as_ref(), Some(&one));
        assert_ne!(one, other);
        let shown = format!("{one:?}");
        assert!(!shown.contains(one.as_str()), "{shown}");
    }

    #[test]
    fn the_shell_is_the_one_marked_process_whose_parent_has_no_mark() {
        // The shell alone, below `sshd`.
        let alone = format!("{}{}", uid(1000), marked(1000, 40, "bash", 30));
        assert_eq!(marked_root_in(alone.as_bytes()), Some(40));
        // Its children inherit the mark; the shell stays the one.
        let with_children = format!(
            "{}{}{}{}",
            uid(1000),
            marked(1000, 41, "vim", 40),
            marked(1000, 40, "bash", 30),
            marked(1000, 42, "sh", 41)
        );
        assert_eq!(marked_root_in(with_children.as_bytes()), Some(40));
        // A process of another user with the mark is not the pane's.
        let other_user = format!(
            "{}{}{}",
            uid(1000),
            marked(0, 50, "bash", 1),
            marked(1000, 40, "bash", 30)
        );
        assert_eq!(marked_root_in(other_user.as_bytes()), Some(40));
    }

    #[test]
    fn none_or_two_marked_roots_cannot_be_told() {
        // No process with the mark: the shell is gone or never had it.
        assert_eq!(marked_root_in(uid(1000).as_bytes()), None);
        // Two roots: a copy of the mark, or a program that left the pane.
        let two = format!(
            "{}{}{}",
            uid(1000),
            marked(1000, 40, "bash", 30),
            marked(1000, 60, "sleep", 1)
        );
        assert_eq!(marked_root_in(two.as_bytes()), None);
        // A child of another user's process with the mark has a parent
        // that does not count, and is a root of its own.
        let below_another = format!(
            "{}{}{}{}",
            uid(1000),
            marked(1000, 40, "bash", 30),
            marked(0, 41, "su", 40),
            marked(1000, 42, "bash", 41)
        );
        assert_eq!(marked_root_in(below_another.as_bytes()), None);
        // A process that changed its effective id is not the user's own.
        let setuid = format!(
            "{}Uid:\t1000\t0\t0\t0\n40 (bash) S 30 40 40 34816 40 0\n",
            uid(1000)
        );
        assert_eq!(marked_root_in(setuid.as_bytes()), None);
        // Processes that form a ring have no root.
        let ring = format!(
            "{}{}{}",
            uid(1000),
            marked(1000, 40, "bash", 41),
            marked(1000, 41, "bash", 40)
        );
        assert_eq!(marked_root_in(ring.as_bytes()), None);
    }

    #[test]
    fn what_a_host_tells_about_marked_processes_that_does_not_read_so_is_nothing() {
        let shell = marked(1000, 40, "bash", 30);
        for told in [
            String::new(),
            "\n".to_owned(),
            shell.clone(),
            format!("Uid:\tx\t1000\n{shell}"),
            format!("{}Uid:\t1000\t1000\n", uid(1000)),
            format!("{}{shell}garbage\n", uid(1000)),
            format!(
                "{}Uid:\t1000\t1000\t1000\t1000\n40 (bash S 30 40\n",
                uid(1000)
            ),
            format!(
                "{}Uid:\t1000\t1000\t1000\t1000\nx40 (bash) S 30 40\n",
                uid(1000)
            ),
            format!("{}Uid:\t1000\t1000\t1000\t1000\n40 (bash) S\n", uid(1000)),
            format!(
                "{}Uid:\t1000\t1000\t1000\t1000\n0 (bash) S 30 40\n",
                uid(1000)
            ),
            format!(
                "{}Uid:\t1000\t1000\t1000\t1000\n40 (bash) S -1 40\n",
                uid(1000)
            ),
            // The same process twice.
            format!("{}{shell}{shell}", uid(1000)),
        ] {
            assert_eq!(marked_root_in(told.as_bytes()), None, "{told:?}");
        }
        // A name with brackets and blanks runs to the last bracket.
        let odd = format!("{}{}", uid(1000), marked(1000, 40, "a) (b", 30));
        assert_eq!(marked_root_in(odd.as_bytes()), Some(40));
        // Bytes that are no text, and more than a host may tell.
        let mut not_text = uid(1000).into_bytes();
        not_text.extend_from_slice(b"Uid:\t1000\t1000\n40 (\xff) S 30 40\n");
        assert_eq!(marked_root_in(&not_text), None);
        let mut long = format!("{}{shell}", uid(1000)).into_bytes();
        long.resize(MAX_MARKED_LISTING + 1, b' ');
        assert_eq!(marked_root_in(&long), None);
    }
}
