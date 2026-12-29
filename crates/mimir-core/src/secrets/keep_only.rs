//! Keeping only the ways that are here (`docs/SPEC.md`, "Nur behalten, was
//! da ist"; from the decision of the owner of 29 December 2026 that any way
//! in may set another): in one step several ways go, and a new master
//! password may come.
//!
//! Without it a forgotten master password and a lost hardware key hold each
//! other in the vault: whatever removes the one makes a new key of the
//! vault and wants the other to answer for it. Here both are named and go
//! together. It is the one way that makes a new key (`Vault::rekey`), with
//! more than one way leaving; nothing of it is written here a second time.
//!
//! No new power: whoever proves one way into an open vault can read and
//! export everything in it already.

use super::{
    characters, enough, has_master_way, key_by_answer, key_by_master, By, HeadOnDisk, KeyAnswer,
    NewMaster, Proofs, Secret, SecretError, Vault, WayOnDisk, MIN_MASTER,
};

impl Vault {
    /// Removes these ways (`drop`, exactly the ones the user confirmed) from
    /// the open vault in one step and gives it a new key, with `new` as its
    /// master password if there is one: in the place of the one that is
    /// there, dropped or not, or as a way of its own.
    ///
    /// `by` is a way that is there and stays, and proves itself now against
    /// the head of the open vault; a new master password alone proves
    /// nothing. Every way that stays wraps the new key as for every new key:
    /// each hardware key by its answer to a new salt (`keys`), a master
    /// password that stays as it is by being typed, which makes it `by`.
    /// Without one of them nothing is written ([`SecretError::KeysNeeded`],
    /// [`SecretError::MasterNeeded`]): a way that was not named never goes.
    ///
    /// Refused before anything is written: an id that is no way
    /// ([`SecretError::NoSuchWay`]), nothing left of what is there or too
    /// little of it ([`SecretError::TooFewWays`]), hardware keys alone that
    /// are not known to be different devices
    /// ([`SecretError::KeysNotApart`]). A new master password always helps
    /// against the last two, as long as one way stays. A vault of format 2
    /// is taken over first ([`SecretError::Inconsistent`]): in it the
    /// master password and each way are changed without the others.
    pub fn keep_only_ways(
        &self,
        drop: &[String],
        by: By<'_>,
        new: Option<&Secret>,
        keys: &[KeyAnswer],
    ) -> Result<(), SecretError> {
        let leaving: Vec<&str> = drop.iter().map(String::as_str).collect();
        let leaving = leaving.as_slice();
        let (master, taken) = match (new, by) {
            (Some(new), _) => (Some(new), NewMaster::Yes),
            (None, By::Master(old)) => (Some(old), NewMaster::No),
            (None, By::Key { .. }) => (None, NewMaster::No),
        };
        let proofs = Proofs { master, keys };
        self.after_deriving(
            |found, made| {
                let HeadOnDisk::Now(head) = found else {
                    return;
                };
                if !self.is_open() || !head.has_index() {
                    return;
                }
                let proved = match by {
                    By::Master(old) => {
                        self.may_try_master(has_master_way(head))
                            && key_by_master(head, old, made).is_ok()
                    }
                    By::Key { way, answer } => key_by_answer(head, way, answer).is_ok(),
                };
                if proved {
                    self.prepare_rekey(head, leaving, &proofs, taken, made);
                }
            },
            |turn, _found, made| {
                // The head the key of the open vault proves, never one that
                // is only sound in itself.
                let (key, head) = self.ways_to_change(turn)?;
                let held = turn.held()?;
                if !head.has_index() {
                    return Err(SecretError::Inconsistent);
                }
                match by {
                    By::Master(old) => {
                        let counts = has_master_way(&head);
                        self.master_attempt(held, counts, || key_by_master(&head, old, made))?;
                    }
                    By::Key { way, answer } => {
                        key_by_answer(&head, way, answer)?;
                    }
                }
                if new.is_some_and(|new| characters(new) < MIN_MASTER) {
                    return Err(SecretError::WeakMasterPassword);
                }
                let is_way = |id: &&str| head.ways.iter().any(|way| way.id() == *id);
                if !leaving.iter().all(is_way) {
                    return Err(SecretError::NoSuchWay);
                }
                let mut left = head.clone();
                left.ways.retain(|way| !leaving.contains(&way.id()));
                // One of what is there stays, and it is the one that proved
                // itself: a proof by a way that goes says nothing of what
                // is left.
                let proof_stays = left.ways.iter().any(|way| match (by, way) {
                    (By::Master(_), WayOnDisk::MasterPassword { .. }) => true,
                    (By::Key { way: proved, .. }, WayOnDisk::HardwareKey { id, .. }) => {
                        id == proved
                    }
                    _ => false,
                });
                if !proof_stays || (new.is_none() && !enough(&left.ways)) {
                    return Err(SecretError::TooFewWays);
                }
                if new.is_none() && !has_master_way(&left) {
                    self.keys_stand_alone(turn, &key, &left)?;
                }
                let renewed = self.rekey(held, &key, &head, leaving, &proofs, taken, made)?;
                self.open_again_unless_locked(renewed);
                Ok(())
            },
        )?;
        // The owner is here with a way in, and the master password is
        // another one: what was typed wrong before is over.
        if new.is_some() && self.master_wait().failed > 0 {
            self.clear_attempts();
        }
        Ok(())
    }
}
