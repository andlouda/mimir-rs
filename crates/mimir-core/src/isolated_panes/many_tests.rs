//! Many entries (`super`; finding N10 of the review of 27 December 2026).
//!
//! What was asked of the record compared every entry with every other, partly
//! under the lock the task of the core waits for: with the 20 000 entries
//! that are kept, a page that was opened stood in the way of every pane. Two
//! kinds of tests: the answers are those of the rule as it was written down
//! before, pair by pair, and they come in a time no such comparison keeps.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use mimir_proto::IsolatedHow;

use super::pane_records::{counted_ends, Ended, Entries, Kept, Made, PaneEntry};
use super::{IsolatedPanes, Place};

/// As many as are kept.
const MANY: u64 = 20_000;
/// Work that grows with the entries takes well under a second also in a
/// build without optimisation; four hundred million comparisons take far
/// longer than this on every machine Mimir is built on.
const SOON: Duration = Duration::from_secs(5);

/// The entry of a pane that was held in a session.
fn entry(name: &str, made: Option<Made>, since_ms: u64, end: (Ended, u64)) -> PaneEntry {
    let (how, at) = end;
    PaneEntry {
        pane: 1,
        held_in: Some(name.to_owned()),
        profile: None,
        session_made: made.map(|made| made.at),
        session_id: made.and_then(|made| made.id),
        since_ms,
        until_ms: Some(at),
        ended: Some(how),
        lifted_ms: (how == Ended::Lifted).then_some(at),
        how: IsolatedHow::User,
        session_over_ms: None,
    }
}

fn kept(entries: impl IntoIterator<Item = PaneEntry>) -> Vec<Kept> {
    let kept = entries.into_iter().enumerate().map(|(at, entry)| Kept {
        id: format!("{at:032x}"),
        modified: 0,
        device: String::new(),
        entry,
    });
    kept.collect()
}

/// The sessions the small sets below are made of: with and without an id,
/// two in one second, and one nobody said the time of.
fn sessions() -> [Option<Made>; 5] {
    let made = |at, id| Some(Made { at, id });
    [
        None,
        made(100, None),
        made(100, Some(1)),
        made(100, Some(2)),
        made(200, Some(1)),
    ]
}

fn could_be_one(one: &PaneEntry, other: &PaneEntry) -> bool {
    match (one.made(), other.made()) {
        (Some(one), Some(other)) => one.could_be(other),
        _ => true,
    }
}

/// Whether the last of these, which is the one noted last, stood.
fn last_stood<'a>(its: impl Iterator<Item = &'a PaneEntry>) -> bool {
    its.fold(false, |_, one| one.stood())
}

/// Every set of three entries of one name out of [`sessions`], each lifted or
/// gone, one after the other.
fn small_sets() -> Vec<Vec<PaneEntry>> {
    let mut kinds = Vec::new();
    for made in sessions() {
        for how in [Ended::Lifted, Ended::Gone] {
            kinds.push((made, how));
        }
    }
    let mut sets = Vec::new();
    for first in &kinds {
        for second in &kinds {
            for third in &kinds {
                let set = [first, second, third];
                let entries = set.iter().zip(1_u64..).map(|((made, how), at)| {
                    let since = at * 1_000;
                    entry("pane-4", *made, since, (*how, since + 500))
                });
                sets.push(entries.collect());
            }
        }
    }
    sets
}

/// Fails if `ByMade` leaves out entries that could be of the same session, or
/// adds ones that cannot (take `unsaid` or `second` out of
/// `ByMade::could_be`): against the rule of `counted_ends`, pair by pair.
#[test]
fn the_ends_are_those_of_a_look_at_every_pair() {
    for set in small_sets() {
        let wanted: Vec<Option<u64>> = set
            .iter()
            .map(|one| match one.ended {
                Some(Ended::Lifted) => one.until_ms,
                _ => set
                    .iter()
                    .filter(|later| Some(later.since_ms) > one.until_ms)
                    .filter(|later| could_be_one(one, later))
                    .map(|later| later.since_ms)
                    .min(),
            })
            .collect();
        assert_eq!(counted_ends(&kept(set.clone())), wanted, "{set:?}");
    }
}

/// The same for whether the isolation of a marked session stood, as this run
/// noted it. Fails if `Known::standing` asks for the name alone, for the
/// session alone, or takes another entry than the last one noted.
#[test]
fn what_stands_is_what_a_look_at_every_pair_says() {
    for set in small_sets() {
        let panes = IsolatedPanes::of(Place::NoPlace);
        for (one, pane) in set.iter().zip(1_u64..) {
            let session = one.held_in.clone();
            let how = Some(IsolatedHow::User);
            let noted = panes.note(pane, session.clone(), None, how, one.since_ms);
            assert_eq!(noted.len(), 1);
            if let Some(made) = one.made() {
                assert_eq!(panes.set_made(pane, made).len(), 1);
            }
            let ended = match one.ended {
                Some(Ended::Lifted) => panes.note(pane, session, None, None, one.since_ms + 500),
                _ => panes.gone(pane, one.since_ms + 500),
            };
            assert_eq!(ended.len(), 1);
        }
        let mut wanted: Vec<_> = set
            .iter()
            .map(|one| {
                let by_name = last_stood(set.iter());
                let itself = last_stood(set.iter().filter(|other| could_be_one(one, other)));
                let made = one.made().map(|made| (made.at, made.id));
                (made, by_name || itself)
            })
            .collect();
        let mut told: Vec<_> = panes
            .marked(None)
            .into_iter()
            .map(|mark| (mark.made.map(|made| (made.at, made.id)), mark.stood))
            .collect();
        wanted.sort_unstable();
        told.sort_unstable();
        assert_eq!(told, wanted, "{set:?}");
    }
}

/// What the disk alone says, where this run noted nothing: an isolation that
/// stood is over by a lifting that **began after it had ended**, and by no
/// other. Fails if `Word` compares with anything but the latest beginning of
/// a lifting and the latest end of one that stood.
#[test]
fn an_older_lifting_on_the_disk_ends_nothing_that_stood_later() {
    let made = Some(Made {
        at: 100,
        id: Some(1),
    });
    let stands = |entries: Vec<PaneEntry>| {
        let mut known = super::known::Known::new();
        known.vouched = true;
        known.read(Some(Entries {
            kept: kept(entries),
            ..Entries::default()
        }));
        known.stood(None, "pane-4")
    };
    let stood = |since| entry("pane-4", made, since, (Ended::Gone, since + 500));
    let lifted = |since| entry("pane-4", made, since, (Ended::Lifted, since + 100));
    assert!(stands(vec![stood(1_000)]));
    assert!(!stands(vec![lifted(1_000)]));
    assert!(!stands(vec![stood(1_000), lifted(2_000)]));
    assert!(stands(vec![lifted(1_000), stood(2_000)]));
    // It began while the other still stood, or as it ended.
    assert!(stands(vec![stood(1_000), lifted(1_200)]));
    assert!(stands(vec![stood(1_000), lifted(1_500)]));
    assert!(stands(vec![stood(1_000), lifted(2_000), stood(3_000)]));
    // One without an end has none to begin after.
    let mut runs = stood(1_000);
    (runs.until_ms, runs.ended) = (None, None);
    assert!(stands(vec![runs, lifted(2_000)]));
}

/// Fails if the ends are worked out pair by pair again, in many sessions or
/// within one (`counted_ends`), or if the entries of the run are looked for
/// one by one among those of the disk (`Entries::with`).
#[test]
fn many_entries_are_told_in_a_time_that_grows_with_them_alone() {
    let made = |at| {
        Some(Made {
            at,
            id: Some(at % 7),
        })
    };
    let one_name = (0..MANY).map(|at| entry("pane-4", made(at), 10 * at, (Ended::Gone, 10 * at)));
    let own_names = (0..MANY).map(|at| {
        let name = format!("pane-{at}");
        entry(&name, made(at), 10 * at, (Ended::Gone, 10 * at))
    });
    let one_name = kept(one_name);
    let own_names = kept(own_names);
    let here: BTreeMap<String, PaneEntry> = one_name
        .iter()
        .map(|kept| (kept.id.clone(), kept.entry.clone()))
        .collect();

    let begun = Instant::now();
    assert_eq!(counted_ends(&one_name).len(), one_name.len());
    assert_eq!(counted_ends(&own_names).len(), own_names.len());
    let disk = Entries {
        kept: own_names,
        ..Entries::default()
    };
    let told = disk.with(&here);
    assert_eq!(told.kept.len(), here.len());
    assert!(told.kept.iter().all(|kept| here[&kept.id] == kept.entry));
    assert!(begun.elapsed() < SOON, "{:?}", begun.elapsed());
}

/// The same for what the task of the core asks itself, at every pane that is
/// opened and every client that connects. Fails if `IsolatedPanes::marked`
/// looks through the entries once for each of them.
#[test]
fn many_marks_are_asked_in_a_time_that_grows_with_them_alone() {
    let mut known = super::known::Known::new();
    let half: Vec<_> = (0..MANY / 10)
        .map(|at| (None, format!("pane-{at}")))
        .collect();
    known.read(Some(Entries {
        kept: kept((0..MANY).map(|at| {
            let made = Some(Made { at, id: None });
            // Half of them of one name, the others each of its own.
            let name = format!("pane-{}", if at % 2 == 0 { 1 } else { at });
            entry(&name, made, 10 * at, (Ended::Gone, 10 * at + 5))
        })),
        half_read: half,
        ..Entries::default()
    }));
    let begun = Instant::now();
    let standing = known.standing(None);
    assert_eq!(standing.len(), known.marking().count());
    assert!(standing.iter().all(|(_, stood)| *stood));
    assert!(begun.elapsed() < SOON, "{:?}", begun.elapsed());
}
