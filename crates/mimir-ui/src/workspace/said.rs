//! Everything the window says at its bottom edge, as opposed to what it
//! asks: the kinds of it, the order, the one bar they are drawn with, and
//! how each is closed (`docs/SPEC.md`, "Jede Meldung lässt sich schließen").
//!
//! Closing a message hides it for this run and changes nothing it stands
//! for: what holds while the data directory does not open reads
//! `data_unusable`, and that a core has failed reads `core_failed`, never
//! whether the user still looks at the words.

use gpui::{div, prelude::*, relative, rgb, Context, Div, MouseButton, Stateful, Window};

use super::Workspace;
use crate::closing::{self, CloseMessage};
use crate::theme;

const FAILURE_BACKGROUND: u32 = theme::FAILED_SURFACE;

/// The kinds of what the window says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageKind {
    /// The data directory does not open. It has a place of its own before
    /// all others, and none of them hides it (finding SO-16).
    DataUnusable,
    /// The core has failed, for good.
    CoreFailed,
    /// The core takes no turn, or the watch over the vault cannot run.
    CoreStalled,
    /// Something went wrong.
    Failure,
    /// What the start has to say, each on its own.
    Start,
    /// Something the user is told that is no failure.
    Note,
    /// The box of a pane names no sender any more, each pane on its own. No
    /// failure of Mimir's: a program in the box brings it about.
    BoxSenders,
    /// What holds for the whole run, each on its own.
    Standing,
}

impl MessageKind {
    /// Every kind, in the order they are read. Below [`MessageKind::DataUnusable`]
    /// there is one place, and the first kind with something to say has it.
    pub const ALL: [MessageKind; 8] = [
        MessageKind::DataUnusable,
        MessageKind::CoreFailed,
        MessageKind::CoreStalled,
        MessageKind::Failure,
        MessageKind::Start,
        MessageKind::Note,
        MessageKind::BoxSenders,
        MessageKind::Standing,
    ];

    fn name(self) -> &'static str {
        match self {
            MessageKind::DataUnusable => "data-unusable",
            MessageKind::CoreFailed => "core-failed",
            MessageKind::CoreStalled => "core-stalled",
            MessageKind::Failure => "failure",
            MessageKind::Start => "start",
            MessageKind::Note => "note",
            MessageKind::BoxSenders => "box-senders",
            MessageKind::Standing => "standing",
        }
    }

    /// The selector of the bar of the `nth` message of this kind.
    pub fn bar_selector(self, nth: usize) -> String {
        match (self, nth) {
            (MessageKind::DataUnusable, _) => "unusable-data-notice".to_owned(),
            (_, 0) => "notice".to_owned(),
            (_, nth) => format!("notice-{nth}"),
        }
    }

    /// The selector of its close control.
    pub fn close_selector(self, nth: usize) -> String {
        format!("notice-close-{}-{nth}", self.name())
    }

    /// Whether a click on the words closes it as well. Not for what the user
    /// should not lose to a stray click.
    fn closes_anywhere(self) -> bool {
        matches!(self, MessageKind::Failure | MessageKind::Note)
    }

    /// Whether it is said in the colour of a failure. Everything else is said
    /// on chrome that is picked out.
    fn is_failure(self) -> bool {
        !matches!(self, MessageKind::Note | MessageKind::BoxSenders)
    }
}

impl Workspace {
    /// What there is to say of a kind and was not closed.
    fn said_of(&self, kind: MessageKind) -> Vec<&str> {
        let one = match kind {
            MessageKind::DataUnusable => &self.data_unusable,
            MessageKind::CoreFailed => &self.core_failed,
            MessageKind::CoreStalled => &self.core_stalled,
            MessageKind::Failure => &self.notice,
            MessageKind::Note => &self.note,
            MessageKind::Start => return self.start_notices.iter().map(String::as_str).collect(),
            MessageKind::Standing => return self.standing.iter().map(String::as_str).collect(),
            MessageKind::BoxSenders => {
                let said = self.box_senders.iter();
                return said.map(|(_, words)| words.as_str()).collect();
            }
        };
        if self.said_closed.contains(&kind) {
            return Vec::new();
        }
        one.as_deref().into_iter().collect()
    }

    /// The kind that has the place below the bar of the data directory.
    fn said_in_line(&self) -> Option<MessageKind> {
        MessageKind::ALL
            .into_iter()
            .filter(|kind| *kind != MessageKind::DataUnusable)
            .find(|kind| !self.said_of(*kind).is_empty())
    }

    /// Every message the window shows now, from the top.
    pub fn said(&self) -> Vec<(MessageKind, String)> {
        [Some(MessageKind::DataUnusable), self.said_in_line()]
            .into_iter()
            .flatten()
            .flat_map(|kind| {
                self.said_of(kind)
                    .into_iter()
                    .map(move |words| (kind, words.to_owned()))
            })
            .collect()
    }

    /// What the window says at its bottom edge: what went wrong last, or,
    /// if nothing did, what else there is to say. That the core has failed
    /// stands before all of it, and what is said about the data directory
    /// has a bar of its own ([`Workspace::unusable_data_notice`]).
    pub fn notice(&self) -> Option<&str> {
        self.said_of(self.said_in_line()?).into_iter().next()
    }

    /// Whether what the window says is about something that went wrong.
    /// What stands for the whole run is said in that colour too.
    pub fn notice_is_failure(&self) -> bool {
        self.said_in_line().is_some_and(MessageKind::is_failure)
    }

    /// Tells the user about something that went wrong.
    pub fn show_notice(&mut self, notice: String, cx: &mut Context<Self>) {
        self.notice = Some(notice);
        cx.notify();
    }

    /// Tells the user why a yes came to nothing, or could only come to nothing.
    /// `is_the_log`: because the log takes no entry.
    pub fn say_void(&mut self, why: String, is_the_log: bool, cx: &mut Context<Self>) {
        self.void_said = Some(why.clone());
        self.void_is_the_log = is_the_log;
        self.show_notice(why, cx);
    }

    /// Tells the user that lines of a log could not be written. Where the window
    /// has just said why a yes came to nothing that stays: the line about it is
    /// the one that is missing, and "what Mimir did holds all the same" would be
    /// wrong of it. Where the log was the reason its words say all of this.
    pub fn say_unwritten(&mut self, said: String, cx: &mut Context<Self>) {
        let void = self.void_said.as_ref();
        let Some(void) = void.filter(|void| self.notice.as_ref() == Some(*void)) else {
            return self.show_notice(said, cx);
        };
        if !self.void_is_the_log {
            self.show_notice(format!("{void} {said}"), cx);
        }
    }

    /// What was said about the last yes is over: another question is asked, or
    /// what was in the way is gone. It would stand beside a yes that counted.
    pub(super) fn take_back_void(&mut self) {
        if self
            .void_said
            .take()
            .is_some_and(|said| self.notice.as_ref() == Some(&said))
        {
            self.notice = None;
        }
    }

    /// What the start has to say, each with a bar of its own.
    pub fn set_start_notices(&mut self, notices: Vec<String>, cx: &mut Context<Self>) {
        self.start_notices = notices;
        cx.notify();
    }

    /// Says these for the whole run: they show whenever the window has
    /// nothing else to say, and come back when that is closed. One the user
    /// closed stays closed; the same place with other words shows.
    pub fn set_standing_notices(&mut self, notices: Vec<String>, cx: &mut Context<Self>) {
        self.standing = notices
            .into_iter()
            .filter(|notice| !self.standing_closed.contains(notice))
            .collect();
        cx.notify();
    }

    /// Something of this kind happened anew: it is said, whatever was closed
    /// before.
    pub(super) fn say_again(&mut self, kind: MessageKind) {
        self.said_closed.remove(&kind);
    }

    /// The user closes one message. Nothing happens if it is not what the
    /// window says any more: a click was meant for what stood there.
    fn close_said(&mut self, kind: MessageKind, words: &str, cx: &mut Context<Self>) {
        if !self.said_of(kind).contains(&words) {
            return;
        }
        match kind {
            MessageKind::DataUnusable | MessageKind::CoreFailed | MessageKind::CoreStalled => {
                self.said_closed.insert(kind);
            }
            MessageKind::Failure => self.notice = None,
            MessageKind::Note => self.note = None,
            MessageKind::Start => take_first(&mut self.start_notices, words),
            // The core says it once for a pane, so it does not come back.
            MessageKind::BoxSenders => self.box_senders.retain(|(_, said)| said != words),
            MessageKind::Standing => {
                take_first(&mut self.standing, words);
                self.standing_closed.insert(words.to_owned());
            }
        }
        closing::keep(words.to_owned(), cx);
        cx.notify();
    }

    /// Closes what [`Workspace::notice`] says. What is said about the data
    /// directory stays: its own control and the key close that.
    pub fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        let first = self.said_in_line().zip(self.notice().map(str::to_owned));
        if let Some((kind, words)) = first {
            self.close_said(kind, &words, cx);
        }
    }

    /// The key: closes the message shown first. Without one it says "no" or
    /// "later" to the first bar that asks or offers something, never to the
    /// question of an AI client; without such a bar it closes what the
    /// active pane says about itself.
    pub(super) fn close_message(
        &mut self,
        _: &CloseMessage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((kind, words)) = self.said().into_iter().next() {
            self.close_said(kind, &words, cx);
        } else if !self.leave_first_bar(window, cx) {
            self.close_pane_message(cx);
        }
    }

    /// "No" or "later" to the bar that stands first, in the order the window
    /// draws them. `false` if none stands. A question of the bar of questions
    /// is hidden, which answers nothing; the two bars beside it go before it:
    /// while one of them stands, the keys that answer the question rest.
    fn leave_first_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.lift_asked().is_some() {
            self.drop_lift(cx);
        } else if self.preset_question().is_some() {
            self.drop_preset_question(cx);
        } else if self.hide_front_question(window, cx) {
        } else if self.tmux_offer().is_some() {
            self.decline_tmux_offer(cx);
        } else if self.keygen_retry.is_some() {
            self.keygen_retry = None;
        } else if self.key_picker.is_some() {
            self.close_key_picker(cx);
        } else if self.test_offer.is_some() {
            self.test_offer = None;
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// Closes the message that lies on top in the active pane.
    fn close_pane_message(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = self.active else {
            return;
        };
        if self.shows_held_input(pane) {
            self.close_held_input(pane, cx);
        } else if self.restarted_words(pane).is_some() {
            self.close_restarted(pane, cx);
        } else if self.shows_unreached(pane, cx) {
            self.close_unreached(pane, cx);
        } else if self.logged_in_words(pane).is_some() {
            self.close_logged_in(pane, cx);
        } else if self.agent_forward_shown(pane) {
            self.close_agent_forward(pane, cx);
        }
    }

    /// The bars with what the window says. They take at most half of the
    /// window and scroll beyond that, so that each can be closed.
    pub(super) fn said_bars(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let said = self.said();
        if said.is_empty() {
            return None;
        }
        let mut bars = Vec::with_capacity(said.len());
        for (index, (kind, words)) in said.iter().enumerate() {
            let nth = said[..index]
                .iter()
                .filter(|(other, _)| other == kind)
                .count();
            bars.push(Self::message_bar(*kind, nth, words, cx));
        }
        Some(
            div()
                .id("said")
                .flex_shrink_0()
                .max_h(relative(0.5))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(bars),
        )
    }

    /// The one bar for a message: its words, and the control that closes it.
    fn message_bar(kind: MessageKind, nth: usize, words: &str, cx: &mut Context<Self>) -> Div {
        let background = if kind.is_failure() {
            FAILURE_BACKGROUND
        } else {
            theme::SURFACE_RAISED
        };
        let close = || {
            let words = words.to_owned();
            cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                this.close_said(kind, &words, cx)
            })
        };
        let control = closing::control(kind.close_selector(nth), close());
        let anywhere = kind.closes_anywhere().then(close);
        div()
            .debug_selector(move || kind.bar_selector(nth))
            .flex_shrink_0()
            .px(theme::m(theme::PAD))
            .py(theme::m(theme::PAD_SMALL))
            .bg(rgb(background))
            .text_color(rgb(theme::TEXT))
            .font_family(theme::PROSE_FONT)
            .text_size(theme::m(theme::PROSE_SIZE))
            .line_height(theme::m(theme::PROSE_LINE))
            .when_some(anywhere, |bar, close| {
                bar.on_mouse_down(MouseButton::Left, close)
            })
            .child(closing::row(words.to_owned(), control))
    }
}

fn take_first(messages: &mut Vec<String>, words: &str) {
    if let Some(at) = messages.iter().position(|message| message == words) {
        messages.remove(at);
    }
}
