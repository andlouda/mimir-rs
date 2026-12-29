//! What each hardware key granted for its PIN, kept under the key of the
//! vault.
//!
//! A way of a hardware key says in the head what binds the PIN of the key
//! into its credential (`pin`). The head is read without a key, so that
//! word is a hint and nothing more: whoever can write the directory of the
//! vault can change `"no"` into `"required"`, and the warning on the page
//! is gone at once. The wrapped key of the way is bound to the word, so the
//! way then opens nothing; but the next new key of the vault wrapped the way
//! anew from the head, and made the forged word genuine (review of 25
//! December 2026, VH-M2).
//!
//! So the truth is kept where only the key of the vault writes: one of
//! Mimir's own secrets ([`WAY_PINS`]), a small list of the ways and what
//! each key granted, written when a key is added.
//!
//! - **A new key of the vault wraps every way with what this list says**,
//!   never with what the head says. A way the list does not know says
//!   nothing of its PIN afterwards ("unknown", which the page tells as "not
//!   bound").
//! - **The page warns if either says "not bound"**, and names a way whose
//!   head says something else than the list: that file was changed
//!   ([`Vault::kept_pins`]; the core compares, `core::vault_health`).
//! - While the vault is locked only the head can be read: its word is told
//!   as the hint it is, and compared when the vault opens.

//!
//! # The record of the ways
//!
//! Beside what each key granted, the same secret keeps **which ways there
//! are**, each with a digest over what the head says of it: its id and
//! kind, the name, the relying party, the credential and the salt of a
//! hardware key, the work and the salt of a master password (everything
//! but the wrapped key, and but the word about the PIN, which has its own
//! record above). A head that reuses the real proof passes with any list of
//! ways (reviews of 25 December 2026, VH-L1 and VH2-M5): nobody can add a
//! way that opens that way, but a way could be struck, a line added, or the
//! names of two keys swapped, so that the user removes the key they hold
//! and keeps the lost one.
//!
//! - **Written whenever the ways change**, in two steps around the head:
//!   first what the ways are about to be (`pending`), then the head, then
//!   the list itself. A crash or a full disk between two of them is
//!   recognised by that: the head is the list or the pending one, and the
//!   page says "interrupted", never "changed from outside".
//! - **The record tells; it stops nothing.** The page names the ways of
//!   which the head says something else, and a new key of the vault goes
//!   through with whatever proves itself: the proofs of the ways are what
//!   decides (third review, VH3-M1). Of the PIN of a way that differs
//!   nothing is known afterwards. A change of the ways made while they
//!   read "changed" or "lost" is written into the log with that state.
//! - **A record that is lost is not the end** (second review, VH2-M2): where
//!   the vault lists this secret and its file is gone or does not open,
//!   the ways cannot be vouched for. The page says so, and every act of
//!   managing the ways still works after its ordinary proofs: the record is
//!   written anew from the head, and of the PIN of every hardware key
//!   nothing is known from then on. What the head says of it is not taken,
//!   not even as a claim: whoever can delete the record can write the head
//!   (third review of 25 December 2026, VH3-M5). The page tells such a key
//!   as "not bound or unknown" until it is added again.
//! - A vault that never had a hardware key keeps no record: it has the one
//!   way of its master password, and nothing is compared.
//!
//! # Which keys are different devices
//!
//! For each hardware key the record keeps its question and the ways it
//! denied when it was added (`apart`), written in the same steps as its
//! PIN. A record of version 2 has none of that: its keys were never asked.
//!
//! # What is still to be said
//!
//! What a new key of the vault gave up is written into the log once the new
//! key stands. A crash between the two left a final loss unsaid (finding L2
//! of the review of `ea61f7d0`). So the words stand in the record, written
//! in the same step as the new key, until the log has them
//! ([`Vault::given_up_is_said`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::apart::{self, Apart, KeptKey, KeptKeys};
use super::{
    hex, Carried, GivenUp, Head, HeadOnDisk, PinOnDisk, Secret, SecretError, SecretId, Turn, Use,
    Vault, VaultKey, WayKind, WayOnDisk,
};
use crate::hardware_key::PinBound;

/// The name of the record in the vault: one of Mimir's own secrets
/// (`secrets::OWN`), no key.
pub const WAY_PINS: &str = "mimir-way-pins";
/// The version of the record as it is written.
const VERSION: u32 = 3;
/// The version without `keys` and `unsaid`, which is read as well: a vault
/// of before keeps what it knows, and its keys were never asked whether
/// they are different devices. No other version is read.
const BEFORE_APART: u32 = 2;

/// What is kept.
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Kept {
    v: u32,
    /// For each way of a hardware key that said something of its PIN, what
    /// it said.
    ways: BTreeMap<String, PinOnDisk>,
    /// The ways there are, once the vault had a hardware key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    list: Option<Vec<ListedWay>>,
    /// The ways the head is about to have: written before the head, taken
    /// away after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<Vec<ListedWay>>,
    /// The hardware keys, each with its question and the ways it denied.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) keys: KeptKeys,
    /// What new keys of the vault gave up and no log has said yet, by the
    /// words of [`GivenUp::word`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unsaid: Vec<String>,
    /// The vault lists the record and it does not read: nothing of it is
    /// known. Never written.
    #[serde(skip)]
    lost: bool,
}

impl Kept {
    /// The ids of the ways among `ways` of which the head says what the
    /// record says (or what it says is about to come). All of them for a
    /// vault that keeps no list yet; none where the record is lost.
    pub(super) fn vouched<'a>(
        &self,
        ways: impl IntoIterator<Item = &'a WayOnDisk>,
    ) -> BTreeSet<String> {
        if self.lost {
            return BTreeSet::new();
        }
        ways.into_iter()
            .filter(|way| self.list.is_none() || self.names(&listed_way(way)))
            .map(|way| way.id().to_owned())
            .collect()
    }

    /// The hardware keys of the ways the record lists, by their ids. Not one
    /// that is only about to come: if the head has it, the head names it,
    /// and if the adding broke off it is no way, and its device can be added
    /// again.
    pub(super) fn listed_keys(&self) -> impl Iterator<Item = &KeptKey> {
        self.keys.iter().filter_map(move |(id, key)| {
            let listed = self.list.iter().flatten().any(|way| way.id == *id);
            listed.then_some(key)
        })
    }

    fn names(&self, way: &ListedWay) -> bool {
        [&self.list, &self.pending]
            .into_iter()
            .flatten()
            .any(|list| list.contains(way))
    }
}

/// A hardware key that is about to become a way in.
pub(super) struct NewKey<'a> {
    pub(super) id: &'a str,
    /// What it granted for its PIN, if it said something.
    pub(super) pin: Option<PinOnDisk>,
    /// That it denied every other key; `None` if it was not asked.
    pub(super) apart: Option<&'a Apart>,
}

/// A way as the record names it. Sorted by id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListedWay {
    id: String,
    /// `master_password` or `hardware_key`.
    kind: String,
    /// SHA-256 over what the head says of the way ([`digest`]), as hex.
    digest: String,
}

/// How the ways in the head of the open vault stand to what the vault
/// keeps of them under its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaysStand {
    /// The same; or the vault keeps no record (it never had a hardware
    /// key, or is of the first format).
    Same,
    /// A change of the ways broke off between the record and the head (a
    /// crash, a full disk): the head has the ways of before. Nothing was
    /// changed from outside; the change is done again.
    Interrupted,
    /// The head says something else than the vault keeps: a way struck, a
    /// line added, a name or a credential changed.
    Changed,
    /// The record is gone or does not read: the ways cannot be vouched
    /// for.
    Lost,
}

/// What the head says of a way, without its wrapped key and without the
/// word about its PIN, as a digest. Whoever adds a field here raises
/// [`VERSION`]: a record of before would read every way as changed.
fn digest(way: &WayOnDisk) -> String {
    let said = match way {
        WayOnDisk::MasterPassword {
            id,
            key_from,
            memory_kib,
            passes,
            lanes,
            salt,
            wrapped: _,
        } => format!("master_password\0{id}\0{key_from}\0{memory_kib}\0{passes}\0{lanes}\0{salt}"),
        WayOnDisk::HardwareKey {
            id,
            name,
            relying_party,
            credential,
            salt,
            wrapped: _,
            pin: _,
        } => format!("hardware_key\0{id}\0{name}\0{relying_party}\0{credential}\0{salt}"),
    };
    hex(&Sha256::digest(said.as_bytes()))
}

fn listed_way(way: &WayOnDisk) -> ListedWay {
    ListedWay {
        id: way.id().to_owned(),
        kind: match way.kind() {
            WayKind::MasterPassword => "master_password".to_owned(),
            WayKind::HardwareKey => "hardware_key".to_owned(),
        },
        digest: digest(way),
    }
}

/// The ways of a head as the record names them.
fn listed(ways: &[WayOnDisk]) -> Vec<ListedWay> {
    let mut list: Vec<ListedWay> = ways.iter().map(listed_way).collect();
    list.sort();
    list
}

fn has_hardware_key(ways: &[WayOnDisk]) -> bool {
    ways.iter().any(|way| way.kind() == WayKind::HardwareKey)
}

fn record_id() -> Result<SecretId, SecretError> {
    SecretId::new(WAY_PINS).ok_or(SecretError::Damaged)
}

fn as_secret(kept: &Kept) -> Result<Secret, SecretError> {
    serde_json::to_vec(kept)
        .map(Secret::new)
        .map_err(|_| SecretError::Damaged)
}

/// The record as it was written; one of another version is lost, not
/// damaged for good: it is written anew.
fn read(kept: &Secret) -> Kept {
    match serde_json::from_slice::<Kept>(kept.expose()) {
        Ok(kept) if matches!(kept.v, VERSION | BEFORE_APART) => kept,
        _ => Kept {
            lost: true,
            ..Kept::default()
        },
    }
}

/// Whether anything is worth keeping for these ways.
fn worth_keeping(kept: &Kept, ways: &[WayOnDisk]) -> bool {
    kept.lost || kept.list.is_some() || !kept.ways.is_empty() || has_hardware_key(ways)
}

/// What a vault with a new key carries of this secret: for the ways that
/// stay, what each key granted and which ways it denied (`found`, as
/// [`Vault::ways_for_new_key`] gave it), and the list of them; and what this
/// new key gives up (`given_up`) with what no log has said of the ones
/// before. Takes the place of what `carried` holds under the name, with a
/// number of a write of its own. Nothing is added to a vault that keeps
/// none, has no hardware key and has nothing to say.
pub(super) fn carried_with_ways(
    mut carried: Vec<Carried>,
    mut next: u64,
    ways: &[WayOnDisk],
    found: &ForNewKey,
    given_up: &[GivenUp],
) -> Result<(Vec<Carried>, u64), SecretError> {
    let id = record_id()?;
    carried.retain(|(known, _, _)| *known != id);
    let mut unsaid = found.unsaid.clone();
    unsaid.extend(given_up.iter().map(|kind| kind.word().to_owned()));
    let has_ways = found.kept_before || has_hardware_key(ways) || !found.pins.is_empty();
    if !has_ways && unsaid.is_empty() {
        return Ok((carried, next));
    }
    let mut granted = found.pins.clone();
    granted.retain(|id, _| ways.iter().any(|way| way.id() == id));
    let mut keys = KeptKeys::new();
    apart::follow(&mut keys, ways, &BTreeSet::new());
    for (way, others) in &found.denied {
        apart::note_apart(&mut keys, way, others.clone());
    }
    apart::keep_only(&mut keys, ways);
    let kept = Kept {
        v: VERSION,
        ways: granted,
        list: has_ways.then(|| listed(ways)),
        pending: None,
        keys,
        unsaid,
        lost: false,
    };
    next = next.checked_add(1).ok_or(SecretError::Damaged)?;
    carried.push((id, as_secret(&kept)?, next));
    Ok((carried, next))
}

/// What [`Vault::ways_for_new_key`] found.
pub(super) struct ForNewKey {
    /// What each hardware key granted, to wrap its way with.
    pub(super) pins: BTreeMap<String, PinOnDisk>,
    /// Which of the ways that stay each hardware key denied.
    denied: BTreeMap<String, Vec<String>>,
    /// What new keys before this one gave up and no log has said yet.
    unsaid: Vec<String>,
    /// Whether the vault kept a record before (also a lost one).
    kept_before: bool,
}

impl Vault {
    /// The record under this key and head. One the vault lists and that
    /// does not read is lost ([`Kept::lost`]), not an error: there is a way
    /// on from it.
    pub(super) fn kept_under(
        &self,
        key: &VaultKey,
        head: &HeadOnDisk,
    ) -> Result<Kept, SecretError> {
        match self.secret_under(key, head, &record_id()?) {
            Ok(Some(kept)) => Ok(read(&kept)),
            Ok(None) => Ok(Kept::default()),
            Err(SecretError::Damaged) => Ok(Kept {
                lost: true,
                ..Kept::default()
            }),
            Err(failure) => Err(failure),
        }
    }

    /// For a new key of the vault: what each hardware key that stays
    /// granted for its PIN, as the vault keeps it. Of a way that stays and
    /// of which the head says something else than the record, nothing is
    /// known: not the record's word (it is of another way), not the
    /// head's. Where the record is lost, nothing is known of any PIN.
    ///
    /// Nothing stops here (third review of 25 December 2026, VH3-M1). A new
    /// key of the vault already needs every way that stays to prove itself
    /// for what the head says of it (the master password under the head's
    /// salt, each hardware key for the head's credential), so a stop at a
    /// way that differs guarded only its name, and it froze the ways
    /// exactly where two names were swapped. The page tells what differs
    /// ([`Vault::ways_differing`]), and the change is logged with that
    /// state (`crate::vault_ways_log`).
    pub(super) fn ways_for_new_key(
        &self,
        key: &VaultKey,
        head: &Head,
        staying: &[&WayOnDisk],
    ) -> Result<ForNewKey, SecretError> {
        let kept = self.kept_under(key, &HeadOnDisk::Now(head.clone()))?;
        if kept.lost {
            return Ok(ForNewKey {
                pins: BTreeMap::new(),
                denied: BTreeMap::new(),
                unsaid: Vec::new(),
                kept_before: true,
            });
        }
        let vouched = kept.vouched(staying.iter().copied());
        let mut pins = kept.ways.clone();
        pins.retain(|id, _| vouched.contains(id));
        Ok(ForNewKey {
            kept_before: kept.list.is_some() || !kept.ways.is_empty(),
            pins,
            denied: apart::denied(&kept.keys, &vouched),
            unsaid: kept.unsaid,
        })
    }

    /// Before the head gets other ways: notes under the key of the vault
    /// what they are about to be (`ways`), and of a new key (`new`) what it
    /// granted and which ways it denied. With the turn in hand. The head on
    /// disk has a new index afterwards (format 3), so whoever goes on reads
    /// it again. Writes nothing for a vault that keeps no record and gets no
    /// hardware key.
    ///
    /// A new key that was not asked for every key the vault knows by now is
    /// refused ([`SecretError::Busy`]): another window added one meanwhile.
    pub(super) fn begin_ways(
        &self,
        turn: &Turn<'_>,
        key: &VaultKey,
        head: HeadOnDisk,
        ways: &[WayOnDisk],
        new: Option<NewKey<'_>>,
    ) -> Result<(), SecretError> {
        let now: &[WayOnDisk] = match &head {
            HeadOnDisk::Now(head) => &head.ways,
            HeadOnDisk::First(_) => &[],
        };
        let mut kept = self.kept_under(key, &head)?;
        let asked = new.as_ref().and_then(|new| new.apart);
        if let Some(asked) = asked {
            asked.covers(now, &kept)?;
        }
        // Only beside an index: a vault of format 2 cannot tell a record
        // that was deleted, and an older build would take it for a secret
        // of the user's.
        if !matches!(&head, HeadOnDisk::Now(head) if head.has_index()) {
            return Ok(());
        }
        // Of which ways the record can vouch, before it is made to say what
        // the head says: only for them does it count that the key denied
        // them. Where the record is lost that is none.
        let vouched = kept.vouched(now);
        if kept.lost {
            // Written anew from the head as it is: its ways, and of their
            // PINs nothing.
            kept = Kept {
                ways: BTreeMap::new(),
                list: Some(listed(now)),
                ..Kept::default()
            };
        }
        if let Some((id, pin)) = new.as_ref().and_then(|new| Some((new.id, new.pin?))) {
            kept.ways.insert(id.to_owned(), pin);
        }
        if !worth_keeping(&kept, ways) {
            return Ok(());
        }
        apart::follow(&mut kept.keys, ways, &vouched);
        if let Some(new) = new.filter(|new| new.apart.is_some()) {
            let mut denied = apart::key_ids(now);
            denied.retain(|id| vouched.contains(id));
            apart::note_apart(&mut kept.keys, new.id, denied);
        }
        if kept.list.is_none() {
            // The first record of a vault: the ways it has now.
            kept.list = Some(listed(now));
        }
        kept.v = VERSION;
        kept.pending = Some(listed(ways));
        self.put_under(turn, key, head, &record_id()?, &as_secret(&kept)?)
    }

    /// After the head got its ways: the record says what the head says.
    /// `head` is the head as it stands now. A failure leaves the pending
    /// note, which names exactly these ways: nothing reads as changed.
    pub(super) fn finish_ways(
        &self,
        turn: &Turn<'_>,
        key: &VaultKey,
        head: Head,
    ) -> Result<(), SecretError> {
        if !head.has_index() {
            return Ok(());
        }
        let on_disk = HeadOnDisk::Now(head);
        let mut kept = self.kept_under(key, &on_disk)?;
        let HeadOnDisk::Now(head) = &on_disk else {
            return Ok(());
        };
        if kept.lost || (kept.list.is_none() && kept.pending.is_none()) {
            return Ok(());
        }
        kept.ways
            .retain(|id, _| head.ways.iter().any(|way| way.id() == id));
        let vouched = kept.vouched(&head.ways);
        apart::follow(&mut kept.keys, &head.ways, &vouched);
        apart::keep_only(&mut kept.keys, &head.ways);
        kept.v = VERSION;
        kept.list = Some(listed(&head.ways));
        kept.pending = None;
        let secret = as_secret(&kept)?;
        self.put_under(turn, key, on_disk, &record_id()?, &secret)
    }

    /// What new keys of the open vault gave up and no log has said yet: the
    /// run ended between the new key and the log. Looking is no use of the
    /// vault.
    pub(crate) fn given_up_unsaid(&self) -> Result<Vec<GivenUp>, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        let kept = self.kept_under(&key, &head)?;
        Ok(kept
            .unsaid
            .iter()
            .filter_map(|word| GivenUp::ALL.into_iter().find(|kind| kind.word() == word))
            .collect())
    }

    /// The log has these words now: they go from the record, each once. If
    /// that cannot be written, the next opening says them again.
    pub(crate) fn given_up_is_said(&self, said: &[GivenUp]) -> Result<(), SecretError> {
        if said.is_empty() {
            return Ok(());
        }
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        let mut kept = self.kept_under(&key, &head)?;
        let before = kept.unsaid.len();
        for kind in said {
            if let Some(at) = kept.unsaid.iter().position(|word| word == kind.word()) {
                kept.unsaid.remove(at);
            }
        }
        // A record that is lost has none, and is not written over here.
        if kept.unsaid.len() == before {
            return Ok(());
        }
        kept.v = VERSION;
        self.put_under(&turn, &key, head, &record_id()?, &as_secret(&kept)?)
    }

    /// What the open vault keeps, under its key, of what each hardware key
    /// granted for its PIN, by the ids of the ways. A way that is not in it
    /// said nothing. Looking is no use of the vault.
    pub fn kept_pins(&self) -> Result<BTreeMap<String, PinBound>, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        Ok(self
            .kept_under(&key, &head)?
            .ways
            .into_iter()
            .map(|(id, pin)| (id, PinOnDisk::told(Some(pin))))
            .collect())
    }

    /// The ids of the ways in the head of the open vault of which the head
    /// says something else than the vault keeps under its key (or which it
    /// does not keep at all): the ways a new key of the vault stops at
    /// while they stay. Empty where nothing differs, where the vault keeps
    /// no record and where the record is lost. Looking is no use of the
    /// vault.
    pub fn ways_differing(&self) -> Result<Vec<String>, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        let kept = self.kept_under(&key, &head)?;
        let (Some(list), HeadOnDisk::Now(head), false) = (&kept.list, &head, kept.lost) else {
            return Ok(Vec::new());
        };
        Ok(head
            .ways
            .iter()
            .filter(|way| {
                let listed = listed_way(way);
                !list.contains(&listed)
                    && !kept
                        .pending
                        .as_ref()
                        .is_some_and(|pending| pending.contains(&listed))
            })
            .map(|way| way.id().to_owned())
            .collect())
    }

    /// How the ways in the head of the open vault stand to what the vault
    /// keeps of them under its key ([`WaysStand`]). Looking is no use of
    /// the vault.
    pub fn ways_stand(&self) -> Result<WaysStand, SecretError> {
        let turn = self.turn()?;
        let (key, head) = self.key_and_head(&turn, Use::Quiet)?;
        self.stand_of(&key, &head)
    }

    /// The same for a head of a vault that has ways, under a key it was
    /// proved against: for a new key, which looks at them anyway.
    pub(super) fn stand_under(
        &self,
        key: &VaultKey,
        head: &Head,
    ) -> Result<WaysStand, SecretError> {
        self.stand_of(key, &HeadOnDisk::Now(head.clone()))
    }

    fn stand_of(&self, key: &VaultKey, head: &HeadOnDisk) -> Result<WaysStand, SecretError> {
        let kept = self.kept_under(key, head)?;
        if kept.lost {
            return Ok(WaysStand::Lost);
        }
        let (Some(list), HeadOnDisk::Now(head)) = (&kept.list, head) else {
            return Ok(WaysStand::Same);
        };
        let now = listed(&head.ways);
        Ok(match &kept.pending {
            // The head has what was about to come: done, but for the note.
            Some(pending) if *pending == now => WaysStand::Same,
            // The head has the ways of before: the change never arrived.
            Some(_) if *list == now => WaysStand::Interrupted,
            None if *list == now => WaysStand::Same,
            Some(_) | None => WaysStand::Changed,
        })
    }
}
