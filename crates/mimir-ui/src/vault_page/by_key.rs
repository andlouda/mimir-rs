//! The forms in which any way in proves that a further one may be set
//! (`docs/SPEC.md`, "Jeder Zugang berechtigt"; decision of the owner of 29
//! December 2026): adding a hardware key, and setting a master password.
//!
//! The user chooses the proof where there is a choice: the master password,
//! or one of the hardware keys that are ways in. A key that is added on the
//! proof of another takes two steps, because one key is at the port at a
//! time: the first proves the key that is there ([`Form::AddKey`] with a key
//! as the proof), the second is for the new one ([`Form::SwapKey`]).

use gpui::{div, prelude::*, AnyElement, Context, Window};
use mimir_proto::{KeyStatus, VaultStatus, VaultWay};
use rust_i18n::t;

use super::{
    block, form_row, form_sentence, value_column, Act, Button, Choice, Ends, Form, Problem,
    ProofBy, Said, Stop, Tone, VaultPage, VaultPageEvent, VaultRefusal,
};
use crate::ai_page::as_data;
use crate::theme::{m, PAD, PAD_SMALL};

impl VaultPage {
    /// By which way a way in is given for this form: the one the user chose
    /// where the form leaves a choice, else the master password if the vault
    /// has one, else a hardware key. None for the second step of adding a
    /// key: the proof was made in the first.
    pub(super) fn proof_by_for(&self, form: &Form) -> Option<ProofBy> {
        if matches!(form, Form::SwapKey) {
            return None;
        }
        let chosen = self.proof_choice.filter(|_| self.has_a_choice(form));
        chosen.or_else(|| self.usual_proof())
    }

    /// Whether the user chooses the proof of this form: both kinds of ways
    /// are there, this run is not known to be without hardware keys (while
    /// the key is asked the choice stays), and the vault is open (a key sets
    /// nothing in a locked one).
    fn has_a_choice(&self, form: &Form) -> bool {
        matches!(form, Form::AddKey | Form::ChangePassword | Form::KeepOnly)
            && self.has_master()
            && self.key_ways().next().is_some()
            && self.view.key != Some(KeyStatus::Unavailable)
            && self.view.status == Some(VaultStatus::Unlocked)
    }

    /// The choice of the proof, where the open form leaves one: the master
    /// password, then the hardware keys that are ways in.
    pub(super) fn proof_choice_row(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .shown_form()
            .is_some_and(|form| self.has_a_choice(form))
        {
            return;
        }
        let by_key = self.proof_by() == Some(ProofBy::Key);
        let master = self.option(
            Choice {
                stop: Stop::ProofMaster,
                act: Act::ProveByMaster,
                selector: "vault-proof-by-master".to_owned(),
                on: !by_key,
                words: t!("vault.master").into_owned(),
            },
            window,
            cx,
        );
        let mut options = div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(m(PAD_SMALL))
            .child(master);
        for option in self.key_options(by_key, window, cx) {
            options = options.child(option);
        }
        let row = form_row(
            Some(t!("vault.proof_with").into_owned()),
            value_column().child(options),
            false,
        );
        self.push(blocks, row.mt(m(PAD_SMALL)));
    }

    /// The keys to prove with, one beside the other. `chosen`: whether a key
    /// is the proof at all.
    pub(super) fn key_options(
        &mut self,
        chosen: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let proving = self.proving_key().map(|way| way.id.clone());
        let keys: Vec<VaultWay> = self.key_ways().cloned().collect();
        let mut options = Vec::with_capacity(keys.len());
        for (index, way) in keys.into_iter().enumerate() {
            let on = chosen && proving.as_deref() == Some(way.id.as_str());
            let option = self.option(
                Choice {
                    stop: Stop::ProofKey(index),
                    act: Act::ProveWith(way.id),
                    selector: format!("vault-proof-key-{index}"),
                    on,
                    words: as_data(&way.name),
                },
                window,
                cx,
            );
            options.push(option.into_any_element());
        }
        options
    }

    /// The keys to choose the proof from in a form that has no other choice,
    /// what the key says, and the field for its PIN.
    pub(super) fn proof_by_key_rows(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        at_the_key: bool,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .shown_form()
            .is_some_and(|form| self.has_a_choice(form))
        {
            let mut options = div().flex().flex_wrap().items_start().gap(m(PAD_SMALL));
            for option in self.key_options(true, window, cx) {
                options = options.child(option);
            }
            let row = form_row(
                Some(t!("vault.proof_with").into_owned()),
                value_column().child(options),
                false,
            );
            self.push(blocks, row.mt(m(PAD_SMALL)));
        }
        if at_the_key {
            self.key_blocks(blocks, problem, window, cx);
        }
        // No field for a PIN the key would not get.
        if self.key_takes_pin() {
            self.typed_row(
                blocks,
                Stop::ProofPin,
                t!("vault.proof_pin").into_owned(),
                Some(super::pin_kept_nowhere("vault-proof-pin-kept-nowhere")),
                problem,
                PAD_SMALL,
            );
            if at_the_key {
                self.yes_block(blocks, problem, window, cx);
            }
        }
    }

    /// The user chose what proves: what was typed for the other proof goes,
    /// and where a key is asked now, it says first how it stands.
    pub(super) fn choose_proof(&mut self, by: ProofBy, cx: &mut Context<Self>) {
        if self.sent {
            return;
        }
        let before = self.proof_by();
        self.proof_choice = Some(by);
        if self.proof_by() == before {
            return;
        }
        for field in [&self.master, &self.proof_pin] {
            field.update(cx, |field, cx| field.set_text("", cx));
        }
        self.said = None;
        self.yes = false;
        if self.shown_form().is_some_and(|form| self.uses_key(form)) {
            self.ask_the_key(cx);
        }
    }

    /// The first step of adding a key that another one proves: which key,
    /// its PIN, and that it is unplugged after that.
    pub(super) fn prove_first_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(
            blocks,
            "vault-form-add-key",
            t!("vault.add_key").into_owned(),
        );
        let step = form_sentence("vault-swap-first", t!("vault.swap_first").into_owned());
        self.push(blocks, step.mt(m(PAD)));
        self.proof_blocks(blocks, true, problem, window, cx);
        let send = self.key_takes_pin().then(|| Button {
            stop: Stop::Submit,
            act: Act::Submit,
            selector: "vault-prove-key".into(),
            label: t!("vault.prove_key").into_owned(),
            tone: Tone::Primary,
        });
        let ends = Ends {
            send,
            going_on: self.touch_going_on(),
            leave: Self::cancel_button(),
            above: None,
            marked: false,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// At the head of the second step: unplug the one, plug in the other,
    /// one at a time, and for how long the proof counts.
    pub(super) fn swap_now_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let now = form_sentence("vault-swap-now", t!("vault.swap_now").into_owned());
        self.push(blocks, now.mt(m(PAD)));
    }

    /// The owner's answer to [`VaultPageEvent::ProveForNewKeyRequested`]:
    /// the key proved itself. The form goes on to the new key. Where it was
    /// left meanwhile, the proof is for nothing and is forgotten.
    pub fn proof_kept(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.shown_form(), Some(Form::AddKey)) {
            cx.emit(VaultPageEvent::ProofForgotten);
            return;
        }
        self.go_to(Form::SwapKey, cx);
        cx.notify();
    }

    /// The proof from before does not count any more: back to the step that
    /// makes one, with a key as the proof as before.
    pub(super) fn prove_again(&mut self, refusal: VaultRefusal, cx: &mut Context<Self>) {
        if refusal == VaultRefusal::ProofOver && matches!(self.shown_form(), Some(Form::SwapKey)) {
            self.go_to(Form::AddKey, cx);
            self.proof_choice = Some(ProofBy::Key);
            self.said = Some(Said::Refused(refusal));
        }
    }

    /// Another step in the place of the open one, opened from where that
    /// was, for which a key says first how it stands: the one at the port is
    /// about to be another one.
    pub(super) fn go_to(&mut self, step: Form, cx: &mut Context<Self>) {
        if self.step_to(step, cx) {
            self.ask_the_key(cx);
        }
    }

    /// Another step in the place of the open one: whether one was open.
    /// Nothing typed, no yes and no word about the last step goes with it.
    pub(super) fn step_to(&mut self, step: Form, cx: &mut Context<Self>) -> bool {
        let Some(opened) = self.form.as_mut() else {
            return false;
        };
        opened.form = step;
        opened.back = None;
        self.clear_typed(cx);
        self.yes = false;
        self.sent = false;
        self.touches = 0;
        self.said = None;
        self.done = None;
        self.arrived_at = None;
        self.scroll
            .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        cx.notify();
        true
    }

    /// The form is left: a proof that waits for the new key is forgotten.
    pub(super) fn forget_the_proof(&self, form: &Form, cx: &mut Context<Self>) {
        if matches!(form, Form::SwapKey) {
            cx.emit(VaultPageEvent::ProofForgotten);
        }
    }

    /// The action that sets a master password, under the ways of a vault
    /// that has none.
    pub(super) fn set_master_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_master() || !self.can_open(&Form::ChangePassword) {
            return;
        }
        let set = self.button(
            Button {
                stop: Stop::Change,
                act: Act::Open(Form::ChangePassword),
                selector: "vault-set-master".into(),
                label: t!("vault.set_master").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(set));
    }
}
