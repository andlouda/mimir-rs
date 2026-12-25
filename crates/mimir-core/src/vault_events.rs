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
//! # One list of words
//!
//! The change that writes the entries (`vault_changes`; expected with the
//! branch `w-audit-log`, the log without the chain, since `w-audit-chain`
//! is parked) already has words for these events. There is one list, and
//! it is theirs: every word below is the word that change logs ([`WORDS`]),
//! so that merging the two leaves one table and no second name for an
//! event. Until it is merged nothing calls [`named`], and these eleven
//! words are in no list of the log: nothing is written for them. None
//! of the words of this module is new beside theirs. (The one word this
//! branch adds to the log is written elsewhere and is in the log's list
//! already: `crate::record::KEY_ANEW_WORD`.)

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
    /// above: it reads, or it asks a hardware key for an answer that is
    /// kept in memory only.
    Quiet,
    /// No request of the vault.
    NotOfTheVault,
}

pub const SET_UP: &str = "vault_set_up";
pub const OPENED_BY_MASTER: &str = "vault_opened_master";
pub const OPENED_BY_KEY: &str = "vault_opened_key";
pub const KEY_ADDED: &str = "vault_key_added";
pub const WAY_REMOVED: &str = "vault_way_removed";
pub const MASTER_CHANGED: &str = "vault_master_changed";
pub const TAKEN_OVER: &str = "vault_taken_over";
pub const DELETED: &str = "vault_deleted";
pub const SECRET_STORED: &str = "vault_secret_stored";
pub const SECRET_FORGOTTEN: &str = "vault_secret_forgotten";
pub const LOCKED_ASKED: &str = "vault_locked_asked";

/// The words of [`named`] that the writer of the entries (`vault_changes`,
/// expected with `w-audit-log`) brings into the log's list
/// (`crate::audit::VAULT_ACTIONS`) with its texts; the other words of
/// [`named`] are in that list on `main`.
pub const WORDS: [&str; 11] = [
    SET_UP,
    OPENED_BY_MASTER,
    OPENED_BY_KEY,
    KEY_ADDED,
    WAY_REMOVED,
    MASTER_CHANGED,
    TAKEN_OVER,
    DELETED,
    SECRET_STORED,
    SECRET_FORGOTTEN,
    LOCKED_ASKED,
];

/// What stands in an entry in the place of a way whose id is none.
pub const NO_PLAIN_ID: &str = "(no plain id)";
/// The longest id of a way that is handed on.
const MAX_WAY_ID: usize = 64;

/// The id of a way as a request names it, if it is a plain one (letters,
/// digits and `-` of ASCII, not too long), else [`NO_PLAIN_ID`]. A request
/// can name anything, and a head can be written by anybody: what goes into
/// a log is never a string of somebody else's choosing (review of 25
/// December 2026, VH-L7).
fn plain_id(way: &str) -> String {
    let plain = !way.is_empty()
        && way.len() <= MAX_WAY_ID
        && way
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    if plain {
        way.to_owned()
    } else {
        NO_PLAIN_ID.to_owned()
    }
}

/// What this request is for the log of the vault.
///
/// Every request of the vault is named here, one arm each, so that a new
/// one has to be given its place (a test reads the requests of the protocol
/// and looks for each here).
pub fn named(request: &Request) -> Named {
    let event = |word, proof: Option<&VaultProof>, about_way: Option<&String>| {
        let (by, by_way) = match proof {
            Some(VaultProof::Master { .. }) => (Some(By::MasterPassword), None),
            Some(VaultProof::Key { way, .. }) => (Some(By::HardwareKey), Some(plain_id(way))),
            None => (None, None),
        };
        Named::Event(VaultEvent {
            word,
            by,
            by_way,
            about_way: about_way.map(|way| plain_id(way)),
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
        Request::UnlockVault { .. } => with_master(OPENED_BY_MASTER),
        Request::UnlockVaultWithKey { way, .. } => Named::Event(VaultEvent {
            word: OPENED_BY_KEY,
            by: Some(By::HardwareKey),
            by_way: Some(plain_id(way)),
            about_way: None,
        }),
        Request::AddVaultKey { proof, .. } => event(KEY_ADDED, Some(proof), None),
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
        Request::MakeRecordKeyAnew { proof } => {
            event(crate::record::KEY_ANEW_WORD, Some(proof), None)
        }
        // The secret of one profile, and the user's own lock: events for
        // the branch that writes the entries, so events here.
        Request::StoreSecret { .. } => event(SECRET_STORED, None, None),
        Request::ForgetSecret { .. } => event(SECRET_FORGOTTEN, None, None),
        Request::LockVault {} => event(LOCKED_ASKED, None, None),
        Request::Vault {}
        | Request::VaultLocking {}
        | Request::VaultWays {}
        | Request::VaultHealth {}
        | Request::HardwareKey {}
        | Request::AnswerForNewVaultKey { .. }
        | Request::ReadVaultExport { .. } => Named::Quiet,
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
            "MakeRecordKeyAnew",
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
            Named::Event(VaultEvent { word: OPENED_BY_KEY, by: Some(By::HardwareKey), .. })
        ));
        assert!(matches!(
            unlocked,
            Named::Event(VaultEvent { word: OPENED_BY_MASTER, by: Some(By::MasterPassword), by_way: None, .. })
        ));
        assert!(matches!(added, Named::Event(VaultEvent { word: KEY_ADDED, .. })));

        // Review of 25 December 2026, VH-L7. Fails if `named` hands on the
        // way as the request names it (`way.clone()`).
        let odd = "a way\nwith a line break and \u{202e} more";
        let long = "w".repeat(MAX_WAY_ID + 1);
        for no_id in [odd, long.as_str(), ""] {
            let named = named(&Request::RemoveVaultWay {
                proof: VaultProof::Key {
                    way: no_id.to_owned(),
                    pin: typed(pin),
                    confirmed: false,
                },
                way: no_id.to_owned(),
            });
            let Named::Event(event) = named else {
                panic!("an event");
            };
            assert_eq!(event.by_way.as_deref(), Some(NO_PLAIN_ID));
            assert_eq!(event.about_way.as_deref(), Some(NO_PLAIN_ID));
        }
    }

    #[test]
    fn what_only_reads_or_locks_is_quiet_and_the_rest_is_not_the_vaults() {
        for quiet in [
            Request::Vault {},
            Request::VaultLocking {},
            Request::VaultWays {},
            Request::VaultHealth {},
            Request::HardwareKey {},
        ] {
            assert_eq!(named(&quiet), Named::Quiet, "{quiet:?}");
        }
        assert_eq!(named(&Request::SecretSources {}), Named::NotOfTheVault);
        assert_eq!(named(&Request::ListProfiles {}), Named::NotOfTheVault);
        // The user's own lock is an event, with the word the log has for it.
        assert!(matches!(
            named(&Request::LockVault {}),
            Named::Event(VaultEvent { word: LOCKED_ASKED, .. })
        ));
        // One list, each word once: the words `w-audit-chain` logs. Fails
        // if a second name for one of these events comes back here.
        let theirs = [
            "vault_set_up",
            "vault_opened_master",
            "vault_opened_key",
            "vault_key_added",
            "vault_way_removed",
            "vault_master_changed",
            "vault_taken_over",
            "vault_deleted",
            "vault_secret_stored",
            "vault_secret_forgotten",
            "vault_locked_asked",
        ];
        assert_eq!(WORDS, theirs);
    }
}
