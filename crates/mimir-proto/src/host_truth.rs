//! What stands on an SSH host of Mimir's, as the core read it there
//! (`docs/SPEC.md`, "Was auf einem Host steht"; findings H1, M1 and M2 of
//! the audit of the hooks on hosts, 25 December 2026).
//!
//! The pages said what a profile *wants* (its switches) as if it were what
//! the host *has*. Whether Mimir's entries are in the settings file of a
//! host, which of them, in which mode and at which level, is known only
//! from that file as it was read. [`HostStanding`] is the one answer of the
//! core to that, held against the wish of the profile part by part; every
//! surface takes its words from it. [`HostInventory`] lists everything of
//! Mimir's on a host, beyond the settings file, with what a removal does
//! to each thing and why.

use serde::{Deserialize, Serialize};

/// One part of Mimir's hooks on a host (reporting, checking, recording, the
/// rules for permissions) against what its profile says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartStanding {
    /// Nothing can be said: see [`HostFileRead`].
    #[default]
    Unknown,
    /// The host has what the profile says: the entries a setup would write
    /// now, or none where the profile wants none.
    AsWanted,
    /// The profile wants it, and the host does not have it: set up.
    WantedNotOnHost,
    /// The host has it, and the profile does not want it: remove. It works
    /// on the host all the same.
    OnHostNotWanted,
    /// The host has it otherwise than a setup would write it now: in
    /// another mode, at another level, of another version, or in part.
    Other,
    /// The entries stand there as the profile says, and the file itself
    /// switches every hook off: nothing of it runs (finding M3 of the review
    /// of 26 December 2026).
    SwitchedOff,
}

impl PartStanding {
    /// Whether the host is known to stand otherwise than the profile says.
    pub fn differs(self) -> bool {
        matches!(
            self,
            Self::WantedNotOnHost | Self::OnHostNotWanted | Self::Other | Self::SwitchedOff
        )
    }
}

/// Whether the core has read the settings file of a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostFileRead {
    /// Not in this run: there was no connection to read it over.
    #[default]
    NotRead,
    /// Read, and understood as a settings file (or there is none).
    Read,
    /// The last try failed, or what stands there is no settings file Mimir
    /// understands: nothing is said of its parts.
    CannotBeRead,
}

/// What stands on a host of Mimir's hooks, from its settings file as the
/// core last read it, against what the profile says now. Counts and fixed
/// words only: nothing of the file itself.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostStanding {
    pub read: HostFileRead,
    /// When the core last tried to read the file, in milliseconds since
    /// the Unix epoch; `None` where it never did. What is said here is as
    /// old as that, and the pages say so once it is more than a few
    /// minutes (finding HT-L11 of the review of 25 December 2026).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<u64>,
    /// A write of Mimir's to the file may still be under way on the host
    /// (its temporary directory is there): what was read may not be the
    /// end of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub writing: bool,
    /// The file switches every hook off, Mimir's and all others.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub switched_off: bool,
    pub reporting: PartStanding,
    /// How many of Mimir's reporting entries of today's form stand there,
    /// and how many a setup writes.
    #[serde(default)]
    pub reporting_on: u32,
    #[serde(default)]
    pub reporting_all: u32,
    pub checking: PartStanding,
    /// How the checking entry on the host decides and for which kind of
    /// agents, where one of today's form stands there. This is the host's
    /// word, not the profile's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checking_mode: Option<crate::ssh::HookMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checking_agents: Option<crate::ssh::HostAgents>,
    pub recording: PartStanding,
    /// The level the recording entries on the host name, where they are
    /// whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded: Option<crate::RecordLevel>,
    /// The rules of `permissions.deny` that come with checking.
    pub deny: PartStanding,
    /// How many of them stand there, and how many a setup writes.
    #[serde(default)]
    pub deny_rules: u32,
    #[serde(default)]
    pub deny_all: u32,
    /// Entries that are Mimir's by their mark and that another build wrote:
    /// a setup replaces them, a removal takes them.
    #[serde(default)]
    pub other_version: u32,
    /// Hooks in the file that are not Mimir's: the user's own, or those of
    /// another instance. Mimir never changes them.
    #[serde(default)]
    pub foreign: u32,
}

impl HostStanding {
    /// Whether this is the default, which a message leaves out.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The four parts, in the order the page shows them.
    pub fn parts(&self) -> [PartStanding; 4] {
        [self.reporting, self.checking, self.recording, self.deny]
    }

    /// Whether the host is known to stand otherwise than its profile says,
    /// in any part: the pages then say "set up again" or "remove" instead
    /// of the profile's wish.
    pub fn differs(&self) -> bool {
        self.parts().into_iter().any(PartStanding::differs) || self.other_version > 0
    }

    /// Whether anything of Mimir's is known to stand in the file.
    pub fn has_mimirs(&self) -> bool {
        self.read == HostFileRead::Read
            && (self.reporting_on > 0
                || self.other_version > 0
                || self.recorded.is_some()
                || self.checking_mode.is_some()
                || matches!(
                    self.checking,
                    PartStanding::OnHostNotWanted | PartStanding::Other
                )
                || matches!(
                    self.recording,
                    PartStanding::OnHostNotWanted | PartStanding::Other
                ))
    }
}

/// Why rules of `permissions.deny` that equal Mimir's stay where Mimir's
/// are taken out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptRulesWhy {
    /// They stood in the file before Mimir's setup (the backup has them).
    YoursBefore,
    /// The file from before Mimir is not there to say whose they are: none
    /// is taken.
    NotKnown,
}

/// The rules of `permissions.deny` a plan leaves although they equal
/// Mimir's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptRules {
    /// The rules, fixed words of Mimir's list.
    pub rules: Vec<String>,
    pub why: KeptRulesWhy,
}

/// A thing of Mimir's on a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostThing {
    /// Mimir's reporting entries in the settings file.
    ReportingEntries,
    /// Mimir's checking entry there.
    CheckingEntries,
    /// Mimir's recording entries there.
    RecordingEntries,
    /// Mimir's rules of `permissions.deny` there.
    DenyRules,
    /// The backup of the settings file from before Mimir's setup.
    Backup,
    /// Mimir's note beside the settings file of which rules of
    /// `permissions.deny` stood there when it added its own: one number.
    RulesNote,
    /// Directories a write of Mimir's that was cut off left beside the
    /// settings file, each with a copy of it.
    TemporaryCopies,
    /// A `~/.claude` that holds nothing but what Mimir put there.
    ClaudeDirectory,
    /// The socket of this device and profile in Mimir's directory.
    OwnSocket,
    /// A socket of another device, profile or earlier installation.
    OtherSocket,
    /// Something in Mimir's directory that is no socket of Mimir's.
    ForeignInDirectory,
    /// Mimir's directory below the home.
    SocketDirectory,
    /// Sessions on Mimir's tmux server on the host.
    Sessions,
    /// Files Mimir uploaded to be pasted.
    Uploads,
}

/// Why a thing stays where Mimir's things are removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StaysWhy {
    /// It was the user's before Mimir's setup.
    YoursBefore,
    /// Nobody can say whose it is.
    NotKnownWhose,
    /// Another Mimir listens on it right now.
    SomebodyListens,
    /// The host has nothing that could tell whether somebody listens.
    CannotAsk,
    /// It is not Mimir's.
    NotMimirs,
    /// Something that stays is in it.
    NotEmpty,
    /// It is a link: Mimir does not follow it.
    Link,
    /// It holds the user's settings from before the setup, and the file is
    /// not the same any more.
    DiffersFromFile,
    /// They are the user's running work: ended on the page of the sessions.
    RunningWork,
    /// Mimir takes them away by itself: copies of a write older than a day
    /// with the next write, uploads a week after they came.
    GoesLater,
}

/// One thing of Mimir's on a host, and what a removal does to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostThingRow {
    pub thing: HostThing,
    /// How many of it.
    pub count: u32,
    /// Its name on the host, for a socket: data from the host, of the
    /// characters Mimir's own names have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `None`: a removal takes it. Otherwise why it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stays: Option<StaysWhy>,
}

/// Everything of Mimir's on a host, read just now and changed by nothing,
/// with what the removal it belongs to does to each thing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostInventory {
    pub rows: Vec<HostThingRow>,
    /// Mimir's directory holds more than was looked at: the rest is not
    /// listed, and the directory stays.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

impl HostInventory {
    /// Whether a removal leaves anything on the host.
    pub fn leaves_something(&self) -> bool {
        self.more || self.rows.iter().any(|row| row.stays.is_some())
    }
}
