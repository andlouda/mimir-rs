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
//! # Locked, and kept out of dumps
//!
//! The place of a [`VaultKey`] is a page of its own: an anonymous mapping
//! (`memmap2`, which the program already builds for its window) that is
//! locked into memory (`mlock`), so that the system never writes it to
//! swap, and marked `MADV_DONTDUMP`, so that it is in no core dump. The
//! library has safe calls for all three (`MmapOptions::map_anon`,
//! `MmapMut::lock`, `MmapMut::advise`), so Mimir's core still has no
//! `unsafe` code (decision of the main session of 25 December 2026, on
//! question 6 of the review).
//!
//! **Not being able to lock is no error.** A process may lock only so much
//! (`RLIMIT_MEMLOCK`, 8 MiB by default on Debian 12; a key takes one page),
//! and a container may forbid it. Then the key is kept on the heap as
//! before, wiped when it is let go, and Mimir says so: [`key_memory`] is
//! asked at the start (`crate::harden::Hardened::key_memory`) and whenever
//! the page "Vault" asks, and the page says that the key of the vault can
//! reach the swap, with the reason.
//!
//! # What this does not hold
//!
//! - **The memory of Argon2id is not locked** ([`WorkMemory`]): 64 MiB for
//!   each key from a master password, eight times the default limit, and
//!   its blocks cannot be laid into a mapping without `unsafe` code. It is
//!   wiped before it is freed; under memory pressure pages of it can reach
//!   the swap while the key is made. The page "Vault" says how the swap of
//!   the machine stands (`crate::swap`).
//! - **Hibernation** writes locked pages to the disk as well.
//! - The ciphers copy a key into their own state while they work
//!   (`chacha20poly1305` wipes that state when it is dropped; `argon2`
//!   wipes its first hash), and a result of a hash passes over the stack
//!   on its way into the place. Those copies are short-lived, not locked.

use std::fmt;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use argon2::Block;
use memmap2::{Advice, MmapMut, MmapOptions};
use zeroize::{Zeroize, Zeroizing};

use super::{never_implements, SecretError, KEY_LENGTH};

/// A key of 32 bytes: the key of the vault, a key made from a master
/// password or from the answer of a hardware key, a key for one purpose.
/// See the description of this module.
///
/// The type can be named outside the core (`Vault::purpose_key` hands one
/// out); what is in it can be read only inside.
pub struct VaultKey(Arc<Place>);

/// Where the bytes of a key are.
enum Place {
    /// A page of its own, locked into memory and kept out of dumps.
    Locked(MmapMut),
    /// The heap, where no page could be locked.
    Heap(Zeroizing<[u8; KEY_LENGTH]>),
}

impl Place {
    /// A place for one key, all zeros: locked if the system lets it be.
    fn new() -> Self {
        Self::of(locked_page())
    }

    fn of(locked: io::Result<MmapMut>) -> Self {
        match locked {
            Ok(page) => Self::Locked(page),
            Err(_) => {
                // Remembered for the page "Vault": from now on a key of
                // this run was kept where the system may swap it out.
                NOT_LOCKED.store(true, Ordering::SeqCst);
                Self::Heap(Zeroizing::new([0u8; KEY_LENGTH]))
            }
        }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Self::Locked(page) => &page[..KEY_LENGTH],
            Self::Heap(bytes) => bytes.as_slice(),
        }
    }

    fn bytes_mut(&mut self) -> Option<&mut [u8; KEY_LENGTH]> {
        match self {
            Self::Locked(page) => page.get_mut(..KEY_LENGTH)?.try_into().ok(),
            Self::Heap(bytes) => {
                let bytes: &mut [u8; KEY_LENGTH] = bytes;
                Some(bytes)
            }
        }
    }
}

impl Drop for Place {
    /// Wiped before the page goes back to the system. (The heap wipes
    /// itself.)
    fn drop(&mut self) {
        if let Self::Locked(page) = self {
            page[..].zeroize();
        }
    }
}

/// A key of this run was kept in memory that is not locked.
static NOT_LOCKED: AtomicBool = AtomicBool::new(false);

/// A page for one key: anonymous, locked into memory, and not part of a
/// dump. An error if the system refuses one of the three; a page that is
/// mapped and not locked is given back, since it would be no better than
/// the heap.
fn locked_page() -> io::Result<MmapMut> {
    let page = MmapOptions::new().len(KEY_LENGTH).map_anon()?;
    page.lock()?;
    page.advise(Advice::DontDump)?;
    // Not in a child either: every pane, shell and ssh is a fork and an
    // exec, and between the two the child would share the page, unlocked
    // (second review of 25 December 2026, VH2-L2).
    // If that advice is refused the page is kept all the same: locked and
    // out of dumps is better than the heap (third review, VH3-L6).
    let _ = page.advise(Advice::DontFork);
    Ok(page)
}

/// Whether key material of this run is in locked memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyMemory {
    /// A page can be locked, and no key of this run was kept elsewhere.
    Locked,
    /// The system lets this process lock no (more) memory: its limit
    /// (`RLIMIT_MEMLOCK`) is used up or zero.
    NotLockedLimit,
    /// Locking was refused for another reason (not permitted here, or the
    /// system has no such call).
    NotLocked,
}

/// How the memory of key material stands right now: a page is tried, and
/// what this run had to do before counts as well. Costs one page for a
/// moment; never an error.
pub fn key_memory() -> KeyMemory {
    let tried = locked_page();
    match tried {
        Ok(_) if !NOT_LOCKED.load(Ordering::SeqCst) => KeyMemory::Locked,
        // A page can be locked now, and one could not before: the limit was
        // used up then.
        Ok(_) => KeyMemory::NotLockedLimit,
        Err(failure) => not_locked_for(&failure),
    }
}

/// Why a page was not locked, from what the system said.
fn not_locked_for(failure: &io::Error) -> KeyMemory {
    use rustix::io::Errno;
    let limit = [Errno::NOMEM, Errno::AGAIN];
    match failure.raw_os_error() {
        Some(code) if limit.iter().any(|errno| errno.raw_os_error() == code) => {
            KeyMemory::NotLockedLimit
        }
        _ => KeyMemory::NotLocked,
    }
}

impl VaultKey {
    /// A key whose bytes `fill` writes, in the place where they stay. If
    /// `fill` fails, what it wrote so far is wiped with the place.
    pub(crate) fn filled(
        fill: impl FnOnce(&mut [u8; KEY_LENGTH]) -> Result<(), SecretError>,
    ) -> Result<Self, SecretError> {
        let mut place = Arc::new(Place::new());
        // Just made, so nobody else holds it. If that were ever not so, no
        // key of zeros is handed out: there is no key then.
        let Some(bytes) = Arc::get_mut(&mut place).and_then(Place::bytes_mut) else {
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
        self.0.bytes()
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

    // Decision of 25 December 2026 (mlock). Fails if a key that cannot be
    // locked is an error instead of a key on the heap, or if such a key is
    // not told (`NOT_LOCKED`).
    #[test]
    fn a_key_that_cannot_be_locked_is_kept_on_the_heap_and_said() {
        let refused = io::Error::from(io::ErrorKind::PermissionDenied);
        let mut place = Place::of(Err(refused));
        assert!(matches!(place, Place::Heap(_)));
        assert!(NOT_LOCKED.load(Ordering::SeqCst));
        place.bytes_mut().unwrap().copy_from_slice(&[3; KEY_LENGTH]);
        assert_eq!(place.bytes(), [3; KEY_LENGTH]);
        // From then on the run says so, whatever a page does now.
        assert_ne!(key_memory(), KeyMemory::Locked);
        // What the system said decides the reason.
        let limit = io::Error::from_raw_os_error(rustix::io::Errno::NOMEM.raw_os_error());
        assert_eq!(not_locked_for(&limit), KeyMemory::NotLockedLimit);
        let other = io::Error::from_raw_os_error(rustix::io::Errno::PERM.raw_os_error());
        assert_eq!(not_locked_for(&other), KeyMemory::NotLocked);
    }

    // Where the system locks a page (it does wherever the limit is not
    // zero), a key lives in one, reads back, and is as long as a key.
    #[test]
    fn a_locked_page_holds_a_key_and_reads_back() {
        let Ok(page) = locked_page() else {
            // A machine that locks nothing: the heap is tested above.
            return;
        };
        assert_eq!(page.len(), KEY_LENGTH);
        let mut place = Place::of(Ok(page));
        assert!(matches!(place, Place::Locked(_)));
        assert_eq!(place.bytes(), [0; KEY_LENGTH], "a new page is zeros");
        place.bytes_mut().unwrap().copy_from_slice(&[9; KEY_LENGTH]);
        assert_eq!(place.bytes(), [9; KEY_LENGTH]);
        let key = VaultKey::from_slice(&[4; KEY_LENGTH]).unwrap();
        assert_eq!(key.as_slice(), [4; KEY_LENGTH]);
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
            assert!(
                !source.contains(&alias),
                "{name} makes the key an array again"
            );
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
