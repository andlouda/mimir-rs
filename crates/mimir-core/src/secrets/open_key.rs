//! The key of the open vault, and the head it was opened from.
//!
//! A key in memory says nothing by itself about the head that is on disk
//! now. Another Mimir may have given the vault a new key; and a process of
//! the same user that can write the directory of the vault can put any
//! file in the place of the head, with no key at all. A head of the first
//! format is such a file: it parses without a key, and names no index and
//! no directory of entries. Believed as it is, it turned every secret of
//! Mimir's own into "not there", and Mimir made them anew (finding V-H1 of
//! the audit of the vault, 25 December 2026).
//!
//! So the open vault remembers what its key opened ([`OpenedFrom`]): the
//! format of that head, its directory of entries and the nonce of its
//! proof. The key leaves the memory of the vault through one function
//! (`Vault::key_and_head`), and only together with a head read from the
//! disk at that moment that [`proved_by`] accepts:
//!
//! - **the head proves the key**: its proof opens under the key in memory,
//!   for the head of the first format as for every other;
//! - **the format never goes back**: a head of an older format than the one
//!   opened is refused even where it proves the key (the head a vault had
//!   before it was moved over proves the same key);
//! - **in the same format it is the same head**: the same directory of
//!   entries and the same proof.
//!
//! Anything else locks the vault, as a key that another Mimir replaced
//! does. Whoever holds the key therefore holds a head that was proved with
//! it, whatever they go on to do with that head.

use super::{
    open, FirstHead, Head, HeadOnDisk, VaultKey, CHECK, ENTRIES, FIRST_CHECK_BOUND_TO,
    FIRST_FORMAT,
};

/// What the key in memory opened: the format of the head, the name of its
/// directory of entries, and the nonce of its proof (new with every key).
/// No secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OpenedFrom {
    format: u32,
    entries: String,
    check: String,
}

impl OpenedFrom {
    /// Of a head in the form that has ways (format 2 or 3).
    pub(super) fn of(head: &Head) -> Self {
        Self {
            format: head.format,
            entries: head.entries_name().to_owned(),
            check: head.check.nonce.clone(),
        }
    }

    /// Of a head of the first format: a vault that was opened and could not
    /// be moved over.
    pub(super) fn of_first(first: &FirstHead) -> Self {
        Self {
            format: FIRST_FORMAT,
            entries: ENTRIES.to_owned(),
            check: first.check.nonce.clone(),
        }
    }
}

/// The key of the open vault with what it opened.
pub(super) struct OpenKey {
    pub(super) key: VaultKey,
    pub(super) from: OpenedFrom,
}

/// Whether `head`, as it is on disk now, is still a head of the vault that
/// `key` opened from `from`; then what the key opens now (the same, or a
/// newer format of the same key). `None` for every other head: the vault
/// locks.
///
/// The one rule; see the description of this module.
pub(super) fn proved_by(
    key: &VaultKey,
    from: &OpenedFrom,
    head: &HeadOnDisk,
) -> Option<OpenedFrom> {
    let now = match head {
        HeadOnDisk::First(first) => {
            let proof = open(key, &first.check, FIRST_CHECK_BOUND_TO)?;
            (proof.expose() == CHECK).then(|| OpenedFrom::of_first(first))?
        }
        HeadOnDisk::Now(head) => {
            let proof = open(key, &head.check, &head.check_bound_to())?;
            (proof.expose() == CHECK).then(|| OpenedFrom::of(head))?
        }
    };
    if now.format < from.format {
        return None;
    }
    if now.format == from.format && now != *from {
        return None;
    }
    Some(now)
}
