//! `mimir mcp` keeps out of the terminal of its agent.
//!
//! An agent starts its servers in its own process group, which is the
//! foreground group of its terminal. This one protects its memory
//! (`crate::harden`), so nobody can see from outside that it does not have
//! the terminal open, and the proof that the agent sits there alone
//! (`crate::agent_front`) would fail for every agent that uses Mimir.

use std::io::IsTerminal;

/// Goes into a process group of its own. Not where somebody starts it by
/// hand at a terminal: from there it could not read any more. Nothing hangs
/// on whether it works (it cannot for the leader of a session, which has a
/// group of its own already): then talking to that agent asks.
///
/// It ends when its input ends, which it does with the agent; also out of a
/// call that waits for the user then ([`super::input_end`]).
pub fn leave_the_group_of_the_agent() {
    if !std::io::stdin().is_terminal() {
        let _ = rustix::process::setpgid(None, None);
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    /// Set for the second run of the test below, which is the one that
    /// leaves its group.
    const LEAVES: &str = "MIMIR_TEST_LEAVES_ITS_GROUP";
    const NAME: &str = "mcp::own_group::tests::it_leaves_the_group_and_keeps_its_parent";

    /// The production change this fails for: `mimir mcp` staying in the
    /// process group of its agent (the proof that the agent sits at its
    /// terminal alone then fails for every agent that uses Mimir), or
    /// leaving its parent with the group: who a client is, and the program
    /// it is pinned to, are read along its parents (`crate::lineage`).
    ///
    /// The test runs itself a second time with its input from a pipe, as an
    /// agent starts its servers, and that run says what it is afterwards.
    #[test]
    fn it_leaves_the_group_and_keeps_its_parent() {
        if std::env::var_os(LEAVES).is_some() {
            super::leave_the_group_of_the_agent();
            let stat = std::fs::read("/proc/self/stat").expect("its own line");
            let group = crate::host::stat_fields(&stat).expect("fields").group;
            let parent = std::os::unix::process::parent_id();
            println!("left:{}:{group}:{parent}", std::process::id());
            return;
        }
        let again = Command::new(std::env::current_exe().expect("this program"))
            .args(["--exact", NAME, "--nocapture"])
            .env(LEAVES, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the test once more");
        let started = again.id();
        let said = again.wait_with_output().expect("its end");
        let said = String::from_utf8_lossy(&said.stdout);
        let line = said
            .lines()
            .find_map(|line| line.split("left:").nth(1))
            .unwrap_or_else(|| panic!("the second run said nothing: {said}"));
        let numbers: Vec<u32> = line
            .split(':')
            .filter_map(|number| number.trim().parse().ok())
            .collect();
        assert_eq!(numbers.len(), 3, "{line}");
        assert_eq!(numbers[0], started, "the run that answered");
        assert_eq!(numbers[1], started, "a group of its own, which it leads");
        assert_eq!(numbers[2], std::process::id(), "its parent is the same");
    }
}
