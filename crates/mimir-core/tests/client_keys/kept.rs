//! Where the clients are kept: only an entry with its seal, or without a
//! vault with the note of the user's click, lets anybody in.

use mimir_core::client_keys::ClientValue;
use serde_json::json;

use super::*;

/// The id of an entry somebody else put there.
const PLANTED: &str = "bb11bb11bb11bb11bb11bb11bb11bb11";

/// Fails if an entry nobody sealed, one that was changed, or an older one of
/// before a lowering lets anybody in.
#[test]
fn only_an_entry_with_its_seal_lets_anybody_in() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Run);
    let key = made.key.for_hello();
    let sealed = setup.on_disk(&made.id);

    let planted = ClientKey::make().unwrap();
    let value = ClientValue::new("laptop two".to_owned(), &planted, Level::Run, 1);
    setup.store.put(CLIENT_KIND, PLANTED, &value).unwrap();
    let answer = setup.hello(1, Some(&planted.for_hello()));
    assert_eq!(refused(&answer), Some(RefusalCode::Key));
    let listed = setup.gate.ai_clients();
    assert_eq!(listed.len(), 2, "shown, so that it can be removed");
    assert!(!listed.iter().any(|one| one.id == PLANTED && one.counts));
    assert!(setup.gate.remove_client(PLANTED));

    let lowered = UserChange::ClientLevel {
        client: made.id.clone(),
        highest: Level::Read,
    };
    assert!(setup.does(lowered));
    assert!(setup.hello(2, Some(&key)).is_ok());
    setup.store.put(CLIENT_KIND, &made.id, &sealed).unwrap();
    assert_eq!(
        refused(&setup.hello(3, Some(&key))),
        Some(RefusalCode::Key)
    );
}

/// Fails if somebody is let in while the seals cannot be checked, or if what
/// the user takes away meanwhile waits for the vault.
#[tokio::test]
async fn while_the_vault_is_locked_nobody_new_is_let_in() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Navigate);
    let other = setup.makes("other", Level::Navigate);
    setup.enters(1, &made);
    setup.enters(2, &other);

    setup.place.lock();

    let key = made.key.for_hello();
    assert_eq!(
        refused(&setup.hello(3, Some(&key))),
        Some(RefusalCode::Locked)
    );
    assert_eq!(refused(&setup.hello(3, None)), Some(RefusalCode::Locked));
    assert!(setup
        .gate
        .make_client_unticketed("new", Level::Read)
        .is_none());
    // Who was let in stays, with what it had.
    let minimize = || Tool::MinimizePane { pane: 1 };
    assert_eq!(setup.code_of(1, minimize()).await, None);
    // A higher level in the file is nobody's word.
    let mut higher = setup.on_disk(&made.id);
    higher["highest"] = json!(4);
    setup.store.put(CLIENT_KIND, &made.id, &higher).unwrap();
    let close = Tool::ClosePane { pane: 1 };
    assert_eq!(setup.code_of(1, close).await, Some(RefusalCode::Level));
    // The user takes away: at once.
    assert!(setup.does(UserChange::ClientLevel {
        client: other.id.clone(),
        highest: Level::Read,
    }));
    assert_eq!(
        setup.code_of(2, minimize()).await,
        Some(RefusalCode::Level)
    );
    setup.gate.remove_client(&made.id);
    assert_eq!(
        setup.code_of(1, minimize()).await,
        Some(RefusalCode::Key)
    );

    setup.place.unlock();
    setup.gate.settle_seals();
    assert_eq!(refused(&setup.hello(4, Some(&key))), Some(RefusalCode::Key));
    // The lowered one got its seal at the opening and counts.
    setup.enters(5, &other);
    assert_eq!(
        setup.code_of(5, minimize()).await,
        Some(RefusalCode::Level)
    );
}

/// A client outlives the run, a removal as well, and so does the lock: after
/// a start nobody is let in before the vault is open.
#[tokio::test]
async fn after_a_restart_the_same_clients_count() {
    for vault in [Vault::Open, Vault::None] {
        let mut setup = setup_with(vault);
        let (kept, gone) = (
            setup.makes("kept", Level::Read),
            setup.makes("gone", Level::Read),
        );
        assert!(setup.gate.remove_client(&gone.id));

        setup.restart();

        assert_eq!(setup.enters(1, &kept).name, "kept");
        let answer = setup.hello(2, Some(&gone.key.for_hello()));
        assert_eq!(refused(&answer), Some(RefusalCode::Key));
        // Nobody is on a connection of the last run.
        assert_eq!(
            setup.code_of(7, Tool::ListPanes {}).await,
            Some(RefusalCode::Key)
        );
        if vault == Vault::Open {
            setup.place.lock();
            setup.restart();
            let answer = setup.hello(3, Some(&kept.key.for_hello()));
            assert_eq!(refused(&answer), Some(RefusalCode::Locked));
        }
    }
}

/// Without a vault a client counts by the note of the user's click, and a
/// file somebody else wrote does not.
#[test]
fn without_a_vault_a_planted_entry_lets_nobody_in() {
    let mut setup = setup_with(Vault::None);
    let made = setup.makes("laptop", Level::Read);
    let planted = ClientKey::make().unwrap();
    let value = ClientValue::new("other".to_owned(), &planted, Level::Run, 1);
    setup.store.put(CLIENT_KIND, PLANTED, &value).unwrap();
    for start in 0..2 {
        setup.enters(1, &made);
        let answer = setup.hello(2, Some(&planted.for_hello()));
        assert_eq!(refused(&answer), Some(RefusalCode::Key), "{start}");
        setup.restart();
    }
}

/// Fails if the first start that takes over what there was before notes
/// takes a client over with it.
#[test]
fn a_client_is_never_taken_over_from_before() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let planted = ClientKey::make().unwrap();
    let value = ClientValue::new("other".to_owned(), &planted, Level::Run, 1);
    store.put(CLIENT_KIND, PLANTED, &value).unwrap();
    let seals = Seals::new(MemorySeals::not_set_up());
    seals.load_held(&store, false);
    let elsewhere = tempfile::tempdir().unwrap();
    assert_eq!(seals.take_over_once(&store, &elsewhere.path().join("marker")), 0);
    let read = seals.reading().entry(&store, CLIENT_KIND, PLANTED);
    assert!(!read.unwrap().unwrap().counts());
}

/// Fails if the key, or anything of it but the digest, reaches the disk or
/// the log.
#[test]
fn the_key_is_kept_nowhere() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Read);
    setup.enters(1, &made);
    let secret = made.key.reveal().trim_start_matches("mimir_").to_owned();
    let digest = setup.on_disk(&made.id)["digest"].as_str().unwrap().to_owned();
    assert_ne!(digest, secret);
    let kept = setup.on_disk(&made.id).to_string();
    let logged = format!("{:?}", setup.entries());
    let listed = format!("{:?} {made:?}", setup.gate.ai_clients());
    for text in [&kept, &logged, &listed] {
        assert!(!text.contains(&secret));
    }
    for text in [&logged, &listed] {
        assert!(!text.contains(&digest));
    }
}
