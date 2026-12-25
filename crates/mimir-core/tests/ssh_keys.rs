//! SSH keys Mimir makes and keeps (`docs/SPEC.md`, "SSH-Schlüssel: auf dem
//! Hardware-Schlüssel und im Tresor"): the strict public key line, the
//! fingerprint, the command for `authorized_keys`, the entries, keys in
//! the vault, keys on a hardware key through a stand-in for `ssh-keygen`,
//! the runtime directory and the handle file of a login.

use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use mimir_core::secrets::{Secret, SecretError, SecretId, SecretSource};
use mimir_core::ssh_keys::{
    authorized_line, comment_for, config_forwards_agent, handle_secret_id, install_command,
    is_safe_for_ssh, keygen_failure, runtime_path, seed_secret_id, HandleFile, HardwareKeygen,
    KeyEntry, KeyError, KeyKind, KeyStore, KeyType, PublicKey, RuntimeDir, KIND, SK_ED25519,
};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;

#[path = "ssh_keys/kept_in_the_vault.rs"]
mod kept_in_the_vault;
#[path = "ssh_keys/lines_and_entries.rs"]
mod lines_and_entries;
#[path = "ssh_keys/on_a_hardware_key.rs"]
mod on_a_hardware_key;
#[path = "ssh_keys/runtime_directory.rs"]
mod runtime_directory;

// Secrets in memory, so that no test needs a vault with its key work.

#[derive(Default)]
struct Memory {
    secrets: Mutex<BTreeMap<String, Vec<u8>>>,
    locked: bool,
}

impl Memory {
    fn locked() -> Self {
        Self {
            locked: true,
            ..Self::default()
        }
    }

    fn holds(&self, id: &SecretId) -> Option<Vec<u8>> {
        self.secrets.lock().unwrap().get(id.as_str()).cloned()
    }

    fn count(&self) -> usize {
        self.secrets.lock().unwrap().len()
    }
}

impl SecretSource for Memory {
    fn name(&self) -> &'static str {
        "memory"
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        if self.locked {
            return Err(SecretError::Locked);
        }
        Ok(self.holds(id).map(Secret::new))
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        if self.locked {
            return Err(SecretError::Locked);
        }
        self.secrets
            .lock()
            .unwrap()
            .insert(id.as_str().to_owned(), secret.expose().to_vec());
        Ok(())
    }

    fn delete(&self, id: &SecretId) -> Result<bool, SecretError> {
        Ok(self.secrets.lock().unwrap().remove(id.as_str()).is_some())
    }

    fn kept(&self) -> Result<Vec<SecretId>, SecretError> {
        Ok(self
            .secrets
            .lock()
            .unwrap()
            .keys()
            .filter_map(|id| SecretId::new(id))
            .collect())
    }
}

// Lines made by hand.

fn string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_be_bytes());
    out.extend_from_slice(bytes);
}

fn ed25519_blob(point: [u8; 32]) -> Vec<u8> {
    let mut blob = Vec::new();
    string(&mut blob, b"ssh-ed25519");
    string(&mut blob, &point);
    blob
}

fn sk_blob(point: [u8; 32], application: &[u8]) -> Vec<u8> {
    let mut blob = Vec::new();
    string(&mut blob, SK_ED25519.as_bytes());
    string(&mut blob, &point);
    string(&mut blob, application);
    blob
}

fn line(word: &str, blob: &[u8], comment: &str) -> String {
    format!("{word} {} {comment}", STANDARD.encode(blob))
}

// The command for authorized_keys.

fn entry(kind: KeyKind, public: &PublicKey) -> KeyEntry {
    KeyEntry {
        name: "Pi".to_owned(),
        kind,
        public_key: public.line(),
        fingerprint: public.fingerprint(),
        created: 1,
    }
}

// Keys in the vault.

fn store() -> (tempfile::TempDir, Store) {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(&place.path().join("data")).unwrap();
    (place, store)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

// Keys on a hardware key, with a stand-in for ssh-keygen.

/// A handle as ssh-keygen writes it; made up.
const FAKE_HANDLE: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nZmFrZSBoYW5kbGUsIG5vIGtleQ==\n-----END OPENSSH PRIVATE KEY-----\n"; // gitleaks:allow (test dummy, not a key)

fn runtime(place: &Path) -> RuntimeDir {
    RuntimeDir::open(&place.join("run").join("mimir-rs").join("ssh-keys")).unwrap()
}

fn is_empty(directory: &Path) -> bool {
    std::fs::read_dir(directory).unwrap().next().is_none()
}
