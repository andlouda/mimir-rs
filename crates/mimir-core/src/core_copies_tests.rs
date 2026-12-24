//! Copying the profiles of another instance (`docs/SPEC.md`, "Instanzen";
//! decision of the owner of 24 December 2026): a copy is taken over whole,
//! with every jump host, or it is handed to the user to adjust. None is
//! shortened or dropped without a word.

use mimir_proto::ssh::{SshJump, SshLogin, SshProfile, SshPurpose};
use mimir_proto::CopyLeftBehind;

use super::*;
use crate::seal::{MemorySeals, Seals};
use crate::store::Store;

fn hop(number: u8) -> SshJump {
    SshJump {
        host: format!("hop{number}.example"),
        user: format!("user{number}"),
        slot: number,
        ..SshJump::default()
    }
}

/// The store of another instance with a profile through three jump hosts
/// that has what belongs to that instance, and one this version refuses.
fn elsewhere(directory: &std::path::Path) -> (SshProfile, SshProfile) {
    let store = Store::open(directory).unwrap();
    let whole = SshProfile {
        name: "Chain".to_owned(),
        host: "target.example".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::AgentHost),
        jumps: vec![hop(1), hop(2), hop(3)],
        hooks: true,
        login: SshLogin::VaultKey {
            key: "a-key-of-that-instance".to_owned(),
            ignore_forward_agent: false,
        },
        ..SshProfile::default()
    };
    // A host no profile may name.
    let refused = SshProfile {
        name: "Odd".to_owned(),
        host: "not a host".to_owned(),
        user: "dev".to_owned(),
        jumps: vec![hop(1), hop(2)],
        ..SshProfile::default()
    };
    for (id, profile) in [
        ("11111111111111111111111111111111", &whole),
        ("22222222222222222222222222222222", &refused),
    ] {
        store.put(crate::profiles::KIND, id, profile).unwrap();
    }
    (whole, refused)
}

/// Fails where a copy loses a jump host, where a copy that is refused is
/// counted away as "not usable" instead of being given back with its
/// problems and its whole way, or where what stayed behind of an original is
/// not said.
#[test]
fn a_copy_is_taken_over_whole_or_given_back_to_be_adjusted() {
    let place = tempfile::tempdir().unwrap();
    let (source, here) = (place.path().join("own"), place.path().join("dev"));
    let (whole, refused) = elsewhere(&source);
    let seals = Seals::new(MemorySeals::not_set_up());
    let profiles = Profiles::open(Some(&here)).sealed_by(seals);

    let copied = copy_production_profiles(&profiles, Some(&source));
    let Response::ProfilesImported {
        added,
        known,
        skipped,
        to_adjust,
        left_behind,
    } = copied
    else {
        panic!("{copied:?}");
    };
    assert_eq!((added, known, skipped), (1, 0, 0));

    // Taken over whole: every jump host, in its order, with its place.
    let Response::Profiles {
        profiles: stored, ..
    } = profiles.list()
    else {
        panic!("no list");
    };
    let [copy] = stored.as_slice() else {
        panic!("{stored:?}");
    };
    assert_eq!(copy.jumps, whole.jumps);
    assert_eq!(
        (copy.host.as_str(), copy.user.as_str()),
        ("target.example", "dev")
    );
    // What belongs to the other instance stayed there, and that is said.
    assert_eq!(copy.login, SshLogin::Configured);
    assert!(!copy.hooks);
    assert_eq!(
        left_behind,
        [CopyLeftBehind {
            name: "Chain".to_owned(),
            mimir_key: true,
            hooks: true,
            sets: false,
            secret_source: false,
        }]
    );

    // Given back: as it would have been copied, with its whole way and
    // with what is wrong with it.
    let [adjust] = to_adjust.as_slice() else {
        panic!("{to_adjust:?}");
    };
    assert_eq!(adjust.profile.id, "");
    assert_eq!(adjust.profile.name, "Odd");
    assert_eq!(adjust.profile.jumps, refused.jumps);
    assert!(!adjust.problems.is_empty());

    // Asked again: the one that is here is known, the other is offered
    // again, and nothing is said twice of what stayed behind.
    let again = copy_production_profiles(&profiles, Some(&source));
    let Response::ProfilesImported {
        added,
        known,
        skipped,
        to_adjust,
        left_behind,
    } = again
    else {
        panic!("{again:?}");
    };
    assert_eq!((added, known, skipped), (0, 1, 0));
    assert_eq!(to_adjust.len(), 1);
    assert!(left_behind.is_empty(), "{left_behind:?}");
}

/// An import from the earlier Mimir counts what it cannot use, as before:
/// there is no form of this version its entries could be adjusted in from a
/// file of another program.
#[test]
fn only_a_copy_from_another_instance_is_given_back() {
    let place = tempfile::tempdir().unwrap();
    let seals = Seals::new(MemorySeals::not_set_up());
    let profiles = Profiles::open(Some(place.path())).sealed_by(seals);
    let odd = SshProfile {
        name: "Odd".to_owned(),
        host: "not a host".to_owned(),
        user: "dev".to_owned(),
        ..SshProfile::default()
    };
    let taken = take_over_profiles(
        &profiles,
        [(odd, None)].into_iter(),
        0,
        Profiles::save_imported,
    );
    assert_eq!(
        taken,
        Response::ProfilesImported {
            added: 0,
            known: 0,
            skipped: 1,
            to_adjust: Vec::new(),
            left_behind: Vec::new(),
        }
    );
}
