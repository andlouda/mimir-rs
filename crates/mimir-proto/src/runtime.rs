//! What the program of a pane runs in (`docs/SPEC.md`, "Laufzeit eines
//! Panes").

use serde::{Deserialize, Serialize};

use crate::PaneId;

/// Why a pane has no box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlainWhy {
    /// The user chose it, for this pane or for all.
    Chosen,
    /// None can be made where it runs.
    NoBox(WhyNoBox),
    /// Its session was started without one and goes on as it is.
    StartedSo,
    /// Nobody could say what it runs in: it counts as one without.
    NotKnown,
}

/// What a pane runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneRunsIn {
    pub pane: PaneId,
    pub runtime: PaneRuntime,
    /// Missing for a pane in a box, and there for every other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<PlainWhy>,
}

impl PaneRunsIn {
    /// A pane in a box.
    pub fn boxed(pane: PaneId) -> Self {
        Self {
            pane,
            runtime: PaneRuntime::Box,
            why: None,
        }
    }

    /// A pane without one.
    pub fn plain(pane: PaneId, why: PlainWhy) -> Self {
        Self {
            pane,
            runtime: PaneRuntime::Plain,
            why: Some(why),
        }
    }
}

/// What a pane runs in. Later ones (a container, a small virtual machine)
/// become further values; nothing takes an unknown one for one of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneRuntime {
    /// As in any other terminal: a program in it reaches every other pane of
    /// the user, over tmux, its terminal or its processes. What holds until the
    /// user chooses.
    #[default]
    Plain,
    /// Namespaces of its own: no way to another pane's tmux, terminal or
    /// processes, nor to Mimir's files.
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
    /// Mimir runs as root, for whom a box has no walls.
    Root,
    /// This run does not know the file of its own program, which makes them:
    /// it was gone or replaced when Mimir started (finding N8).
    NoProgram,
    /// The file of Mimir's program is another one since it started.
    ProgramReplaced,
    /// A link the user can lay elsewhere is on the way to one of Mimir's
    /// directories. No box can hold a link: a program would lay it somewhere
    /// else, and what the boxes hide would not be what Mimir uses (finding
    /// N6). Which link it is stands beside this in the messages.
    LinkOnTheWay,
    /// The box that was tried took too long.
    TooSlow,
    /// It failed, and nothing says why: something could not be hidden, or a
    /// directory could not be read.
    Unknown,
}

impl WhyNoBox {
    /// Every reason there is.
    pub const ALL: [Self; 10] = [
        Self::NamespacesOff,
        Self::Policy,
        Self::NoProc,
        Self::Host,
        Self::Root,
        Self::NoProgram,
        Self::ProgramReplaced,
        Self::LinkOnTheWay,
        Self::TooSlow,
        Self::Unknown,
    ];

    /// Whether the machine itself says no, for as long as this run lasts.
    /// Only then does a pane that is to have a box as it is set open without
    /// one. Everything else can be brought about by a program of the user: it
    /// opens nothing, and the user decides.
    pub fn is_machines(self) -> bool {
        match self {
            Self::NamespacesOff | Self::Policy | Self::NoProc | Self::Host | Self::Root => true,
            Self::NoProgram
            | Self::ProgramReplaced
            | Self::LinkOnTheWay
            | Self::TooSlow
            | Self::Unknown => false,
        }
    }

    /// The word for it in messages.
    pub fn word(self) -> &'static str {
        match self {
            Self::NamespacesOff => "namespaces_off",
            Self::Policy => "policy",
            Self::NoProc => "no_proc",
            Self::Host => "host",
            Self::Root => "root",
            Self::NoProgram => "no_program",
            Self::ProgramReplaced => "program_replaced",
            Self::LinkOnTheWay => "link_on_the_way",
            Self::TooSlow => "too_slow",
            Self::Unknown => "unknown",
        }
    }
}
