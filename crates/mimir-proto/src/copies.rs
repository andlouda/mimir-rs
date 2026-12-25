//! What came of copying the profiles of another instance of Mimir beside
//! the counts (`docs/SPEC.md`, "Instanzen"; decision of the owner of 24
//! December 2026: a copy is taken over completely, or says what it could not
//! take over and lets the user adjust it before it is saved, never a copy
//! that was shortened without a word).

use serde::{Deserialize, Serialize};

use crate::ssh::{SshFieldProblem, SshProfile};

/// A profile of the other instance that was not stored: as it would have
/// been taken over (without an id), and what is wrong with it. The window
/// opens it in the form of the page "SSH", where the user adjusts and saves
/// it. Read from files of another instance: data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyToAdjust {
    pub profile: Box<SshProfile>,
    pub problems: Vec<SshFieldProblem>,
}

/// What did not travel with a copy that was stored, by the name of the
/// copy. The way to the host, with every jump host, always travels; what
/// belongs to the other instance never does, and this says which of it the
/// original had. (Stored passwords and passphrases never travel either;
/// whether the original had any is not looked at.)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyLeftBehind {
    /// What the user calls the profile, or user and host. Data.
    pub name: String,
    /// It logged in with a key of Mimir's (in the vault or on a hardware
    /// key of the other instance): the copy logs in as OpenSSH is
    /// configured.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mimir_key: bool,
    /// Its hooks were switched on, checked, recorded more than the usual or
    /// decided nothing but a bar list: each instance sets hooks up on a host for itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hooks: bool,
    /// It named sets of rules, which are the other instance's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sets: bool,
    /// It named another source of secrets than the vault.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret_source: bool,
}

impl CopyLeftBehind {
    /// Whether anything the original had stayed behind.
    pub fn any(&self) -> bool {
        self.mimir_key || self.hooks || self.sets || self.secret_source
    }
}
