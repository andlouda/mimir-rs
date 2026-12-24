//! The encrypted session of the Secret Service API: the algorithm
//! `dh-ietf1024-sha256-aes128-cbc-pkcs7` (`docs/SPEC.md`, "Der
//! System-Schlüsselbund als zweite Quelle").
//!
//! Mimir and the keyring agree on a key with Diffie-Hellman over the second
//! Oakley group (RFC 2409, 1024 bits, generator 2), make an AES-128 key of
//! it with HKDF-SHA-256 (no salt, no info), and seal every secret that
//! crosses the bus with AES-128 in CBC mode under a random IV, padded as
//! PKCS#7 says. Nothing here is of Mimir's invention: the modular power is
//! `num-bigint`'s, the cipher is `aes` with `cbc`, the hash is `sha2`.
//!
//! # What this is good for, and what not
//!
//! - A secret never crosses the session bus in clear: whoever only reads
//!   the bus (a monitor, a log of the bus, a dump of its memory) reads
//!   nothing of it.
//! - The exchange is **not authenticated**, as the API has it: whoever owns
//!   the name of the keyring on the bus is the keyring. And the group is of
//!   1024 bits, which is no protection against an attacker with the means
//!   of a state who recorded the bus. Neither is what the keyring's
//!   protection rests on: the session bus is this user's alone, and any
//!   program of this user can ask an open keyring itself. The page says so.
//! - A public value of the other side that would make the key guessable
//!   (0, 1, the prime less one, or anything not below it) is refused.
//! - The private value and the key are wiped when they are dropped. The
//!   numbers `num-bigint` works with in between are not: they live for the
//!   time of one modular power, in memory this process protects as a whole
//!   (`crate::harden`).

use num_bigint::BigUint;
use zeroize::Zeroizing;

use crate::secrets::{hmac_sha256, never_implements, random, Secret};

/// What the algorithm is called in `OpenSession`.
pub const ALGORITHM: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";
/// The bytes of a number below the prime: a public value goes over the bus
/// in exactly this many, big end first.
pub const PUBLIC_LENGTH: usize = 128;
/// The bytes of the IV of one sealed secret, and of one block of AES.
pub const IV_LENGTH: usize = 16;
/// The bytes of the key of AES-128.
const KEY_LENGTH: usize = 16;
/// The most bytes of a sealed secret that are opened: what Mimir keeps at
/// most, and the padding.
const MAX_SEALED: usize = crate::secrets::MAX_SECRET + IV_LENGTH;

/// The prime of the second Oakley group (RFC 2409, section 6.2), big end
/// first.
const PRIME: [u8; PUBLIC_LENGTH] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xC9, 0x0F, 0xDA, 0xA2, 0x21, 0x68, 0xC2, 0x34,
    0xC4, 0xC6, 0x62, 0x8B, 0x80, 0xDC, 0x1C, 0xD1, 0x29, 0x02, 0x4E, 0x08, 0x8A, 0x67, 0xCC, 0x74,
    0x02, 0x0B, 0xBE, 0xA6, 0x3B, 0x13, 0x9B, 0x22, 0x51, 0x4A, 0x08, 0x79, 0x8E, 0x34, 0x04, 0xDD,
    0xEF, 0x95, 0x19, 0xB3, 0xCD, 0x3A, 0x43, 0x1B, 0x30, 0x2B, 0x0A, 0x6D, 0xF2, 0x5F, 0x14, 0x37,
    0x4F, 0xE1, 0x35, 0x6D, 0x6D, 0x51, 0xC2, 0x45, 0xE4, 0x85, 0xB5, 0x76, 0x62, 0x5E, 0x7E, 0xC6,
    0xF4, 0x4C, 0x42, 0xE9, 0xA6, 0x37, 0xED, 0x6B, 0x0B, 0xFF, 0x5C, 0xB6, 0xF4, 0x06, 0xB7, 0xED,
    0xEE, 0x38, 0x6B, 0xFB, 0x5A, 0x89, 0x9F, 0xA5, 0xAE, 0x9F, 0x24, 0x11, 0x7C, 0x4B, 0x1F, 0xE6,
    0x49, 0x28, 0x66, 0x51, 0xEC, 0xE6, 0x53, 0x81, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];
const GENERATOR: u8 = 2;

fn prime() -> BigUint {
    BigUint::from_bytes_be(&PRIME)
}

/// A number below the prime as it goes over the bus: big end first, with
/// zeros in front up to [`PUBLIC_LENGTH`]. (A number with a zero byte in
/// front is shorter as `num-bigint` writes it, and some keyrings refuse a
/// public value of another length.)
fn padded(number: &BigUint) -> Option<Zeroizing<[u8; PUBLIC_LENGTH]>> {
    let bytes = Zeroizing::new(number.to_bytes_be());
    let mut whole = Zeroizing::new([0u8; PUBLIC_LENGTH]);
    let front = PUBLIC_LENGTH.checked_sub(bytes.len())?;
    whole[front..].copy_from_slice(&bytes);
    Some(whole)
}

/// One side of one key exchange: a private value that is made for one
/// session and wiped with it, and the public value that goes to the other
/// side.
pub struct Exchange {
    private: Zeroizing<[u8; PUBLIC_LENGTH]>,
    public: [u8; PUBLIC_LENGTH],
}

never_implements!(Exchange: Clone, std::fmt::Display, serde::Serialize);
never_implements!(SessionKey: Clone, std::fmt::Display, serde::Serialize);

impl std::fmt::Debug for Exchange {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Exchange(..)")
    }
}

impl Exchange {
    /// A new exchange, with a private value from the random source of the
    /// system; `None` without that source.
    pub fn new() -> Option<Self> {
        let private = Zeroizing::new(random::<PUBLIC_LENGTH>().ok()?);
        Self::with_private(private)
    }

    /// An exchange with this private value. Not for anybody outside this
    /// file: a private value is made for one session and never chosen.
    fn with_private(private: Zeroizing<[u8; PUBLIC_LENGTH]>) -> Option<Self> {
        let exponent = BigUint::from_bytes_be(private.as_slice());
        let public = BigUint::from(GENERATOR).modpow(&exponent, &prime());
        let public = *padded(&public)?;
        Some(Self { private, public })
    }

    /// The public value, as `OpenSession` takes it.
    pub fn public(&self) -> &[u8; PUBLIC_LENGTH] {
        &self.public
    }

    /// The key both sides have, from the public value of the other side.
    /// `None` for a value that is no public value of this group, or one
    /// that would make the key the same whatever the private values are.
    pub fn key_with(&self, their_public: &[u8]) -> Option<SessionKey> {
        if their_public.is_empty() || their_public.len() > PUBLIC_LENGTH {
            return None;
        }
        let prime = prime();
        let theirs = BigUint::from_bytes_be(their_public);
        let one = BigUint::from(1u8);
        // 1 < theirs < prime - 1.
        if theirs <= one || theirs >= &prime - &one {
            return None;
        }
        let exponent = BigUint::from_bytes_be(self.private.as_slice());
        let shared = padded(&theirs.modpow(&exponent, &prime))?;
        Some(SessionKey::from_shared(shared.as_slice()))
    }
}

/// The key of one session with the keyring. Wiped when it is dropped.
pub struct SessionKey(Zeroizing<[u8; KEY_LENGTH]>);

impl std::fmt::Debug for SessionKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SessionKey(..)")
    }
}

impl SessionKey {
    /// The key made of what both sides share: HKDF with SHA-256 (RFC 5869)
    /// without salt and without info, 16 bytes of it.
    ///
    /// Extract: `PRK = HMAC(32 zero bytes, shared)`. Expand, for no more
    /// than one block of the hash: `OKM = HMAC(PRK, 0x01)`.
    fn from_shared(shared: &[u8]) -> Self {
        let extracted = hmac_sha256(&[0u8; 32], shared);
        let expanded = hmac_sha256(extracted.as_slice(), &[1u8]);
        let mut key = Zeroizing::new([0u8; KEY_LENGTH]);
        key.copy_from_slice(&expanded[..KEY_LENGTH]);
        Self(key)
    }

    /// Seals a secret for the way over the bus, under a new random IV: the
    /// IV (the `parameters` of the API) and the sealed bytes (its `value`).
    /// `None` without the random source of the system.
    pub fn seal(&self, secret: &Secret) -> Option<(Vec<u8>, Vec<u8>)> {
        let iv = random::<IV_LENGTH>().ok()?;
        let sealed = self.seal_with_iv(&iv, secret.expose())?;
        Some((iv.to_vec(), sealed))
    }

    /// The same under this IV. Not for anybody outside this file: an IV is
    /// never used twice.
    fn seal_with_iv(&self, iv: &[u8; IV_LENGTH], plain: &[u8]) -> Option<Vec<u8>> {
        use aes::cipher::block_padding::Pkcs7;
        use aes::cipher::{BlockModeEncrypt, KeyIvInit};
        let cipher = cbc::Encryptor::<aes::Aes128>::new_from_slices(self.0.as_slice(), iv).ok()?;
        Some(cipher.encrypt_padded_vec::<Pkcs7>(plain))
    }

    /// Opens what the keyring sealed. `None` if it does not open as a
    /// whole: another key, a wrong length, a broken padding. Why is not
    /// said.
    ///
    /// CBC proves nothing about who sealed it: a secret that opens is what
    /// somebody with the key of this session sent, and the session is only
    /// as certain as the bus (see the head of this file).
    pub fn open(&self, iv: &[u8], sealed: &[u8]) -> Option<Secret> {
        use aes::cipher::block_padding::Pkcs7;
        use aes::cipher::{BlockModeDecrypt, KeyIvInit};
        if iv.len() != IV_LENGTH
            || sealed.is_empty()
            || sealed.len() > MAX_SEALED
            || !sealed.len().is_multiple_of(IV_LENGTH)
        {
            return None;
        }
        let cipher = cbc::Decryptor::<aes::Aes128>::new_from_slices(self.0.as_slice(), iv).ok()?;
        // The room for the plain bytes is wiped if the padding is refused.
        let mut plain = Zeroizing::new(vec![0u8; sealed.len()]);
        let length = cipher
            .decrypt_padded_b2b::<Pkcs7>(sealed, plain.as_mut_slice())
            .ok()?
            .len();
        plain.truncate(length);
        Some(Secret::new(std::mem::take(&mut *plain)))
    }
}

#[cfg(test)]
#[path = "keyring_session_tests.rs"]
mod tests;
