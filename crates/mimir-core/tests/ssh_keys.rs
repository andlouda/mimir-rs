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

// The public key line.

#[test]
fn a_plain_ed25519_line_is_taken_and_written_back_as_it_was() {
    let written = line("ssh-ed25519", &ed25519_blob([7; 32]), "me@pi");
    let public = PublicKey::parse(&written).unwrap();
    assert_eq!(public.key_type(), KeyType::Ed25519);
    assert_eq!(public.comment(), Some("me@pi"));
    assert_eq!(public.line(), written);
    assert_eq!(public.ed25519_point(), [7; 32]);
    // As ssh-keygen writes it into a .pub file: with a line break.
    assert_eq!(PublicKey::parse(&format!("{written}\n")).unwrap(), public);
    // Every line of a plain Ed25519 key begins the same way.
    assert!(written.starts_with("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI"));
}

#[test]
fn a_line_of_a_key_on_a_hardware_key_is_taken() {
    let written = line(SK_ED25519, &sk_blob([9; 32], b"ssh:"), "mimir-stick");
    let public = PublicKey::parse(&written).unwrap();
    assert_eq!(public.key_type(), KeyType::SkEd25519);
    assert_eq!(public.line(), written);
}

#[test]
fn nothing_that_could_end_a_quote_or_hide_a_command_gets_through() {
    let ed = ed25519_blob([1; 32]);
    let refused = [
        // Comments with characters a comment may not have.
        line("ssh-ed25519", &ed, "it's"),
        line("ssh-ed25519", &ed, "a;rm"),
        line("ssh-ed25519", &ed, "$(id)"),
        line("ssh-ed25519", &ed, "`id`"),
        line("ssh-ed25519", &ed, "a\"b"),
        format!("{} more", line("ssh-ed25519", &ed, "two")),
        format!("ssh-ed25519  {}", STANDARD.encode(&ed)),
        format!("ssh-ed25519\t{}", STANDARD.encode(&ed)),
        format!(
            "{}\nssh-ed25519 {}",
            line("ssh-ed25519", &ed, "a"),
            STANDARD.encode(&ed)
        ),
        format!(" {}", line("ssh-ed25519", &ed, "a")),
        line("ssh-ed25519", &ed, &"a".repeat(65)),
        // Kinds that are not on the list.
        line("ssh-rsa", &ed, "a"),
        line("ecdsa-sha2-nistp256", &ed, "a"),
        line("SSH-ED25519", &ed, "a"),
        // Base64 that is not canonical, or not Base64.
        format!("ssh-ed25519 {}= a", STANDARD.encode(&ed)),
        // (A key on a hardware key has 74 bytes, so its Base64 ends in `=`.)
        format!(
            "{SK_ED25519} {} a",
            STANDARD
                .encode(sk_blob([1; 32], b"ssh:"))
                .trim_end_matches('=')
        ),
        format!("ssh-ed25519 {}' a", STANDARD.encode(&ed)),
        "ssh-ed25519 a".to_owned(),
        // Blobs that do not fit the word in front of them.
        line("ssh-ed25519", &sk_blob([1; 32], b"ssh:"), "a"),
        line(SK_ED25519, &ed, "a"),
        line("ssh-ed25519", &[ed.clone(), vec![0]].concat(), "a"),
        line("ssh-ed25519", &ed[..ed.len() - 1], "a"),
        line(SK_ED25519, &sk_blob([1; 32], b"web:"), "a"),
        line(SK_ED25519, &sk_blob([1; 32], b"ssh:a b"), "a"),
        line(SK_ED25519, &sk_blob([1; 32], b"ssh:'"), "a"),
    ];
    for written in refused {
        assert!(
            PublicKey::parse(&written).is_err(),
            "taken, though it must not be: {written:?}"
        );
    }
}

#[test]
fn the_fingerprint_has_the_form_openssh_shows() {
    let public = PublicKey::parse(&line("ssh-ed25519", &ed25519_blob([3; 32]), "a")).unwrap();
    let fingerprint = public.fingerprint();
    let digest = fingerprint.strip_prefix("SHA256:").unwrap();
    // 32 bytes in Base64 without padding.
    assert_eq!(digest.len(), 43);
    assert!(!digest.contains('='));
}

#[test]
fn the_fingerprint_is_the_one_ssh_keygen_shows() {
    if mimir_testkit::programs::need("ssh-keygen").is_none() {
        return;
    }
    let place = tempfile::tempdir().unwrap();
    let key = place.path().join("key");
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "test@mimir", "-f"])
        .arg(&key)
        .output()
        .unwrap();
    assert!(made.status.success());
    let written = std::fs::read_to_string(key.with_extension("pub")).unwrap();
    let public = PublicKey::parse(&written).unwrap();
    assert_eq!(format!("{}\n", public.line()), written);
    let listed = Command::new("ssh-keygen")
        .args(["-l", "-E", "sha256", "-f"])
        .arg(key.with_extension("pub"))
        .output()
        .unwrap();
    let listed = String::from_utf8(listed.stdout).unwrap();
    let shown = listed.split(' ').nth(1).unwrap();
    assert_eq!(public.fingerprint(), shown);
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

#[test]
fn the_command_is_exactly_the_documented_line() {
    let public =
        PublicKey::parse(&line("ssh-ed25519", &ed25519_blob([5; 32]), "mimir-Pi")).unwrap();
    let key_line = public.line();
    let command = install_command(&entry(KeyKind::VaultKey, &public)).unwrap();
    assert_eq!(
        command,
        format!(
            "umask 077; mkdir -p ~/.ssh && chmod 700 ~/.ssh && grep -qxF '{key_line}' ~/.ssh/authorized_keys 2>/dev/null || printf '%s\\n' '{key_line}' >> ~/.ssh/authorized_keys; chmod 600 ~/.ssh/authorized_keys"
        )
    );
    assert!(!command.contains('\n'));
    // Two quoted lines and the quotes of nothing else.
    assert_eq!(command.matches('\'').count(), 6);
}

#[test]
fn a_hardware_key_with_pin_on_every_use_asks_sshd_for_it_too() {
    let public =
        PublicKey::parse(&line(SK_ED25519, &sk_blob([6; 32], b"ssh:"), "mimir-Pi")).unwrap();
    let with = entry(
        KeyKind::HardwareKey {
            verify_required: true,
        },
        &public,
    );
    assert_eq!(
        authorized_line(&with).unwrap(),
        format!("verify-required {}", public.line())
    );
    assert!(install_command(&with)
        .unwrap()
        .contains(&format!("'verify-required {}'", public.line())));
    let without = entry(
        KeyKind::HardwareKey {
            verify_required: false,
        },
        &public,
    );
    assert_eq!(authorized_line(&without).unwrap(), public.line());
}

#[test]
fn an_entry_that_does_not_hold_together_gives_no_command() {
    let public = PublicKey::parse(&line("ssh-ed25519", &ed25519_blob([5; 32]), "a")).unwrap();
    let mut quoted = entry(KeyKind::VaultKey, &public);
    quoted.public_key = format!("{}'; rm -rf ~; '", public.line());
    assert!(install_command(&quoted).is_err());
    // A plain key that says it is on a hardware key, and the other way.
    let wrong_kind = entry(
        KeyKind::HardwareKey {
            verify_required: true,
        },
        &public,
    );
    assert!(install_command(&wrong_kind).is_err());
    let sk = PublicKey::parse(&line(SK_ED25519, &sk_blob([6; 32], b"ssh:"), "a")).unwrap();
    assert!(install_command(&entry(KeyKind::VaultKey, &sk)).is_err());
    let mut other_fingerprint = entry(KeyKind::VaultKey, &public);
    other_fingerprint.fingerprint = sk.fingerprint();
    assert!(install_command(&other_fingerprint).is_err());
}

// Names.

#[test]
fn secrets_of_keys_have_their_documented_names() {
    let id = "0123456789abcdef0123456789abcdef";
    assert_eq!(
        handle_secret_id(id).unwrap().as_str(),
        format!("ssh-key/{id}/handle")
    );
    assert_eq!(
        seed_secret_id(id).unwrap().as_str(),
        format!("ssh-key/{id}/seed")
    );
    for bad in ["", "../x", "0123456789ABCDEF0123456789ABCDEF", "0123"] {
        assert!(handle_secret_id(bad).is_none());
        assert!(seed_secret_id(bad).is_none());
    }
}

#[test]
fn the_comment_of_a_key_has_only_characters_a_comment_may_have() {
    assert_eq!(comment_for("Pi 5"), "mimir-Pi-5");
    assert_eq!(comment_for("it's"), "mimir-it-s");
    assert_eq!(comment_for("Büro"), "mimir-B-ro");
    assert_eq!(comment_for(&"x".repeat(100)).len(), "mimir-".len() + 40);
}

// Keys in the vault.

fn store() -> (tempfile::TempDir, Store) {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(&place.path().join("data")).unwrap();
    (place, store)
}

#[test]
fn a_key_in_the_vault_is_made_kept_and_listed() {
    let (place, store) = store();
    let keys = KeyStore::new(&store);
    let vault = Memory::default();
    let made = keys.create_vault_key("  Pi 5 ", &vault).unwrap();
    let key = made.value.clone().unwrap();
    assert_eq!(key.name, "Pi 5");
    assert_eq!(key.kind, KeyKind::VaultKey);
    let public = key.public().unwrap();
    assert_eq!(public.key_type(), KeyType::Ed25519);
    assert_eq!(public.comment(), Some("mimir-Pi-5"));
    assert_eq!(key.fingerprint, public.fingerprint());
    // The seed is in the vault and nowhere else; the handle is not there.
    let seed = vault.holds(&seed_secret_id(&made.id).unwrap()).unwrap();
    assert_eq!(seed.len(), 32);
    assert!(vault.holds(&handle_secret_id(&made.id).unwrap()).is_none());
    // The store keeps one file per entry: <directory>/<kind>/<id>.json.
    let file = std::fs::read(
        place
            .path()
            .join("data")
            .join(KIND)
            .join(format!("{}.json", made.id)),
    )
    .unwrap();
    assert!(!contains(&file, &seed));
    assert!(!contains(&file, STANDARD.encode(&seed).as_bytes()));
    // Listed, and read back as it was written.
    let listed = keys.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, made.id);
    assert_eq!(keys.get(&made.id).unwrap(), key);
    // Two keys are two seeds.
    let second = keys.create_vault_key("other", &vault).unwrap();
    assert_ne!(
        vault.holds(&seed_secret_id(&second.id).unwrap()).unwrap(),
        seed
    );
    assert_eq!(keys.list().unwrap().len(), 2);
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn a_locked_vault_makes_no_key_and_leaves_nothing() {
    let (_place, store) = store();
    let keys = KeyStore::new(&store);
    let vault = Memory::locked();
    assert!(matches!(
        keys.create_vault_key("Pi", &vault),
        Err(KeyError::Secret(SecretError::Locked))
    ));
    assert!(keys.list().unwrap().is_empty());
    assert_eq!(vault.count(), 0);
}

#[test]
fn a_key_needs_a_name() {
    let (_place, store) = store();
    let keys = KeyStore::new(&store);
    let vault = Memory::default();
    let long = "x".repeat(65);
    for bad in ["", "   ", "a\nb", "a\u{7}", long.as_str()] {
        assert!(matches!(
            keys.create_vault_key(bad, &vault),
            Err(KeyError::InvalidName)
        ));
    }
    assert_eq!(vault.count(), 0);
    assert!(keys.create_vault_key(&"x".repeat(64), &vault).is_ok());
}

#[test]
fn deleting_a_key_takes_its_secret_and_leaves_a_mark() {
    let (_place, store) = store();
    let keys = KeyStore::new(&store);
    let vault = Memory::default();
    let made = keys.create_vault_key("Pi", &vault).unwrap();
    assert!(keys.delete(&made.id, &vault).unwrap());
    assert_eq!(vault.count(), 0);
    assert!(keys.list().unwrap().is_empty());
    assert!(matches!(keys.get(&made.id), Err(KeyError::NoSuchKey)));
    let marked = store.raw_get::<KeyEntry>(KIND, &made.id).unwrap().unwrap();
    assert!(marked.deleted.is_some());
    assert!(!keys.delete(&made.id, &vault).unwrap());
}

#[test]
fn an_entry_that_does_not_hold_together_is_not_listed() {
    let (_place, store) = store();
    let keys = KeyStore::new(&store);
    let public = PublicKey::parse(&line("ssh-ed25519", &ed25519_blob([5; 32]), "a")).unwrap();
    let mut broken = entry(KeyKind::VaultKey, &public);
    broken.fingerprint = "SHA256:nothing".to_owned();
    let id = Store::new_id().unwrap();
    store.put(KIND, &id, &broken).unwrap();
    assert!(keys.list().unwrap().is_empty());
    assert!(keys.get(&id).is_err());
}

// Keys on a hardware key, with a stand-in for ssh-keygen.

/// A handle as ssh-keygen writes it; made up.
const FAKE_HANDLE: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nZmFrZSBoYW5kbGUsIG5vIGtleQ==\n-----END OPENSSH PRIVATE KEY-----\n"; // gitleaks:allow (test dummy, not a key)

/// Writes a program in the place of `ssh-keygen` that records its
/// arguments, one per line, and then does `body` (with `$out` the file
/// after `-f`).
fn fake_keygen(directory: &Path, body: &str) -> PathBuf {
    let program = directory.join("ssh-keygen");
    let log = directory.join("arguments");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nout=\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = -f ]; then out=$2; fi\n  shift\ndone\n{body}\n",
        log.display()
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    program
}

/// A program that writes the made-up handle and this public key line.
fn keygen_writing(directory: &Path, public_line: &str) -> PathBuf {
    fake_keygen(
        directory,
        &format!(
            "printf '%s' '{FAKE_HANDLE}' > \"$out\"\nprintf '%s\\n' '{public_line}' > \"$out.pub\"\nexit 0"
        ),
    )
}

fn arguments(directory: &Path) -> Vec<String> {
    std::fs::read_to_string(directory.join("arguments"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn runtime(place: &Path) -> RuntimeDir {
    RuntimeDir::open(&place.join("run").join("mimir-rs").join("ssh-keys")).unwrap()
}

fn is_empty(directory: &Path) -> bool {
    std::fs::read_dir(directory).unwrap().next().is_none()
}

/// Runs the creation, again if the program was still busy being written
/// (another thread of the tests may have started a program meanwhile).
fn create_hardware(
    keys: &KeyStore<'_>,
    name: &str,
    verify_required: bool,
    program: &Path,
    runtime: &RuntimeDir,
    vault: &dyn SecretSource,
) -> Result<mimir_core::store::Entry<KeyEntry>, KeyError> {
    for _ in 0..20 {
        match keys.create_hardware_key(name, verify_required, program, runtime, vault) {
            Err(KeyError::Io(kind)) if kind.contains("Busy") => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            other => return other,
        }
    }
    panic!("the stand-in for ssh-keygen stayed busy");
}

#[test]
fn a_key_on_a_hardware_key_keeps_its_handle_in_the_vault_and_its_public_key_in_an_entry() {
    let place = tempfile::tempdir().unwrap();
    let (_data, store) = store();
    let keys = KeyStore::new(&store);
    let vault = Memory::default();
    let runtime = runtime(place.path());
    let public_line = line(SK_ED25519, &sk_blob([4; 32], b"ssh:"), "mimir-Pi-5");
    let program = keygen_writing(place.path(), &public_line);
    let made = create_hardware(&keys, "Pi 5", true, &program, &runtime, &vault).unwrap();
    let key = made.value.clone().unwrap();
    assert_eq!(
        key.kind,
        KeyKind::HardwareKey {
            verify_required: true
        }
    );
    assert_eq!(key.public_key, public_line);
    assert_eq!(
        vault.holds(&handle_secret_id(&made.id).unwrap()).unwrap(),
        FAKE_HANDLE.as_bytes()
    );
    assert!(vault.holds(&seed_secret_id(&made.id).unwrap()).is_none());
    // Not resident, PIN on every use, Mimir's comment, no passphrase, into
    // a fresh directory below the runtime directory.
    let given = arguments(place.path());
    let file = PathBuf::from(given.last().unwrap());
    assert_eq!(file.parent().unwrap().parent().unwrap(), runtime.path());
    assert_eq!(
        given,
        [
            "-t",
            "ed25519-sk",
            "-O",
            "verify-required",
            "-C",
            "mimir-Pi-5",
            "-N",
            "",
            "-f",
            file.to_str().unwrap(),
        ]
    );
    assert!(!given.iter().any(|argument| argument.contains("resident")));
    assert!(!given
        .iter()
        .any(|argument| argument.starts_with("application")));
    // What ssh-keygen wrote is gone at once.
    assert!(is_empty(runtime.path()));
    assert_eq!(keys.list().unwrap().len(), 1);
}

#[test]
fn without_pin_on_every_use_the_option_is_not_given() {
    let place = tempfile::tempdir().unwrap();
    let (_data, store) = store();
    let keys = KeyStore::new(&store);
    let vault = Memory::default();
    let runtime = runtime(place.path());
    let program = keygen_writing(
        place.path(),
        &line(SK_ED25519, &sk_blob([4; 32], b"ssh:"), "mimir-Pi"),
    );
    let made = create_hardware(&keys, "Pi", false, &program, &runtime, &vault).unwrap();
    assert_eq!(
        made.value.unwrap().kind,
        KeyKind::HardwareKey {
            verify_required: false
        }
    );
    assert!(!arguments(place.path()).contains(&"-O".to_owned()));
}

#[test]
fn a_hardware_key_that_refuses_pin_on_every_use_is_said_and_nothing_is_kept() {
    let place = tempfile::tempdir().unwrap();
    let (_data, store) = store();
    let keys = KeyStore::new(&store);
    let vault = Memory::default();
    let runtime = runtime(place.path());
    let program = fake_keygen(
        place.path(),
        "echo 'Key enrollment failed: requested feature not supported' >&2\nexit 1",
    );
    assert!(matches!(
        create_hardware(&keys, "Pi", true, &program, &runtime, &vault),
        Err(KeyError::VerifyRequiredUnsupported)
    ));
    assert!(is_empty(runtime.path()));
    assert_eq!(vault.count(), 0);
    assert!(keys.list().unwrap().is_empty());
    // Any other failure is just a failure.
    let other = fake_keygen(
        place.path(),
        "echo 'Key enrollment failed: device not found' >&2\nexit 1",
    );
    assert!(matches!(
        create_hardware(&keys, "Pi", true, &other, &runtime, &vault),
        Err(KeyError::KeygenFailed)
    ));
    assert!(matches!(
        keygen_failure(false, b"requested feature not supported"),
        KeyError::KeygenFailed
    ));
}

#[test]
fn what_ssh_keygen_leaves_is_checked_before_anything_is_kept() {
    let place = tempfile::tempdir().unwrap();
    let (_data, store) = store();
    let keys = KeyStore::new(&store);
    let vault = Memory::default();
    let runtime = runtime(place.path());
    let wrong = [
        // A plain key instead of one on the hardware key.
        line("ssh-ed25519", &ed25519_blob([4; 32]), "mimir-Pi"),
        // Another comment than Mimir's.
        line(SK_ED25519, &sk_blob([4; 32], b"ssh:"), "someone-else"),
    ];
    for public_line in wrong {
        let program = keygen_writing(place.path(), &public_line);
        assert!(matches!(
            create_hardware(&keys, "Pi", true, &program, &runtime, &vault),
            Err(KeyError::KeygenOutput)
        ));
    }
    // No handle file at all.
    let program = fake_keygen(
        place.path(),
        &format!(
            "printf '%s\\n' '{}' > \"$out.pub\"\nexit 0",
            line(SK_ED25519, &sk_blob([4; 32], b"ssh:"), "mimir-Pi")
        ),
    );
    assert!(matches!(
        create_hardware(&keys, "Pi", true, &program, &runtime, &vault),
        Err(KeyError::KeygenOutput)
    ));
    assert!(is_empty(runtime.path()));
    assert_eq!(vault.count(), 0);
    assert!(keys.list().unwrap().is_empty());
}

#[test]
fn a_run_in_a_pane_is_prepared_and_finished_the_same_way() {
    let place = tempfile::tempdir().unwrap();
    let (_data, store) = store();
    let keys = KeyStore::new(&store);
    let vault = Memory::default();
    let runtime = runtime(place.path());
    let keygen = HardwareKeygen::prepare(&runtime, "Pi", true).unwrap();
    let directory = keygen.key_file().parent().unwrap().to_owned();
    assert_eq!(std::fs::metadata(&directory).unwrap().mode() & 0o777, 0o700);
    // What the run in the pane would have written.
    std::fs::write(keygen.key_file(), FAKE_HANDLE).unwrap();
    std::fs::write(
        directory.join("id_ed25519_sk.pub"),
        format!(
            "{}\n",
            line(SK_ED25519, &sk_blob([4; 32], b"ssh:"), "mimir-Pi")
        ),
    )
    .unwrap();
    keygen.finish(&keys, &vault).unwrap();
    assert!(!directory.exists());
    // Dropped without finishing, the directory goes as well.
    let unfinished = HardwareKeygen::prepare(&runtime, "Pi", true).unwrap();
    let directory = unfinished.key_file().parent().unwrap().to_owned();
    drop(unfinished);
    assert!(!directory.exists());
}

// The runtime directory and the handle of a login.

#[test]
fn the_runtime_directory_is_private_and_leftovers_go() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("run").join("mimir-rs").join("ssh-keys");
    let runtime = RuntimeDir::open(&path).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o700);
    // Open to others, it is closed to them.
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    RuntimeDir::open(&path).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o700);
    // What a run that ended badly left is removed.
    std::fs::create_dir(path.join("0123")).unwrap();
    std::fs::write(path.join("0123").join("id_ed25519_sk"), b"x").unwrap();
    std::fs::write(path.join("stray"), b"x").unwrap();
    assert_eq!(runtime.clear_leftovers().unwrap(), 2);
    assert!(is_empty(&path));
    // Fresh directories are private and differ.
    let one = runtime.fresh().unwrap();
    let two = runtime.fresh().unwrap();
    assert_ne!(one.path(), two.path());
    assert_eq!(std::fs::metadata(one.path()).unwrap().mode() & 0o777, 0o700);
    drop(one);
    drop(two);
    assert!(is_empty(&path));
}

/// Finding M11: a second Mimir that starts must not take the files of a
/// login of the first one for left behind.
#[test]
fn a_second_run_removes_nothing_while_the_first_one_uses_the_directory() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("run").join("ssh-keys");
    std::fs::create_dir_all(path.join("0123")).unwrap();

    let first = RuntimeDir::for_run(&path).unwrap();
    assert!(is_empty(&path), "what an earlier run left goes");
    let login = first.fresh().unwrap();
    std::fs::write(login.path().join("id_ed25519_sk"), b"x").unwrap();

    let second = RuntimeDir::for_run(&path).unwrap();
    assert!(login.path().join("id_ed25519_sk").exists());
    assert_eq!(second.clear_leftovers().unwrap(), 0);
    let other_login = second.fresh().unwrap();

    // The first run ends, by a crash: nothing of it is removed. The second
    // one goes on, and a third that starts beside it leaves both alone.
    std::mem::forget(login);
    drop(first);
    let third = RuntimeDir::for_run(&path).unwrap();
    assert!(other_login.path().exists());

    // Once nobody uses the directory, what is left there goes.
    drop((second, third));
    std::mem::forget(other_login);
    let _next = RuntimeDir::for_run(&path).unwrap();
    assert!(is_empty(&path));
}

#[test]
fn a_path_ssh_would_change_is_refused() {
    let place = tempfile::tempdir().unwrap();
    for bad in ["with space", "per%cent", "dollar$x", "tilde~"] {
        let path = place.path().join(bad);
        assert!(!is_safe_for_ssh(&path));
        assert!(matches!(RuntimeDir::open(&path), Err(KeyError::UnsafePath)));
    }
    assert!(!is_safe_for_ssh(Path::new("relative/path")));
    assert!(is_safe_for_ssh(Path::new(
        "/run/user/1000/mimir-rs/ssh-keys/ab_c-1.d"
    )));
    // A link in the place of the directory is not taken.
    let target = place.path().join("elsewhere");
    std::fs::create_dir(&target).unwrap();
    let link = place.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(matches!(RuntimeDir::open(&link), Err(KeyError::NotPrivate)));
}

#[test]
fn the_runtime_directory_is_found_below_xdg_runtime_dir() {
    let found =
        runtime_path(|name| (name == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_owned()));
    assert_eq!(
        found,
        Some(PathBuf::from("/run/user/1000/mimir-rs/ssh-keys"))
    );
    assert_eq!(runtime_path(|_| Some("relative".to_owned())), None);
    assert_eq!(runtime_path(|_| None), None);
}

#[test]
fn the_handle_of_a_login_is_a_private_file_that_goes() {
    let place = tempfile::tempdir().unwrap();
    let runtime = runtime(place.path());
    let handle =
        HandleFile::write(&runtime, &Secret::new(FAKE_HANDLE.as_bytes().to_vec())).unwrap();
    let file = handle.path().to_owned();
    let directory = handle.directory().to_owned();
    assert_eq!(std::fs::read(&file).unwrap(), FAKE_HANDLE.as_bytes());
    assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(&directory).unwrap().mode() & 0o777, 0o700);
    assert_eq!(directory.parent().unwrap(), runtime.path());
    assert_eq!(
        handle.ssh_arguments(),
        [
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "IdentityAgent=none",
            "-i",
            file.to_str().unwrap(),
            // This key alone (docs/SPEC.md, "Nur der gewählte Schlüssel").
            "-o",
            "PreferredAuthentications=publickey",
            "-o",
            "PasswordAuthentication=no",
            "-o",
            "KbdInteractiveAuthentication=no",
            "-o",
            "PKCS11Provider=none",
        ]
        .map(std::ffi::OsString::from)
    );
    handle.remove();
    assert!(!file.exists());
    assert!(!directory.exists());
    // Only a handle goes into such a file.
    assert!(matches!(
        HandleFile::write(&runtime, &Secret::new(b"anything else".to_vec())),
        Err(KeyError::Damaged)
    ));
    assert!(is_empty(runtime.path()));
}

/// The review of 25 December 2026: in a login without a runtime directory of
/// the system Mimir's lies below `/tmp`, often a disk. No handle is written
/// there, neither for a login nor by `ssh-keygen`; a key of the vault, of
/// which only the public part lies there, works.
///
/// Fails if `HandleFile::write` or `HardwareKeygen::prepare` takes
/// `RuntimeDir::fresh` for `RuntimeDir::fresh_for_handle`.
#[test]
fn no_handle_is_written_below_the_fallback_directory() {
    let base = tempfile::tempdir().unwrap();
    let user = std::fs::metadata(base.path()).unwrap().uid();
    let fallback = base.path().join(format!("mimir-rs-{user}"));
    let path = fallback.join("mimir-rs").join("ssh-keys");
    let runtime = RuntimeDir::open_with(&path, base.path()).unwrap();
    let handle = Secret::new(FAKE_HANDLE.as_bytes().to_vec());
    assert!(matches!(
        HandleFile::write(&runtime, &handle),
        Err(KeyError::HandleOnDisk)
    ));
    assert!(matches!(
        HardwareKeygen::prepare(&runtime, "stick", true),
        Err(KeyError::HandleOnDisk)
    ));
    assert!(is_empty(runtime.path()), "nothing was made");
    assert!(runtime.fresh().is_ok());
    // A directory beside it is none, also with a name that begins so.
    let beside = base.path().join(format!("mimir-rs-{user}0")).join("keys");
    let runtime = RuntimeDir::open_with(&beside, base.path()).unwrap();
    assert!(HandleFile::write(&runtime, &handle).is_ok());
}

// Agent forwarding in the user's configuration.

#[test]
fn only_forwardagent_no_counts_as_no_forwarding() {
    assert!(!config_forwards_agent(
        "user me\nforwardagent no\nport 22\n"
    ));
    assert!(config_forwards_agent("user me\nforwardagent yes\n"));
    assert!(config_forwards_agent(
        "forwardagent /run/user/1000/other.sock\n"
    ));
    assert!(config_forwards_agent("forwardagent $SSH_AUTH_SOCK\n"));
    // Nothing said, or said twice: not known, so not taken as no.
    assert!(config_forwards_agent("user me\nport 22\n"));
    assert!(config_forwards_agent(""));
    assert!(config_forwards_agent("forwardagent no\nforwardagent yes\n"));
}
