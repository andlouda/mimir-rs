//! Mimir's own words in a pane whose connection to its host was not made
//! (`docs/SPEC.md`, "SSH und Persistenz", "Wenn die Verbindung nicht
//! zustande kommt").
//!
//! The core says why ([`mimir_proto::Event::PaneUnreached`]) right before
//! the pane ends; the pane stays, and a line between its header and its
//! terminal says what happened and what to do. `ssh`'s own words stay in
//! the terminal below, as they were. Nothing in the line accepts anything:
//! refusing a changed host key is all that happens by itself. Where `ssh`
//! named the fingerprint of the new key, the line leads to the page "Known
//! hosts", which shows the old entry and what can be done
//! (`super::known_hosts`). Nothing of the line goes into the terminal, so a
//! client that reads the pane reads what it read before.

use gpui::{
    div, prelude::*, relative, rgb, App, Context, Div, FontWeight, MouseButton, Stateful, Window,
};
use mimir_proto::ssh::OtherKeysAnswer;
use mimir_proto::{PaneId, Request, Response};
use rust_i18n::t;

use super::Workspace;
use crate::connect_failure::{words, ConnectFailureWords};
use crate::{closing, page, theme};

/// The user's answer to what a pane asked before its login: a new pane logs
/// in with it, or tests the login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoginAnswer {
    /// Which keys the login may offer.
    Keys(OtherKeysAnswer),
    /// Yes to where the profile leads.
    Way,
}

impl LoginAnswer {
    /// What the core is told: `pane` is the one that asked.
    pub(super) fn request(self, pane: PaneId, test: bool) -> Request {
        let (columns, rows) = (super::FIRST_COLUMNS, super::FIRST_ROWS);
        match self {
            LoginAnswer::Keys(answer) => Request::AnswerOtherKeys {
                pane,
                answer,
                test,
                columns,
                rows,
            },
            LoginAnswer::Way => Request::ConnectUnconfirmed {
                pane,
                test,
                columns,
                rows,
            },
        }
    }
}

impl Workspace {
    /// The words for a pane whose connection was not made, in the language
    /// of the interface.
    fn unreached_said(&self, pane: PaneId) -> Option<ConnectFailureWords> {
        let failure = self.unreached.get(&pane)?;
        Some(words(failure, &rust_i18n::locale()))
    }

    /// The lines the pane shows about a connection that was not made, in
    /// order; `None` where it shows none. For tests and the test interface.
    pub fn unreached_words(&self, pane: PaneId) -> Option<Vec<String>> {
        self.unreached_said(pane).map(|said| said.lines())
    }

    /// Whether that line is there: not while the pane asks, and not once
    /// the user closed it.
    pub(super) fn shows_unreached(&self, pane: PaneId, cx: &App) -> bool {
        let asking = self
            .panes
            .get(&pane)
            .is_some_and(|shown| shown.view.read(cx).asks_before_login());
        self.unreached.contains_key(&pane) && !self.unreached_closed.contains(&pane) && !asking
    }

    /// The user closes the line. The pane is as it was: its connection was
    /// not made.
    pub(super) fn close_unreached(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if let Some(words) = self.unreached_words(pane) {
            closing::keep(words.join(" "), cx);
            self.unreached_closed.insert(pane);
            cx.notify();
        }
    }

    /// The line in the pane, if its connection was not made. Not while
    /// the pane asks about its way or about the other keys of the SSH
    /// settings: the question says it all, and the line comes when it was
    /// cancelled.
    pub(super) fn unreached_line(&self, pane: PaneId, cx: &App) -> Option<Stateful<Div>> {
        if !self.shows_unreached(pane, cx) {
            return None;
        }
        let said = self.unreached_said(pane)?;
        let weak = self.weak.clone();
        let selector = format!("pane-unreached-close-{pane}");
        let close = closing::control(selector, move |_, _, cx| {
            let _ = weak.update(cx, |this, cx| this.close_unreached(pane, cx));
        });
        // The fingerprint stands on its own, in the letters of the
        // terminal, so that it can be compared character by character.
        let fingerprint = said.fingerprint.map(|fingerprint| {
            div()
                .debug_selector(move || format!("pane-unreached-fingerprint-{pane}"))
                .font_family(theme::MONO_FONT)
                .child(fingerprint)
        });
        let old_entry = self.leads_to_known_hosts(pane).then(|| {
            let weak = self.weak.clone();
            let look = div()
                .id(("pane-host-key", pane.0 as usize))
                .debug_selector(move || format!("pane-host-key-{pane}"))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    let _ = crate::triggers::unreached_known_hosts();
                    window.prevent_default();
                    cx.stop_propagation();
                    let _ = weak.update(cx, |this, cx| {
                        this.show_known_hosts(Some(pane), window, cx);
                    });
                });
            div().my(theme::m(theme::PAD_SMALL)).flex().child(
                page::button_look(look, page::Tone::Plain, false)
                    .text_color(rgb(theme::TEXT))
                    .child(t!("known_hosts.see_old").into_owned()),
            )
        });
        Some(
            div()
                .id(("pane-unreached", pane.0 as usize))
                .debug_selector(move || format!("pane-unreached-{pane}"))
                .flex_shrink_0()
                // In a small pane the words take at most half of it and
                // scroll, so that ssh's own words stay in view below.
                .max_h(relative(0.5))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_b_1()
                .border_color(rgb(theme::FAILED))
                .bg(rgb(theme::FAILED_SURFACE))
                .text_color(rgb(theme::TEXT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                .child(closing::row(
                    div().font_weight(FontWeight::BOLD).child(said.what),
                    close,
                ))
                .children(said.allowed.map(|allowed| div().child(allowed)))
                .children(fingerprint)
                .child(div().child(said.todo))
                .children(old_entry)
                .child(div().text_color(rgb(theme::TEXT_MUTED)).child(said.below)),
        )
    }

    /// The words of the line that names the key that got in, for tests.
    pub fn logged_in_words(&self, pane: PaneId) -> Option<String> {
        let key = self.logged_in.get(&pane)?;
        let way = crate::connect_failure::accepted_words(key, &rust_i18n::locale());
        Some(t!("other_keys.logged_in", way = way).into_owned())
    }

    /// The user has read which key got in.
    pub(super) fn close_logged_in(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if let Some(words) = self.logged_in_words(pane) {
            closing::keep(words, cx);
        }
        self.logged_in.remove(&pane);
        cx.notify();
    }

    /// The line in a pane whose login with a chosen key went as the user's
    /// SSH settings say: which key got in, until the user has read it.
    pub(super) fn logged_in_line(&self, pane: PaneId) -> Option<Div> {
        let weak = self.weak.clone();
        let words = self.logged_in_words(pane)?;
        let dismiss = div()
            .id("logged-in-dismiss")
            .debug_selector(move || format!("logged-in-dismiss-{pane}"))
            .flex_none()
            .px(theme::m(theme::PAD))
            .border_1()
            .border_color(rgb(theme::LINE))
            .hover(|style| style.bg(rgb(theme::SURFACE_RAISED)))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = crate::triggers::logged_in_dismiss();
                cx.stop_propagation();
                let _ = weak.update(cx, |this, cx| this.close_logged_in(pane, cx));
            })
            .child(t!("other_keys.dismiss").into_owned());
        Some(
            div()
                .debug_selector(move || format!("pane-logged-in-{pane}"))
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme::m(theme::PAD))
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_b_1()
                .border_color(rgb(theme::LINE))
                .bg(rgb(theme::SURFACE_RAISED))
                .text_color(rgb(theme::TEXT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                .child(div().flex_1().min_w_0().child(words))
                .child(dismiss),
        )
    }

    /// The user's answer in a pane to the question about the other keys of
    /// the SSH settings. "Cancel" leaves the pane as it is, with Mimir's
    /// line. Another answer is kept with the profile if the user ticked
    /// "always" (saved, and shown in the profile form), and a new pane of
    /// the same kind logs in that way; the pane that asked goes.
    pub(super) fn answer_other_keys(
        &mut self,
        pane: PaneId,
        answer: Option<OtherKeysAnswer>,
        always: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(answer) = answer else {
            // No pane follows this one: a session that was to be resumed
            // in it is not.
            self.past.end_wish(pane);
            cx.notify();
            return;
        };
        let Some(id) = self.pane_profiles.get(&pane).cloned() else {
            return;
        };
        if always {
            if let Some(profile) = self.profiles.iter().find(|profile| profile.id == id) {
                let mut kept = profile.clone();
                kept.other_keys = Some(answer);
                let saved = self.client.send(Request::SaveProfile {
                    profile: Box::new(kept),
                });
                cx.spawn_in(window, async move |this, cx| {
                    let response = saved.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Response::Error { message, .. } = response {
                            this.notice = Some(t!("notice.failed", reason = message).into_owned());
                        }
                        this.load_profiles(window, cx);
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        self.log_in_answered(id, pane, LoginAnswer::Keys(answer), window, cx);
    }

    /// The user's answer in a pane to the question where its profile, whose
    /// seal does not count, leads. "Cancel" leaves the pane as it is, with
    /// Mimir's line; a yes opens a new pane of the same kind that connects
    /// there.
    pub(super) fn answer_way(
        &mut self,
        pane: PaneId,
        connect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !connect {
            // No pane follows this one: a session that was to be resumed
            // in it is not.
            self.past.end_wish(pane);
        }
        let id = self.pane_profiles.get(&pane).cloned();
        match id.filter(|_| connect) {
            Some(id) => self.log_in_answered(id, pane, LoginAnswer::Way, window, cx),
            None => cx.notify(),
        }
    }

    /// A new pane of the kind that asked, with this answer.
    fn log_in_answered(
        &mut self,
        id: String,
        pane: PaneId,
        answer: LoginAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.login_tests.remove(&pane) || self.connection_tests.remove(&pane).is_some() {
            self.test_answered(id, Some((pane, answer)), window, cx);
        } else {
            self.connect_answered(id, None, Some((pane, answer)), window, cx);
        }
        // The pane that asked ran nothing: it goes.
        self.close_for_user(pane, cx);
        cx.notify();
    }
}
