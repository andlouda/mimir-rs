//! What the page "Vault" recommends about the ways in (`docs/SPEC.md`,
//! "Empfehlung unter der Liste der Zugänge"): a hardware key where there is
//! none, and a second one beside the first.
//!
//! It stands under the list of ways, one at a time, and can be passed over:
//! nothing here happens by itself. It has no action of its own: it stands
//! right under the one that adds a key.
//!
//! With two of them the owner wants the removal of the master password
//! recommended. That waits (decision 20 of 25 December 2026): Mimir counts
//! entries, and one device that was added twice is two of them. Who followed
//! the advice then and lost that device lost every secret. The page says why
//! it recommends nothing until the same key is refused a second time.
//!
//! The master password can still be removed from its row. What that means is
//! said in the form.

use gpui::{div, prelude::*, rgb, AnyElement};
use mimir_proto::{VaultLayout, VaultWayKind};
use rust_i18n::t;

use super::{block, form_row, said, value_column, Form, VaultPage};
use crate::theme::{m, PAD, PAD_SMALL, TEXT};

/// What the page recommends.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Advice {
    /// A hardware key beside the master password.
    FirstKey,
    /// A second hardware key beside the only one.
    SecondKey,
    /// None: why the removal of the master password is not recommended.
    MasterStays,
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
        self.can_open(&Form::RemoveWay { way })
            .then_some(Advice::MasterStays)
    }

    /// The recommendation, under the list of ways: what is recommended, as
    /// bright as text that is read, and why.
    pub(super) fn advice_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        let Some(advice) = self.advice() else {
            return;
        };
        let (what, why) = match &advice {
            Advice::FirstKey => (t!("vault.advice_first_key").into_owned(), None),
            Advice::SecondKey => (
                t!("vault.advice_second_key").into_owned(),
                Some(t!("vault.advice_second_key_why").into_owned()),
            ),
            Advice::MasterStays => (
                t!("vault.advice_master_stays").into_owned(),
                Some(t!("vault.advice_master_stays_why").into_owned()),
            ),
        };
        let selector = match &advice {
            Advice::FirstKey => "vault-advice-first-key",
            Advice::SecondKey => "vault-advice-second-key",
            Advice::MasterStays => "vault-advice-master-stays",
        };
        let words = div()
            .debug_selector(move || selector.into())
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(said(what).text_color(rgb(TEXT)))
            .children(why.map(said));
        self.push(blocks, block().mt(m(PAD)).child(words));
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
