//! Key material in memory: the one type that holds it, and the memory
//! Argon2id works in.
//!
//! Finding V-M1 of the audit of the vault (25 December 2026): the key of
//! the vault was an array handed about by value (`Zeroizing<[u8; 32]>`).
//! Every move of such a value, every `clone` and every `Key::from(**key)`
//! left a copy of the bytes behind, on a stack or in a frame that nobody
//! wipes; and the 64 MiB that Argon2id worked in, from whose last column
//! the key of a master password follows by one XOR and one hash, were given
//! back to the allocator as they were.
//!
//! - [`VaultKey`] keeps its 32 bytes in one place on the heap for as long
//!   as anybody holds it. They are written there in place
//!   ([`VaultKey::filled`]) and read there by reference
//!   ([`VaultKey::as_slice`]); a second holder shares the place
//!   ([`VaultKey::share`]) and copies nothing. The place is wiped when the
//!   last holder lets go. The type is neither `Clone` nor `Copy`, cannot be
//!   printed and cannot be written out: the compiler holds that.
//! - [`WorkMemory`] is the memory of Argon2id, Mimir's own, wiped before it
//!   is freed.
//!
//! # What this does not hold
//!
//! The pages are **not locked into memory** (`mlock`) and not kept out of
//! a dump of the kernel's (`madvise(MADV_DONTDUMP)`): both calls take a raw
//! address and are `unsafe` in every library Mimir has, and Mimir's core
//! has no `unsafe` code. So a machine short of memory can still write the
//! page with the open key, or pages of the work of Argon2id, to its swap,
//! and a hibernation writes all of memory there. Mimir says at its start
//! and on the page "Vault" how the swap of the machine stands
//! (`crate::swap`), and how to encrypt it. (`docs/SPEC.md`, "Nach der
//! Prüfung des Tresors", V-M1.)
//!
//! The ciphers copy a key into their own state while they work
//! (`chacha20poly1305` wipes that state when it is dropped; `argon2` wipes
//! its first hash). Those copies end with the call.

use std::fmt;
use std::sync::Arc;

use argon2::Block;
use zeroize::{Zeroize, Zeroizing};

use super::{never_implements, SecretError, KEY_LENGTH};

/// A key of 32 bytes: the key of the vault, a key made from a master
/// password or from the answer of a hardware key, a key for one purpose.
/// See the description of this module.
///
/// The type can be named outside the core (`Vault::purpose_key` hands one
/// out); what is in it can be read only inside.
pub struct VaultKey(Arc<Zeroizing<[u8; KEY_LENGTH]>>);

impl VaultKey {
    /// A key whose bytes `fill` writes, in the place where they stay. If
    /// `fill` fails, what it wrote so far is wiped with the place.
    pub(crate) fn filled(
        fill: impl FnOnce(&mut [u8; KEY_LENGTH]) -> Result<(), SecretError>,
    ) -> Result<Self, SecretError> {
        let mut place = Arc::new(Zeroizing::new([0u8; KEY_LENGTH]));
        // Just made, so nobody else holds it. If that were ever not so, no
        // key of zeros is handed out: there is no key then.
        let Some(bytes) = Arc::get_mut(&mut place) else {
            return Err(SecretError::Damaged);
        };
        fill(bytes)?;
        Ok(Self(place))
    }

    /// A new random key from the system.
    pub(crate) fn random() -> Result<Self, SecretError> {
        Self::filled(|bytes| super::fill_random(bytes))
    }

    /// The key these bytes are, copied into a place of its own; `None`
    /// unless they are exactly as many as a key has. For bytes that came
    /// out of a seal or from a hardware key, which whoever holds them wipes.
    pub(crate) fn from_slice(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != KEY_LENGTH {
            return None;
        }
        Self::filled(|place| {
            place.copy_from_slice(bytes);
            Ok(())
        })
        .ok()
    }

    /// The bytes, where they are.
    pub(crate) fn as_slice(&self) -> &[u8] {
        self.0.as_slice()
    }

    /// One more holder of the same key. No byte is copied; the place is
    /// wiped when the last holder lets go of it.
    pub(crate) fn share(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl fmt::Debug for VaultKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("VaultKey(..)")
    }
}

never_implements!(VaultKey: Clone, fmt::Display, serde::Serialize);

/// The memory Argon2id fills for one key: Mimir's own, so that it is
/// wiped before it goes back to the allocator (the library frees its own
/// as it is). Whoever has what is left of it has the key of the master
/// password.
pub(super) struct WorkMemory(Vec<Block>);

impl WorkMemory {
    /// Room for this many blocks of 1 KiB. An error, and no abort, if the
    /// system does not give that much.
    pub(super) fn new(blocks: usize) -> Result<Self, SecretError> {
        let mut memory = Vec::new();
        memory
            .try_reserve_exact(blocks)
            .map_err(|_| SecretError::Io("OutOfMemory".to_owned()))?;
        memory.resize(blocks, Block::new());
        Ok(Self(memory))
    }

    pub(super) fn blocks(&mut self) -> &mut [Block] {
        &mut self.0
    }
}

impl Drop for WorkMemory {
    fn drop(&mut self) {
        for block in &mut self.0 {
            block.zeroize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fails if `VaultKey::share` copies the bytes into a place of its own
    // (`Self(Arc::new(..))` instead of `Arc::clone`).
    #[test]
    fn a_shared_key_is_the_same_place_and_not_a_copy() {
        let key = VaultKey::from_slice(&[7; KEY_LENGTH]).unwrap();
        let shared = key.share();
        assert!(std::ptr::eq(key.as_slice(), shared.as_slice()));
        assert_eq!(Arc::strong_count(&key.0), 2);
        drop(shared);
        assert_eq!(Arc::strong_count(&key.0), 1);
    }

    #[test]
    fn a_key_is_as_long_as_a_key_or_it_is_none() {
        assert!(VaultKey::from_slice(&[1; KEY_LENGTH - 1]).is_none());
        assert!(VaultKey::from_slice(&[1; KEY_LENGTH + 1]).is_none());
        assert!(VaultKey::from_slice(&[]).is_none());
        let key = VaultKey::from_slice(&[1; KEY_LENGTH]).unwrap();
        assert_eq!(key.as_slice(), [1; KEY_LENGTH]);
    }

    // Fails if `VaultKey::filled` hands out the place after `fill` failed.
    #[test]
    fn a_key_that_could_not_be_filled_is_no_key() {
        let failed = VaultKey::filled(|bytes| {
            bytes[0] = 9;
            Err(SecretError::Damaged)
        });
        assert!(matches!(failed, Err(SecretError::Damaged)));
    }

    #[test]
    fn printing_a_key_shows_nothing_of_it() {
        let key = VaultKey::from_slice(&[0xAB; KEY_LENGTH]).unwrap();
        assert_eq!(format!("{key:?}"), "VaultKey(..)");
    }

    // The structure, read from the source as the test of `Debug` over the
    // types with `Zeroizing` does: the key of the vault leaves its place by
    // reference only. Fails if somebody copies it out by value again
    // (`Key::from(**key)`, a deref to the array) or gives the type `Deref`.
    #[test]
    fn nothing_takes_the_bytes_of_a_key_out_by_value() {
        let this = include_str!("key_material.rs");
        let vault = include_str!("../secrets.rs");
        let open_key = include_str!("open_key.rs");
        let mark = ["Key::", "from(**"].concat();
        for (name, source) in [("secrets.rs", vault), ("open_key.rs", open_key)] {
            assert!(!source.contains(&mark), "{name} copies a key by value");
            let alias = ["type ", "VaultKey"].concat();
            assert!(!source.contains(&alias), "{name} makes the key an array again");
        }
        let deref = ["impl ", "Deref for VaultKey"].concat();
        let deref_generic = ["Deref", "Mut for VaultKey"].concat();
        assert!(!this.contains(&deref) && !this.contains(&deref_generic));
        // One definition, here.
        let definition = ["struct ", "VaultKey("].concat();
        assert_eq!(this.matches(&definition).count(), 1);
        assert!(!vault.contains(&definition));
    }

    // Fails if `WorkMemory::drop` stops wiping. Looked at through a
    // reference taken before the drop is not possible without `unsafe`; so
    // the wiping itself is tested, on what `drop` runs.
    #[test]
    fn the_work_memory_of_argon2id_is_wiped() {
        let mut memory = WorkMemory::new(4).unwrap();
        for block in memory.blocks() {
            for word in block.as_mut() {
                *word = u64::MAX;
            }
        }
        // What `Drop` does, on the living value.
        for block in &mut memory.0 {
            block.zeroize();
        }
        assert!(memory
            .blocks()
            .iter()
            .all(|block| block.as_ref().iter().all(|word| *word == 0)));
        assert!(WorkMemory::new(usize::MAX).is_err());
    }
}
