//! The part of the page "AI" about sessions the user restricted and no open
//! pane shows (`docs/SPEC.md`, "Eine Einschränkung endet nur durch deinen
//! Klick"): what holds there, and one action that lifts it. A session with a
//! pane has its level and its sets at that pane, further up.
//!
//! The page decides nothing: it asks, and shows what the gate says
//! afterwards.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Window};
use mimir_core::access::KeptLimit;
use rust_i18n::t;

use super::{as_asked, block, prose, Act, AiPage, AiPageEvent, Button, Stop, Tone};
use crate::page_layout::ENTRY_GAP;
use crate::theme::{m, PAD, TEXT};

/// What is kept for a session, in plain words. Its names came from files:
/// data.
pub fn limit_text(limit: &KeptLimit) -> String {
    let session = as_asked(&limit.session);
    let mut said = match &limit.host {
        Some(host) => t!("ai.limit_on_host", session = session, host = as_asked(host)),
        None => t!("ai.limit_here", session = session),
    }
    .into_owned();
    if let Some(highest) = limit.highest {
        said.push(' ');
        said.push_str(&t!("ai.limit_level", level = highest.number()));
    }
    if let Some(sets) = &limit.sets {
        let names: Vec<String> = sets
            .iter()
            .map(|(id, name)| match name {
                _ if id == mimir_core::sets::REVIEW => t!("ai.set_review").into_owned(),
                Some(name) => as_asked(name),
                None => t!("ai.seal_set_unknown", id = as_asked(id)).into_owned(),
            })
            .collect();
        said.push(' ');
        if names.is_empty() {
            said.push_str(&t!("ai.limit_no_set"));
        } else {
            said.push_str(&t!("ai.limit_sets", sets = names.join(", ")));
        }
    }
    said
}

/// What the window says when a file whose choice of sets does not read could
/// not be taken away: which it is, and why, so that the user can do it.
pub fn file_stays_text(file: &std::path::Path, reason: &str) -> String {
    let file = as_asked(&file.display().to_string());
    if reason.is_empty() {
        t!("ai.file_stays", file = file).into_owned()
    } else {
        t!("ai.file_stays_why", file = file, reason = as_asked(reason)).into_owned()
    }
}

impl AiPage {
    /// Nothing where nothing is kept.
    pub(super) fn limit_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.shown_limits = self.state.kept_limits.clone();
        if self.shown_limits.is_empty() {
            return;
        }
        self.section(blocks, t!("ai.limits_title").into_owned());
        let what = prose(t!("ai.limits_what").into_owned());
        self.push(blocks, block().child(what));
        for (row, limit) in self.shown_limits.clone().iter().enumerate() {
            let lift = self.button(
                Button {
                    stop: Stop::Limit(row),
                    act: Act::LiftLimit(row),
                    selector: "ai-limit-lift",
                    label: t!("ai.limit_lift").into_owned(),
                    tone: Tone::Quiet,
                },
                window,
                cx,
            );
            let line = block()
                .mt(m(ENTRY_GAP))
                .debug_selector(|| "ai-limit".into())
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap(m(PAD))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(rgb(TEXT))
                                .child(limit_text(limit)),
                        )
                        .child(div().flex_none().child(lift)),
                );
            self.push(blocks, line);
        }
    }

    /// Only the session the user saw in that row, as it was shown.
    pub(super) fn lift_limit(&self, row: usize, cx: &mut Context<Self>) {
        if let (true, Some(limit)) = (self.switchable(), self.shown_limits.get(row).cloned()) {
            cx.emit(AiPageEvent::LimitLifted(Box::new(limit)));
        }
    }
}
