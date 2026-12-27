//! The sessions on hosts and on this machine, as the core remembers and
//! describes them.

use serde::{Deserialize, Serialize};

use crate::PaneId;

/// A session on a host that Mimir remembers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostSession {
    /// The id of the SSH profile the session belongs to.
    pub profile: String,
    /// The name of the session on Mimir's tmux server of the host.
    pub session: String,
}

/// A session on the host of a profile as the window lists it in the
/// sidebar: its name, and what the host could say of it. Only the window
/// asks for this ([`crate::Request::DescribeSessionsOnHost`]); no tool of the
/// control interface hands any of it to a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionOnHost {
    /// The name of the session on Mimir's tmux server of the host.
    pub session: String,
    /// What runs in front in the session, found as the program in front
    /// of a pane is: at most 32 characters of ASCII letters, digits, `.`,
    /// `_`, `+` and `-`. `None` where the host could not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// How long the session has been there, in seconds, by the clock of
    /// the host. `None` where the host could not say, or said something
    /// that cannot be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_seconds: Option<u64>,
    /// Where the program of the session works, in the form a header shows
    /// a directory (see [`crate::PaneForeground`]). `None` where the host could
    /// not say it in that form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    /// A tmux client is attached to the session. For a session that no
    /// pane of the window shows, that client is elsewhere: another Mimir,
    /// or a `tmux attach` over a plain `ssh`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub attached: bool,
}

/// Where the shell of a pane in a session on this machine works
/// ([`crate::Request::SessionDirectories`]): a path as the system tells it, held
/// by the core to an absolute path in UTF-8 without control characters of
/// at most 4096 bytes. It is a place, never what is in it; no tool of the
/// control interface is told it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionDirectory {
    /// The pane that shows the session.
    pub pane: PaneId,
    /// The name of the session on Mimir's tmux server of this machine.
    pub session: String,
    pub directory: String,
}
