//! The encrypted session of the Secret Service API
//! (`mimir_core::keyring_session`; `docs/SPEC.md`, "Der
//! System-Schlüsselbund als zweite Quelle"), against numbers that do not
//! come from Mimir: RFC 5869 for the key, NIST SP 800-38A for the cipher,
//! and the arithmetic of the group itself for the exchange.
//!
//! The tests of the client (`tests/keyring_system.rs`) let Mimir's code
//! talk to Mimir's code. They would pass with a key derivation or a cipher
//! that is wrong on both sides the same way, and a real keyring would then
//! understand nothing. These tests are what stands against that.
//!
//! No secret in this file is anyone's: the numbers are published test
//! vectors, the words are made up.
#![cfg(feature = "system-keyring")]

use mimir_core::keyring_session::{Exchange, SessionKey, ALGORITHM, IV_LENGTH, PUBLIC_LENGTH};
use mimir_core::secrets::Secret;
use zeroize::Zeroizing;

fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .map(|byte| match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            _ => panic!("not a hex digit"),
        })
        .collect();
    assert!(digits.len().is_multiple_of(2));
    digits
        .chunks(2)
        .map(|pair| (pair[0] << 4) | pair[1])
        .collect()
}

fn private(last: u8) -> Zeroizing<[u8; PUBLIC_LENGTH]> {
    let mut bytes = Zeroizing::new([0u8; PUBLIC_LENGTH]);
    bytes[PUBLIC_LENGTH - 1] = last;
    bytes
}

/// The name of the algorithm is what every keyring knows it by.
///
/// Would fail if: the constant were changed (a keyring would answer
/// `NotSupported`, and Mimir would keep nothing in it).
#[test]
fn the_algorithm_has_the_name_the_specification_gives_it() {
    assert_eq!(ALGORITHM, "dh-ietf1024-sha256-aes128-cbc-pkcs7");
}

/// RFC 5869, appendix A.3 (SHA-256, no salt, no info): the first 16 bytes
/// of the output keying material are the key. The session key is made
/// exactly so by gnome-keyring, KWallet and KeePassXC.
///
/// The vector was written down from the RFC by hand. If this test fails,
/// compare the two hex lines with appendix A.3 before changing the code.
///
/// Would fail if: `SessionKey::from_shared` used another salt than none
/// (32 zero bytes), another info than none, another hash, or skipped the
/// extract step.
#[test]
fn the_key_is_hkdf_sha256_without_salt_and_info_as_rfc_5869_has_it() {
    let shared = [0x0b_u8; 22];
    let key = SessionKey::from_shared(&shared);
    // The key cannot be read out, on purpose. It is known by what it
    // seals: the same block under the same IV as the key of the RFC.
    let expected = unhex("8da4e775a563c18f715f802a063c5a31");
    let iv = [0u8; IV_LENGTH];
    let block = [0x42_u8; IV_LENGTH];
    let by_mimir = key.seal_with_iv(&iv, &block).expect("sealed");
    let by_the_rfc = aes_cbc_first_block(&expected, &iv, &block);
    assert_eq!(by_mimir[..IV_LENGTH], by_the_rfc[..]);
}

/// The first block of AES-128 in CBC mode under this key: AES of the block
/// XOR the IV, with the AES of this test ([`tiny_aes`]) and not the crate
/// the code uses. It is how a key that cannot be read out is compared with
/// a key that is known: by what both make of the same block. So the test
/// above checks the key derivation and, with it, that the code's cipher is
/// AES in CBC mode.
fn aes_cbc_first_block(key: &[u8], iv: &[u8; IV_LENGTH], block: &[u8; IV_LENGTH]) -> Vec<u8> {
    tiny_aes::encrypt_block(key, &xor(iv, block)).to_vec()
}

fn xor(a: &[u8; IV_LENGTH], b: &[u8; IV_LENGTH]) -> [u8; IV_LENGTH] {
    let mut out = [0u8; IV_LENGTH];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = a[index] ^ b[index];
    }
    out
}

/// AES-128 for one block, written out for the test alone (FIPS 197), so
/// that the code under test is compared with something that is not the
/// crate it uses. Never used by the program.
mod tiny_aes {
    // The loops follow the indices of FIPS 197, row and column.
    #![allow(clippy::needless_range_loop)]

    const SBOX: [u8; 256] = sbox();

    const fn multiply(mut a: u8, mut b: u8) -> u8 {
        let mut product = 0u8;
        let mut round = 0;
        while round < 8 {
            if b & 1 == 1 {
                product ^= a;
            }
            let high = a & 0x80;
            a <<= 1;
            if high != 0 {
                a ^= 0x1b;
            }
            b >>= 1;
            round += 1;
        }
        product
    }

    /// The S-box from its definition: the inverse in GF(2^8), then the
    /// affine map.
    const fn sbox() -> [u8; 256] {
        let mut table = [0u8; 256];
        let mut value = 0usize;
        while value < 256 {
            // The inverse: value^254.
            let mut inverse = 1u8;
            let mut count = 0;
            while count < 254 {
                inverse = multiply(inverse, value as u8);
                count += 1;
            }
            if value == 0 {
                inverse = 0;
            }
            let mut mapped = inverse;
            let mut shift = 1;
            while shift < 5 {
                mapped ^= inverse.rotate_left(shift);
                shift += 1;
            }
            table[value] = mapped ^ 0x63;
            value += 1;
        }
        table
    }

    fn round_keys(key: &[u8]) -> [[u8; 16]; 11] {
        assert_eq!(key.len(), 16);
        let mut words = [[0u8; 4]; 44];
        for (index, word) in words.iter_mut().take(4).enumerate() {
            word.copy_from_slice(&key[4 * index..4 * index + 4]);
        }
        let mut constant = 1u8;
        for index in 4..44 {
            let mut word = words[index - 1];
            if index.is_multiple_of(4) {
                word.rotate_left(1);
                for byte in &mut word {
                    *byte = SBOX[usize::from(*byte)];
                }
                word[0] ^= constant;
                constant = multiply(constant, 2);
            }
            for position in 0..4 {
                words[index][position] = words[index - 4][position] ^ word[position];
            }
        }
        let mut keys = [[0u8; 16]; 11];
        for (round, key) in keys.iter_mut().enumerate() {
            for column in 0..4 {
                key[4 * column..4 * column + 4].copy_from_slice(&words[4 * round + column]);
            }
        }
        keys
    }

    pub fn encrypt_block(key: &[u8], block: &[u8; 16]) -> [u8; 16] {
        let keys = round_keys(key);
        let mut state = *block;
        let add = |state: &mut [u8; 16], key: &[u8; 16]| {
            for (byte, key) in state.iter_mut().zip(key) {
                *byte ^= key;
            }
        };
        add(&mut state, &keys[0]);
        for round in 1..=10 {
            for byte in &mut state {
                *byte = SBOX[usize::from(*byte)];
            }
            // Shift the rows: row r of the column-major state moves r to
            // the left.
            let before = state;
            for column in 0..4 {
                for row in 0..4 {
                    state[4 * column + row] = before[4 * ((column + row) % 4) + row];
                }
            }
            if round != 10 {
                for column in 0..4 {
                    let c: [u8; 4] = [
                        state[4 * column],
                        state[4 * column + 1],
                        state[4 * column + 2],
                        state[4 * column + 3],
                    ];
                    state[4 * column] = multiply(c[0], 2) ^ multiply(c[1], 3) ^ c[2] ^ c[3];
                    state[4 * column + 1] = c[0] ^ multiply(c[1], 2) ^ multiply(c[2], 3) ^ c[3];
                    state[4 * column + 2] = c[0] ^ c[1] ^ multiply(c[2], 2) ^ multiply(c[3], 3);
                    state[4 * column + 3] = multiply(c[0], 3) ^ c[1] ^ c[2] ^ multiply(c[3], 2);
                }
            }
            add(&mut state, &keys[round]);
        }
        state
    }

    /// FIPS 197, appendix C.1: the test's own AES is AES.
    #[test]
    fn the_aes_of_the_test_is_aes() {
        let key: Vec<u8> = (0u8..16).collect();
        let block: [u8; 16] = [
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
            0xee, 0xff,
        ];
        assert_eq!(
            encrypt_block(&key, &block),
            [
                0x69, 0xc4, 0xe0, 0xd8, 0x6a, 0x7b, 0x04, 0x30, 0xd8, 0xcd, 0xb7, 0x80, 0x70, 0xb4,
                0xc5, 0x5a
            ]
        );
    }
}

/// The cipher is AES-128 in CBC mode with PKCS#7 padding: one whole block
/// of 16 bytes becomes two (the second is all padding), the first of which
/// is AES of the block XOR the IV; a short text becomes one block; what
/// was sealed opens again, and under another IV or after a changed byte it
/// does not open as what it was.
///
/// Would fail if: `seal_with_iv` used another mode, another padding or
/// another key length, or `open` took a padding that is broken.
#[test]
fn the_cipher_is_aes_128_cbc_with_pkcs7_padding() {
    let key = SessionKey::from_shared(b"shared by both sides of a test");
    let iv = [7u8; IV_LENGTH];
    let whole = key.seal_with_iv(&iv, &[0x42; 16]).expect("sealed");
    assert_eq!(whole.len(), 32, "a whole block gets a block of padding");
    let short = key.seal_with_iv(&iv, b"short").expect("sealed");
    assert_eq!(short.len(), 16);
    let empty = key.seal_with_iv(&iv, b"").expect("sealed");
    assert_eq!(empty.len(), 16, "nothing is one block of padding");

    let word = b"not-a-real-password";
    let sealed = key.seal_with_iv(&iv, word).expect("sealed");
    assert!(!sealed.windows(word.len()).any(|window| window == word));
    let opened = key.open(&iv, &sealed).expect("opens");
    assert_eq!(opened.expose(), word);

    // Another key opens nothing of it, or not what it was.
    let other = SessionKey::from_shared(b"shared by two others");
    assert!(other
        .open(&iv, &sealed)
        .is_none_or(|opened| opened.expose() != word));
    // Not a whole number of blocks, no IV, nothing at all: not opened.
    assert!(key.open(&iv, &sealed[..sealed.len() - 1]).is_none());
    assert!(key.open(&iv[..8], &sealed).is_none());
    assert!(key.open(&iv, &[]).is_none());
    // A last block whose padding is broken is refused.
    let mut broken = sealed.clone();
    let last = broken.len() - 1;
    broken[last] ^= 0xff;
    assert!(key
        .open(&iv, &broken)
        .is_none_or(|opened| opened.expose() != word));
}

/// A new IV for every sealed secret: the same secret sealed twice crosses
/// the bus as two different texts.
///
/// Would fail if: `seal` used a fixed IV or a counter that starts anew.
#[test]
fn every_sealed_secret_has_an_iv_of_its_own() {
    let key = SessionKey::from_shared(b"shared by both sides of a test");
    let secret = Secret::new(b"not-a-real-password".to_vec());
    let (first_iv, first) = key.seal(&secret).expect("sealed");
    let (second_iv, second) = key.seal(&secret).expect("sealed");
    assert_eq!(first_iv.len(), IV_LENGTH);
    assert_ne!(first_iv, second_iv);
    assert_ne!(first, second);
    assert_eq!(
        key.open(&first_iv, &first).unwrap().expose(),
        secret.expose()
    );
}

/// The group is the second Oakley group with generator 2: 2^1 is 2, 2^2 is
/// 4, both as 128 bytes with zeros in front, and 2^1024 mod p is what the
/// shape of the prime says it is not: neither 0 nor 1. Two sides that
/// exchange their public values have the same key, and a third does not.
///
/// Would fail if: the generator or the prime were another, a public value
/// were sent without its zeros in front, or the key came from anything but
/// the shared number.
#[test]
fn the_exchange_is_diffie_hellman_over_the_second_oakley_group() {
    let one = Exchange::with_private(private(1)).unwrap();
    assert_eq!(one.public()[PUBLIC_LENGTH - 1], 2);
    assert!(one.public()[..PUBLIC_LENGTH - 1]
        .iter()
        .all(|byte| *byte == 0));
    let two = Exchange::with_private(private(2)).unwrap();
    assert_eq!(two.public()[PUBLIC_LENGTH - 1], 4);
    // 2^127 has its one bit in the sixteenth byte from the end.
    let wide = Exchange::with_private(private(127)).unwrap();
    assert_eq!(wide.public()[PUBLIC_LENGTH - 16], 0x80);

    let (mimir, keyring, third) = (
        Exchange::new().unwrap(),
        Exchange::new().unwrap(),
        Exchange::new().unwrap(),
    );
    assert_ne!(mimir.public(), keyring.public());
    let ours = mimir.key_with(keyring.public()).expect("a key");
    let theirs = keyring.key_with(mimir.public()).expect("a key");
    let iv = [9u8; IV_LENGTH];
    let word = b"not-a-real-password";
    let sealed = ours.seal_with_iv(&iv, word).unwrap();
    assert_eq!(theirs.open(&iv, &sealed).unwrap().expose(), word);
    let outside = third.key_with(mimir.public()).expect("a key");
    assert!(outside
        .open(&iv, &sealed)
        .is_none_or(|opened| opened.expose() != word));
}

/// A public value that would make the key the same whatever Mimir's
/// private value is gets no key: 0, 1, the prime less one, the prime, and
/// anything longer than a number of the group.
///
/// Would fail if: `Exchange::key_with` took what the other side sent
/// without looking at it.
#[test]
fn a_public_value_that_makes_the_key_guessable_gets_no_key() {
    let mimir = Exchange::new().unwrap();
    let prime = unhex(
        "ffffffffffffffffc90fdaa22168c234c4c6628b80dc1cd129024e088a67cc74
         020bbea63b139b22514a08798e3404ddef9519b3cd3a431b302b0a6df25f1437
         4fe1356d6d51c245e485b576625e7ec6f44c42e9a637ed6b0bff5cb6f406b7ed
         ee386bfb5a899fa5ae9f24117c4b1fe649286651ece65381ffffffffffffffff",
    );
    assert_eq!(prime.len(), PUBLIC_LENGTH);
    let mut less_one = prime.clone();
    less_one[PUBLIC_LENGTH - 1] -= 1;
    assert!(mimir.key_with(&[]).is_none());
    assert!(mimir.key_with(&[0]).is_none());
    assert!(mimir.key_with(&[0; PUBLIC_LENGTH]).is_none());
    assert!(mimir.key_with(&[1]).is_none());
    assert!(mimir.key_with(&less_one).is_none());
    assert!(mimir.key_with(&prime).is_none());
    assert!(mimir.key_with(&[0xff; PUBLIC_LENGTH]).is_none());
    assert!(mimir.key_with(&[2; PUBLIC_LENGTH + 1]).is_none());
    // And a number of the group gets one.
    assert!(mimir.key_with(&[2]).is_some());
}

/// Nothing of a key or of a private value shows when it is printed.
///
/// Would fail if: `Debug` were derived for `SessionKey` or `Exchange`.
#[test]
fn a_key_and_a_private_value_print_as_nothing() {
    let exchange = Exchange::with_private(private(0x5a)).unwrap();
    assert_eq!(format!("{exchange:?}"), "Exchange(..)");
    let key = SessionKey::from_shared(&[0x5a; 16]);
    assert_eq!(format!("{key:?}"), "SessionKey(..)");
}
