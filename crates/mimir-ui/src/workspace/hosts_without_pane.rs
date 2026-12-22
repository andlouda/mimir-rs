//! Hosts whose last pane has gone, with the sessions that run there
//! without one ("Keine verlorenen Sitzungen").
//!
//! The sessions of a host are asked for over the connection that stands
//! ([`Request::DescribeSessionsOnHost`]), on the same events as before: a
//! pane of the host gets its session, a pane of it goes, a session is
//! ended. The core makes no connection for it and asks nobody for a
//! password. When the last pane of a host goes, the host is asked once
//! more; while it answers, its group stays in the sidebar with what runs
//! there and since when.
//!
//! The shared connection ends a while after its last user, as it always
//! did: Mimir does not hold it open for the list. While a host without a
//! pane is listed, the window asks every [`HOSTS_WITHOUT_PANE_EVERY`]
//! whether its connection still stands ([`Request::HostConnected`]); the
//! core asks only the socket of the connection on this machine, which
//! keeps nothing open. Once the connection is gone, so is the group, and
//! the user is told how to see the sessions again: the profile in the
//! sidebar connects. The same round hands the sidebar the ages of the
//! sessions as they are by then.
//!
//! What runs in a session and since when, where it works and whether a
//! client elsewhere is attached to it is for the sidebar alone: no tool of
//! the control interface is told any of it.

use std::time::{Duration, Instant};

use gpui::Context;
use mimir_proto::{Request, Response, SessionOnHost};
use rust_i18n::t;

use super::Workspace;
use crate::sidebar::SessionAbout;

/// How often the window asks whether the connection to a host without a
/// pane still stands, while such a host is listed.
pub const HOSTS_WITHOUT_PANE_EVERY: Duration = Duration::from_secs(20);

/// What a host said of its sessions, and when the window heard it.
pub(super) struct Described {
    pub(super) sessions: Vec<SessionOnHost>,
    pub(super) seen: Instant,
}

impl Workspace {
    /// Whether a pane of this profile is open.
    pub(super) fn profile_has_pane(&self, profile: &str) -> bool {
        self.pane_profiles
            .iter()
            .any(|(pane, id)| id == profile && self.panes.contains_key(pane))
    }

    /// What the sidebar calls the host of a profile: what its panes stand
    /// under, else what the user calls the profile. Empty for a profile
    /// that is gone.
    pub(super) fn host_label(&self, profile: &str) -> String {
        self.pane_profiles
            .iter()
            .filter(|(_, id)| *id == profile)
            .find_map(|(pane, _)| self.pane_hosts.get(pane).cloned())
            .unwrap_or_else(|| self.profile_name(profile))
    }

    /// The profiles whose host has no pane open but sessions without one
    /// listed, in the order of their ids.
    pub(super) fn hosts_without_pane(&self) -> Vec<String> {
        let mut profiles: Vec<String> = self
            .host_sessions
            .keys()
            .filter(|profile| !self.profile_has_pane(profile))
            .filter(|profile| {
                let host = self.host_label(profile);
                !host.is_empty()
                    && self
                        .sessions_without_pane(&host)
                        .iter()
                        .any(|row| row.profile == **profile)
            })
            .cloned()
            .collect();
        profiles.sort();
        profiles
    }

    /// Takes the answer of the core about the sessions of a profile on its
    /// host. Without the connection nothing is known about the host, and
    /// nothing of it is listed.
    pub(super) fn host_described(
        &mut self,
        profile: String,
        response: Response,
        cx: &mut Context<Self>,
    ) {
        match response {
            Response::SessionsOnHostDescribed {
                connected: true,
                sessions,
            } => {
                let names = sessions.iter().map(|one| one.session.clone()).collect();
                self.host_sessions.insert(profile.clone(), names);
                let seen = cx.background_executor().now();
                self.host_details
                    .insert(profile, Described { sessions, seen });
            }
            _ => self.host_connection_gone(&profile),
        }
        self.update_sidebar(cx);
        self.watch_hosts_without_pane(cx);
        cx.notify();
    }

    /// Forgets what a host said of its sessions: its connection is gone.
    /// A host without a pane that had sessions listed says so, and how to
    /// see them again.
    fn host_connection_gone(&mut self, profile: &str) {
        if !self.profile_has_pane(profile) {
            let host = self.host_label(profile);
            let count = self
                .sessions_without_pane(&host)
                .iter()
                .filter(|row| row.profile == profile)
                .count();
            if count > 0 && !host.is_empty() {
                self.note = Some(
                    t!("notice.host_connection_ended", host = host, count = count).into_owned(),
                );
            }
        }
        self.host_sessions.remove(profile);
        self.host_details.remove(profile);
    }

    /// What the sidebar is told of the sessions without a pane: what runs
    /// in each and how old each is at `now`, counted on from the answer of
    /// its host with the clock of the window.
    pub(super) fn session_about(&self, now: Instant) -> Vec<SessionAbout> {
        // The sessions of this machine stand under the empty profile, as
        // their lines in the sidebar do.
        let here = self
            .local_details
            .as_ref()
            .map(|described| (String::new(), described));
        let mut about: Vec<SessionAbout> = self
            .host_details
            .iter()
            .map(|(profile, described)| (profile.clone(), described))
            .chain(here)
            .flat_map(|(profile, described)| {
                let since = now.saturating_duration_since(described.seen);
                described
                    .sessions
                    .iter()
                    .map(|one| {
                        // A directory from the host only as a group of the
                        // sidebar would take it.
                        let directory = one
                            .directory
                            .as_deref()
                            .and_then(super::branch::shown_directory)
                            .map(str::to_owned);
                        (one, directory)
                    })
                    .filter(|(one, directory)| {
                        one.program.is_some()
                            || one.age_seconds.is_some()
                            || directory.is_some()
                            || one.attached
                    })
                    .map(move |(one, directory)| SessionAbout {
                        profile: profile.clone(),
                        session: one.session.clone(),
                        program: one.program.clone(),
                        age: one
                            .age_seconds
                            .map(|seconds| Duration::from_secs(seconds).saturating_add(since)),
                        directory,
                        elsewhere: one.attached,
                    })
            })
            .collect();
        about.sort_by(|a, b| (&a.profile, &a.session).cmp(&(&b.profile, &b.session)));
        about
    }

    /// Hands the sidebar what runs in the sessions without a pane and
    /// since when, as it is now.
    pub(super) fn tell_session_about(&mut self, cx: &mut Context<Self>) {
        let about = self.session_about(cx.background_executor().now());
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_session_about(about, cx));
    }

    /// Whether the round is needed: a host without a pane is listed, or
    /// the age of a session is to be counted on.
    fn hosts_need_watching(&self) -> bool {
        let ages = self
            .host_details
            .values()
            .chain(self.local_details.as_ref())
            .any(|described| {
                described
                    .sessions
                    .iter()
                    .any(|one| one.age_seconds.is_some())
            });
        ages || !self.hosts_without_pane().is_empty()
    }

    /// Starts the round, if it is needed and not running: every
    /// [`HOSTS_WITHOUT_PANE_EVERY`] the ages of the sessions are told
    /// anew, and for every host without a pane the core is asked whether
    /// its connection stands. The round ends when nothing is left for it.
    pub(super) fn watch_hosts_without_pane(&mut self, cx: &mut Context<Self>) {
        if self.hosts_watching || !self.hosts_need_watching() {
            return;
        }
        self.hosts_watching = true;
        self._hosts_watch = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(HOSTS_WITHOUT_PANE_EVERY)
                .await;
            let Ok(asked) = this.update(cx, |this, cx| {
                if !this.hosts_need_watching() {
                    this.hosts_watching = false;
                    return None;
                }
                this.tell_session_about(cx);
                let asked: Vec<_> = this
                    .hosts_without_pane()
                    .into_iter()
                    .map(|profile| {
                        let response = this.client.send(Request::HostConnected {
                            profile: profile.clone(),
                        });
                        (profile, response)
                    })
                    .collect();
                Some(asked)
            }) else {
                break;
            };
            let Some(asked) = asked else {
                break;
            };
            for (profile, response) in asked {
                let response = response.await;
                if this
                    .update(cx, |this, cx| {
                        this.connection_answered(profile, response, cx)
                    })
                    .is_err()
                {
                    return;
                }
            }
        }));
    }

    /// Takes the answer whether the connection to the host of a profile
    /// without a pane stands. Anything but a clear yes counts as no: a
    /// list that cannot be vouched for is not shown.
    fn connection_answered(&mut self, profile: String, response: Response, cx: &mut Context<Self>) {
        // A pane of the host may have come meanwhile: then its panes say
        // what is there.
        if self.profile_has_pane(&profile) || !self.host_sessions.contains_key(&profile) {
            return;
        }
        if matches!(response, Response::HostConnection { connected: true }) {
            return;
        }
        self.host_connection_gone(&profile);
        self.update_sidebar(cx);
        cx.notify();
    }
}
