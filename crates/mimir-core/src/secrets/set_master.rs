//! A master password set or changed, by whichever way in proves it
//! (`docs/SPEC.md`, "Jeder Zugang berechtigt"; decision of the owner of 29
//! December 2026: any way in may set a hardware key or a master password).
//!
//! - **With the old master password** as before
//!   ([`Vault::change_master_password`]).
//! - **With a hardware key that is a way in** ([`Vault::set_master_by_key`]):
//!   its answer to the question of its way unwraps the key of the vault, in
//!   the same turn as the change, so there is no moment between the proof
//!   and what it is for. Only while the vault is open.
//!
//! A vault that has a master password gets a new key with the new one, by
//! the one way that makes a new key (`Vault::rekey`). A vault that has none
//! gets one as a further way in: its key stays, as when a hardware key is
//! added, and it is written by the same steps ([`Vault::put_way_in`]).

use super::way_pins::NewKey;
use super::{
    characters, first_key, key_by_answer, key_by_master, password_way, password_way_as, raised,
    second_head, Derivations, Head, HeadOnDisk, KeyAnswer, NewMaster, Proofs, Secret, SecretError,
    Turn, Vault, VaultKey, WayKind, WayOnDisk, FORMAT, MAX_WAYS, MIN_MASTER,
};

/// The way in that proves, in the turn of the change itself, that the ways
/// may be changed: the master password may be set, or only some ways kept.
#[derive(Clone, Copy)]
pub enum By<'a> {
    /// The master password the vault has.
    Master(&'a Secret),
    /// What the hardware key of a way in answered to its question.
    Key { way: &'a str, answer: &'a Secret },
}

impl Vault {
    /// Sets a master password with a hardware key as the proof: `way` is
    /// the way of the key, `answer` its answer to the question of that way
    /// ([`Vault::key_question`]). The vault has to be open.
    ///
    /// A vault that has a master password gets a new key, as by
    /// [`Vault::change_master_password`]: every hardware key answered a new
    /// salt before (`keys`), the proving one too, or nothing is written
    /// ([`SecretError::KeysNeeded`]). A vault without one gets it as a way
    /// more, and `keys` is not looked at.
    ///
    /// The proof is judged before the new master password is.
    pub fn set_master_by_key(
        &self,
        way: &str,
        answer: &Secret,
        new: &Secret,
        keys: &[KeyAnswer],
    ) -> Result<(), SecretError> {
        let by = By::Key { way, answer };
        self.after_deriving(
            |found, made| {
                let HeadOnDisk::Now(head) = found else {
                    return;
                };
                let proved = self.is_open() && key_by_answer(head, way, answer).is_ok();
                if proved && characters(new) >= MIN_MASTER {
                    let _ = made.fresh(new);
                }
            },
            |turn, found, made| {
                if !self.is_open() {
                    return Err(SecretError::Locked);
                }
                self.change_master_locked(turn, found, by, new, keys, made)
            },
        )?;
        // The owner is here, with a key that is a way in, and the master
        // password is another one: what was typed wrong before is over.
        if self.master_wait().failed > 0 {
            self.clear_attempts();
        }
        Ok(())
    }

    /// The change under the lock, over the head as it is read under it;
    /// every key from a master password comes from `made`, and before
    /// anything is written.
    pub(super) fn change_master_locked<'a>(
        &self,
        turn: &Turn<'_>,
        found: Option<HeadOnDisk>,
        by: By<'a>,
        new: &'a Secret,
        keys: &'a [KeyAnswer],
        made: &mut Derivations<'a>,
    ) -> Result<(), SecretError> {
        // An open vault is changed under the head its key proves, never under
        // one that only opens with the same master password.
        let found = self.head_to_prove(turn, found)?;
        let held = turn.held()?;
        let mut head = match found {
            HeadOnDisk::First(first) => {
                // It has its master password and no other way in.
                let By::Master(old) = by else {
                    return Err(SecretError::NoSuchWay);
                };
                let key = self.master_attempt(held, true, || first_key(&first, old, made))?;
                // Whole or not at all: until the new head stands in the
                // place of the old one, the old master password is the one
                // that opens.
                return self.write_head(held, &second_head(&key, new, made)?);
            }
            HeadOnDisk::Now(head) => head,
        };
        let master = head
            .ways
            .iter()
            .position(|way| way.kind() == WayKind::MasterPassword);
        let key = match by {
            By::Master(old) if master.is_some() => {
                self.master_attempt(held, true, || key_by_master(&head, old, made))?
                    .0
            }
            By::Master(_) => return Err(SecretError::NoSuchWay),
            By::Key { way, answer } => key_by_answer(&head, way, answer)?,
        };
        if characters(new) < MIN_MASTER {
            return Err(SecretError::WeakMasterPassword);
        }
        let Some(at) = master else {
            let (way, _) = password_way(new, &key, head.format, made)?;
            return self.put_way_in(turn, &key, head, way, 0, None);
        };
        if head.has_index() {
            let proofs = Proofs {
                master: Some(new),
                keys,
            };
            let renewed = self.rekey(held, &key, &head, &[], &proofs, NewMaster::Yes, made)?;
            self.open_again_unless_locked(renewed);
            return Ok(());
        }
        let id = head.ways[at].id().to_owned();
        head.ways[at] = password_way_as(id, new, &key, head.format, made)?.0;
        self.write_head(held, &head)
    }

    /// Writes one way more into the open vault, at this place among the
    /// ways of `head`, which the key was proved against. In three steps: the
    /// record of the ways says what is about to come (`way_pins`), then the
    /// head gets the way, then the record says what the head says. A stop
    /// between two of them leaves the ways of before or the new ones, and
    /// nothing reads as changed from outside. `new`: what is known of a new
    /// hardware key.
    pub(super) fn put_way_in(
        &self,
        turn: &Turn<'_>,
        key: &VaultKey,
        head: Head,
        way: WayOnDisk,
        at: usize,
        new: Option<NewKey<'_>>,
    ) -> Result<(), SecretError> {
        if head.ways.len() >= MAX_WAYS {
            return Err(SecretError::TooManyWays);
        }
        let mut ways = head.ways.clone();
        ways.insert(at.min(ways.len()), way);
        // Which ways there are from now on, and what a key granted, are
        // kept under the key of the vault first: the head is read without a
        // key and is only a hint.
        self.begin_ways(turn, key, HeadOnDisk::Now(head), &ways, new)?;
        self.step()?;
        // The head as it stands now: keeping the record wrote its index.
        let (key, mut head) = self.ways_to_change(turn)?;
        let held = turn.held()?;
        // The record of the ways has made it a head of format 4 already;
        // whatever holds a hardware key is one in any case.
        let has_a_key = ways.iter().any(|way| way.kind() == WayKind::HardwareKey);
        if head.format == FORMAT && has_a_key {
            head = raised(&key, &head)?;
        }
        head.ways = ways;
        self.write_head(held, &head)?;
        self.step()?;
        // The way is in. That the record says so as well is finished here;
        // if this does not get written, the note of before names exactly
        // these ways, and nothing reads as changed.
        if let Ok((key, head)) = self.ways_to_change(turn) {
            let _ = self.finish_ways(turn, &key, head);
        }
        Ok(())
    }
}
