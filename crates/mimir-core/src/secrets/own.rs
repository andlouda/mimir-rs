//! The secrets Mimir keeps in the vault for itself, and what a new key of
//! the vault does with each of them.
//!
//! A new key of the vault (another master password, a way less, the
//! takeover) seals every secret again, so that an old way opens nothing of
//! what is written from then on. It does not change what the old way could
//! read until then: whoever had the old way and a copy of the directory
//! has every secret as it was. For a password that is the user's to change.
//! For a long-lived key of Mimir's own it is Mimir's (finding V-M3 of the
//! audit of the vault, 25 December 2026): the private key of the record
//! went on sealing every new line to the same public key, readable for
//! whoever kept the old one.
//!
//! So every secret of Mimir's own says here what a new key does with it
//! ([`OWN`]), and `Vault::rekey` walks this table
//! ([`carried_under_a_new_key`]). A secret that is added to the vault
//! without a line here does not build: [`OWN_SECRETS`] is made from the
//! table.
//!
//! # Adding a secret of Mimir's own
//!
//! 1. One name: a line in [`OWN`] (and the number in its type). Names that
//!    are made (a number, a piece of a list): a line in [`OWN_FAMILIES`]
//!    with the function that knows them. Nothing else decides what
//!    [`is_own`] says; do not add a name to `is_own` by hand.
//! 2. Decide `on_new_key`, and write the reason into `why`:
//!    - it is **no key** (a list, a setting, a public key): `Carried`;
//!    - it is a **key whose holder gains nothing alone**, because what it
//!      seals counts only through something the vault keeps under its own
//!      key (the key of the seals and their index): `Carried`, and say
//!      what that something is;
//!    - it is a **key that goes on protecting what is written from now
//!      on** (the key of the record): `Rotated`, with the prefix its
//!      retired ones are kept under, and whoever keeps the secret makes the
//!      new one when it finds none under the name and a retired one beside
//!      it. Nobody removes a retired one by itself.
//!
//! # Entries that arrive with other branches
//!
//! Written here so that whoever merges them has the rule beside the name
//! (review of 25 December 2026, VH-M5). They are comments because their
//! names are not on this branch.
//!
//! - `w-audit-chain`: parked. Nothing of the chain of the logs is in this
//!   table, and nothing is to be added for it (third review of 25 December
//!   2026).
//! - `w-watch-touch`, `crate::key_yes::SECRET` (`mimir/yes-by-key`):
//!   `Carried`. The setting and the public key of the touch credential; no
//!   key material, and the credential stays the same key on the same
//!   hardware. `when_gone`: `Strictest` (the setting that asks for the
//!   touch), never `LeftOut`: "none" would read as "no touch asked".
//! - `w-resume-4`, `isolated_panes::KEY_NAME` (`sessions/isolated-key`):
//!   `Carried` if, like the key of the seals, what it seals counts only
//!   through the list the vault keeps (`sessions/isolated-marks` and its
//!   pieces); otherwise `Rotated`. `isolated_panes::HEAD_NAME`: `Carried`,
//!   no key. Its pieces: a line in [`OWN_FAMILIES`] with
//!   `isolated_panes::is_chunk_name`, `Carried`, no key. `when_gone` for
//!   each: `Strictest` (every pane isolated up to now), as
//!   [`crate::record::ISOLATION_MARKS`] here. (`w-isolation-keep` keeps its
//!   records as plain entries of the store and adds no secret.)
//!
//! Every entry needs its `when_gone` ([`WhenGone`]) and its `when_begun`
//! ([`WhenBegun`]): the table does not build without them.

use super::{Carried, SecretError, SecretId, Vault};

/// What a new key of the vault does with a secret that an old way could
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnNewKey {
    /// It is a key, and Mimir makes a new one: the secret leaves its name
    /// and is kept under `retired` and a number, for reading what was
    /// sealed to it. Whoever keeps the secret makes the new one when it
    /// next finds none under the name and a retired one beside it.
    Rotated { retired: &'static str },
    /// It is carried as it is; `OwnSecret::why` says why that gives
    /// nothing to whoever read it under the old key.
    Carried,
    /// It is carried as it is, and only the user can renew it, outside
    /// Mimir: the forms that make a new key of the vault say so.
    UserRenews,
}

/// One of Mimir's own secrets.
#[derive(Debug, Clone, Copy)]
pub struct OwnSecret {
    /// Its name in the vault.
    pub name: &'static str,
    pub on_new_key: OnNewKey,
    /// Why this is what a new key of the vault does with it.
    pub why: &'static str,
    /// What happens when the vault lists it and its file is gone.
    pub when_gone: WhenGone,
    /// How it reads when its first write was begun and there is no file.
    pub when_begun: WhenBegun,
}

/// How one of Mimir's own secrets reads whose first write was begun (the
/// index lists it without a number yet) and whose file is not there. Two
/// things look like that: the machine went off between the index and the
/// file, and somebody deleted the file of a write whose last step failed
/// (finding L3 of the review of `ea61f7d0`). The vault cannot tell them
/// apart, so every secret says which of the two is believed, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenBegun {
    /// As one that is gone ([`WhenGone`]): nothing else would tell that it
    /// was there, "none" would say something it does not know, and "gone"
    /// only makes Mimir stricter and is said.
    Missing { why: &'static str },
    /// As one that never was: something else tells that it was there, and
    /// its keeper finishes what a power cut broke off.
    Absent { why: &'static str },
}

/// What happens to one of Mimir's own secrets that the vault lists and
/// whose file is gone or does not open. Until then it reads as damaged,
/// which is the strict reading (nothing is made anew without a word). It
/// must not be the end, though: nothing could write the secret again, the
/// vault could never get a new key, and the only way on was to delete the
/// vault with every password in it (second review of 25 December 2026,
/// VH2-M2). So every secret says here what its way out is, and a secret
/// without one does not build.
#[derive(Debug, Clone, Copy)]
pub enum WhenGone {
    /// A new key of the vault writes [`GONE`] in its place: no value of
    /// the secret, so its keeper reads "there was one, and it does not
    /// read", as it did while the file was missing. Never "none", which a
    /// keeper answers by making a new one without a word: the witnesses
    /// outside the vault that would speak against that are plain files,
    /// and whoever deleted the secret can delete them too. `way_out` says
    /// what the user does; that act writes a real value over the mark.
    MarkedGone { way_out: &'static str },
    /// A new key of the vault leaves it out, because "none" opens nothing
    /// and makes nothing: `way_out` says why, and what follows.
    LeftOut { way_out: &'static str },
    /// "None" would open something (the marks of isolation: no mark reads
    /// as "never isolated"). A new key of the vault writes instead the
    /// strictest reading that ends: the function is given the time in
    /// milliseconds and returns what is kept from then on.
    Strictest(fn(u64) -> Vec<u8>),
}

/// A family of names of Mimir's own that are made, not listed: retired
/// keys by their number, pieces of a list by theirs.
#[derive(Debug, Clone, Copy)]
pub struct OwnFamily {
    /// What the names are, in words.
    pub what: &'static str,
    /// Whether this is one of its names. Exactly its own: a family must
    /// not take a name another secret uses.
    pub is: fn(&str) -> bool,
    pub on_new_key: OnNewKey,
    /// Why this is what a new key of the vault does with them.
    pub why: &'static str,
    /// What happens when the vault lists one and its file is gone.
    pub when_gone: WhenGone,
    /// How one reads whose first write was begun and has no file.
    pub when_begun: WhenBegun,
}

/// What the retired private keys of the record are called: this, and a
/// number that grows with every new key of the vault.
pub const RECORD_KEY_RETIRED: &str = "record/x25519-retired/";
/// From this many retired keys of one secret on, the page "Vault" says so
/// (`docs/SPEC.md`): a number no vault reaches by ordinary use (one for
/// each new master password or removed way). They are still all kept;
/// removing old ones is the user's act, which is not built yet.
pub const MANY_RETIRED: usize = 256;

/// Mimir's own secrets: the key and the index of the seals over rights
/// entries and what it keeps that only makes Mimir stricter (`crate::seal`),
/// the private key of the record of the agents (`crate::record_seal`) and
/// the marks of isolation of that record (`crate::record::ISOLATION_MARKS`,
/// the third review of 22 December 2026, M6), the two secrets of what the user
/// restricted (`crate::limits::register`), and what the logs ended with
/// (`crate::log_ends`).
pub const OWN: [OwnSecret; 9] = [
    OwnSecret {
        name: crate::seal::KEY_NAME,
        on_new_key: OnNewKey::Carried,
        why: "a seal counts only if the index of the seals in the vault holds it, and that \
              index cannot be written without the key of the vault: the old key of the seals \
              alone seals nothing that counts",
        when_gone: WhenGone::MarkedGone {
            way_out: "the seals read as unreadable, and the user makes them anew on the page \
                      AI",
        },
        when_begun: WhenBegun::Absent {
            why: "the index is written before it and a mark outside the vault after it: with \
                  a seal in the index, or the mark there, no key reads as unreadable; with \
                  neither, a power cut broke off the making, and the next opening finishes it",
        },
    },
    OwnSecret {
        name: crate::seal::INDEX_NAME,
        on_new_key: OnNewKey::Carried,
        why: "no key: the list of what is sealed, which is no secret beyond the vault",
        when_gone: WhenGone::MarkedGone {
            way_out: "as the key of the seals: unreadable, made anew by the user",
        },
        when_begun: WhenBegun::Absent {
            why: "its first write is an empty index, and the key is written right after it, \
                  which gives the index its number: until then there is no seal to lose",
        },
    },
    OwnSecret {
        name: crate::seal::STRICT_NAME,
        on_new_key: OnNewKey::Carried,
        why: "no key: what Mimir keeps that only makes it stricter",
        when_gone: WhenGone::LeftOut {
            way_out: "it is read only when the seals are made anew, and written again from \
                      the index when it says something else",
        },
        when_begun: WhenBegun::Absent {
            why: "a copy of what the index of the seals holds, which is written before it: \
                  the next change of the index writes it again",
        },
    },
    OwnSecret {
        name: crate::record_seal::RECORD_KEY,
        on_new_key: OnNewKey::Rotated {
            retired: RECORD_KEY_RETIRED,
        },
        why: "every line of the record is sealed to its public half: with the old private \
              key, whoever copies the record reads everything that is recorded from now on",
        when_gone: WhenGone::MarkedGone {
            way_out: "the record is orphaned, and the user makes its key anew on the page \
                      Vault",
        },
        when_begun: WhenBegun::Absent {
            why: "its public half beside the record is its witness: with it there, no key \
                  reads as orphaned; without it nothing was sealed yet, and a key is made",
        },
    },
    OwnSecret {
        name: super::WAY_PINS,
        on_new_key: OnNewKey::Carried,
        why: "no key: what each hardware key granted for its PIN, which a new key of the \
              vault reads to wrap the ways, the question it is asked (which stands in the \
              head in clear as well) and which other keys it denied",
        when_gone: WhenGone::LeftOut {
            way_out: "the ways cannot be vouched for, the page says so, and every change of \
                      the ways (a new key of the vault too, in the same step) writes the \
                      record anew from the head, with nothing known of any PIN",
        },
        when_begun: WhenBegun::Missing {
            why: "nothing else tells that there was one: \"none\" would vouch for whatever \
                  ways the head has. The page says that it is lost, and every change of the \
                  ways still works",
        },
    },
    OwnSecret {
        name: crate::record::ISOLATION_MARKS,
        on_new_key: OnNewKey::Carried,
        why: "no key: up to when the record of each pane is kept from clients",
        when_gone: WhenGone::Strictest(crate::record::marks_closed_through),
        when_begun: WhenBegun::Missing {
            why: "nothing else tells that a pane was isolated: \"none\" reads as \"never \
                  isolated\" and would open its record to clients. Missing keeps every \
                  record from them, and the page names the way out",
        },
    },
    OwnSecret {
        name: crate::limits::register::LIMITS_NAME,
        on_new_key: OnNewKey::Carried,
        why: "no key: the levels and sets of the sessions and the hook of this machine, as the \
              user restricted them",
        when_gone: WhenGone::MarkedGone {
            way_out: "the register reads as unreadable (never as \"nothing was restricted\"), \
                      so the strictest holds everywhere until the user makes the seals anew \
                      on the page AI, which writes it anew as well",
        },
        when_begun: WhenBegun::Absent {
            why: "its keeper has a mark outside the vault that says whether a register was \
                  made: with it, none reads as unreadable; without it, the making broke off, \
                  and the register is made again",
        },
    },
    OwnSecret {
        name: crate::limits::register::BARS_NAME,
        on_new_key: OnNewKey::Carried,
        why: "no key: the bar lists of the user",
        when_gone: WhenGone::MarkedGone {
            way_out: "as the levels and sets: one of the two without the other reads as \
                      unreadable",
        },
        when_begun: WhenBegun::Absent {
            why: "as the levels and sets, which are written after it: with them there, no bar \
                  lists read as unreadable",
        },
    },
    OwnSecret {
        name: crate::log_ends::ENDS_NAME,
        on_new_key: OnNewKey::Carried,
        why: "no key: what stood last in the logs, and how many lines the record had",
        when_gone: WhenGone::MarkedGone {
            way_out: "the next look at the logs finds something that vouches for nothing, \
                      says so in the log (`vault_log_cut`) and writes it anew; \"none\" would \
                      have hidden a log that was cut",
        },
        when_begun: WhenBegun::Missing {
            why: "nothing else tells what the logs ended with: \"none\" would hide a log that \
                  was cut. Missing costs one entry in the log after a power cut at the very \
                  first write, and the same look writes it anew",
        },
    },
];

/// The families of names of Mimir's own ([`OwnFamily`]).
pub const OWN_FAMILIES: [OwnFamily; 1] = [OwnFamily {
    what: "the keys the record had before the vault got a new key",
    is: is_retired_record_key,
    on_new_key: OnNewKey::Carried,
    why: "kept for reading what was sealed to them; nothing new is sealed to one, and \
          nothing removes one by itself",
    when_gone: WhenGone::LeftOut {
        way_out: "what was sealed to it does not open any more; the record says how many \
                  files it could not open",
    },
    when_begun: WhenBegun::Missing {
        why: "only a new key of the vault writes one, whole and with its number: one that is \
              only begun is nothing Mimir leaves behind, and nothing else names it",
    },
}];

fn is_retired_record_key(name: &str) -> bool {
    SecretId::new(name).is_some_and(|id| retired_number(RECORD_KEY_RETIRED, &id).is_some())
}

/// The names of [`OWN`]. Mimir never deletes one of them while the vault is
/// locked, and whoever finds one gone would make it anew and lose what it
/// protected without a word. So in a vault of format 3 a note of a
/// deletion counts for nothing for them, and one that the sealed index
/// lists and whose file is gone is damaged, never absent (`handed_out`).
pub const OWN_SECRETS: [&str; OWN.len()] = {
    let mut names = [""; OWN.len()];
    let mut at = 0;
    while at < OWN.len() {
        names[at] = OWN[at].name;
        at += 1;
    }
    names
};

/// Whether this is one of Mimir's own secrets: one of [`OWN_SECRETS`], or
/// a name of one of [`OWN_FAMILIES`]. Nothing else: a name that only looks
/// like one (another number form, another prefix) is the user's.
pub fn is_own(id: &SecretId) -> bool {
    OWN_SECRETS.contains(&id.as_str()) || family_of(id).is_some()
}

/// Whether this is a name of one of [`OWN_FAMILIES`].
pub(super) fn is_of_a_family(id: &SecretId) -> bool {
    family_of(id).is_some()
}

fn family_of(id: &SecretId) -> Option<&'static OwnFamily> {
    OWN_FAMILIES.iter().find(|family| (family.is)(id.as_str()))
}

/// What a new key of the vault does with the secret of this name: for one
/// of Mimir's own what [`OWN`] says, for a retired one that it is carried
/// (it is kept for reading), and for every secret of the user's (a
/// password, a passphrase, the seed of one of Mimir's SSH keys) that only
/// the user can renew it.
pub fn on_new_key(id: &SecretId) -> OnNewKey {
    if let Some(own) = OWN.iter().find(|own| own.name == id.as_str()) {
        return own.on_new_key;
    }
    if let Some(family) = family_of(id) {
        return family.on_new_key;
    }
    OnNewKey::UserRenews
}

/// The number of a retired secret under this prefix; `None` for any other
/// name. A number is written without a sign and without leading zeros, so
/// that each has one name.
pub fn retired_number(retired: &str, id: &SecretId) -> Option<u64> {
    let digits = id.as_str().strip_prefix(retired)?;
    let number: u64 = digits.parse().ok()?;
    (number.to_string() == digits).then_some(number)
}

/// What a vault with a new key carries, from what the old one kept: the
/// table [`OWN`] walked. A secret that is [`OnNewKey::Rotated`] leaves its
/// name and gets the next retired one, with a number of a write of its own
/// (`next` grows by one for each). Everything else is carried as it is,
/// every retired secret too. Nothing drops a retired secret by itself,
/// ever: not a new key, and not whoever keeps the secret (what was sealed
/// to it could not be read again; a rule that tried to tell when none is
/// needed any more deleted them all when a directory listed as empty,
/// review of 25 December 2026, VH2-H1). They are 32 bytes each, one for
/// each new key of the vault; see [`MANY_RETIRED`].
///
/// `lost` are the secrets the index lists and whose files are gone or do not
/// open: a retired one among them keeps its number, so that none is given
/// twice (review of the branch, L1). Only those: the number in the name of a
/// file somebody put there is not asked.
pub(super) fn carried_under_a_new_key(
    mut carried: Vec<Carried>,
    mut next: u64,
    lost: &[SecretId],
) -> Result<(Vec<Carried>, u64), SecretError> {
    for own in &OWN {
        let retired = match own.on_new_key {
            OnNewKey::Rotated { retired } => retired,
            OnNewKey::Carried | OnNewKey::UserRenews => continue,
        };
        let numbers = |carried: &[Carried]| -> Vec<u64> {
            carried
                .iter()
                .map(|(id, _, _)| id)
                .chain(lost)
                .filter_map(|id| retired_number(retired, id))
                .collect()
        };
        // The mark of a key that is gone is no key: it is not retired, or
        // the name would be empty and its keeper would find "none".
        let at = carried
            .iter()
            .position(|(id, secret, _)| id.as_str() == own.name && secret.expose() != GONE);
        if let Some(at) = at {
            let last = numbers(&carried).into_iter().max().unwrap_or(0);
            let number = last.checked_add(1).ok_or(SecretError::Damaged)?;
            let id = SecretId::new(&format!("{retired}{number}")).ok_or(SecretError::Damaged)?;
            next = next.checked_add(1).ok_or(SecretError::Damaged)?;
            let (_, secret, _) = carried.remove(at);
            carried.push((id, secret, next));
        }
    }
    Ok((carried, next))
}

/// What a new key of the vault makes final when a secret of Mimir's own is
/// missing or does not open: said in the forms that make a new key before
/// they are sent, and written into the log for each such secret once the
/// new key stands (third review of 25 December 2026, VH3-M4; before,
/// it went without a word).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GivenUp {
    /// The key or the index of the seals over rights entries (or what is
    /// kept beside them): the seals have to be made anew, and every entry
    /// confirmed again.
    Seals,
    /// The key of the record: it has to be made anew, and what was
    /// recorded sealed before does not open any more.
    RecordKey,
    /// A key the record had before: what was sealed to it does not open
    /// any more.
    EarlierRecordKey,
    /// The marks of isolation: the record of every pane up to now stays
    /// closed to clients.
    IsolationMarks,
    /// The record of the ways: nothing is known of the PIN of any hardware
    /// key until it is added again.
    WayRecord,
    /// What the user restricted: the strictest holds everywhere until the
    /// seals (and with them the register) are made anew.
    Restrictions,
    /// What the logs ended with: whether lines were cut off their ends
    /// before now cannot be told any more.
    LogEnds,
}

impl GivenUp {
    /// Every kind, for the lists that have to know them all.
    pub const ALL: [Self; 7] = [
        Self::Seals,
        Self::RecordKey,
        Self::EarlierRecordKey,
        Self::IsolationMarks,
        Self::WayRecord,
        Self::Restrictions,
        Self::LogEnds,
    ];

    /// The word of its entry in the log (`crate::audit::VAULT_ACTIONS`).
    pub fn word(self) -> &'static str {
        match self {
            Self::Seals => "vault_given_up_seals",
            Self::RecordKey => "vault_given_up_record_key",
            Self::EarlierRecordKey => "vault_given_up_earlier_record_key",
            Self::IsolationMarks => "vault_given_up_isolation_marks",
            Self::WayRecord => "vault_given_up_way_record",
            Self::Restrictions => "vault_given_up_restrictions",
            Self::LogEnds => "vault_given_up_log_ends",
        }
    }
}

/// What is given up with this secret of Mimir's own; `None` for a secret
/// of the user's.
pub fn given_up(id: &SecretId) -> Option<GivenUp> {
    let name = id.as_str();
    let seals = [
        crate::seal::KEY_NAME,
        crate::seal::INDEX_NAME,
        crate::seal::STRICT_NAME,
    ];
    if seals.contains(&name) {
        Some(GivenUp::Seals)
    } else if name == crate::record_seal::RECORD_KEY {
        Some(GivenUp::RecordKey)
    } else if name == crate::record::ISOLATION_MARKS {
        Some(GivenUp::IsolationMarks)
    } else if name == super::WAY_PINS {
        Some(GivenUp::WayRecord)
    } else if name == crate::limits::register::LIMITS_NAME
        || name == crate::limits::register::BARS_NAME
    {
        Some(GivenUp::Restrictions)
    } else if name == crate::log_ends::ENDS_NAME {
        Some(GivenUp::LogEnds)
    } else if is_retired_record_key(name) {
        Some(GivenUp::EarlierRecordKey)
    } else {
        None
    }
}

impl Vault {
    /// The secrets of Mimir's own in the open vault that are missing or do
    /// not open, one entry for each: what a new key of the vault would make
    /// final now ([`GivenUp`]). Empty for a vault without an index.
    pub fn own_given_up(&self) -> Result<Vec<GivenUp>, SecretError> {
        let found = self.findings()?;
        Ok(found
            .missing
            .iter()
            .chain(&found.rolled_back)
            .chain(&found.foreign)
            .filter_map(given_up)
            .collect())
    }
}

/// What stands in the place of a secret that is [`WhenGone::MarkedGone`]:
/// no key (not 32 bytes), no index and no list (no JSON).
pub const GONE: &[u8] = b"mimir: gone";

/// What happens when the vault lists this secret and its file is gone;
/// `None` for a secret of the user's (it stops a new key until the user
/// deletes it by name).
pub fn when_gone(id: &SecretId) -> Option<WhenGone> {
    if let Some(own) = OWN.iter().find(|own| own.name == id.as_str()) {
        return Some(own.when_gone);
    }
    family_of(id).map(|family| family.when_gone)
}

/// Whether this secret counts as gone, not as never there, when its first
/// write was begun and there is no file ([`WhenBegun`]). A secret of the
/// user's is then simply not there.
pub(super) fn begun_is_missing(id: &SecretId) -> bool {
    let when_begun = OWN
        .iter()
        .find(|own| own.name == id.as_str())
        .map(|own| own.when_begun)
        .or_else(|| family_of(id).map(|family| family.when_begun));
    matches!(when_begun, Some(WhenBegun::Missing { .. }))
}

/// What a vault with a new key carries in the place of Mimir's own secrets
/// that are gone (`missing`: listed, and the file away): nothing for one
/// that is left out, the mark [`GONE`] for one whose keeper must not find
/// "none", and its strictest reading for one where "none" would open
/// something ([`WhenGone`]). `None` if one of `missing` is not Mimir's
/// own: then the new key does not go through.
pub(super) fn carried_for_the_gone(
    mut carried: Vec<Carried>,
    mut next: u64,
    missing: &[SecretId],
    now_ms: u64,
) -> Result<Option<(Vec<Carried>, u64)>, SecretError> {
    for id in missing {
        match when_gone(id) {
            None => return Ok(None),
            Some(WhenGone::LeftOut { .. }) => {}
            Some(WhenGone::MarkedGone { .. }) => {
                next = next.checked_add(1).ok_or(SecretError::Damaged)?;
                carried.retain(|(known, _, _)| known != id);
                carried.push((id.clone(), super::Secret::new(GONE.to_vec()), next));
            }
            Some(WhenGone::Strictest(strictest)) => {
                next = next.checked_add(1).ok_or(SecretError::Damaged)?;
                carried.retain(|(known, _, _)| known != id);
                carried.push((id.clone(), super::Secret::new(strictest(now_ms)), next));
            }
        }
    }
    Ok(Some((carried, next)))
}

#[cfg(test)]
#[path = "own_tests.rs"]
mod tests;
