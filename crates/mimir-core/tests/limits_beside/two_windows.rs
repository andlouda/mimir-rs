//! Two windows over one register beside the vault, or over one vault.

use super::*;

/// What tells a window that another one wrote the register, over two real
/// vaults on one directory. Fails if a write of the other one, or a file that
/// is taken away, cannot be told, also while this one is locked.
#[test]
fn a_real_vault_tells_that_another_window_wrote_a_secret() {
    use mimir_core::seal::{SealVault, VaultSeals};
    use mimir_core::secrets::{Secret, Vault};
    use std::sync::Arc;

    let place = tempfile::tempdir().unwrap();
    let master = Secret::new(b"correct horse battery".to_vec());
    let ours = Arc::new(Vault::open(&place.path().join("vault")));
    ours.set_up(&master).unwrap();
    let theirs = Arc::new(Vault::open(&place.path().join("vault")));
    theirs.unlock(&master).unwrap();
    let (here, there) = (VaultSeals::new(ours.clone()), VaultSeals::new(theirs));
    assert_eq!(here.stamp(LIMITS_NAME), None);
    here.put(LIMITS_NAME, b"one").unwrap();
    let first = here.stamp(LIMITS_NAME);
    assert!(first.is_some());
    there.put("mimir-log-ends", b"another secret").unwrap();
    assert_eq!(here.stamp(LIMITS_NAME), first, "not this one");
    ours.lock();
    assert_eq!(here.stamp(LIMITS_NAME), first, "locked");
    there.put(LIMITS_NAME, b"two").unwrap();
    let second = here.stamp(LIMITS_NAME);
    assert!(second.is_some() && second != first);
}

/// Review of `0ff8ebee`, L3. Two windows without a vault; the older one wrote
/// more often. Fails if the numbers of the writes start anew with a run: the
/// older window took its own memory for the latest.
#[test]
fn the_latest_write_beside_the_vault_counts_whoever_made_it() {
    let (mut setup, gate) = at_write(true);
    end_vault(&setup);
    setup.vault = Vault::Ended;
    for highest in [Level::Navigate, Level::Write, Level::Navigate, Level::Write] {
        assert!(gate.set_pane_level_unticketed(1, highest));
    }
    let next = restart(&mut setup);
    assert!(next.set_pane_level_unticketed(1, Level::Read));
    wipe(&setup, PANE_LEVEL_KIND);
    assert_eq!(gate.pane_level(1), Level::Read);
}
