//! The end of the input is the end of the agent: a call that still waits for
//! the user then is taken back (finding L2 of the review of `w-auto6`).
//!
//! `mimir mcp` keeps out of the process group of its agent
//! ([`super::own_group`]), so the hang-up of the terminal does not reach it.
//! Its input ends with the agent, but the thread that answers is still in
//! its call: the question stayed in Mimir's window, and a yes was carried
//! out for an agent that was gone. The connection of that call is ended
//! here; Mimir drops the question with it.

use std::thread;
use std::time::Duration;

use super::Requests;

/// How long a call that was read before the end may still take. Whoever
/// pipes a list of requests in and closes the input at once gets the answers
/// for which nobody is asked.
const LAST_ANSWERS: Duration = Duration::from_secs(2);

impl Requests {
    /// Called on the thread that read the input, after its end: ends the
    /// connection of the call that still waits after [`LAST_ANSWERS`], and
    /// of every later one as soon as it waits ([`Requests::waits`]).
    pub(super) fn input_has_ended(&self) {
        thread::sleep(LAST_ANSWERS);
        let mut ids = self.ids();
        ids.ended = true;
        if let Some(cut) = ids.cutter.take() {
            ids.cut = true;
            cut();
        }
    }
}
