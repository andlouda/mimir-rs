//! What the core tells the window of the panes that ran isolated
//! (`Request::IsolatedPanes`; `docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", "Was das Fenster davon liest").
//!
//! Answered from the core's own state (`crate::isolated_panes`): there is
//! no second reader of the entries. Two things are told, and nothing out
//! of a pane is in either:
//!
//! - **every entry**, with its id in the store, for the section "Isolierte
//!   Panes" of the page of the sessions;
//! - **the times each machine had an isolated pane**, for the offer to
//!   resume an earlier session isolated. A machine is where a login leads
//!   (`mimir_proto::isolated::Machine::of_login`); the times of a pane
//!   whose profile is gone count for every machine. When an isolation has
//!   an end is one rule, `pane_records::interval_of`.
//!
//! **All of them or none**: where the entries are not known as a whole,
//! the answer says so and gives no part of them
//! (`crate::isolated_panes::entries_of`).
//!
//! A client of the control interface never gets this: the core refuses
//! it by who asks, whatever let the request through.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use mimir_proto::isolated::{
    IsolatedPaneInfo, IsolatedPanesTold, IsolatedUnknown, IsolationEnded, IsolationInterval,
    Machine, MachineIsolation,
};
use mimir_proto::{ErrorCode, Response};
use tokio::sync::oneshot;

use super::{error, State};
use crate::input_latch::Stamp;
use crate::isolated_panes::pane_records::{interval_of, Ended, Kept};
use crate::isolated_panes::{entries_of, Unknown};

/// An entry as it is told.
fn shown(kept: &Kept) -> IsolatedPaneInfo {
    let entry = &kept.entry;
    IsolatedPaneInfo {
        id: kept.id.clone(),
        pane: entry.pane,
        held_in: entry.held_in.clone(),
        profile: entry.profile.clone(),
        since_ms: entry.since_ms,
        until_ms: entry.until_ms,
        ended: entry.ended.map(|ended| match ended {
            Ended::Lifted => IsolationEnded::Lifted,
            Ended::Gone => IsolationEnded::Gone,
        }),
        lifted_ms: entry.lifted_ms,
        how: entry.how,
        session_over_ms: entry.session_over_ms,
    }
}

/// The answer, from the entries or why they are not known, and the
/// machine each profile leads to (a profile that is not among them is
/// gone or does not read).
fn told(entries: Result<Vec<Kept>, Unknown>, machines: &HashMap<String, Machine>) -> Response {
    let mut kept = match entries {
        Ok(kept) => kept,
        Err(unknown) => {
            let why = match unknown {
                Unknown::NoPlace => IsolatedUnknown::NoPlace,
                Unknown::PlaceUnusable => IsolatedUnknown::PlaceUnusable,
                Unknown::Unread => IsolatedUnknown::Unread,
                Unknown::LetGo => IsolatedUnknown::LetGo,
            };
            return Response::IsolatedPanes {
                panes: IsolatedPanesTold::No { why },
            };
        }
    };
    kept.sort_by_key(|kept| (kept.entry.since_ms, kept.entry.pane));
    let mut times: BTreeMap<Machine, Vec<IsolationInterval>> = BTreeMap::new();
    let mut everywhere = Vec::new();
    for (at, one) in kept.iter().enumerate() {
        let interval = interval_of(&one.entry);
        // A pane that went while it was isolated, whose session a later
        // pane entered: the isolation went on up to that pane, whose own
        // entry says how it ended. Without this the first would stand for
        // good although the second was lifted.
        let taken_up = one.entry.session().and_then(|session| {
            let later = kept[at + 1..]
                .iter()
                .find(|later| later.entry.session().as_ref() == Some(&session))?;
            Some(later.entry.since_ms)
        });
        let interval = IsolationInterval {
            since_ms: interval.since_ms,
            until_ms: interval.until_ms.or(taken_up),
        };
        let kept = one;
        let machine = match &kept.entry.profile {
            None => Some(Machine::Here {}),
            Some(profile) => machines.get(profile).cloned(),
        };
        match machine {
            Some(machine) => times.entry(machine).or_default().push(interval),
            // Nobody can say where it was: it counts for every machine.
            None => everywhere.push(interval),
        }
    }
    Response::IsolatedPanes {
        panes: IsolatedPanesTold::Yes {
            entries: kept.iter().map(shown).collect(),
            machines: times
                .into_iter()
                .map(|(machine, intervals)| MachineIsolation { machine, intervals })
                .collect(),
            everywhere,
        },
    }
}

impl State {
    /// Answers `Request::IsolatedPanes`, away from the core: the entries
    /// are read again, and the profiles are read for their machines.
    pub(super) fn tell_isolated_panes(&self, stamp: Stamp, reply: oneshot::Sender<Response>) {
        if stamp.is_client() {
            let _ = reply.send(error(
                ErrorCode::Invalid,
                "which panes ran isolated is told to the window alone",
            ));
            return;
        }
        let panes = self.isolated_panes.clone();
        let profiles = self.profiles.clone();
        let here = Arc::clone(&self.host);
        tokio::spawn(async move {
            let read = tokio::task::spawn_blocking(move || {
                let entries = entries_of(&panes);
                let own_name = here.name();
                let own_user = std::env::var("USER")
                    .ok()
                    .or_else(|| std::env::var("LOGNAME").ok());
                let ids: BTreeSet<String> = entries
                    .iter()
                    .flatten()
                    .filter_map(|kept| kept.entry.profile.clone())
                    .collect();
                let machines: HashMap<String, Machine> = ids
                    .into_iter()
                    .filter_map(|id| {
                        let used = profiles.get(&id).ok()?;
                        let profile = used.profile();
                        let machine = Machine::of_login(
                            &profile.host,
                            &profile.user,
                            profile.port,
                            &own_name,
                            own_user.as_deref(),
                        );
                        Some((id, machine))
                    })
                    .collect();
                told(entries, &machines)
            })
            .await;
            let _ = reply.send(read.unwrap_or_else(|_| {
                error(
                    ErrorCode::Unavailable,
                    "the entries of the isolated panes could not be read",
                )
            }));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isolated_panes::pane_records::PaneEntry;
    use mimir_proto::IsolatedHow;

    const PROFILE: &str = "0123456789abcdef0123456789abcdef";
    const BACK_HERE: &str = "fedcba9876543210fedcba9876543210";
    const GONE: &str = "00000000000000000000000000000000";

    fn entry(pane: u64, held_in: Option<&str>, profile: Option<&str>) -> PaneEntry {
        PaneEntry {
            pane,
            held_in: held_in.map(str::to_owned),
            profile: profile.map(str::to_owned),
            session_made: Some(1_766_000_000),
            session_id: None,
            since_ms: pane * 1_000,
            until_ms: None,
            ended: None,
            lifted_ms: None,
            how: IsolatedHow::User,
            session_over_ms: None,
        }
    }

    fn ended(mut entry: PaneEntry, how: Ended, at: u64) -> PaneEntry {
        entry.until_ms = Some(at);
        entry.ended = Some(how);
        entry.lifted_ms = (how == Ended::Lifted).then_some(at);
        entry
    }

    fn kept(of: Vec<PaneEntry>) -> Vec<Kept> {
        let kept = of.into_iter().enumerate().map(|(at, entry)| Kept {
            id: format!("{at:032x}"),
            modified: 0,
            device: String::new(),
            entry,
        });
        kept.collect()
    }

    fn yes(response: Response) -> (Vec<IsolatedPaneInfo>, IsolatedPanesTold) {
        let Response::IsolatedPanes { panes } = response else {
            panic!("another answer");
        };
        let IsolatedPanesTold::Yes { entries, .. } = &panes else {
            panic!("not known");
        };
        (entries.clone(), panes)
    }

    /// The one rule of when an isolation has an end. Fails if a pane that
    /// went while it was isolated is told with an end although it was held
    /// in a session nobody ended, or without one although it had no
    /// session or Mimir ended its session.
    #[test]
    fn only_a_lift_a_pane_without_a_session_or_an_ended_session_end_an_isolation() {
        let gone =
            |pane, session: Option<&str>| ended(entry(pane, session, None), Ended::Gone, 9_000);
        let mut over = gone(4, Some("pane-4"));
        over.session_over_ms = Some(9_500);
        let of = kept(vec![
            gone(1, Some("pane-1")),
            ended(entry(2, Some("pane-2"), None), Ended::Lifted, 8_000),
            gone(3, None),
            over,
            entry(5, None, None),
        ]);

        let (entries, panes) = yes(told(Ok(of), &HashMap::new()));

        assert_eq!(entries.len(), 5);
        assert_eq!(entries[0].id, format!("{:032x}", 0));
        assert_eq!(entries[0].until_ms, Some(9_000), "the entry says what was");
        assert_eq!(entries[3].session_over_ms, Some(9_500));
        let ends: Vec<Option<u64>> = panes
            .intervals_on(&Machine::Here {})
            .unwrap()
            .iter()
            .map(|interval| interval.until_ms)
            .collect();
        // pane-1 runs on: no end. 2 was lifted, 3 had no session, the
        // session of 4 is over, 5 stands.
        assert_eq!(ends, [None, Some(8_000), Some(9_000), Some(9_500), None]);
    }

    /// Finding IK2-6 of the second review: a pane went while it was
    /// isolated, its session was entered again, isolated, and that one was
    /// lifted; the first entry stood for good and the machine with it.
    /// Fails if an entry is judged without the later ones of its session.
    #[test]
    fn an_isolation_a_later_pane_took_up_ends_where_that_one_ends() {
        let first = ended(entry(1, Some("pane-1"), None), Ended::Gone, 2_000);
        let second = ended(entry(5, Some("pane-1"), None), Ended::Lifted, 6_000);

        let (_, panes) = yes(told(Ok(kept(vec![first, second])), &HashMap::new()));

        let spans: Vec<(u64, Option<u64>)> = panes
            .intervals_on(&Machine::Here {})
            .unwrap()
            .iter()
            .map(|interval| (interval.since_ms, interval.until_ms))
            .collect();
        assert_eq!(spans, [(1_000, Some(5_000)), (5_000, Some(6_000))]);
    }

    /// Fails if the times of this machine are split by how it was reached,
    /// or if a profile that is gone lends its times to no machine.
    #[test]
    fn the_times_of_a_machine_are_one_list_and_a_profile_that_is_gone_counts_everywhere() {
        let of = kept(vec![
            ended(entry(1, None, None), Ended::Lifted, 1_500),
            ended(entry(2, None, Some(BACK_HERE)), Ended::Lifted, 2_500),
            ended(entry(3, None, Some(PROFILE)), Ended::Lifted, 3_500),
            ended(entry(4, None, Some(GONE)), Ended::Lifted, 4_500),
        ]);
        let build = Machine::of_login("build.example", "t3", 22, "mimir-pi", None);
        let machines = HashMap::from([
            (BACK_HERE.to_owned(), Machine::Here {}),
            (PROFILE.to_owned(), build.clone()),
        ]);

        let (_, panes) = yes(told(Ok(of), &machines));

        let since = |machine: &Machine| -> Vec<u64> {
            let intervals = panes.intervals_on(machine).unwrap();
            intervals.iter().map(|interval| interval.since_ms).collect()
        };
        assert_eq!(since(&Machine::Here {}), [1_000, 2_000, 4_000]);
        assert_eq!(since(&build), [3_000, 4_000]);
        let other = Machine::of_login("other.example", "", 22, "mimir-pi", None);
        assert_eq!(since(&other), [4_000]);
    }

    /// Fails if a part of the entries is told where they are not known as
    /// a whole.
    #[test]
    fn entries_that_are_not_known_as_a_whole_are_not_told_in_part() {
        for (unknown, why) in [
            (Unknown::NoPlace, IsolatedUnknown::NoPlace),
            (Unknown::PlaceUnusable, IsolatedUnknown::PlaceUnusable),
            (Unknown::Unread, IsolatedUnknown::Unread),
            (Unknown::LetGo, IsolatedUnknown::LetGo),
        ] {
            let Response::IsolatedPanes { panes } = told(Err(unknown), &HashMap::new()) else {
                panic!("another answer");
            };
            assert_eq!(panes, IsolatedPanesTold::No { why });
            assert_eq!(panes.intervals_on(&Machine::Here {}), None);
        }
    }
}
