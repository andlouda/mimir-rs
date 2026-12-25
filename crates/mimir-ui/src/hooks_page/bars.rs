//! The part of the page "Hooks" about bar lists (`docs/SPEC.md`, "Was der
//! prüfende Hook auf einem Host tut"): the one that comes with Mimir, and the
//! user's own, made, named and changed here. Which one a host has is chosen
//! in its SSH profile.
//!
//! The page decides nothing: it asks ([`BarChange`]), and shows what the gate
//! says afterwards ([`HooksPage::set_bars`]).
//!
//! A list stands as its words, the way it is read; one at a time opens for
//! changes, and its rules are controls then. Putting a rule in only bars
//! more and is done at once. Taking one out, or a whole list, lets something
//! through: the page asks first, and names what goes.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div, Entity, Focusable, Subscription};
use mimir_core::access::{BarStanding, ListedBar, LocalHookMode};
use mimir_core::bar_sets::{destructive, rule_of, DELETED_REF, PIPE};
use rust_i18n::t;

use super::{
    control, field_row, marked, prose_row, value_row, HooksPage, HooksPageEvent, Stop, TabStops,
    COLUMN_GAP, FAILED_MARK, KEPT_MARK,
};
use crate::ai_page::as_data;
use crate::page::{self, Tone};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{m, PAD, PAD_SMALL, TEXT, TEXT_FAINT, TEXT_MUTED};

/// What the page asks of the gate about bar lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BarChange {
    /// A new list of this name, a copy of the one of Mimir.
    ListAdded(String),
    ListNamed {
        list: String,
        name: String,
    },
    ListRemoved(String),
    RuleAdded {
        list: String,
        rule: Vec<String>,
    },
    RuleRemoved {
        list: String,
        rule: Vec<String>,
    },
    /// The checking hook of this machine decides nothing but this bar list,
    /// or with `None` the one of Mimir.
    LocalOnlyBar(Option<String>),
    /// The checking hook of this machine asks at dangers again.
    LocalAsks,
}

/// What the page shows of bar lists, as the gate says it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BarsView {
    /// The gate runs: without it no list can be shown or changed.
    pub known: bool,
    /// The vault has to be opened before anything is taken out.
    pub waits: bool,
    pub lists: Vec<ListedBar>,
    /// What the checking hook of this machine does.
    pub local: LocalHookMode,
    /// How many agents of panes on this machine said last that they run with
    /// permissions bypassed.
    pub local_bypassing: usize,
}

/// A control of this part. A list is named by its place among those shown,
/// a rule by its place in the open one; what is taken out is named by the
/// question that stands, never counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum BarStop {
    Open(usize),
    Rule(usize),
    Remove,
    Yes,
    No,
    RuleField,
    AddRule,
    NameField,
    Rename,
    NewField,
    AddList,
    /// What the hook of this machine does: ask, only bar by the list of
    /// Mimir, or by one of the user's, by its place.
    LocalAsks,
    LocalMimir,
    LocalList(usize),
}

/// What the page asks before it lets something through.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asking {
    Rule(Vec<String>),
    List,
}

/// The state of this part between frames.
pub(super) struct BarsPart {
    view: BarsView,
    /// The list that is open for changes, by its id.
    open: Option<String>,
    asking: Option<Asking>,
    /// What stands in the field for a rule is none.
    no_rule: bool,
    rule: Entity<TextField>,
    name: Entity<TextField>,
    new: Entity<TextField>,
    _events: Vec<Subscription>,
}

impl BarsPart {
    pub(super) fn new(stops: &mut TabStops, cx: &mut Context<HooksPage>) -> Self {
        let mut events = Vec::new();
        let mut field = |stop: BarStop, does: BarStop, cx: &mut Context<HooksPage>| {
            let field = cx.new(TextField::new);
            events.push(cx.subscribe(
                &field,
                move |this: &mut HooksPage, _, event: &TextFieldEvent, cx| match event {
                    TextFieldEvent::Submitted => this.bar_pressed(does, cx),
                    TextFieldEvent::Cancelled => this.close_bar(cx),
                    TextFieldEvent::Changed => {
                        this.bars.no_rule = false;
                        cx.notify();
                    }
                },
            ));
            stops
                .handles
                .insert(Stop::Bar(stop), field.focus_handle(cx));
            field
        };
        let rule = field(BarStop::RuleField, BarStop::AddRule, cx);
        let name = field(BarStop::NameField, BarStop::Rename, cx);
        let new = field(BarStop::NewField, BarStop::AddList, cx);
        Self {
            view: BarsView::default(),
            open: None,
            asking: None,
            no_rule: false,
            rule,
            name,
            new,
            _events: events,
        }
    }

    pub(super) fn field(&self, stop: BarStop) -> Option<&Entity<TextField>> {
        match stop {
            BarStop::RuleField => Some(&self.rule),
            BarStop::NameField => Some(&self.name),
            BarStop::NewField => Some(&self.new),
            _ => None,
        }
    }

    /// The rules the hook of this machine bars by, where it decides nothing
    /// else and that counts.
    pub(super) fn local_bar(&self) -> Option<&[Vec<String>]> {
        let local = &self.view.local;
        (local.says.is_some() && local.counts).then_some(local.bar.as_slice())
    }

    /// Whether there is a gate to say anything of bar lists.
    pub(super) fn known(&self) -> bool {
        self.view.known
    }

    pub(super) fn waits(&self) -> bool {
        self.view.waits
    }

    fn opened(&self) -> Option<&ListedBar> {
        let open = self.open.as_ref()?;
        self.view.lists.iter().find(|list| list.id == *open)
    }

    /// Whether a rule may be taken out of this list now.
    fn gives(&self, list: &ListedBar) -> bool {
        !self.view.waits && list.standing == BarStanding::Stands
    }

    /// Whether the list may be deleted now: also one that is sealed and of no
    /// use, which nothing else can be done with.
    fn goes(&self, list: &ListedBar) -> bool {
        self.gives(list) || (!self.view.waits && list.standing == BarStanding::Unusable)
    }
}

/// A rule of a bar list as the page writes it. Its words are data.
pub fn bar_rule_text(rule: &[String]) -> String {
    if rule == [PIPE] {
        return t!("hooks.bar_pipe").into_owned();
    }
    // The marker for a deletion on the remote is a word of Mimir's own: what
    // stands there in a command is a colon with the name of a branch.
    let words: Vec<String> = rule
        .iter()
        .map(|word| match word.as_str() {
            DELETED_REF => t!("hooks.bar_deleted_ref").into_owned(),
            word => word.to_owned(),
        })
        .collect();
    as_data(&words.join(" "))
}

impl HooksPage {
    /// What is true of bar lists now. A question stays only while what it
    /// names is there.
    pub fn set_bars(&mut self, view: BarsView, cx: &mut Context<Self>) {
        if self.bars.view == view {
            return;
        }
        self.bars.view = view;
        let stands = match (&self.bars.asking, self.bars.opened()) {
            (Some(Asking::Rule(rule)), Some(list)) => list.rules.contains(rule),
            (Some(Asking::List), Some(_)) => true,
            _ => false,
        };
        if !stands {
            self.bars.asking = None;
        }
        if self.bars.opened().is_none() {
            self.bars.open = None;
        }
        cx.notify();
    }

    fn close_bar(&mut self, cx: &mut Context<Self>) {
        self.bars.open = None;
        self.bars.asking = None;
        self.bars.no_rule = false;
        cx.notify();
    }

    /// A control of this part was used.
    pub(super) fn bar_pressed(&mut self, stop: BarStop, cx: &mut Context<Self>) {
        let typed =
            |field: &Entity<TextField>, cx: &Context<Self>| field.read(cx).text().trim().to_owned();
        let change = match stop {
            BarStop::Open(index) => {
                let Some(list) = self.bars.view.lists.get(index) else {
                    return;
                };
                if self.bars.open.as_ref() == Some(&list.id) {
                    self.close_bar(cx);
                    return;
                }
                let (id, name) = (list.id.clone(), list.name.clone());
                self.close_bar(cx);
                self.bars.open = Some(id);
                self.bars
                    .name
                    .update(cx, |field, cx| field.set_text(name, cx));
                self.bars
                    .rule
                    .update(cx, |field, cx| field.set_text("", cx));
                None
            }
            BarStop::Rule(index) => {
                let list = self.bars.opened().filter(|list| self.bars.gives(list));
                let rule = list.and_then(|list| list.rules.get(index)).cloned();
                self.bars.asking = rule.map(Asking::Rule);
                None
            }
            BarStop::Remove => {
                if self.bars.opened().is_some_and(|list| self.bars.goes(list)) {
                    self.bars.asking = Some(Asking::List);
                }
                None
            }
            BarStop::No => {
                self.bars.asking = None;
                None
            }
            BarStop::Yes => {
                let list = self.bars.opened().map(|list| list.id.clone());
                match (self.bars.asking.take(), list) {
                    (Some(Asking::Rule(rule)), Some(list)) => {
                        Some(BarChange::RuleRemoved { list, rule })
                    }
                    (Some(Asking::List), Some(list)) => Some(BarChange::ListRemoved(list)),
                    _ => None,
                }
            }
            BarStop::AddRule => {
                let rule = rule_of(&typed(&self.bars.rule, cx));
                self.bars.no_rule = rule.is_none();
                // Sent also for one the list shows already: its removal may
                // still wait for its turn, and then this is the later word
                // (finding M1.1 of the review of the fixes of 25 December 2026).
                let change =
                    self.bars
                        .opened()
                        .zip(rule)
                        .map(|(list, rule)| BarChange::RuleAdded {
                            list: list.id.clone(),
                            rule,
                        });
                if change.is_some() {
                    self.bars
                        .rule
                        .update(cx, |field, cx| field.set_text("", cx));
                }
                change
            }
            BarStop::Rename => {
                let name = typed(&self.bars.name, cx);
                let list = self.bars.opened().filter(|list| self.bars.gives(list));
                list.filter(|list| !name.is_empty() && list.name != name)
                    .map(|list| BarChange::ListNamed {
                        list: list.id.clone(),
                        name: name.clone(),
                    })
            }
            BarStop::AddList => {
                let name = typed(&self.bars.new, cx);
                (!name.is_empty()).then(|| {
                    self.bars.new.update(cx, |field, cx| field.set_text("", cx));
                    BarChange::ListAdded(name)
                })
            }
            // Always, whatever the page shows: "only bar" may still wait for
            // its turn (finding M1.2 of the same review). What takes is never
            // left out by what a page has seen.
            BarStop::LocalAsks => Some(BarChange::LocalAsks),
            BarStop::LocalMimir | BarStop::LocalList(_) => {
                let list = match stop {
                    BarStop::LocalList(index) => match self.bars.view.lists.get(index) {
                        Some(list) => Some(list.id.clone()),
                        None => return,
                    },
                    _ => None,
                };
                let now = self.bars.view.local.says.as_ref();
                let other = now.is_none_or(|now| now.bar_set != list);
                (other && !self.bars.view.waits).then_some(BarChange::LocalOnlyBar(list))
            }
            // A field takes the keyboard by its own click.
            BarStop::RuleField | BarStop::NameField | BarStop::NewField => None,
        };
        if let Some(change) = change {
            cx.emit(HooksPageEvent::Bars(change));
        }
        cx.notify();
    }

    /// What the checking hook of this machine does, and the choice of it,
    /// with the rest about this machine. Nothing where the gate does not
    /// run: the hook asks then.
    pub(super) fn local_mode_blocks(
        &self,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let view = &self.bars.view;
        if !view.known {
            return;
        }
        let says = view.local.says.as_ref();
        let text = match says {
            None => t!("hooks.mode_ask"),
            Some(_) if view.local.counts => t!("hooks.local_only_bar"),
            Some(_) if view.waits => t!("hooks.local_waits"),
            Some(_) => t!("hooks.local_unsealed"),
        };
        stops.push(
            blocks,
            false,
            value_row(t!("hooks.mode").into_owned(), text.into_owned())
                .mt(m(PAD))
                .debug_selector(|| "hooks-local-mode".into()),
        );
        // What could be chosen now: asking always, only bar with the vault
        // open and a list that carries its seal.
        let mut offered = vec![(
            BarStop::LocalAsks,
            "hooks-local-asks".to_owned(),
            t!("hooks.local_ask").into_owned(),
            says.is_none(),
        )];
        if !view.waits {
            let chosen = says.map(|says| says.bar_set.as_deref());
            offered.push((
                BarStop::LocalMimir,
                "hooks-local-bar-mimir".to_owned(),
                t!("hooks.local_bar", list = t!("hooks.bar_mimir")).into_owned(),
                chosen == Some(None),
            ));
            for (index, list) in view.lists.iter().enumerate() {
                let on = chosen == Some(Some(list.id.as_str()));
                if on || list.standing == BarStanding::Stands {
                    offered.push((
                        BarStop::LocalList(index),
                        format!("hooks-local-bar-{index}"),
                        t!("hooks.local_bar", list = as_data(&list.name)).into_owned(),
                        on,
                    ));
                }
            }
        }
        let mut row = div().mt(m(PAD_SMALL)).flex().flex_wrap().gap(m(PAD));
        for (stop, selector, label, on) in offered {
            let tone = if on { Tone::Primary } else { Tone::Plain };
            row = row.child(control(stops, Stop::Bar(stop), selector, label, tone, cx));
        }
        stops.push(blocks, false, row);
        stops.push(
            blocks,
            false,
            prose_row(t!("hooks.local_help").into_owned()),
        );
        let mode = if view.local.counts {
            mimir_proto::ssh::HookMode::OnlyBar
        } else {
            mimir_proto::ssh::HookMode::AskAtDangers
        };
        if let Some(warning) = super::host::bypass_block(mode, view.local_bypassing) {
            let warning = warning.debug_selector(|| "hooks-local-bypass".into());
            stops.push(blocks, false, warning);
        }
    }

    /// The part, after the hosts whose hooks use it. Nothing where the gate
    /// does not run.
    pub(super) fn bar_blocks(
        &self,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let view = &self.bars.view;
        if !view.known {
            return;
        }
        stops.push(
            blocks,
            false,
            page::section(t!("hooks.bars_title").into_owned())
                .debug_selector(|| "hooks-bars".into()),
        );
        stops.push(blocks, false, prose_row(t!("hooks.bars_what").into_owned()));
        let own = list_head(t!("hooks.bar_mimir").into_owned())
            .child(rules_line(&destructive()).debug_selector(|| "hooks-bar-mimir".into()));
        stops.push(blocks, false, own);
        for (index, list) in view.lists.iter().enumerate() {
            self.bar_block(index, list, stops, blocks, cx);
        }
        stops.order.push(Stop::Bar(BarStop::NewField));
        let field = field_row("bar-new", t!("hooks.bar_new").into_owned(), &self.bars.new);
        let add = control(
            stops,
            Stop::Bar(BarStop::AddList),
            "hooks-bar-add".to_owned(),
            t!("hooks.bar_add").into_owned(),
            Tone::Plain,
            cx,
        );
        stops.push(blocks, false, field.mt(m(PAD)).child(add));
        stops.push(
            blocks,
            false,
            prose_row(t!("hooks.bar_new_help").into_owned()),
        );
    }

    /// One list of the user's: its name with the action that opens it, how
    /// its seal stands, and its rules.
    fn bar_block(
        &self,
        index: usize,
        list: &ListedBar,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let open = self.bars.open.as_ref() == Some(&list.id);
        let toggle = control(
            stops,
            Stop::Bar(BarStop::Open(index)),
            format!("hooks-bar-{index}-open"),
            if open {
                t!("hooks.bar_close").into_owned()
            } else {
                t!("hooks.bar_change").into_owned()
            },
            Tone::Plain,
            cx,
        );
        let head = div()
            .mt(m(PAD))
            .debug_selector(move || format!("hooks-bar-{index}"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD))
            .child(
                div()
                    .min_w_0()
                    .text_color(rgb(TEXT))
                    .child(as_data(&list.name)),
            )
            .child(toggle);
        stops.push(blocks, false, head);
        if list.standing == BarStanding::Waits {
            stops.push(
                blocks,
                false,
                marked(KEPT_MARK, t!("hooks.bar_waits").into_owned())
                    .max_w(m(super::PROSE_WIDTH))
                    .text_color(rgb(TEXT))
                    .debug_selector(move || format!("hooks-bar-{index}-waits")),
            );
        }
        if !open {
            let rules =
                rules_line(&list.rules).debug_selector(move || format!("hooks-bar-{index}-rules"));
            stops.push(blocks, false, rules);
            return;
        }
        self.open_bar_blocks(list, stops, blocks, cx);
    }

    /// The open list: its rules, each a control where it can be taken out,
    /// the question that stands, and the fields.
    fn open_bar_blocks(
        &self,
        list: &ListedBar,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let gives = self.bars.gives(list);
        let mut rules = opened_block().flex_row().flex_wrap().gap(m(PAD_SMALL));
        if gives {
            for (index, rule) in list.rules.iter().enumerate() {
                let asked = self.bars.asking == Some(Asking::Rule(rule.clone()));
                rules = rules.child(control(
                    stops,
                    Stop::Bar(BarStop::Rule(index)),
                    format!("hooks-bar-rule-{index}"),
                    bar_rule_text(rule),
                    if asked { Tone::Primary } else { Tone::Plain },
                    cx,
                ));
            }
        } else {
            rules = rules.child(rules_line(&list.rules));
        }
        stops.push(blocks, false, rules);
        let says = if self.bars.view.waits {
            t!("hooks.bar_locked")
        } else if gives {
            t!("hooks.bar_rule_help")
        } else if list.standing == BarStanding::Unusable {
            t!("hooks.bar_unusable")
        } else {
            t!("hooks.bar_confirm_first")
        };
        stops.push(
            blocks,
            false,
            opened_block()
                .child(div().max_w(m(super::PROSE_WIDTH)).child(says.into_owned()))
                .debug_selector(|| "hooks-bar-says".into()),
        );
        if let Some(asking) = &self.bars.asking {
            let (question, yes) = match asking {
                Asking::Rule(rule) => (
                    t!("hooks.bar_ask_rule", rule = bar_rule_text(rule)),
                    t!("hooks.bar_take_rule"),
                ),
                Asking::List => (
                    t!("hooks.bar_ask_list", name = as_data(&list.name)),
                    t!("hooks.bar_take_list"),
                ),
            };
            let no = control(
                stops,
                Stop::Bar(BarStop::No),
                "hooks-bar-no".to_owned(),
                t!("hooks.bar_keep").into_owned(),
                Tone::Plain,
                cx,
            );
            let yes = control(
                stops,
                Stop::Bar(BarStop::Yes),
                "hooks-bar-yes".to_owned(),
                yes.into_owned(),
                Tone::Plain,
                cx,
            );
            let line = opened_block()
                .debug_selector(|| "hooks-bar-asks".into())
                .gap(m(PAD_SMALL))
                .child(
                    div()
                        .max_w(m(super::PROSE_WIDTH))
                        .text_color(rgb(TEXT))
                        .child(question.into_owned()),
                )
                .child(div().flex().flex_wrap().gap(m(PAD)).child(no).child(yes));
            stops.push(blocks, false, line);
        }
        stops.order.push(Stop::Bar(BarStop::RuleField));
        let add = control(
            stops,
            Stop::Bar(BarStop::AddRule),
            "hooks-bar-rule-add".to_owned(),
            t!("hooks.bar_rule_add").into_owned(),
            Tone::Plain,
            cx,
        );
        let field = field_row(
            "bar-rule",
            t!("hooks.bar_rule").into_owned(),
            &self.bars.rule,
        );
        stops.push(blocks, false, opened_block().child(field.child(add)));
        if self.bars.no_rule {
            stops.push(
                blocks,
                false,
                opened_block().child(
                    marked(FAILED_MARK, t!("hooks.bar_no_rule").into_owned())
                        .max_w(m(super::PROSE_WIDTH))
                        .text_color(rgb(TEXT))
                        .debug_selector(|| "hooks-bar-no-rule".into()),
                ),
            );
        }
        if gives {
            stops.order.push(Stop::Bar(BarStop::NameField));
            let rename = control(
                stops,
                Stop::Bar(BarStop::Rename),
                "hooks-bar-rename".to_owned(),
                t!("hooks.bar_rename").into_owned(),
                Tone::Plain,
                cx,
            );
            let field = field_row(
                "bar-name",
                t!("hooks.bar_name").into_owned(),
                &self.bars.name,
            );
            stops.push(blocks, false, opened_block().child(field.child(rename)));
        }
        if self.bars.goes(list) {
            let remove = control(
                stops,
                Stop::Bar(BarStop::Remove),
                "hooks-bar-remove".to_owned(),
                t!("hooks.bar_remove").into_owned(),
                Tone::Plain,
                cx,
            );
            stops.push(
                blocks,
                false,
                opened_block().child(div().flex().child(remove)),
            );
        }
    }
}

/// The name of a list, with room above it.
fn list_head(name: String) -> Div {
    div()
        .mt(m(PAD))
        .flex()
        .flex_col()
        .child(div().text_color(rgb(TEXT)).child(name))
}

/// The rules of a list in one text, as it is read.
fn rules_line(rules: &[Vec<String>]) -> Div {
    let rules: Vec<String> = rules.iter().map(|rule| bar_rule_text(rule)).collect();
    div()
        .min_w_0()
        .max_w(m(super::PROSE_WIDTH))
        .text_color(rgb(TEXT_MUTED))
        .child(rules.join(", "))
}

/// What belongs to the open list stands behind one line, as the form of a
/// hook does.
fn opened_block() -> Div {
    div()
        .ml(m(COLUMN_GAP))
        .pl(m(PAD))
        .py(m(PAD_SMALL))
        .border_l_1()
        .border_color(rgb(TEXT_FAINT))
        .flex()
        .flex_col()
}
