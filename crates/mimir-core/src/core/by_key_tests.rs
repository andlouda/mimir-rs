//! What a proof from before is worth to `add_key` once its time is over, or
//! when the vault was opened anew while the new key was at work. The time is
//! handed in, so no test waits for it.

use super::*;
use std::time::{Duration, Instant};

const MASTER: &str = "not-a-real-master-password";
const PIN: &str = "not-a-real-pin";

/// A key that is none. It answers, and does something else meanwhile.
struct StandIn {
    asked: Arc<std::sync::atomic::AtomicUsize>,
    meanwhile: Box<dyn FnMut() + Send>,
}

impl Authenticator for StandIn {
    fn pin_tries_left(&mut self) -> Result<u32, KeyError> {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(8)
    }

    fn make_credential(&mut self, _: &Secret, _: &str, _: &str) -> Result<Vec<u8>, KeyError> {
        (self.meanwhile)();
        Ok(vec![0xC0, 1])
    }

    fn answer(
        &mut self,
        _: &Secret,
        _: &str,
        _: &[u8],
        salt: &[u8; 32],
    ) -> Result<Secret, KeyError> {
        Ok(Secret::new(salt.iter().map(|byte| !byte).collect()))
    }
}

fn open_vault(place: &std::path::Path) -> Arc<Vault> {
    let vault = Vault::open(&place.join("vault"));
    vault
        .set_up(&Secret::new(MASTER.as_bytes().to_vec()))
        .unwrap();
    Arc::new(vault)
}

/// Adds the key on the proof from before, `after` it was made.
fn added(vault: &Arc<Vault>, after: Duration, meanwhile: Box<dyn FnMut() + Send>) -> (bool, usize) {
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let key: Box<dyn Authenticator> = Box::new(StandIn {
        asked: Arc::clone(&asked),
        meanwhile,
    });
    let key = Mutex::new(Guard::new(key));
    let memory = MemoryGuard::new(Hardened::WHOLE, None);
    let grant = KeyGrant::default();
    let proved = Instant::now();
    grant.give(vault.opening().expect("open"), proved);
    let pin = SecretText::new(PIN.to_owned());
    let asks = NewKeyAsked {
        proof: &VaultProof::Before {},
        name: "Key",
        pin: &pin,
        confirmed: false,
    };
    let answer = add_key(
        &memory,
        Some(vault),
        Some(&key),
        &grant,
        &asks,
        proved + after,
    );
    let asked = asked.load(std::sync::atomic::Ordering::SeqCst);
    (answer.is_ok(), asked)
}

/// Fails if `add_key` does not hand the time on to the grant, or asks the
/// key before it knows that the proof counts.
#[test]
fn a_proof_whose_time_is_over_asks_no_key() {
    let place = tempfile::tempdir().unwrap();
    let vault = open_vault(place.path());
    let nothing = || Box::new(|| {});
    let over = crate::key_grant::LASTS;
    assert_eq!(added(&vault, over, nothing()), (false, 0));
    assert_eq!(vault.ways().unwrap().len(), 1);
    let in_time = over - Duration::from_secs(1);
    assert!(added(&vault, in_time, nothing()).0);
    assert_eq!(vault.ways().unwrap().len(), 2);
}

/// The vault is locked while the key waits for its touch, and opened again.
/// Fails if `add_this_key` does not look at the opening before it writes.
#[test]
fn a_vault_opened_anew_while_the_key_was_at_work_gets_no_way() {
    let place = tempfile::tempdir().unwrap();
    let vault = open_vault(place.path());
    let other = Arc::clone(&vault);
    let again = Box::new(move || {
        other.lock();
        other
            .unlock(&Secret::new(MASTER.as_bytes().to_vec()))
            .unwrap();
    });
    assert!(!added(&vault, Duration::ZERO, again).0);
    assert!(vault.is_open());
    assert_eq!(vault.ways().unwrap().len(), 1);
}
