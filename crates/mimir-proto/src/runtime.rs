//! What the program of a pane runs in (`docs/SPEC.md`, "Laufzeit eines
//! Panes").

use serde::{Deserialize, Serialize};

/// What a pane runs in. Later ones (a container, a small virtual machine)
/// become further values; nothing takes an unknown one for one of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneRuntime {
    /// As in any other terminal: a program in it reaches every other pane of
    /// the user, over tmux, its terminal or its processes.
    Plain,
    /// Namespaces of its own: no way to another pane's tmux, terminal or
    /// processes, nor to Mimir's files.
    #[default]
    Box,
}

impl PaneRuntime {
    /// Every runtime there is.
    pub const ALL: [Self; 2] = [Self::Plain, Self::Box];

    /// The word for it in settings, messages and the log.
    pub fn word(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Box => "box",
        }
    }
}

/// Why a machine makes no box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhyNoBox {
    /// Ordinary users get no namespaces: switched off, or none left.
    NamespacesOff,
    /// A policy of the system refuses them (AppArmor).
    Policy,
    /// `/proc` cannot be mounted anew: Mimir runs in a container itself.
    NoProc,
    /// The pane is on a host: boxes there are not built.
    Host,
    /// It failed, and nothing says why.
    Unknown,
}

impl WhyNoBox {
    /// Every reason there is.
    pub const ALL: [Self; 5] = [
        Self::NamespacesOff,
        Self::Policy,
        Self::NoProc,
        Self::Host,
        Self::Unknown,
    ];

    /// The word for it in messages.
    pub fn word(self) -> &'static str {
        match self {
            Self::NamespacesOff => "namespaces_off",
            Self::Policy => "policy",
            Self::NoProc => "no_proc",
            Self::Host => "host",
            Self::Unknown => "unknown",
        }
    }
}
