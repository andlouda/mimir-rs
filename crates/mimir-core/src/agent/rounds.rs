//! The patience of a round over the agents of all panes, host by host
//! (audit finding A5).
//!
//! A round asks every host about its panes, the hosts side by side. One
//! host that hangs must not hold up what is known of the others round
//! after round, and one that is merely slow must not stay unanswered for
//! ever because each round drops what it had begun:
//!
//! - A host gets the patience of the round only as long as it keeps to
//!   it. One that did not answer in time is **slow** from then on: a
//!   round waits for it [`SLOW_PATIENCE`] at most, and its question runs
//!   on beside the rounds, up to [`HOST_DEADLINE`].
//! - While questions to a host run, a round asks it anew only as long as
//!   fewer than [`QUESTIONS_PER_HOST`] are under way: a host that answers
//!   again is heard at once, and one that hangs is not asked without end.
//! - What a question came to is taken by the next round after it, for
//!   the panes it asked about; of several answers the newest question's.
//! - A host is not slow any more once it answers within the patience of
//!   a round and nothing older is under way.
//! - A host that no round asks any more is let go, with its questions.
//!
//! So a hung host costs one round its patience once, and after that half
//! a second now and then; a slow host is shown as often as it can
//! answer, never "unanswered" for ever.
//!
//! Nothing of a session is kept here: what is under way is the question,
//! and what comes back is what a round hands on at once.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use mimir_proto::PaneId;
use tokio::task::JoinHandle;
use tokio::time::{timeout, Instant};

use super::{on_host, InPane, OnHost, Round, ToldByHost};
use crate::host::{Host, HostError};

/// How long the question to one host may run beside the rounds before it
/// is dropped: thirty seconds. Six panes behind a line with 100 ms each
/// way need about three.
pub(crate) const HOST_DEADLINE: Duration = Duration::from_secs(30);
/// How long a round waits for a host that is slow, at most: half a
/// second, and never longer than the patience of the round.
pub(crate) const SLOW_PATIENCE: Duration = Duration::from_millis(500);
/// How many questions to one host may be under way at once.
pub(crate) const QUESTIONS_PER_HOST: usize = 2;

/// What the question to a host came to; `None` if it ran into
/// [`HOST_DEADLINE`].
type Answered = Option<Result<ToldByHost, HostError>>;

/// A question to a host that is under way.
struct Asking {
    task: JoinHandle<Answered>,
    /// The panes it asks about.
    panes: Vec<PaneId>,
    began: Instant,
    /// The same moment by the clock of the machine, in milliseconds since
    /// the Unix epoch: what is handed on with the answer.
    asked_ms: u64,
    /// What it came to, once it is over and a round has looked.
    come: Option<Answered>,
}

/// The questions to the hosts that are under way from one round to the
/// next, and which hosts are slow. Letting go of it ends every question.
#[derive(Default)]
pub(crate) struct HostTurns {
    /// The questions to each host, oldest first, at most
    /// [`QUESTIONS_PER_HOST`].
    asking: HashMap<usize, Vec<Asking>>,
    slow: HashSet<usize>,
}

impl Drop for HostTurns {
    fn drop(&mut self) {
        for asking in self.asking.values().flatten() {
            asking.task.abort();
        }
    }
}

impl std::fmt::Debug for HostTurns {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HostTurns")
            .field("hosts", &self.asking.len())
            .field("slow", &self.slow.len())
            .finish()
    }
}

/// The questions to the hosts, shared by the rounds; only one round runs
/// at a time.
pub(crate) type Turns = Arc<tokio::sync::Mutex<HostTurns>>;

/// What names a host from one round to the next: the one object the core
/// has for it. A host that was made anew is another one, and asked anew.
fn key_of(host: &Arc<dyn Host>) -> usize {
    Arc::as_ptr(host).cast::<()>() as usize
}

/// One round: every host is asked about its panes, by the rules above.
pub(crate) async fn asked(hosts: Vec<OnHost>, patience: Duration, turns: &Turns) -> Round {
    let mut turns = turns.lock().await;
    let turns = &mut *turns;
    // Every pane that is asked about is unanswered until its host answers.
    let mut unanswered = Vec::new();
    let mut asked_now = HashSet::new();
    // The hosts this round asked anew, and so waits for.
    let mut waited = Vec::new();
    for OnHost { host, panes } in hosts {
        let key = key_of(&host);
        asked_now.insert(key);
        unanswered.extend(panes.iter().map(|one| one.pane));
        let under_way = turns.asking.entry(key).or_default();
        // As many questions as one host gets are under way already.
        // One that is over takes no place: its answer is older than the one
        // this round could have.
        let running = under_way.iter().filter(|one| !one.task.is_finished());
        if running.count() >= QUESTIONS_PER_HOST {
            continue;
        }
        let about: Vec<PaneId> = panes.iter().map(|one| one.pane).collect();
        let task = tokio::spawn(async move {
            timeout(HOST_DEADLINE, on_host(host.as_ref(), panes))
                .await
                .ok()
        });
        under_way.push(Asking {
            task,
            panes: about,
            began: Instant::now(),
            asked_ms: crate::hook_server::now_ms(),
            come: None,
        });
        waited.push(key);
    }
    // A host that is not asked any more is let go.
    turns.asking.retain(|key, under_way| {
        let kept = asked_now.contains(key);
        if !kept {
            for asking in under_way.iter() {
                asking.task.abort();
            }
        }
        kept
    });
    turns.slow.retain(|key| asked_now.contains(key));

    // The hosts that keep to the patience get all of it, the slow ones a
    // little. What has come is put down at once, so that nothing is lost
    // when the patience is over in the middle.
    let slow_patience = SLOW_PATIENCE.min(patience);
    let (slow, quick): (Vec<usize>, Vec<usize>) =
        waited.into_iter().partition(|key| turns.slow.contains(key));
    for (keys, patience) in [(quick, patience), (slow, slow_patience)] {
        let asking = &mut turns.asking;
        let all = async {
            for key in &keys {
                // The question of this round is the newest of its host.
                if let Some(one) = asking.get_mut(key).and_then(|all| all.last_mut()) {
                    // A task that died answers nothing.
                    one.come = Some((&mut one.task).await.ok().flatten());
                }
            }
        };
        let _ = timeout(patience, all).await;
    }
    // And what an older question has come to meanwhile.
    for one in turns.asking.values_mut().flatten() {
        if one.come.is_none() && one.task.is_finished() {
            one.come = Some((&mut one.task).await.ok().flatten());
        }
    }

    let asked_panes: HashSet<PaneId> = unanswered.iter().copied().collect();
    let mut found = Vec::new();
    let mut without_hand = Vec::new();
    let mut answered_for: HashSet<PaneId> = HashSet::new();
    let mut answered: Vec<(PaneId, u64)> = Vec::new();
    for (key, under_way) in &mut turns.asking {
        let (over, still): (Vec<Asking>, Vec<Asking>) = std::mem::take(under_way)
            .into_iter()
            .partition(|one| one.come.is_some());
        *under_way = still;
        // Whoever is still asked did not keep to the patience; a host is
        // not slow (any more) once it answers within it.
        if !under_way.is_empty() {
            turns.slow.insert(*key);
        }
        // Of several answers of one host the newest question's counts.
        let Some(newest) = over.into_iter().max_by_key(|one| one.began) else {
            continue;
        };
        let in_time = newest.began.elapsed() <= patience;
        match newest.come.flatten() {
            // Without a failure.
            Some(Ok(told)) => {
                without_hand.extend(told.without_hand);
                if in_time && under_way.is_empty() {
                    turns.slow.remove(key);
                }
                let asked_ms = newest.asked_ms;
                found.extend(
                    told.found
                        .into_iter()
                        .map(|mut one| {
                            one.asked_ms = asked_ms;
                            one
                        })
                        // A pane this round did not ask about (its first
                        // process is gone since) is not in its answer.
                        .filter(|one: &InPane| asked_panes.contains(&one.agent.pane)),
                );
                answered.extend(newest.panes.iter().map(|pane| (*pane, asked_ms)));
                answered_for.extend(newest.panes);
            }
            // The host said its connection is not there: the end of the
            // connection of its panes, and so an answer about them.
            Some(Err(HostError::NotConnected)) => {
                let asked_ms = newest.asked_ms;
                answered.extend(newest.panes.iter().map(|pane| (*pane, asked_ms)));
                answered_for.extend(newest.panes);
            }
            // Failed otherwise, too slow for good, or the task died: no
            // answer.
            _ => {
                turns.slow.insert(*key);
            }
        }
    }
    unanswered.retain(|pane| !answered_for.contains(pane));
    answered.retain(|(pane, _)| asked_panes.contains(pane));
    Round {
        found,
        unanswered,
        answered,
        without_hand,
    }
}

#[cfg(test)]
#[path = "rounds_tests.rs"]
mod tests;
