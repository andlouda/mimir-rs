//! One guard for every hardware key and for every way a PIN is sent
//! (`docs/SPEC.md`, the limit of a run in the safeguards of the PIN): two
//! wrong PINs in a run, and no key is sent another one.
//!
//! Before a PIN is sent nothing says which key is plugged in, and after a
//! wrong one nobody knows which key refused it. So a count for each key would
//! be a guess, and give one device two wrong PINs for each way in.

use super::*;

const KEY_A: u8 = 7;
const KEY_B: u8 = 8;

/// Two wrong PINs went to one key, and another one is plugged in, with all its
/// tries and its right PIN: it is sent nothing. Fails if the guard counts for
/// each key or for each way, or starts anew when the count of the key does.
#[tokio::test]
async fn another_key_gets_no_pin_after_two_wrong_ones_went_to_the_first() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(KEY_A);
    let core = start_with_key(directory.path(), &key);
    let (_, a) = set_up_with_key(&core).await;
    key.is_another_key_now(KEY_B);
    let b = add_the_key(&core).await;
    lock(&core).await;

    key.is_another_key_now(KEY_A);
    for (pin, left) in [(WRONG_PIN, FULL - 1), (ALSO_WRONG_PIN, FULL - 2)] {
        let wrong = ask(&core, unlock_with(&a, pin, false)).await;
        assert_eq!(wrong, key_refused(KeyRefusal::WrongPin, Some(left)));
    }
    key.is_another_key_now(KEY_B);
    let over = ready(FULL, KeySends::NotThisRun);
    assert_eq!(key_status(&core).await, over);
    let sent = key.pins().len();
    for way in [&a, &b] {
        let held = ask(&core, unlock_with(way, PIN, true)).await;
        assert_eq!(held, key_held(KeyHeld::RunLimit, None));
    }
    assert_eq!(key.pins().len(), sent, "the second key was sent a PIN");
    assert_eq!(key.left(), FULL);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    timeout(PATIENCE, core.stop()).await.unwrap();

    // The next run counts anew, and the second key opens the vault.
    let core = start_with_key(directory.path(), &key);
    let answer = ask(&core, unlock_with(&b, PIN, false)).await;
    assert!(opened(&answer), "{answer:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

/// Every way a PIN of the user's goes to a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sends {
    /// The second of the two steps that add a key on the proof of another.
    /// First here: it needs the proof from the start of the run.
    AddOnAProofBefore,
    ProveForAKey,
    AddByKey,
    AddByMaster,
    KeepOnly,
    SetMaster,
    AnswerForANewKey,
    RemoveAWay,
    DeleteTheVault,
    /// Last: it is asked of a locked vault.
    Open,
}

impl Sends {
    const ALL: [Sends; 10] = [
        Sends::AddOnAProofBefore,
        Sends::ProveForAKey,
        Sends::AddByKey,
        Sends::AddByMaster,
        Sends::KeepOnly,
        Sends::SetMaster,
        Sends::AnswerForANewKey,
        Sends::RemoveAWay,
        Sends::DeleteTheVault,
        Sends::Open,
    ];

    /// The request, for the key that is the way `a` beside `master`.
    fn request(self, master: &str, a: &str, pin: &str) -> Request {
        let way = a.to_owned();
        let typed = text(pin);
        let confirmed = false;
        match self {
            Sends::AddOnAProofBefore => add(VaultProof::Before {}, "Third key", pin, confirmed),
            Sends::ProveForAKey => Request::ProveForVaultKey {
                way,
                pin: typed,
                confirmed,
            },
            Sends::AddByKey => add(by_key(a, pin), "Third key", pin, confirmed),
            Sends::AddByMaster => add(by_master(), "Third key", pin, confirmed),
            Sends::KeepOnly => Request::KeepOnlyVaultWays {
                proof: by_key(a, pin),
                drop: vec![master.to_owned()],
                new: Some(text(NEW_MASTER)),
            },
            Sends::SetMaster => Request::SetMasterByKey {
                way,
                pin: typed,
                confirmed,
                new: text(NEW_MASTER),
            },
            Sends::AnswerForANewKey => Request::AnswerForNewVaultKey {
                way,
                pin: typed,
                confirmed,
            },
            Sends::RemoveAWay => remove(by_key(a, pin), master),
            Sends::DeleteTheVault => delete(by_key(a, pin), "vault"),
            Sends::Open => unlock_with(a, pin, confirmed),
        }
    }
}

/// One wrong PIN on each way and another on the one behind it, each pair in a
/// run of its own; then the right PIN is held on every way there is. Fails if a
/// way sends its PIN through a guard of its own, or around it: it would answer
/// `WrongPin` with a count of its own, or be sent the right PIN at the end.
#[tokio::test]
async fn every_way_a_pin_is_sent_goes_through_the_one_guard() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(KEY_A);
    let core = start_with_key(directory.path(), &key);
    let (master, a) = set_up_with_key(&core).await;
    timeout(PATIENCE, core.stop()).await.unwrap();

    for (index, first) in Sends::ALL.into_iter().enumerate() {
        let second = Sends::ALL[(index + 1) % Sends::ALL.len()];
        let case = format!("{first:?}, then {second:?}");
        let core = start_with_key(directory.path(), &key);
        let open = ask(&core, unlock_with(&a, PIN, false)).await;
        assert!(opened(&open), "{case}: {open:?}");
        // For the second of the two steps.
        let proved = ask(&core, Sends::ProveForAKey.request(&master, &a, PIN)).await;
        assert!(matches!(proved, Response::VaultProofKept { .. }), "{case}");

        for (sends, pin, left) in [
            (first, WRONG_PIN, FULL - 1),
            (second, ALSO_WRONG_PIN, FULL - 2),
        ] {
            let sent = key.pins().len();
            let wrong = ask(&core, sends.request(&master, &a, pin)).await;
            let refused = key_refused(KeyRefusal::WrongPin, Some(left));
            assert_eq!(wrong, refused, "{case}: {sends:?}");
            assert_eq!(key.pins().len(), sent + 1, "{case}: {sends:?}");
        }

        let sent = key.pins().len();
        for sends in Sends::ALL {
            if sends == Sends::Open {
                lock(&core).await;
            }
            let held = ask(&core, sends.request(&master, &a, PIN)).await;
            let limit = key_held(KeyHeld::RunLimit, None);
            assert_eq!(held, limit, "{case}: {sends:?} afterwards");
        }
        assert_eq!(key.pins().len(), sent, "{case}: a PIN was sent");
        assert_eq!(ways(&core).await.len(), 2, "{case}: the ways were changed");
        timeout(PATIENCE, core.stop()).await.unwrap();
        key.another_program_leaves(FULL);
    }
}

/// The guard is made in one place, for the key the program gave the core. A
/// second one for the same key would start the count anew, and no request that
/// is there today would show it. Fails if anything else in the core makes one.
#[test]
fn the_core_makes_one_guard() {
    use mimir_testkit::sources::{production_sources, AtLeast};
    let floor = AtLeast {
        files: 90,
        bytes: 1_000_000,
    };
    let mut made = Vec::new();
    for source in production_sources(&["mimir-core"], floor) {
        for (_, line) in source.lines() {
            // `MemoryGuard::new` and its like are other types.
            for (at, _) in line.match_indices("Guard::new(") {
                let other = line[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|before| before.is_ascii_alphanumeric());
                let key_guard = line[..at].ends_with("Key");
                if !other || key_guard {
                    made.push(source.name.clone());
                }
            }
        }
    }
    assert_eq!(made, ["mimir-core/src/core.rs"]);
}
