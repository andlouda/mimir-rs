//! The calls of agents that Mimir's checking hook holds, in the window
//! (`docs/SPEC.md`, "Mimir fragt im eigenen Fenster: halten statt fragen").
//!
//! The core keeps the questions and says when one comes and when one is
//! over. The window puts each into the bar every question of an AI client's
//! call stands in, by the rules of that bar (`access`), and hands the user's
//! yes or no to the core, which looks once more whether the question still
//! stands. Nothing here decides anything.
//!
//! - **An answer is a click or one of the two key chords of the bar.** A
//!   question that leaves the bar in any other way (its pane is closed, the
//!   core says it is over, its time is up here) sends nothing to the core:
//!   no answer is no yes, and the core ends the question by itself.
//! - **The window takes a question away by its own clock too,** a moment
//!   after its time: the core's word that it is over may have found the
//!   queue of the events full.
//! - **A yes that did not count is said,** with why, in a notice the user
//!   closes: the call did not run.

use std::time::Duration;

use gpui::{Context, Window};
use mimir_proto::{HeldCall, HeldOutcome, Request, Response};
use rust_i18n::t;
use tokio::sync::oneshot;

use super::access::HeldWords;
use super::Workspace;

/// Where the numbers of these questions begin in the bar: far above the
/// numbers the gate gives its own, so that no two questions share one.
const FIRST_ID: u64 = 1 << 62;
/// How long after its time a question stays in the bar at most.
const AFTER_ITS_TIME: Duration = Duration::from_secs(2);

/// The number of a held call in the bar.
fn bar_id(question: u64) -> u64 {
    FIRST_ID | question
}

impl Workspace {
    /// `Event::CallHeld`: the question comes into the bar.
    pub(super) fn call_held(
        &mut self,
        call: HeldCall,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let HeldCall {
            question,
            pane,
            tool,
            what,
            cut,
            rule,
            only_user,
            left_ms,
            directory,
            more,
            terminal,
            by_hand,
        } = call;
        let id = bar_id(question);
        // What the core says is left of its time, counted from the moment
        // it took the question: the bar keeps that end.
        let patience = Duration::from_millis(left_ms);
        let words = HeldWords {
            tool,
            rule,
            only_user,
            cut,
            directory: directory.map(mimir_proto::Said::into_string),
            more,
            terminal,
            by_hand,
        };
        // One the window has already: only what an answer does in the terminal
        // is said anew.
        if self.held_words_changed(id, &words, window, cx) {
            return;
        }
        let (answer, answered) = oneshot::channel();
        let what = what.into_string();
        if !self.put_held_question(id, pane, what, words, patience, answer, window, cx) {
            // Its pane is none a question stands for here: nothing is sent,
            // and the core ends it.
            return;
        }
        // The user's answer goes to the core; a question that left the bar
        // without one sends nothing.
        cx.spawn_in(window, async move |this, cx| {
            let Ok(yes) = answered.await else {
                return;
            };
            let asked = Request::AnswerHeld {
                question,
                yes,
                by_client: false,
                named_pane: None,
                client_pane: None,
            };
            let Ok(sent) = this.update(cx, |this, _| this.client.send(asked)) else {
                return;
            };
            let outcome = match sent.await {
                Response::HeldAnswered { outcome } => outcome,
                _ => HeldOutcome::Gone,
            };
            let _ = this.update(cx, |this, cx| this.held_answered(yes, outcome, cx));
        })
        .detach();
        // By the window's own clock as well.
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(patience + AFTER_ITS_TIME)
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.withdraw_question(id, window, cx);
            });
        })
        .detach();
    }

    /// `Event::HeldCallOver`: the question leaves the bar, answered or not.
    pub(super) fn held_call_over(
        &mut self,
        question: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.withdraw_question(bar_id(question), window, cx);
    }

    /// What the core said of the user's answer. A no needs no word. A yes
    /// that did not count is said: the call did not run.
    fn held_answered(&mut self, yes: bool, outcome: HeldOutcome, cx: &mut Context<Self>) {
        if !yes || outcome == HeldOutcome::Answered {
            return;
        }
        let said = match outcome {
            HeldOutcome::VaultLocked => t!("notice.held_vault_locked"),
            HeldOutcome::PaneClosed => t!("notice.held_pane_closed"),
            HeldOutcome::NotWritten => t!("notice.held_not_written"),
            _ => t!("notice.held_gone"),
        };
        self.show_notice(said.into_owned(), cx);
    }
}
