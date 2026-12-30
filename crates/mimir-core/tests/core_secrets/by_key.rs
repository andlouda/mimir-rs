//! Any way into the vault may set a further one (`docs/SPEC.md`, "Jeder
//! Zugang berechtigt"; decision of the owner of 29 December 2026): a hardware
//! key proves itself, makes room at the port, and the new one is added; and
//! it sets a master password.

use super::*;

/// The two keys of these tests, and the third one that comes.
const KEY_A: u8 = 7;
const KEY_B: u8 = 8;
const KEY_C: u8 = 9;

fn prove(way: &str, pin: &str) -> Request {
    Request::ProveForVaultKey {
        way: way.to_owned(),
        pin: text(pin),
        confirmed: false,
    }
}

fn add_on_the_proof(name: &str) -> Request {
    add(VaultProof::Before {}, name, PIN, false)
}

fn set_master(way: &str, new: &str) -> Request {
    Request::SetMasterByKey {
        way: way.to_owned(),
        pin: text(PIN),
        confirmed: false,
        new: text(new),
    }
}

async fn answers_for(core: &Core, way: &str) {
    let asked = Request::AnswerForNewVaultKey {
        way: way.to_owned(),
        pin: text(PIN),
        confirmed: false,
    };
    let answered = ask(core, asked).await;
    let fine = matches!(answered, Response::VaultHealth { .. });
    assert!(fine, "{answered:?}");
}

/// A vault on the keys A and B alone, open, with A plugged in; and the ways
/// of the two.
async fn on_two_keys(core: &Core, key: &StandIn) -> (String, String) {
    let (password, a) = set_up_with_key(core).await;
    key.is_another_key_now(KEY_B);
    let b = add_the_key(core).await;
    answers_for(core, &b).await;
    key.is_another_key_now(KEY_A);
    answers_for(core, &a).await;
    let gone = ask(core, remove(by_master(), &password)).await;
    assert!(matches!(gone, Response::VaultWays { .. }), "{gone:?}");
    (a, b)
}

fn kept_for_two_minutes(response: &Response) -> bool {
    *response == Response::VaultProofKept { seconds: 120 }
}

async fn apart(core: &Core) -> usize {
    match ask(core, Request::VaultHealth {}).await {
        Response::VaultHealth { health } => health.keys_apart.len(),
        other => panic!("no health: {other:?}"),
    }
}

/// Fails if a vault on keys alone takes no third one, if one proof is good
/// for two, or if the new key is not asked for the others.
#[tokio::test]
async fn a_key_proves_itself_makes_room_and_the_new_one_is_added_once() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(KEY_A);
    let core = start_with_key(directory.path(), &key);
    let (a, _) = on_two_keys(&core, &key).await;

    let proved = ask(&core, prove(&a, PIN)).await;
    assert!(kept_for_two_minutes(&proved), "{proved:?}");
    key.is_another_key_now(KEY_C);
    let sent = key.pins().len();
    let added = ask(&core, add_on_the_proof("Third key")).await;
    let Response::VaultWays { ways: all, .. } = added else {
        panic!("not added: {added:?}");
    };
    assert_eq!(all.len(), 3);
    // Asked for A and for B, then made and asked for its own.
    assert_eq!(key.pins().len(), sent + 4);
    assert_eq!(apart(&core).await, 3);

    // The proof is used up, and no key is asked to find that out.
    key.is_another_key_now(KEY_C + 1);
    let sent = key.pins().len();
    let second = ask(&core, add_on_the_proof("Fourth key")).await;
    assert!(is_error(&second, ErrorCode::ProofOver), "{second:?}");
    assert_eq!(key.pins().len(), sent);
    assert_eq!(ways(&core).await.len(), 3);

    // And the new key opens the vault.
    lock(&core).await;
    key.is_another_key_now(KEY_C);
    let open = ask(&core, unlock_with(&all[2].id, PIN, false)).await;
    assert!(opened(&open), "{open:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Fails if the proving key itself goes in again, if the grant goes with the
/// first attempt that adds nothing, or if it stays after the third.
#[tokio::test]
async fn a_key_that_was_not_swapped_is_told_so_and_three_attempts_are_all() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(KEY_A);
    let core = start_with_key(directory.path(), &key);
    let (a, _) = on_two_keys(&core, &key).await;
    let before = snapshot(&place);
    let made = key.named().len();

    // Still the old key, then swapped: the same proof.
    assert!(kept_for_two_minutes(&ask(&core, prove(&a, PIN)).await));
    let same = ask(&core, add_on_the_proof("Third key")).await;
    assert!(is_error(&same, ErrorCode::KeyAlreadyAWay), "{same:?}");
    assert_eq!((snapshot(&place), key.named().len()), (before, made));
    key.is_another_key_now(KEY_C);
    let added = ask(&core, add_on_the_proof("Third key")).await;
    assert!(matches!(added, Response::VaultWays { .. }), "{added:?}");

    // Three attempts with the old key: the fourth asks no key.
    key.is_another_key_now(KEY_A);
    assert!(kept_for_two_minutes(&ask(&core, prove(&a, PIN)).await));
    for _ in 0..3 {
        let same = ask(&core, add_on_the_proof("Fourth key")).await;
        assert!(is_error(&same, ErrorCode::KeyAlreadyAWay), "{same:?}");
    }
    let sent = key.pins().len();
    key.is_another_key_now(KEY_C + 1);
    let over = ask(&core, add_on_the_proof("Fourth key")).await;
    assert!(is_error(&over, ErrorCode::ProofOver), "{over:?}");
    assert_eq!(key.pins().len(), sent);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Fails if a grant outlives the opening it was given in or the user's
/// "cancel", counts for anything but a key that is added, or is given for a
/// proof that is none.
#[tokio::test]
async fn a_proof_from_before_ends_with_the_opening_and_with_cancel() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(KEY_A);
    let core = start_with_key(directory.path(), &key);
    let (a, b) = on_two_keys(&core, &key).await;
    let refused_unasked = |response: Response, sent: usize| {
        assert!(is_error(&response, ErrorCode::ProofOver), "{response:?}");
        assert_eq!(key.pins().len(), sent, "a key was asked");
    };

    // Never proved.
    let sent = key.pins().len();
    refused_unasked(ask(&core, add_on_the_proof("Third key")).await, sent);

    // Cancelled.
    assert!(kept_for_two_minutes(&ask(&core, prove(&a, PIN)).await));
    let forget = ask(&core, Request::ForgetVaultProof {}).await;
    assert_eq!(forget, Response::Done);
    let sent = key.pins().len();
    refused_unasked(ask(&core, add_on_the_proof("Third key")).await, sent);

    // For something else than a key added.
    assert!(kept_for_two_minutes(&ask(&core, prove(&a, PIN)).await));
    let sent = key.pins().len();
    let other = remove(VaultProof::Before {}, &b);
    refused_unasked(ask(&core, other).await, sent);
    let other = delete(VaultProof::Before {}, "vault");
    refused_unasked(ask(&core, other).await, sent);

    // Locked, and opened again.
    lock(&core).await;
    let sent = key.pins().len();
    refused_unasked(ask(&core, add_on_the_proof("Third key")).await, sent);
    let open = ask(&core, unlock_with(&a, PIN, false)).await;
    assert!(opened(&open), "{open:?}");
    let sent = key.pins().len();
    refused_unasked(ask(&core, add_on_the_proof("Third key")).await, sent);

    // Proved, locked and opened again: another opening.
    assert!(kept_for_two_minutes(&ask(&core, prove(&a, PIN)).await));
    lock(&core).await;
    let open = ask(&core, unlock_with(&a, PIN, false)).await;
    assert!(opened(&open), "{open:?}");
    let sent = key.pins().len();
    refused_unasked(ask(&core, add_on_the_proof("Third key")).await, sent);

    // A key that is another one, a wrong PIN, a locked vault: no proof.
    key.is_another_key_now(KEY_C);
    let strange = ask(&core, prove(&a, PIN)).await;
    assert!(is_error(&strange, ErrorCode::WrongSecret), "{strange:?}");
    key.is_another_key_now(KEY_A);
    let wrong = ask(&core, prove(&a, WRONG_PIN)).await;
    assert_eq!(wrong, key_refused(KeyRefusal::WrongPin, Some(FULL - 1)));
    lock(&core).await;
    let sent = key.pins().len();
    let locked = ask(&core, prove(&a, PIN)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    assert_eq!(key.pins().len(), sent, "a locked vault costs no touch");
    assert_eq!(ways(&core).await.len(), 2);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Fails if a key cannot set a master password in a vault without one, if
/// the vault does not open with it, or if the request takes a proof that is
/// none.
#[tokio::test]
async fn a_key_sets_a_master_password_in_a_vault_without_one() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(KEY_A);
    let core = start_with_key(directory.path(), &key);
    let (a, _) = on_two_keys(&core, &key).await;

    key.is_another_key_now(KEY_C);
    let strange = ask(&core, set_master(&a, NEW_MASTER)).await;
    assert!(is_error(&strange, ErrorCode::WrongSecret), "{strange:?}");
    key.is_another_key_now(KEY_A);
    let none = ask(&core, set_master("no-such-way", NEW_MASTER)).await;
    assert!(is_error(&none, ErrorCode::WrongSecret), "{none:?}");
    let short = ask(&core, set_master(&a, "short")).await;
    assert!(is_error(&short, ErrorCode::Invalid), "{short:?}");
    assert_eq!(ways(&core).await.len(), 2);

    assert_eq!(ask(&core, set_master(&a, NEW_MASTER)).await, Response::Done);
    let all = ways(&core).await;
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].kind, VaultWayKind::MasterPassword);
    lock(&core).await;
    let open = Request::UnlockVault {
        master: text(NEW_MASTER),
    };
    assert_eq!(ask(&core, open).await, Response::Done);
    lock(&core).await;
    let locked = ask(&core, set_master(&a, MASTER)).await;
    assert!(is_error(&locked, ErrorCode::Locked), "{locked:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Fails if a key cannot take the place of the old master password as the
/// proof, if the old one still opens, or if a key that has not answered is
/// left out without a word.
#[tokio::test]
async fn a_key_replaces_a_forgotten_master_password() {
    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("vault");
    let key = StandIn::new(KEY_A);
    let core = start_with_key(directory.path(), &key);
    let (_, a) = set_up_with_key(&core).await;
    key.is_another_key_now(KEY_B);
    let b = add_the_key(&core).await;
    answers_for(&core, &b).await;
    key.is_another_key_now(KEY_A);

    let before = snapshot(&place);
    let early = ask(&core, set_master(&a, NEW_MASTER)).await;
    assert!(is_error(&early, ErrorCode::KeysNeeded), "{early:?}");
    assert_eq!(snapshot(&place), before);

    // What B answered is still there.
    answers_for(&core, &a).await;
    assert_eq!(ask(&core, set_master(&a, NEW_MASTER)).await, Response::Done);
    lock(&core).await;
    let open = |master: &str| Request::UnlockVault {
        master: text(master),
    };
    let old = ask(&core, open(MASTER)).await;
    assert!(is_error(&old, ErrorCode::WrongSecret), "{old:?}");
    assert_eq!(ask(&core, open(NEW_MASTER)).await, Response::Done);
    for (device, way) in [(KEY_A, &a), (KEY_B, &b)] {
        lock(&core).await;
        key.is_another_key_now(device);
        let open = ask(&core, unlock_with(way, PIN, false)).await;
        assert!(opened(&open), "{device}: {open:?}");
    }
    timeout(PATIENCE, core.stop()).await.unwrap();
}
