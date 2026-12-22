//! The seal of the record of the agents ("Aufzeichnung der Agenten",
//! "Verschlüsselt mit dem Vault" in `docs/SPEC.md`): a sealed box per line.
//!
//! The record is written while the vault is locked as well, so whoever
//! writes it must not need a secret: it has only the public half of a key
//! pair (X25519). The private half is a secret of the vault
//! ([`RECORD_KEY`]); only whoever opens the vault can read what was sealed.
//!
//! One line, format [`SEAL_VERSION`] (the bytes are those of
//! `docs/SPEC.md`, and the known-answer tests below hold them):
//!
//! 1. a new X25519 key pair for this line alone (the ephemeral key, from
//!    the system's random source, wiped when the line is sealed);
//! 2. `shared = X25519(ephemeral secret, public key of the record)`
//!    (RFC 7748); a result of all zeros (a public key of low order) is
//!    refused;
//! 3. `key = HKDF-SHA-256(ikm = shared, salt = ephemeral public ||
//!    recipient public, info = HKDF_INFO, length 32)` (RFC 5869, with the
//!    one HMAC-SHA-256 of Mimir, `crate::secrets::hmac_sha256`);
//! 4. a new random nonce of 24 bytes;
//! 5. the text, padded with blanks to a multiple of [`PAD`] bytes, sealed
//!    with XChaCha20-Poly1305 under `key` and `nonce`, bound
//!    ([`bound_to`]) to the format, to the public key of the record, and
//!    to the place of the line: the id of its file and its number in it.
//!
//! On disk, in standard Base64 with padding, one line:
//! `version (1) || ephemeral public (32) || nonce (24) || sealed text and
//! tag (16)`.
//!
//! Whoever has the files and not the vault sees how many lines there are,
//! how long each one is to [`PAD`] bytes, and when a file changed. Nothing
//! else. A line moved into another file, to another number in its file,
//! or changed in any byte does not open. A file cut after a whole line, or
//! lines added by whoever can write the directory, are not told by the
//! seal: a sealed box does not say who sealed a line.

use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use curve25519_dalek::montgomery::MontgomeryPoint;
use zeroize::Zeroizing;

use crate::secrets::{hex, hmac_sha256, random, unhex};

/// The name of the private key of the record in the vault.
pub const RECORD_KEY: &str = "record/x25519";
/// The format of a sealed line: its first byte.
pub const SEAL_VERSION: u8 = 1;
/// The info of the HKDF of a line, with its format.
pub const HKDF_INFO: &[u8] = b"mimir record line v1";
/// What every binding of a line begins with, with its format.
pub const BOUND_LABEL: &[u8] = b"mimir record bound v1";
/// A sealed text is padded to a multiple of this many bytes, so that its
/// length tells little of what it says.
pub const PAD: usize = 256;
/// The most bytes of a text that is sealed.
pub const MAX_PLAIN: usize = 256 * 1024;
/// The bytes of the id of a file of the record (its name in hex).
pub const FILE_ID_LENGTH: usize = 16;
const KEY_LENGTH: usize = 32;
const NONCE_LENGTH: usize = 24;
const TAG_LENGTH: usize = 16;
const HEAD_LENGTH: usize = 1 + KEY_LENGTH + NONCE_LENGTH;

/// Where a line stands: the id of its file and its number in it (the first
/// line, which says whose the file is, is 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinePlace {
    pub file: [u8; FILE_ID_LENGTH],
    pub number: u64,
}

/// The public key of the record: what every line is sealed to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PublicKey([u8; KEY_LENGTH]);

impl std::fmt::Debug for PublicKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "PublicKey({})", self.to_text())
    }
}

impl PublicKey {
    /// The key as it is kept beside the record: 64 digits of hex.
    pub fn to_text(&self) -> String {
        hex(&self.0)
    }

    /// The key from its text; `None` for anything else, and for a key of
    /// all zeros.
    pub fn from_text(text: &str) -> Option<Self> {
        let bytes: [u8; KEY_LENGTH] = unhex(text.trim())?.try_into().ok()?;
        (bytes != [0; KEY_LENGTH]).then_some(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LENGTH] {
        &self.0
    }
}

/// The private key of the record, wiped when it is dropped. It lives in
/// the vault; in memory only for as long as a read takes.
pub struct PrivateKey(Zeroizing<[u8; KEY_LENGTH]>);

impl std::fmt::Debug for PrivateKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PrivateKey(..)")
    }
}

crate::secrets::never_implements!(PrivateKey: Clone, std::fmt::Display, serde::Serialize);

impl PrivateKey {
    /// A new key from the system's random source.
    pub fn generate() -> Result<Self, SealError> {
        Ok(Self(Zeroizing::new(
            random::<KEY_LENGTH>().map_err(|_| SealError::NoRandom)?,
        )))
    }

    /// The key as the vault keeps it: its 32 bytes.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes: [u8; KEY_LENGTH] = bytes.try_into().ok()?;
        Some(Self(Zeroizing::new(bytes)))
    }

    /// The bytes for the vault, and for nobody else.
    pub fn expose(&self) -> &[u8] {
        self.0.as_slice()
    }

    /// The public key that belongs to it: `X25519(key, 9)`.
    pub fn public(&self) -> PublicKey {
        PublicKey(x25519_base(&self.0))
    }
}

/// Why a line was not sealed or does not open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
    #[error("the system gave no random bytes")]
    NoRandom,
    #[error("the public key of the record is of no use")]
    BadKey,
    #[error("the text is too long to seal")]
    TooLong,
    /// Changed, cut, moved, sealed to another key, or no sealed line.
    #[error("the line does not open")]
    DoesNotOpen,
}

/// Seals a text to the public key of the record, for its place: one line
/// of Base64, without its line break.
pub fn seal(public: &PublicKey, place: &LinePlace, plain: &[u8]) -> Result<String, SealError> {
    let ephemeral = Zeroizing::new(random::<KEY_LENGTH>().map_err(|_| SealError::NoRandom)?);
    let nonce = random::<NONCE_LENGTH>().map_err(|_| SealError::NoRandom)?;
    seal_with(&ephemeral, nonce, public, place, plain)
}

/// [`seal`] with the ephemeral secret and the nonce given: for the
/// known-answer tests, and for nothing else.
fn seal_with(
    ephemeral: &Zeroizing<[u8; KEY_LENGTH]>,
    nonce: [u8; NONCE_LENGTH],
    public: &PublicKey,
    place: &LinePlace,
    plain: &[u8],
) -> Result<String, SealError> {
    if plain.len() > MAX_PLAIN {
        return Err(SealError::TooLong);
    }
    let ephemeral_public = x25519_base(ephemeral);
    let shared = Zeroizing::new(x25519(ephemeral, &public.0));
    if *shared == [0; KEY_LENGTH] {
        return Err(SealError::BadKey);
    }
    let key = line_key(&shared, &ephemeral_public, &public.0);
    // Blanks after JSON are still the same JSON.
    let padded_length = plain.len().div_ceil(PAD).max(1) * PAD;
    let mut padded = Zeroizing::new(Vec::with_capacity(padded_length));
    padded.extend_from_slice(plain);
    padded.resize(padded_length, b' ');
    let bound = bound_to(&public.0, place);
    let cipher = XChaCha20Poly1305::new(&Key::from(*key));
    let sealed = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &padded,
                aad: &bound,
            },
        )
        .map_err(|_| SealError::TooLong)?;
    let mut line = Vec::with_capacity(HEAD_LENGTH + sealed.len());
    line.push(SEAL_VERSION);
    line.extend_from_slice(&ephemeral_public);
    line.extend_from_slice(&nonce);
    line.extend_from_slice(&sealed);
    Ok(base64::engine::general_purpose::STANDARD.encode(line))
}

/// Opens a line that was sealed to the public key of `private` for this
/// place. The text comes back with its padding; it is wiped when it is
/// dropped.
pub fn open(
    private: &PrivateKey,
    place: &LinePlace,
    line: &[u8],
) -> Result<Zeroizing<Vec<u8>>, SealError> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(line)
        .map_err(|_| SealError::DoesNotOpen)?;
    if bytes.len() < HEAD_LENGTH + TAG_LENGTH || bytes[0] != SEAL_VERSION {
        return Err(SealError::DoesNotOpen);
    }
    let ephemeral_public: [u8; KEY_LENGTH] = bytes[1..1 + KEY_LENGTH]
        .try_into()
        .map_err(|_| SealError::DoesNotOpen)?;
    let nonce: [u8; NONCE_LENGTH] = bytes[1 + KEY_LENGTH..HEAD_LENGTH]
        .try_into()
        .map_err(|_| SealError::DoesNotOpen)?;
    let shared = Zeroizing::new(x25519(&private.0, &ephemeral_public));
    if *shared == [0; KEY_LENGTH] {
        return Err(SealError::DoesNotOpen);
    }
    let public = private.public();
    let key = line_key(&shared, &ephemeral_public, &public.0);
    let bound = bound_to(&public.0, place);
    let cipher = XChaCha20Poly1305::new(&Key::from(*key));
    cipher
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &bytes[HEAD_LENGTH..],
                aad: &bound,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| SealError::DoesNotOpen)
}

/// What a line is bound to (the associated data of the AEAD):
/// `BOUND_LABEL || 0x00 || version (1) || recipient public (32) || file id
/// (16) || number (8, big-endian)`. The recipient's public key is its own
/// id; nothing shorter is needed.
fn bound_to(recipient: &[u8; KEY_LENGTH], place: &LinePlace) -> Vec<u8> {
    let mut bound = Vec::with_capacity(BOUND_LABEL.len() + 2 + KEY_LENGTH + FILE_ID_LENGTH + 8);
    bound.extend_from_slice(BOUND_LABEL);
    bound.push(0);
    bound.push(SEAL_VERSION);
    bound.extend_from_slice(recipient);
    bound.extend_from_slice(&place.file);
    bound.extend_from_slice(&place.number.to_be_bytes());
    bound
}

/// The key of one line: HKDF-SHA-256 with both public keys as the salt.
fn line_key(
    shared: &[u8; KEY_LENGTH],
    ephemeral_public: &[u8; KEY_LENGTH],
    public: &[u8; KEY_LENGTH],
) -> Zeroizing<[u8; KEY_LENGTH]> {
    let mut salt = [0u8; 2 * KEY_LENGTH];
    salt[..KEY_LENGTH].copy_from_slice(ephemeral_public);
    salt[KEY_LENGTH..].copy_from_slice(public);
    hkdf_sha256(&salt, shared, HKDF_INFO)
}

/// HKDF-SHA-256 (RFC 5869) for one block of output (32 bytes): extract
/// `PRK = HMAC(salt, ikm)`, expand `T(1) = HMAC(PRK, info || 0x01)`. The
/// salt has at most the 64 bytes of a block of SHA-256.
fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8]) -> Zeroizing<[u8; KEY_LENGTH]> {
    let pseudo_random = hmac_sha256(salt, ikm);
    let mut expand = Zeroizing::new(Vec::with_capacity(info.len() + 1));
    expand.extend_from_slice(info);
    expand.push(1);
    hmac_sha256(pseudo_random.as_slice(), &expand)
}

/// X25519 (RFC 7748) of a scalar and a u-coordinate.
fn x25519(scalar: &[u8; KEY_LENGTH], u: &[u8; KEY_LENGTH]) -> [u8; KEY_LENGTH] {
    MontgomeryPoint(*u).mul_clamped(*scalar).to_bytes()
}

/// X25519 of a scalar and the base point 9.
fn x25519_base(scalar: &[u8; KEY_LENGTH]) -> [u8; KEY_LENGTH] {
    MontgomeryPoint::mul_base_clamped(*scalar).to_bytes()
}

/// The length of the line of Base64 (without its line break) a text of
/// `plain` bytes is sealed into.
pub fn sealed_length(plain: usize) -> usize {
    let padded = plain.div_ceil(PAD).max(1) * PAD;
    (HEAD_LENGTH + padded + TAG_LENGTH).div_ceil(3) * 4
}

/// The id of a file from its name (32 hex digits); `None` for any other.
pub fn file_id(stem: &str) -> Option<[u8; FILE_ID_LENGTH]> {
    if stem.len() != 2 * FILE_ID_LENGTH {
        return None;
    }
    unhex(stem)?.try_into().ok()
}

/// A new random id of a file.
pub fn new_file_id() -> Result<[u8; FILE_ID_LENGTH], SealError> {
    random::<FILE_ID_LENGTH>().map_err(|_| SealError::NoRandom)
}

/// The name of a file of this id, without its ending.
pub fn file_stem(file: &[u8; FILE_ID_LENGTH]) -> String {
    hex(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    // gitleaks:allow (test dummy, not a key) — every hex constant below is
    // a published test vector of an RFC, not a key in use.
    fn bytes32(text: &str) -> [u8; 32] {
        unhex(text).unwrap().try_into().unwrap()
    }

    const PLACE: LinePlace = LinePlace {
        file: [7; FILE_ID_LENGTH],
        number: 3,
    };

    /// RFC 7748, section 6.1: Alice's and Bob's keys and their shared
    /// secret, through the same two calls a line is sealed and opened
    /// with.
    #[test]
    fn x25519_is_the_one_of_rfc_7748() {
        let alice = bytes32("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a"); // gitleaks:allow (test dummy, not a key)
        let alice_public =
            bytes32("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
        let bob = bytes32("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb"); // gitleaks:allow (test dummy, not a key)
        let bob_public =
            bytes32("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
        let shared = bytes32("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
        assert_eq!(x25519_base(&alice), alice_public);
        assert_eq!(x25519_base(&bob), bob_public);
        let mut nine = [0u8; 32];
        nine[0] = 9;
        assert_eq!(x25519(&alice, &nine), alice_public);
        assert_eq!(x25519(&alice, &bob_public), shared);
        assert_eq!(x25519(&bob, &alice_public), shared);
        assert_eq!(
            PrivateKey::from_bytes(&alice).unwrap().public(),
            PublicKey(alice_public)
        );
    }

    /// RFC 5869, appendix A.1 (test case 1): the first 32 bytes of its
    /// output.
    #[test]
    fn hkdf_is_the_one_of_rfc_5869() {
        let ikm = [0x0b; 22];
        let salt = unhex("000102030405060708090a0b0c").unwrap();
        let info = unhex("f0f1f2f3f4f5f6f7f8f9").unwrap();
        assert_eq!(
            hex(hkdf_sha256(&salt, &ikm, &info).as_slice()),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf"
        );
    }

    /// The bytes of a line are those of the specification: a line sealed
    /// from Alice's key of RFC 7748 to Bob's, with a fixed nonce, has
    /// Alice's public key and the nonce where `docs/SPEC.md` says, and
    /// opens with an AEAD set up here from the RFC's shared secret and
    /// the binding written out byte by byte, not through this module.
    #[test]
    fn a_line_has_the_bytes_of_the_specification() {
        let alice = Zeroizing::new(bytes32(
            "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a", // gitleaks:allow (test dummy, not a key)
        ));
        let alice_public = "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a";
        let bob_public =
            bytes32("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
        let shared = bytes32("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
        let nonce = [0x24; 24];
        let line = seal_with(&alice, nonce, &PublicKey(bob_public), &PLACE, b"{}").unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&line)
            .unwrap();
        assert_eq!(bytes[0], 1);
        assert_eq!(hex(&bytes[1..33]), alice_public);
        assert_eq!(bytes[33..57], nonce);
        assert_eq!(bytes.len(), 57 + 256 + 16);

        let mut salt = unhex(alice_public).unwrap();
        salt.extend_from_slice(&bob_public);
        let key = hkdf_sha256(&salt, &shared, b"mimir record line v1");
        let mut bound = b"mimir record bound v1\0\x01".to_vec();
        bound.extend_from_slice(&bob_public);
        bound.extend_from_slice(&[7; 16]);
        bound.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 3]);
        let opened = XChaCha20Poly1305::new(&Key::from(*key))
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &bytes[57..],
                    aad: &bound,
                },
            )
            .unwrap();
        let mut expected = b"{}".to_vec();
        expected.resize(256, b' ');
        assert_eq!(opened, expected);
    }

    #[test]
    fn a_line_opens_with_its_key_and_with_no_other() {
        let private = PrivateKey::generate().unwrap();
        let line = seal(&private.public(), &PLACE, br#"{"a":1}"#).unwrap();
        let opened = open(&private, &PLACE, line.as_bytes()).unwrap();
        assert_eq!(opened.len(), PAD);
        assert!(opened.starts_with(br#"{"a":1}"#));
        let other = PrivateKey::generate().unwrap();
        assert_eq!(
            open(&other, &PLACE, line.as_bytes()).unwrap_err(),
            SealError::DoesNotOpen
        );
    }

    #[test]
    fn a_line_moved_to_another_file_or_number_does_not_open() {
        let private = PrivateKey::generate().unwrap();
        let line = seal(&private.public(), &PLACE, b"what the agent ran").unwrap();
        let elsewhere = LinePlace {
            file: [8; FILE_ID_LENGTH],
            ..PLACE
        };
        let later = LinePlace {
            number: PLACE.number + 1,
            ..PLACE
        };
        for place in [elsewhere, later] {
            assert_eq!(
                open(&private, &place, line.as_bytes()).unwrap_err(),
                SealError::DoesNotOpen
            );
        }
    }

    #[test]
    fn a_changed_byte_does_not_open() {
        let private = PrivateKey::generate().unwrap();
        let line = seal(&private.public(), &PLACE, b"what the agent ran").unwrap();
        let mut bytes = base64::engine::general_purpose::STANDARD
            .decode(&line)
            .unwrap();
        // The version, the ephemeral key, the nonce, the text, the tag.
        for at in [0, 1, 40, 60, bytes.len() - 1] {
            let mut changed = bytes.clone();
            changed[at] ^= 1;
            let changed = base64::engine::general_purpose::STANDARD.encode(&changed);
            assert!(
                open(&private, &PLACE, changed.as_bytes()).is_err(),
                "byte {at}"
            );
        }
        bytes.truncate(bytes.len() - 1);
        let cut = base64::engine::general_purpose::STANDARD.encode(&bytes);
        assert!(open(&private, &PLACE, cut.as_bytes()).is_err());
    }

    #[test]
    fn the_length_of_a_line_is_known_before_it_is_sealed() {
        let public = PrivateKey::generate().unwrap().public();
        for length in [0, 1, 255, 256, 257, 4000] {
            let line = seal(&public, &PLACE, &vec![b'x'; length]).unwrap();
            assert_eq!(line.len(), sealed_length(length), "{length}");
        }
    }

    #[test]
    fn two_seals_of_the_same_text_differ() {
        let public = PrivateKey::generate().unwrap().public();
        assert_ne!(
            seal(&public, &PLACE, b"same").unwrap(),
            seal(&public, &PLACE, b"same").unwrap()
        );
    }

    #[test]
    fn a_public_key_of_low_order_seals_nothing() {
        assert!(PublicKey::from_text(&"00".repeat(32)).is_none());
        // The u-coordinates 0 and 1 are points of small order: with a
        // clamped scalar every shared secret with them is zero.
        for low in [0u8, 1] {
            let mut point = [0u8; 32];
            point[0] = low;
            assert_eq!(
                seal(&PublicKey(point), &PLACE, b"x").unwrap_err(),
                SealError::BadKey
            );
        }
    }

    #[test]
    fn the_public_key_as_text_comes_back() {
        let public = PrivateKey::generate().unwrap().public();
        assert_eq!(PublicKey::from_text(&public.to_text()), Some(public));
        assert!(PublicKey::from_text("zz").is_none());
    }

    #[test]
    fn a_file_id_is_32_hex_digits() {
        let id = new_file_id().unwrap();
        assert_eq!(file_id(&file_stem(&id)), Some(id));
        assert_eq!(file_id("abc"), None);
        assert_eq!(file_id(&"g".repeat(32)), None);
        assert_eq!(file_id(&"A".repeat(32)), None);
    }
}
