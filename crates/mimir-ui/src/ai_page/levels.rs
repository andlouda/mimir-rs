//! The part of the page "AI" about the four levels (`docs/SPEC.md`, "Zwei
//! Arten von Panes: offen und geschlossen", "Oberfläche"): which are on,
//! since when and why, and what each covers. To be read only: the one switch
//! at the top of the page and the presets switch levels on, each with its
//! bar. One action stays, the no for all of them, for a no can always be
//! reached, and another window may have on what is off here.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div, Window};
use mimir_proto::control::Level;
use rust_i18n::t;

use super::{
    as_data, bare_block, block, level_meaning, level_name, level_tools, prose, tool_row, utc_day,
    utc_time, Act, AiPage, AiState, Button, Stop, Tone,
};
use crate::page_layout::{self, ENTRY_GAP, PARAGRAPH_GAP, SECTION_GAP};
use crate::theme::{m, PAD, PAD_SMALL, TEXT, TEXT_MUTED};
use mimir_core::access::TalkMark;

/// The name of the part about this level, for tests.
fn level_selector(level: Level) -> &'static str {
    match level {
        Level::Read => "ai-level-1",
        Level::Navigate => "ai-level-2",
        Level::Write => "ai-level-3",
        Level::Run => "ai-level-4",
    }
}

/// How a level stands: whether it is on, since when, and because of whom.
/// The time is in UTC like every time on this page.
pub fn level_stands(state: &AiState, level: Level) -> String {
    if !state.levels.allows(level) {
        return t!("ai.level_stands_off").into_owned();
    }
    let Some(since) = state.levels_since.get(&level) else {
        return t!("ai.level_stands_on").into_owned();
    };
    let (day, time) = (utc_day(since.at), utc_time(since.at));
    if since.by_the_user {
        t!("ai.level_stands_by_you", day = day, time = time).into_owned()
    } else {
        t!("ai.level_stands_from_start", day = day, time = time).into_owned()
    }
}

/// What named the agent that text and Enter went to in a pane, in one
/// sentence. The path comes from the system of this machine: data.
pub fn talked_to_text(pane: u64, mark: &TalkMark) -> String {
    match mark {
        TalkMark::Proof(Some(path)) => {
            t!("ai.talked_to_path", pane = pane, path = as_data(path)).into_owned()
        }
        TalkMark::Proof(None) => t!("ai.talked_to_proven", pane = pane).into_owned(),
        TalkMark::HostSays => t!("ai.talked_to_host", pane = pane).into_owned(),
    }
}

impl AiPage {
    pub(super) fn level_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.section(blocks, t!("ai.levels_title").into_owned());
        let named = |on: bool| -> Vec<String> {
            Level::ALL
                .into_iter()
                .filter(|level| self.state.levels.allows(*level) == on)
                .map(level_name)
                .collect()
        };
        let standing = page_layout::standing(&named(true), &named(false));
        self.standing(blocks, standing, "ai-levels-standing");
        if let Some(wait) = self.state.levels_wait {
            self.levels_wait_blocks(blocks, wait, window, cx);
        }
        let intro = prose(t!("ai.levels_intro").into_owned());
        self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(intro));
        self.levels_off_block(blocks, window, cx);
        for level in Level::ALL {
            let part = self.level_part(level);
            self.push(blocks, part);
        }
    }

    /// One level: its name, how it stands, what it means and the tools it
    /// covers. No stop and no click: there is nothing to switch.
    fn level_part(&self, level: Level) -> Div {
        let on = self.state.levels.allows(level);
        let selector = level_selector(level);
        let label = t!(
            "ai.level_label",
            number = level.number(),
            name = level_name(level)
        )
        .into_owned();
        // Told by the words beside it, not by a colour alone.
        let head = div()
            .debug_selector(move || selector.into())
            .flex()
            .flex_wrap()
            .gap_x(m(PAD))
            .child(
                div()
                    .text_color(rgb(if on { TEXT } else { TEXT_MUTED }))
                    .child(label.clone()),
            )
            .child(
                div()
                    .debug_selector(move || format!("{selector}-stands"))
                    .min_w_0()
                    .child(level_stands(&self.state, level)),
            );
        let lines = level_tools(level);
        let tools = page_layout::entries()
            .debug_selector(move || format!("{selector}-tools"))
            .children(
                lines
                    .iter()
                    .enumerate()
                    .map(|(index, tool)| tool_row(selector, index, tool, &label)),
            );
        bare_block()
            .mt(m(SECTION_GAP))
            .px(m(PAD))
            .flex()
            .flex_col()
            .gap(m(ENTRY_GAP))
            .child(head)
            .child(prose(level_meaning(level)))
            .child(tools)
    }

    /// The no for every level at once. Not while clients cannot connect in
    /// this run: there is no gate that could switch anything.
    fn levels_off_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.switchable() {
            return;
        }
        let off = Button {
            stop: Stop::AllLevelsOff,
            act: Act::AllLevelsOff,
            selector: "ai-levels-all-off",
            label: t!("ai.levels_all_off").into_owned(),
            tone: Tone::Framed,
        };
        let off = self.button(off, window, cx);
        self.push(blocks, block().mt(m(PARAGRAPH_GAP)).flex().child(off));
        let help = prose(t!("ai.levels_all_help").into_owned());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(help));
    }

    /// In which panes text and Enter went to an agent since the switch went
    /// on, and what said that it is there: for each pane that is open now.
    /// Nothing where there was none.
    pub(super) fn talked_to_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        let said: Vec<(u64, String)> = self
            .state
            .agents_talked_to
            .iter()
            .filter(|(pane, _)| self.panes.iter().any(|row| row.pane == **pane))
            .map(|(pane, mark)| (*pane, talked_to_text(*pane, mark)))
            .collect();
        for (pane, said) in said {
            let line = prose(said).debug_selector(move || format!("ai-talked-to-{pane}"));
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
    }
}
