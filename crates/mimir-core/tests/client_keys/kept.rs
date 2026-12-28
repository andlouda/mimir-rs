//! Where the clients are kept: only an entry with its seal, or without a
//! vault with the note of the user's click, lets anybody in.

use std::os::unix::fs::PermissionsExt;

use mimir_core::client_keys::ClientValue;
use serde_json::json;

use super::*;

/// The id of an entry somebody else put there.
const PLANTED: &str = "bb11bb11bb11bb11bb11bb11bb11bb11";

/// Fails if an entry nobody sealed, one that was changed, or an older one of
/// before a lowering lets anybody in.
#[tokio::test]
async fn only_an_entry_with_its_seal_lets_anybody_in() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Run);
    let key = made.key.for_hello();
    let sealed = setup.on_disk(&made.id);

    let planted = ClientKey::make().unwrap();
    let value = ClientValue::new("laptop two".to_owned(), &planted, Level::Run, 1);
    setup.store.put(CLIENT_KIND, PLANTED, &value).unwrap();
    let answer = setup.hello(1, Some(&planted.for_hello())).await;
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
    assert!(setup.hello(2, Some(&key)).await.is_ok());
    setup.store.put(CLIENT_KIND, &made.id, &sealed).unwrap();
    assert_eq!(
        refused(&setup.hello(3, Some(&key)).await),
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
    setup.enters(1, &made).await;
    setup.enters(2, &other).await;

    setup.place.lock();

    let key = made.key.for_hello();
    assert_eq!(
        refused(&setup.hello(3, Some(&key)).await),
        Some(RefusalCode::Locked)
    );
    assert_eq!(
        refused(&setup.hello(3, None).await),
        Some(RefusalCode::Locked)
    );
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
    assert_eq!(setup.code_of(2, minimize()).await, Some(RefusalCode::Level));
    setup.gate.remove_client(&made.id);
    assert_eq!(setup.code_of(1, minimize()).await, Some(RefusalCode::Key));

    setup.place.unlock();
    setup.gate.settle_seals();
    assert_eq!(
        refused(&setup.hello(4, Some(&key)).await),
        Some(RefusalCode::Key)
    );
    // The lowered one got its seal at the opening and counts.
    setup.enters(5, &other).await;
    assert_eq!(setup.code_of(5, minimize()).await, Some(RefusalCode::Level));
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

        assert_eq!(setup.enters(1, &kept).await.name, "kept");
        let answer = setup.hello(2, Some(&gone.key.for_hello())).await;
        assert_eq!(refused(&answer), Some(RefusalCode::Key));
        // Nobody is on a connection of the last run.
        assert_eq!(
            setup.code_of(7, Tool::ListPanes {}).await,
            Some(RefusalCode::Key)
        );
        if vault == Vault::Open {
            setup.place.lock();
            setup.restart();
            let answer = setup.hello(3, Some(&kept.key.for_hello())).await;
            assert_eq!(refused(&answer), Some(RefusalCode::Locked));
        }
    }
}

/// Without a vault a client counts by the note of the user's click, and a
/// file somebody else wrote does not.
#[tokio::test]
async fn without_a_vault_a_planted_entry_lets_nobody_in() {
    let mut setup = setup_with(Vault::None);
    let made = setup.makes("laptop", Level::Read);
    let planted = ClientKey::make().unwrap();
    let value = ClientValue::new("other".to_owned(), &planted, Level::Run, 1);
    setup.store.put(CLIENT_KIND, PLANTED, &value).unwrap();
    for start in 0..2 {
        setup.enters(1, &made).await;
        let answer = setup.hello(2, Some(&planted.for_hello())).await;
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
    assert_eq!(
        seals.take_over_once(&store, &elsewhere.path().join("marker")),
        0
    );
    let read = seals.reading().entry(&store, CLIENT_KIND, PLANTED);
    assert!(!read.unwrap().unwrap().counts());
}

/// Fails if the key, or anything of it but the digest, reaches the disk or
/// the log.
#[tokio::test]
async fn the_key_is_kept_nowhere() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Read);
    setup.enters(1, &made).await;
    let secret = made.key.reveal().trim_start_matches("mimir_").to_owned();
    let digest = setup.on_disk(&made.id)["digest"]
        .as_str()
        .unwrap()
        .to_owned();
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

/// Finding M3: what is taken while the vault is locked outlasts the run, also
/// against somebody who puts the old files back before it opens. Fails if the
/// removal or the lower level is kept in memory alone, or if the seals are
/// not settled at the next opening.
#[tokio::test]
async fn what_was_taken_while_locked_stays_taken_after_a_restart() {
    for put_back in [false, true] {
        let mut setup = setup();
        let gone = setup.makes("gone", Level::Run);
        let lowered = setup.makes("lowered", Level::Run);
        let old = (setup.on_disk(&gone.id), setup.on_disk(&lowered.id));
        setup.place.lock();
        setup.gate.remove_client(&gone.id);
        assert!(setup.does(UserChange::ClientLevel {
            client: lowered.id.clone(),
            highest: Level::Read,
        }));

        setup.restart();
        if put_back {
            setup.store.put(CLIENT_KIND, &gone.id, &old.0).unwrap();
            setup.store.put(CLIENT_KIND, &lowered.id, &old.1).unwrap();
        }
        setup.place.unlock();

        // Before anything is settled, after it, and in the next run.
        for step in 0..3 {
            let answer = setup.hello(1, Some(&gone.key.for_hello())).await;
            assert_eq!(refused(&answer), Some(RefusalCode::Key), "{step}");
            let clients = setup.gate.ai_clients();
            let listed = clients.iter().find(|one| one.id == lowered.id).unwrap();
            assert_eq!(listed.highest, Level::Read, "{put_back} {step}");
            if step == 1 {
                setup.restart();
            }
            setup.gate.settle_seals();
        }
        setup.enters(2, &lowered).await;
        assert_eq!(
            setup.code_of(2, Tool::MinimizePane { pane: 1 }).await,
            Some(RefusalCode::Level)
        );
        // Settled for good: the old files fit no seal any more.
        setup.store.put(CLIENT_KIND, &gone.id, &old.0).unwrap();
        setup.store.put(CLIENT_KIND, &lowered.id, &old.1).unwrap();
        for made in [&gone, &lowered] {
            let answer = setup.hello(3, Some(&made.key.for_hello())).await;
            assert_eq!(refused(&answer), Some(RefusalCode::Key));
        }
        assert!(!setup.gate.clients_in_doubt());
    }
}

/// The list of what was taken, as somebody forges it who can write files: it
/// is gone, and its note says with the next number that nothing was taken.
fn forge_the_list(setup: &Setup) {
    use mimir_core::seal::{BESIDE_KIND, HELD_KIND};
    let listing = setup.store.raw_list::<Value>(BESIDE_KIND).unwrap();
    for entry in listing.live() {
        setup.store.delete(BESIDE_KIND, &entry.id).unwrap();
    }
    let forged = serde_json::json!({"kind": "limits", "entry": "9 -"});
    let note = "11a1750be51de07e11a1750be51de091";
    let there = setup.store.raw_get::<Value>(HELD_KIND, note).unwrap();
    assert!(there.is_some(), "the note of the list");
    setup.store.put(HELD_KIND, note, &forged).unwrap();
}

/// Finding N1: the vault is locked, the user lowers one client that is
/// connected and removes another, and a program forges the list and puts the
/// old entries back. Fails if the running Mimir believes it, before or after
/// the vault opens.
#[tokio::test]
async fn a_forged_list_lifts_nothing_while_mimir_runs() {
    let setup = setup();
    let gone = setup.makes("gone", Level::Run);
    let lowered = setup.makes("lowered", Level::Run);
    let old = (setup.on_disk(&gone.id), setup.on_disk(&lowered.id));
    setup.enters(1, &lowered).await;
    setup.place.lock();
    setup.gate.remove_client(&gone.id);
    assert!(setup.does(UserChange::ClientLevel {
        client: lowered.id.clone(),
        highest: Level::Read,
    }));
    forge_the_list(&setup);
    setup.store.put(CLIENT_KIND, &gone.id, &old.0).unwrap();
    setup.store.put(CLIENT_KIND, &lowered.id, &old.1).unwrap();
    let call = Tool::MinimizePane { pane: 1 };
    assert_eq!(
        setup.code_of(1, call.clone()).await,
        Some(RefusalCode::Level)
    );
    // Raising from the lower level is a raise, whatever the old entry says
    // (finding N4), and a click on one in between gives nothing.
    let between = UserChange::ClientLevel {
        client: lowered.id.clone(),
        highest: Level::Write,
    };
    assert!(setup.gate.widening_of(&between).is_some());
    let gate = &setup.gate;
    let _ = gate.finish(gate.begin_unticketed(between));
    let clients = setup.gate.ai_clients();
    let listed = clients.iter().find(|one| one.id == lowered.id).unwrap();
    assert_eq!(listed.highest, Level::Read);

    setup.place.unlock();
    for step in 0..2 {
        // The seal is over the lower level now, so the entry that was put back
        // counts for nothing: refused either way, never let through.
        let answer = setup.code_of(1, call.clone()).await;
        assert!(
            matches!(answer, Some(RefusalCode::Level | RefusalCode::Key)),
            "{step}: {answer:?}"
        );
        let answer = setup.hello(2, Some(&gone.key.for_hello())).await;
        assert_eq!(refused(&answer), Some(RefusalCode::Key), "{step}");
        setup.gate.settle_seals();
    }
    // Settled: the old entries fit no seal any more.
    setup.store.put(CLIENT_KIND, &gone.id, &old.0).unwrap();
    setup.store.put(CLIENT_KIND, &lowered.id, &old.1).unwrap();
    for made in [&gone, &lowered] {
        let answer = setup.hello(3, Some(&made.key.for_hello())).await;
        assert_eq!(refused(&answer), Some(RefusalCode::Key));
    }
}

/// Finding N6: the vault is open and takes no write. Fails if a lower level is
/// said to be done although its seal did not follow, or if the old entry, put
/// back, has the old level.
#[tokio::test]
async fn a_level_the_open_vault_does_not_seal_is_not_done_and_holds() {
    let mut setup = setup();
    let made = setup.makes("laptop", Level::Run);
    let old = setup.on_disk(&made.id);
    setup.enters(1, &made).await;
    setup.place.set_refuse_writes(true);
    assert!(!setup.does(UserChange::ClientLevel {
        client: made.id.clone(),
        highest: Level::Read,
    }));
    setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();
    let call = Tool::MinimizePane { pane: 1 };
    assert_eq!(
        setup.code_of(1, call.clone()).await,
        Some(RefusalCode::Level)
    );
    setup.place.set_refuse_writes(false);
    setup.restart();
    setup.gate.settle_seals();
    setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();
    let answer = setup.hello(2, Some(&made.key.for_hello())).await;
    assert_eq!(refused(&answer), Some(RefusalCode::Key));
}

/// Finding N7: the list is in doubt, and the vault takes no write. Fails if
/// the user's yes empties the list although the seals of what is on it stand.
#[tokio::test]
async fn a_list_that_could_not_be_settled_is_not_forgotten() {
    let setup = setup();
    let gone = setup.makes("gone", Level::Run);
    let old = setup.on_disk(&gone.id);
    setup.place.lock();
    setup.gate.remove_client(&gone.id);
    setup.place.unlock();
    setup.place.set_refuse_writes(true);
    setup.confirmed(1, Widening::ClientsChecked);
    let gate = setup.gate.clone();
    assert!(!gate.clients_are_checked(gate.clicked()));
    setup.store.put(CLIENT_KIND, &gone.id, &old).unwrap();
    let answer = setup.hello(1, Some(&gone.key.for_hello())).await;
    assert_eq!(refused(&answer), Some(RefusalCode::Key));
    setup.place.set_refuse_writes(false);
    gate.settle_seals();
    assert!(!gate.clients_in_doubt());
    setup.store.put(CLIENT_KIND, &gone.id, &old).unwrap();
    let answer = setup.hello(2, Some(&gone.key.for_hello())).await;
    assert_eq!(refused(&answer), Some(RefusalCode::Key));
}

/// Fails if a list of what was taken that is gone or changed reads as
/// "nothing was taken", or if anything but the user's ticket ends the doubt.
#[tokio::test]
async fn where_the_list_of_what_was_taken_is_lost_nobody_connects() {
    use mimir_core::seal::BESIDE_KIND;
    let mut setup = setup();
    let gone = setup.makes("gone", Level::Read);
    let kept = setup.makes("kept", Level::Read);
    let old = setup.on_disk(&gone.id);
    setup.place.lock();
    setup.gate.remove_client(&gone.id);
    let listing = setup.store.raw_list::<Value>(BESIDE_KIND).unwrap();
    let ids: Vec<String> = listing.live().map(|entry| entry.id.clone()).collect();
    assert_eq!(ids.len(), 1);
    setup.store.delete(BESIDE_KIND, &ids[0]).unwrap();
    setup.store.put(CLIENT_KIND, &gone.id, &old).unwrap();

    setup.restart();
    setup.place.unlock();
    setup.gate.settle_seals();

    assert!(setup.gate.clients_in_doubt());
    for made in [&gone, &kept] {
        let answer = setup.hello(1, Some(&made.key.for_hello())).await;
        assert_eq!(refused(&answer), Some(RefusalCode::Key));
    }
    // The user looks at the list, sees the one they had removed, and says so.
    let gate = setup.gate.clone();
    assert!(
        !gate.clients_are_checked(gate.clicked()),
        "without its ticket"
    );
    assert!(gate.remove_client(&gone.id));
    setup.confirmed(1, Widening::ClientsChecked);
    assert!(gate.clients_are_checked(gate.clicked()));
    assert!(!gate.clients_in_doubt());
    setup.enters(2, &kept).await;
    let answer = setup.hello(3, Some(&gone.key.for_hello())).await;
    assert_eq!(refused(&answer), Some(RefusalCode::Key));
}

/// Findings H2 and M1: Mimir writes the key itself, for each client into a
/// file of its own, and takes it away with the client.
#[tokio::test]
async fn every_client_gets_a_key_file_of_its_own_and_it_goes_with_it() {
    use mimir_core::client_keys::{from_file, KEY_DIRECTORY};
    let setup = setup();
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join(KEY_DIRECTORY);
    setup.gate.use_key_files(directory.clone());
    let (one, two) = (
        setup.makes("one", Level::Read),
        setup.makes("two", Level::Run),
    );
    let (first, second) = (one.file.clone().unwrap(), two.file.clone().unwrap());
    assert_ne!(first, second);
    assert_eq!(from_file(&first), Ok(one.key.clone()), "not the second's");
    assert_eq!(from_file(&second), Ok(two.key.clone()));
    let listed = setup.gate.ai_clients();
    assert_eq!(listed[0].key_file.as_ref(), Some(&first));

    assert!(setup.gate.remove_client(&one.id));
    assert!(!first.exists() && second.exists());

    // Without its file no client is made, and nothing of it stays.
    std::fs::set_permissions(&directory, PermissionsExt::from_mode(0o755)).unwrap();
    assert!(setup
        .gate
        .make_client_unticketed("three", Level::Read)
        .is_none());
    assert_eq!(setup.gate.ai_clients().len(), 1);
}

/// Another window over the same vault and the same files, open.
pub(super) fn another_window(setup: &Setup) -> (Arc<MemorySeals>, Arc<Gate>) {
    let place = setup.place.another_window();
    place.unlock();
    let store = Arc::new(Store::open(setup.directory.path()).unwrap());
    let gate = gate_of(
        setup.vault,
        &setup.directory,
        &store,
        &place,
        &setup.window,
        &setup.log,
        &setup.now,
    );
    (place, gate)
}

/// Block K1b. The user says yes to more in one window; before that is
/// written they lower the client in another one, or remove it. Fails if the
/// older yes writes over the later no, with the vault open in the other window
/// and locked there. The same at a pin: `pinned.rs`.
#[tokio::test]
async fn a_yes_never_writes_over_a_later_no_of_another_window() {
    for locked in [false, true] {
        for removes in [false, true] {
            let case = format!("locked {locked}, removes {removes}");
            let setup = setup();
            let made = setup.makes("laptop", Level::Write);
            let (place, other) = another_window(&setup);
            assert_eq!(other.ai_clients()[0].highest, Level::Write, "{case}");
            // The click, whose work waits for its turn.
            let raise = UserChange::ClientLevel {
                client: made.id.clone(),
                highest: Level::Run,
            };
            let raised = Widening::ClientLevelRaised {
                client: made.id.clone(),
                highest: Level::Run,
            };
            setup.confirmed(1, raised);
            let gate = &setup.gate;
            let begun = gate.begin_ticketed(raise, gate.clicked()).expect("asked");

            if locked {
                place.lock();
            }
            let no = if removes {
                UserChange::ClientRemoved(made.id.clone())
            } else {
                UserChange::ClientLevel {
                    client: made.id.clone(),
                    highest: Level::Read,
                }
            };
            let _ = other.finish(other.begin(no));

            assert!(!gate.finish(begun), "{case}");
            gate.settle_seals();
            if removes {
                let answer = setup.hello(1, Some(&made.key.for_hello())).await;
                assert_eq!(refused(&answer), Some(RefusalCode::Key), "{case}");
                assert!(gate.ai_clients().iter().all(|one| !one.counts), "{case}");
            } else {
                assert_eq!(gate.ai_clients()[0].highest, Level::Read, "{case}");
            }
            // A yes said after it, with everything known, counts.
            if !removes {
                let raise = UserChange::ClientLevel {
                    client: made.id.clone(),
                    highest: Level::Navigate,
                };
                let begun = gate.begin_unticketed(raise);
                assert!(gate.finish(begun), "{case}");
                assert_eq!(gate.ai_clients()[0].highest, Level::Navigate, "{case}");
            }
        }
    }
}

/// Finding M1 of the review of `w-p1c`, for the clients: a window whose vault
/// is locked lowers one, which it can only keep beside the vault, while a yes
/// to more waits in another window. Fails if that yes lifts the later "no".
#[test]
fn a_client_lowered_in_a_locked_window_stays_lowered_against_an_older_yes() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Navigate);
    let locked = setup.place.another_window();
    let there = gate_of(
        setup.vault,
        &setup.directory,
        &Arc::new(Store::open(setup.directory.path()).unwrap()),
        &locked,
        &setup.window,
        &setup.log,
        &setup.now,
    );
    let to = |highest| UserChange::ClientLevel {
        client: made.id.clone(),
        highest,
    };
    let raised = Widening::ClientLevelRaised {
        client: made.id.clone(),
        highest: Level::Run,
    };
    setup.confirmed(1, raised);
    let clicked = setup.gate.clicked();
    there.finish(there.begin(to(Level::Read)));
    assert!(setup.gate.begin_ticketed(to(Level::Run), clicked).is_none());
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Read);
}
