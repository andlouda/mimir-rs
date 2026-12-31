//! The vault: secrets in a file of their own each, readable only with the
//! master password, and bound to the name they were put under.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use mimir_core::secrets::{Secret, SecretError, SecretId, SecretSource, Vault, VaultState};

#[path = "secrets/destroyed.rs"]
mod destroyed;
#[path = "secrets/kept_secrets.rs"]
mod kept_secrets;
#[path = "secrets/master_password.rs"]
mod master_password;
#[path = "secrets/ways_in.rs"]
mod ways_in;

const MASTER: &str = "not-a-real-master-password";
const PASSWORD: &str = "not-a-real-password";
const PROFILE: &str = "0123456789abcdef0123456789abcdef";

fn secret(text: &str) -> Secret {
    Secret::new(text.as_bytes().to_vec())
}

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

fn password_of(profile: &str) -> SecretId {
    id(&format!("ssh/{profile}/password"))
}

/// A vault in `directory` that is set up and open.
fn set_up(directory: &Path) -> Vault {
    let vault = Vault::open(directory);
    vault.set_up(&secret(MASTER)).expect("set up");
    vault
}

/// Every file below `directory`.
fn files(directory: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut left = vec![directory.to_owned()];
    while let Some(next) = left.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

// The ways into the vault. A vault has a key of its own, and every way in
// wraps that key for itself: each opens the vault alone.

use mimir_core::hardware_key::PinBound;
use mimir_core::secrets::{KeyAnswer, Mine, Proofs, Way, WayKind};

/// What a hardware key answers for the vault: 32 bytes only that key can
/// make. Made up here.
fn answer_of_key(number: u8) -> Secret {
    Secret::new(vec![number; 32])
}

/// Adds a hardware key that answers with `answer_of_key(number)`, and that
/// knows only the credential it made: asked for the other keys of the vault
/// first, as the core does.
fn add_key(vault: &Vault, number: u8) -> Way {
    let credential = [0xC0, number, 0xDE];
    let apart = vault
        .tell_apart(|question| {
            Ok::<_, SecretError>(if question.credential == credential {
                Mine::Yes
            } else {
                Mine::No
            })
        })
        .expect("another device");
    vault
        .add_protected_hardware_key(
            &format!("Key {number}"),
            &credential,
            [number; 32],
            &answer_of_key(number),
            PinBound::Unknown,
            &apart,
        )
        .expect("the key is added")
}

fn kinds(vault: &Vault) -> Vec<WayKind> {
    vault.ways().unwrap().iter().map(|way| way.kind).collect()
}

/// What the keys `numbers` answer for a new key of the vault, each to the
/// new salt the vault asks it (the made-up keys of these tests answer the
/// same whatever the salt). `leaving` is a way that is to go.
fn answers_for_new_key(vault: &Vault, leaving: Option<&str>, numbers: &[u8]) -> Vec<KeyAnswer> {
    vault
        .questions_for_new_key(leaving)
        .unwrap()
        .into_iter()
        .map(|(way, question)| {
            let number = numbers
                .iter()
                .copied()
                .find(|number| way.name == format!("Key {number}"))
                .expect("a key of the test");
            KeyAnswer {
                way: way.id,
                salt: question.salt,
                answer: answer_of_key(number),
            }
        })
        .collect()
}

/// A vault as the first version of Mimir's vault wrote it: its key comes
/// straight from the master password. Built here from the format, with
/// the same primitives, so that this is a test of the format and not of
/// the code that reads it.
fn first_format_vault(directory: &Path, master: &str, kept: &[(&SecretId, &str)]) {
    use argon2::{Algorithm, Argon2, Params, Version};
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use chacha20poly1305::{XChaCha20Poly1305, XNonce};
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let salt = [0x5A_u8; 32];
    let mut key = [0_u8; 32];
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(64 * 1024, 3, 1, Some(32)).unwrap(),
    )
    .hash_password_into(master.as_bytes(), &salt, &mut key)
    .unwrap();
    let cipher = XChaCha20Poly1305::new_from_slice(&key).unwrap();
    let seal = |nonce: [u8; 24], plain: &[u8], bound_to: &[u8]| {
        let sealed = cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: plain,
                    aad: bound_to,
                },
            )
            .unwrap();
        (hex(&nonce), hex(&sealed))
    };
    mimir_testkit::private::create_dir_all(&directory.join("secrets"));
    let (nonce, sealed) = seal([1; 24], b"mimir vault", b"mimir vault head 1");
    let head = format!(
        "{{\n  \"format\": 1,\n  \"key_from\": \"argon2id\",\n  \"memory_kib\": 65536,\n  \
         \"passes\": 3,\n  \"lanes\": 1,\n  \"salt\": \"{}\",\n  \"check\": {{\n    \
         \"nonce\": \"{nonce}\",\n    \"sealed\": \"{sealed}\"\n  }}\n}}\n",
        hex(&salt)
    );
    std::fs::write(directory.join("vault.json"), head).unwrap();
    for (number, (id, secret)) in kept.iter().enumerate() {
        let bound_to = format!("mimir vault secret 1\0{}", id.as_str());
        let (nonce, sealed) = seal(
            [number as u8 + 2; 24],
            secret.as_bytes(),
            bound_to.as_bytes(),
        );
        let entry = format!(
            "{{\"id\": \"{}\", \"nonce\": \"{nonce}\", \"sealed\": \"{sealed}\"}}",
            id.as_str()
        );
        let file = format!("{}.json", id.as_str().replace('/', "."));
        std::fs::write(directory.join("secrets").join(file), entry).unwrap();
    }
}

// Managing the vault: another master password, a proof that changes
// nothing, and the end of a vault.

use std::os::unix::fs::symlink;

use mimir_core::secrets::Destroyed;

const NEW_MASTER: &str = "not-another-real-master-password";

/// Every file below `directory` with what is in it.
fn snapshot(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    files(directory)
        .into_iter()
        .map(|file| {
            let bytes = std::fs::read(&file).unwrap();
            (file, bytes)
        })
        .collect()
}

/// Whether the secret of the tests is read back from the vault.
fn hands_out(vault: &Vault, name: &SecretId) -> Result<bool, SecretError> {
    vault
        .get(name)
        .map(|found| found.is_some_and(|found| found.expose() == PASSWORD.as_bytes()))
}
