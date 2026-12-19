//! Messages of the control interface, shared by core, UI and tests.
//!
//! A client sends a `Request` and gets exactly one `Response`. `Event`s tell
//! a client what happens in the core without being asked. Inside one process
//! the messages travel as values; on a socket each one is a line of JSON
//! (tests/wire_format.rs pins that form).

use serde::{Deserialize, Serialize};

/// Names a pane for as long as the core runs. Never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PaneId(pub u64);

impl std::fmt::Display for PaneId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

/// How the program of a pane ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exit {
    /// It returned this exit code.
    Code(i32),
    /// A signal with this number ended it.
    Signal(i32),
    /// The system did not say how it ended.
    Unknown,
}

/// Which part of a pane `Request::ReadPane` returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadScope {
    /// The rows of the screen.
    Screen,
    /// The scrollback and the screen.
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// Starts a program in a new pane; without `command` the user's shell.
    OpenPane {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<String>,
        columns: u16,
        rows: u16,
    },
    /// Ends the program of the pane and forgets the pane.
    ClosePane { pane: PaneId },
    /// Typed input: the bytes go to the program as they are.
    Input { pane: PaneId, bytes: Vec<u8> },
    /// Pasted text. It goes through the paste rules (`mimir_term::encode_paste`);
    /// `confirmed` is the user's yes after `Response::PasteNeedsConfirmation`.
    Paste {
        pane: PaneId,
        text: String,
        #[serde(default)]
        confirmed: bool,
    },
    /// The pane has a new size, in cells and, if known, pixels per cell.
    Resize {
        pane: PaneId,
        columns: u16,
        rows: u16,
        #[serde(default)]
        cell_width: u16,
        #[serde(default)]
        cell_height: u16,
    },
    /// Returns the text of the pane.
    ReadPane { pane: PaneId, scope: ReadScope },
}

/// Why a request was not carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    UnknownPane,
    /// The program could not be started.
    Spawn,
    /// The program of the pane has ended.
    Exited,
    /// The program does not read its input and too much is waiting already.
    Busy,
    /// The request itself is wrong.
    Invalid,
    /// The core has stopped.
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    PaneOpened {
        pane: PaneId,
    },
    Done,
    /// Nothing was sent: the text has line breaks and the program cannot
    /// tell pasted text from typed text. Ask the user, then repeat the
    /// request with `confirmed`.
    PasteNeedsConfirmation,
    PaneContent {
        text: String,
        columns: u16,
        rows: u16,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
}

/// What happens in the core. The events of one pane arrive in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    PaneOpened {
        pane: PaneId,
        columns: u16,
        rows: u16,
    },
    /// Output of the program, to be fed into the client's copy of the grid.
    Output {
        pane: PaneId,
        bytes: Vec<u8>,
    },
    /// The grid has this size from here on in the stream of `Output`.
    Resized {
        pane: PaneId,
        columns: u16,
        rows: u16,
    },
    Title {
        pane: PaneId,
        title: Option<String>,
    },
    Bell {
        pane: PaneId,
    },
    /// The program has ended. The pane stays until it is closed.
    PaneExited {
        pane: PaneId,
        exit: Exit,
    },
    PaneClosed {
        pane: PaneId,
    },
}
