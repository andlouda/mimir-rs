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
/// It ends as before when its input ends, which it does with the agent.
pub fn leave_the_group_of_the_agent() {
    if !std::io::stdin().is_terminal() {
        let _ = rustix::process::setpgid(None, None);
    }
}
