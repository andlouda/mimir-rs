//! What a pane says while its program takes no input (`docs/SPEC.md`,
//! "Eingabe, die nicht ankommt").
//!
//! The core refuses input for a pane whose way has stalled, and everything
//! that is typed after it, so that no command arrives with a hole in it.
//! The user has to see that where they type: a line over the lower part of
//! the terminal, until something typed is taken again. Until then nothing an
//! AI client sends goes into that pane either: the beginning of the user's
//! line stands there, and an Enter would run it.

use gpui::{div, prelude::*, relative, rgb, Context, FontWeight, Stateful};
use mimir_proto::{ErrorCode, PaneId, Request, Response};
use rust_i18n::t;

use super::Workspace;
use crate::theme;

impl Workspace {
    /// Sends what the user typed or dropped into a pane to the core, and
    /// takes note of whether the pane took it.
    pub(super) fn send_input(&mut self, pane: PaneId, request: Request, cx: &mut Context<Self>) {
        self.user_typed_into(pane, cx);
        let number = self.next_input_number();
        let response = self.client.send(request);
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                this.input_answered(pane, number, &response, cx);
            });
        })
        .detach();
    }

    /// The number of an input that goes to the core now.
    pub(super) fn next_input_number(&mut self) -> u64 {
        self.inputs_sent = self.inputs_sent.wrapping_add(1);
        self.inputs_sent
    }

    /// The core answered input `number` for a pane. The answers may come in
    /// another order than the inputs went: only one that was sent after the
    /// refused one, and taken, says that the pane takes input again.
    pub(super) fn input_answered(
        &mut self,
        pane: PaneId,
        number: u64,
        response: &Response,
        cx: &mut Context<Self>,
    ) {
        match response {
            Response::Error {
                code: ErrorCode::Busy,
                ..
            } if self.panes.contains_key(&pane) => {
                let last = self.input_held.entry(pane).or_insert_with(|| {
                    cx.notify();
                    number
                });
                *last = number.max(*last);
            }
            Response::Done
                if self
                    .input_held
                    .get(&pane)
                    .is_some_and(|last| number > *last) =>
            {
                self.input_held.remove(&pane);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Whether the pane says that input of the user's was not taken.
    pub fn says_input_is_held(&self, pane: PaneId) -> bool {
        self.input_held.contains_key(&pane)
    }

    /// The line in a pane that did not take what was typed.
    pub(super) fn held_input_line(&self, pane: PaneId) -> Option<Stateful<gpui::Div>> {
        if !self.says_input_is_held(pane) {
            return None;
        }
        Some(
            div()
                .id(("pane-input-held", pane.0 as usize))
                .debug_selector(move || format!("pane-input-held-{pane}"))
                // Over the lower part of the terminal: it takes no room, so
                // nothing moves when it comes and goes.
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .max_h(relative(0.5))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_t_1()
                .border_color(rgb(theme::FAILED))
                .bg(rgb(theme::FAILED_SURFACE))
                .text_color(rgb(theme::TEXT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(t!("pane.input_held_title").into_owned()),
                )
                .child(div().child(t!("pane.input_held_what").into_owned())),
        )
    }
}
