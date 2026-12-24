//! The offer to install tmux on a host that keeps no session although the
//! profile of a pane asks for one.
//!
//! When such a pane says that it has no session, the window asks the core
//! what it can offer ([`Request::TmuxOffer`]) and shows the answer in a
//! bar at the bottom of the window: which host, and the exact command the
//! core would type into the pane. The command and the button "Install"
//! beside it are the confirmation; nothing runs without that click. The
//! yes holds for that pane and that one time: the bar goes, nothing is
//! remembered, and the core asks the host again before it types anything
//! ([`Request::InstallTmux`]). "Go on without tmux" closes the bar and
//! sends nothing. "Copy the command" puts it on the clipboard: the core
//! types it only where the host can tell that the shell of the pane waits
//! at its prompt (for a pane without a session, by the mark in the
//! environment of its shell), and copying is the way where it cannot.
//!
//! Where the core knows no command (no package manager it knows, neither
//! root nor `sudo`, or a tmux that is only too old), the bar says to
//! install tmux 3.2 or newer as root and offers nothing to run.
//!
//! There is no tool of the control interface for this: an AI client must
//! not be able to run a command as root on a host.

use mimir_proto::{PaneId, Request, Response, TmuxLack, TmuxOffer};
use rust_i18n::t;

use std::cell::Cell;

use gpui::{div, prelude::*, rgb, ClipboardItem, Context, Div, MouseButton, Window};

use super::Workspace;
use crate::answer_rest::{Standing, ANSWER_REST};
use crate::theme;

/// An offer the window shows for a pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ShownOffer {
    pub(super) pane: PaneId,
    /// The name of the host, in the words the sidebar uses for it.
    pub(super) host: String,
    pub(super) offer: TmuxOffer,
    /// Since when it is in view. It comes by itself: "Install" counts only
    /// once it has stood ([`crate::answer_rest`]).
    standing: Cell<Standing>,
}

impl ShownOffer {
    /// The offer is in view. Whether "Install" counts now, and whether this
    /// was the first time.
    fn seen(&self, cx: &Context<Workspace>) -> (bool, bool) {
        let now = cx.background_executor().now();
        let mut standing = self.standing.get();
        let first = standing.seen(now);
        self.standing.set(standing);
        (standing.takes_yes(now), first)
    }
}

impl Workspace {
    /// Asks the core what it can offer for the host of a pane that keeps
    /// no session although its profile asks for one. Asked once per pane.
    pub(super) fn ask_tmux_offer(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if self.tmux_offers.iter().any(|shown| shown.pane == pane) {
            return;
        }
        let response = self.client.send(Request::TmuxOffer { pane });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                // Only an offer is shown; anything else leaves what the
                // window says already about the host.
                let Response::TmuxOffer { offer: Some(offer) } = response else {
                    return;
                };
                if this.tmux_offers.iter().any(|shown| shown.pane == pane) {
                    return;
                }
                let host = this.pane_hosts.get(&pane).cloned().unwrap_or_default();
                this.tmux_offers.push(ShownOffer {
                    pane,
                    host,
                    offer,
                    standing: Cell::default(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// The offer that is shown: the oldest one whose pane is still there.
    fn shown_offer(&self) -> Option<&ShownOffer> {
        self.tmux_offers
            .iter()
            .find(|shown| self.panes.contains_key(&shown.pane))
    }

    /// The text of an offer, with the host. The command stands below it on
    /// its own.
    fn offer_text(shown: &ShownOffer) -> String {
        let host = shown.host.as_str();
        match (&shown.offer.kind, &shown.offer.command) {
            (TmuxLack::Missing, Some(_)) => t!("tmux_offer.missing", host = host).into_owned(),
            (TmuxLack::Missing, None) => t!("tmux_offer.missing_no_way", host = host).into_owned(),
            (TmuxLack::TooOld, _) => t!("tmux_offer.too_old", host = host).into_owned(),
        }
    }

    /// "Go on without tmux": the offer goes, and nothing is sent.
    pub(super) fn decline_tmux_offer(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = self.shown_offer().map(|shown| shown.pane) else {
            return;
        };
        self.tmux_offers.retain(|shown| shown.pane != pane);
        cx.notify();
    }

    /// "Install": the user's yes to this offer, this one time. The core
    /// types the command into the pane; what it says is said here.
    pub(super) fn accept_tmux_offer(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = self.shown_offer().cloned() else {
            return;
        };
        // A click that was meant for what stood here before. The user is at
        // this window now, whatever the desktop says of it.
        let counts = self.shown_offer().is_some_and(|shown| shown.seen(cx).0);
        if !counts {
            return;
        }
        self.tmux_offers.retain(|other| other.pane != shown.pane);
        if shown.offer.command.is_none() {
            cx.notify();
            return;
        }
        // The core types the command into the pane: input like any other,
        // and a pane that does not take it says so where the user looks
        // (finding C8 of the review of 24 December 2026).
        let number = self.next_input_number();
        let response = self.client.send(Request::InstallTmux { pane: shown.pane });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                this.input_answered(shown.pane, number, &response, cx);
                let host = shown.host.as_str();
                match response {
                    Response::Error { message, .. } => {
                        this.notice = Some(
                            t!("tmux_offer.failed", host = host, reason = message).into_owned(),
                        );
                    }
                    _ => {
                        this.note = Some(t!("tmux_offer.typed", host = host).into_owned());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Copy the command": the command goes to the clipboard, for the user
    /// to paste into the pane themselves. Mimir types it only where it can
    /// tell that the shell of the pane waits at its prompt, which a host
    /// cannot where the mark of the shell is found twice or not at all
    /// (docs/BLOCKED.md, "tmux fehlt"). The offer stays until the user goes
    /// on without tmux.
    pub(super) fn copy_tmux_command(&mut self, cx: &mut Context<Self>) {
        let Some(command) = self
            .shown_offer()
            .and_then(|shown| shown.offer.command.clone())
        else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(command));
        self.note = Some(t!("tmux_offer.copied").into_owned());
        cx.notify();
    }

    /// The bar with the offer that is shown, if there is one.
    pub(super) fn tmux_offer_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let shown = self.shown_offer()?;
        if window.is_window_active() && shown.seen(cx).1 {
            // Drawn anew once "Install" counts: until then it is pale.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ANSWER_REST).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        let counts = shown
            .standing
            .get()
            .takes_yes(cx.background_executor().now());
        let text = Self::offer_text(shown);
        let button = |name: &'static str, label: String| {
            div()
                .id(name)
                .debug_selector(move || name.into())
                .flex_none()
                .px(theme::m(theme::PAD))
                .border_1()
                .border_color(rgb(theme::LINE))
                .text_color(rgb(theme::TEXT))
                .hover(|style| style.bg(rgb(theme::SURFACE_RAISED)))
                .child(label)
        };
        let decline = button("tmux-offer-decline", t!("tmux_offer.decline").into_owned())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.decline_tmux_offer(cx)),
            );
        let install = shown.offer.command.as_ref().map(|_| {
            button("tmux-offer-install", t!("tmux_offer.install").into_owned())
                .when(!counts, |button| button.opacity(0.5))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.accept_tmux_offer(cx)),
                )
        });
        let copy = shown.offer.command.as_ref().map(|_| {
            button("tmux-offer-copy", t!("tmux_offer.copy").into_owned()).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.copy_tmux_command(cx)),
            )
        });
        // The command stands on its own, in the letters of the terminal,
        // exactly as it will be typed.
        let command = shown.offer.command.clone().map(|command| {
            div()
                .debug_selector(|| "tmux-offer-command".into())
                .font_family(theme::MONO_FONT)
                .child(command)
        });
        Some(
            div()
                .debug_selector(|| "tmux-offer".into())
                .flex_shrink_0()
                .flex()
                .items_start()
                .gap(theme::m(theme::PAD))
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_t_1()
                .border_color(rgb(theme::LINE))
                .bg(rgb(theme::SURFACE_RAISED))
                .text_color(rgb(theme::TEXT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(text)
                        .children(command),
                )
                .child(decline)
                .children(copy)
                .children(install),
        )
    }

    /// The offer the window shows right now: the pane, the host and the
    /// command. For tests and the test interface.
    pub fn tmux_offer(&self) -> Option<(PaneId, String, Option<String>)> {
        self.shown_offer()
            .map(|shown| (shown.pane, shown.host.clone(), shown.offer.command.clone()))
    }
}
