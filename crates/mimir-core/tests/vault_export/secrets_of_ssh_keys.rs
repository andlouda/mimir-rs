//! Secrets of SSH keys do not leave in an export.

use super::*;

// What leaves the vault in an export (`docs/SPEC.md`, "Export und
// Import"): the secrets of SSH profiles, never the secret part of one of
// Mimir's SSH keys ("Kein Export des geheimen Schlüssels").

/// Hex of bytes, as an export file writes them.
fn bytes_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// An export file as an older build wrote it, which exported everything the
/// vault kept: the secrets in `entries` sealed under `passphrase` exactly
/// as the format says, whatever their names.
fn older_export(file: &Path, passphrase: &str, entries: &[(&str, &[u8])]) {
    use argon2::{Algorithm, Argon2, Params, Version};
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};

    let (memory_kib, passes, lanes) = (64 * 1024_u32, 3_u32, 1_u32);
    let salt = [0x5a_u8; 32];
    let nonce = [0x3c_u8; 24];
    let mut plain = Vec::new();
    plain.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_be_bytes());
    for (name, value) in entries {
        plain.extend_from_slice(&u16::try_from(name.len()).unwrap().to_be_bytes());
        plain.extend_from_slice(name.as_bytes());
        plain.extend_from_slice(&u32::try_from(value.len()).unwrap().to_be_bytes());
        plain.extend_from_slice(value);
    }
    let params = Params::new(memory_kib, passes, lanes, Some(32)).unwrap();
    let mut key = [0_u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase.as_bytes(), &salt, &mut key)
        .unwrap();
    let salt_hex = bytes_hex(&salt);
    let bound = format!(
        "mimir vault export 1\0{EXPORT_MAGIC}\0{format}\0argon2id\0{memory_kib}\0{passes}\0{lanes}\0{salt_hex}",
        format = 1
    );
    let sealed = XChaCha20Poly1305::new(&Key::from(key))
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &plain,
                aad: bound.as_bytes(),
            },
        )
        .unwrap();
    let written = serde_json::json!({
        "magic": EXPORT_MAGIC,
        "format": 1,
        "key_from": "argon2id",
        "memory_kib": memory_kib,
        "passes": passes,
        "lanes": lanes,
        "salt": salt_hex,
        "nonce": bytes_hex(&nonce),
        "sealed": bytes_hex(&sealed),
    });
    std::fs::write(file, written.to_string()).unwrap();
}

/// The id of an entry of the store a key of Mimir's could have.
const KEY_ID: &str = "e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5"; // gitleaks:allow (test dummy, not a key)
/// What stands for the seed and the handle of a key in these tests.
const SEED: &[u8] = b"made-up-seed-of-thirty-two-bytes"; // gitleaks:allow (test dummy, not a key)
const HANDLE: &[u8] = b"made-up-handle-of-a-hardware-key"; // gitleaks:allow (test dummy, not a key)

#[test]
fn only_the_secrets_of_profiles_may_leave_the_vault_in_an_export() {
    let seed = seed_secret_id(KEY_ID).unwrap();
    let handle = handle_secret_id(KEY_ID).unwrap();
    assert!(may_leave_in_export(&id(ALPHA)));
    assert!(may_leave_in_export(&id(CHARLIE)));
    for never in [
        seed.as_str(),
        handle.as_str(),
        // Not under a name the core gives a secret of a profile.
        "ssh/alpha/login",
        "ssh/a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1/password",
        "ssh/a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1/login/more",
        "ssh-key/a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1/login",
        "something-else",
    ] {
        assert!(!may_leave_in_export(&id(never)), "{never:?}");
    }
}

#[test]
fn an_export_after_making_ssh_keys_holds_only_the_secrets_of_profiles() {
    let root = tempfile::tempdir().unwrap();
    let (vault, exports) = with_three(root.path());
    // A key in the vault, made as the core makes it, and the handle of a
    // key on a hardware key, kept where the core keeps it.
    let store = Store::open(&root.path().join("data")).unwrap();
    let made = KeyStore::new(&store)
        .create_vault_key("Desk", &vault)
        .unwrap();
    let made_seed = seed_secret_id(&made.id).unwrap();
    assert!(vault.get(&made_seed).unwrap().is_some());
    vault
        .put(
            &handle_secret_id(KEY_ID).unwrap(),
            &Secret::new(HANDLE.to_vec()),
        )
        .unwrap();

    let file = exports.join("backup.mimir-export");
    assert_eq!(vault.export_to(&file, &secret(PASSPHRASE)), Ok(3));
    let opened = read_export(&file, &secret(PASSPHRASE)).unwrap();
    assert_eq!(opened.ids(), [id(ALPHA), id(BRAVO), id(CHARLIE)]);
    assert!(opened
        .ids()
        .iter()
        .all(|name| !name.as_str().starts_with("ssh-key/")));
    // The key stays in the vault as it was.
    assert!(vault.get(&made_seed).unwrap().is_some());
}

#[test]
fn an_export_of_an_older_build_with_a_key_of_mimir_in_it_plants_nothing_under_that_name() {
    let root = tempfile::tempdir().unwrap();
    let exports = root.path().join("exports");
    std::fs::create_dir(&exports).unwrap();
    let file = exports.join("older.mimir-export");
    let seed = seed_secret_id(KEY_ID).unwrap();
    let handle = handle_secret_id(KEY_ID).unwrap();
    older_export(
        &file,
        PASSPHRASE,
        &[
            (ALPHA, FIRST.as_bytes()),
            (seed.as_str(), SEED),
            (handle.as_str(), HANDLE),
        ],
    );

    // Opened, it shows only what may come in.
    let opened = read_export(&file, &secret(PASSPHRASE)).unwrap();
    assert_eq!(opened.ids(), [id(ALPHA)]);
    assert_eq!(opened.len(), 1);

    let vault = set_up(&root.path().join("vault"), MASTER);
    assert_eq!(
        vault.plan_import(&opened),
        Ok(ImportPlan {
            new: vec![id(ALPHA)],
            same: vec![],
            conflicts: vec![],
        })
    );
    // Asked to replace them, too: nothing comes in under those names.
    assert_eq!(
        vault.import(&opened, &[seed.clone(), handle.clone()]),
        Ok(Imported {
            added: 1,
            replaced: 0,
            kept: 0,
            same: 0,
        })
    );
    assert_eq!(vault.kept(), Ok(vec![id(ALPHA)]));
    assert!(vault.get(&seed).unwrap().is_none());
    assert!(vault.get(&handle).unwrap().is_none());
}

#[tokio::test]
async fn the_core_exports_and_counts_no_secret_of_an_ssh_key_and_imports_none() {
    let places = places();
    let core = start(&places, true);
    let set_up_here = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up_here).await, Response::Done);
    let vault = Vault::open(&places.vault);
    vault.unlock(&secret(MASTER)).unwrap();
    vault.put(&id(ALPHA), &secret(FIRST)).unwrap();
    vault
        .put(
            &seed_secret_id(KEY_ID).unwrap(),
            &Secret::new(SEED.to_vec()),
        )
        .unwrap();
    vault
        .put(
            &handle_secret_id(KEY_ID).unwrap(),
            &Secret::new(HANDLE.to_vec()),
        )
        .unwrap();

    // What the page counts before the export is what goes.
    let Response::Vault { kept, .. } = ask(&core, Request::Vault {}).await else {
        panic!("no state of the vault");
    };
    assert_eq!(kept.len(), 1);
    let file = places.exports.join("backup.mimir-export");
    assert_eq!(
        ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await,
        Response::VaultExported { secrets: 1 }
    );
    assert_eq!(
        read_export(&file, &secret(PASSPHRASE)).map(|opened| opened.ids()),
        Ok(vec![id(ALPHA)])
    );

    // An export of an older build with a key in it: the core shows and
    // imports only the secret of the profile.
    let older = places.exports.join("older.mimir-export");
    let other_key = "f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6"; // gitleaks:allow (test dummy, not a key)
    let other_seed = seed_secret_id(other_key).unwrap();
    older_export(
        &older,
        PASSPHRASE,
        &[(DELTA, FOURTH.as_bytes()), (other_seed.as_str(), SEED)],
    );
    let path = older.to_str().unwrap().to_owned();
    assert_eq!(
        ask(
            &core,
            Request::ReadVaultExport {
                file: path.clone(),
                passphrase: text(PASSPHRASE),
            }
        )
        .await,
        Response::VaultExportHolds {
            new: vec![DELTA.to_owned()],
            same: vec![],
            conflicts: vec![],
        }
    );
    assert_eq!(
        ask(
            &core,
            Request::ImportVault {
                file: path,
                passphrase: text(PASSPHRASE),
                replace: vec![other_seed.as_str().to_owned()],
            }
        )
        .await,
        Response::VaultImported {
            added: 1,
            replaced: 0,
            kept: 0,
            same: 0,
        }
    );
    assert!(vault.get(&other_seed).unwrap().is_none());
    core.stop().await;
}
