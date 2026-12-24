//! When a desktop notice is told, over many answers of the core (finding A6
//! of the audit `agents-data`): "is done" has to hold for one more answer,
//! and one pane gets at most one notice of a state in a while.
//!
//! Plain logic: every answer is handed to `notices` and then to
//! `Pace::round` with its moment, as the window does it
//! (`tell_desktop` in `src/workspace/agent.rs`). No test waits; the moments
//! are counted from one start.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use mimir_proto::AgentState::{Done, Unknown, Waiting, Working};
use mimir_proto::{AgentKind, AgentState, PaneAgent, PaneId};
use mimir_ui::desktop_notice::pace::{Pace, SAME_NOTICE_EVERY};
use mimir_ui::desktop_notice::{notices, NoticeState};

/// From one answer of the core to the next, as the window asks.
const ROUND: Duration = Duration::from_secs(2);

fn agents(states: &[(u64, AgentState)]) -> HashMap<PaneId, PaneAgent> {
    states
        .iter()
        .map(|&(pane, state)| {
            (
                PaneId(pane),
                PaneAgent {
                    pane: PaneId(pane),
                    kind: AgentKind::ClaudeCode,
                    directory: None,
                    state,
                    running: None,
                    from_hooks: false,
                    subagents: 0,
                    waits_for: None,
                },
            )
        })
        .collect()
}

/// No notice.
fn none() -> Vec<(u64, NoticeState)> {
    Vec::new()
}

/// The answers of the core, one after the other, and what is told of them.
struct Rounds {
    pace: Pace,
    before: Option<HashMap<PaneId, PaneAgent>>,
    start: Instant,
    /// How long after the start the last answer came.
    gone: Duration,
    front: Option<PaneId>,
    isolated: HashSet<PaneId>,
}

impl Rounds {
    /// Before the first answer of a run.
    fn new() -> Self {
        Self {
            pace: Pace::default(),
            before: None,
            // Only where the count starts: nothing here looks at the clock
            // again.
            start: Instant::now(),
            gone: Duration::ZERO,
            front: None,
            isolated: HashSet::new(),
        }
    }

    /// After a first answer in which every agent named works.
    fn working(panes: &[u64]) -> Self {
        let mut rounds = Self::new();
        let states: Vec<(u64, AgentState)> = panes.iter().map(|pane| (*pane, Working)).collect();
        assert_eq!(rounds.answer(&states), none());
        rounds
    }

    /// The next answer of the core, one round after the last: the panes
    /// that get a notice now, and for what.
    fn answer(&mut self, states: &[(u64, AgentState)]) -> Vec<(u64, NoticeState)> {
        self.gone += ROUND;
        let now = agents(states);
        let empty = HashMap::new();
        let (before, first) = match &self.before {
            Some(before) => (before, false),
            None => (&empty, true),
        };
        let changed = notices(before, &now, self.front, &self.isolated, first);
        let due = self.pace.round(
            &changed,
            &now,
            self.front,
            &self.isolated,
            self.start + self.gone,
        );
        self.before = Some(now);
        due.into_iter()
            .map(|(pane, state)| (pane.0, state))
            .collect()
    }
}

// "Is done" has to hold.

// Fails if a change into "done" is owed at once: in `Pace::round`
// (`src/desktop_notice/pace.rs`), `done_held = true` for a pane of `changed`
// turned into `done.owed = true`.
#[test]
fn done_is_told_once_it_has_held_for_one_more_answer() {
    let mut rounds = Rounds::working(&[1]);

    assert_eq!(rounds.answer(&[(1, Done)]), none());
    assert_eq!(rounds.answer(&[(1, Done)]), [(1, NoticeState::Done)]);
    // Once: nothing more while it stays done.
    for _ in 0..40 {
        assert_eq!(rounds.answer(&[(1, Done)]), none());
    }
}

// Fails with the same change, and if `done_held` is not given up where the
// agent is not done at the next answer (the `else` branch that sets
// `done_held = false`).
#[test]
fn a_done_that_is_working_again_at_the_next_answer_is_never_told() {
    let mut rounds = Rounds::working(&[1]);

    // A session file that ends with a text of the agent for a moment, in
    // every turn, for longer than any limit of time.
    for _ in 0..40 {
        assert_eq!(rounds.answer(&[(1, Done)]), none());
        assert_eq!(rounds.answer(&[(1, Working)]), none());
    }
    // Neither if the state cannot be told at the next answer, the agent is
    // gone by then, or it waits by then (that is told, and only that).
    assert_eq!(rounds.answer(&[(1, Done)]), none());
    assert_eq!(rounds.answer(&[(1, Unknown)]), none());
    assert_eq!(rounds.answer(&[(1, Working)]), none());
    assert_eq!(rounds.answer(&[(1, Done)]), none());
    assert_eq!(rounds.answer(&[]), none());
    assert_eq!(rounds.answer(&[(1, Working)]), none());
    assert_eq!(rounds.answer(&[(1, Done)]), none());
    assert_eq!(rounds.answer(&[(1, Waiting)]), [(1, NoticeState::Waiting)]);
    assert_eq!(rounds.answer(&[(1, Waiting)]), none());
}

// "Waits for you" is told at once.

// Fails if waiting is held back like "done": in `Pace::round`,
// `waiting.owed = true` for a pane of `changed` turned into a hold.
#[test]
fn waiting_is_told_with_the_answer_that_says_it() {
    let mut rounds = Rounds::working(&[1, 2]);

    assert_eq!(
        rounds.answer(&[(1, Waiting), (2, Working)]),
        [(1, NoticeState::Waiting)]
    );
    assert_eq!(rounds.answer(&[(1, Waiting), (2, Working)]), none());
    // An agent that is new and waits, too.
    assert_eq!(
        rounds.answer(&[(1, Waiting), (2, Working), (3, Waiting)]),
        [(3, NoticeState::Waiting)]
    );
}

#[test]
fn the_first_answer_of_a_run_tells_nothing_now_or_later() {
    let mut rounds = Rounds::new();

    assert_eq!(rounds.answer(&[(1, Waiting), (2, Done)]), none());
    for _ in 0..20 {
        assert_eq!(rounds.answer(&[(1, Waiting), (2, Done)]), none());
    }
}

// One notice per pane and state in a while.

// Fails without the limit: in `Pace::round`, the lines
// `if told.too_soon(at) { continue; }` taken out.
#[test]
fn a_wait_that_comes_and_goes_with_every_answer_is_told_once_in_a_while() {
    let mut rounds = Rounds::working(&[1]);

    // A host that answers every other round: the agent is not there, and
    // waits again, and so on. Each time it "begins to wait".
    let mut told = Vec::new();
    for _ in 0..60 {
        if !rounds.answer(&[(1, Waiting)]).is_empty() {
            told.push(rounds.gone);
        }
        assert_eq!(rounds.answer(&[]), none());
    }

    // Four minutes of it, after the first answer. Without the limit: 60
    // notices.
    assert_eq!(rounds.gone, 121 * ROUND);
    assert!(told.len() >= 2, "it is still said that it waits: {told:?}");
    for pair in told.windows(2) {
        assert!(pair[1] - pair[0] >= SAME_NOTICE_EVERY, "{told:?}");
    }
    let most = 1 + rounds.gone.as_secs() / SAME_NOTICE_EVERY.as_secs();
    assert!(told.len() as u64 <= most, "{told:?}");
}

// Fails with the same change. Here the agent stays and its state flips (a
// forged hook line, finding A1); above it is not there every other time.
#[test]
fn a_wait_that_flips_with_working_is_told_once_in_a_while_too() {
    let mut rounds = Rounds::working(&[1]);

    let mut told = 0;
    for _ in 0..7 {
        told += rounds.answer(&[(1, Waiting)]).len();
        told += rounds.answer(&[(1, Working)]).len();
    }

    // 28 seconds: the one notice of the first wait, and no other.
    assert!(14 * ROUND < SAME_NOTICE_EVERY);
    assert_eq!(told, 1);
}

// Fails if a notice that came too soon is dropped and not owed: in
// `Pace::round`, `told.owed = false` set before the check of `too_soon`.
#[test]
fn a_notice_that_came_too_soon_is_told_when_the_time_is_over_if_it_still_holds() {
    let mut rounds = Rounds::working(&[1]);
    assert_eq!(rounds.answer(&[(1, Waiting)]), [(1, NoticeState::Waiting)]);
    let first = rounds.gone;
    assert_eq!(rounds.answer(&[(1, Working)]), none());

    // It asks again a few seconds later, and waits on: a real question.
    let mut second = None;
    for _ in 0..30 {
        let due = rounds.answer(&[(1, Waiting)]);
        if !due.is_empty() {
            assert_eq!(due, [(1, NoticeState::Waiting)]);
            assert_eq!(second, None, "told twice");
            second = Some(rounds.gone);
        }
    }

    // Told with the first answer that comes once the time is over.
    let second = second.expect("the second wait is told");
    assert!(second - first >= SAME_NOTICE_EVERY);
    assert!(second - first < SAME_NOTICE_EVERY + ROUND);
}

// Fails if what is owed outlives its state: in `Pace::round`, the lines at
// the top that take `waiting.owed` and `done.owed` back.
#[test]
fn a_notice_that_came_too_soon_is_not_told_once_its_state_is_over() {
    let mut rounds = Rounds::working(&[1]);
    assert_eq!(rounds.answer(&[(1, Waiting)]), [(1, NoticeState::Waiting)]);
    assert_eq!(rounds.answer(&[(1, Working)]), none());
    // Too soon for a second notice, and answered before the time is over.
    assert_eq!(rounds.answer(&[(1, Waiting)]), none());
    for _ in 0..30 {
        assert_eq!(rounds.answer(&[(1, Working)]), none());
    }
}

// Fails without the limit, as above, for "done".
#[test]
fn done_again_and_again_is_told_once_in_a_while() {
    let mut rounds = Rounds::working(&[1]);
    assert_eq!(rounds.answer(&[(1, Done)]), none());
    assert_eq!(rounds.answer(&[(1, Done)]), [(1, NoticeState::Done)]);
    let first = rounds.gone;

    // A short turn, done again, and it holds: owed until the time is over.
    assert_eq!(rounds.answer(&[(1, Working)]), none());
    let mut second = None;
    for _ in 0..30 {
        if !rounds.answer(&[(1, Done)]).is_empty() {
            assert_eq!(second, None, "told twice");
            second = Some(rounds.gone);
        }
    }
    let second = second.expect("the second end is told");
    assert!(second - first >= SAME_NOTICE_EVERY);
    assert!(second - first < SAME_NOTICE_EVERY + ROUND);
}

// Fails if the limit is kept per pane only, or for all panes together
// (`Told` shared between the two states, or one `PaneNotes` for all).
#[test]
fn the_limit_counts_for_one_pane_and_one_state() {
    let mut rounds = Rounds::working(&[1, 2]);

    assert_eq!(
        rounds.answer(&[(1, Waiting), (2, Working)]),
        [(1, NoticeState::Waiting)]
    );
    // Another pane, at once.
    assert_eq!(
        rounds.answer(&[(1, Waiting), (2, Waiting)]),
        [(2, NoticeState::Waiting)]
    );
    // The other state of the same pane, as soon as it has held.
    assert_eq!(rounds.answer(&[(1, Done), (2, Waiting)]), none());
    assert_eq!(
        rounds.answer(&[(1, Done), (2, Waiting)]),
        [(1, NoticeState::Done)]
    );
}

#[test]
fn notices_of_one_answer_come_in_the_order_of_the_panes() {
    let mut rounds = Rounds::working(&[9, 2, 5]);

    assert_eq!(
        rounds.answer(&[(9, Waiting), (2, Done), (5, Waiting)]),
        [(5, NoticeState::Waiting), (9, NoticeState::Waiting)]
    );
    assert_eq!(
        rounds.answer(&[(9, Waiting), (2, Done), (5, Waiting)]),
        [(2, NoticeState::Done)]
    );
}

// What the user sees, and what is isolated.

// Fails if `Pace::round` tells what is owed without looking at `front` and
// `isolated` again (the `if seen` branch taken out).
#[test]
fn a_pane_that_comes_to_the_front_or_is_isolated_while_its_notice_is_held_gets_none() {
    // In front at the answer after the change into "done".
    let mut rounds = Rounds::working(&[1]);
    assert_eq!(rounds.answer(&[(1, Done)]), none());
    rounds.front = Some(PaneId(1));
    assert_eq!(rounds.answer(&[(1, Done)]), none());
    // And none later, when it is in front no more: the user saw it.
    rounds.front = None;
    for _ in 0..20 {
        assert_eq!(rounds.answer(&[(1, Done)]), none());
    }

    // Isolated while "done" is held back.
    let mut rounds = Rounds::working(&[1]);
    assert_eq!(rounds.answer(&[(1, Done)]), none());
    rounds.isolated.insert(PaneId(1));
    for _ in 0..20 {
        assert_eq!(rounds.answer(&[(1, Done)]), none());
    }

    // Isolated while a notice that came too soon is owed.
    let mut rounds = Rounds::working(&[1]);
    assert_eq!(rounds.answer(&[(1, Waiting)]), [(1, NoticeState::Waiting)]);
    assert_eq!(rounds.answer(&[(1, Working)]), none());
    assert_eq!(rounds.answer(&[(1, Waiting)]), none());
    rounds.isolated.insert(PaneId(1));
    for _ in 0..30 {
        assert_eq!(rounds.answer(&[(1, Waiting)]), none());
    }
}

#[test]
fn the_pane_in_front_and_an_isolated_pane_get_none_from_the_start() {
    let mut rounds = Rounds::working(&[1, 2, 3]);
    rounds.front = Some(PaneId(1));
    rounds.isolated.insert(PaneId(2));

    assert_eq!(
        rounds.answer(&[(1, Waiting), (2, Waiting), (3, Waiting)]),
        [(3, NoticeState::Waiting)]
    );
    assert_eq!(rounds.answer(&[(1, Done), (2, Done), (3, Done)]), none());
    assert_eq!(
        rounds.answer(&[(1, Done), (2, Done), (3, Done)]),
        [(3, NoticeState::Done)]
    );
}

// Nothing is kept for ever.

// Fails if `Pace::round` never forgets (the `retain` at its end taken out):
// every pane that ever had a notice would be kept for the whole run.
#[test]
fn what_is_kept_about_a_pane_is_forgotten_when_it_stands_in_the_way_of_nothing() {
    let mut rounds = Rounds::working(&[1, 2]);
    assert_eq!(
        rounds.answer(&[(1, Waiting), (2, Done)]),
        [(1, NoticeState::Waiting)]
    );
    assert_eq!(rounds.pace.kept(), 2);
    assert_eq!(
        rounds.answer(&[(1, Waiting), (2, Done)]),
        [(2, NoticeState::Done)]
    );
    // The panes are closed. What was told still limits for a while.
    assert_eq!(rounds.answer(&[]), none());
    assert_eq!(rounds.pace.kept(), 2);
    for _ in 0..20 {
        assert_eq!(rounds.answer(&[]), none());
    }
    assert!(20 * ROUND > SAME_NOTICE_EVERY);
    assert_eq!(rounds.pace.kept(), 0);
}
