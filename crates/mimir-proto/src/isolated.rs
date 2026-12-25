//! What the core tells the window of the panes that ran isolated
//! (`Request::IsolatedPanes`; `docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", "Was das Fenster davon liest").
//!
//! The entries are the core's: nobody else reads them from the disk. The
//! window gets them for the section "Isolierte Panes" of the page of the
//! sessions, and the times each machine had an isolated pane, for the
//! offer to resume an earlier session isolated. Nothing out of a pane is
//! in any of it. No tool of the control interface leads here.
//!
//! **All of them or none.** Where the entries are not known as a whole
//! (one does not read, the place cannot be used, entries were let go),
//! the answer is [`IsolatedPanesTold::Unknown`], never the part that did
//! read: whoever decides by them must not take "not listed" for "was not
//! isolated".

use serde::{Deserialize, Serialize};

use crate::IsolatedHow;

/// The port `ssh` takes where a profile names none.
const SSH_PORT: u16 = 22;

/// How an isolation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationEnded {
    /// The user lifted it.
    Lifted,
    /// The pane went while it stood.
    Gone,
}

/// One time a pane ran isolated, as it is written. Exactly these fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolatedPaneInfo {
    /// The id of the entry in the store: 32 characters of 0-9 and a-f.
    pub id: String,
    /// The number of the pane.
    pub pane: u64,
    /// The session it was held in, as the entry names it (a name of
    /// Mimir's own making, or the digest of another); `None` for a pane
    /// without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_in: Option<String>,
    /// The id of the profile of its host; `None` for this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Since when, in milliseconds since the Unix epoch.
    pub since_ms: u64,
    /// When the isolation of the pane ended; `None` while it stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// How it ended; `None` while it stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<IsolationEnded>,
    /// When the user lifted it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifted_ms: Option<u64>,
    /// How it came.
    pub how: IsolatedHow,
    /// When Mimir learned that the session is over: it ended the session
    /// itself and tmux said that it is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_over_ms: Option<u64>,
}

/// A machine: where a login leads. Two profiles that lead to the same
/// account are one machine, and so is this machine whether a pane runs on
/// it directly or through a profile that points back to it. One host
/// reached under two names is two machines: that cannot be told here.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case", deny_unknown_fields)]
pub enum Machine {
    /// This machine, as the user who runs Mimir.
    Here {},
    /// The account a profile logs in to.
    Host {
        /// In small letters, without a dot at its end.
        host: String,
        /// Empty where the profile names none.
        user: String,
        port: u16,
    },
}

impl Machine {
    /// The machine a login leads to. It is this machine if the host is
    /// `localhost`, a loopback address or this machine's own name
    /// (`own_name`), and the user is the one who runs Mimir (`own_user`,
    /// where that is known) or none is named: as far as that can be told
    /// without asking a name service. A port of 0 is the one `ssh` takes.
    pub fn of_login(
        host: &str,
        user: &str,
        port: u16,
        own_name: &str,
        own_user: Option<&str>,
    ) -> Self {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        let own = own_name.trim().trim_end_matches('.').to_ascii_lowercase();
        let loops_back = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]")
            || (!own.is_empty() && host == own);
        let same_user = user.is_empty() || own_user.is_some_and(|me| me == user);
        if loops_back && same_user {
            return Machine::Here {};
        }
        Machine::Host {
            host,
            user: user.to_owned(),
            port: if port == 0 { SSH_PORT } else { port },
        }
    }
}

/// One time span in which a pane was isolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolationInterval {
    pub since_ms: u64,
    /// `None`: still isolated, or nobody knows that it ended. Only a lift
    /// ends an isolation; a pane that went while it was isolated ended it
    /// only if it was held in no session, or once Mimir learned that its
    /// session is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
}

/// The times one machine had an isolated pane, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineIsolation {
    pub machine: Machine,
    pub intervals: Vec<IsolationInterval>,
}

/// Why the entries are not known as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolatedUnknown {
    /// The core has no place for data in this run.
    NoPlace,
    /// It has one, and it cannot be used.
    PlaceUnusable,
    /// Entries do not read, or cannot be listed.
    Unread,
    /// Entries were let go: what was before the ones that are left is not
    /// known any more.
    LetGo,
}

/// What the core tells of the panes that ran isolated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "known", rename_all = "snake_case", deny_unknown_fields)]
pub enum IsolatedPanesTold {
    /// Not as a whole, and so not at all.
    No { why: IsolatedUnknown },
    /// Every entry, oldest first, and the times of the machines.
    Yes {
        entries: Vec<IsolatedPaneInfo>,
        /// The times of each machine a profile that reads leads to, and of
        /// this machine.
        machines: Vec<MachineIsolation>,
        /// The times of panes whose profile is gone or does not read:
        /// nobody can say which machine that was, so they count for
        /// every machine, also one that is not in `machines`.
        everywhere: Vec<IsolationInterval>,
    },
}

impl IsolatedPanesTold {
    /// The times panes of this machine were isolated, with those that
    /// count for every machine; `None` where the entries are not known.
    pub fn intervals_on(&self, machine: &Machine) -> Option<Vec<IsolationInterval>> {
        let IsolatedPanesTold::Yes {
            machines,
            everywhere,
            ..
        } = self
        else {
            return None;
        };
        let mut intervals: Vec<IsolationInterval> = machines
            .iter()
            .filter(|one| one.machine == *machine)
            .flat_map(|one| one.intervals.iter().copied())
            .chain(everywhere.iter().copied())
            .collect();
        intervals.sort_by_key(|interval| interval.since_ms);
        Some(intervals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if a machine is the profile's host and user as they are
    /// written: `Example.com.` would be another machine than `example.com`,
    /// and this machine reached through a profile another one than itself.
    #[test]
    fn a_machine_is_where_a_login_leads() {
        let me = Some("t3");
        for host in [
            "localhost",
            "127.0.0.1",
            "::1",
            "[::1]",
            "mimir-pi",
            "Mimir-Pi.",
        ] {
            assert_eq!(
                Machine::of_login(host, "", 22, "mimir-pi", me),
                Machine::Here {}
            );
            assert_eq!(
                Machine::of_login(host, "t3", 0, "mimir-pi", me),
                Machine::Here {}
            );
            // Another user on this machine is another one to be.
            assert!(matches!(
                Machine::of_login(host, "root", 22, "mimir-pi", me),
                Machine::Host { .. }
            ));
        }
        let build = Machine::Host {
            host: "build.example".to_owned(),
            user: "t3".to_owned(),
            port: 22,
        };
        assert_eq!(
            Machine::of_login("Build.Example.", "t3", 0, "mimir-pi", me),
            build
        );
        assert_eq!(
            Machine::of_login("build.example", "t3", 22, "mimir-pi", me),
            build
        );
        // Another port is another login.
        assert_ne!(
            Machine::of_login("build.example", "t3", 2222, "mimir-pi", me),
            build
        );
        // Who runs Mimir is not known: a named user is not taken for it.
        assert!(matches!(
            Machine::of_login("localhost", "t3", 22, "mimir-pi", None),
            Machine::Host { .. }
        ));
    }

    /// Fails if the times of a pane whose profile is gone are left out for
    /// a machine, or if "not known" reads as "none".
    #[test]
    fn what_cannot_be_placed_counts_for_every_machine() {
        let span = |since_ms| IsolationInterval {
            since_ms,
            until_ms: Some(since_ms + 1),
        };
        let told = IsolatedPanesTold::Yes {
            entries: Vec::new(),
            machines: vec![MachineIsolation {
                machine: Machine::Here {},
                intervals: vec![span(30)],
            }],
            everywhere: vec![span(10)],
        };
        assert_eq!(
            told.intervals_on(&Machine::Here {}),
            Some(vec![span(10), span(30)])
        );
        let other = Machine::of_login("build.example", "t3", 22, "mimir-pi", None);
        assert_eq!(told.intervals_on(&other), Some(vec![span(10)]));
        let unknown = IsolatedPanesTold::No {
            why: IsolatedUnknown::Unread,
        };
        assert_eq!(unknown.intervals_on(&Machine::Here {}), None);
    }
}
