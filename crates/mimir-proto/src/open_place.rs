//! Which place others can change, and how Mimir knows: beside a settings
//! file of Claude Code that Mimir shows and does not write
//! (`docs/SPEC.md`, "Nur dort, wo niemand sonst schreibt").
//!
//! One of three places counts (the file, its directory, the directory above
//! that one), and the first that is open is named with its reason, so that
//! the user is told what to change and not only that something is wrong.

use serde::{Deserialize, Serialize};

/// Which of the three places it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenPart {
    /// The settings file itself.
    File,
    /// The directory it is in (`~/.claude`).
    Directory,
    /// The directory above that one (the home).
    Above,
}

/// Why the place counts as open to others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenWhy {
    /// Everybody may write there.
    Everybody,
    /// Its group may write there, and Mimir cannot prove that the group has
    /// nobody but the user: not a finding that somebody else is in it.
    Group,
    /// It has an access control list.
    AccessList,
    /// The directory above belongs to another user who is not root: its
    /// owner can put another directory in the place of the user's.
    Owner,
    /// Its permissions could not be read.
    NotRead,
}

/// The place and the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenPlace {
    pub part: OpenPart,
    pub why: OpenWhy,
}

impl OpenPart {
    /// Every part, in the order the places are looked at on a host.
    pub const ALL: [Self; 3] = [Self::File, Self::Directory, Self::Above];

    /// The word a script on a host says for it.
    pub fn word(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
            Self::Above => "above",
        }
    }
}

impl OpenWhy {
    /// Every reason, in the order a script on a host numbers them.
    pub const ALL: [Self; 5] = [
        Self::Everybody,
        Self::Group,
        Self::AccessList,
        Self::Owner,
        Self::NotRead,
    ];

    /// The word a script on a host says for it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Everybody => "everybody",
            Self::Group => "group",
            Self::AccessList => "access_list",
            Self::Owner => "owner",
            Self::NotRead => "not_read",
        }
    }
}
