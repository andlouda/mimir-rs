//! What the page "Vault" recommends about the ways in (`docs/SPEC.md`,
//! "Empfehlung unter der Liste der Zugänge"): a hardware key where there is
//! none, a second one beside the first, and with two of them to remove the
//! master password.
//!
//! It stands under the list of ways, one at a time, and can be passed over:
//! nothing here happens by itself. What it leads to is the form that was
//! there before, with its proof. The two about adding a key have no action
//! of their own: they stand right under the one that adds a key.
//!
//! Removing the master password leaves nothing but the keys. What that
//! means is said beside the action and once more in the form, whichever
//! action opened it.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Window};
use mimir_proto::{VaultLayout, VaultWayKind};
use rust_i18n::t;

use super::{block, form_row, said, value_column, Act, Button, Form, Stop, VaultPage};
use crate::page::Tone;
use crate::theme::{m, PAD, PAD_SMALL, TEXT};

/// What the page recommends.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Advice {
    /// A hardware key beside the master password.
    FirstKey,
    /// A second hardware key beside the only one.
    SecondKey,
    /// To remove the master password, the way with this id.
    WithoutMaster { way: String },
}

impl VaultPage {
    /// What there is to recommend as the vault stands, if anything. Only
    /// what can be done right now: a locked vault takes and loses no way,
    /// and while a form is open nothing else is offered.
    fn advice(&self) -> Option<Advice> {
        let keys = self.key_ways().count();
        if keys < 2 {
            let advice = if keys == 0 {
                Advice::FirstKey
            } else {
                Advice::SecondKey
            };
            return self.can_open(&Form::AddKey).then_some(advice);
        }
        // An older format gets no new key when a way goes: the page offers
        // the takeover first.
        let old = self
            .health
            .as_ref()
            .is_some_and(|health| health.layout == VaultLayout::Old);
        // Without the master password a run that cannot talk to hardware
        // keys could not open the vault again.
        if old || !self.keys_usable() {
            return None;
        }
        let way = self
            .view
            .ways
            .iter()
            .find(|way| way.kind == VaultWayKind::MasterPassword)?
            .id
            .clone();
        self.can_open(&Form::RemoveWay { way: way.clone() })
            .then_some(Advice::WithoutMaster { way })
    }

    /// The recommendation, under the list of ways: what is recommended, as
    /// bright as text that is read, and why.
    pub(super) fn advice_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(advice) = self.advice() else {
            return;
        };
        let (what, why) = match &advice {
            Advice::FirstKey => (t!("vault.advice_first_key").into_owned(), None),
            Advice::SecondKey => (
                t!("vault.advice_second_key").into_owned(),
                Some(t!("vault.advice_second_key_why").into_owned()),
            ),
            Advice::WithoutMaster { .. } => (
                t!("vault.advice_remove_master").into_owned(),
                Some(
                    t!(
                        "vault.advice_remove_master_why",
                        count = self.key_ways().count()
                    )
                    .into_owned(),
                ),
            ),
        };
        let selector = match &advice {
            Advice::FirstKey => "vault-advice-first-key",
            Advice::SecondKey => "vault-advice-second-key",
            Advice::WithoutMaster { .. } => "vault-advice-remove-master",
        };
        let words = div()
            .debug_selector(move || selector.into())
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(said(what).text_color(rgb(TEXT)))
            .children(why.map(said));
        self.push(blocks, block().mt(m(PAD)).child(words));

        let Advice::WithoutMaster { way } = advice else {
            return;
        };
        let lost = said(t!("vault.key_lost").into_owned())
            .text_color(rgb(TEXT))
            .debug_selector(|| "vault-advice-key-lost".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(lost));
        let form = Form::RemoveWay { way };
        // The form sends nothing before every key has answered: said here
        // already, with where that is done.
        let waiting = self.keys_to_answer(&form);
        if !waiting.is_empty() {
            let names = Self::key_names(&waiting);
            let first = said(t!("vault.advice_keys_first", names = names).into_owned())
                .debug_selector(|| "vault-advice-keys-first".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(first));
        }
        let remove = self.button(
            Button {
                stop: Stop::AdviceRemove,
                act: Act::Open(form),
                selector: "vault-advice-remove".into(),
                label: t!("vault.advice_remove").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(remove));
    }

    /// In the form that removes the master password: what is left opens
    /// the vault, and nothing else does.
    pub(super) fn key_lost_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let lost = said(t!("vault.key_lost").into_owned())
            .text_color(rgb(TEXT))
            .debug_selector(|| "vault-remove-key-lost".into());
        let row = form_row(None, value_column().child(lost), false);
        self.push(blocks, row.mt(m(PAD)));
    }
}
