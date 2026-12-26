//! "Test connection" of an SSH profile (`docs/SPEC.md`, "Verbindung
//! testen").
//!
//! The core opens a pane on the host in which only the login runs
//! (`Request::TestSshProfile`). The pane is shown like any pane on a host:
//! what `ssh` asks (a host key, a password, a passphrase, the touch of a
//! hardware key) is asked and answered there, by the user, never by
//! Mimir. A login that is done ends the pane with code 0: it closes, and
//! the window says that the test passed. A login that failed leaves the
//! pane with the words of `ssh` and Mimir's own line, as any pane whose
//! connection was not made; the window says the first sentence of that
//! line. If a connection of the profile stands already the core opens
//! nothing, and the window says so.
//!
//! After a profile was switched to a key of Mimir's, a bar offers the
//! test.

use gpui::{div, prelude::*, Context, Div, MouseButton, Window};
use mimir_proto::ssh::{AcceptedKey, OtherKeysAnswer};
use mimir_proto::{Exit, PaneId, Request, Response};
use rust_i18n::t;

use super::ssh_keys::{bar, bar_button};
use super::unreached::LoginAnswer;
use super::{Workspace, FIRST_COLUMNS, FIRST_ROWS};
use crate::theme;
use crate::triggers;

impl Workspace {
    /// Asks the core to test the login of this profile in a pane.
    pub(super) fn test_connection(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.test_answered(id, None, window, cx);
    }

    /// The same, where `answered` is the user's answer in the pane of a
    /// test to what it asked before the login (its way, other keys of the
    /// SSH settings): the new test logs in that way.
    pub(super) fn test_answered(
        &mut self,
        id: String,
        answered: Option<(PaneId, LoginAnswer)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.profiles.iter().find(|profile| profile.id == id) else {
            return;
        };
        // One pane for one wish, as for a connect.
        if !self.connecting.insert(id.clone()) {
            return;
        }
        let label = profile.label();
        // How it logs in, as it is saved now: what the core tests.
        let way = match answered {
            // As the settings say: which key got in is said when the core
            // knows it (`connection_test_logged_in`).
            Some((_, LoginAnswer::Keys(OtherKeysAnswer::AsConfigured))) => {
                t!("other_keys.accepted_not_known").into_owned()
            }
            _ => crate::connect_failure::tested_way(
                profile,
                &self.ssh_key_list,
                &rust_i18n::locale(),
            ),
        };
        // A pane of a server begins isolated, as every pane of a server.
        let server = profile.is_server();
        if server {
            self.server_on_its_way();
        }
        let page = self.ssh_page().cloned();
        if let Some(page) = &page {
            page.update(cx, |page, cx| page.set_connecting(&id, true, cx));
        }
        let response = self.client.send(match answered {
            Some((pane, answer)) => answer.request(pane, true),
            None => Request::TestSshProfile {
                profile: id.clone(),
                columns: FIRST_COLUMNS,
                rows: FIRST_ROWS,
            },
        });
        self.awaited += 1;
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.awaited = this.awaited.saturating_sub(1);
                this.connecting.remove(&id);
                if let Some(page) = &page {
                    page.update(cx, |page, cx| page.set_connecting(&id, false, cx));
                }
                if let Response::PaneOpened { pane } = &response {
                    this.pane_answered(*pane, server, cx);
                }
                if server {
                    this.server_arrived(cx);
                }
                match response {
                    Response::PaneOpened { pane } => {
                        this.connection_tests
                            .insert(pane, (label.clone(), way.clone()));
                        this.pane_hosts.insert(pane, label.clone());
                        this.note_pane_profile(pane, id.clone(), cx);
                        // Nothing runs on the host: no session, and the
                        // pane says none.
                        this.no_session.insert(pane);
                        this.note = Some(t!("ssh_test.running", profile = label).into_owned());
                        // The pane may be there already, announced by the
                        // core's event before this answer was read.
                        if this.panes.contains_key(&pane) {
                            this.activate_later(pane, window, cx);
                        } else if !this.secret_page_open() {
                            this.ssh_shown = false;
                        }
                        this.update_sidebar(cx);
                    }
                    Response::ConnectionStands {} => {
                        this.note = Some(t!("ssh_test.stands", profile = label).into_owned());
                    }
                    Response::Error { code, message } => {
                        let reason = crate::refusal::reason(code, &message);
                        this.notice =
                            Some(t!("ssh_test.not_started", reason = reason).into_owned());
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A pane has ended: if it tested a login, the window says how the
    /// test went. Called before the pane is closed or kept.
    pub(super) fn connection_test_ended(&mut self, pane: PaneId, exit: Exit) {
        let Some((label, way)) = self.connection_tests.remove(&pane) else {
            return;
        };
        if exit == Exit::Code(0) {
            let passed = t!("ssh_test.passed", profile = label, way = way).into_owned();
            // The host is reached only through every jump host: each of them
            // has passed with it.
            self.note = Some(match self.route_of(pane) {
                Some(route) => {
                    let hops = t!("ssh_test.passed_hops", way = route);
                    format!("{passed} {hops}")
                }
                None => passed,
            });
            return;
        }
        // A test that asks about the other keys of the SSH settings has
        // not failed: it waits for the answer in its pane.
        if matches!(
            self.unreached.get(&pane),
            Some(mimir_proto::ssh::ConnectFailure::OtherKeys { .. })
        ) {
            self.note = Some(t!("other_keys.test_waits", profile = label).into_owned());
            return;
        }
        // Nor has one that asks where its profile leads.
        if matches!(
            self.unreached.get(&pane),
            Some(mimir_proto::ssh::ConnectFailure::UnconfirmedWay { .. })
        ) {
            self.note = Some(t!("unconfirmed_way.test_waits", profile = label).into_owned());
            return;
        }
        let what = self
            .unreached
            .get(&pane)
            .map(|failure| crate::connect_failure::words(failure, &rust_i18n::locale()).what);
        self.notice = Some(match what {
            Some(what) => t!("ssh_test.failed", profile = label, what = what).into_owned(),
            None => t!("ssh_test.failed_unsaid", profile = label).into_owned(),
        });
    }

    /// Which key got in, for a test whose login went as the user's SSH
    /// settings say: the test that passes says that key.
    pub(super) fn connection_test_logged_in(&mut self, pane: PaneId, key: &AcceptedKey) {
        if let Some((_, way)) = self.connection_tests.get_mut(&pane) {
            *way = crate::connect_failure::accepted_words(key, &rust_i18n::locale());
        }
    }

    /// Whether a pane tests a login; for tests.
    pub fn tests_connection(&self, pane: PaneId) -> bool {
        self.connection_tests.contains_key(&pane)
    }

    /// The profile a test is offered for, by its id; for tests.
    pub fn connection_test_offered(&self) -> Option<&str> {
        self.test_offer.as_deref()
    }

    /// The bar that offers the test after a profile was switched to a key
    /// of Mimir's, while it is offered for a profile that is there.
    pub(super) fn connection_test_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let id = self.test_offer.clone()?;
        let profile = self.profiles.iter().find(|profile| profile.id == id)?;
        let test = bar_button(
            "connection-test-offer-test".into(),
            t!("ssh.test").into_owned(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                let _ = triggers::connection_test_offer(true);
                this.test_offer = None;
                this.test_connection(id.clone(), window, cx);
                cx.notify();
            }),
        );
        let close = bar_button(
            "connection-test-offer-close".into(),
            t!("ssh_keys.close").into_owned(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                let _ = triggers::connection_test_offer(false);
                this.test_offer = None;
                cx.notify();
            }),
        );
        Some(
            bar()
                .debug_selector(|| "connection-test-offer".into())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .gap(theme::m(theme::PAD_SMALL))
                        .child(t!("ssh_test.offer", profile = profile.label()).into_owned()),
                )
                .child(test)
                .child(close),
        )
    }
}
