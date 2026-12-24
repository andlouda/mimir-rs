//! Why Mimir did not write the settings file of Claude Code on a host
//! (`docs/SPEC.md`, "Hooks über SSH"): a closed list, worded by the window
//! in the language of the user. The words here are for a log.

use mimir_proto::{ErrorCode, OpenPlace};

/// Why the file on the host is as it was, or that nobody knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SettingsRefused {
    #[error("the settings file or ~/.claude on the host is a link: Mimir does not write it")]
    Link,
    #[error("the settings file, its backup or ~/.claude on the host is not what it should be")]
    NotPlain,
    #[error("the settings file or ~/.claude on the host belongs to another user: Mimir does not write it")]
    Foreign,
    #[error("others can change the settings file, ~/.claude or the home on the host ({0:?}): Mimir does not write there")]
    OpenToOthers(OpenPlace),
    #[error("the settings file on the host changed since it was read: nothing was written")]
    Changed,
    #[error("the host lacks cmp or mktemp, without which the settings file is not written")]
    ToolsMissing,
    #[error("the settings file on the host could not be written and is as it was")]
    NotWritten,
    #[error(
        "the connection ended while the settings file was written: whether it was is not known"
    )]
    NotKnown,
}

impl SettingsRefused {
    /// The code the window has words for.
    pub fn code(self) -> ErrorCode {
        match self {
            Self::Link => ErrorCode::HostSettingsLink,
            Self::NotPlain => ErrorCode::HostSettingsNotPlain,
            Self::Foreign => ErrorCode::HostSettingsForeign,
            Self::OpenToOthers(_) => ErrorCode::HostSettingsOpen,
            Self::Changed => ErrorCode::HostSettingsChanged,
            Self::ToolsMissing => ErrorCode::HostSettingsTools,
            Self::NotWritten => ErrorCode::HostSettingsNotWritten,
            Self::NotKnown => ErrorCode::HostSettingsNotKnown,
        }
    }
}
