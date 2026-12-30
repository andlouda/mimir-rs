//! What the page says of each way into the vault, under its row
//! (`docs/SPEC.md`, "Jede Zeile der Zugänge sagt, was der Zugang ist und was
//! er jetzt kann"): how it stands, what can be done with it as things are,
//! and what to do first where it cannot be removed.
//!
//! Only what the core has said is said here. Whether a key is known to be
//! another device than the others is known while the vault is open.

use gpui::{div, prelude::*, AnyElement};
use mimir_proto::{KeyStatus, VaultHealth, VaultStatus, VaultWay, VaultWayKind};
use rust_i18n::t;

use super::{block, said, VaultPage};
use crate::theme::{m, PAD_SMALL};

impl VaultPage {
    /// The sentences under the row of this way, in the order they are read.
    pub fn way_says(&self, way: &VaultWay) -> Vec<String> {
        let open = self.view.status == Some(VaultStatus::Unlocked);
        let is_key = way.kind == VaultWayKind::HardwareKey;
        let mut says = Vec::new();
        if let Some(health) = self.health.as_ref().filter(|_| is_key) {
            says.push(self.pin_of(way, health));
            if health.keys_pin_changed.iter().any(|key| key.id == way.id) {
                // It opens nothing as things are, so it can do nothing.
                return says;
            }
            says.extend(self.device_of(way, health).filter(|_| open));
        }
        let no_keys = self.view.key == Some(KeyStatus::Unavailable);
        if is_key && no_keys {
            // The page says once, under the list, that this run cannot talk
            // to hardware keys.
            return says;
        }
        if !open {
            says.push(if is_key {
                t!("vault.way_opens_key").into_owned()
            } else {
                t!("vault.way_opens_master").into_owned()
            });
            return says;
        }
        says.push(match (is_key, self.has_master()) {
            (true, false) => t!("vault.way_can_key_alone").into_owned(),
            (true, true) => t!("vault.way_can_key").into_owned(),
            (false, _) if no_keys => t!("vault.way_can_master_no_keys").into_owned(),
            (false, _) => t!("vault.way_can_master").into_owned(),
        });
        if !self.may_remove(&way.id) {
            says.push(if is_key {
                t!("vault.way_stays_key").into_owned()
            } else {
                t!("vault.way_stays_master").into_owned()
            });
        }
        says
    }

    /// Whether the PIN of this key is part of what opens the vault, as far
    /// as it is known.
    fn pin_of(&self, way: &VaultWay, health: &VaultHealth) -> String {
        let among = |ways: &[VaultWay]| ways.iter().any(|other| other.id == way.id);
        if among(&health.keys_pin_changed) {
            t!("vault.way_pin_changed").into_owned()
        } else if among(&health.keys_without_pin) {
            t!("vault.way_pin_not_bound").into_owned()
        } else if among(&health.keys_pin_claimed) {
            t!("vault.way_pin_claimed").into_owned()
        } else {
            t!("vault.way_pin_bound").into_owned()
        }
    }

    /// Whether this key is known to be another device than the others.
    /// Nothing where it is the only one.
    fn device_of(&self, way: &VaultWay, health: &VaultHealth) -> Option<String> {
        if self.key_ways().count() < 2 {
            return None;
        }
        Some(if health.keys_apart.contains(&way.id) {
            t!("vault.way_apart").into_owned()
        } else {
            t!("vault.way_not_apart").into_owned()
        })
    }

    /// The sentences of a way as one paragraph, under its row.
    pub(super) fn way_says_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        index: usize,
        way: &VaultWay,
    ) {
        let says = self.way_says(way);
        if says.is_empty() {
            return;
        }
        let words = div()
            .debug_selector(move || format!("vault-way-says-{index}"))
            .child(said(says.join(" ")));
        self.push(blocks, block().mb(m(PAD_SMALL)).child(words));
    }
}
