//! An empty directory in the place of the vault says nothing: the core makes
//! one before it opens a pane in a box, so that a vault made later is hidden
//! there too (`crate::pane_box`; `docs/SPEC.md`, "Laufzeit eines Panes").
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::path::PathBuf;
use std::sync::Arc;

use super::*;
use crate::pane_box::Boxes;
use crate::seal::{SealState, Seals};
use crate::vault_marker::{present_in, seals_made_in};
use crate::vault_seen::VaultSeen;

/// Fails if an empty directory counts as a vault that is there, as one that
/// was, or as a place that is no good for one: with a look at the directory
/// in `Vault::state` instead of at the head, for example.
#[test]
fn an_empty_directory_is_no_vault_and_never_was_one() {
    let place = tempfile::tempdir().unwrap();
    let home = place.path().to_str().unwrap().to_owned();
    let variable = |name: &str| (name == "HOME").then(|| home.clone());
    // Any file: it is only looked at.
    let program: PathBuf = place.path().join("mimir");
    fs::write(&program, "x").unwrap();
    let boxes = Boxes::new(program, variable);
    let mimir = crate::instance::current();
    let (vault, data) = (
        mimir.vault(variable).unwrap(),
        mimir.data(variable).unwrap(),
    );
    let before = Vault::open(&vault).layout().unwrap();
    assert!(!vault.exists());

    boxes.command(vec!["sh".to_owned()]).expect("a command");

    assert!(vault.is_dir(), "it is there to be hidden");
    let opened = Arc::new(Vault::open(&vault));
    assert_eq!(opened.state(), VaultState::NotSetUp);
    assert_eq!(opened.layout().unwrap(), before);
    let seen = VaultSeen::new();
    assert!(!seen.counts(opened.state()), "a vault counts as seen");
    let seals = Seals::of_vault_witnessed(opened.clone(), seen, vec![data.clone()]);
    assert_eq!(seals.state(), SealState::NoVault);
    assert!(!present_in(&data) && !seals_made_in(std::slice::from_ref(&data)));

    // And a vault can be made in it.
    let master = Secret::new(b"not-a-real-master-password".to_vec());
    opened.set_up(&master).expect("a vault");
    assert_ne!(opened.state(), VaultState::NotSetUp);
}
