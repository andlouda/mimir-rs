//! What the core tells the window of the panes that ran isolated
//! (`Request::IsolatedPanes`; `docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", "Was das Fenster davon liest").
//!
//! Answered from the core's own state (`crate::isolated_panes`): there is
//! no second reader of the entries. Two things are told, and nothing out
//! of a pane is in either:
//!
//! - **every entry**, for the section "Isolierte Panes" of the page of the
//!   sessions: pane, session, profile, the times, how it came and ended;
//! - **the times each machine had an isolated pane**, for the offer to
//!   resume an earlier session isolated. A machine is a host and a user
//!   there, as the profiles name them; this machine is one, whether it is
//!   reached without a profile or through one that leads back here
//!   ([`machine_of`]). A pane that went while its isolation stood, and
//!   whose session still runs or cannot be asked about, is **still
//!   isolated**: its time has no end ([`still_stands`]).
//!
//! A client of the control interface never gets this: the core refuses
//! it by who asks, whatever let the request through.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use mimir_proto::isolated::{
    IsolatedPaneInfo, IsolationEnded, IsolationInterval, Machine, MachineIsolation,
};
use mimir_proto::{ErrorCode, Response};
use tokio::sync::oneshot;

use super::{error, State};
use crate::host::Host;
use crate::input_latch::Stamp;
use crate::isolated_panes::pane_records::{Ended, Entries, PaneEntry};

/// The hosts this machine is called when a profile leads back to it,
/// beside its own name.
const LOOPBACK: [&str; 3] = ["localhost", "127.0.0.1", "::1"];

/// The machine a profile leads to: this one, if its host is this machine
/// and it names no other user than the one who runs Mimir; else the host
/// and the user as the profile names them. `own_user` is `None` where the
/// system did not say who runs Mimir: then only a profile without a user
/// leads back here.
fn machine_of(host: &str, user: &str, own_host: &str, own_user: Option<&str>) -> Machine {
    let here = LOOPBACK.contains(&host) || host.eq_ignore_ascii_case(own_host);
    let as_me = user.is_empty() || own_user == Some(user);
    if here && as_me {
        Machine::Here {}
    } else {
        Machine::Host {
            host: host.to_owned(),
            user: user.to_owned(),
        }
    }
}

/// Whether the isolation of an entry counts as standing still: it has no
/// end; or its pane went while it stood, the entry still marks its
/// session, and tmux did not itself list its sessions without that one.
/// `listed` is the list tmux gave for the machine of the entry, `None`
/// where it could not be asked or did not answer.
fn still_stands(entry: &PaneEntry, listed: Option<&BTreeSet<String>>) -> bool {
    if entry.until_ms.is_none() {
        return true;
    }
    if entry.ended != Some(Ended::Gone) || !entry.marks() {
        return false;
    }
    match (&entry.held_in, listed) {
        (Some(session), Some(listed)) => listed.contains(session),
        // A session, and nobody to say whether it runs.
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// An entry as the page shows it.
fn shown(entry: &PaneEntry) -> IsolatedPaneInfo {
    IsolatedPaneInfo {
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
    }
}

/// The answer, from the entries, the machine of each profile and what
/// tmux listed for each profile (`None` as the profile: this machine).
fn answer(
    entries: &Entries,
    machines: &HashMap<String, Machine>,
    listed: &HashMap<Option<String>, BTreeSet<String>>,
) -> Response {
    let mut kept: Vec<&PaneEntry> = entries.kept.iter().map(|kept| &kept.entry).collect();
    kept.sort_by_key(|entry| (entry.since_ms, entry.pane));
    let mut times: BTreeMap<Machine, Vec<IsolationInterval>> = BTreeMap::new();
    for entry in &kept {
        let machine = match &entry.profile {
            None => Machine::Here {},
            Some(profile) => machines.get(profile).cloned().unwrap_or(Machine::Unknown {
                profile: profile.clone(),
            }),
        };
        let stands = still_stands(entry, listed.get(&entry.profile));
        times.entry(machine).or_default().push(IsolationInterval {
            since_ms: entry.since_ms,
            until_ms: entry.until_ms.filter(|_| !stands),
        });
    }
    let unread = u32::try_from(entries.half_read.len()).unwrap_or(u32::MAX);
    Response::IsolatedPanes {
        entries: kept.into_iter().map(shown).collect(),
        machines: times
            .into_iter()
            .map(|(machine, intervals)| MachineIsolation { machine, intervals })
            .collect(),
        unread: entries.unjudged.saturating_add(unread),
    }
}

/// The names of the sessions a host lists; `None` where tmux did not list
/// them (it did not answer, could not be started, or its server is not
/// there, which reads the same).
async fn listed_on(host: &dyn Host) -> Option<BTreeSet<String>> {
    let details = host.session_details().await.ok()?;
    // `now` is there exactly where tmux listed its sessions.
    if details.now.is_none() {
        return None;
    }
    Some(details.sessions.into_iter().map(|one| one.name).collect())
}

impl State {
    /// Answers `Request::IsolatedPanes`, away from the core: the entries
    /// are read again, the profiles are read for their machines, and tmux
    /// is asked on this machine and on the hosts a connection stands to
    /// (none is made for it).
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
        let named = Arc::clone(&self.host);
        let connected: Vec<(String, Arc<crate::ssh::SshHost>)> = self
            .ssh_hosts
            .iter()
            .map(|(id, (_, host))| (id.clone(), Arc::clone(host)))
            .collect();
        tokio::spawn(async move {
            let read = tokio::task::spawn_blocking(move || {
                panes.refresh();
                let entries = panes.entries();
                let own_host = named.name();
                let own_user = std::env::var("USER")
                    .ok()
                    .or_else(|| std::env::var("LOGNAME").ok());
                let ids: BTreeSet<String> = entries
                    .kept
                    .iter()
                    .filter_map(|kept| kept.entry.profile.clone())
                    .collect();
                let machines: HashMap<String, Machine> = ids
                    .into_iter()
                    .filter_map(|id| {
                        let used = profiles.get(&id).ok()?;
                        let profile = used.profile();
                        let machine = machine_of(
                            &profile.host,
                            &profile.user,
                            &own_host,
                            own_user.as_deref(),
                        );
                        Some((id, machine))
                    })
                    .collect();
                (entries, machines)
            })
            .await;
            let Ok((entries, machines)) = read else {
                let _ = reply.send(error(
                    ErrorCode::Unavailable,
                    "the entries of the isolated panes could not be read",
                ));
                return;
            };
            // What still runs: this machine, and every host a connection
            // stands to. No connection is made for the question.
            let mut listed: HashMap<Option<String>, BTreeSet<String>> = HashMap::new();
            if let Some(names) = listed_on(&*here).await {
                listed.insert(None, names);
            }
            for (id, host) in connected {
                if !host.connected().await {
                    continue;
                }
                if let Some(names) = listed_on(&*host).await {
                    listed.insert(Some(id), names);
                }
            }
            let _ = reply.send(answer(&entries, &machines, &listed));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isolated_panes::pane_records::Kept;
    use mimir_proto::IsolatedHow;

    const PROFILE: &str = "0123456789abcdef0123456789abcdef";
    const BACK_HERE: &str = "fedcba9876543210fedcba9876543210";

    fn entry(pane: u64, held_in: Option<&str>, profile: Option<&str>) -> PaneEntry {
        PaneEntry {
            pane,
            held_in: held_in.map(str::to_owned),
            profile: profile.map(str::to_owned),
            session_made: Some(1_766_000_000),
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

    fn entries(of: Vec<PaneEntry>) -> Entries {
        let kept = of.into_iter().enumerate().map(|(at, entry)| Kept {
            id: format!("{at:032x}"),
            modified: 0,
            device: String::new(),
            entry,
        });
        Entries {
            kept: kept.collect(),
            ..Entries::default()
        }
    }

    /// Fails if a machine is the id of a profile again: this machine
    /// reached through a profile would be another one than itself.
    #[test]
    fn this_machine_is_one_however_it_is_reached() {
        let me = Some("t3");
        for host in ["localhost", "127.0.0.1", "::1", "mimir-pi", "Mimir-Pi"] {
            assert_eq!(
                machine_of(host, "", "mimir-pi", me),
                Machine::Here {},
                "{host}"
            );
            assert_eq!(machine_of(host, "t3", "mimir-pi", me), Machine::Here {});
            // Another user on this machine is another one to be.
            assert!(matches!(
                machine_of(host, "root", "mimir-pi", me),
                Machine::Host { .. }
            ));
        }
        let other = Machine::Host {
            host: "build.example".to_owned(),
            user: "t3".to_owned(),
        };
        assert_eq!(machine_of("build.example", "t3", "mimir-pi", me), other);
        // Who runs Mimir is not known: a named user is not taken for it.
        assert!(matches!(
            machine_of("localhost", "t3", "mimir-pi", None),
            Machine::Host { .. }
        ));
    }

    /// Fails if a pane that went while its isolation stood is told with an
    /// end although its session still runs (`still_stands` going by
    /// `until_ms` alone), or without one although tmux itself lists its
    /// sessions without that one.
    #[test]
    fn a_pane_that_went_isolated_is_still_isolated_while_its_session_runs() {
        let gone = |pane, session| ended(entry(pane, Some(session), None), Ended::Gone, 9_000);
        let mut retired = gone(4, "pane-4");
        retired.session_over_ms = Some(9_500);
        let of = entries(vec![
            gone(1, "pane-1"),
            gone(2, "pane-2"),
            ended(entry(3, Some("pane-3"), None), Ended::Lifted, 9_000),
            retired,
            entry(5, None, None),
            ended(entry(6, None, None), Ended::Gone, 9_000),
            ended(
                entry(7, Some("mimir-01234567-0123456789ab"), Some(PROFILE)),
                Ended::Gone,
                9_000,
            ),
        ]);
        // tmux of this machine lists pane-1 and not pane-2; the host of
        // the profile cannot be asked.
        let listed = HashMap::from([(None, BTreeSet::from(["pane-1".to_owned()]))]);
        let machines = HashMap::from([(
            PROFILE.to_owned(),
            Machine::Host {
                host: "build.example".to_owned(),
                user: "t3".to_owned(),
            },
        )]);

        let Response::IsolatedPanes {
            entries: told,
            machines: times,
            unread,
        } = answer(&of, &machines, &listed)
        else {
            panic!("another answer");
        };

        assert_eq!(unread, 0);
        assert_eq!(told.len(), 7);
        assert_eq!(told[0].ended, Some(IsolationEnded::Gone));
        assert_eq!(told[0].until_ms, Some(9_000), "the entry says what was");
        let ends = |machine: &Machine| -> Vec<Option<u64>> {
            let of = times.iter().find(|one| one.machine == *machine).unwrap();
            of.intervals
                .iter()
                .map(|interval| interval.until_ms)
                .collect()
        };
        // pane-1 still runs: no end. pane-2 is gone, 3 was lifted, 4 is
        // over, 5 stands, 6 had no session.
        assert_eq!(
            ends(&Machine::Here {}),
            [
                None,
                Some(9_000),
                Some(9_000),
                Some(9_000),
                None,
                Some(9_000)
            ]
        );
        // The host cannot be asked: still isolated.
        assert_eq!(ends(&machines[PROFILE]), [None]);
    }

    /// Fails if the times of this machine are split by how it was reached,
    /// or if a profile that is gone lends its times to another machine.
    #[test]
    fn the_times_of_a_machine_are_one_list_whichever_profile_led_there() {
        let of = entries(vec![
            ended(entry(1, None, None), Ended::Lifted, 1_500),
            ended(entry(2, None, Some(BACK_HERE)), Ended::Lifted, 2_500),
            ended(entry(3, None, Some(PROFILE)), Ended::Lifted, 3_500),
        ]);
        let machines = HashMap::from([(BACK_HERE.to_owned(), Machine::Here {})]);

        let Response::IsolatedPanes {
            machines: times, ..
        } = answer(&of, &machines, &HashMap::new())
        else {
            panic!("another answer");
        };

        assert_eq!(times.len(), 2);
        let here = times
            .iter()
            .find(|one| one.machine == Machine::Here {})
            .unwrap();
        assert_eq!(here.intervals.len(), 2);
        let gone = Machine::Unknown {
            profile: PROFILE.to_owned(),
        };
        assert!(times.iter().any(|one| one.machine == gone));
    }
}
