//! The threads of this program are served in the order they came (finding
//! C20 of the review of 24 December 2026).

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::*;

fn long() -> Deadline {
    Deadline::after(Duration::from_secs(60))
}

/// Waits until `count` threads have taken their place in the line.
fn until_came(turns: &Turns, count: u64) {
    for _ in 0..20_000 {
        if turns.came() >= count {
            return;
        }
        thread::sleep(Duration::from_millis(1));
    }
    panic!("{count} never came");
}

/// Fails if whoever tries at the right moment gets it (a bare mutex with
/// tries, as before): then the order of five threads that each hold it for
/// a moment is not the order they came in.
#[test]
fn whoever_came_first_is_served_first() {
    let turns = Arc::new(Turns::default());
    let served = Arc::new(Mutex::new(Vec::new()));
    let first = turns.wait(long()).unwrap();
    let mut waiting = Vec::new();
    for number in 1..=5_u64 {
        let (turns, served) = (Arc::clone(&turns), Arc::clone(&served));
        waiting.push(thread::spawn(move || {
            let turn = turns.wait(long()).unwrap();
            served.lock().unwrap().push(number);
            // Long enough for all the others to try in between.
            thread::sleep(Duration::from_millis(30));
            drop(turn);
        }));
        // The next one comes only once this one stands in the line.
        until_came(&turns, number + 1);
    }
    drop(first);
    for thread in waiting {
        thread.join().unwrap();
    }
    assert_eq!(*served.lock().unwrap(), [1, 2, 3, 4, 5]);
}

/// Fails if a place that was given up is waited for: everybody behind it
/// would stand still until their own time is over.
#[test]
fn one_that_gives_up_before_its_turn_holds_nobody_behind_it() {
    let turns = Arc::new(Turns::default());
    let first = turns.wait(long()).unwrap();

    // The second gives up while the first still has its turn.
    let gave_up = turns
        .wait(Deadline::after(Duration::from_millis(30)))
        .map(drop);
    assert_eq!(gave_up.unwrap_err().kind(), io::ErrorKind::TimedOut);

    let third = {
        let turns = Arc::clone(&turns);
        thread::spawn(move || turns.wait(long()).map(drop).is_ok())
    };
    until_came(&turns, 3);
    drop(first);
    assert!(third.join().unwrap());
    // And the line is as good as new.
    drop(
        turns
            .wait(Deadline::after(Duration::from_millis(30)))
            .unwrap(),
    );
}

/// One whose turn comes in the very moment its time is over passes it on.
/// Fails if `Turn::drop` only notes the place as given up: the line would
/// stop at it for good.
#[test]
fn a_turn_that_is_dropped_unused_goes_to_the_next() {
    let turns = Turns::default();
    for _ in 0..3 {
        let turn = turns.wait(Deadline::after(Duration::from_millis(30)));
        drop(turn.unwrap());
    }
    assert_eq!(turns.came(), 3);
}
