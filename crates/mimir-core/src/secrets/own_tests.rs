//! Tests of the table of Mimir's own secrets (`own.rs`).
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use super::super::Secret;
use super::*;

fn id(name: &str) -> SecretId {
    SecretId::new(name).expect("a usable name")
}

fn carried(name: &str, version: u64) -> Carried {
    (id(name), Secret::new(name.as_bytes().to_vec()), version)
}

// Second review, VH2-M2: every own secret has a way out when its file
// is gone. Fails if `carried_for_the_gone` lets a secret of the user's
// pass, leaves the marks of isolation out (no marks read as "never
// isolated": that would open the record of a pane to clients), or
// leaves a key out whose keeper would make a new one on finding none.
#[test]
fn a_gone_secret_of_mimirs_own_is_left_out_or_replaced_by_its_strictest_reading() {
    let gone: Vec<SecretId> = OWN.iter().map(|own| id(own.name)).collect();
    let (carried, next) = carried_for_the_gone(Vec::new(), 7, &gone, 1_000)
        .unwrap()
        .expect("all Mimir's own");
    let mut expected = vec![
        (crate::seal::KEY_NAME.to_owned(), 8),
        (crate::seal::INDEX_NAME.to_owned(), 9),
        (crate::record_seal::RECORD_KEY.to_owned(), 10),
        (crate::record::ISOLATION_MARKS.to_owned(), 11),
        // What the user restricted and what the logs ended with: "none"
        // would lift the one and hide a cut of the other.
        (crate::limits::register::LIMITS_NAME.to_owned(), 12),
        (crate::limits::register::BARS_NAME.to_owned(), 13),
        (crate::log_ends::ENDS_NAME.to_owned(), 14),
    ];
    expected.sort();
    assert_eq!(names(&carried), expected);
    assert_eq!(next, 14);
    for (id, secret, _) in &carried {
        if id.as_str() == crate::record::ISOLATION_MARKS {
            assert_eq!(
                secret.expose(),
                crate::record::marks_closed_through(1_000).as_slice()
            );
        } else {
            // No key and nothing that parses: never "none".
            assert_eq!(secret.expose(), GONE);
            assert_ne!(GONE.len(), 32);
        }
    }
    // A retired key of the record is left out, and said so.
    let retired = id(&format!("{RECORD_KEY_RETIRED}3"));
    assert!(matches!(
        when_gone(&retired),
        Some(WhenGone::LeftOut { .. })
    ));
    // One of the user's stops it.
    let users = [id("profile/some-host/password")];
    assert!(carried_for_the_gone(Vec::new(), 7, &users, 1_000)
        .unwrap()
        .is_none());
}

// Third review, VH3-M4. Fails if a secret of Mimir's own has no word
// for what is given up with it (a line added to `OWN` without one), or
// if a secret of the user's has one.
#[test]
fn every_own_secret_says_what_is_given_up_with_it() {
    for own in &OWN {
        assert!(given_up(&id(own.name)).is_some(), "{}", own.name);
    }
    let retired = id(&format!("{RECORD_KEY_RETIRED}3"));
    assert_eq!(given_up(&retired), Some(GivenUp::EarlierRecordKey));
    assert_eq!(
        given_up(&id("ssh/0123456789abcdef0123456789abcdef/login")),
        None
    );
    for kind in GivenUp::ALL {
        assert!(
            crate::audit::VAULT_ACTIONS.contains(&kind.word()),
            "{kind:?}"
        );
    }
}

// Fails if `carried_under_a_new_key` retires the mark of a key that is
// gone: its name would be empty, and its keeper would make a new key
// without a word.
#[test]
fn the_mark_of_a_key_that_is_gone_stays_under_its_name() {
    let gone = (
        id(crate::record_seal::RECORD_KEY),
        Secret::new(GONE.to_vec()),
        4,
    );
    let (carried, next) = carried_under_a_new_key(vec![gone], 9, &[]).unwrap();
    assert_eq!(
        names(&carried),
        [(crate::record_seal::RECORD_KEY.to_owned(), 4)]
    );
    assert_eq!(next, 9);
}

fn names(carried: &[Carried]) -> Vec<(String, u64)> {
    let mut names: Vec<(String, u64)> = carried
        .iter()
        .map(|(id, _, version)| (id.as_str().to_owned(), *version))
        .collect();
    names.sort();
    names
}

// Fails if a secret of Mimir's own is added to `OWN_SECRETS` by hand
// again, beside the table, or if a name is twice in the table.
#[test]
fn every_own_secret_says_what_a_new_key_does_with_it() {
    assert_eq!(OWN_SECRETS.len(), OWN.len());
    for (own, name) in OWN.iter().zip(OWN_SECRETS) {
        assert_eq!(own.name, name);
        assert!(!own.why.is_empty(), "{name}");
        assert!(is_own(&id(name)), "{name}");
        assert_eq!(on_new_key(&id(name)), own.on_new_key, "{name}");
        let twice = OWN.iter().filter(|other| other.name == name).count();
        assert_eq!(twice, 1, "{name}");
    }
    // The key of the record is the one key Mimir renews by itself.
    assert_eq!(
        on_new_key(&id(crate::record_seal::RECORD_KEY)),
        OnNewKey::Rotated {
            retired: RECORD_KEY_RETIRED
        }
    );
    // What is the user's is the user's to renew: a password, and the
    // seed of one of Mimir's SSH keys.
    for theirs in [
        "ssh/0123456789abcdef0123456789abcdef/login",
        "ssh-key/fedcba9876543210fedcba9876543210/seed",
    ] {
        assert!(!is_own(&id(theirs)));
        assert_eq!(on_new_key(&id(theirs)), OnNewKey::UserRenews);
    }
}

// Review of 25 December 2026, VH-M5. Fails if a secret that is
// `Rotated` has no family for its retired names (they would be the
// user's: deletable while locked, and never refused when gone), or if a
// family takes a name of the table or of the user.
#[test]
fn every_retired_name_has_a_family_and_a_family_takes_no_other_name() {
    for own in &OWN {
        if let OnNewKey::Rotated { retired } = own.on_new_key {
            let name = format!("{retired}7");
            assert!(family_of(&id(&name)).is_some(), "{name}");
        }
        assert!(family_of(&id(own.name)).is_none(), "{}", own.name);
    }
    for family in &OWN_FAMILIES {
        assert!(!family.what.is_empty() && !family.why.is_empty());
    }
    // Names other branches use, and the user's: no family's.
    for theirs in [
        "mimir/yes-by-key",
        "sessions/isolated-key",
        "sessions/isolated-marks",
        "sessions/isolated-marks/3",
        "record/x25519-retired",
        "record/x25519-retired/x",
        "ssh/0123456789abcdef0123456789abcdef/login",
    ] {
        assert!(family_of(&id(theirs)).is_none(), "{theirs}");
    }
}

#[test]
fn a_retired_secret_is_mimirs_own_under_exactly_one_name() {
    let retired = id(&format!("{RECORD_KEY_RETIRED}3"));
    assert!(is_own(&retired));
    assert_eq!(on_new_key(&retired), OnNewKey::Carried);
    assert_eq!(retired_number(RECORD_KEY_RETIRED, &retired), Some(3));
    for no_number in ["03", "three", "3-4", "3_"] {
        let named = id(&format!("{RECORD_KEY_RETIRED}{no_number}"));
        assert_eq!(retired_number(RECORD_KEY_RETIRED, &named), None);
        assert!(!is_own(&named), "{no_number}");
    }
}

// Fails if `carried_under_a_new_key` carries the key of the record
// under its name (the vault would go on with the key an old way read).
#[test]
fn a_new_key_of_the_vault_retires_the_key_of_the_record_and_carries_the_rest() {
    let record = crate::record_seal::RECORD_KEY;
    let seal_key = crate::seal::KEY_NAME;
    let login = "ssh/0123456789abcdef0123456789abcdef/login";
    let before = vec![carried(record, 4), carried(seal_key, 2), carried(login, 7)];
    let (after, next) = carried_under_a_new_key(before, 7, &[]).unwrap();
    assert_eq!(next, 8, "the retired key is a write of its own");
    assert_eq!(
        names(&after),
        vec![
            (seal_key.to_owned(), 2),
            (format!("{RECORD_KEY_RETIRED}1"), 8),
            (login.to_owned(), 7),
        ]
    );
    // The secret itself went along under its new name.
    let retired = after
        .iter()
        .find(|(id, _, _)| id.as_str() == format!("{RECORD_KEY_RETIRED}1"))
        .unwrap();
    assert_eq!(retired.1.expose(), record.as_bytes());

    // Without a key of the record nothing is retired.
    let (after, next) = carried_under_a_new_key(vec![carried(login, 1)], 1, &[]).unwrap();
    assert_eq!(names(&after), vec![(login.to_owned(), 1)]);
    assert_eq!(next, 1);
}

// Fails if a new key of the vault drops a retired key by itself (as it
// did beyond eight): files of the record that were sealed to it could
// then never be read again, and nobody was told. Whoever keeps the
// secret says when a retired one is not needed any more.
#[test]
fn a_new_key_of_the_vault_drops_no_retired_key() {
    let record = crate::record_seal::RECORD_KEY;
    let mut before = vec![carried(record, 100)];
    for number in 1..=20 {
        before.push(carried(&format!("{RECORD_KEY_RETIRED}{number}"), number));
    }
    let (after, _) = carried_under_a_new_key(before, 100, &[]).unwrap();
    let mut numbers: Vec<u64> = after
        .iter()
        .filter_map(|(id, _, _)| retired_number(RECORD_KEY_RETIRED, id))
        .collect();
    numbers.sort_unstable();
    assert_eq!(numbers, (1..=21).collect::<Vec<u64>>());
    assert!(!after.iter().any(|(id, _, _)| id.as_str() == record));
}

// Review of the branch, L1. Fails if the number of a retired key that is
// lost is given to the next one: the vault would then hold another key
// under the name of the one that is gone.
#[test]
fn a_retired_key_never_gets_the_number_of_a_lost_one() {
    let record = crate::record_seal::RECORD_KEY;
    let lost = [id(&format!("{RECORD_KEY_RETIRED}4"))];
    let before = vec![
        carried(record, 9),
        carried(&format!("{RECORD_KEY_RETIRED}2"), 3),
    ];
    let (after, _) = carried_under_a_new_key(before, 9, &lost).unwrap();
    let kept = names(&after);
    assert!(
        kept.contains(&(format!("{RECORD_KEY_RETIRED}5"), 10)),
        "{kept:?}"
    );
}
