//! The first section of the page "Settings": which settings preset is chosen,
//! what holds and how it differs, and what each preset would change
//! (docs/SPEC.md, "Einstellungsvorlagen"; the words are in
//! [`crate::preset_view`]).
//!
//! ```text
//! | Preset ------------------------------------------------------- |
//! | Production: everything asks, 1 thing differs                    |
//! |                                                                 |
//! |   AI access            on, 1 client                             |
//! |   Levels               On: Read, Run. Off: Navigate, Write.     |
//! | ≠ Vault locks itself   after 30 minutes                         |
//! |                        preset: after 15 minutes at most         |
//! |                                                                 |
//! | Compare with                                                    |
//! | [Observe] [Production] [Everyday] [Open development]            |
//! | + Opens, asks you first                                         |
//! |     Level 2 Navigate: off → on                                  |
//! | − Gets stricter, holds with the click                           |
//! |     nothing                                                     |
//! ```
//!
//! The section shows and compares, and applies nothing: what a preset needs
//! of the register of restrictions is not there yet
//! (`docs/VORLAGEN-BAUPLAN.md`, V5 and V9), and the page says so.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div, MouseButton, Window};
use mimir_core::access::OwnStanding;
use mimir_core::presets::PresetId;
use mimir_proto::control::Level;
use rust_i18n::t;

use super::{
    value_row, NextPreset, PreviousPreset, SettingsPage, COLUMN_GAP, FIRST_COLUMN, PRESETS_CONTEXT,
};
use crate::ai_page::{as_asked, AiState};
use crate::page::{self, Tone};
use crate::page_layout::{self, LINE_GAP, PARAGRAPH_GAP, READING_WIDTH};
use crate::preset_view::{self, Holding, PresetsState};
use crate::theme::{m, INDENT, PAD, PAD_SMALL, SURFACE_RAISED, TEXT, TEXT_MUTED};

/// What the page knows of the presets, and which one it compares with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shown {
    state: PresetsState,
    /// Access for AI clients is on; no preset switches it.
    enabled: bool,
    clients: usize,
    /// Panes that are isolated, and panes with a lower highest level.
    isolated: usize,
    limited: usize,
    /// The preset the user looks at. It is compared and nothing else.
    compared: Option<PresetId>,
}

impl SettingsPage {
    /// Says what holds and which presets there are, as the gate has it. What
    /// the user compares with stays, as long as it is there.
    pub fn set_presets(&mut self, ai: &AiState, cx: &mut Context<Self>) {
        let before = self.presets.take();
        let compared = before.as_ref().and_then(|shown| shown.compared.clone());
        self.presets = ai.presets.clone().map(|state| Shown {
            enabled: ai.enabled,
            clients: ai.clients.len(),
            isolated: ai.isolated,
            limited: (ai.pane_levels.values())
                .filter(|highest| **highest < Level::Run)
                .count(),
            compared: compared.filter(|id| state.choices().contains(id)),
            state,
        });
        if self.presets != before {
            cx.notify();
        }
    }

    /// The preset the page compares with right now.
    pub fn compared_preset(&self) -> Option<&PresetId> {
        self.presets.as_ref()?.compared.as_ref()
    }

    /// Shows what this preset would change. Nothing is applied by it.
    fn compare_with(&mut self, id: PresetId, cx: &mut Context<Self>) {
        if let Some(shown) = &mut self.presets {
            shown.compared = Some(id);
            cx.notify();
        }
    }

    pub(super) fn previous_preset(
        &mut self,
        _: &PreviousPreset,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_preset(false, cx);
    }

    pub(super) fn next_preset(
        &mut self,
        _: &NextPreset,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_preset(true, cx);
    }

    /// The next preset or the one before; nothing beyond the ends. The first
    /// step goes to the first one.
    fn step_preset(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(shown) = &self.presets else {
            return;
        };
        let choices = shown.state.choices();
        let at = (shown.compared.as_ref())
            .and_then(|compared| choices.iter().position(|choice| choice == compared));
        let next = match at {
            None => Some(0),
            Some(at) if forward => Some(at + 1),
            Some(at) => at.checked_sub(1),
        };
        if let Some(next) = next.and_then(|next| choices.get(next)) {
            self.compare_with(next.clone(), cx);
        }
    }

    /// The section, or nothing until the owner said what holds.
    pub(super) fn preset_rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(shown) = &self.presets else {
            return Vec::new();
        };
        let state = &shown.state;
        let mut rows = vec![
            page::section(t!("preset.title").into_owned()).mt(m(PAD)),
            div()
                .debug_selector(|| "settings-preset-chosen".into())
                .py(m(PAD_SMALL))
                .text_color(rgb(TEXT))
                .child(state.headline()),
        ];
        if state.chosen.is_none() {
            rows.push(prose(t!("preset.none_advice").into_owned()));
        }
        rows.push(prose(t!("preset.about").into_owned()));
        rows.push(prose(t!("preset.not_your_agents").into_owned()));

        rows.push(head(t!("preset.what_holds").into_owned()));
        let access = if shown.enabled {
            t!("preset.access_on", count = shown.clients)
        } else {
            t!("preset.access_off")
        };
        rows.push(value_row(
            unmarked(t!("preset.item_access").into_owned()),
            access.into_owned(),
            TEXT,
        ));
        for (index, holding) in preset_view::holding(state).into_iter().enumerate() {
            rows.push(holding_row(index, holding));
        }
        rows.push(
            prose(
                t!(
                    "preset.not_covered",
                    isolated = shown.isolated,
                    limited = shown.limited
                )
                .into_owned(),
            )
            .debug_selector(|| "settings-preset-not-covered".into()),
        );

        rows.push(head(t!("preset.compare").into_owned()));
        rows.push(self.preset_choices(shown, window, cx));
        if let Some(compared) = &shown.compared {
            rows.extend(comparison(state, compared));
        }
        rows.extend(not_usable(state));
        rows.push(
            prose(t!("preset.not_applied_yet").into_owned())
                .debug_selector(|| "settings-preset-not-applied".into()),
        );
        rows
    }

    /// A button for each preset that can be compared. The arrow keys go
    /// through them once the keyboard is there.
    fn preset_choices(&self, shown: &Shown, window: &Window, cx: &mut Context<Self>) -> Div {
        let focused = self.presets_focus.is_focused(window);
        let choices = shown.state.choices();
        let mut row = div()
            .debug_selector(|| "settings-presets".into())
            .track_focus(&self.presets_focus)
            .key_context(PRESETS_CONTEXT)
            .on_action(cx.listener(Self::previous_preset))
            .on_action(cx.listener(Self::next_preset))
            .flex()
            .flex_wrap()
            .gap(m(PAD_SMALL));
        for (index, id) in choices.into_iter().enumerate() {
            let is_compared = shown.compared.as_ref() == Some(&id);
            // Where nothing is compared yet the first one has the frame, so
            // that the keyboard is seen.
            let has_frame = is_compared || (shown.compared.is_none() && index == 0);
            let mut label = shown.state.name(&id);
            if shown.state.chosen.as_ref() == Some(&id) {
                label = format!("{label} ({})", t!("preset.chosen"));
            }
            let button = div()
                .id(("settings-preset", index))
                .debug_selector(move || format!("settings-preset-{index}"))
                .max_w_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.compare_with(id.clone(), cx)),
                );
            let tone = if is_compared {
                Tone::Primary
            } else {
                Tone::Plain
            };
            row = row.child(
                page::button_look(button, tone, focused && has_frame)
                    .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
                    .child(div().min_w_0().truncate().child(label)),
            );
        }
        row
    }
}

/// What a preset is for and what it would change, before anything is asked.
fn comparison(state: &PresetsState, id: &PresetId) -> Vec<Div> {
    let Some(plan) = state.plan(id) else {
        return Vec::new();
    };
    let mut rows: Vec<Div> = (preset_view::about(state, id).into_iter())
        .map(prose)
        .collect();
    let groups = preset_view::groups(&plan);
    rows.extend(groups.into_iter().map(|(change, title, lines)| {
        let lines = lines
            .into_iter()
            .map(|line| div().pl(m(INDENT)).child(line).into_any_element());
        div()
            .debug_selector(move || format!("settings-preset-{change:?}"))
            .pt(m(PARAGRAPH_GAP))
            .flex()
            .flex_col()
            .gap(m(LINE_GAP))
            .child(div().text_color(rgb(TEXT)).child(title))
            .children(lines.collect::<Vec<AnyElement>>())
    }));
    rows
}

/// The user's presets that cannot be compared, each with why. Their names
/// came from a file: data.
fn not_usable(state: &PresetsState) -> Vec<Div> {
    let lines = state.own.iter().filter_map(|listed| {
        let (name, why) = match &listed.standing {
            OwnStanding::Counts(_) => return None,
            OwnStanding::NotTold(own) => (as_asked(&own.name), t!("preset.vault_locked")),
            OwnStanding::Unconfirmed(own) => (as_asked(&own.name), t!("preset.unconfirmed")),
            OwnStanding::Damaged => (as_asked(&listed.id), t!("preset.damaged")),
        };
        Some(prose(format!("{name}: {why}")))
    });
    lines.collect()
}

/// One line of what holds. What differs from the preset has a sign before
/// its name and what the preset says under it.
fn holding_row(index: usize, holding: Holding) -> Div {
    let name = if holding.preset.is_some() {
        format!("\u{2260} {}", holding.name)
    } else {
        unmarked(holding.name)
    };
    let value = div()
        .flex()
        .flex_col()
        .child(div().text_color(rgb(TEXT)).child(holding.now))
        .children(holding.preset.map(|wanted| {
            div()
                .debug_selector(move || format!("settings-preset-differs-{index}"))
                .text_color(rgb(TEXT_MUTED))
                .child(t!("preset.preset_says", wanted = wanted).into_owned())
        }));
    page_layout::entry(page::cell(FIRST_COLUMN).child(name), value)
        .debug_selector(move || format!("settings-preset-holds-{index}"))
        .gap_x(m(COLUMN_GAP))
        .py(m(LINE_GAP))
}

/// A name without the sign, starting where the marked ones start.
fn unmarked(name: String) -> String {
    format!("\u{a0}\u{a0}{name}")
}

/// The name of a part of the section.
fn head(name: String) -> Div {
    div()
        .pt(m(2. * PAD))
        .pb(m(PAD_SMALL))
        .child(page::column_head(name))
}

fn prose(text: String) -> Div {
    page::note(text).max_w(m(READING_WIDTH)).py(m(LINE_GAP))
}
