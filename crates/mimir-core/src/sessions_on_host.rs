//! What runs in the sessions of a profile on its host, and since when, for
//! the sidebar of the window ([`mimir_proto::Request::DescribeSessionsOnHost`]).
//!
//! Everything here comes from the host and is data. The answer of the
//! script ([`crate::ssh`]) holds only names that tmux checked itself and
//! numbers; it is read strictly ([`parse_session_details`]), and what
//! does not read as it should is left out, never guessed. The program in a
//! session is found the way the program in front of a pane is: under the
//! first process the youngest one, named by the last part of the first
//! word of its command line, plain and short, or not at all. How old a
//! session is comes from the clock of the host alone.
//!
//! Nothing of this goes to a client of the control interface: the tool
//! `list_host_sessions` hands on names, from another request.

use std::collections::HashSet;

use mimir_agents::{foreground, parse_ps, program_name};
use mimir_proto::{pane_session_number, SessionOnHost};

use crate::host::{Host, SessionDetail, SessionDetails};
use crate::host_sessions;
use crate::tmux::check_session;

/// The most sessions of a host that are read.
pub(crate) const MAX_SESSIONS: usize = 1000;
/// The most digits of a time in seconds since 1970.
const MAX_TIME_DIGITS: usize = 12;
/// The most digits of a process number.
const MAX_PROCESS_DIGITS: usize = 10;
/// The oldest a session can be: older is no age but a wrong clock.
pub(crate) const MAX_AGE_SECONDS: u64 = 100 * 366 * 24 * 60 * 60;

/// A number of at most `digits` ASCII digits that is not 0, or nothing.
fn number(text: &str, digits: usize) -> Option<u64> {
    if text.is_empty() || text.len() > digits || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok().filter(|number| *number != 0)
}

/// Reads what the script about the sessions printed: the clock of the host
/// in the first line, then one line for each pane on Mimir's tmux server,
/// `name|created|first process`. `None` if the answer is no such answer
/// (not UTF-8, the first line no time). A line without exactly three
/// fields or with a name tmux would not take is left out; a time or a
/// process number that is not one leaves only that value out. Of a
/// session only its first line counts, and at most [`MAX_SESSIONS`]
/// sessions are read.
pub(crate) fn parse_session_details(answer: &[u8]) -> Option<SessionDetails> {
    let text = std::str::from_utf8(answer).ok()?;
    let mut lines = text.lines();
    let now = number(lines.next()?.trim_end_matches('\r'), MAX_TIME_DIGITS)?;
    let mut sessions: Vec<SessionDetail> = Vec::new();
    for line in lines {
        let fields: Vec<&str> = line.split('|').collect();
        let [name, created, first] = fields.as_slice() else {
            continue;
        };
        if check_session(name).is_err() || sessions.iter().any(|known| known.name == *name) {
            continue;
        }
        if sessions.len() == MAX_SESSIONS {
            break;
        }
        sessions.push(SessionDetail {
            name: (*name).to_owned(),
            created: number(created, MAX_TIME_DIGITS),
            first: number(first, MAX_PROCESS_DIGITS).and_then(|first| u32::try_from(first).ok()),
        });
    }
    Some(SessionDetails {
        now: Some(now),
        sessions,
    })
}

/// How long a session made at `created` has been there at `now`, both by
/// the clock of the host. A time in the future or too far back is none.
fn age(now: Option<u64>, created: Option<u64>) -> Option<u64> {
    now?.checked_sub(created?)
        .filter(|age| *age <= MAX_AGE_SECONDS)
}

/// The sessions of this profile on the host, sorted by their names, with
/// what runs in each and since when, as far as the host can say. A host
/// that cannot say more is listed by the names of its sessions; one that
/// cannot be reached has none.
pub(crate) async fn describe(host: &dyn Host, profile: &str) -> Vec<SessionOnHost> {
    describe_those(host, &|name: &str| host_sessions::belongs(profile, name)).await
}

/// The sessions on Mimir's own tmux server of this machine that are of
/// Mimir's making and that no pane shows (`shown` names those a pane
/// shows), described as those of a host are: the same strict reading, the
/// same program, the same age, by the clock of this machine. For the
/// sidebar alone ([`mimir_proto::Request::DescribeSessionsWithoutPane`]).
pub(crate) async fn describe_here(
    host: &dyn Host,
    shown: &HashSet<String>,
) -> Vec<SessionOnHost> {
    describe_those(host, &|name: &str| {
        pane_session_number(name).is_some() && !shown.contains(name)
    })
    .await
}

/// The sessions on the host that `takes` takes, sorted by their names,
/// with what runs in each and since when, as far as the host can say.
async fn describe_those(
    host: &dyn Host,
    takes: &(dyn Fn(&str) -> bool + Sync),
) -> Vec<SessionOnHost> {
    let details = match host.session_details().await {
        Ok(details) => details,
        Err(_) => {
            let mut names: Vec<String> = host
                .sessions()
                .await
                .into_iter()
                .filter(|name| takes(name))
                .collect();
            names.sort();
            names.dedup();
            return names
                .into_iter()
                .map(|session| SessionOnHost {
                    session,
                    program: None,
                    age_seconds: None,
                })
                .collect();
        }
    };
    let ours: Vec<SessionDetail> = details
        .sessions
        .into_iter()
        .filter(|detail| takes(&detail.name))
        .collect();
    // The processes only where there is a first process to look under.
    let processes = if ours.iter().any(|detail| detail.first.is_some()) {
        host.processes()
            .await
            .ok()
            .map(|listing| parse_ps(&listing))
    } else {
        None
    };
    let mut described: Vec<SessionOnHost> = ours
        .into_iter()
        .map(|detail| {
            let program = detail
                .first
                .zip(processes.as_deref())
                .and_then(|(first, processes)| foreground(processes, first))
                .and_then(|front| program_name(&front.command));
            SessionOnHost {
                program,
                age_seconds: age(details.now, detail.created),
                session: detail.name,
            }
        })
        .collect();
    described.sort_by(|a, b| a.session.cmp(&b.session));
    described
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Answer, Capabilities, HostError, Session, SessionSpec};

    const PROFILE: &str = "0123456789abcdef0123456789abcdef";
    const MINE: &str = "mimir-01234567-0123456789ab";
    const ALSO_MINE: &str = "mimir-01234567-feedfeedfeed";

    #[test]
    fn the_answer_of_the_host_is_read_line_by_line() {
        let answer = format!("1700003600\n{MINE}|1700000000|4711\n{ALSO_MINE}|1700003000|4800\n");

        let details = parse_session_details(answer.as_bytes()).expect("an answer");

        assert_eq!(details.now, Some(1_700_003_600));
        assert_eq!(
            details.sessions,
            [
                SessionDetail {
                    name: MINE.to_owned(),
                    created: Some(1_700_000_000),
                    first: Some(4711),
                },
                SessionDetail {
                    name: ALSO_MINE.to_owned(),
                    created: Some(1_700_003_000),
                    first: Some(4800),
                },
            ]
        );
    }

    #[test]
    fn an_answer_that_is_none_is_not_read() {
        for wrong in [
            &b""[..],
            b"\n",
            b"soon\nmimir-01234567-0123456789ab|1|2\n",
            b"-5\n",
            b"0\n",
            b"1234567890123\n",
            b"17000\xff\n",
        ] {
            assert_eq!(parse_session_details(wrong), None, "{wrong:?}");
        }
        // Nothing but the time: no session.
        assert_eq!(
            parse_session_details(b"1700000000\n"),
            Some(SessionDetails {
                now: Some(1_700_000_000),
                sessions: Vec::new(),
            })
        );
    }

    #[test]
    fn a_line_that_is_not_as_written_is_left_out_and_a_wrong_value_alone() {
        let answer = format!(
            "1700003600\n\
             {MINE}|1700000000|4711|more\n\
             {MINE}|1700000000\n\
             mimir 0123|1700000000|4711\n\
             -t|1700000000|4711\n\
             |1700000000|4711\n\
             {MINE}|yesterday|0\n\
             {MINE}|1700000001|4712\n\
             {ALSO_MINE}|1234567890123|99999999999\n"
        );

        let details = parse_session_details(answer.as_bytes()).expect("an answer");

        // The first line of a session counts, the second is no second
        // session; a value that is none is left out alone.
        assert_eq!(
            details.sessions,
            [
                SessionDetail {
                    name: MINE.to_owned(),
                    created: None,
                    first: None,
                },
                SessionDetail {
                    name: ALSO_MINE.to_owned(),
                    created: None,
                    first: None,
                },
            ]
        );
    }

    #[test]
    fn no_more_sessions_are_read_than_are_kept() {
        let mut answer = String::from("1700003600\n");
        for number in 0..MAX_SESSIONS + 5 {
            answer.push_str(&format!("s{number}|1700000000|{}\n", number + 1));
        }

        let details = parse_session_details(answer.as_bytes()).expect("an answer");

        assert_eq!(details.sessions.len(), MAX_SESSIONS);
    }

    #[test]
    fn an_age_comes_from_the_clock_of_the_host_and_is_none_where_it_cannot_be() {
        assert_eq!(age(Some(1_700_003_600), Some(1_700_000_000)), Some(3_600));
        assert_eq!(age(Some(1_700_000_000), Some(1_700_000_000)), Some(0));
        // Made in the future of the host.
        assert_eq!(age(Some(1_700_000_000), Some(1_700_000_001)), None);
        // Older than a session can be.
        assert_eq!(age(Some(MAX_AGE_SECONDS + 10), Some(1)), None);
        assert_eq!(age(None, Some(1)), None);
        assert_eq!(age(Some(1), None), None);
    }

    /// A host that answers with what it is given.
    struct Told {
        details: Result<SessionDetails, ()>,
        names: Vec<String>,
        processes: Option<String>,
    }

    impl Host for Told {
        fn name(&self) -> String {
            "told".to_owned()
        }

        fn capabilities(&self) -> Answer<'_, Capabilities> {
            Box::pin(async { Capabilities::default() })
        }

        fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
            Err(HostError::NotSupported("start programs"))
        }

        fn sessions(&self) -> Answer<'_, Vec<String>> {
            Box::pin(async move { self.names.clone() })
        }

        fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
            Box::pin(async { Ok(()) })
        }

        fn session_details(&self) -> Answer<'_, Result<SessionDetails, HostError>> {
            Box::pin(async move {
                self.details
                    .clone()
                    .map_err(|()| HostError::NotSupported("say more about its sessions"))
            })
        }

        fn processes(&self) -> Answer<'_, Result<String, HostError>> {
            Box::pin(async move {
                self.processes
                    .clone()
                    .ok_or(HostError::NotSupported("list its processes"))
            })
        }
    }

    fn detail(name: &str, created: Option<u64>, first: Option<u32>) -> SessionDetail {
        SessionDetail {
            name: name.to_owned(),
            created,
            first,
        }
    }

    #[tokio::test]
    async fn a_session_of_the_profile_is_described_by_its_program_and_its_age() {
        let host = Told {
            details: Ok(SessionDetails {
                now: Some(10_000),
                sessions: vec![
                    detail(ALSO_MINE, Some(9_000), Some(50)),
                    detail(MINE, Some(1_000), Some(40)),
                    // Not the profile's, whatever runs there.
                    detail("mimir-76543210-0123456789ab", Some(1_000), Some(40)),
                    detail("work", Some(1_000), Some(40)),
                ],
            }),
            names: Vec::new(),
            processes: Some(
                "40 1 -bash\n41 40 /usr/bin/node /home/u/.local/bin/claude\n\
                 50 1 sh\n51 50 we;ird\n"
                    .to_owned(),
            ),
        };

        let described = describe(&host, PROFILE).await;

        assert_eq!(
            described,
            [
                SessionOnHost {
                    session: MINE.to_owned(),
                    program: Some("node".to_owned()),
                    age_seconds: Some(9_000),
                },
                // A name that is not plain is no program.
                SessionOnHost {
                    session: ALSO_MINE.to_owned(),
                    program: None,
                    age_seconds: Some(1_000),
                },
            ]
        );
    }

    #[tokio::test]
    async fn a_host_that_cannot_say_more_is_listed_by_the_names_of_its_sessions() {
        let host = Told {
            details: Err(()),
            names: vec![ALSO_MINE.to_owned(), "work".to_owned(), MINE.to_owned()],
            processes: None,
        };

        let described = describe(&host, PROFILE).await;

        let names: Vec<&str> = described.iter().map(|one| one.session.as_str()).collect();
        assert_eq!(names, [MINE, ALSO_MINE]);
        assert!(described
            .iter()
            .all(|one| one.program.is_none() && one.age_seconds.is_none()));
    }

    #[tokio::test]
    async fn without_a_list_of_processes_only_the_age_is_told() {
        let host = Told {
            details: Ok(SessionDetails {
                now: Some(10_000),
                sessions: vec![detail(MINE, Some(4_000), Some(40))],
            }),
            names: Vec::new(),
            processes: None,
        };

        assert_eq!(
            describe(&host, PROFILE).await,
            [SessionOnHost {
                session: MINE.to_owned(),
                program: None,
                age_seconds: Some(6_000),
            }]
        );
    }

    #[tokio::test]
    async fn a_session_of_this_machine_without_a_pane_is_described_as_one_on_a_host() {
        let host = Told {
            details: Ok(SessionDetails {
                now: Some(10_000),
                sessions: vec![
                    detail("pane-3", Some(9_000), Some(50)),
                    detail("pane-1", Some(1_000), Some(40)),
                    // A pane shows it.
                    detail("pane-2", Some(1_000), Some(40)),
                    // Not of Mimir's making, whatever runs there.
                    detail("pane-04", Some(1_000), Some(40)),
                    detail("work", Some(1_000), Some(40)),
                    detail(MINE, Some(1_000), Some(40)),
                    // Made in the future of this machine.
                    detail("pane-5", Some(20_000), Some(60)),
                ],
            }),
            names: Vec::new(),
            processes: Some(
                "40 1 -bash\n41 40 /usr/bin/node /home/u/.local/bin/claude\n\
                 50 1 sh\n51 50 we;ird\n60 1 zsh\n"
                    .to_owned(),
            ),
        };
        let shown = HashSet::from(["pane-2".to_owned()]);

        let described = describe_here(&host, &shown).await;

        assert_eq!(
            described,
            [
                SessionOnHost {
                    session: "pane-1".to_owned(),
                    program: Some("node".to_owned()),
                    age_seconds: Some(9_000),
                },
                // A name that is not plain is no program.
                SessionOnHost {
                    session: "pane-3".to_owned(),
                    program: None,
                    age_seconds: Some(1_000),
                },
                // An age that cannot be is none.
                SessionOnHost {
                    session: "pane-5".to_owned(),
                    program: Some("zsh".to_owned()),
                    age_seconds: None,
                },
            ]
        );
    }

    #[tokio::test]
    async fn this_machine_without_details_lists_its_sessions_by_name_and_only_its_own() {
        let host = Told {
            details: Err(()),
            names: vec![
                "pane-2".to_owned(),
                "work".to_owned(),
                "pane-1".to_owned(),
                "pane-007".to_owned(),
            ],
            processes: None,
        };
        let shown = HashSet::from(["pane-2".to_owned()]);

        let described = describe_here(&host, &shown).await;

        assert_eq!(
            described,
            [SessionOnHost {
                session: "pane-1".to_owned(),
                program: None,
                age_seconds: None,
            }]
        );
    }
}
