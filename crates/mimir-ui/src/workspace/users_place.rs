//! The one rule for everything an AI client has the window do
//! (`docs/SPEC.md`, "Ein Client nimmt dem Nutzer nie die Tastatur").
//!
//! No call of a client moves the keyboard, closes or changes the page the
//! user has open, or makes another pane the user's own (the active one,
//! which the user's keys for a pane act on). Every ask of the gate passes
//! [`Workspace::for_client`], and that is where the rule is kept:
//!
//! - While a call is carried out, [`Workspace::keyboard_stays_for_client`]
//!   makes `Workspace::activate` do nothing. `activate` is the one way a
//!   pane gets the keyboard from the window's own code, and the one that
//!   closes a page for a pane: a tool, also one that is added later, has no
//!   other.
//! - After the call the keyboard is where it was. Where a tool moved it all
//!   the same it is put back. Where the client took away what held it (the
//!   pane was minimised, covered by another pane's zoom or by a page, the
//!   panel or the sidebar was put away), it goes to nobody: the window
//!   itself keeps it, what the user types reaches no program, and a line at
//!   the bottom says so. A client never chooses who types next.
//! - What comes later for a call (a new pane the core announces, a pane
//!   that closes) is told apart from the user's own by what the call left
//!   here ([`ClientsHand`]), and held to the same rule.
//!
//! A pane a client wants the user to look at is marked instead: a tag in
//! its header and in the sidebar and a line at the bottom of the window.
//! The user gives it the keyboard with a click or a key of their own, and
//! the mark goes with that.

use std::collections::HashSet;

use gpui::{Context, FocusHandle, Focusable, Window};
use mimir_core::access::{Carried, Refusal};
use mimir_proto::control::{Change, RefusalCode};
use mimir_proto::{PaneId, Request, Response};
use rust_i18n::t;

use super::access::{refusal, Answer};
use super::Workspace;
use crate::tags::{Tag, TagLook};

/// What the calls of clients left in the window for what comes later.
#[derive(Default)]
pub(super) struct ClientsHand {
    /// How many calls of clients are being carried out right now; more than
    /// zero only inside [`Workspace::for_client`].
    acting: u32,
    /// The pane a client pointed at last, until the user gives a pane the
    /// keyboard themselves.
    pointed: Option<PaneId>,
    /// How many panes clients asked for whose answer has not come.
    coming: usize,
    /// Panes the core announced while a client's pane was on its way, and
    /// whose request has not been answered: nobody knows yet whose they
    /// are, so they did not get the keyboard.
    held_back: HashSet<PaneId>,
    /// Panes the core has answered a client's request with and has not
    /// announced yet.
    asked: HashSet<PaneId>,
    /// Panes a client had closed or detached, until they are gone.
    leaving: HashSet<PaneId>,
    /// Panes the user closes or lets go, until they are gone: only such a
    /// pane hands the keyboard to a neighbour.
    closing_by_user: HashSet<PaneId>,
}

/// How a pane went (`Workspace::remove_pane`).
#[derive(Debug, Clone, Copy)]
pub(super) struct Went {
    /// The user closed it or let it go, with a key, a button or an answer
    /// in the pane.
    by_user: bool,
    /// A client had it closed or detached.
    pub(super) by_client: bool,
    /// The keyboard was inside it when it went.
    had_keyboard: bool,
}

/// What of the window holds the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seat {
    Pane(PaneId),
    AgentPanel,
    Inbox,
    Sidebar,
    /// A page, a field, the window itself, or nothing.
    Elsewhere,
}

/// Where the user's keyboard was before a call of a client.
pub(super) struct UsersPlace {
    focused: Option<FocusHandle>,
    seat: Seat,
}

impl Workspace {
    /// Carries out something a client asked for, under the one rule: see
    /// the description of this module. Everything the gate asks of the
    /// window passes here (`Workspace::handle_ask`).
    pub(super) fn for_client(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
    ) {
        let before = self.users_place(window, cx);
        self.clients_hand.acting += 1;
        act(self, window, cx);
        self.clients_hand.acting = self.clients_hand.acting.saturating_sub(1);
        self.keep_users_place(before, window, cx);
    }

    /// Whether `activate` is to leave everything as it is: a call of a
    /// client is being carried out. Otherwise the user chose this pane, and
    /// what clients left about it is settled: no mark points anywhere any
    /// more, and the pane is nobody's to hold back.
    pub(super) fn keyboard_stays_for_client(&mut self, pane: PaneId) -> bool {
        if self.clients_hand.acting > 0 {
            return true;
        }
        self.clients_hand.pointed = None;
        self.clients_hand.held_back.remove(&pane);
        self.clients_hand.leaving.remove(&pane);
        false
    }

    fn users_place(&self, window: &Window, cx: &Context<Self>) -> UsersPlace {
        let in_pane = self
            .panes
            .iter()
            .find(|(_, pane)| pane.view.focus_handle(cx).contains_focused(window, cx))
            .map(|(id, _)| *id);
        let seat = if let Some(pane) = in_pane {
            Seat::Pane(pane)
        } else if self
            .agent_panel
            .focus_handle(cx)
            .contains_focused(window, cx)
        {
            Seat::AgentPanel
        } else if self.inbox.focus_handle(cx).contains_focused(window, cx) {
            Seat::Inbox
        } else if self.sidebar.focus_handle(cx).contains_focused(window, cx) {
            Seat::Sidebar
        } else {
            Seat::Elsewhere
        };
        UsersPlace {
            focused: window.focused(cx),
            seat,
        }
    }

    /// Whether what held the keyboard is still shown.
    fn seat_is_shown(&self, seat: Seat) -> bool {
        match seat {
            Seat::Pane(pane) => {
                self.panes.contains_key(&pane)
                    && self.tree.contains(pane)
                    && self.zoomed.is_none_or(|zoomed| zoomed == pane)
                    && !self.page_open()
            }
            Seat::AgentPanel => self.agent_shown && !self.inbox_shown && !self.page_open(),
            Seat::Inbox => self.agent_shown && self.inbox_shown && !self.page_open(),
            Seat::Sidebar => self.sidebar_shown,
            Seat::Elsewhere => true,
        }
    }

    /// After a call of a client: the keyboard is where it was, or with
    /// nobody if the client took that away.
    fn keep_users_place(
        &mut self,
        before: UsersPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = window.focused(cx);
        match before.focused {
            Some(handle) if self.seat_is_shown(before.seat) => {
                if now.as_ref() != Some(&handle) {
                    handle.focus(window, cx);
                }
            }
            Some(_) => {
                self.keyboard_to_nobody(window, cx);
            }
            // Nothing had the keyboard: nothing gets it through a client.
            None => {
                if now.is_some() {
                    window.blur(cx);
                }
            }
        }
    }

    /// The window itself takes the keyboard: what the user types reaches no
    /// program, the keys of the window work, and the user is told.
    pub(super) fn keyboard_to_nobody(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            self.focus_handle.focus(window, cx);
        }
        // Behind what the call itself said, in the one line there is.
        let nowhere = t!("notice.ai_keyboard_nowhere").into_owned();
        self.note = Some(match self.note.take() {
            Some(said) if said != nowhere => format!("{said} {nowhere}"),
            _ => nowhere,
        });
        cx.notify();
    }

    /// Marks a pane for the user in the place of giving it the keyboard:
    /// `focus_pane`, `restore_pane`, `zoom_pane`, `show_agent_panel` and
    /// every pane a client opened. A pane behind another one's zoom comes
    /// into view; the keyboard and the active pane stay the user's.
    pub(super) fn point_out(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        if self.zoomed.is_some_and(|zoomed| zoomed != pane) && self.tree.contains(pane) {
            self.zoomed = None;
            self.drag = None;
        }
        self.clients_hand.pointed = Some(pane);
        self.update_sidebar(cx);
        cx.notify();
    }

    /// The pane a client pointed at last, if the user has not chosen a pane
    /// since.
    pub fn pointed_pane(&self) -> Option<PaneId> {
        self.clients_hand
            .pointed
            .filter(|pane| self.panes.contains_key(pane))
    }

    /// The mark of the pane a client points at.
    pub(super) fn pointed_tag(&self, pane: PaneId) -> Option<Tag> {
        (self.pointed_pane() == Some(pane)).then(|| Tag {
            text: t!("tag.ai_points").into_owned(),
            look: TagLook::Waits,
        })
    }

    /// The line at the bottom of the window for a call that arranged the
    /// window and has no words of its own: the user sees that a client did
    /// it. Nothing where nothing changed.
    pub(super) fn say_arranged(&mut self, change: &Change) {
        if !matches!(change, Change::Nothing {}) {
            self.note = Some(t!("notice.ai_arranged").into_owned());
        }
    }

    /// The same for a call that may have been refused.
    pub(super) fn say_arranged_if(&mut self, answer: &Result<Change, Refusal>) {
        if let Ok(change) = answer {
            self.say_arranged(change);
        }
    }

    /// A client asked the core for a pane.
    pub(super) fn client_pane_coming(&mut self) {
        self.clients_hand.coming += 1;
    }

    /// The request of a client for a pane was answered with no pane.
    pub(super) fn client_pane_failed(&mut self) {
        self.clients_hand.coming = self.clients_hand.coming.saturating_sub(1);
    }

    /// The core answered a client's request with this pane: it is marked,
    /// and never gets the keyboard for having come.
    pub(super) fn client_pane_opened(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        self.client_pane_failed();
        self.clients_hand.held_back.remove(&pane);
        if self.panes.contains_key(&pane) {
            self.point_out(pane, cx);
        } else {
            self.clients_hand.asked.insert(pane);
        }
    }

    /// The core answered a request of the user's with this pane. If it was
    /// held back because nobody knew whose it was, it gets the keyboard
    /// now, as it would have when it came.
    pub(super) fn users_pane_opened(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.clients_hand.held_back.remove(&pane) && self.panes.contains_key(&pane) {
            self.activate_later(pane, window, cx);
        }
    }

    /// The core announced a pane (`Workspace::add_pane`). The user's own
    /// gets the keyboard; one a client asked for, or one that may be a
    /// client's because a client's is on its way and this one's request is
    /// not answered, does not.
    pub(super) fn new_pane_arrived(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.clients_hand.asked.remove(&pane) {
            self.point_out(pane, cx);
        } else if self.clients_hand.coming > 0 && !self.answered.contains(&pane) {
            self.clients_hand.held_back.insert(pane);
            self.update_sidebar(cx);
            cx.notify();
        } else {
            self.activate_later(pane, window, cx);
        }
    }

    /// A client has this pane closed or detached (`close_pane` with the
    /// user's yes, `detach_pane`): when it goes, no neighbour gets the
    /// keyboard for it.
    pub(super) fn leaves_for_client(&mut self, pane: PaneId) {
        self.clients_hand.leaving.insert(pane);
        self.clients_hand.closing_by_user.remove(&pane);
    }

    /// The user closes this pane or lets it go, by an action of their own:
    /// the one case in which a pane that goes hands the keyboard on.
    pub(super) fn user_closes(&mut self, pane: PaneId) {
        self.clients_hand.closing_by_user.insert(pane);
        self.clients_hand.leaving.remove(&pane);
    }

    /// Asks the core to close a pane for the user. If it does not close it,
    /// the pane is not one the user closed: ending later, by itself, it
    /// hands no keyboard on.
    pub(super) fn close_for_user(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        self.user_closes(pane);
        let response = self.client.send(Request::ClosePane { pane });
        cx.spawn(async move |this, cx| {
            if let Response::Error { .. } = response.await {
                let _ = this.update(cx, |this, _| this.stays_after_all(pane));
            }
        })
        .detach();
    }

    /// Whether a page is open whose fields take secrets: the page Vault.
    /// While it is, nothing but an action of the user at that moment moves
    /// the keyboard or closes the page, whatever the cause.
    pub(super) fn secret_page_open(&self) -> bool {
        self.vault.is_some()
    }

    /// Gives a pane the keyboard for something that is not the user's
    /// action of this moment: a pane the core announced, an answer that
    /// came, an arrangement that was put back. Never while the page Vault
    /// is open: the pane is there when the user leaves the page.
    pub(super) fn activate_later(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.secret_page_open() {
            self.update_sidebar(cx);
            cx.notify();
            return;
        }
        self.activate(pane, window, cx);
    }

    /// A pane is about to go (`Workspace::remove_pane`, before anything of
    /// it is dropped): how it goes, and nothing is kept about it.
    pub(super) fn pane_goes(&mut self, pane: PaneId, window: &Window, cx: &Context<Self>) -> Went {
        let had_keyboard = self
            .panes
            .get(&pane)
            .is_some_and(|held| held.view.focus_handle(cx).contains_focused(window, cx));
        Went {
            by_user: self.clients_hand.closing_by_user.remove(&pane),
            by_client: self.gone_for_client(pane),
            had_keyboard,
        }
    }

    /// The active pane went: who is the user's pane now, and where the
    /// keyboard is (`docs/SPEC.md`, "Ein Pane, das von selbst endet").
    ///
    /// Only a pane the user closed hands the keyboard to its neighbour
    /// `next`, as it always did. A pane that ended by itself (its program
    /// exited, its connection dropped, a client's command ended it) or
    /// that a client had closed hands no keyboard on and closes no page:
    /// if the keyboard was inside it, it goes to nobody. The program in a
    /// pane chooses when its pane ends, and whoever arranged the panes
    /// chose the neighbour.
    pub(super) fn hand_on_after(
        &mut self,
        went: Went,
        next: Option<PaneId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !went.by_user {
            // A pane a client had closed leaves no pane the user's. One
            // that ended by itself leaves its neighbour the active pane,
            // which the panel is for and the user's Escape leads to; the
            // keyboard it does not get.
            if !went.by_client {
                self.active = next;
            }
            if went.had_keyboard {
                if !self.focus_handle.is_focused(window) {
                    self.focus_handle.focus(window, cx);
                }
                // Beside what is said about the pane that went, not over
                // it.
                if self.note.is_none() && self.notice.is_none() {
                    self.note = Some(t!("notice.pane_went_keyboard_nowhere").into_owned());
                }
            }
            self.ask_agent(cx);
            return;
        }
        // The agent panel or the sidebar keeps the keyboard if it has it:
        // the pane that went did not. The pane that takes its place is the
        // active one, and the panel is for it now. So does the page Vault.
        let keyboard_stays = self.agent_has_keyboard(window, cx)
            || self.sidebar.focus_handle(cx).contains_focused(window, cx)
            || self.secret_page_open();
        match next {
            Some(next) if keyboard_stays => {
                self.active = Some(next);
                self.ask_agent(cx);
            }
            Some(next) => self.activate(next, window, cx),
            // Only minimised panes are left: the keys that bring one back
            // still have to work.
            None if keyboard_stays || self.page_open() => self.ask_agent(cx),
            None => self.focus_handle.focus(window, cx),
        }
    }

    /// `Tool::ClosePane`, with the user's yes: asks the core to close the
    /// pane and answers the gate. The pane is marked as one a client had
    /// closed for as long as that is true: if the core does not close it,
    /// the mark goes, so that the user's own close of it later is the
    /// user's.
    pub(super) fn close_for_client(
        &mut self,
        pane: PaneId,
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leaves_for_client(pane);
        let response = self.client.send_for_client(Request::ClosePane { pane });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, _| {
                let answer = match response {
                    Response::Done => Ok(Carried::Changed(Change::Closed { pane: pane.0 })),
                    _ => {
                        this.stays_after_all(pane);
                        Err(refusal(
                            RefusalCode::Busy,
                            "The pane did not take it: its program has ended or does not read.",
                        ))
                    }
                };
                let _ = reply.send(answer);
            });
        })
        .detach();
    }

    /// The pane did not go after all: nobody has it closed any more, neither
    /// a client nor the user (finding M1 of the review of 26 December 2026:
    /// the user's mark stayed, and the pane that ended by itself hours later
    /// handed the keyboard to its neighbour).
    pub(super) fn stays_after_all(&mut self, pane: PaneId) {
        self.clients_hand.leaving.remove(&pane);
        self.clients_hand.closing_by_user.remove(&pane);
    }

    /// A pane is gone (`Workspace::remove_pane`): nothing is kept about it.
    /// `true` if a client had it closed or detached.
    pub(super) fn gone_for_client(&mut self, pane: PaneId) -> bool {
        self.clients_hand.held_back.remove(&pane);
        self.clients_hand.asked.remove(&pane);
        if self.clients_hand.pointed == Some(pane) {
            self.clients_hand.pointed = None;
        }
        self.clients_hand.leaving.remove(&pane)
    }
}
