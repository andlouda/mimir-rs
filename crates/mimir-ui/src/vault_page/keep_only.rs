//! The form that keeps only the ways that are here (`docs/SPEC.md`, "Nur
//! behalten, was da ist"): with one way in the user removes every way that
//! is gone, and sets a new master password with it if they want one.
//!
//! What stays is what proves itself: the master password that is typed here,
//! and each hardware key that has answered for a new key of the vault (here
//! in the form, or in the section "A new key for the vault"; one key at the
//! port at a time). All
//! others go, each named before. The action is not there while the core
//! would refuse what is left; the form says what is missing instead.

use gpui::{div, prelude::*, rgb, AnyElement, App, Context, Window};
use mimir_proto::{KeyStatus, VaultLayout, VaultWay, VaultWayKind};
use rust_i18n::t;

use super::{
    block, form_row, form_sentence, rule_line, said, value_column, way_kind_text, Act, Button,
    Ends, Form, Place, Problem, ProofBy, Stop, Tone, VaultPage,
};
use crate::ai_page::as_asked;
use crate::theme::{m, PAD, PAD_SMALL, TEXT};

/// What becomes of a way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// It stays as it is: it proves itself.
    Stays,
    /// The way of the master password stays, with the new one.
    Renewed,
    Goes,
}

/// Why the act cannot be done as things stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lack {
    /// The key that is to prove has not answered for a new key yet, so it
    /// would go itself.
    ProvingKey,
    /// Every way stays.
    NothingGoes,
    /// One key alone would be left.
    OneKey,
    /// The keys that would be left are not known to be different devices.
    NotApart,
}

/// What the form would do as it is filled in now.
pub(super) struct Plan {
    fates: Vec<Fate>,
    /// The ids of the ways that go, in the order of the list.
    pub(super) drop: Vec<String>,
    lack: Option<Lack>,
}

impl Plan {
    /// Whether the core would take it, as far as the page can tell.
    pub(super) fn can_be_done(&self) -> bool {
        self.lack.is_none()
    }
}

impl VaultPage {
    /// Whether this key has answered for a new key of the vault.
    fn has_answered(&self, way: &VaultWay) -> bool {
        self.health
            .as_ref()
            .is_some_and(|health| health.keys_answered.contains(&way.id))
    }

    /// The first key that has answered, for the form in which only such a
    /// key can prove.
    pub(super) fn first_that_answered(&self) -> Option<&VaultWay> {
        if !matches!(self.shown_form(), Some(Form::KeepOnly)) {
            return None;
        }
        self.key_ways().find(|way| self.has_answered(way))
    }

    /// Whether there is anything to keep or to leave: an open vault of
    /// today's format with more than one way.
    pub(super) fn can_keep_only(&self, open: bool) -> bool {
        let current = self
            .health
            .as_ref()
            .is_some_and(|health| health.layout == VaultLayout::Current);
        open && current && self.view.ways.len() >= 2
    }

    /// What the form would do now.
    pub(super) fn keep_plan(&self, cx: &App) -> Plan {
        let by = self.proof_by();
        let new = !self.new_master.read(cx).text().is_empty();
        let fate = |way: &VaultWay| match way.kind {
            VaultWayKind::MasterPassword if new => Fate::Renewed,
            VaultWayKind::MasterPassword if by == Some(ProofBy::Master) => Fate::Stays,
            VaultWayKind::HardwareKey if self.has_answered(way) => Fate::Stays,
            _ => Fate::Goes,
        };
        let ways = &self.view.ways;
        let fates: Vec<Fate> = ways.iter().map(fate).collect();
        let drop: Vec<String> = ways
            .iter()
            .zip(&fates)
            .filter(|(_, fate)| **fate == Fate::Goes)
            .map(|(way, _)| way.id.clone())
            .collect();
        let staying: Vec<&VaultWay> = self
            .key_ways()
            .filter(|way| self.has_answered(way))
            .collect();
        let proof_goes = match by {
            Some(ProofBy::Master) => false,
            Some(ProofBy::Key) => self.proving_key().is_none_or(|way| !self.has_answered(way)),
            None => true,
        };
        let apart = |way: &&VaultWay| {
            self.health
                .as_ref()
                .is_some_and(|health| health.keys_apart.contains(&way.id))
        };
        let on_keys = !new && by != Some(ProofBy::Master);
        let lack = if proof_goes {
            Some(Lack::ProvingKey)
        } else if drop.is_empty() {
            Some(Lack::NothingGoes)
        } else if on_keys && staying.len() < 2 {
            Some(Lack::OneKey)
        } else if on_keys && !staying.iter().all(apart) {
            Some(Lack::NotApart)
        } else {
            None
        };
        Plan { fates, drop, lack }
    }

    /// The action under the ways that opens the form.
    pub(super) fn keep_only_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_open(&Form::KeepOnly) {
            return;
        }
        let open = self.button(
            Button {
                stop: Stop::KeepOnly,
                act: Act::Open(Form::KeepOnly),
                selector: "vault-keep-only".into(),
                label: t!("vault.keep_only").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(open));
    }

    /// What a way is called where the user confirms something about it: the
    /// name of a key in quotation marks, which the name itself cannot close
    /// (the head of the vault can be written without its key), or that it is
    /// the master password.
    fn way_called(way: &VaultWay) -> String {
        match way.kind {
            VaultWayKind::HardwareKey if !way.name.is_empty() => {
                t!("vault.keep_only_named", name = as_asked(&way.name)).into_owned()
            }
            _ => way_kind_text(way.kind),
        }
    }

    /// What the open form warns of: every way that would go, by name, and
    /// that this cannot be undone. `None` where nothing would go.
    pub fn keep_only_warning(&self, cx: &App) -> Option<String> {
        if !matches!(self.shown_form(), Some(Form::KeepOnly)) {
            return None;
        }
        let plan = self.keep_plan(cx);
        let going: Vec<String> = self
            .view
            .ways
            .iter()
            .filter(|way| plan.drop.contains(&way.id))
            .map(Self::way_called)
            .collect();
        if going.is_empty() {
            return None;
        }
        let names = going.join(", ");
        let words = t!("vault.keep_only_warning", names = names).into_owned();
        Some(if plan.fates.contains(&Fate::Renewed) {
            format!("{words} {}", t!("vault.keep_only_old_master"))
        } else {
            words
        })
    }

    /// The form: every way and what becomes of it, the proof, the new master
    /// password, what goes by name, and the action or what it lacks.
    pub(super) fn keep_only_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(
            blocks,
            "vault-form-keep-only",
            t!("vault.keep_only").into_owned(),
        );
        let about = form_sentence(
            "vault-keep-only-about",
            t!("vault.keep_only_about").into_owned(),
        );
        self.push(blocks, about.mt(m(PAD)));

        let plan = self.keep_plan(cx);
        let ways = self.view.ways.clone();
        for (index, (way, fate)) in ways.iter().zip(&plan.fates).enumerate() {
            let state = match (fate, way.kind) {
                (Fate::Stays, VaultWayKind::HardwareKey) => t!("vault.keep_only_answered"),
                (Fate::Stays, VaultWayKind::MasterPassword) => t!("vault.keep_only_typed"),
                (Fate::Renewed, _) => t!("vault.keep_only_renewed"),
                (Fate::Goes, _) => t!("vault.keep_only_goes"),
            };
            let line = div()
                .debug_selector(move || format!("vault-keep-only-way-{index}"))
                .min_w_0()
                .text_color(rgb(TEXT))
                .child(state.into_owned());
            let row = form_row(
                Some(Self::way_called(way)),
                value_column().child(line),
                false,
            );
            self.push(blocks, row.mt(m(PAD_SMALL)));
        }
        let unanswered: Vec<VaultWay> = ways
            .iter()
            .filter(|way| way.kind == VaultWayKind::HardwareKey && !self.has_answered(way))
            .cloned()
            .collect();
        // Nobody is told to let a key answer where this run talks to none.
        if !unanswered.is_empty() && self.view.key != Some(KeyStatus::Unavailable) {
            let hint = form_sentence(
                "vault-keep-only-answer-first",
                t!("vault.keep_only_answer_first").into_owned(),
            );
            self.push(blocks, hint.mt(m(PAD_SMALL)));
            self.answer_actions(blocks, &unanswered, false, window, cx);
        }

        self.proof_blocks(blocks, true, problem, window, cx);
        let new = form_sentence(
            "vault-keep-only-new",
            t!("vault.keep_only_new").into_owned(),
        );
        self.push(blocks, new.mt(m(PAD)));
        self.typed_row(
            blocks,
            Stop::New,
            t!("vault.new").into_owned(),
            Some(rule_line()),
            problem,
            PAD_SMALL,
        );
        self.typed_row(
            blocks,
            Stop::NewAgain,
            t!("vault.master_again").into_owned(),
            None,
            problem,
            PAD_SMALL,
        );

        // What cannot be undone is read before the action is there.
        if let Some(words) = self.keep_only_warning(cx) {
            let warning = said(words)
                .text_color(rgb(TEXT))
                .debug_selector(|| "vault-keep-only-warning".into());
            let row = form_row(None, value_column().child(warning), true);
            self.push(blocks, row.mt(m(PAD)));
        }
        self.old_copies_block(blocks);
        if let Some(lack) = plan.lack {
            let words = match lack {
                Lack::ProvingKey => t!("vault.keep_only_lack_proof"),
                Lack::NothingGoes => t!("vault.keep_only_lack_nothing"),
                Lack::OneKey => t!("vault.keep_only_lack_one_key"),
                Lack::NotApart => t!("vault.keep_only_lack_apart"),
            };
            let line = form_sentence("vault-keep-only-lack", words.into_owned());
            self.push(blocks, line.mt(m(PAD)));
        }

        let by_key = self.proof_by() == Some(ProofBy::Key);
        let ready = plan.can_be_done() && (!by_key || self.key_takes_pin());
        let above = self.said_at(Place::Answers, problem);
        let marked = above.is_some();
        let ends = Ends {
            send: ready.then(|| Button {
                stop: Stop::Submit,
                act: Act::Submit,
                selector: "vault-keep-only-yes".into(),
                label: t!("vault.keep_only_yes").into_owned(),
                tone: Tone::Plain,
            }),
            going_on: if by_key {
                self.touch_going_on()
            } else {
                super::going_on("vault-working", t!("vault.removing").into_owned())
            },
            leave: Self::cancel_button(),
            above,
            marked,
        };
        self.form_ends(blocks, ends, window, cx);
    }
}
