//! Export and import through the core.

use super::*;

fn is_error(response: &Response, expected: ErrorCode) -> bool {
    matches!(response, Response::Error { code, .. } if *code == expected)
}

/// The tools of the entries the user caused in the log of hooks.
fn logged_by_user(places: &Places) -> Vec<String> {
    let log = AuditLog::open(&places.audit.join("hooks")).unwrap();
    log.recent(100)
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.role == "user")
        .inspect(|entry| {
            // An entry of the vault names nothing.
            assert_eq!(
                (entry.pane, &entry.profile, &entry.address),
                (None, &None, &None)
            );
        })
        .map(|entry| entry.tool)
        .collect()
}

/// The files that hold secrets of a vault in `directory`, as they are.
fn vault_files(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found: Vec<(PathBuf, Vec<u8>)> = std::fs::read_dir(directory.join("secrets"))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
    found.sort();
    found
}

#[tokio::test]
async fn the_core_exports_only_an_open_vault_with_a_proof_and_logs_it_first() {
    let places = places();
    let file = places.exports.join("backup.mimir-export");

    // Without the log of hooks nothing is exported: nothing happens that
    // the log does not know of.
    {
        let core = start(&places, false);
        let set_up = Request::SetUpVault {
            master: text(MASTER),
        };
        assert_eq!(ask(&core, set_up).await, Response::Done);
        let unlogged = ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await;
        assert!(is_error(&unlogged, ErrorCode::Unavailable), "{unlogged:?}");
        assert!(!file.exists());
        core.stop().await;
    }

    let core = start(&places, true);
    let vault = Vault::open(&places.vault);
    vault.unlock(&secret(MASTER)).unwrap();
    vault.put(&id(ALPHA), &secret(FIRST)).unwrap();
    vault.lock();

    // A locked vault: nothing.
    let locked = ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    let unlock = Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, unlock).await, Response::Done);

    // A wrong proof: nothing, though the vault is open.
    let wrong = ask(&core, export(by_master(OTHER_MASTER), &file, PASSPHRASE)).await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    // No place for it, or a passphrase that is too short: nothing.
    let open_to_all = places.root.join("open-to-all");
    std::fs::create_dir(&open_to_all).unwrap();
    std::fs::set_permissions(&open_to_all, std::fs::Permissions::from_mode(0o777)).unwrap();
    let nowhere = open_to_all.join("backup.mimir-export");
    let refused = ask(&core, export(by_master(MASTER), &nowhere, PASSPHRASE)).await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    let short = ask(&core, export(by_master(MASTER), &file, "short")).await;
    assert!(is_error(&short, ErrorCode::Invalid), "{short:?}");
    assert!(!file.exists() && !nowhere.exists());
    // Nothing was exported; the opening and the wrong master password are
    // logged (`docs/SPEC.md`, "Jede Handlung am Tresor steht im Protokoll").
    assert_eq!(
        logged_by_user(&places),
        ["vault_opened_master", "vault_master_wrong"]
    );

    let done = ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await;
    assert_eq!(done, Response::VaultExported { secrets: 1 });
    assert_eq!(mode(&file), 0o600);
    assert_eq!(
        logged_by_user(&places),
        [
            "vault_opened_master",
            "vault_master_wrong",
            "vault_exported"
        ]
    );

    // Never over a file, its own export either.
    let before = std::fs::read(&file).unwrap();
    let again = ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await;
    assert!(is_error(&again, ErrorCode::Invalid), "{again:?}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(
        logged_by_user(&places),
        [
            "vault_opened_master",
            "vault_master_wrong",
            "vault_exported"
        ]
    );
    core.stop().await;
}

/// Finding H2 of the review of `ea61f7d0`. The vault is open, and whoever can
/// write its files puts a head of their own in the place of the real one, whose
/// master password they know. Fails if the vault stays open under it: with the
/// real head back in its place, every password would be exported at the next
/// request. That the proof itself is none is in `src/core/proof_tests.rs`: here
/// the foreign head still lies there when the export begins, and is found then
/// as well.
#[tokio::test]
async fn a_proof_against_a_head_that_was_put_there_exports_nothing() {
    let places = places();
    let file = places.exports.join("backup.mimir-export");
    let vault = set_up(&places.vault, MASTER);
    vault.put(&id(ALPHA), &secret(FIRST)).unwrap();
    drop(vault);
    let core = start(&places, true);
    let unlock = || Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, unlock()).await, Response::Done);
    let head = places.vault.join("vault.json");
    let real = std::fs::read(&head).unwrap();
    let theirs = places.root.join("theirs");
    drop(set_up(&theirs, OTHER_MASTER));

    std::fs::copy(theirs.join("vault.json"), &head).unwrap();
    let foreign = ask(&core, export(by_master(OTHER_MASTER), &file, PASSPHRASE)).await;
    assert!(is_error(&foreign, ErrorCode::Locked), "{foreign:?}");
    std::fs::write(&head, &real).unwrap();
    // Not even with the right master password, before the vault is opened.
    let locked = ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    assert!(!file.exists());

    // Said once, and the vault opens again as it was.
    let said = || {
        let logged = logged_by_user(&places);
        assert!(!logged.iter().any(|word| word == "vault_exported"));
        let locks = logged.iter();
        locks
            .filter(|word| *word == "vault_locked_key_replaced")
            .count()
    };
    let patience = std::time::Instant::now() + PATIENCE;
    while said() == 0 {
        assert!(std::time::Instant::now() < patience, "it is never said");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(ask(&core, unlock()).await, Response::Done);
    assert_eq!(said(), 1);
    let done = ask(&core, export(by_master(MASTER), &file, PASSPHRASE)).await;
    assert_eq!(done, Response::VaultExported { secrets: 1 });
    core.stop().await;
}

#[tokio::test]
async fn the_core_shows_what_an_import_would_do_and_replaces_only_what_was_chosen() {
    let places = places();
    let file = places.exports.join("backup.mimir-export");
    // An export of another vault.
    {
        let from = set_up(&places.root.join("from"), OTHER_MASTER);
        from.put(&id(ALPHA), &secret(FIRST)).unwrap();
        from.put(&id(BRAVO), &secret(SECOND)).unwrap();
        from.put(&id(CHARLIE), &secret(THIRD)).unwrap();
        from.export_to(&file, &secret(PASSPHRASE)).unwrap();
    }
    let core = start(&places, true);
    let set_up_here = Request::SetUpVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, set_up_here).await, Response::Done);
    let vault = Vault::open(&places.vault);
    vault.unlock(&secret(MASTER)).unwrap();
    vault.put(&id(BRAVO), &secret(SECOND)).unwrap();
    vault.put(&id(CHARLIE), &secret(CHANGED)).unwrap();
    let path = file.to_str().unwrap().to_owned();
    let read = |passphrase: &str| Request::ReadVaultExport {
        file: path.clone(),
        passphrase: text(passphrase),
    };
    let import = |replace: &[&str]| Request::ImportVault {
        file: path.clone(),
        passphrase: text(PASSPHRASE),
        replace: replace.iter().map(|name| (*name).to_owned()).collect(),
    };

    let wrong = ask(&core, read(WRONG_PASSPHRASE)).await;
    assert!(is_error(&wrong, ErrorCode::WrongSecret), "{wrong:?}");
    let before = vault_files(&places.vault);
    assert_eq!(
        ask(&core, read(PASSPHRASE)).await,
        Response::VaultExportHolds {
            new: vec![ALPHA.to_owned()],
            same: vec![BRAVO.to_owned()],
            conflicts: vec![CHARLIE.to_owned()],
        }
    );
    // Looking wrote nothing, and nothing into the log.
    assert_eq!(vault_files(&places.vault), before);
    assert_eq!(logged_by_user(&places), ["vault_set_up"]);

    assert_eq!(
        ask(&core, import(&[])).await,
        Response::VaultImported {
            added: 1,
            replaced: 0,
            kept: 1,
            same: 1,
        }
    );
    assert_eq!(value(&vault, CHARLIE).as_deref(), Some(CHANGED));
    assert_eq!(value(&vault, ALPHA).as_deref(), Some(FIRST));
    assert_eq!(
        ask(&core, import(&[CHARLIE])).await,
        Response::VaultImported {
            added: 0,
            replaced: 1,
            kept: 0,
            same: 2,
        }
    );
    assert_eq!(value(&vault, CHARLIE).as_deref(), Some(THIRD));
    assert_eq!(
        logged_by_user(&places),
        ["vault_set_up", "vault_imported", "vault_imported"]
    );

    // Into a locked vault nothing is read or imported.
    let lock = Request::LockVault {};
    assert_eq!(ask(&core, lock).await, Response::Done);
    let locked = ask(&core, import(&[])).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    let locked = ask(&core, read(PASSPHRASE)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    assert_eq!(
        logged_by_user(&places),
        [
            "vault_set_up",
            "vault_imported",
            "vault_imported",
            "vault_locked_asked"
        ]
    );
    core.stop().await;
}
