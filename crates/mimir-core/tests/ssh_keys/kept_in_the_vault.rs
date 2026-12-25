//! Keys made and kept in the vault.

use super::*;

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
