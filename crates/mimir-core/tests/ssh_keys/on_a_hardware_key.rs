//! Keys on a hardware key, made by ssh-keygen.

use super::*;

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
