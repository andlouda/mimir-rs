//! A second witness that a vault existed on this device: a small file in
//! the data directory and one in the directory of the record (finding H5 of
//! the review of 22 December 2026; `docs/SPEC.md`, "Zweiter Zeuge: die
//! Tresor-Marke").
//!
//! The vault is files of the user's. Whoever can write them (an agent, any
//! process of the user) can move the vault away before Mimir starts, plant
//! a rule and the developer mode, and put the vault back after the run: at
//! a start without a vault, "no vault" was believed, every entry counted as
//! stored, and the seals were void for exactly that attacker. The latch of
//! the run ([`crate::vault_seen::VaultSeen`]) closed this only in the middle
//! of a run, and at the start only while the record's key or a sealed file
//! of the record was left behind.
//!
//! - **Written** whenever a vault is set up, at every start that finds one
//!   set up and at every opening, so that a vault made before this file
//!   existed gets its marker. Whole or not at all, 0600, in a directory of
//!   the user's (0700).
//! - **Read at the start:** a marker in either place while no vault is set
//!   up raises the latch of the run. Then the vault counts as missing, not
//!   absent: rights entries do not count, profiles that reach more are
//!   hidden as for a locked vault, the record lets its entries wait in
//!   memory, and the window asks the user ("A vault existed here and is not
//!   found. Put it back, or confirm that it is gone."). A set-up is not
//!   offered over a missing vault.
//! - **Removed** only by the user in the window: when the vault is deleted
//!   there with a proof, or with the user's word that the vault is gone.
//!   There is no tool of the control interface for either (the vault is on
//!   the exception list of the tool rule).
//! - **Content:** no secret. The version, a random id of the vault as Mimir
//!   knows it, and the time the first marker for it was written. Both
//!   markers carry the same id; a set-up after the user's word makes a new
//!   one, so a marker of another vault is told apart from one of this one.
//!   What the content says changes nothing about whether a marker counts:
//!   any file of that name, also a damaged one or a link, counts.
//!
//! Where the marker is removed, `vault-ended` is left in its place: from
//! then on an entry that gives a right counts only for the run in which the
//! user wrote or confirmed it (finding P9 of the fifth review;
//! [`crate::seal::HeldEntries`]). It is the second witness of the note in the
//! store that says the same: whoever removes the notes to release what they
//! planted has to know of both places here as well. Anything under that name
//! counts, as for the marker. It stays when a new vault is set up, and says
//! nothing while there is one.
//!
//! What it cannot do: the markers live beside the data, in places the same
//! attacker can write. Whoever removes the vault and every marker (and the
//! record's key and sealed files) before a start leaves nothing a run could
//! tell from a device that never had a vault. The markers help against an
//! attacker who moves the vault but not every marker; the window then says
//! "no vault" in plain words, which is what the user would notice.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The name of the marker in each of its places.
pub const MARKER_FILE: &str = "vault-existed";
/// The name of what is left in each place once a vault ended here by the
/// user's word ([`VaultMarkers::leave_ended`]).
pub const ENDED_FILE: &str = "vault-ended";
/// The name of the witness that the seals over rights entries were made
/// for the vault of this device ([`note_seals_made`]).
pub const SEALS_FILE: &str = "seals-made";
/// The version of the marker as it is written.
const VERSION: u32 = 1;
/// More than any marker this program writes.
const MAX_MARKER: u64 = 4096;

/// What a marker holds. No secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    /// The version of this form.
    pub v: u32,
    /// The id of the vault as Mimir knows it: 32 hex digits, random.
    pub vault: String,
    /// When the first marker for this vault was written, in milliseconds
    /// since 1970.
    pub since: u64,
}

impl Marker {
    fn is_whole(&self) -> bool {
        self.v == VERSION
            && self.vault.len() == 32
            && self
                .vault
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }
}

/// Whether anything stands under the name of the marker in `directory`:
/// a file, whatever it holds, a link or anything else. A marker that does
/// not read counts as much as one that does: damaging it must not make the
/// vault count as never there.
pub fn present_in(directory: &Path) -> bool {
    fs::symlink_metadata(directory.join(MARKER_FILE)).is_ok()
}

/// The marker in `directory`, if one is there and reads. A link is not
/// followed.
pub fn read_in(directory: &Path) -> Option<Marker> {
    let path = directory.join(MARKER_FILE);
    // Asked of the open file, never of the name first (`crate::plain_file`).
    let bytes = crate::plain_file::read(&path, MAX_MARKER, false).ok()?;
    let marker: Marker = serde_json::from_slice(&bytes).ok()?;
    marker.is_whole().then_some(marker)
}

/// Whether the seals over rights entries were ever made for the vault of
/// this device: anything stands under the name of [`SEALS_FILE`] in one of
/// `places` (the places of the markers).
///
/// The key and the index of the seals are secrets of the vault. Whoever can
/// write the directory of the vault can take both away (in a vault of
/// format 2, which has no sealed index; in format 3 together with the head
/// as it stood before the seals were made), and "neither is there" then
/// read as "never made": Mimir made them anew and lost every seal (review
/// of 25 December 2026, VH-M3). This witness lies outside the directory of
/// the vault, beside the marker, and says that they were made. It has the
/// marker's limit: whoever removes it as well, in every place, leaves
/// nothing to tell.
pub fn seals_made_in(places: &[PathBuf]) -> bool {
    places
        .iter()
        .any(|place| fs::symlink_metadata(place.join(SEALS_FILE)).is_ok())
}

/// Leaves the witness of [`seals_made_in`] in every place that has none. A
/// place that cannot be written is passed over: the other one still says
/// it, and the next reading of the seals tries again.
pub fn note_seals_made(places: &[PathBuf]) {
    for place in places {
        let path = place.join(SEALS_FILE);
        if fs::symlink_metadata(&path).is_err() {
            let _ = crate::whole_file::write(&path, b"{\"v\":1}");
        }
    }
}

/// The markers of a run: one place each for the data and the record. Cheap
/// to clone.
#[derive(Debug, Clone, Default)]
pub struct VaultMarkers {
    places: Vec<PathBuf>,
}

impl VaultMarkers {
    /// Markers in these directories. A run without a place for its data or
    /// its record has fewer.
    pub fn new(places: impl IntoIterator<Item = PathBuf>) -> Self {
        Self {
            places: places.into_iter().collect(),
        }
    }

    /// Where the markers are.
    pub fn places(&self) -> &[PathBuf] {
        &self.places
    }

    /// Whether a marker stands in any place ([`present_in`]).
    pub fn any(&self) -> bool {
        self.places.iter().any(|place| present_in(place))
    }

    /// Writes the marker into every place, whole or not at all each. The
    /// id and the time of a marker that is already there and reads are
    /// kept (the same vault goes on); without one a new id is made. A place
    /// that holds exactly this marker already is not written again. The
    /// first failure is answered, after every place was tried.
    pub fn write(&self) -> io::Result<()> {
        let kept = self.places.iter().find_map(|place| read_in(place));
        let marker = match kept {
            Some(marker) => marker,
            None => Marker {
                v: VERSION,
                vault: new_id()?,
                since: now_ms(),
            },
        };
        let text = serde_json::to_string(&marker).map_err(io::Error::other)?;
        let mut failed = None;
        for place in &self.places {
            if read_in(place).as_ref() == Some(&marker) {
                continue;
            }
            let written = crate::whole_file::write(&place.join(MARKER_FILE), text.as_bytes());
            if let Err(error) = written {
                failed.get_or_insert(error);
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Whether a vault ended here: anything stands under the name of
    /// [`ENDED_FILE`] in any place.
    pub fn ended(&self) -> bool {
        self.places
            .iter()
            .any(|place| fs::symlink_metadata(place.join(ENDED_FILE)).is_ok())
    }

    /// Leaves in every place that a vault ended here. Written before the
    /// vault goes and its markers are removed; while there is a vault it
    /// says nothing. The first failure is answered, after every place was
    /// tried.
    pub fn leave_ended(&self) -> io::Result<()> {
        let mut failed = None;
        for place in &self.places {
            if fs::symlink_metadata(place.join(ENDED_FILE)).is_ok() {
                continue;
            }
            let written = crate::whole_file::write(&place.join(ENDED_FILE), b"{\"v\":1}");
            if let Err(error) = written {
                failed.get_or_insert(error);
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Removes the marker from every place: the user deleted the vault in
    /// the window, or said that it is gone. What stands under the name is
    /// removed whatever it is, a link as a link; an empty directory too.
    /// The first failure is answered, after every place was tried.
    ///
    /// The witness that seals were made ([`SEALS_FILE`]) goes with it: a
    /// vault that is set up here afterwards has none yet.
    pub fn remove(&self) -> io::Result<()> {
        let mut failed = None;
        for place in &self.places {
            let _ = remove_witness(&place.join(SEALS_FILE));
            let path = place.join(MARKER_FILE);
            let removed = match fs::symlink_metadata(&path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
                Ok(seen) if seen.file_type().is_dir() => {
                    crate::writing::file(|| fs::remove_dir(&path))
                }
                Ok(_) => crate::writing::file(|| fs::remove_file(&path)),
            };
            match removed {
                Ok(()) => {
                    let _ = File::open(place).and_then(|directory| directory.sync_all());
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    failed.get_or_insert(error);
                }
            }
        }
        failed.map_or(Ok(()), Err)
    }
}

/// Removes a witness, if it is there.
fn remove_witness(path: &Path) -> io::Result<()> {
    crate::writing::file(|| match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    })
}

/// A new id of a vault: 16 random bytes in hex.
fn new_id() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    // The one source of random bytes of the vault (`getrandom(2)`).
    crate::secrets::fill_random(&mut bytes).map_err(|_| io::Error::other("no random bytes"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn two() -> (tempfile::TempDir, VaultMarkers) {
        let place = tempfile::tempdir().unwrap();
        let markers = VaultMarkers::new([place.path().join("data"), place.path().join("record")]);
        (place, markers)
    }

    #[test]
    fn a_marker_is_written_whole_into_both_places_with_one_id_and_no_secret() {
        let (_place, markers) = two();
        assert!(!markers.any());
        markers.write().unwrap();
        assert!(markers.any());
        let read: Vec<Marker> = markers
            .places()
            .iter()
            .map(|place| read_in(place).unwrap())
            .collect();
        assert_eq!(read[0], read[1]);
        assert_eq!(read[0].v, 1);
        for place in markers.places() {
            let mode = fs::metadata(place.join(MARKER_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
            // Nothing was left beside it.
            assert_eq!(fs::read_dir(place).unwrap().count(), 1);
        }
        // Written again: the same vault keeps its id.
        markers.write().unwrap();
        assert_eq!(read_in(&markers.places()[1]).unwrap(), read[0]);
    }

    #[test]
    fn one_marker_left_counts_and_gives_its_id_to_the_other_place() {
        let (_place, markers) = two();
        markers.write().unwrap();
        let first = read_in(&markers.places()[0]).unwrap();
        fs::remove_file(markers.places()[0].join(MARKER_FILE)).unwrap();
        assert!(markers.any());
        markers.write().unwrap();
        assert_eq!(read_in(&markers.places()[0]).unwrap(), first);
    }

    #[test]
    fn a_damaged_marker_still_counts() {
        let (_place, markers) = two();
        fs::create_dir_all(&markers.places()[1]).unwrap();
        fs::write(markers.places()[1].join(MARKER_FILE), "nonsense").unwrap();
        assert!(markers.any());
        assert_eq!(read_in(&markers.places()[1]), None);
    }

    #[test]
    fn removed_from_every_place_also_a_link_and_a_new_vault_gets_a_new_id() {
        let (place, markers) = two();
        markers.write().unwrap();
        let old = read_in(&markers.places()[0]).unwrap();
        fs::remove_file(markers.places()[1].join(MARKER_FILE)).unwrap();
        std::os::unix::fs::symlink(
            place.path().join("elsewhere"),
            markers.places()[1].join(MARKER_FILE),
        )
        .unwrap();
        markers.remove().unwrap();
        assert!(!markers.any());
        markers.write().unwrap();
        assert_ne!(read_in(&markers.places()[0]).unwrap().vault, old.vault);
    }
}
