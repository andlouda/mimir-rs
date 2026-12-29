//! What the page "Vault" recommends about the ways in (`docs/SPEC.md`,
//! "Empfehlung unter der Liste der Zugänge"): a hardware key where there is
//! none, and a second one beside the first. With two of them it recommends
//! nothing and says why the master password stays.
//!
//! It stands under the list of ways, one at a time, and can be passed over:
//! nothing here happens by itself. It has no action of its own: what it
//! recommends is done in the list right above it.
//!
//! The owner wants the removal of the master password recommended once two
//! keys are in. That waits until keys can be swapped: a vault without a
//! master password takes no further key, so whoever followed the advice and
//! lost one of two keys would be left on the other for good
//! (`docs/BLOCKED.md`, "Schlüssel tauschen"). The page says so where the
//! core knows the keys to be different devices (`VaultHealth::keys_apart`;
//! decision 20 of the owner). Where it does not know, the page says that and
//! what to do; it never guesses.
//!
//! The master password can still be removed from its row, with the warning
//! of that form.

use gpui::{div, prelude::*, rgb, AnyElement};
use mimir_proto::{
    ErrorCode, VaultLayout, VaultStatus, VaultWay, VaultWayKind, KEY_ALREADY_A_WAY,
};
use rust_i18n::t;

use super::{block, form_row, form_sentence, said, value_column, Form, VaultPage};
use crate::ai_page::as_data;
use crate::theme::{m, PAD, PAD_SMALL, TEXT};

/// What the page recommends.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Advice {
    /// A hardware key beside the master password.
    FirstKey,
    /// A second hardware key beside the only one.
    SecondKey,
    /// None: the keys are different devices, and the master password stays
    /// all the same, because without it no key can be added or replaced.
    MasterStays,
    /// None: these keys are not known to be different devices.
    KeysNotApart(Vec<VaultWay>),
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
        // Until the core has said how the vault stands, nothing is known of
        // the keys: neither that they are different nor that they are not.
        let health = self.health.as_ref()?;
        // An older format gets no new key when a way goes: the page offers
        // the takeover first. And without the master password a run that
        // cannot talk to hardware keys could not open the vault again.
        if health.layout == VaultLayout::Old || !self.keys_usable() {
            return None;
        }
        let way = self
            .view
            .ways
            .iter()
            .find(|way| way.kind == VaultWayKind::MasterPassword)?
            .id
            .clone();
        if !self.can_open(&Form::RemoveWay { way }) {
            return None;
        }
        let unknown = self.keys_not_apart();
        if !unknown.is_empty() {
            return Some(Advice::KeysNotApart(unknown));
        }
        // The file of the vault says something else than the vault: the page
        // says that above, and a key named there may not open it.
        let doubtful =
            health.ways_changed || health.ways_unvouched || !health.keys_pin_changed.is_empty();
        (!doubtful).then_some(Advice::MasterStays)
    }

    /// The hardware keys that are not known to be another device than each
    /// of the others, as the core last said; none while it has said nothing.
    fn keys_not_apart(&self) -> Vec<VaultWay> {
        let Some(health) = &self.health else {
            return Vec::new();
        };
        self.key_ways()
            .filter(|way| !health.keys_apart.contains(&way.id))
            .cloned()
            .collect()
    }

    /// The recommendation, under the list of ways: what is recommended, as
    /// bright as text that is read, and why.
    pub(super) fn advice_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        let Some(advice) = self.advice() else {
            return;
        };
        let (selector, what, why) = match &advice {
            Advice::FirstKey => (
                "vault-advice-first-key",
                t!("vault.advice_first_key").into_owned(),
                None,
            ),
            Advice::SecondKey => (
                "vault-advice-second-key",
                t!("vault.advice_second_key").into_owned(),
                Some(t!("vault.advice_second_key_why").into_owned()),
            ),
            Advice::MasterStays => (
                "vault-advice-master-stays",
                t!("vault.master_stays").into_owned(),
                Some(t!("vault.master_stays_why").into_owned()),
            ),
            Advice::KeysNotApart(keys) => (
                "vault-advice-keys-not-apart",
                t!("vault.keys_not_apart", names = Self::key_names(keys)).into_owned(),
                Some(t!("vault.keys_not_apart_why").into_owned()),
            ),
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

    /// In the place of the action that adds a key, where an open vault has
    /// no master password: that none can be added, and why. Nobody plugs a
    /// key in or touches one to find that out.
    pub(super) fn no_further_key_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let open = self.view.status == Some(VaultStatus::Unlocked);
        if !open || self.view.ways.is_empty() || self.has_master() {
            return;
        }
        let line = said(t!("vault.no_further_key").into_owned())
            .debug_selector(|| "vault-no-further-key".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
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

    /// In the same form, where the core would refuse because the keys are
    /// not known to be different devices: which, and what to do. Whether
    /// the form may be sent as far as that goes.
    pub(super) fn not_apart_block(&mut self, blocks: &mut Vec<AnyElement>) -> bool {
        let unknown = self.keys_not_apart();
        if unknown.is_empty() {
            return true;
        }
        let words = div()
            .debug_selector(|| "vault-remove-not-apart".into())
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(
                said(t!("vault.keys_not_apart", names = Self::key_names(&unknown)).into_owned())
                    .text_color(rgb(TEXT)),
            )
            .child(said(t!("vault.keys_not_apart_why").into_owned()));
        let row = form_row(None, value_column().child(words), true);
        self.push(blocks, row.mt(m(PAD)));
        false
    }

    /// In the form that adds a key, before its first touch: the key is
    /// asked for every hardware key that is a way in already. Nothing where
    /// there is none.
    pub(super) fn asked_first_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let count = self.key_ways().count();
        if count == 0 {
            return;
        }
        let words = t!("vault.asked_first", count = count).into_owned();
        self.push(blocks, form_sentence("vault-asked-first", words).mt(m(PAD)));
    }

    /// How often a key that is to be added is asked before anything is made
    /// on it: once for each hardware key that is a way in.
    pub(super) fn asked_first(&self) -> u8 {
        u8::try_from(self.key_ways().count()).unwrap_or(u8::MAX)
    }

    /// The words of the core with a refusal, before
    /// [`VaultPage::refuse`]: which way in the key that was to be added is
    /// already. Every other refusal has none the page would show.
    pub fn refused_with(&mut self, code: ErrorCode, message: &str) {
        self.already = (code == ErrorCode::KeyAlreadyAWay)
            .then(|| message.strip_prefix(KEY_ALREADY_A_WAY))
            .flatten()
            .map(as_data);
    }

    /// What the page says where the key is a way in already, with its name
    /// where the core gave one.
    pub(super) fn key_already_text(&self) -> String {
        let said = t!("vault.key_already").into_owned();
        match self.already.as_deref().filter(|name| !name.is_empty()) {
            Some(name) => format!("{} {said}", t!("vault.key_already_name", name = name)),
            None => said,
        }
    }
}
