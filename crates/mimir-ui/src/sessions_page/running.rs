//! The first section of the page "Sessions": the sessions that run in a
//! pane right now, on whichever machine. The owner fills them in from what
//! it holds for the sidebar and the overview ([`Running`]); a row leads to
//! its pane and does nothing else.

use gpui::{div, prelude::*, rgb, AnyElement, Context, FontWeight, Window};
use rust_i18n::t;

use super::rows::block;
use super::{Act, Running, SessionsPage, Stop, PANE_COLUMN, WHEN_COLUMN};
use crate::ai_page::as_data;
use crate::page::{self, Tone};
use crate::theme::{m, PAD, PAD_SMALL, TEXT};

impl SessionsPage {
    /// The section of the sessions that run now: its name with their
    /// number, then one line for each, or the words that none runs.
    pub(super) fn running_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let running = self.running.clone();
        let title = t!("sessions.running_title", count = running.len()).into_owned();
        let head = page::section(title).debug_selector(|| "sessions-running".into());
        self.push(blocks, block().child(head));
        if running.is_empty() {
            let none = page::note(t!("sessions.running_none").into_owned())
                .debug_selector(|| "sessions-running-none".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(none));
            return;
        }
        for (row, session) in running.iter().enumerate() {
            let line = self.running_line(row, session, window, cx);
            self.push(blocks, line);
        }
    }

    /// One session that runs: its pane, what its agent does, the agent
    /// with the name of its pane, its project, and the way to the pane.
    fn running_line(
        &mut self,
        row: usize,
        session: &Running,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let stop = Stop::Running(row);
        let tone = if self.has_keyboard(stop, window) {
            Tone::Primary
        } else {
            Tone::Plain
        };
        let go = self.button(
            (stop, Act::GoTo(row)),
            format!("sessions-running-go-{row}"),
            t!("sessions.go_to_pane").into_owned(),
            tone,
            window,
            cx,
        );
        let pane = page::cell(PANE_COLUMN)
            .truncate()
            .text_color(rgb(TEXT))
            .child(t!("sessions.in_pane", pane = session.pane.0).into_owned());
        // What it does: words of Mimir's own, never colour alone.
        let state = page::cell(WHEN_COLUMN + PANE_COLUMN)
            .debug_selector(move || format!("sessions-running-state-{row}"))
            .truncate()
            .text_color(rgb(TEXT))
            .child(session.state.clone());
        // The name of the pane and the project come from programs and
        // hosts: data.
        let what = match &session.project {
            Some(project) => format!("{} · {}", as_data(&session.agent), as_data(project)),
            None => as_data(&session.agent),
        };
        let what = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(rgb(TEXT))
            .font_weight(FontWeight::BOLD)
            .child(what);
        let pane_id = session.pane;
        block()
            .debug_selector(move || format!("sessions-running-row-{row}"))
            .mt(m(PAD_SMALL))
            .flex()
            .items_center()
            .gap(m(PAD))
            .child(pane)
            .child(state)
            .child(what)
            .child(go)
            // The whole line leads to the pane, like its action.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |_, _, window, cx| {
                    window.prevent_default();
                    cx.emit(super::SessionsPageEvent::PaneRequested(pane_id));
                }),
            )
    }
}
