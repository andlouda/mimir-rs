//! The keys a client can send by name (`Tool::SendKey`).

use serde::{Deserialize, Serialize};

use super::Level;

/// A key that `Tool::SendKey` can send. The list is closed: a name that is
/// not here is not understood. Letters and the space are text
/// (`Tool::WriteText`), Enter is `Tool::SendEnter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NamedKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Tab,
    ShiftTab,
    Backspace,
    Delete,
    Escape,
    CtrlC,
    CtrlD,
}

impl NamedKey {
    /// Every key, in the order of the variants.
    pub const ALL: [NamedKey; 15] = [
        NamedKey::Up,
        NamedKey::Down,
        NamedKey::Left,
        NamedKey::Right,
        NamedKey::Home,
        NamedKey::End,
        NamedKey::PageUp,
        NamedKey::PageDown,
        NamedKey::Tab,
        NamedKey::ShiftTab,
        NamedKey::Backspace,
        NamedKey::Delete,
        NamedKey::Escape,
        NamedKey::CtrlC,
        NamedKey::CtrlD,
    ];

    /// The names of all keys as they stand on the wire, in the order of
    /// `ALL`.
    pub const NAMES: [&'static str; 15] = [
        "up",
        "down",
        "left",
        "right",
        "home",
        "end",
        "page_up",
        "page_down",
        "tab",
        "shift_tab",
        "backspace",
        "delete",
        "escape",
        "ctrl_c",
        "ctrl_d",
    ];

    /// The name of the key as it stands on the wire.
    pub fn name(self) -> &'static str {
        match self {
            NamedKey::Up => "up",
            NamedKey::Down => "down",
            NamedKey::Left => "left",
            NamedKey::Right => "right",
            NamedKey::Home => "home",
            NamedKey::End => "end",
            NamedKey::PageUp => "page_up",
            NamedKey::PageDown => "page_down",
            NamedKey::Tab => "tab",
            NamedKey::ShiftTab => "shift_tab",
            NamedKey::Backspace => "backspace",
            NamedKey::Delete => "delete",
            NamedKey::Escape => "escape",
            NamedKey::CtrlC => "ctrl_c",
            NamedKey::CtrlD => "ctrl_d",
        }
    }

    /// The level that sending this key needs. Keys that only move or change
    /// text are `Level::Write`; keys that trigger, abort or end something
    /// are `Level::Run`, confirmed by the user every time.
    pub fn level(self) -> Level {
        match self {
            NamedKey::Up
            | NamedKey::Down
            | NamedKey::Left
            | NamedKey::Right
            | NamedKey::Home
            | NamedKey::End
            | NamedKey::PageUp
            | NamedKey::PageDown
            | NamedKey::Tab
            | NamedKey::ShiftTab
            | NamedKey::Backspace
            | NamedKey::Delete => Level::Write,
            NamedKey::Escape | NamedKey::CtrlC | NamedKey::CtrlD => Level::Run,
        }
    }

    /// Whether the key only moves or edits where a shell waits at its
    /// prompt, so that it may go in there without a question. A list of
    /// what may, never of what may not: a key that is added is no part of
    /// it until somebody has thought about it. Tab is not: zsh expands the
    /// word at the cursor, `$(…)` in it included, and every shell runs the
    /// functions and programs of the completion, all without Enter
    /// (finding P1 of the fifth review).
    pub fn is_inert_at_a_prompt(self) -> bool {
        matches!(
            self,
            NamedKey::Up
                | NamedKey::Down
                | NamedKey::Left
                | NamedKey::Right
                | NamedKey::Home
                | NamedKey::End
                | NamedKey::PageUp
                | NamedKey::PageDown
                | NamedKey::Backspace
                | NamedKey::Delete
        )
    }
}
