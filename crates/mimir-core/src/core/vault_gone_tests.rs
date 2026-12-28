//! The user's word that a missing vault is gone, on a disk that does not take
//! what was restricted (finding L2 of the review of `9e941716`).

use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::seal::{Seals, BESIDE_KIND};
use crate::store::Store;
use crate::vault_marker::VaultMarkers;
use crate::vault_seen::VaultSeen;

/// The file of the register beside the vault (`crate::seal::beside`).
const FILE: &str = "11a1750be51de07e11a1750be51de07e.json";

/// Fails if the marker goes before what was restricted stands beside the vault
/// (`markers.remove` before `Seals::limits_leave`): a run that breaks off then
/// leaves no trace of a vault for the next start. And if the user cannot say it
/// again afterwards.
#[test]
fn the_marker_of_a_missing_vault_stays_until_the_rest_is_written() {
    let place = tempfile::tempdir().unwrap();
    let data = place.path().join("data");
    let store = Arc::new(Store::open(&data).unwrap());
    let log = AuditLog::open(&place.path().join("audit")).unwrap();
    let vault = Arc::new(Vault::open(&place.path().join("vault")));
    let markers = VaultMarkers::new([data.clone()]);
    markers.write().unwrap();
    let seen = VaultSeen::new();
    seen.saw();
    let seals = Seals::of_vault_seen(vault.clone(), seen.clone());
    // No file can take the name of a directory with something in it. The draft
    // of the end has another name.
    let kind = data.join(BESIDE_KIND);
    let in_the_way = kind.join(FILE);
    std::fs::create_dir_all(in_the_way.join("something")).unwrap();
    std::fs::set_permissions(&kind, std::fs::Permissions::from_mode(0o700)).unwrap();
    let say_gone = || {
        confirm_vault_gone(
            Some(&vault),
            &seen,
            &markers,
            &seals,
            None,
            Some(&log),
            Some(&store),
        )
    };

    let answer = say_gone();
    let refused = matches!(
        &answer,
        Response::Error {
            code: ErrorCode::Unavailable,
            ..
        }
    );
    assert!(refused, "{answer:?}");
    assert!(markers.any(), "the next start asks after the vault");
    assert!(vault_missing(Some(&vault), &seen));

    std::fs::remove_dir_all(&in_the_way).unwrap();
    assert_eq!(say_gone(), Response::Done);
    assert!(!markers.any());
    assert!(!vault_missing(Some(&vault), &seen));
    // Nobody knew what was restricted: the next run holds everything back.
    let next = Seals::of_vault_seen(vault, VaultSeen::new());
    next.load_held(&store, markers.ended());
    assert!(next.limits_lost());
}
