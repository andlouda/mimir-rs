//! Keeping only the ways that are here, through the core (`docs/SPEC.md`,
//! "Nur behalten, was da ist"): the master password is forgotten and a key
//! is lost, and the key that is left is enough.

use super::*;

const KEY_A: u8 = 7;
const KEY_B: u8 = 8;

fn keep_only(proof: VaultProof, drop: &[&String], new: Option<&str>) -> Request {
    Request::KeepOnlyVaultWays {
        proof,
        drop: drop.iter().map(|id| (*id).clone()).collect(),
        new: new.map(text),
    }
}

/// Fails if the lost key or the forgotten password still opens the vault, if
/// one key is left alone, if a key that did not answer goes without being
/// named, or if a refused attempt writes something or loses the answer.
#[tokio::test]
async fn a_forgotten_password_and_a_lost_key_go_together() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(KEY_A);
    let core = start_with_key(directory.path(), &key);
    let (master, a) = set_up_with_key(&core).await;
    key.is_another_key_now(KEY_B);
    let b = add_the_key(&core).await;
    key.is_another_key_now(KEY_A);
    let before = snapshot(&place);

    // A has not answered for a new key.
    let early = keep_only(by_key(&a, PIN), &[&b], Some(NEW_MASTER));
    let early = ask(&core, early).await;
    assert!(is_error(&early, ErrorCode::KeysNeeded), "{early:?}");
    let answered = Request::AnswerForNewVaultKey {
        way: a.clone(),
        pin: text(PIN),
        confirmed: false,
    };
    let answered = ask(&core, answered).await;
    assert!(
        matches!(answered, Response::VaultHealth { .. }),
        "{answered:?}"
    );

    let alone = ask(&core, keep_only(by_key(&a, PIN), &[&master, &b], None)).await;
    assert!(is_error(&alone, ErrorCode::TooFewWays), "{alone:?}");
    let unnamed = ask(&core, keep_only(by_key(&a, PIN), &[], Some(NEW_MASTER))).await;
    assert!(is_error(&unnamed, ErrorCode::KeysNeeded), "{unnamed:?}");
    let nobody = "no-such-way".to_owned();
    let none = keep_only(by_key(&a, PIN), &[&nobody], Some(NEW_MASTER));
    let none = ask(&core, none).await;
    assert!(is_error(&none, ErrorCode::Invalid), "{none:?}");
    // No proof: another key, the wrong password, one from before.
    key.is_another_key_now(KEY_B);
    let strange = keep_only(by_key(&a, PIN), &[&b], Some(NEW_MASTER));
    let strange = ask(&core, strange).await;
    assert!(is_error(&strange, ErrorCode::WrongSecret), "{strange:?}");
    key.is_another_key_now(KEY_A);
    let sent = key.pins().len();
    let old = keep_only(VaultProof::Before {}, &[&b], Some(NEW_MASTER));
    let old = ask(&core, old).await;
    assert!(is_error(&old, ErrorCode::ProofOver), "{old:?}");
    assert_eq!(key.pins().len(), sent, "no key was asked");
    assert_eq!(snapshot(&place), before);

    // What A answered before all that is still there.
    let kept = ask(&core, keep_only(by_key(&a, PIN), &[&b], Some(NEW_MASTER))).await;
    let Response::VaultWays { ways: left, .. } = kept else {
        panic!("not kept: {kept:?}");
    };
    let ids: Vec<&String> = left.iter().map(|way| &way.id).collect();
    assert_eq!(ids, [&master, &a]);

    lock(&core).await;
    let locked = keep_only(by_key(&a, PIN), &[&a], Some(NEW_MASTER));
    let locked = ask(&core, locked).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    let open = |master: &str| Request::UnlockVault {
        master: text(master),
    };
    let old = ask(&core, open(MASTER)).await;
    assert!(is_error(&old, ErrorCode::WrongSecret), "{old:?}");
    assert_eq!(ask(&core, open(NEW_MASTER)).await, Response::Done);
    lock(&core).await;
    let opened_again = ask(&core, unlock_with(&a, PIN, false)).await;
    assert!(opened(&opened_again), "{opened_again:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}
