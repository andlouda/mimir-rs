//! What tmux itself lists of the sessions on Mimir's own server, for
//! whoever has to know that the list is **whole** (`docs/SPEC.md`,
//! "Isolation: was über ein Terminal hinaus gilt"; findings IK3-1, IK3-5
//! and IK3-8 of the third review).
//!
//! The list for the overview (`Host::session_details`,
//! `sessions_on_host::parse_session_details`) leaves out a line it does
//! not read and goes on: right for a list that is shown, wrong for one
//! that decides whether a session a pane ran isolated in is still there.
//! This one is all or nothing: a line that does not read, a name tmux
//! would not take from Mimir, or more sessions than Mimir reads make the
//! whole list [`Listed::Partial`], and a partial list never says "there is
//! no such session".
//!
//! It also carries what tells a session from every other one, whatever it
//! is called: when it was made and the id tmux gave it. A session keeps
//! both when it is renamed (`tmux rename-session`); the id is never given
//! twice by one server. Both are from tmux's manual, not from a run: see
//! the limits in the specification.
//!
//! The answer is data from tmux, on a host from the host: only names tmux
//! itself would take from Mimir and numbers are read, and nothing of it is
//! written anywhere but the two numbers of a session a pane was isolated
//! in.

use crate::host::SessionDetails;
use crate::sessions_on_host::MAX_SESSIONS;
use crate::tmux::check_session;

/// What tmux prints for each pane on the server: the name of its session,
/// when the session was made, the first process of the pane, the id of the
/// session. No field a program in a pane chooses. The same words stand in
/// the script for a host (`ssh.rs`, `SESSIONS_LISTED`).
pub(crate) const LINE_FORMAT: &str = "#{session_name}|#{session_created}|#{pane_pid}|#{session_id}";

/// The most digits of a time in seconds since 1970.
const MAX_TIME_DIGITS: usize = 12;
/// The most digits of a process number or of the number in a session id.
const MAX_NUMBER_DIGITS: usize = 10;

/// One session of a list tmux gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedSession {
    /// Its name, one tmux takes from Mimir.
    pub name: String,
    /// When it was made, by the clock of its machine, in seconds since
    /// 1970; `None` where tmux did not say it as a number.
    pub created: Option<u64>,
    /// The number in the id tmux gave it (`$3` is 3); `None` where tmux
    /// did not say it, or the host has no way to.
    pub id: Option<u64>,
    /// The first process of each of its panes; `None` where tmux did not say
    /// every one of them. A program in a session can open more panes there.
    pub processes: Option<Vec<u32>>,
}

/// What came of asking tmux for its sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listed {
    /// tmux ran, ended with status 0, and every line of what it printed
    /// was read: these are its sessions, all of them, each once.
    Whole(Vec<ListedSession>),
    /// tmux gave a list, and Mimir did not read all of it: a line that is
    /// none of the form, a name tmux would not take from Mimir, more
    /// sessions than Mimir reads. Never "there is no such session".
    Partial,
    /// tmux ran and said, in its own words, that no server runs at its
    /// socket: nothing listens there, and no session lives there. The one
    /// "no" that is evidence.
    NoServer,
    /// tmux ran and said that its socket is not there. No session can be
    /// entered through it; but a server goes on without the file of its
    /// socket, so this never says that a session is over.
    NoSocket,
    /// tmux ran and said no for another reason, or for one Mimir does not
    /// know (a server of another version, no permission): it says nothing
    /// about any session.
    Refused,
    /// Mimir finds no program `tmux` on this machine, **and** no socket of its
    /// server lies where tmux would have put it: a server goes on when the
    /// program is moved away, or is not on the path of this run. For every
    /// question about a session that is known the same as no answer; but where
    /// no entry names one, nobody can be in one either
    /// (`core/peer_inside.rs`). Only this machine says it.
    NotInstalled,
}

/// What tmux's "no" means, by the words it wrote (finding N3 of the review
/// of 27 December 2026: every "no" counted as "no server runs"). Only one
/// line that is exactly of the form counts; tmux writes these words in
/// English whatever the language of the machine is.
pub(crate) fn refusal(said: &[u8]) -> Listed {
    let Ok(said) = std::str::from_utf8(said) else {
        return Listed::Refused;
    };
    let mut lines = said.lines();
    let (Some(line), None) = (lines.next(), lines.next()) else {
        return Listed::Refused;
    };
    let line = line.trim_end_matches('\r');
    if line.starts_with("no server running on ") {
        Listed::NoServer
    } else if line.starts_with("error connecting to ")
        && line.ends_with(" (No such file or directory)")
    {
        Listed::NoSocket
    } else {
        Listed::Refused
    }
}

/// A number of at most `digits` ASCII digits; 0 is one.
fn number(text: &str, digits: usize) -> Option<u64> {
    if text.is_empty() || text.len() > digits || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok()
}

/// Reads what tmux printed for [`LINE_FORMAT`]. `None` where it is no text
/// at all. There is one line for each pane of a session: its first says what
/// the session is, and all of them which processes run in it.
pub(crate) fn parse(printed: &[u8]) -> Option<Listed> {
    let text = std::str::from_utf8(printed).ok()?;
    let mut sessions: Vec<ListedSession> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        let fields: Vec<&str> = line.split('|').collect();
        let [name, created, first, id] = fields.as_slice() else {
            return Some(Listed::Partial);
        };
        if check_session(name).is_err() {
            return Some(Listed::Partial);
        }
        let process = number(first, MAX_NUMBER_DIGITS)
            .filter(|process| *process != 0)
            .and_then(|process| u32::try_from(process).ok());
        if let Some(known) = sessions.iter_mut().find(|known| known.name == *name) {
            known.processes = known.processes.take().zip(process).map(|(mut all, one)| {
                all.push(one);
                all
            });
            continue;
        }
        if sessions.len() == MAX_SESSIONS {
            return Some(Listed::Partial);
        }
        sessions.push(ListedSession {
            name: (*name).to_owned(),
            // A time of 0 is none.
            created: number(created, MAX_TIME_DIGITS).filter(|made| *made != 0),
            id: id
                .strip_prefix('$')
                .and_then(|digits| number(digits, MAX_NUMBER_DIGITS)),
            processes: process.map(|process| vec![process]),
        });
    }
    Some(Listed::Whole(sessions))
}

impl Listed {
    /// The same out of the list for the overview, for a host that has no
    /// stricter way to ask ([`crate::host::Host::sessions_listed`]): the
    /// ids are not known, and a list that reached the most sessions Mimir
    /// reads is not whole.
    pub fn of_details(details: SessionDetails) -> Self {
        if details.now.is_none() {
            return Listed::Refused;
        }
        if details.sessions.len() >= MAX_SESSIONS {
            return Listed::Partial;
        }
        Listed::Whole(
            details
                .sessions
                .into_iter()
                .map(|one| ListedSession {
                    name: one.name,
                    created: one.created,
                    id: None,
                    // Of the first pane alone: whether there are more is
                    // not in that list.
                    processes: None,
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::SessionDetail;

    fn whole(printed: &str) -> Vec<ListedSession> {
        match parse(printed.as_bytes()) {
            Some(Listed::Whole(sessions)) => sessions,
            other => panic!("no whole list: {other:?}"),
        }
    }

    /// Fails if a field is read from the wrong place, or if the id is
    /// taken with its `$`.
    #[test]
    fn a_list_is_read_line_by_line_with_what_tells_a_session_from_another() {
        let sessions = whole("pane-1|1700000000|4711|$0\npane-2|1700000000|4800|$12\n");
        assert_eq!(
            sessions,
            [
                ListedSession {
                    name: "pane-1".to_owned(),
                    created: Some(1_700_000_000),
                    id: Some(0),
                    processes: Some(vec![4711]),
                },
                ListedSession {
                    name: "pane-2".to_owned(),
                    created: Some(1_700_000_000),
                    id: Some(12),
                    processes: Some(vec![4800]),
                },
            ]
        );
        // A session with two panes is one session, with the processes of both
        // (fails if a second pane is passed over), and one that does not read
        // leaves all of them unknown.
        let sessions = whole("pane-1|1700000000|4711|$0\npane-1|1700000000|4712|$0\n");
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].processes, Some(vec![4711, 4712]));
        let sessions = whole("pane-1|1700000000|4711|$0\npane-1|1700000000|0|$0\n");
        assert_eq!(sessions[0].processes, None);
        // No session at all is a whole list.
        assert!(whole("").is_empty());
        // A value that is no number leaves only that value out.
        let sessions = whole("pane-1|soon|none|3\n");
        assert_eq!(
            (
                sessions[0].created,
                sessions[0].processes.clone(),
                sessions[0].id
            ),
            (None, None, None)
        );
    }

    /// Fails if a line that does not read is passed over and the rest
    /// still counts as the whole list (finding IK3-8: in `parse`, `continue`
    /// instead of `return Some(Listed::Partial)`).
    #[test]
    fn a_line_that_does_not_read_makes_the_whole_list_partial() {
        for printed in [
            // A name with the sign that parts the fields.
            "pane-1|1|2|$0\nodd|name|1700000000|5|$1\n",
            // A name tmux would not take from Mimir.
            "pane-1|1|2|$0\nodd name|1700000000|5|$1\n",
            // Too few fields.
            "pane-1|1700000000|4711\n",
            // An empty line.
            "pane-1|1|2|$0\n\npane-2|1|2|$1\n",
        ] {
            assert_eq!(
                parse(printed.as_bytes()),
                Some(Listed::Partial),
                "{printed:?}"
            );
        }
        // What is no text is no list.
        assert_eq!(parse(b"pane-1|1|2|$0\n\xff\n"), None);
    }

    /// Fails if the last session Mimir reads is taken for the last there
    /// is.
    #[test]
    fn more_sessions_than_are_read_are_a_partial_list() {
        let line = |number: usize| format!("pane-{number}|1700000000|{}|${number}\n", number + 1);
        let full: String = (0..MAX_SESSIONS).map(line).collect();
        assert_eq!(whole(&full).len(), MAX_SESSIONS);
        let more: String = (0..=MAX_SESSIONS).map(line).collect();
        assert_eq!(parse(more.as_bytes()), Some(Listed::Partial));
    }

    /// Finding N3. Fails if a "no" of tmux that is not its word for "no
    /// server runs" counts as that (`refusal` answering `NoServer` for
    /// anything else), above all the one for a socket that is not there.
    #[test]
    fn only_tmuxs_own_word_says_that_no_server_runs() {
        assert_eq!(
            refusal(b"no server running on /tmp/tmux-1000/mimir\n"),
            Listed::NoServer
        );
        assert_eq!(
            refusal(b"error connecting to /tmp/tmux-1000/mimir (No such file or directory)\n"),
            Listed::NoSocket
        );
        let others: [&[u8]; 8] = [
            b"",
            b"protocol version mismatch (client 8, server 7)\n",
            b"error connecting to /tmp/tmux-1000/mimir (Permission denied)\n",
            b"server exited unexpectedly\n",
            b"lost server\n",
            b"open terminal failed: no server running on /x\n",
            b"no server running on /x\nlost server\n",
            b"no server running on \xff\n",
        ];
        for said in others {
            assert_eq!(refusal(said), Listed::Refused, "{said:?}");
        }
    }

    /// Fails if "tmux said no" is taken for an empty list, or a list for
    /// the overview that reached its bound for a whole one.
    #[test]
    fn the_list_for_the_overview_is_whole_only_where_it_can_be() {
        assert_eq!(
            Listed::of_details(SessionDetails::default()),
            Listed::Refused
        );
        let detail = |number: usize| SessionDetail {
            name: format!("pane-{number}"),
            created: Some(1_700_000_000),
            first: None,
            attached: None,
        };
        let some = SessionDetails {
            now: Some(1_700_000_001),
            sessions: vec![detail(1)],
        };
        assert_eq!(
            Listed::of_details(some),
            Listed::Whole(vec![ListedSession {
                name: "pane-1".to_owned(),
                created: Some(1_700_000_000),
                id: None,
                processes: None,
            }])
        );
        let full = SessionDetails {
            now: Some(1_700_000_001),
            sessions: (0..MAX_SESSIONS).map(detail).collect(),
        };
        assert_eq!(Listed::of_details(full), Listed::Partial);
    }
}
