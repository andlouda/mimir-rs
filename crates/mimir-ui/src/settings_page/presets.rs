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
//! | Compare and apply                                               |
//! | [Observe] [Production] [Everyday] [Open development]            |
//! | + Opens, asks you first                                         |
//! |     Level 2 Navigate: off → on                                  |
//! | − Gets stricter, holds with the click                           |
//! |     nothing                                                     |
//! | [Apply: 1 thing asks you first]                                 |
//! | what came of it                                                 |
//! |                                                                 |
//! | Save current as…   name, note, [Save]                           |
//! ```
//!
//! Choosing a preset only compares. "Apply" tells the owner what the page
//! showed ([`PresetRequest`]); the gate decides, and what opens asks in a bar
//! of its own (`crate::workspace`, `presets`). Everything a yes is about, and
//! every limit, stands here whole: nothing of it is behind "More".

use gpui::{
    div, prelude::*, rgb, AnyElement, Context, Div, EventEmitter, FontWeight, MouseButton,
    Stateful, Window,
};
use mimir_core::access::{OwnStanding, PresetShown};
use mimir_core::presets::{Preset, PresetId, MAX_OWN};
use mimir_proto::control::Level;
use rust_i18n::t;

use super::{
    entry_row, ApplyPreset, NextPreset, PreviousPreset, SettingsPage, COLUMN_GAP, FIRST_COLUMN,
    PRESETS_CONTEXT,
};
use crate::ai_page::{as_asked, AiState};
use crate::closing::{self, CloseMessage};
use crate::page::{self, Tone};
use crate::page_layout::{self, LINE_GAP, PARAGRAPH_GAP, READING_WIDTH};
use crate::page_parts::{self, Status};
use crate::preset_view::{self, Holding, PresetsState};
use crate::theme::{m, INDENT, PAD_SMALL, SURFACE_RAISED, TEXT, TEXT_MUTED};

/// How wide the fields for the name and the note are.
const FIELD_WIDTH: f32 = 420.;
/// The room for the sign before the name of a line of what holds: as wide
/// as the cell of a mark, so that a value under its name starts where the
/// name does, behind its mark.
const SIGN_WIDTH: f32 = page_parts::MARK_WIDTH;

/// What the user asks about presets. The owner of the gate carries it out and
/// says what came of it ([`SettingsPage::say_of_presets`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetRequest {
    /// "Apply", with everything the page showed at the click.
    Apply(Box<PresetShown>),
    /// "Save current as…": what holds, as the page showed it.
    Save {
        name: String,
        note: String,
        shown: Preset,
    },
    /// Another name and note for one of the user's.
    Rename {
        id: String,
        name: String,
        note: String,
    },
    Delete {
        id: String,
    },
}

impl EventEmitter<PresetRequest> for SettingsPage {}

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
            // What was said was about another one.
            self.presets_said.clear();
            cx.notify();
        }
    }

    /// Says what came of what the user did here, in the owner's words.
    pub fn say_of_presets(&mut self, lines: Vec<String>, cx: &mut Context<Self>) {
        self.presets_said = lines;
        cx.notify();
    }

    /// The user closes what the page says came of it.
    fn close_presets_said(&mut self, cx: &mut Context<Self>) {
        closing::keep(self.presets_said.join(" "), cx);
        self.presets_said.clear();
        cx.notify();
    }

    /// The key: closes that, or leaves the key to the window.
    pub(super) fn close_message(
        &mut self,
        _: &CloseMessage,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.presets_said.is_empty() {
            cx.propagate();
        } else {
            self.close_presets_said(cx);
        }
    }

    /// What the page says came of it. For tests.
    pub fn presets_said(&self) -> &[String] {
        &self.presets_said
    }

    /// Applies the preset that is compared, as the page shows it. Nothing
    /// before one was looked at.
    fn apply_compared(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = &self.presets else {
            return;
        };
        let compared = shown.compared.as_ref();
        if let Some(shown) = compared.and_then(|id| shown.state.shown(id)) {
            self.presets_said.clear();
            cx.emit(PresetRequest::Apply(Box::new(shown)));
            cx.notify();
        }
    }

    pub(super) fn apply_preset(
        &mut self,
        _: &ApplyPreset,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_compared(cx);
    }

    /// The name and the note as they are typed.
    fn preset_words(&self, cx: &Context<Self>) -> (String, String) {
        let words = [&self.preset_name, &self.preset_note];
        let [name, note] = words.map(|field| field.read(cx).text().trim().to_owned());
        (name, note)
    }

    /// Saves what holds under the name in the field.
    pub(super) fn save_preset(&mut self, cx: &mut Context<Self>) {
        let holds = (self.presets.as_ref()).and_then(|shown| shown.state.posture.as_preset());
        let Some(saved) = holds else {
            return;
        };
        let (name, note) = self.preset_words(cx);
        self.presets_said.clear();
        cx.emit(PresetRequest::Save {
            name,
            note,
            shown: saved.preset,
        });
        cx.notify();
    }

    /// Gives one of the user's the name and the note in the fields.
    fn rename_own(&mut self, id: String, cx: &mut Context<Self>) {
        let (name, note) = self.preset_words(cx);
        self.presets_said.clear();
        cx.emit(PresetRequest::Rename { id, name, note });
        cx.notify();
    }

    fn delete_own(&mut self, id: String, cx: &mut Context<Self>) {
        self.presets_said.clear();
        cx.emit(PresetRequest::Delete { id });
        cx.notify();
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

    /// How the section stands, for its head and for the list of the
    /// sections: whether a preset is chosen, and to be looked at where what
    /// holds differs from the chosen one. Nothing until the owner said what
    /// holds.
    pub(super) fn preset_stands(&self) -> Option<(Status, String)> {
        let state = &self.presets.as_ref()?.state;
        // Which preset is chosen, or that none is, says the line right
        // under the head: the head carries the mark and does not say it a
        // second time. That something differs is the one thing it adds.
        if state.chosen.is_none() {
            return Some((Status::Off, String::new()));
        }
        let mut holding = preset_view::holding(state).into_iter();
        if holding.any(|line| line.preset.is_some()) {
            return Some((Status::Risky, t!("preset.differs").into_owned()));
        }
        Some((Status::On, String::new()))
    }

    /// The section, or nothing until the owner said what holds.
    pub(super) fn preset_rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(shown) = &self.presets else {
            return Vec::new();
        };
        let state = &shown.state;
        let mut rows = vec![
            page_parts::section_head(t!("preset.title").into_owned(), self.preset_stands()),
            div()
                .debug_selector(|| "settings-preset-chosen".into())
                .py(m(PAD_SMALL))
                .text_color(rgb(TEXT))
                .child(state.headline()),
        ];
        rows.extend(
            state
                .waits()
                .map(|waits| prose(waits).debug_selector(|| "settings-preset-waits".into())),
        );
        if let (Some(label), Some(chosen)) = (state.back_label(), state.chosen.clone()) {
            let back = action("settings-preset-back", label, Tone::Plain).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.compare_with(chosen.clone(), cx)),
            );
            rows.push(actions([back]));
        }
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
        // Under its name a value starts where the name does, not at the
        // sign: the mark of its state stands under the sign.
        let access = div().text_color(rgb(TEXT)).child(access.into_owned());
        rows.push(entry_row(
            named("", t!("preset.item_access").into_owned()),
            page_parts::marked(Some(Status::of(shown.enabled)), access),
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
            rows.extend(self.apply_rows(state, compared, cx));
        }
        if !self.presets_said.is_empty() {
            let said = self.presets_said.iter().cloned().enumerate();
            let lines = said.map(|(index, line)| {
                prose(line)
                    .debug_selector(move || format!("settings-preset-said-{index}"))
                    .text_color(rgb(TEXT))
            });
            let close = closing::control(
                "settings-preset-said-close".to_owned(),
                cx.listener(|this, _, _, cx| this.close_presets_said(cx)),
            );
            rows.push(closing::row(div().flex().flex_col().children(lines), close));
        }
        rows.extend(self.not_usable(state, cx));
        rows.extend(self.save_rows(state, cx));
        rows
    }

    /// "Apply", and for one of the user's its name and its end.
    fn apply_rows(&self, state: &PresetsState, id: &PresetId, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(plan) = state.plan(id) else {
            return Vec::new();
        };
        let label = preset_view::apply_label(&plan);
        let apply = action("settings-preset-apply", label, Tone::Primary).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.apply_compared(cx)),
        );
        let mut rows = vec![actions([apply]).pt(m(PARAGRAPH_GAP))];
        if let PresetId::Own(id) = id {
            let (renamed, deleted) = (id.clone(), id.clone());
            let rename = t!("preset.rename").into_owned();
            let rename = action("settings-preset-rename", rename, Tone::Plain).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.rename_own(renamed.clone(), cx)),
            );
            let delete = t!("preset.delete").into_owned();
            let delete = action("settings-preset-delete", delete, Tone::Plain).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.delete_own(deleted.clone(), cx)),
            );
            rows.push(actions([rename, delete]));
            rows.push(prose(t!("preset.rename_how").into_owned()));
            rows.push(prose(t!("preset.delete_changes_nothing").into_owned()));
        }
        rows
    }

    /// The user's presets that cannot be compared, each with why and a way to
    /// delete it. Their names came from a file: data.
    fn not_usable(&self, state: &PresetsState, cx: &mut Context<Self>) -> Vec<Div> {
        let mut rows = Vec::new();
        for (index, listed) in state.own.iter().enumerate() {
            let (name, why) = match &listed.standing {
                OwnStanding::Counts(_) => continue,
                OwnStanding::NotTold(own) => (as_asked(&own.name), t!("preset.vault_locked")),
                OwnStanding::Unconfirmed(own) => (as_asked(&own.name), t!("preset.unconfirmed")),
                OwnStanding::Damaged => (as_asked(&listed.id), t!("preset.damaged")),
            };
            rows.push(prose(format!("{name}: {why}")));
            let id = listed.id.clone();
            let delete = div()
                .id(("settings-preset-delete-own", index))
                .debug_selector(move || format!("settings-preset-delete-{index}"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.delete_own(id.clone(), cx)),
                )
                .child(t!("preset.delete").into_owned());
            rows.push(actions([page::button_look(delete, Tone::Plain, false)]));
        }
        rows
    }

    /// "Save current as…": the values are those under "what holds now"; here
    /// is what of them does not come along.
    fn save_rows(&self, state: &PresetsState, cx: &mut Context<Self>) -> Vec<Div> {
        let mut rows = vec![head(t!("preset.save_as").into_owned())];
        let Some(saved) = state.posture.as_preset() else {
            rows.push(prose(t!("preset.save_not_known").into_owned()));
            return rows;
        };
        if state.own.len() >= MAX_OWN {
            rows.push(prose(t!("preset.save_full", count = MAX_OWN).into_owned()));
            return rows;
        }
        rows.push(prose(t!("preset.save_what").into_owned()));
        if !saved.left_out.is_empty() {
            rows.push(
                prose(t!("preset.save_left_out").into_owned())
                    .debug_selector(|| "settings-preset-left-out".into()),
            );
            let left_out = saved.left_out.into_iter();
            rows.extend(left_out.map(|what| {
                prose(format!("\u{b7} {}", preset_view::left_out_text(what))).pl(m(INDENT))
            }));
        }
        for (name, label, field) in [
            ("name", t!("preset.save_name"), &self.preset_name),
            ("note", t!("preset.save_note"), &self.preset_note),
        ] {
            let field = div()
                .debug_selector(move || format!("settings-preset-field-{name}"))
                .w_full()
                .max_w(m(FIELD_WIDTH))
                .child(field.clone());
            let label = page::cell(FIRST_COLUMN).child(label.into_owned());
            rows.push(
                page_layout::entry(label, field)
                    .gap_x(m(COLUMN_GAP))
                    .py(m(LINE_GAP)),
            );
        }
        let save = action(
            "settings-preset-save",
            t!("preset.save").into_owned(),
            Tone::Plain,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.save_preset(cx)),
        );
        rows.push(actions([save]));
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
            .on_action(cx.listener(Self::apply_preset))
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
                page::long_button_look(button, tone, focused && has_frame)
                    .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
                    .child(div().min_w_0().child(label)),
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
    let consequences = preset_view::consequences(state, &plan);
    rows.extend(consequences.into_iter().enumerate().map(|(index, line)| {
        prose(line).debug_selector(move || format!("settings-preset-consequence-{index}"))
    }));
    rows
}

/// A button of the section, without what it does.
fn action(name: &'static str, label: String, tone: Tone) -> Stateful<Div> {
    let button = div()
        .id(name)
        .debug_selector(move || name.into())
        .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
        .child(div().min_w_0().child(label));
    page::long_button_look(button, tone, false)
}

/// Buttons side by side, wrapping where there is no room.
fn actions(buttons: impl IntoIterator<Item = Stateful<Div>>) -> Div {
    div()
        .py(m(PAD_SMALL))
        .flex()
        .flex_wrap()
        .gap(m(PAD_SMALL))
        .children(buttons)
}

/// One line of what holds, on its hairline. What differs from the preset has
/// a sign before its name and what the preset says under it. Where the line
/// has a state, its mark stands before the value, and what is to be looked
/// at is set in bold; a line without one keeps the room of the mark, so
/// that every value starts at one edge.
fn holding_row(index: usize, holding: Holding) -> Div {
    let sign = if holding.preset.is_some() {
        "\u{2260}"
    } else {
        ""
    };
    let name = named(sign, holding.name);
    let status = holding.status;
    let stands_out = status.is_some_and(Status::stands_out);
    let lines = div()
        .flex()
        .flex_col()
        .child(
            div()
                .debug_selector(move || format!("settings-preset-now-{index}"))
                .text_color(rgb(TEXT))
                .when(stands_out, |now| now.font_weight(FontWeight::BOLD))
                .child(holding.now),
        )
        .children(holding.preset.map(|wanted| {
            div()
                .debug_selector(move || format!("settings-preset-differs-{index}"))
                .text_color(rgb(TEXT_MUTED))
                .child(t!("preset.preset_says", wanted = wanted).into_owned())
        }));
    let row = page_layout::entry(
        page::cell(FIRST_COLUMN).child(name),
        page_parts::marked(status, lines),
    );
    page_parts::ledger(row)
        .debug_selector(move || format!("settings-preset-holds-{index}"))
        .gap_x(m(COLUMN_GAP))
        .py(m(LINE_GAP))
}

/// A name behind the room for its sign: also its further lines start where the
/// first one does.
fn named(sign: &'static str, name: String) -> Div {
    div()
        .flex()
        .child(div().flex_none().w(m(SIGN_WIDTH)).child(sign))
        .child(
            div()
                .debug_selector(|| "settings-preset-name".into())
                .flex_1()
                .min_w_0()
                .child(name),
        )
}

/// The name of a part of the section, on its hairline.
fn head(name: String) -> Div {
    page_parts::group(name).mb(m(PAD_SMALL))
}

fn prose(text: String) -> Div {
    page::note(text).max_w(m(READING_WIDTH)).py(m(LINE_GAP))
}
