//! What is told of the panes that ran isolated (`super`; decisions (a) to
//! (c) after the third review).

use std::path::Path;

use mimir_proto::IsolatedHow;

use super::{entries_of, Record, Unknown};
use crate::isolated_panes::pane_records::{self, Ended, Kept, PaneEntry, KIND};
use crate::isolated_panes::{IsolatedPanes, Place};
use crate::store::Store;

fn opened(directory: &Path) -> IsolatedPanes {
    IsolatedPanes::of(Place::of_directory(Some(directory)))
}

/// Notes and writes, as the core does.
fn told(
    panes: &IsolatedPanes,
    pane: u64,
    held_in: &str,
    isolated: Option<IsolatedHow>,
    now_ms: u64,
) {
    let ids = panes.note(pane, Some(held_in.to_owned()), None, isolated, now_ms);
    assert_eq!(ids.len(), 1, "one entry to write");
    assert!(panes.write(&ids));
}

/// The reader of the earlier sessions gets every entry or none
/// (`entries_of`). Fails if a part of the entries is handed out where one
/// does not read, where entries went and nothing says up to when, or
/// where the place is none or cannot be used.
#[test]
fn the_entries_are_handed_out_as_a_whole_or_not_at_all() {
    let place = tempfile::tempdir().unwrap();
    let panes = opened(place.path());
    let none = entries_of(&panes).expect("known");
    assert!(none.records.is_empty());
    assert!(none.known_since_ms.is_some(), "it says since when");
    told(&panes, 3, "pane-3", Some(IsolatedHow::User), 1_000);
    let whole = entries_of(&panes).expect("known");
    assert_eq!(whole.records.len(), 1);
    assert_eq!(whole.known_since_ms, none.known_since_ms);
    let Record {
        kept,
        counts_until_ms,
    } = &whole.records[0];
    assert_eq!(kept.id.len(), 32);
    assert_eq!(kept.entry.held_in.as_deref(), Some("pane-3"));
    assert_eq!(*counts_until_ms, None, "it stands");

    let store = Store::open(place.path()).unwrap();
    let odd = serde_json::json!({"pane": "nine", "held_in": "pane-9", "since_ms": 5});
    let id = Store::new_id().unwrap();
    store.put(KIND, &id, &odd).unwrap();
    assert_eq!(entries_of(&panes), Err(Unknown::Unread));
    // Taken out again, with the note of that, and not by Mimir's own
    // letting go: what was is not whole. The next start begins anew.
    store.delete(KIND, &id).unwrap();
    assert_eq!(entries_of(&panes), Err(Unknown::LetGo));
    let anew = entries_of(&opened(place.path())).expect("known again");
    assert!(anew.known_since_ms > none.known_since_ms);

    let nowhere = IsolatedPanes::of(Place::NoPlace);
    assert_eq!(entries_of(&nowhere), Err(Unknown::NoPlace));
    let unusable = IsolatedPanes::of(Place::Unusable);
    assert_eq!(entries_of(&unusable), Err(Unknown::PlaceUnusable));
}

/// Decision (b) after the third review: letting entries go ended in "not
/// known" for good. Fails if entries go without the entry that says up to
/// when (`prune` deleting before it wrote the horizon), if that time is
/// not told with the entries, or if the answer is "not known" although
/// the horizon is there.
#[test]
fn entries_that_are_let_go_leave_the_time_up_to_which_they_went() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(place.path()).unwrap();
    // Three more than are kept, all ended, none marking: the three that
    // were over longest ago go. (The bound of the program is 20 000; the
    // rule is the same for five.)
    let (most, extra) = (5usize, 3usize);
    for number in 0..(most + extra) as u64 {
        let ended = serde_json::json!({
            "pane": number,
            "since_ms": 10 * number,
            "until_ms": 10 * number + 5,
            "ended": "lifted",
            "lifted_ms": 10 * number + 5,
            "how": "user",
        });
        let id = format!("{:032x}", number + 1);
        store.put(KIND, &id, &ended).unwrap();
    }
    // The record began long before them.
    let began = serde_json::json!({"known_since_ms": 1, "entries": 8});
    store.put(KIND, pane_records::HORIZON_ID, &began).unwrap();
    let opened = || IsolatedPanes::keeping(Place::of_directory(Some(place.path())), most);

    let told = entries_of(&opened()).expect("known, with a horizon");
    let panes: Vec<u64> = told
        .records
        .iter()
        .map(|record| record.kept.entry.pane)
        .collect();
    assert_eq!(panes, [7, 6, 5, 4, 3], "the newest first");
    // The last that went was pane 2: over at 25.
    assert_eq!(told.known_since_ms, Some(25));

    // A later start lets nothing more go, and the horizon stays.
    let told = entries_of(&opened()).expect("known");
    assert_eq!(told.records.len(), most);
    assert_eq!(told.known_since_ms, Some(25));
}

/// The one rule of when an isolation has an end
/// (`pane_records::counted_ends`; decision (a) after the third review).
/// Fails if a pane that went while it was isolated is told with an end
/// although it was held in a session nobody ended, or without one
/// although it had no session or Mimir ended its session; and (finding
/// IK2-6) if an isolation a later pane took up stands for good, or (the
/// shape of finding IK3-2) if an entry that began **before** this one
/// ended is taken for the later pane.
#[test]
fn only_a_lift_a_pane_without_a_session_an_ended_session_or_a_later_pane_end_an_isolation() {
    let entry = |pane: u64, held_in: Option<&str>, since: u64, end: Option<(Ended, u64)>| {
        let value = serde_json::json!({"pane": pane, "since_ms": since, "how": "user"});
        let mut entry: PaneEntry = serde_json::from_value(value).expect("an entry");
        entry.held_in = held_in.map(str::to_owned);
        if let Some((how, at)) = end {
            entry.until_ms = Some(at);
            entry.ended = Some(how);
            entry.lifted_ms = (how == Ended::Lifted).then_some(at);
        }
        entry
    };
    let kept = |of: Vec<PaneEntry>| -> Vec<Kept> {
        let kept = of.into_iter().enumerate().map(|(at, entry)| Kept {
            id: format!("{at:032x}"),
            modified: 0,
            device: String::new(),
            entry,
        });
        kept.collect()
    };
    let gone = Some((Ended::Gone, 9_000));
    let mut over = entry(4, Some("pane-4"), 4_000, gone);
    over.session_over_ms = Some(9_500);
    let of = kept(vec![
        // Its session runs on: no end.
        entry(1, Some("pane-1"), 1_000, gone),
        entry(2, Some("pane-2"), 2_000, Some((Ended::Lifted, 8_000))),
        // No session: its program ended with it.
        entry(3, None, 3_000, gone),
        over,
        // It stands.
        entry(5, None, 5_000, None),
    ]);
    assert_eq!(
        pane_records::counted_ends(&of),
        [None, Some(8_000), Some(9_000), Some(9_500), None]
    );

    // A later pane took the session up: the first ends where that begins.
    let first = entry(1, Some("pane-1"), 1_000, Some((Ended::Gone, 2_000)));
    let second = entry(5, Some("pane-1"), 5_000, Some((Ended::Lifted, 6_000)));
    let taken_up = kept(vec![first.clone(), second]);
    assert_eq!(
        pane_records::counted_ends(&taken_up),
        [Some(5_000), Some(6_000)]
    );
    // An entry of the same session that began before the first ended is
    // no later pane: an older lifting does not end what came after it.
    let older = entry(7, Some("pane-1"), 500, Some((Ended::Lifted, 900)));
    let not_later = kept(vec![first, older]);
    assert_eq!(pane_records::counted_ends(&not_later), [None, Some(900)]);
}

/// Finding N5 of the review of 27 December 2026: a session was left
/// isolated and renamed in tmux, a new one got its name, and the user lifted
/// the isolation of that. Fails if the first counts as lifted by it
/// (`IsolatedPanes::marked` asking for the name alone): its agent would then
/// be let in as a client.
#[test]
fn lifting_the_isolation_of_a_new_session_lifts_none_of_an_older_one_of_its_name() {
    use crate::isolated_panes::pane_records::Made;
    let session = || Some("pane-4".to_owned());
    let old = Made {
        at: 100,
        id: Some(0),
    };
    let new = Made {
        at: 200,
        id: Some(3),
    };
    let left_and_lifted = |second: Made| {
        let panes = IsolatedPanes::of(Place::NoPlace);
        for (pane, made) in [(4, old), (5, second)] {
            let how = Some(IsolatedHow::User);
            let since = 1_000 * pane;
            assert_eq!(panes.note(pane, session(), None, how, since).len(), 1);
            assert_eq!(panes.set_made(pane, made).len(), 1);
            if pane == 4 {
                assert_eq!(panes.gone(pane, since + 100).len(), 1);
            }
        }
        assert_eq!(panes.note(5, session(), None, None, 6_000).len(), 1);
        let marked = panes.marked(None);
        let mut stood: Vec<_> = marked
            .into_iter()
            .map(|mark| (mark.made.map(|made| made.at), mark.stood))
            .collect();
        stood.sort_unstable();
        stood
    };
    assert_eq!(
        left_and_lifted(new),
        [(Some(100), true), (Some(200), false)]
    );
    // The same session, entered again and lifted there: lifted.
    assert_eq!(
        left_and_lifted(old),
        [(Some(100), false), (Some(100), false)]
    );
}

/// An entry of a pane that was held in `pane-4`, for the tests of
/// `pane_records::counted_ends` below.
fn held(
    number: usize,
    made: Option<(u64, Option<u64>)>,
    since_ms: u64,
    end: Option<(Ended, u64)>,
) -> Kept {
    Kept {
        id: format!("{number:032x}"),
        modified: 0,
        device: String::new(),
        entry: PaneEntry {
            pane: 4,
            held_in: Some("pane-4".to_owned()),
            profile: None,
            session_made: made.map(|(at, _)| at),
            session_id: made.and_then(|(_, id)| id),
            since_ms,
            until_ms: end.map(|(_, at)| at),
            ended: end.map(|(how, _)| how),
            lifted_ms: end.and_then(|(how, at)| (how == Ended::Lifted).then_some(at)),
            how: IsolatedHow::User,
            session_over_ms: None,
        },
    }
}

/// The rest of finding N5 of the review of 27 December 2026: the same for
/// resuming. A session was left isolated and renamed, and a new one under its
/// old name was isolated and lifted. Fails if that ends the isolation of the
/// first (`counted_ends` looking at the name alone): a conversation begun in
/// it afterwards would resume not isolated.
#[test]
fn a_new_session_of_the_name_ends_no_isolation_of_the_older_one() {
    let left = |made| held(1, made, 1_000, Some((Ended::Gone, 2_000)));
    let later = |made| held(2, made, 5_000, Some((Ended::Lifted, 6_000)));
    let old = Some((100, Some(0)));
    let first_end = |one, other| pane_records::counted_ends(&[left(one), later(other)])[0];
    // Another second, and another id in the same second: another session.
    assert_eq!(first_end(old, Some((200, Some(3)))), None);
    assert_eq!(first_end(old, Some((200, None))), None);
    assert_eq!(first_end(old, Some((100, Some(3)))), None);
    // The same one, entered again; and where one of the two does not say
    // which it is, the name is all there is.
    for same in [old, Some((100, None)), None] {
        assert_eq!(first_end(old, same), Some(5_000), "{same:?}");
        assert_eq!(first_end(same, old), Some(5_000), "{same:?}");
    }
    // A later entry of the session itself, behind one of another.
    let entered_again = held(3, old, 8_000, Some((Ended::Lifted, 9_000)));
    let of = [left(old), later(Some((200, Some(3)))), entered_again];
    assert_eq!(
        pane_records::counted_ends(&of),
        [Some(8_000), Some(6_000), Some(9_000)]
    );
}

/// The times are a file's word. Fails if an entry whose end lies before its
/// beginning is taken for the later pane that took its own session up
/// (`counted_ends` without the look at `since_ms`): its isolation would have
/// an end although nobody lifted it.
#[test]
fn an_end_before_the_beginning_ends_nothing() {
    let turned = held(1, None, 5_000, Some((Ended::Gone, 1_000)));
    assert_eq!(
        pane_records::counted_ends(std::slice::from_ref(&turned)),
        [None]
    );
    // Nor does an entry from between the two.
    let between = held(2, None, 3_000, Some((Ended::Lifted, 4_000)));
    assert_eq!(
        pane_records::counted_ends(&[turned, between]),
        [None, Some(4_000)]
    );
}

/// The cases of the test this rule had before it moved here,`only_a_lift_
/// ends_an_isolation_and_a_pane_that_went_ends_none_if_a_session_held_it`,
/// that were left behind (finding N6 of the review of 27 December 2026).
/// Fails if a pane that was reached through a profile ends its isolation by
/// going, although no session held it (`interval_of` without the look at
/// `profile`): a profile can lead back to this machine. Fails as well if a
/// lift without a time, or a time without the word how it ended, is an end.
#[test]
fn a_pane_without_a_session_ends_its_isolation_by_going_on_this_machine_alone() {
    const PROFILE: &str = "0123456789abcdef0123456789abcdef";
    let ends = |of: serde_json::Value| {
        let entry: PaneEntry = serde_json::from_value(of).expect("an entry");
        let kept = Kept {
            id: format!("{:032x}", 1),
            modified: 0,
            device: String::new(),
            entry,
        };
        pane_records::counted_ends(&[kept])[0]
    };
    let gone = |profile: Option<&str>| {
        serde_json::json!({
            "pane": 1, "profile": profile, "since_ms": 1_000,
            "until_ms": 2_000, "ended": "gone", "how": "user",
        })
    };
    assert_eq!(ends(gone(None)), Some(2_000));
    assert_eq!(ends(gone(Some(PROFILE))), None);
    // The user's lift is an end everywhere.
    let lifted = serde_json::json!({
        "pane": 1, "profile": PROFILE, "since_ms": 1_000,
        "until_ms": 2_000, "ended": "lifted", "lifted_ms": 2_000, "how": "user",
    });
    assert_eq!(ends(lifted), Some(2_000));

    let timeless = serde_json::json!({
        "pane": 1, "since_ms": 1_000, "ended": "lifted", "how": "user",
    });
    assert_eq!(ends(timeless), None);
    let wordless = serde_json::json!({
        "pane": 1, "since_ms": 1_000, "until_ms": 2_000, "how": "user",
    });
    assert_eq!(ends(wordless), None);
}
