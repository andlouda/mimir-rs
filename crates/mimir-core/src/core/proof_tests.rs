//! What a proof is worth for a request that needs the vault open, when the
//! head of the vault or the vault itself is another one right after it
//! (finding H2 of the review of `ea61f7d0`, L7 and L8 of the one of
//! `9e941716`).

use std::path::Path;

use super::*;

const MASTER: &str = "not-a-real-master-password";
const OTHER_MASTER: &str = "another-made-up-master-password";

fn set_up(at: &Path, master: &str) -> Vault {
    let vault = Vault::open(at);
    vault
        .set_up(&Secret::new(master.as_bytes().to_vec()))
        .unwrap();
    vault
}

fn unlock(vault: &Vault) {
    vault
        .unlock(&Secret::new(MASTER.as_bytes().to_vec()))
        .unwrap();
}

fn by_master(master: &str) -> VaultProof {
    VaultProof::Master {
        master: SecretText::new(master.to_owned()),
    }
}

/// An open vault, its head, and the head of another one whose master password
/// somebody else knows.
struct Heads {
    _place: tempfile::TempDir,
    vault: Vault,
    head: PathBuf,
    real: Vec<u8>,
    foreign: Vec<u8>,
}

impl Heads {
    fn new() -> Self {
        let place = tempfile::tempdir().unwrap();
        let vault = set_up(&place.path().join("vault"), MASTER);
        let theirs = place.path().join("theirs");
        drop(set_up(&theirs, OTHER_MASTER));
        let head = place.path().join("vault").join("vault.json");
        let real = std::fs::read(&head).unwrap();
        let foreign = std::fs::read(theirs.join("vault.json")).unwrap();
        Self {
            _place: place,
            vault,
            head,
            real,
            foreign,
        }
    }

    fn put(&self, head: &[u8]) {
        std::fs::write(&self.head, head).unwrap();
    }

    /// Whether this proof counts for the open vault, with something that
    /// happens right after it.
    fn counts(&self, proof: &VaultProof, meanwhile: impl FnOnce()) -> bool {
        let memory = MemoryGuard::new(Hardened::WHOLE, None);
        match proved_open_while(&memory, Some(&self.vault), None, proof, meanwhile) {
            Ok(_) => true,
            Err(Response::Error { code, .. }) => {
                assert_eq!(code, ErrorCode::Locked);
                false
            }
            Err(other) => panic!("another refusal: {other:?}"),
        }
    }
}

/// The head somebody put there is gone again right after the proof, before
/// anything else looks at it: nothing but the proof can find it. Fails if
/// `Vault::proves_master` goes by the head that lies there and not by the one
/// the key in memory proves.
#[test]
fn a_proof_against_a_foreign_head_is_none_for_the_open_vault() {
    let heads = Heads::new();
    assert!(heads.counts(&by_master(MASTER), || {}));
    heads.put(&heads.foreign);
    let proof = by_master(OTHER_MASTER);
    assert!(!heads.counts(&proof, || heads.put(&heads.real)));
    // With its own head back the vault opens as it was.
    heads.put(&heads.real);
    unlock(&heads.vault);
    assert!(heads.counts(&by_master(MASTER), || {}));
}

/// The vault was locked when the proof was made, and any head counts then. The
/// owner opens it right after. Fails if it is enough that it is open by then.
#[test]
fn a_proof_over_a_locked_vault_is_none_once_it_is_opened() {
    let heads = Heads::new();
    heads.vault.lock();
    heads.put(&heads.foreign);
    let opened = || {
        heads.put(&heads.real);
        unlock(&heads.vault);
    };
    assert!(!heads.counts(&by_master(OTHER_MASTER), opened));
    assert!(heads.vault.is_open());
}

/// Finding L8. The vault was open before the proof and is open after it, and was
/// locked in between: nobody can say against which head the proof was held.
/// Fails if only "it was open" and "it is open" are asked, or if opening an
/// open vault once more counts as another opening.
#[test]
fn a_proof_counts_only_within_one_opening() {
    let heads = Heads::new();
    let again = || {
        heads.vault.lock();
        unlock(&heads.vault);
    };
    assert!(!heads.counts(&by_master(MASTER), again));
    assert!(heads.vault.is_open());
    assert!(heads.counts(&by_master(MASTER), || unlock(&heads.vault)));
}
