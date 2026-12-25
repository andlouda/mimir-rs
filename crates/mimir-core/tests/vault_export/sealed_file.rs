//! The export file and its import, at the vault.

use super::*;

#[test]
fn an_export_is_sealed_under_its_own_passphrase_and_nothing_of_a_secret_stands_in_clear() {
    let root = tempfile::tempdir().unwrap();
    let (vault, exports) = with_three(root.path());
    let file = exports.join("backup.mimir-export");

    assert_eq!(vault.export_to(&file, &secret(PASSPHRASE)), Ok(3));

    // One file, for its owner alone.
    assert_eq!(std::fs::read_dir(&exports).unwrap().count(), 1);
    assert_eq!(mode(&file), 0o600);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("mimir-vault-export"), "{text}");
    // No value, no name of a secret and no passphrase, in clear or as hex.
    for clear in [
        FIRST,
        SECOND,
        THIRD,
        PASSPHRASE,
        MASTER,
        "ssh/",
        ALPHA_PROFILE,
        "login",
    ] {
        assert!(!text.contains(clear), "{clear:?} stands in the export");
        assert!(
            !text.contains(&hex(clear)),
            "{clear:?} stands in the export as hex"
        );
    }

    // The passphrase opens it, and nothing else: not the master password.
    assert_eq!(
        read_export(&file, &secret(WRONG_PASSPHRASE)).map(|opened| opened.ids()),
        Err(SecretError::Wrong)
    );
    assert_eq!(
        read_export(&file, &secret(MASTER)).map(|opened| opened.ids()),
        Err(SecretError::Wrong)
    );
    let opened = read_export(&file, &secret(PASSPHRASE)).unwrap();
    assert_eq!(opened.ids(), [id(ALPHA), id(BRAVO), id(CHARLIE)]);
    // What is opened shows its names when it is printed, and no value.
    let printed = format!("{opened:?}");
    for value in [FIRST, SECOND, THIRD] {
        assert!(!printed.contains(value), "{printed}");
    }
}

#[test]
fn an_export_is_refused_where_it_could_be_lost_or_read_and_never_written_over_a_file() {
    let root = tempfile::tempdir().unwrap();
    let (vault, exports) = with_three(root.path());

    // Something at the path stays as it was.
    let there = exports.join("there");
    std::fs::write(&there, "the user's own file").unwrap();
    assert_eq!(
        vault.export_to(&there, &secret(PASSPHRASE)),
        Err(SecretError::FileThere)
    );
    assert_eq!(
        std::fs::read_to_string(&there).unwrap(),
        "the user's own file"
    );

    // No relative path, no place in a directory anybody may write to, none
    // inside the vault.
    let open_to_all = root.path().join("open-to-all");
    std::fs::create_dir(&open_to_all).unwrap();
    std::fs::set_permissions(&open_to_all, std::fs::Permissions::from_mode(0o777)).unwrap();
    for place in [
        PathBuf::from("backup.mimir-export"),
        open_to_all.join("backup.mimir-export"),
        root.path().join("vault").join("backup.mimir-export"),
        root.path().join("vault/secrets/backup.mimir-export"),
        root.path().join("nowhere/backup.mimir-export"),
    ] {
        assert_eq!(
            vault.export_to(&place, &secret(PASSPHRASE)),
            Err(SecretError::NoPlace),
            "{place:?}"
        );
        assert!(!place.exists(), "{place:?}");
    }

    // A passphrase shorter than a master password may be.
    let file = exports.join("backup.mimir-export");
    assert_eq!(
        vault.export_to(&file, &secret("short")),
        Err(SecretError::WeakPassphrase)
    );
    // A locked vault exports nothing.
    vault.lock();
    assert_eq!(
        vault.export_to(&file, &secret(PASSPHRASE)),
        Err(SecretError::Locked)
    );
    assert!(!file.exists());
    assert_eq!(std::fs::read_dir(&exports).unwrap().count(), 1);
}

#[test]
fn an_export_that_was_changed_or_asks_for_less_work_does_not_open() {
    let root = tempfile::tempdir().unwrap();
    let (vault, exports) = with_three(root.path());
    let file = exports.join("backup.mimir-export");
    vault.export_to(&file, &secret(PASSPHRASE)).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    let written: serde_json::Value = serde_json::from_str(&text).unwrap();

    let changed = |key: &str, to: serde_json::Value| {
        let mut copy = written.clone();
        copy[key] = to;
        let place = exports.join(format!("changed-{key}"));
        std::fs::write(&place, copy.to_string()).unwrap();
        read_export(&place, &secret(PASSPHRASE)).map(|opened| opened.ids())
    };
    // Less work than the vault asks for makes guessing cheap.
    assert_eq!(
        changed("memory_kib", serde_json::json!(8)),
        Err(SecretError::Damaged)
    );
    assert_eq!(
        changed("passes", serde_json::json!(1)),
        Err(SecretError::Damaged)
    );
    assert_eq!(
        changed("format", serde_json::json!(2)),
        Err(SecretError::Damaged)
    );
    assert_eq!(
        changed("magic", serde_json::json!("something-else")),
        Err(SecretError::Damaged)
    );
    // More work than it asks for is bound to the sealed part: the same
    // file with another number opens nothing.
    assert_eq!(
        changed("passes", serde_json::json!(4)),
        Err(SecretError::Wrong)
    );
    // A salt or a sealed byte changed: nothing opens.
    let salt = written["salt"].as_str().unwrap();
    let other_salt = format!(
        "{}{}",
        if salt.starts_with('0') { "1" } else { "0" },
        &salt[1..]
    );
    assert_eq!(
        changed("salt", serde_json::json!(other_salt)),
        Err(SecretError::Wrong)
    );
    let sealed = written["sealed"].as_str().unwrap();
    let last = sealed.len() - 1;
    let flipped = format!(
        "{}{}",
        &sealed[..last],
        if sealed.ends_with('0') { "1" } else { "0" }
    );
    assert_eq!(
        changed("sealed", serde_json::json!(flipped)),
        Err(SecretError::Wrong)
    );
    // A field nobody wrote.
    assert_eq!(
        changed("names", serde_json::json!(["ssh/alpha/login"])),
        Err(SecretError::Damaged)
    );
}

#[test]
fn an_import_adds_what_is_new_and_replaces_a_conflict_only_where_it_was_chosen() {
    let root = tempfile::tempdir().unwrap();
    let (vault, exports) = with_three(root.path());
    let file = exports.join("backup.mimir-export");
    vault.export_to(&file, &secret(PASSPHRASE)).unwrap();

    // Another vault: one secret the same, one of another value, one of
    // its own, and one missing.
    let other = set_up(&root.path().join("other"), OTHER_MASTER);
    other.put(&id(BRAVO), &secret(SECOND)).unwrap();
    other.put(&id(CHARLIE), &secret(CHANGED)).unwrap();
    other.put(&id(DELTA), &secret(FOURTH)).unwrap();
    let opened = read_export(&file, &secret(PASSPHRASE)).unwrap();

    // Looking changes nothing.
    assert_eq!(
        other.plan_import(&opened),
        Ok(ImportPlan {
            new: vec![id(ALPHA)],
            same: vec![id(BRAVO)],
            conflicts: vec![id(CHARLIE)],
        })
    );
    assert_eq!(value(&other, ALPHA), None);

    // Nothing chosen: the conflict keeps the vault's value.
    assert_eq!(
        other.import(&opened, &[]),
        Ok(Imported {
            added: 1,
            replaced: 0,
            kept: 1,
            same: 1,
        })
    );
    assert_eq!(value(&other, ALPHA).as_deref(), Some(FIRST));
    assert_eq!(value(&other, CHARLIE).as_deref(), Some(CHANGED));
    assert_eq!(value(&other, DELTA).as_deref(), Some(FOURTH));

    // A name that is no conflict replaces nothing; the chosen one does.
    assert_eq!(
        other.import(&opened, &[id(DELTA), id(CHARLIE)]),
        Ok(Imported {
            added: 0,
            replaced: 1,
            kept: 0,
            same: 2,
        })
    );
    assert_eq!(value(&other, CHARLIE).as_deref(), Some(THIRD));
    assert_eq!(value(&other, DELTA).as_deref(), Some(FOURTH));

    // Into a locked vault nothing goes.
    other.lock();
    assert_eq!(other.plan_import(&opened), Err(SecretError::Locked));
    assert_eq!(other.import(&opened, &[]), Err(SecretError::Locked));
}
