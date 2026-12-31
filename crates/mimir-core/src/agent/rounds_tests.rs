//! The patience of the rounds, host by host. Time is the test's own: the
//! clock of tokio stands still and moves only where a test waits.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_proto::PaneId;
use tokio::time::Instant;

use super::{asked, Turns, SLOW_PATIENCE};
use crate::agent::{Asked, OnHost, Root};
use crate::host::{Answer, Capabilities, Host, HostError, Session, SessionSpec};

/// The patience of a round in these tests.
const PATIENCE: Duration = Duration::from_secs(5);

/// A host on which a shell (40) runs Claude Code (41), and which takes
/// its time to list its processes.
struct Slow {
    takes: Mutex<Duration>,
    listed: AtomicUsize,
}

impl Slow {
    fn taking(takes: Duration) -> Arc<Self> {
        Arc::new(Self {
            takes: Mutex::new(takes),
            listed: AtomicUsize::new(0),
        })
    }

    fn now_takes(&self, takes: Duration) {
        *self.takes.lock().unwrap() = takes;
    }

    fn listed(&self) -> usize {
        self.listed.load(Ordering::SeqCst)
    }
}

impl Host for Slow {
    fn name(&self) -> String {
        "slow".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        Box::pin(async { Capabilities::default() })
    }

    fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
        Err(HostError::NotSupported("start programs"))
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Ok(()) })
    }

    fn processes(&self) -> Answer<'_, Result<String, HostError>> {
        Box::pin(async move {
            self.listed.fetch_add(1, Ordering::SeqCst);
            let takes = *self.takes.lock().unwrap();
            if !takes.is_zero() {
                tokio::time::sleep(takes).await;
            }
            Ok("40 1 -bash\n41 40 claude\n".to_owned())
        })
    }

    fn working_directory(&self, _process: u32) -> Answer<'_, Result<Option<String>, HostError>> {
        Box::pin(async { Ok(None) })
    }

    fn boxes_without_hand(&self, first: Vec<u32>) -> Answer<'_, Vec<u32>> {
        // The process 50 is the outer one of such a box.
        Box::pin(async move { first.into_iter().filter(|one| *one == 50).collect() })
    }
}

/// Fails if a round does not hand on which panes have a box that names no
/// sender, or names another pane; whether an agent runs in it says nothing.
#[tokio::test(start_paused = true)]
async fn a_round_says_which_boxes_name_no_sender() {
    let host = Slow::taking(Duration::ZERO);
    let mut asks = on(&host, 1);
    let first = Root::Process(50);
    asks.panes.push(Asked {
        pane: PaneId(2),
        root: first,
        known: None,
        hooked: None,
    });
    let round = asked(vec![asks], PATIENCE, &Turns::default()).await;
    assert_eq!(panes(&round.found), [1]);
    assert_eq!(round.without_hand, [PaneId(2)]);
}

fn on(host: &Arc<Slow>, pane: u64) -> OnHost {
    OnHost {
        host: host.clone(),
        panes: vec![Asked {
            pane: PaneId(pane),
            root: Root::Process(40),
            known: None,
            hooked: None,
        }],
    }
}

fn panes(found: &[crate::agent::InPane]) -> Vec<u64> {
    let mut panes: Vec<u64> = found.iter().map(|one| one.agent.pane.0).collect();
    panes.sort_unstable();
    panes
}

// Scenario 3 of finding A5. Fails if a round waits its whole patience for
// a host that was too slow before (no `slow` in `HostTurns`), or asks a
// hung host anew without end (no `QUESTIONS_PER_HOST`).
#[tokio::test(start_paused = true)]
async fn a_host_that_hangs_costs_one_round_its_patience_and_the_later_ones_little() {
    let quick = Slow::taking(Duration::ZERO);
    let hung = Slow::taking(Duration::from_secs(3600));
    let turns = Turns::default();
    let hosts = || vec![on(&quick, 1), on(&hung, 2)];

    let began = Instant::now();
    let round = asked(hosts(), PATIENCE, &turns).await;
    assert_eq!(panes(&round.found), [1]);
    assert_eq!(round.unanswered, [PaneId(2)]);
    assert!(began.elapsed() >= PATIENCE);

    // The next round asks the host once more, and waits a little.
    let began = Instant::now();
    let round = asked(hosts(), PATIENCE, &turns).await;
    assert_eq!(panes(&round.found), [1]);
    assert_eq!(round.unanswered, [PaneId(2)]);
    assert!(began.elapsed() <= SLOW_PATIENCE, "{:?}", began.elapsed());
    assert_eq!(hung.listed(), 2);

    // From then on it neither waits nor asks, while both questions run.
    for _ in 0..3 {
        let began = Instant::now();
        let round = asked(hosts(), PATIENCE, &turns).await;
        assert_eq!(panes(&round.found), [1]);
        assert_eq!(round.unanswered, [PaneId(2)]);
        assert!(began.elapsed() < Duration::from_millis(50));
    }
    assert_eq!(hung.listed(), 2);
    assert_eq!(quick.listed(), 5);
}

// Scenario 2 of finding A5. Fails if a round drops the question of a host
// that did not answer in time (the old `timeout(patience, on_host(..))`):
// a host that needs eight seconds would never be heard.
#[tokio::test(start_paused = true)]
async fn a_host_that_is_slower_than_the_patience_is_heard_when_it_has_answered() {
    let slow = Slow::taking(Duration::from_secs(8));
    let turns = Turns::default();

    let round = asked(vec![on(&slow, 1)], PATIENCE, &turns).await;
    assert!(round.found.is_empty());
    assert_eq!(round.unanswered, [PaneId(1)]);
    // Two seconds later, the window asks again: still nothing.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let round = asked(vec![on(&slow, 1)], PATIENCE, &turns).await;
    assert_eq!(round.unanswered, [PaneId(1)]);
    // The first question is answered after eight seconds: the next round
    // has it.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let round = asked(vec![on(&slow, 1)], PATIENCE, &turns).await;
    assert_eq!(panes(&round.found), [1]);
    assert!(round.unanswered.is_empty());
}

// Fails if a slow host is not asked anew while an older question runs:
// a host that answers again must be heard at once
// (`a_host_that_does_not_answer_in_time_is_left_out_and_holds_up_nothing_else`
// in `tests/agent.rs` asks the same of the whole core).
#[tokio::test(start_paused = true)]
async fn a_host_that_answers_again_is_heard_in_the_next_round() {
    let host = Slow::taking(Duration::from_secs(3600));
    let turns = Turns::default();
    let round = asked(vec![on(&host, 1)], PATIENCE, &turns).await;
    assert_eq!(round.unanswered, [PaneId(1)]);

    host.now_takes(Duration::ZERO);
    let round = asked(vec![on(&host, 1)], PATIENCE, &turns).await;
    assert_eq!(panes(&round.found), [1]);
    assert!(round.unanswered.is_empty());
    // A host that is not asked about any more is let go with its
    // questions.
    let round = asked(Vec::new(), PATIENCE, &turns).await;
    assert!(round.found.is_empty() && round.unanswered.is_empty());
    assert!(turns.lock().await.asking.is_empty());
}
