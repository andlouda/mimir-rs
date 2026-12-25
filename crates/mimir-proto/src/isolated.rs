//! What the core tells the window of the panes that ran isolated
//! (`Request::IsolatedPanes`; `docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", "Was das Fenster davon liest").
//!
//! The entries are the core's: nobody else reads them from the disk. The
//! window gets them for the section "Isolierte Panes" of the page of the
//! sessions, and the times each machine had an isolated pane, for the
//! offer to resume an earlier session isolated. Nothing out of a pane is
//! in any of it. No tool of the control interface leads here.

use serde::{Deserialize, Serialize};

use crate::IsolatedHow;

/// How an isolation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationEnded {
    /// The user lifted it.
    Lifted,
    /// The pane went while it stood.
    Gone,
}

/// One time a pane ran isolated, as the page shows it. Exactly these
/// fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolatedPaneInfo {
    /// The number of the pane.
    pub pane: u64,
    /// The session it was held in; `None` for a pane without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_in: Option<String>,
    /// The id of the profile of its host; `None` for this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Since when, in milliseconds since the Unix epoch.
    pub since_ms: u64,
    /// When the isolation ended; `None` while it stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// How it ended; `None` while it stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<IsolationEnded>,
    /// When the user lifted it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifted_ms: Option<u64>,
    /// How it came.
    pub how: IsolatedHow,
}

/// A machine, by who one is there: the host and the user as the profiles
/// name them. This machine is one, however it is reached.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case", deny_unknown_fields)]
pub enum Machine {
    /// This machine, as the user who runs Mimir: without a profile, or
    /// through a profile that leads back here.
    Here {},
    /// A host and a user there.
    Host { host: String, user: String },
    /// A profile that is not there any more or does not read: nobody can
    /// say which machine it was. Named by the id of the profile.
    Unknown { profile: String },
}

/// One time span in which a machine had an isolated pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolationInterval {
    pub since_ms: u64,
    /// `None`: still isolated. Also for a pane that went while its
    /// isolation stood and whose session still runs, or of which that
    /// cannot be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
}

/// The times one machine had an isolated pane, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineIsolation {
    pub machine: Machine,
    pub intervals: Vec<IsolationInterval>,
}
