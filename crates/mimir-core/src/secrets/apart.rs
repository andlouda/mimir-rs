//! Which hardware keys of the vault are different devices (`docs/SPEC.md`,
//! "Derselbe Hardware-Schlüssel wird nicht zweimal eingetragen"; decision 20
//! of the owner).
//!
//! Every way of a hardware key has a credential of its own, so the same
//! device added twice used to look like two keys. Whoever removed the
//! master password then and lost that device lost every secret.
//!
//! - **The proof is the key's.** Only the device that made a credential
//!   answers for it. Before a key is added it is asked for every hardware
//!   key the vault knows ([`Vault::tell_apart`]): one that answers is a way
//!   already, one that says "not mine" is another device, and anything else
//!   ends the adding.
//! - **What it found is kept under the key of the vault,** in the record of
//!   the ways (`way_pins`), never in the head: for each key the ways it was
//!   asked for and denied ([`KeptKey::apart_from`]).
//! - **The last master password goes only over that**
//!   ([`Vault::keys_stand_alone`]).
//!
//! Adding a key with what the key said of its PIN takes an [`Apart`], and
//! only the asking makes one: a new path that adds a key cannot leave the
//! question out. [`Vault::add_hardware_key`] takes none; its key counts as
//! never checked, so nothing is opened by it.
//!
//! What this cannot tell: a key that lies about itself; two devices made
//! from one seed, which look like one; and a key that was reset, which is
//! another key from then on.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use super::way_pins::Kept;
use super::{
    unhex, way_name, Head, HeadOnDisk, KeyQuestion, SecretError, Turn, Use, Vault, VaultKey,
    WayKind, WayOnDisk, KEY_LENGTH, RELYING_PARTY,
};

/// What the vault keeps of a hardware key under its own key: the question
/// it is asked, so that a way struck from the head is asked all the same,
/// and the ways its key denied.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeptKey {
    name: String,
    /// As in the head, as hex.
    credential: String,
    salt: String,
    /// The ids of the ways this key was asked for when it was added, and of
    /// which it said that they are not its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    apart_from: Vec<String>,
}

/// The hardware keys of the record, by the ids of their ways.
pub(super) type KeptKeys = BTreeMap<String, KeptKey>;

/// Whether the key that is plugged in made a credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mine {
    /// It answered for it. What it answered is of no matter.
    Yes,
    /// It said that it does not know it, and nothing else happened.
    No,
}

/// Why a key is not known to be another than those of the vault.
#[derive(Debug)]
pub enum NotApart<R> {
    /// The vault says so: the key is a way already
    /// ([`SecretError::KeyAlreadyAWay`]), or the vault cannot be asked.
    Vault(SecretError),
    /// The key was asked and could not tell; what whoever asked made of it.
    Key(R),
}

/// That a key denied every hardware key the vault knew. Made by
/// [`Vault::tell_apart`] and nowhere else.
pub struct Apart {
    /// The credentials it was asked for.
    asked: Vec<Vec<u8>>,
}

impl fmt::Debug for Apart {
    /// How many keys it is about. A credential belongs in no log.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Apart({})", self.asked.len())
    }
}

/// A hardware key the vault knows of, from its head or from its record.
struct KnownKey {
    name: String,
    question: KeyQuestion,
}

/// The question to a hardware key from what a file says of it. Only Mimir's
/// own relying party goes to a key: the head is read without its key, so
/// anybody who can write it could name another, and the user's touch would
/// answer for a credential of another site.
pub(super) fn question(
    relying_party: &str,
    credential: &str,
    salt: &str,
) -> Result<KeyQuestion, SecretError> {
    if relying_party != RELYING_PARTY {
        return Err(SecretError::Damaged);
    }
    let credential = unhex(credential).ok_or(SecretError::Damaged)?;
    let salt: [u8; KEY_LENGTH] = unhex(salt)
        .and_then(|salt| salt.try_into().ok())
        .ok_or(SecretError::Damaged)?;
    if credential.is_empty() {
        return Err(SecretError::Damaged);
    }
    Ok(KeyQuestion {
        relying_party: RELYING_PARTY.to_owned(),
        credential,
        salt,
    })
}

/// Every hardware key of the head and of the record, each credential once.
/// One that cannot be asked is an error: nobody could say then that the new
/// key is another.
fn known_keys(ways: &[WayOnDisk], kept: &Kept) -> Result<Vec<KnownKey>, SecretError> {
    let mut found = Vec::new();
    for way in ways {
        if let WayOnDisk::HardwareKey {
            name,
            relying_party,
            credential,
            salt,
            ..
        } = way
        {
            found.push((name, question(relying_party, credential, salt)?));
        }
    }
    for key in kept.listed_keys() {
        let asked = question(RELYING_PARTY, &key.credential, &key.salt)?;
        found.push((&key.name, asked));
    }
    let mut known: Vec<KnownKey> = Vec::new();
    for (name, question) in found {
        let twice = |known: &KnownKey| known.question.credential == question.credential;
        if !known.iter().any(twice) {
            known.push(KnownKey {
                name: way_name(name),
                question,
            });
        }
    }
    Ok(known)
}

impl Apart {
    /// Whether the key was asked for every hardware key the vault knows by
    /// now. Another window may have added one since; then nothing is
    /// written, and the user tries again.
    pub(super) fn covers(&self, ways: &[WayOnDisk], kept: &Kept) -> Result<(), SecretError> {
        let known = known_keys(ways, kept)?;
        let all = known
            .iter()
            .all(|key| self.asked.contains(&key.question.credential));
        if all {
            Ok(())
        } else {
            Err(SecretError::Busy)
        }
    }
}

/// Makes the hardware keys of the record those of `ways`, as far as they
/// are there. Of a way the record does not vouch for (`vouched`) nothing is
/// known: what was kept of it, and what other keys said of it, was about
/// another credential. A way that is not in `ways` stays until
/// [`keep_only`].
pub(super) fn follow(keys: &mut KeptKeys, ways: &[WayOnDisk], vouched: &BTreeSet<String>) {
    for way in ways {
        let WayOnDisk::HardwareKey {
            id,
            name,
            credential,
            salt,
            ..
        } = way
        else {
            continue;
        };
        if !vouched.contains(id) {
            keys.remove(id);
            for key in keys.values_mut() {
                key.apart_from.retain(|other| other != id);
            }
        }
        keys.entry(id.clone()).or_insert_with(|| KeptKey {
            name: name.clone(),
            credential: credential.clone(),
            salt: salt.clone(),
            apart_from: Vec::new(),
        });
    }
}

/// Notes that the key of this way denied each of `others`.
pub(super) fn note_apart(keys: &mut KeptKeys, way: &str, others: Vec<String>) {
    if let Some(key) = keys.get_mut(way) {
        key.apart_from = others;
    }
}

/// Lets every key go that is not among `ways`, also where another names it.
pub(super) fn keep_only(keys: &mut KeptKeys, ways: &[WayOnDisk]) {
    let stays = |id: &String| ways.iter().any(|way| way.id() == id);
    keys.retain(|id, _| stays(id));
    for key in keys.values_mut() {
        key.apart_from.retain(stays);
    }
}

/// What each of the ways `vouched` denied, among those ways: what a new key
/// of the vault takes along.
pub(super) fn denied(kept: &KeptKeys, vouched: &BTreeSet<String>) -> BTreeMap<String, Vec<String>> {
    kept.iter()
        .filter(|(id, _)| vouched.contains(*id))
        .map(|(id, key)| {
            let mut others = key.apart_from.clone();
            others.retain(|other| vouched.contains(other));
            (id.clone(), others)
        })
        .collect()
}

/// The ids of the hardware keys among `ways`.
pub(super) fn key_ids<'a>(ways: impl IntoIterator<Item = &'a WayOnDisk>) -> Vec<String> {
    ways.into_iter()
        .filter(|way| way.kind() == WayKind::HardwareKey)
        .map(|way| way.id().to_owned())
        .collect()
}

/// The hardware keys of these ways that are known to be another device than
/// every other one of them. A key was asked for those that were there when
/// it was added, so of two the later one names the earlier; which of them
/// was later is not asked.
fn apart_among(kept: &Kept, ways: &[WayOnDisk]) -> Vec<String> {
    let vouched = kept.vouched(ways);
    let names = |one: &String, other: &String| {
        kept.keys
            .get(one)
            .is_some_and(|key| key.apart_from.contains(other))
    };
    let ids = key_ids(ways);
    ids.iter()
        .filter(|id| {
            vouched.contains(*id)
                && kept.keys.contains_key(*id)
                && ids
                    .iter()
                    .filter(|other| other != id)
                    .all(|other| vouched.contains(other) && (names(id, other) || names(other, id)))
        })
        .cloned()
        .collect()
}

impl Vault {
    /// Finds out whether a key that is to become a way in is another device
    /// than every hardware key the open vault knows: those in its head, and
    /// those it keeps under its key, so that a way struck from the head does
    /// not take the question away. `ask` asks the key that is plugged in for
    /// one of them, and says what came of it; its first error ends the
    /// asking. [`SecretError::KeyAlreadyAWay`] if the key is one of them.
    ///
    /// Writes nothing, and holds no turn at the vault while a key is asked.
    /// Each question may want a touch.
    pub fn tell_apart<R>(
        &self,
        mut ask: impl FnMut(&KeyQuestion) -> Result<Mine, R>,
    ) -> Result<Apart, NotApart<R>> {
        let mut asked = Vec::new();
        for known in self.keys_known().map_err(NotApart::Vault)? {
            match ask(&known.question).map_err(NotApart::Key)? {
                Mine::Yes => {
                    let name = known.name;
                    return Err(NotApart::Vault(SecretError::KeyAlreadyAWay { name }));
                }
                Mine::No => asked.push(known.question.credential),
            }
        }
        Ok(Apart { asked })
    }

    fn keys_known(&self) -> Result<Vec<KnownKey>, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.ways_to_change(&turn)?;
        let kept = self.kept_under(&key, &HeadOnDisk::Now(head.clone()))?;
        known_keys(&head.ways, &kept)
    }

    /// For the vault that is about to hang on hardware keys alone: `left`
    /// is its head without the way that goes. Refused unless every two of
    /// at least two keys are known to be different devices.
    pub(super) fn keys_stand_alone(
        &self,
        _turn: &Turn<'_>,
        key: &VaultKey,
        left: &Head,
    ) -> Result<(), SecretError> {
        let kept = self.kept_under(key, &HeadOnDisk::Now(left.clone()))?;
        let keys = key_ids(&left.ways).len();
        if keys >= 2 && apart_among(&kept, &left.ways).len() == keys {
            Ok(())
        } else {
            Err(SecretError::KeysNotApart)
        }
    }

    /// The ids of the hardware keys that the open vault knows to be another
    /// device than each of its other hardware keys. One that is missing was
    /// added before Mimir asked, or what the vault kept is lost. Looking is
    /// no use of the vault.
    pub fn keys_apart(&self) -> Result<Vec<String>, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        let kept = self.kept_under(&key, &head)?;
        Ok(match &head {
            HeadOnDisk::Now(head) => apart_among(&kept, &head.ways),
            HeadOnDisk::First(_) => Vec::new(),
        })
    }
}
