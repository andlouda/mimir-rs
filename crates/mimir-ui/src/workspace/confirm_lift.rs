//! The confirmation before the window widens what AI clients reach in a
//! pane (`docs/SPEC.md`, "Aufheben braucht eine Bestätigung"; finding T2 of
//! the threat model, 24 December 2026).
//!
//! Lifting the isolation of a pane (Ctrl+Shift+I, the page "AI") and
//! letting simple AI commands run unasked in one (Ctrl+Shift+X, the menu of
//! a pane, the overview, the page "AI") happened at one key press, and any
//! program of the desktop session that can make a key press could do it.
//! Neither happens at one press or click any more: the window puts a bar at
//! its bottom that says what AI clients will reach, and does nothing until
//! the user says yes there. The safe answer needs nothing: the bar goes
//! with "no", with its time, with the pane, and when the user asks for the
//! same thing again (which only starts its rest anew). A yes counts only
//! once the bar has stood for [`ANSWER_REST`], as with the questions of AI
//! clients, and the audit log gets an entry that says how the yes came
//! ([`WorkspaceEvent::Confirmed`]).
//!
//! The bar has its own answer and shares none with the questions of AI
//! clients (finding GF-M1 of the review of this branch): it is answered by
//! a press of the pointer on its buttons, never by Ctrl+Shift+Y or
//! Ctrl+Shift+N. A client keeps a question standing whenever it likes and
//! takes it back whenever it likes, so a shared key could be made to land
//! on the other bar. For the same reason the yes is not offered while a
//! question of a client stands (the bar says to answer that first), the
//! rest starts anew whenever the questions change, and while this bar
//! stands the keys of the questions answer nothing.
//!
//! Making things stricter stays one press: isolating a pane, and asking
//! about simple commands again.
//!
//! This does not close made input (a program can press the second chord
//! as well; that waits for the owner's decision on the hardware key,
//! `docs/BLOCKED.md`). It removes the path of one key press, and what was
//! confirmed stands in the log with its way.

use std::cell::Cell;
use std::time::Duration;

use gpui::{div, prelude::*, rgb, Context, Div, MouseButton, Window};
use mimir_core::access::{AnswerWay, Confirmed};
use mimir_proto::PaneId;
use rust_i18n::t;

use super::{Workspace, WorkspaceEvent};
use crate::answer_rest::{Standing, ANSWER_REST};
use crate::theme;

/// For how long the bar stands without an answer before it goes, as a no.
pub const LIFT_PATIENCE: Duration = Duration::from_secs(60);

/// What the window asks the user to confirm right now.
pub(super) struct Lift {
    /// Tells this bar from one that stood before it.
    id: u64,
    pane: PaneId,
    what: Confirmed,
    /// Since when it has stood before the user.
    standing: Cell<Standing>,
}

impl Workspace {
    /// Whether the user has just confirmed this for the pane: the one
    /// moment in which the window does it ([`Workspace::answer_lift`]).
    pub(super) fn lift_is_confirmed(&self, pane: PaneId, what: Confirmed) -> bool {
        self.lift_confirmed == Some((pane, what))
    }

    /// Puts the bar before the user in the place of doing it. One that
    /// stands already gives way: asking twice confirms nothing, it starts
    /// the rest anew.
    pub(super) fn ask_to_lift(&mut self, pane: PaneId, what: Confirmed, cx: &mut Context<Self>) {
        self.lifts_asked = self.lifts_asked.wrapping_add(1);
        let id = self.lifts_asked;
        self.lifting = Some(Lift {
            id,
            pane,
            what,
            standing: Cell::default(),
        });
        // Without an answer it goes by itself: no yes waits for a key
        // press hours later.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LIFT_PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                if this.lifting.as_ref().is_some_and(|lift| lift.id == id) {
                    this.lifting = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// What the window asks the user to confirm, if it asks: the pane and
    /// what for. For tests and the test interface.
    pub fn lift_asked(&self) -> Option<(PaneId, Confirmed)> {
        self.lifting.as_ref().map(|lift| (lift.pane, lift.what))
    }

    /// A pane is gone: nothing is asked about it any more.
    pub(super) fn lift_gone_with(&mut self, pane: PaneId) {
        if self.lifting.as_ref().is_some_and(|lift| lift.pane == pane) {
            self.lifting = None;
        }
    }

    /// The user's answer to the bar. A no takes it away at once. A yes
    /// counts only once the bar has stood before the user for
    /// [`ANSWER_REST`]; then the owner is told for the audit log, with the
    /// way the yes came, and the window does what was asked, by the same
    /// way as before, which looks at everything once more.
    pub(super) fn answer_lift(&mut self, yes: bool, way: AnswerWay, cx: &mut Context<Self>) {
        let Some(lift) = self.lifting.as_ref() else {
            return;
        };
        if !yes {
            self.lifting = None;
            cx.notify();
            return;
        }
        // Not while a question of a client stands: one at a time, and that
        // one first.
        if !self.questions.is_empty() {
            return;
        }
        // A key or a click got here: the user is at this window, whatever
        // the desktop says of it. Where the bar was never drawn in the
        // active window, the first try starts its time.
        let now = cx.background_executor().now();
        let mut standing = lift.standing.get();
        let first = standing.seen(now);
        lift.standing.set(standing);
        if first {
            self.draw_lift_when_it_counts(cx);
            return;
        }
        if !standing.takes_yes(now) {
            return;
        }
        let (pane, what) = (lift.pane, lift.what);
        self.lifting = None;
        if !self.panes.contains_key(&pane) {
            cx.notify();
            return;
        }
        self.lift_confirmed = Some((pane, what));
        match what {
            Confirmed::IsolationLifted => {
                if self.isolated.contains(&pane) {
                    cx.emit(WorkspaceEvent::Confirmed { pane, what, way });
                    self.isolate_by_user(pane, false, cx);
                }
            }
            Confirmed::SimpleCommandsUnasked => {
                if !self.simple_commands_unasked(pane) {
                    cx.emit(WorkspaceEvent::Confirmed { pane, what, way });
                    self.toggle_simple_commands_of(pane, cx);
                }
            }
        }
        self.lift_confirmed = None;
        cx.notify();
    }

    /// Whether the yes of the bar is offered: no question of a client
    /// stands.
    pub fn lift_is_offered(&self) -> bool {
        self.lifting.is_some() && self.questions.is_empty()
    }

    /// The questions of clients changed: what the bar has rested does not
    /// count any more.
    pub(super) fn lift_rests_anew(&mut self) {
        if let Some(lift) = &self.lifting {
            lift.standing.set(Standing::default());
        }
    }

    /// Draws the bar anew once its yes counts: until then it is pale.
    fn draw_lift_when_it_counts(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ANSWER_REST).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The bar with what is to be confirmed, if anything is.
    pub(super) fn lift_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let lift = self.lifting.as_ref()?;
        let now = cx.background_executor().now();
        let offered = self.questions.is_empty();
        if window.is_window_active() && offered {
            let mut standing = lift.standing.get();
            let first = standing.seen(now);
            lift.standing.set(standing);
            if first {
                self.draw_lift_when_it_counts(cx);
            }
        }
        let counts = offered && lift.standing.get().takes_yes(now);
        let pane = lift.pane.0;
        let (asks, yes) = match lift.what {
            Confirmed::IsolationLifted => (
                t!("lift.isolation", pane = pane).into_owned(),
                t!("lift.isolation_yes").into_owned(),
            ),
            Confirmed::SimpleCommandsUnasked => (
                t!("lift.simple", pane = pane).into_owned(),
                t!("lift.simple_yes").into_owned(),
            ),
        };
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
        // The safe answer stands first and never waits.
        let keep = button("lift-keep", t!("lift.keep").into_owned()).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.answer_lift(false, AnswerWay::Click, cx)),
        );
        // While a question of a client stands the yes is not there at
        // all, and the bar says why.
        let confirm = offered.then(|| {
            button("lift-confirm", yes)
                .when(!counts, |button| button.opacity(0.5))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.answer_lift(true, AnswerWay::Click, cx)),
                )
        });
        let text = if offered {
            format!("{asks} {}", t!("lift.by_click"))
        } else {
            format!("{asks} {}", t!("lift.question_first"))
        };
        Some(
            div()
                .debug_selector(|| "lift".into())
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
                .child(div().flex_1().min_w_0().child(text))
                .child(keep)
                .children(confirm),
        )
    }
}
