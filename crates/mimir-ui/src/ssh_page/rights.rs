//! What a profile names of the user's own entries: the bar list of the
//! checking hook (`docs/SPEC.md`, "Was der prüfende Hook auf einem Host
//! tut"). The owner of the page says which there are
//! ([`SshPage::set_offered`]); they are made and changed on the page "Hooks".

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div, MouseButton, Stateful, Window};
use mimir_core::access::ListedBar;
use rust_i18n::t;

use super::{
    block, choice_mark, prose, under_switch, Act, Draft, Press, SshPage, Stop, CONTROL_CONTEXT,
    OUTLINE,
};
use crate::ai_page::as_data;
use crate::page;
use crate::theme::{m, PAD, PAD_SMALL, RADIUS, ROW_HEIGHT, TEXT, TEXT_MUTED};

/// What a profile can name, as the gate has it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Offered {
    pub bars: Vec<ListedBar>,
}

/// Something taken from what is offered. It names the entry, never its
/// place: a click may be older than the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum OfferAct {
    /// This bar list, or with `None` the one of Mimir.
    Bar(Option<String>),
}

/// One row to choose from.
struct Row {
    stop: Stop,
    act: OfferAct,
    selector: String,
    label: String,
    /// The mark at its start: a choice of one, or a switch.
    mark: Div,
    on: bool,
}

impl SshPage {
    /// What the profiles can name now, as the owner of the page has it from
    /// the gate.
    pub fn set_offered(&mut self, offered: Offered, cx: &mut Context<Self>) {
        if self.offered != offered {
            self.offered = offered;
            cx.notify();
        }
    }

    pub(super) fn take_offer(&mut self, act: OfferAct, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        match act {
            OfferAct::Bar(list) => {
                // One that is gone meanwhile is not named.
                let there = |id: &String| self.offered.bars.iter().any(|bar| bar.id == *id);
                if list.as_ref().is_none_or(there) {
                    editor.draft.bar_set = list;
                }
            }
        }
        cx.notify();
    }

    /// Which bar list the hook has, under its switch: the one of Mimir first,
    /// then the user's. Without a list of the user's there is nothing to
    /// choose, and a line says where one is made.
    pub(super) fn bar_choice_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        draft: &Draft,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let bars = self.offered.bars.clone();
        let chosen = draft.bar_set.as_ref();
        if bars.is_empty() && chosen.is_none() {
            let hint = prose(t!("ssh.bar_make").into_owned())
                .debug_selector(|| "ssh-bar-make".into());
            self.push(blocks, under_switch(hint));
            return;
        }
        let mut rows = vec![Row {
            stop: Stop::Bar(0),
            act: OfferAct::Bar(None),
            selector: "ssh-bar-mimir".to_owned(),
            label: t!("ssh.bar_mimir").into_owned(),
            mark: choice_mark(chosen.is_none()),
            on: chosen.is_none(),
        }];
        for (index, bar) in bars.iter().enumerate() {
            let on = chosen == Some(&bar.id);
            rows.push(Row {
                stop: Stop::Bar(index + 1),
                act: OfferAct::Bar(Some(bar.id.clone())),
                selector: format!("ssh-bar-{index}"),
                label: as_data(&bar.name),
                mark: choice_mark(on),
                on,
            });
        }
        let mut list = div().flex().flex_col().items_start();
        list = list.child(div().text_color(rgb(TEXT)).child(t!("ssh.bar").into_owned()));
        for row in rows {
            list = list.child(self.offer_row(row, window, cx));
        }
        self.push(blocks, under_switch(list));
        // The profile names a list that is not there: said, and what holds.
        if chosen.is_some_and(|id| !bars.iter().any(|bar| bar.id == *id)) {
            let gone = prose(t!("ssh.bar_gone").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ssh-bar-gone".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(gone));
        }
    }

    fn offer_row(&mut self, row: Row, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let Row {
            stop,
            act,
            selector,
            label,
            mark,
            on,
        } = row;
        let handle = self.stop_handle(stop, cx);
        let clicked = act.clone();
        let name = selector.clone();
        div()
            .id(selector)
            .debug_selector(move || name)
            .track_focus(&handle)
            .key_context(CONTROL_CONTEXT)
            .on_action(cx.listener(move |this, _: &Press, window, cx| {
                this.pressed(Some(stop), Act::Offer(act.clone()), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.pressed(Some(stop), Act::Offer(clicked.clone()), window, cx);
                }),
            )
            .max_w_full()
            .min_h(m(ROW_HEIGHT))
            .px(m(PAD - OUTLINE))
            .flex()
            .items_center()
            .gap(m(PAD))
            .border_1()
            .border_color(page::outline(handle.is_focused(window)))
            .rounded(m(RADIUS))
            .cursor_pointer()
            .text_color(rgb(if on { TEXT } else { TEXT_MUTED }))
            .hover(|style| style.text_color(rgb(TEXT)))
            .child(mark)
            .child(div().min_w_0().child(label))
    }
}
