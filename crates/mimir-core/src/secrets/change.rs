//! Reading a secret, changing it and writing it back, in one turn at the
//! vault (`docs/SPEC.md`, "Eine Einschränkung endet nur durch deinen
//! Klick").
//!
//! `get` and then `put` are two turns: what another window of Mimir wrote in
//! between is lost without a word. For what the user restricted that would be
//! a restriction that ends without a click. Here the turn is held, and with
//! it the lock on the directory of the vault, from the read to the end of the
//! write.
//!
//! The key and the head come from the one place that hands them out
//! ([`Vault::key_and_head`]), once for both: the write goes under the very
//! head the read was made under, and a head that does not prove the key ends
//! the change before anything is read (finding V-H1 of the audit of 25
//! December 2026).

use super::{Secret, SecretError, SecretId, Use, Vault};

impl Vault {
    /// Hands `change` the secret of this name as it is now (`None` if there
    /// is none) and keeps what it makes of it. `Ok(false)` if it made
    /// nothing: then nothing is written. An error of the read ends it before
    /// `change` is asked: nothing is made anew over a secret that is there
    /// and does not read, or that the vault lists and is gone.
    ///
    /// Never counts as a use of the vault ([`Vault::put_quietly`]).
    /// `change` must not ask the vault for anything: its turn is taken. Nor
    /// may it take a turn that somebody holds while they ask the vault
    /// ([`crate::turns`]).
    pub fn change_quietly(
        &self,
        id: &SecretId,
        change: &mut dyn FnMut(Option<&Secret>) -> Option<Secret>,
    ) -> Result<bool, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        let before = self.secret_under(&key, &head, id)?;
        let after = {
            let _changing = crate::turns::changing();
            change(before.as_ref())
        };
        let Some(after) = after else {
            return Ok(false);
        };
        self.put_under(&turn, &key, head, id, &after)?;
        Ok(true)
    }

    /// Keeps `secret` under this name unless one that `reads` is there: for
    /// the user's own act that makes a secret of Mimir's anew after it was
    /// lost. `Ok(false)` if one that reads is there, and then nothing is
    /// written. The look and the write are one turn: a window that made it
    /// anew a moment before is not written over.
    ///
    /// The one difference to [`Vault::change_quietly`]: a secret that is
    /// listed and gone, or that does not open, is no error here but what is
    /// to be replaced. Every other failure ends it, and nothing is written.
    pub(crate) fn replace_lost_quietly(
        &self,
        id: &SecretId,
        secret: &Secret,
        reads: fn(&Secret) -> bool,
    ) -> Result<bool, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        match self.secret_under(&key, &head, id) {
            Ok(Some(there)) if reads(&there) => return Ok(false),
            Ok(_) | Err(SecretError::Damaged) => {}
            Err(failure) => return Err(failure),
        }
        self.put_under(&turn, &key, head, id, secret)?;
        Ok(true)
    }
}
