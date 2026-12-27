//! Reading a secret, changing it and writing it back, in one turn at the
//! vault (`docs/SPEC.md`, "Eine Einschränkung endet nur durch deinen
//! Klick").
//!
//! `get` and then `put` are two turns: what another window of Mimir wrote in
//! between is lost without a word. For what the user restricted that would be
//! a restriction that ends without a click. Here the turn is held, and with
//! it the lock on the directory of the vault, from the read to the end of the
//! write.

use super::{Secret, SecretError, SecretId, Vault};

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
        let key = self.opened_quietly()?;
        let before = self.get_with(key.clone(), id)?;
        let after = {
            let _changing = crate::turns::changing();
            change(before.as_ref())
        };
        let Some(after) = after else {
            return Ok(false);
        };
        self.put_in_turn(&turn, key, id, &after)?;
        Ok(true)
    }
}
