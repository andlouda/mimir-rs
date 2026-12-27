//! The pure parts of the seam to the record of isolated panes: what counts
//! as the end of an isolation, which records are of one machine, and the
//! rule for "resumes isolated". All with made-up records, so that the
//! record itself can be connected later without opening any of them.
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

fn changed(modified_ms: u64) -> Option<FileTimes> {
    Some(FileTimes {
        modified_ms,
        began_ms: None,
    })
}

fn whole(began_ms: u64, modified_ms: u64) -> Option<FileTimes> {
    Some(FileTimes {
        modified_ms,
        began_ms: Some(began_ms),
    })
}

/// A record of a pane isolated from day 10 to day 11.
fn record(
    profile: Option<&str>,
    held_in: Option<&str>,
    ended: Option<IsolationEnd>,
) -> IsolatedPaneRecord {
    IsolatedPaneRecord {
        id: A.to_owned(),
        pane: PaneId(7),
        held_in: held_in.map(str::to_owned),
        profile: profile.map(str::to_owned),
        since_ms: 10 * DAY,
        until_ms: ended.map(|_| 11 * DAY),
        by: IsolatedBy::User,
        ended,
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

// Fails if `NotConnected::entries` answers anything but `Unknown` (an
// empty list would say "no pane ever ran isolated"), or if step 1 of
// `resume_isolated` reads `Unknown` as "none".
#[test]
fn while_the_records_cannot_be_read_everything_resumes_isolated() {
    assert_eq!(NotConnected.entries(), Err(Unknown));

    for file in [None, changed(0), changed(u64::MAX), whole(5 * DAY, 6 * DAY)] {
        assert!(resume_isolated(&Err(Unknown), false, file, NOW), "{file:?}");
        assert!(resume_isolated(&Err(Unknown), true, file, NOW), "{file:?}");
    }
}

// Fails if step 2 of `resume_isolated` is dropped (a machine without any
// record would resume everything isolated), or if step 3 is: a host's file
// times would be compared with this machine's clock, and times nobody
// read with anything.
#[test]
fn no_record_resumes_plainly_and_a_host_with_one_resumes_everything_isolated() {
    let none = Ok(Vec::new());
    assert!(!resume_isolated(&none, false, changed(3 * DAY), NOW));
    assert!(!resume_isolated(&none, true, changed(3 * DAY), NOW));
    assert!(!resume_isolated(&none, false, None, NOW));

    // Long over, and the file is from another year by its own clock: on a
    // host that says nothing.
    let over = Ok(vec![ran(10 * DAY, Some(11 * DAY))]);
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

// Fails if step 4 compares with anything but the earliest beginning
// (`.min()` replaced by `.max()`), or drops the margin.
#[test]
fn a_file_last_changed_before_the_first_isolation_began_resumes_plainly() {
    let two = Ok(vec![ran(20 * DAY, Some(21 * DAY)), ran(10 * DAY, None)]);
    assert!(!resume_isolated(&two, false, changed(9 * DAY), NOW));
    // Between the two beginnings: the earlier isolation may have touched
    // it.
    assert!(resume_isolated(&two, false, changed(15 * DAY), NOW));
    // Within the margin of the first beginning: not clearly before.
    assert!(resume_isolated(
        &two,
        false,
        changed(10 * DAY - MARGIN_MS),
        NOW
    ));
    assert!(!resume_isolated(
        &two,
        false,
        changed(10 * DAY - MARGIN_MS - 1),
        NOW
    ));
}

// Fails if step 5 takes a file whose start was not read (`began_ms`
// ignored and `modified_ms` used), compares with anything but the latest
// end, or counts an isolation without an end as over.
#[test]
fn a_file_begun_after_the_last_isolation_ended_resumes_plainly_if_all_of_it_was_read() {
    let over = Ok(vec![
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
    let runs = Ok(vec![ran(10 * DAY, Some(11 * DAY)), ran(20 * DAY, None)]);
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
    // What was last changed before any of them is still plainly so.
    assert!(!resume_isolated(&runs, false, whole(DAY, 2 * DAY), NOW));
}

// Fails if the rule ever answers "plainly" for times at the edges of what
// a number holds.
#[test]
fn times_at_the_edges_do_not_overflow_into_plainly() {
    let late = Ok(vec![ran(u64::MAX - 1, Some(u64::MAX))]);
    assert!(resume_isolated(&late, false, changed(u64::MAX), u64::MAX));
    assert!(resume_isolated(
        &late,
        false,
        whole(u64::MAX, u64::MAX),
        u64::MAX
    ));
}

// Fails if `resume_isolated` drops the look at records that begin after
// now: a clock set back during or after an isolation makes a file written
// in it read as "last changed before the first isolation began" (finding
// R5-L6).
#[test]
fn a_record_from_after_now_means_the_clock_was_set_back_and_nothing_is_plain() {
    // The isolation began on day 10 by the clock of then; the clock now
    // says day 5, and the file written in the isolation says day 4.
    let ahead = Ok(vec![ran(10 * DAY, Some(11 * DAY))]);
    assert!(resume_isolated(&ahead, false, changed(4 * DAY), 5 * DAY));
    assert!(resume_isolated(
        &ahead,
        false,
        whole(3 * DAY, 4 * DAY),
        5 * DAY
    ));
    // With the clock past the record, the same file is plainly before it.
    assert!(!resume_isolated(&ahead, false, changed(4 * DAY), 12 * DAY));
    // Within the margin of now is not "after now".
    assert!(!resume_isolated(
        &ahead,
        false,
        changed(4 * DAY),
        10 * DAY - MARGIN_MS
    ));
    assert!(resume_isolated(
        &ahead,
        false,
        changed(4 * DAY),
        10 * DAY - MARGIN_MS - 1
    ));
}

// Fails if `interval_of` gives a pane that went an end although it was
// held in a session (drop `record.held_in.is_none()`), or on a host (drop
// `record.profile.is_none()`): the session runs on isolated, and a file
// begun after the pane went would resume plainly (finding R5-M6).
#[test]
fn only_a_lift_ends_an_isolation_and_a_pane_that_went_ends_none_if_a_session_held_it() {
    let lifted = Some(IsolationEnd::Lifted);
    let gone = Some(IsolationEnd::PaneGone);
    let over = ran(10 * DAY, Some(11 * DAY));
    let open = ran(10 * DAY, None);

    // A lift is an end, wherever the pane was.
    assert_eq!(interval_of(&record(None, None, lifted)), over);
    assert_eq!(interval_of(&record(None, Some("pane-7"), lifted)), over);
    assert_eq!(interval_of(&record(Some(A), Some("mimir-x"), lifted)), over);
    // A pane that went: an end only on this machine and only without a
    // session, where its program ended with it.
    assert_eq!(interval_of(&record(None, None, gone)), over);
    assert_eq!(interval_of(&record(None, Some("pane-7"), gone)), open);
    assert_eq!(interval_of(&record(Some(A), Some("mimir-x"), gone)), open);
    assert_eq!(interval_of(&record(Some(A), None, gone)), open);
    // No end told, and an end without a time.
    assert_eq!(interval_of(&record(None, Some("pane-7"), None)), open);
    let mut timeless = record(None, None, lifted);
    timeless.until_ms = None;
    assert_eq!(interval_of(&timeless), open);
    // A time without the word that it ended is no end either.
    let mut wordless = record(None, None, None);
    wordless.until_ms = Some(11 * DAY);
    assert_eq!(interval_of(&wordless), open);

    // What that means for the rule: the reviewer's case. Pane 7, held in a
    // session on this machine, went on day 11; a short session begins on
    // day 12 inside that isolated session and is read whole.
    let after_it_went = whole(12 * DAY, 13 * DAY);
    let held = Ok(vec![interval_of(&record(None, Some("pane-7"), gone))]);
    assert!(resume_isolated(&held, false, after_it_went, NOW));
    let plain = Ok(vec![interval_of(&record(None, None, gone))]);
    assert!(!resume_isolated(&plain, false, after_it_went, NOW));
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
    let lifted = Some(IsolationEnd::Lifted);
    let under_a = vec![record(Some(A), None, lifted)];
    // Isolated under A, asked for through B: one machine.
    assert_eq!(intervals_on(&under_a, &build, leads).len(), 1);
    assert!(intervals_on(&under_a, &other, leads).is_empty());
    assert!(intervals_on(&under_a, &Machine::This, leads).is_empty());

    // A pane of this machine, and one opened through a profile that
    // points back here, are of this machine both.
    let here = vec![
        record(None, None, lifted),
        record(Some("local"), None, lifted),
    ];
    assert_eq!(intervals_on(&here, &Machine::This, leads).len(), 2);
    assert!(intervals_on(&here, &build, leads).is_empty());

    // A profile that is gone: its record counts for every machine.
    let gone = vec![record(Some("deleted"), None, lifted)];
    assert_eq!(intervals_on(&gone, &build, leads).len(), 1);
    assert_eq!(intervals_on(&gone, &Machine::This, leads).len(), 1);

    // And so the rule: a session of profile B on a host where a pane ran
    // isolated under profile A resumes isolated; on another host plainly.
    let on_build = Ok(intervals_on(&under_a, &build, leads));
    assert!(resume_isolated(&on_build, true, changed(DAY), NOW));
    let on_other = Ok(intervals_on(&under_a, &other, leads));
    assert!(!resume_isolated(&on_other, true, changed(DAY), NOW));
}
