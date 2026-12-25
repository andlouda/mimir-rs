//! What stands on a host for Mimir's checking hook, against what its
//! profile says (`docs/SPEC.md`, "Was der prüfende Hook auf einem Host
//! tut").
//!
//! What a profile says of its checking hook (whether it checks, how it
//! decides, by which bar list, for which kind of agents) reaches the host
//! only as the entry a setup writes into the settings file there. The
//! window must never show the wish of the profile as the fact on the host
//! (finding S4 of the second review of 24 December 2026): the core compares
//! the entry it last read on the host with the one a setup would write now,
//! and says which of these it is.

use serde::{Deserialize, Serialize};

/// The checking entry on a host against what a setup would write now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostCheckEntry {
    /// The core has not read the settings file of the host in this run, or
    /// could not read it as a settings file: nothing can be said.
    #[default]
    Unknown,
    /// What stands there is what the profile says: the entry a setup would
    /// write now, or none where the profile does not check.
    AsProfile,
    /// The profile checks, and the file has no checking entry of Mimir's.
    Missing,
    /// A checking entry of Mimir's stands there that a setup would replace
    /// or take out: it decides another way, carries another bar list or
    /// none, is for another kind of agents, is of an older form, or stands
    /// there although the profile does not check.
    Other,
}

impl HostCheckEntry {
    /// Whether this is the default, which a message leaves out.
    pub fn is_default(&self) -> bool {
        *self == Self::Unknown
    }

    /// Whether the host is known to decide otherwise than the profile says:
    /// the window then says "set up again" instead of the profile's wish.
    pub fn differs(self) -> bool {
        matches!(self, Self::Missing | Self::Other)
    }
}
