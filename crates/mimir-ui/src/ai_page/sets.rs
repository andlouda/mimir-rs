//! The part of the page "AI" about sets of approvals (`docs/SPEC.md`,
//! "Freigabe-Sets"): every set with what it allows in plain words, making a
//! new one, taking one from a file and writing one into a file. Where a set
//! is on is switched at the panes, further up.
//!
//! The page decides nothing: it asks, and shows what the gate says
//! afterwards. A set from a file is shown with all of its rules before the
//! action that confirms it, and what is confirmed is what was shown.

use std::path::PathBuf;

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div, Window};
use mimir_core::access::ListedSet;
use mimir_core::seal::SealState;
use mimir_core::sets::SetRule;
use rust_i18n::t;

use super::{
    as_asked, as_data, block, prose, Act, AiPage, AiPageEvent, Button, PaneControl, PaneRow, Stop,
    Switch, Tone,
};
use crate::page_layout::{explained, ENTRY_GAP, LINE_GAP, PARAGRAPH_GAP};
use crate::theme::{m, PAD, PAD_SMALL, TEXT};

/// How wide a field gets at most.
const FIELD_WIDTH: f32 = 420.;

/// What the page offers at a set.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum SetControl {
    /// The user has seen the rules of a set from a file and says yes.
    Confirm,
    /// Into the file named in the field.
    Export,
    Remove,
}

/// What a set is called: the one that comes with Mimir in the language of the
/// interface, the user's as data.
pub fn set_name(listed: &ListedSet) -> String {
    if listed.set.is_built_in() {
        t!("ai.set_review").into_owned()
    } else {
        as_data(&listed.set.set.name)
    }
}

/// What a rule of a set lets run, in one line. The words are data.
pub fn rule_text(rule: &SetRule) -> String {
    let words = as_asked(&rule.words.join(" "));
    match &rule.only {
        None => t!("ai.set_rule_any", words = words).into_owned(),
        Some(shape) if shape.options.is_empty() && !shape.paths => {
            t!("ai.set_rule_bare", words = words).into_owned()
        }
        Some(shape) if shape.paths => t!(
            "ai.set_rule_names",
            words = words,
            options = as_asked(&shape.options.join(" "))
        )
        .into_owned(),
        Some(shape) => t!(
            "ai.set_rule_options",
            words = words,
            options = as_asked(&shape.options.join(" "))
        )
        .into_owned(),
    }
}

impl AiPage {
    /// Whether sets can be changed now: not while the vault has to be opened
    /// first.
    fn sets_change(&self) -> bool {
        self.switchable() && !self.state.seals.is_some_and(SealState::waits_for_vault)
    }

    /// What was typed into the field for a path, `~/` written out.
    fn typed_path(&self, cx: &Context<Self>) -> Option<PathBuf> {
        let typed = self.set_path.read(cx).text().trim().to_owned();
        if let Some(below) = typed.strip_prefix("~/") {
            return Some(PathBuf::from(std::env::var_os("HOME")?).join(below));
        }
        let path = PathBuf::from(typed);
        path.is_absolute().then_some(path)
    }

    /// Does what an action of this part asks for.
    pub(super) fn act_on_sets(&mut self, act: Act, cx: &mut Context<Self>) {
        if !self.sets_change() {
            return;
        }
        match act {
            Act::AddSet => {
                let name = self.set_name.read(cx).text().trim().to_owned();
                if !name.is_empty() {
                    cx.emit(AiPageEvent::SetAdded(name));
                    self.set_name.update(cx, |field, cx| field.set_text("", cx));
                }
            }
            Act::ImportSet => {
                if let Some(path) = self.typed_path(cx) {
                    cx.emit(AiPageEvent::SetImportRequested(path));
                }
            }
            // The set the user saw in that row, as it was shown.
            Act::Set(row, control) => {
                let Some(shown) = self.shown_sets.get(row).cloned() else {
                    return;
                };
                let id = shown.set.id;
                match control {
                    SetControl::Confirm => {
                        cx.emit(AiPageEvent::SetConfirmed(id, Box::new(shown.set.set)));
                    }
                    SetControl::Export => {
                        if let Some(path) = self.typed_path(cx) {
                            cx.emit(AiPageEvent::SetExportRequested(id, path));
                        }
                    }
                    SetControl::Remove => cx.emit(AiPageEvent::SetRemoved(id)),
                }
            }
            Act::RemoveSetRule(row, rule) => {
                let shown = self.shown_sets.get(row).and_then(|shown| {
                    let rule = shown.set.set.rules.get(rule)?;
                    Some((shown.set.id.clone(), rule.id.clone()))
                });
                if let Some((set, rule)) = shown {
                    cx.emit(AiPageEvent::SetRuleRemoved { set, rule });
                }
            }
            _ => {}
        }
    }

    /// A set switched at a pane: named by its row among the sets that were
    /// shown.
    pub(super) fn toggle_pane_set(&self, pane: u64, row: usize, cx: &mut Context<Self>) {
        let Some(shown) = self.shown_sets.get(row) else {
            return;
        };
        let set = shown.set.id.clone();
        let on = self
            .state
            .pane_sets
            .get(&pane)
            .is_some_and(|sets| sets.on.contains(&set));
        if self.sets_change() && (on || shown.counts) {
            cx.emit(AiPageEvent::PaneSetToggled { pane, set, on: !on });
        }
    }

    /// The switches of the sets at a pane an AI may run commands in, and that
    /// the profile of its host switched them on where that is so. Nothing
    /// while no set could be switched.
    pub(super) fn pane_set_switches(
        &mut self,
        row: &PaneRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.sets_change() || self.state.sets.is_empty() {
            return None;
        }
        let pane = row.pane;
        let now = self.state.pane_sets.get(&pane).cloned().unwrap_or_default();
        let mut switches = Vec::new();
        for (index, listed) in self.state.sets.clone().iter().enumerate() {
            if !listed.counts {
                continue;
            }
            let switch = self.switch(
                Switch {
                    stop: Stop::Pane(pane, PaneControl::Set(index)),
                    act: Act::Pane(pane, PaneControl::Set(index)),
                    selector: "ai-pane-set",
                    label: set_name(listed),
                    on: now.on.contains(&listed.set.id),
                },
                window,
                cx,
            );
            switches.push(
                div()
                    .id(("ai-pane-set", pane as usize * 64 + index))
                    .debug_selector(move || format!("ai-pane-{pane}-set-{index}"))
                    .flex()
                    .min_w_0()
                    .max_w_full()
                    .child(switch),
            );
        }
        let by_profile = (now.by_profile && !now.on.is_empty()).then(|| {
            prose(t!("ai.pane_sets_profile").into_owned())
                .debug_selector(move || format!("ai-pane-{pane}-sets-profile"))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .child(div().child(t!("ai.pane_sets_title").into_owned()))
                .children(by_profile)
                // The marks of the switches stand at the edge of the text.
                .child(
                    div()
                        .ml(m(-PAD))
                        .flex()
                        .flex_wrap()
                        .gap_x(m(PAD))
                        .children(switches),
                ),
        )
    }

    /// The part about sets. Nothing where the owner named none.
    pub(super) fn set_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.sets.is_empty() {
            return;
        }
        self.section(blocks, t!("ai.sets_title").into_owned());
        let what = explained("ai-sets-more", &t!("ai.sets_what"), &self.layout, cx);
        self.push(blocks, block().child(what));
        // What no set gives is a limit: it stands whole.
        self.push(
            blocks,
            block()
                .mt(m(PARAGRAPH_GAP))
                .child(prose(t!("ai.sets_never").into_owned())),
        );
        let change = self.sets_change();
        if !change {
            let waits = prose(t!("ai.sets_wait").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-sets-wait".into());
            self.push(blocks, block().mt(m(PARAGRAPH_GAP)).child(waits));
        }
        for (row, listed) in self.state.sets.clone().iter().enumerate() {
            self.set_block(blocks, row, listed, change, window, cx);
        }
        if change {
            self.new_set_blocks(blocks, window, cx);
        }
    }

    /// One set: its name, what holds for it, its rules and its actions.
    fn set_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        row: usize,
        listed: &ListedSet,
        change: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let own = !listed.set.is_built_in();
        let set = &listed.set.set;
        let says = if !own {
            Some(t!("ai.set_review_what").into_owned())
        } else if set.unconfirmed {
            Some(t!("ai.set_from_file").into_owned())
        } else if !listed.counts && change {
            Some(t!("ai.set_without_seal").into_owned())
        } else if set.rules.is_empty() {
            Some(t!("ai.set_empty").into_owned())
        } else {
            None
        };
        let described = (!set.description.is_empty()).then(|| prose(as_asked(&set.description)));
        let head = block()
            .mt(m(ENTRY_GAP))
            .debug_selector(move || format!("ai-set-{row}"))
            .flex()
            .flex_col()
            .child(div().text_color(rgb(TEXT)).child(set_name(listed)))
            .children(described)
            .children(
                says.map(|says| prose(says).debug_selector(move || format!("ai-set-{row}-says"))),
            );
        self.push(blocks, head);
        for (index, rule) in set.rules.iter().enumerate() {
            let remove = (own && change && listed.counts).then(|| {
                self.button(
                    Button {
                        stop: Stop::SetRule(row, index),
                        act: Act::RemoveSetRule(row, index),
                        selector: "ai-set-rule-remove",
                        label: t!("ai.permission_remove").into_owned(),
                        tone: Tone::Quiet,
                    },
                    window,
                    cx,
                )
            });
            let line = block()
                .mt(m(LINE_GAP))
                .debug_selector(move || format!("ai-set-{row}-rule-{index}"))
                .flex()
                .items_start()
                .justify_between()
                .gap(m(PAD))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(crate::page::whole_options(&rule_text(rule))),
                )
                .children(remove);
            self.push(blocks, line);
        }
        if !change {
            return;
        }
        let mut offered = Vec::new();
        if set.unconfirmed {
            offered.push((
                SetControl::Confirm,
                "ai-set-confirm",
                t!("ai.set_confirm").into_owned(),
            ));
        }
        offered.push((
            SetControl::Export,
            "ai-set-export",
            t!("ai.set_export").into_owned(),
        ));
        if own {
            offered.push((
                SetControl::Remove,
                "ai-set-remove",
                t!("ai.set_remove").into_owned(),
            ));
        }
        let actions: Vec<_> = offered
            .into_iter()
            .map(|(control, selector, label)| {
                let tone = if control == SetControl::Confirm {
                    Tone::Main
                } else {
                    Tone::Quiet
                };
                let action = self.button(
                    Button {
                        stop: Stop::Set(row, control),
                        act: Act::Set(row, control),
                        selector,
                        label,
                        tone,
                    },
                    window,
                    cx,
                );
                div()
                    .debug_selector(move || format!("{selector}-{row}"))
                    .flex()
                    .child(action)
            })
            .collect();
        let line = block().child(
            div()
                // The labels stand at the edge of the text, and where the
                // first action has a frame that is seen, the frame does.
                .when(!set.unconfirmed, |row| row.ml(m(-PAD)))
                .flex()
                .flex_wrap()
                .gap_x(m(PAD_SMALL))
                .children(actions),
        );
        self.push(blocks, line);
    }

    /// Making a set, and the file one comes from or goes into.
    fn new_set_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        for (stop, act, selector, label, what, action) in [
            (
                Stop::SetName,
                Act::AddSet,
                "ai-set-add",
                t!("ai.set_name"),
                t!("ai.set_name_what"),
                t!("ai.set_add"),
            ),
            (
                Stop::SetPath,
                Act::ImportSet,
                "ai-set-import",
                t!("ai.set_path"),
                t!("ai.set_path_what"),
                t!("ai.set_import"),
            ),
        ] {
            // The field takes its place in the order of Tab before its
            // action.
            self.order.push(stop);
            let field = if stop == Stop::SetName {
                self.set_name.clone()
            } else {
                self.set_path.clone()
            };
            let button_stop = if stop == Stop::SetName {
                Stop::SetAdd
            } else {
                Stop::SetImport
            };
            let button = self.button(
                Button {
                    stop: button_stop,
                    act,
                    selector,
                    label: action.into_owned(),
                    tone: Tone::Framed,
                },
                window,
                cx,
            );
            let line = block()
                .mt(m(ENTRY_GAP))
                .flex()
                .flex_col()
                .gap(m(PAD_SMALL))
                .child(div().text_color(rgb(TEXT)).child(label.into_owned()))
                .child(prose(what.into_owned()))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(m(PAD))
                        .child(
                            div()
                                .debug_selector(move || format!("{selector}-field"))
                                .flex_1()
                                .min_w_0()
                                .max_w(m(FIELD_WIDTH))
                                .child(field),
                        )
                        .child(button),
                );
            self.push(blocks, line);
        }
    }
}
