//! The hardware keys answer in the form that needs them (`docs/SPEC.md`,
//! "Die Schlüssel antworten im Formular"; found by the owner on 31 December
//! 2026: the form of the takeover took the master password, said "Still to
//! answer: FIDO", and had no action but the one that leaves it).
//!
//! A new key of the vault is wrapped for every hardware key that stays, so
//! each has to answer once before the request is sent. The form asks for
//! that first and shows no field until no key waits: nothing that is typed
//! is ever thrown away, and no secret waits in a field while a key is asked.
//! The question to a key ([`Form::NewKeyAnswer`]) opens in the place of the
//! form and leads back to it, whether the key answered or the user left it.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div, Stateful, Window};
use mimir_proto::{KeyStatus, VaultLayout, VaultWay, VaultWayKind};
use rust_i18n::t;

use super::{
    form_row, form_sentence, keys_unavailable, said, value_column, Act, Button, Ends, Form, Place,
    Problem, Stop, Tone, VaultPage,
};
use crate::ai_page::as_data;
use crate::page;
use crate::theme::{m, PAD, PAD_SMALL, SURFACE_RAISED, TEXT};

impl VaultPage {
    /// The hardware keys that still have to answer before the request of
    /// this form can make a new key of the vault, in the order of the list.
    /// None where the form makes no new key, where the vault has said that
    /// it needs none (an older format changes in place), and while the
    /// owner has not said how the vault stands: the core then says so if
    /// one is missing.
    pub(super) fn keys_to_answer(&self, form: &Form) -> Vec<VaultWay> {
        let Some(health) = &self.health else {
            return Vec::new();
        };
        let current = health.layout == VaultLayout::Current;
        // Every form is named: a new one has to say whether it needs them.
        let (needs, leaving) = match form {
            // A vault that has no master password gets one as a way more:
            // its key stays.
            Form::ChangePassword => (current && self.has_master(), None),
            Form::RemoveWay { way } => (current, Some(way.as_str())),
            Form::TakeOver => (true, None),
            // A key that does not answer goes: none has to.
            Form::KeepOnly => (false, None),
            Form::KeyUnlock { .. }
            | Form::AddKey
            | Form::SwapKey
            | Form::DeleteVault
            | Form::Export
            | Form::Import
            | Form::NewKeyAnswer { .. }
            | Form::SealsAnew
            | Form::RecordKeyAnew => (false, None),
        };
        if !needs {
            return Vec::new();
        }
        health
            .keys_to_ask
            .iter()
            .filter(|way| Some(way.id.as_str()) != leaving)
            .cloned()
            .collect()
    }

    /// Whether a key of the vault has still to answer for a new key.
    pub(super) fn waits_for(&self, way: &str) -> bool {
        self.health
            .as_ref()
            .is_some_and(|health| health.keys_to_ask.iter().any(|key| key.id == way))
    }

    /// Whether this form removes the master password while the core would
    /// refuse that, because the keys are not known to be different devices.
    pub(super) fn master_has_to_stay(&self, form: &Form) -> bool {
        let Form::RemoveWay { way } = form else {
            return false;
        };
        self.is_master(way) && !self.keys_not_apart().is_empty()
    }

    /// Whether this way is the one of the master password.
    pub(super) fn is_master(&self, way: &str) -> bool {
        self.way(way)
            .is_some_and(|way| way.kind == VaultWayKind::MasterPassword)
    }

    /// Whether the form shows no field yet, because something else comes
    /// first: what a field holds then was typed before that was known. Not
    /// while its request is on its way: the core has the answers then.
    pub(super) fn fields_come_later(&self, form: &Form) -> bool {
        !self.sent && (self.master_has_to_stay(form) || !self.keys_to_answer(form).is_empty())
    }

    /// Whether the open form can hand over to this question to a key. Not
    /// from a question: it leads back to one form, not to a chain of them.
    fn can_answer_here(&self, question: &Form) -> bool {
        let from_here = self.form.as_ref().is_some_and(|opened| {
            opened.back.is_none()
                && (opened.form == Form::KeepOnly || !self.keys_to_answer(&opened.form).is_empty())
        });
        from_here && !self.sent && self.keys_usable() && self.has_place_for(question)
    }

    /// The question to this key, in the place of the open form. What was
    /// typed there is gone, as whenever another form opens; the key says how
    /// it stands before there is a field for its PIN.
    pub(super) fn answer_here(&mut self, way: String, window: &mut Window, cx: &mut Context<Self>) {
        let question = Form::NewKeyAnswer { way };
        // The click may be older than the state.
        if !self.can_answer_here(&question) {
            return;
        }
        let asked_from = self.shown_form().cloned();
        self.go_to(question, cx);
        if let Some(opened) = self.form.as_mut() {
            opened.back = asked_from;
        }
        self.focus_handle.focus(window, cx);
    }

    /// Back to the form that asked for the answer of a key: whether there
    /// was one. Nothing typed goes with it.
    pub(super) fn back_to_the_form(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(form) = self.form.as_mut().and_then(|opened| opened.back.take()) else {
            return false;
        };
        let uses_key = self.uses_key(&form);
        self.step_to(form, cx);
        if uses_key {
            // It asks for the PIN of a key again, and the key says first how
            // it stands.
            self.ask_the_key(cx);
        }
        true
    }

    /// The action that asks a key for its answer. The same one wherever it
    /// stands: in the section "A new key for the vault" and in a form.
    pub(super) fn answer_button(
        &mut self,
        index: usize,
        way: &VaultWay,
        act: Act,
        tone: Tone,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selector = format!("vault-new-key-ask-{index}");
        let (action, handle) = self.control(Stop::KeyAnswer(index), act, selector, cx);
        // The name is the user's and may be long: it takes another line
        // rather than run past the edge.
        page::long_button_look(action, tone, handle.is_focused(window))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(t!("vault.new_key_ask", name = as_data(&way.name)).into_owned())
    }

    /// In the open form, the action for each of these keys that can answer
    /// now. The first stands out where answering is the `next` step.
    pub(super) fn answer_actions(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        keys: &[VaultWay],
        next: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let mut row = div().flex().flex_wrap().gap(m(PAD_SMALL));
        let mut offered = 0;
        for way in keys {
            let question = Form::NewKeyAnswer {
                way: way.id.clone(),
            };
            if !self.can_answer_here(&question) {
                continue;
            }
            let tone = if next && offered == 0 {
                Tone::Primary
            } else {
                Tone::Plain
            };
            let act = Act::AnswerHere(way.id.clone());
            row = row.child(self.answer_button(offered, way, act, tone, window, cx));
            offered += 1;
        }
        if offered > 0 {
            let row = form_row(None, value_column().child(row), false);
            self.push(blocks, row.mt(m(PAD_SMALL)));
        }
    }

    /// The form while hardware keys still have to answer: what it is about,
    /// one sentence, the action for each key, and the one that leaves. No
    /// field. `false`, and nothing built, where no key has to: the form is
    /// shown as it is sent.
    pub(super) fn keys_first_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        form: &Form,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Nobody asks the keys for their answers in vain.
        if !self.fields_come_later(form) || self.master_has_to_stay(form) {
            return false;
        }
        let first = match form {
            Form::TakeOver => {
                self.take_over_head(blocks);
                t!("vault.answer_first").into_owned()
            }
            Form::RemoveWay { way } => {
                self.remove_head(blocks, way);
                t!("vault.answer_first_stays").into_owned()
            }
            _ => {
                self.change_head(blocks, t!("vault.form_change").into_owned());
                t!("vault.answer_first").into_owned()
            }
        };
        let waiting = self.keys_to_answer(form);
        let usable = self.keys_usable();
        let mut words = div()
            .debug_selector(|| "vault-keys-waiting".into())
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(said(first).text_color(rgb(TEXT)));
        if !usable {
            // No action names the keys, so the words do.
            let names = Self::key_names(&waiting);
            words = words.child(said(
                t!("vault.new_key_waiting", names = names).into_owned(),
            ));
        }
        let row = form_row(None, value_column().child(words), false);
        self.push(blocks, row.mt(m(PAD)));
        if usable {
            self.answer_actions(blocks, &waiting, true, window, cx);
        } else {
            self.no_key_can_answer_block(blocks);
        }

        let above = self.said_at(Place::Answers, problem);
        let marked = above.is_some();
        let ends = Ends {
            send: None,
            // Never shown: nothing is on its way at this step.
            going_on: self.touch_going_on(),
            // The next step is a key's action, so this one does not stand
            // out as it does beside an action that changes the vault.
            leave: Self::leave_button(form, Tone::Plain),
            above,
            marked,
        };
        self.form_ends(blocks, ends, window, cx);
        true
    }

    /// Why no key can answer right now: it is being asked how it stands, or
    /// this run cannot talk to any, and then what that takes.
    fn no_key_can_answer_block(&mut self, blocks: &mut Vec<AnyElement>) {
        if self.view.key != Some(KeyStatus::Unavailable) {
            let asking = form_sentence("vault-key-asking", t!("vault.key_asking").into_owned());
            self.push(blocks, asking.mt(m(PAD_SMALL)));
            return;
        }
        let why = form_sentence("vault-key-unavailable", keys_unavailable());
        self.push(blocks, why.mt(m(PAD_SMALL)));
        self.not_here_block(blocks);
    }

    /// In a form that needs a hardware key, where this run cannot talk to
    /// any: what it takes, and that nothing was changed.
    pub(super) fn not_here_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let what = form_sentence(
            "vault-answer-not-here",
            t!("vault.answer_not_here").into_owned(),
        );
        self.push(blocks, what.mt(m(PAD_SMALL)));
    }

    /// The start of the form that changes the master password or sets one.
    pub(super) fn change_head(&mut self, blocks: &mut Vec<AnyElement>, title: String) {
        self.form_head(blocks, "vault-form-change", title);
    }

    /// The start of the takeover: its name, and what it does.
    pub(super) fn take_over_head(&mut self, blocks: &mut Vec<AnyElement>) {
        self.form_head(
            blocks,
            "vault-form-take-over",
            t!("vault.takeover_title").into_owned(),
        );
        let does = form_sentence(
            "vault-takeover-does",
            t!("vault.takeover_does").into_owned(),
        );
        self.push(blocks, does.mt(m(PAD)));
    }

    /// The start of the form that removes a way: which one, and what it
    /// means where that is the master password. Read before anything is
    /// typed or touched for it.
    pub(super) fn remove_head(&mut self, blocks: &mut Vec<AnyElement>, way: &str) {
        self.form_head(
            blocks,
            "vault-form-remove",
            t!("vault.form_remove").into_owned(),
        );
        self.way_block(blocks, way);
        if self.is_master(way) {
            self.key_lost_block(blocks);
        }
    }

    /// The action that leaves a form that makes a new key of the vault.
    pub(super) fn leave_button(form: &Form, tone: Tone) -> Button {
        let (selector, label) = match form {
            Form::TakeOver => ("vault-take-over-no", t!("vault.takeover_no")),
            Form::RemoveWay { .. } => ("vault-remove-no", t!("vault.keep")),
            _ => return Self::cancel_button(),
        };
        Button {
            stop: Stop::Cancel,
            act: Act::Cancel,
            selector: selector.into(),
            label: label.into_owned(),
            tone,
        }
    }
}
