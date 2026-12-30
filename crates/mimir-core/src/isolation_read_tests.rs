//! What the earlier sessions read of the record of isolated panes: when it
//! may speak for "not isolated", which records are of one machine, and the
//! rule for "resumes isolated". When an isolation has an end is tested where
//! that rule stands (`isolated_panes/read_side_tests.rs`).
//! Above each test stands the line of `isolation_read.rs` to revert to see
//! it fail.

use mimir_proto::{IsolatedBy, PaneId};

use super::*;

const DAY: u64 = 86_400_000;
/// A clock long after every time of these tests.
const NOW: u64 = 1_000 * DAY;
const A: &str = "0123456789abcdef0123456789abcdef";
const B: &str = "fedcba9876543210fedcba9876543210";

fn ran(since_ms: u64, until_ms: Option<u64>) -> Interval {
    Interval { since_ms, until_ms }
}

/// What is known of a machine whose record began long before every time of
/// these tests.
fn known(intervals: Vec<Interval>) -> Result<Known, Unknown> {
    Ok(Known {
        intervals,
        since_ms: 0,
    })
}

fn changed(modified_ms: u64) -> Option<FileTimes> {
    Some(FileTimes {
        modified_ms,
        began_ms: None,
        born_ms: None,
    })
}

fn whole(began_ms: u64, modified_ms: u64) -> Option<FileTimes> {
    Some(FileTimes {
        modified_ms,
        began_ms: Some(began_ms),
        born_ms: None,
    })
}

// Finding N11 of the review of 27 December 2026: the times in a session file
// are the agent's own. Fails if `resume_isolated` believes lines that name a
// time after the last isolation although the file system says that the file
// was there before it ended (`is_born_after` left out), or if a file whose
// making nobody knows is held to be older than it says.
#[test]
fn a_file_that_was_there_before_the_isolation_ended_resumes_isolated_whatever_it_says() {
    let over = known(vec![ran(10 * DAY, Some(11 * DAY))]);
    let forged = |born_ms: Option<u64>| {
        let times = whole(12 * DAY, 13 * DAY).map(|times| FileTimes { born_ms, ..times });
        resume_isolated(&over, false, times, NOW)
    };
    for before in [DAY, 10 * DAY, 11 * DAY, 11 * DAY + MARGIN_MS] {
        assert!(forged(Some(before)), "{before}");
    }
    assert!(!forged(Some(11 * DAY + MARGIN_MS + 1)));
    // Copied later than it began: nothing against it.
    assert!(!forged(Some(20 * DAY)));
    assert!(!forged(None));
    // It never makes anything less strict.
    let early = whole(DAY, 13 * DAY).map(|times| FileTimes {
        born_ms: Some(20 * DAY),
        ..times
    });
    assert!(resume_isolated(&over, false, early, NOW));
}

/// A record of a pane isolated from day 10 until the user lifted that on
/// day 11.
fn record(profile: Option<&str>) -> ToldRecord {
    ToldRecord {
        record: IsolatedPaneRecord {
            id: A.to_owned(),
            pane: PaneId(7),
            held_in: None,
            profile: profile.map(str::to_owned),
            since_ms: 10 * DAY,
            until_ms: Some(11 * DAY),
            by: IsolatedBy::User,
            ended: Some(IsolationEnd::Lifted),
        },
        counts_until_ms: Some(11 * DAY),
    }
}

const HERE: Here<'static> = Here {
    name: "pi5",
    user: Some("t3"),
};

fn host(host: &str, user: &str, port: u16) -> Machine {
    Machine::Host {
        host: host.to_owned(),
        user: user.to_owned(),
        port,
    }
}

// Fails if `resume_isolated` reads `Unknown` as "none".
#[test]
fn while_the_records_cannot_be_read_everything_resumes_isolated() {
    for file in [None, changed(0), changed(u64::MAX), whole(5 * DAY, 6 * DAY)] {
        assert!(resume_isolated(&Err(Unknown), false, file, NOW), "{file:?}");
        assert!(resume_isolated(&Err(Unknown), true, file, NOW), "{file:?}");
    }
}

// Fails if a host's file times are compared with this machine's clock, or
// times nobody read with anything, or
// if a machine without any record resumes a session isolated whose whole
// time is known.
#[test]
fn without_a_record_a_session_of_this_machine_resumes_plainly_if_its_time_is_known() {
    let none = known(Vec::new());
    assert!(!resume_isolated(&none, false, whole(2 * DAY, 3 * DAY), NOW));
    // When it began was not read: it may be older than the record.
    assert!(resume_isolated(&none, false, changed(3 * DAY), NOW));
    assert!(resume_isolated(&none, false, None, NOW));
    // A host's clock is not this machine's.
    assert!(resume_isolated(&none, true, whole(2 * DAY, 3 * DAY), NOW));

    // Long over, and the file is from another year by its own clock: on a
    // host that says nothing.
    let over = known(vec![ran(10 * DAY, Some(11 * DAY))]);
    assert!(resume_isolated(&over, true, changed(DAY), NOW));
    assert!(resume_isolated(
        &over,
        true,
        whole(500 * DAY, 501 * DAY),
        NOW
    ));
    // On this machine, with nothing known of the file's times.
    assert!(resume_isolated(&over, false, None, NOW));
}

// Fails if `resume_isolated` does not ask since when the records are whole: a
// session from before the
// record began, or from the time entries were let go of, would read as "no
// pane ran isolated then".
#[test]
fn a_session_from_before_the_records_are_whole_resumes_isolated() {
    let since_day_5 = Ok(Known {
        intervals: Vec::new(),
        since_ms: 5 * DAY,
    });
    for (began, isolated) in [
        (4 * DAY, true),
        (5 * DAY, true),
        (5 * DAY + MARGIN_MS, true),
        (5 * DAY + MARGIN_MS + 1, false),
    ] {
        let file = whole(began, 9 * DAY);
        assert_eq!(
            resume_isolated(&since_day_5, false, file, NOW),
            isolated,
            "{began}"
        );
    }
}

// The owner's rule: data without a seal never opens anything where there is
// a vault. Fails if `vouched` takes any state but "no vault, and none was
// seen" for one in which a plain file may say "not isolated", or if
// `RunRecords` tells less than every entry for it.
#[test]
fn with_a_vault_records_without_a_seal_never_say_not_isolated() {
    use crate::isolated_panes::{vouched, Place};
    use crate::seal::{MemorySeals, SealState, Seals};
    use crate::store::Store;
    use std::sync::Arc;

    let place = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(place.path()).unwrap());
    let panes = IsolatedPanes::of(Place::Open(store));
    let noted = panes.note(7, None, None, Some(IsolatedHow::Profile), 1_000);
    assert!(panes.write(&noted));
    for (vault, may_say_so) in [
        (MemorySeals::not_set_up(), true),
        (MemorySeals::open(), false),
        (MemorySeals::locked(), false),
    ] {
        let records = RunRecords::new(panes.clone().beside(Seals::new(vault)));
        let told = records.entries().expect("known");
        assert_eq!(told.vouched, may_say_so);
        // The user reads them all the same.
        assert_eq!(told.records.len(), 1);
        assert_eq!(told.records[0].record.pane, PaneId(7));
        assert_eq!(told.records[0].record.by, IsolatedBy::Began);
        assert_eq!(told.records[0].counts_until_ms, None);
    }
    for state in [
        SealState::AfterVault,
        SealState::Gone,
        SealState::Unreadable,
    ] {
        assert!(!vouched(state), "{state:?}");
    }
}

// Finding H1 of the review of 27 December 2026. Fails if a file that was not
// written since before the first isolation began resumes plainly: an agent
// that was idle while its pane ran isolated writes nothing, and what it
// showed then is in the file (`resume_isolated` asking `modified_ms` for an
// answer of its own again).
#[test]
fn a_file_nobody_wrote_during_the_isolation_resumes_isolated_all_the_same() {
    for intervals in [
        vec![ran(10 * DAY, None)],
        vec![ran(10 * DAY, Some(11 * DAY))],
        vec![ran(20 * DAY, Some(21 * DAY)), ran(10 * DAY, None)],
    ] {
        let idle = known(intervals);
        for changed_ms in [2 * DAY, 9 * DAY, 10 * DAY - MARGIN_MS - 1] {
            assert!(resume_isolated(&idle, false, whole(DAY, changed_ms), NOW));
        }
    }
}

// "Not isolated" is said for one shape of evidence alone. Fails if any part
// of it that is missing or contradicts itself is passed over.
#[test]
fn whatever_is_missing_of_the_evidence_resumes_isolated() {
    let over = || known(vec![ran(10 * DAY, Some(11 * DAY))]);
    let after = whole(12 * DAY, 13 * DAY);
    assert!(!resume_isolated(&over(), false, after, NOW), "all of it");

    assert!(resume_isolated(&Err(Unknown), false, after, NOW));
    assert!(resume_isolated(&over(), true, after, NOW), "another clock");
    assert!(resume_isolated(&over(), false, None, NOW));
    assert!(resume_isolated(&over(), false, changed(13 * DAY), NOW));
    // Changed before it began: one of the two was made up.
    assert!(resume_isolated(
        &over(),
        false,
        whole(12 * DAY, 5 * DAY),
        NOW
    ));
    // Begun in the future of the clock.
    assert!(resume_isolated(&over(), false, after, 11 * DAY + 1));
}

// Fails if `resume_isolated` takes a file whose start was not read (`began_ms`
// ignored and `modified_ms` used), compares with anything but the latest
// end, or counts an isolation without an end as over.
#[test]
fn a_file_begun_after_the_last_isolation_ended_resumes_plainly_if_all_of_it_was_read() {
    let over = known(vec![
        ran(10 * DAY, Some(11 * DAY)),
        ran(20 * DAY, Some(21 * DAY)),
    ]);
    assert!(!resume_isolated(
        &over,
        false,
        whole(22 * DAY, 23 * DAY),
        NOW
    ));
    // It began between the two, or inside the last one.
    assert!(resume_isolated(
        &over,
        false,
        whole(15 * DAY, 23 * DAY),
        NOW
    ));
    assert!(resume_isolated(
        &over,
        false,
        whole(21 * DAY, 23 * DAY),
        NOW
    ));
    assert!(resume_isolated(
        &over,
        false,
        whole(21 * DAY + MARGIN_MS, 23 * DAY),
        NOW
    ));
    assert!(!resume_isolated(
        &over,
        false,
        whole(21 * DAY + MARGIN_MS + 1, 23 * DAY),
        NOW
    ));
    // The same file, its start not read: a long session.
    assert!(resume_isolated(&over, false, changed(23 * DAY), NOW));

    // One isolation still runs, or its end is not known: nothing begins
    // "after the last one".
    let runs = known(vec![ran(10 * DAY, Some(11 * DAY)), ran(20 * DAY, None)]);
    assert!(resume_isolated(
        &runs,
        false,
        whole(22 * DAY, 23 * DAY),
        NOW
    ));
    assert!(resume_isolated(
        &runs,
        false,
        whole(500 * DAY, 501 * DAY),
        NOW
    ));
}

// Fails if the rule ever answers "plainly" for times at the edges of what
// a number holds.
#[test]
fn times_at_the_edges_do_not_overflow_into_plainly() {
    let late = known(vec![ran(u64::MAX - 1, Some(u64::MAX))]);
    assert!(resume_isolated(&late, false, changed(u64::MAX), u64::MAX));
    assert!(resume_isolated(
        &late,
        false,
        whole(u64::MAX, u64::MAX),
        u64::MAX
    ));
}

// Fails if `resume_isolated` drops the look at times that lie after now: a
// clock set back makes "after the last isolation" say nothing (finding
// R5-L6).
#[test]
fn a_time_from_after_now_means_the_clock_was_set_back_and_nothing_is_plain() {
    let began = 11 * DAY + MARGIN_MS + 1;
    let ahead = known(vec![ran(10 * DAY, Some(11 * DAY))]);
    let file = whole(began, began);
    assert!(resume_isolated(&ahead, false, file, 5 * DAY));
    // Within the margin of now is not "after now".
    assert!(resume_isolated(&ahead, false, file, began - MARGIN_MS - 1));
    assert!(!resume_isolated(&ahead, false, file, began - MARGIN_MS));
    // A record that is whole only since after now.
    let later = Ok(Known {
        intervals: Vec::new(),
        since_ms: 10 * DAY,
    });
    assert!(resume_isolated(&later, false, file, 5 * DAY));
}

// Fails if `Machine::of_login` compares anything but where the login
// leads (the id of a profile, say), or no longer takes a login that points
// back here for this machine (finding R5-M7).
#[test]
fn a_machine_is_where_a_login_leads() {
    // Two profiles of one account are one machine, however they write it.
    assert_eq!(
        Machine::of_login("Build.Example.org.", "u", 22, HERE),
        Machine::of_login("build.example.org", "u", 0, HERE)
    );
    assert_eq!(
        Machine::of_login("build.example.org", "u", 22, HERE),
        host("build.example.org", "u", 22)
    );
    // Another user, another port, another host: another machine.
    let base = Machine::of_login("build.example.org", "u", 22, HERE);
    assert_ne!(Machine::of_login("build.example.org", "v", 22, HERE), base);
    assert_ne!(
        Machine::of_login("build.example.org", "u", 2222, HERE),
        base
    );
    assert_ne!(Machine::of_login("other.example.org", "u", 22, HERE), base);

    // This machine through a profile.
    for name in [
        "localhost",
        "LOCALHOST",
        "127.0.0.1",
        "::1",
        "[::1]",
        "pi5",
        "Pi5.",
    ] {
        assert_eq!(
            Machine::of_login(name, "", 22, HERE),
            Machine::This,
            "{name}"
        );
        assert_eq!(
            Machine::of_login(name, "t3", 2222, HERE),
            Machine::This,
            "{name}"
        );
        // Another account of this machine has another home.
        assert_ne!(
            Machine::of_login(name, "root", 22, HERE),
            Machine::This,
            "{name}"
        );
    }
    // Without knowing who runs Mimir, only a login that names no user.
    let unnamed = Here {
        name: "",
        user: None,
    };
    assert_eq!(
        Machine::of_login("localhost", "", 22, unnamed),
        Machine::This
    );
    assert_ne!(
        Machine::of_login("localhost", "t3", 22, unnamed),
        Machine::This
    );
    // An empty own name matches no host.
    assert_ne!(Machine::of_login("", "", 22, unnamed), Machine::This);
}

// Fails if `intervals_on` asks by the id of the profile instead of by the
// machine its login leads to (compare `record.profile` with a profile id),
// or leaves out a record whose profile leads nowhere that can be told
// (`is_none_or` replaced by `is_some_and`): finding R5-M7.
#[test]
fn the_intervals_of_a_machine_are_those_of_every_profile_that_leads_to_it() {
    let build = host("build.example.org", "u", 22);
    let other = host("other.example.org", "u", 22);
    // A and B both lead to the build host; "local" leads back here.
    let leads = |profile: &str| match profile {
        A | B => Some(host("build.example.org", "u", 22)),
        "local" => Some(Machine::This),
        _ => None,
    };
    let under_a = vec![record(Some(A))];
    // Isolated under A, asked for through B: one machine.
    assert_eq!(intervals_on(&under_a, &build, leads).len(), 1);
    assert!(intervals_on(&under_a, &other, leads).is_empty());
    assert!(intervals_on(&under_a, &Machine::This, leads).is_empty());

    // A pane of this machine, and one opened through a profile that
    // points back here, are of this machine both.
    let here = vec![record(None), record(Some("local"))];
    assert_eq!(intervals_on(&here, &Machine::This, leads).len(), 2);
    assert!(intervals_on(&here, &build, leads).is_empty());

    // A profile that is gone: its record counts for every machine.
    let gone = vec![record(Some("deleted"))];
    assert_eq!(intervals_on(&gone, &build, leads).len(), 1);
    assert_eq!(intervals_on(&gone, &Machine::This, leads).len(), 1);

    // The end is the one that counts, not the entry's own `until_ms`: a
    // pane that went while its session runs on has ended nothing.
    let mut went = record(None);
    went.record.ended = Some(IsolationEnd::PaneGone);
    went.counts_until_ms = None;
    let stands = intervals_on(&[went], &Machine::This, leads);
    assert_eq!(stands, [ran(10 * DAY, None)]);
    let after_it_went = whole(12 * DAY, 13 * DAY);
    assert!(resume_isolated(&known(stands), false, after_it_went, NOW));
    let over = intervals_on(&[record(None)], &Machine::This, leads);
    assert!(!resume_isolated(&known(over), false, after_it_went, NOW));
}
