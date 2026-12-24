//! What a request of the vault is called in the log.
//!
//! Finding V-M4 of the audit of the vault (25 December 2026): the ways into
//! the vault could be changed, and the vault opened, without an entry in
//! the log. Somebody with a few minutes at an open session who adds a
//! hardware key of their own leaves a lasting way in, and the owner had no
//! record that a way was added, by which proof, or when the vault was
//! opened and by which way.
//!
//! The entries themselves are written elsewhere (the log and its rule
//! "logged first, without the entry nothing happens" belong to another
//! change). This module is the one place that says, for every request of
//! the vault, whether it is such an event and what it is called: [`named`].
//! It reads the request and nothing else, names the way by its id and its
//! kind, and never anything that was typed.
//!
//! The words that are new here are not yet words of the log
//! (`crate::audit::VAULT_ACTIONS`); whoever writes the entries adds them
//! there: [`NEW_WORDS`].

use mimir_proto::{Request, VaultProof};

/// The kind of way a request opens the vault with, or brings as its proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    MasterPassword,
    HardwareKey,
}

/// A request that opens the vault, changes who gets in, takes secrets out
/// of it or into it as a whole, changes how it is guarded, or ends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultEvent {
    /// The word of the entry.
    pub word: &'static str,
    /// The kind of way the request opens with or proves itself by; `None`
    /// where it brings none.
    pub by: Option<By>,
    /// The way the request names, by its id: the hardware key it opens
    /// with or proves itself by. No secret.
    pub by_way: Option<String>,
    /// The way the request is about, by its id: the one that is removed.
    /// (A way that is added has no id until the vault made it.)
    pub about_way: Option<String>,
}

/// What a request is for the log of the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named {
    /// One of the events of the vault: the log has an entry for it,
    /// written before it happens.
    Event(VaultEvent),
    /// A request of the vault that opens nothing and changes none of the
    /// above: it reads, it locks (a lock has an entry of its own, by its
    /// reason), it asks a hardware key for an answer that is kept in memory
    /// only, or it keeps or forgets the secret of one profile.
    Quiet,
    /// No request of the vault.
    NotOfTheVault,
}

pub const SET_UP: &str = "vault_set_up";
pub const UNLOCKED: &str = "vault_unlocked";
pub const WAY_ADDED: &str = "vault_way_added";
pub const WAY_REMOVED: &str = "vault_way_removed";
pub const MASTER_CHANGED: &str = "vault_master_changed";
pub const TAKEN_OVER: &str = "vault_taken_over";
pub const DELETED: &str = "vault_deleted";

/// The words of [`named`] that the log does not know yet.
pub const NEW_WORDS: [&str; 7] = [
    SET_UP,
    UNLOCKED,
    WAY_ADDED,
    WAY_REMOVED,
    MASTER_CHANGED,
    TAKEN_OVER,
    DELETED,
];

/// What this request is for the log of the vault.
///
/// Every request of the vault is named here, one arm each, so that a new
/// one has to be given its place (a test reads the requests of the protocol
/// and looks for each here).
pub fn named(request: &Request) -> Named {
    let event = |word, proof: Option<&VaultProof>, about_way: Option<&String>| {
        let (by, by_way) = match proof {
            Some(VaultProof::Master { .. }) => (Some(By::MasterPassword), None),
            Some(VaultProof::Key { way, .. }) => (Some(By::HardwareKey), Some(way.clone())),
            None => (None, None),
        };
        Named::Event(VaultEvent {
            word,
            by,
            by_way,
            about_way: about_way.cloned(),
        })
    };
    let with_master = |word| {
        Named::Event(VaultEvent {
            word,
            by: Some(By::MasterPassword),
            by_way: None,
            about_way: None,
        })
    };
    match request {
        Request::SetUpVault { .. } => with_master(SET_UP),
        Request::UnlockVault { .. } => with_master(UNLOCKED),
        Request::UnlockVaultWithKey { way, .. } => Named::Event(VaultEvent {
            word: UNLOCKED,
            by: Some(By::HardwareKey),
            by_way: Some(way.clone()),
            about_way: None,
        }),
        Request::AddVaultKey { proof, .. } => event(WAY_ADDED, Some(proof), None),
        Request::RemoveVaultWay { proof, way } => event(WAY_REMOVED, Some(proof), Some(way)),
        Request::ChangeMasterPassword { .. } => with_master(MASTER_CHANGED),
        Request::TakeOverVault { proof } => event(TAKEN_OVER, Some(proof), None),
        Request::DeleteVault { proof, .. } => event(DELETED, Some(proof), None),
        // These have their words in the log already.
        Request::ExportVault { proof, .. } => event("vault_exported", Some(proof), None),
        Request::ImportVault { .. } => event("vault_imported", None, None),
        Request::SetVaultAutoLock { .. } => event("vault_auto_lock_changed", None, None),
        Request::OpenVaultUnprotected {} => event("vault_opened_unprotected", None, None),
        Request::ConfirmVaultGone {} => event("vault_gone_confirmed", None, None),
        Request::StartSealsAnew { proof } => event("seals_started_anew", Some(proof), None),
        Request::Vault {}
        | Request::LockVault {}
        | Request::VaultLocking {}
        | Request::VaultWays {}
        | Request::VaultHealth {}
        | Request::HardwareKey {}
        | Request::AnswerForNewVaultKey { .. }
        | Request::ReadVaultExport { .. }
        | Request::StoreSecret { .. }
        | Request::ForgetSecret { .. } => Named::Quiet,
        _ => Named::NotOfTheVault,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimir_proto::SecretText;

    fn typed(text: &str) -> SecretText {
        SecretText::new(text.to_owned())
    }

    /// The names of the requests of the protocol, read from its source.
    fn requests() -> Vec<String> {
        let source = include_str!("../../mimir-proto/src/lib.rs");
        let body = source
            .split_once("\npub enum Request {\n")
            .expect("the requests of the protocol")
            .1;
        let body = body.split_once("\n}\n").expect("their end").0;
        body.lines()
            .filter_map(|line| line.strip_prefix("    "))
            .filter(|line| line.starts_with(|first: char| first.is_ascii_uppercase()))
            .map(|line| {
                line.chars()
                    .take_while(char::is_ascii_alphanumeric)
                    .collect::<String>()
            })
            .collect()
    }

    // Fails if a request of the vault is added to the protocol and not
    // named here: it would fall to "no request of the vault", and the log
    // would never hear of it.
    #[test]
    fn every_request_of_the_vault_has_its_arm() {
        let all = requests();
        assert!(all.len() > 50, "the requests were read: {all:?}");
        // The code above the tests: an arm, not a request a test makes.
        let whole = include_str!("vault_events.rs");
        let this = whole.split("#[cfg(test)]").next().unwrap_or_default();
        let of_the_vault: Vec<&String> = all
            .iter()
            .filter(|name| name.contains("Vault") && name.as_str() != "MakeVaultSshKey")
            .collect();
        assert!(of_the_vault.len() >= 18, "{of_the_vault:?}");
        for name in of_the_vault {
            let arm = format!("Request::{name} ");
            assert!(this.contains(&arm), "{name} has no arm in `named`");
        }
        // And those that are the vault's without the word in their name.
        for name in [
            "ChangeMasterPassword",
            "HardwareKey",
            "StartSealsAnew",
            "StoreSecret",
            "ForgetSecret",
        ] {
            assert!(all.iter().any(|known| known == name), "{name}");
            assert!(this.contains(&format!("Request::{name} ")), "{name}");
        }
    }

    #[test]
    fn an_event_names_the_way_and_its_kind_and_nothing_that_was_typed() {
        let pin = "not-a-real-pin";
        let master = "not-a-real-master-password";
        let by_key = || VaultProof::Key {
            way: "w-key".to_owned(),
            pin: typed(pin),
            confirmed: false,
        };
        let removed = named(&Request::RemoveVaultWay {
            proof: by_key(),
            way: "w-other".to_owned(),
        });
        assert_eq!(
            removed,
            Named::Event(VaultEvent {
                word: WAY_REMOVED,
                by: Some(By::HardwareKey),
                by_way: Some("w-key".to_owned()),
                about_way: Some("w-other".to_owned()),
            })
        );
        let opened = named(&Request::UnlockVaultWithKey {
            way: "w-key".to_owned(),
            pin: typed(pin),
            confirmed: false,
        });
        let unlocked = named(&Request::UnlockVault {
            master: typed(master),
        });
        let added = named(&Request::AddVaultKey {
            proof: VaultProof::Master {
                master: typed(master),
            },
            name: "Desk key".to_owned(),
            pin: typed(pin),
            confirmed: false,
        });
        for event in [&removed, &opened, &unlocked, &added] {
            let printed = format!("{event:?}");
            assert!(!printed.contains(pin) && !printed.contains(master));
            // What the user calls a key is no part of an entry either.
            assert!(!printed.contains("Desk key"), "{printed}");
        }
        assert!(matches!(
            opened,
            Named::Event(VaultEvent { word: UNLOCKED, by: Some(By::HardwareKey), .. })
        ));
        assert!(matches!(
            unlocked,
            Named::Event(VaultEvent { word: UNLOCKED, by: Some(By::MasterPassword), by_way: None, .. })
        ));
        assert!(matches!(added, Named::Event(VaultEvent { word: WAY_ADDED, .. })));
    }

    #[test]
    fn what_only_reads_or_locks_is_quiet_and_the_rest_is_not_the_vaults() {
        for quiet in [
            Request::Vault {},
            Request::LockVault {},
            Request::VaultLocking {},
            Request::VaultWays {},
            Request::VaultHealth {},
            Request::HardwareKey {},
        ] {
            assert_eq!(named(&quiet), Named::Quiet, "{quiet:?}");
        }
        assert_eq!(named(&Request::SecretSources {}), Named::NotOfTheVault);
        assert_eq!(named(&Request::ListProfiles {}), Named::NotOfTheVault);
        // The words that are new are words of no entry yet, each once.
        for word in NEW_WORDS {
            assert!(word.starts_with("vault_"));
            assert_eq!(NEW_WORDS.iter().filter(|other| **other == word).count(), 1);
        }
    }
}
