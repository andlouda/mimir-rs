//! The permission mode an agent runs in (`docs/SPEC.md`, "Der Modus des
//! Agenten"), as Claude Code names it in the input of its hooks.

use serde::{Deserialize, Serialize};

/// How Claude Code decides about the calls of an agent by itself. What an
/// agent said of itself, or a process on its host said for it: data to show,
/// never a reason to decide anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PermissionMode {
    #[serde(rename = "default")]
    Default,
    #[serde(rename = "plan")]
    Plan,
    #[serde(rename = "acceptEdits")]
    AcceptEdits,
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "dontAsk")]
    DontAsk,
    /// Claude Code asks about nothing and refuses nothing by its rules.
    #[serde(rename = "bypassPermissions")]
    BypassPermissions,
    /// One Mimir has no word for.
    #[serde(rename = "other")]
    Other,
}

impl PermissionMode {
    pub const ALL: [PermissionMode; 7] = [
        PermissionMode::Default,
        PermissionMode::Plan,
        PermissionMode::AcceptEdits,
        PermissionMode::Auto,
        PermissionMode::DontAsk,
        PermissionMode::BypassPermissions,
        PermissionMode::Other,
    ];

    /// The word as Claude Code writes it, or `other`: as it travels, and as
    /// it stands in the record.
    pub fn word(self) -> &'static str {
        match self {
            PermissionMode::Default => "default",
            PermissionMode::Plan => "plan",
            PermissionMode::AcceptEdits => "acceptEdits",
            PermissionMode::Auto => "auto",
            PermissionMode::DontAsk => "dontAsk",
            PermissionMode::BypassPermissions => "bypassPermissions",
            PermissionMode::Other => "other",
        }
    }

    /// The mode of exactly this word.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.word() == word)
    }
}
