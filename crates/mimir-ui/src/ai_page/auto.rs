//! The part of the page "AI" about auto mode of panes (`docs/SPEC.md`,
//! "Automodus eines Panes"): which panes are in it, one action that ends it
//! everywhere, and what the judge of commands never sees. It stands behind
//! the panes. Switching it on is no action of this page: that is done at the
//! pane, with its question.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Window};
use mimir_proto::control::Level;
use rust_i18n::t;

use super::{block, prose, Act, AiPage, Button, Stop, Tone};
use crate::page_layout::PARAGRAPH_GAP;
use crate::theme::{m, PAD, TEXT};

impl AiPage {
    /// The core said how the vault locks itself: auto mode ends with it.
    pub fn set_vault_locks(
        &mut self,
        locks: Option<mimir_proto::VaultAutoLock>,
        cx: &mut Context<Self>,
    ) {
        self.vault_locks = locks;
        cx.notify();
    }

    pub(super) fn auto_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // Not those the user holds to a lower level: no command runs there.
        let levels = &self.state.pane_levels;
        let runs = |pane: &&u64| {
            levels
                .get(pane)
                .is_none_or(|highest| *highest == Level::Run)
        };
        let auto_mode = self.state.auto_mode.iter();
        let panes: Vec<String> = auto_mode.filter(runs).map(u64::to_string).collect();
        let said = if panes.is_empty() {
            t!("ai.auto_none").into_owned()
        } else if self.state.auto_rests {
            t!("ai.auto_panes_rest", panes = panes.join(", ")).into_owned()
        } else {
            t!("ai.auto_panes", panes = panes.join(", ")).into_owned()
        };
        // Only where there is something to end.
        let all_off = (!self.state.auto_mode.is_empty()).then(|| {
            self.button(
                Button {
                    stop: Stop::AutoAllOff,
                    act: Act::AutoAllOff,
                    selector: "ai-auto-all-off",
                    label: t!("ai.auto_all_off").into_owned(),
                    tone: Tone::Framed,
                },
                window,
                cx,
            )
        });
        let line = block()
            .mt(m(PARAGRAPH_GAP))
            .debug_selector(|| "ai-auto".into())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .justify_between()
                    .gap(m(PAD))
                    .child(prose(said).min_w_0().text_color(rgb(TEXT)))
                    .children(all_off.map(|button| div().flex_none().child(button))),
            );
        self.push(blocks, line);
        self.talked_to_blocks(blocks);
        // Before the user relies on it, whether a pane is in it now or not.
        if let Some(locks) = crate::workspace::vault_lock_words(self.vault_locks, self.state.seals)
        {
            let locks = prose(locks).debug_selector(|| "ai-auto-vault".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(locks));
        }
        let own_shell = prose(t!("ai.auto_own_shell").into_owned())
            .debug_selector(|| "ai-auto-own-shell".into());
        self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(own_shell));
        let never = prose(t!("ai.auto_never_seen").into_owned())
            .debug_selector(|| "ai-auto-never-seen".into());
        self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(never));
    }
}
