//! "Done" from a session file whose last entry names no reason for
//! stopping is held back for one round (audit finding A6).
//!
//! Claude Code adds an entry for every block of a message. Whether the
//! entries before the last block of a message carry the reason the message
//! stopped for is not the same in every version: a file may end, in the
//! middle of a turn, with text or thoughts of the agent and no reason
//! (`Ending::Unclosed`), and so does a file of an older version at the end
//! of every turn. The two cannot be told apart by the entry. They can by
//! time: in the middle of a turn the file changes again at once.
//!
//! So a round that reads such an end tells "working" and remembers that
//! the end is not settled ([`first_look`]); the round that finds the file
//! unchanged tells "done" ([`same_again`]). An agent that the round before
//! did not know is told as done at once: nothing was seen working, and
//! nobody is told that it finished.
//!
//! The same step counts for how many rounds a file has stayed as it is,
//! which the check of the hooks against the file needs
//! ([`crate::hooks::reconcile`]).

use mimir_proto::AgentState;

use super::Remembered;

/// What a round tells of a file that it read for the first time with an
/// end that is not settled, and whether the next round has to look again.
/// `before` is what the round before knew of the session of this pane.
pub(super) fn first_look(before: Option<&Remembered>) -> (AgentState, bool) {
    match before {
        Some(_) => (AgentState::Working, true),
        None => (AgentState::Done, false),
    }
}

/// What a round keeps of a file that is as the round before read it: an
/// end that was not settled is now, and the agent is done.
pub(super) fn same_again(known: Remembered) -> Remembered {
    Remembered {
        state: if known.unsettled {
            AgentState::Done
        } else {
            known.state
        },
        // No tool runs in a turn that is over.
        running: if known.unsettled {
            None
        } else {
            known.running.clone()
        },
        unsettled: false,
        quiet: known.quiet.saturating_add(1),
        ..known
    }
}

#[cfg(test)]
mod tests {
    use mimir_proto::AgentStamp;

    use super::*;

    fn known(state: AgentState, unsettled: bool) -> Remembered {
        Remembered {
            stamp: AgentStamp {
                file: "s.jsonl".to_owned(),
                size: 10,
                modified_ms: 1,
            },
            state,
            running: None,
            subagents: 0,
            unsettled,
            quiet: 0,
        }
    }

    // Fails if `first_look` tells `Done` for a session that was known
    // (revert its first arm to `(AgentState::Done, false)`): that is the
    // "done" in the middle of a turn.
    #[test]
    fn an_end_without_a_reason_is_done_only_when_the_file_stayed_for_a_round() {
        let working = known(AgentState::Working, false);
        let (told, again) = first_look(Some(&working));
        assert_eq!((told, again), (AgentState::Working, true));
        // The next round finds the file unchanged: done, and settled.
        let held = same_again(known(told, again));
        assert_eq!(held.state, AgentState::Done);
        assert!(!held.unsettled);
        assert_eq!(held.quiet, 1);
        // And stays so, counting the rounds.
        let later = same_again(held);
        assert_eq!((later.state, later.quiet), (AgentState::Done, 2));
        // An agent nobody saw working is done at once.
        assert_eq!(first_look(None), (AgentState::Done, false));
        // A settled state is never changed by looking again.
        let works = same_again(known(AgentState::Working, false));
        assert_eq!(works.state, AgentState::Working);
    }
}
