//! Mouse events as bytes for a program that asked for the mouse.
//!
//! The encodings are those of xterm, from the section "Mouse Tracking" of
//! its document "XTerm Control Sequences" (patch 379):
//!
//! - The original one: `CSI M` and three bytes, each a value plus 32: the
//!   event code, the column and the row. The upper left cell is 1,1. A byte
//!   ends at 255, so columns and rows end at 223.
//! - UTF-8 (mode 1005): the same, but a value above 127 is sent as a UTF-8
//!   character of two bytes, which reaches column and row 2015.
//! - SGR (mode 1006): `CSI <`, then code, column and row as decimal numbers
//!   with semicolons between them, then `M`, or `m` for a release. Nothing
//!   is added to the code and there is no last column.
//!
//! The event code is the button (left 0, middle 1, right 2; the wheel is
//! 64 upwards and 65 downwards) plus 4 for Shift, 8 for Alt (Meta in xterm)
//! and 16 for Control, plus 32 when the pointer moved. A release has the
//! code 3 instead of its button, except in SGR, where the `m` marks it. The
//! wheel is never released.

use crate::keys::KeyModifiers;

/// What the original encoding adds to every value to get a printable byte.
const OFFSET: u8 = 32;
/// The code that stands for a button where none is named: a release in the
/// original encoding, and a movement with no button held. For the movement
/// the document names no code; 3 is what xterm sends.
const NO_BUTTON: u8 = 3;
/// What a movement adds to the code.
const MOTION: u8 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

impl MouseButton {
    fn code(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
            Self::WheelUp => 64,
            Self::WheelDown => 65,
        }
    }

    fn is_wheel(self) -> bool {
        matches!(self, Self::WheelUp | Self::WheelDown)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    /// The pointer moved to another cell; the button of the event is the
    /// one that is held, if any.
    Motion,
}

/// Which events a program asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MouseReporting {
    #[default]
    Off,
    /// Presses, releases and the wheel (mode 1000).
    Clicks,
    /// Also movement while a button is held (mode 1002).
    Drag,
    /// Also all other movement (mode 1003).
    Motion,
}

/// How a program asked to be told about the mouse (`Terminal::mouse_modes`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MouseModes {
    pub reporting: MouseReporting,
    /// The SGR encoding (mode 1006). It counts if both encodings are set.
    pub sgr: bool,
    /// The UTF-8 encoding (mode 1005).
    pub utf8: bool,
}

/// The bytes to send for a mouse event at a cell of the screen, `column`
/// and `row` counted from 0; `None` if the program did not ask for the
/// event or its encoding has no room for the cell.
///
/// A movement is to be passed on once for every cell the pointer enters.
/// Events that cannot happen are not reported: a press, or a release,
/// without a button, and a release or a movement with the wheel.
pub fn encode_mouse(
    action: MouseAction,
    button: Option<MouseButton>,
    modifiers: KeyModifiers,
    column: usize,
    row: usize,
    modes: MouseModes,
) -> Option<Vec<u8>> {
    let drag = match modes.reporting {
        MouseReporting::Off => return None,
        MouseReporting::Clicks => false,
        MouseReporting::Drag | MouseReporting::Motion => true,
    };
    let any_motion = modes.reporting == MouseReporting::Motion;

    // The code as SGR sends it, still without the modifier keys.
    let code = match action {
        MouseAction::Press => button?.code(),
        MouseAction::Release => button.filter(|button| !button.is_wheel())?.code(),
        MouseAction::Motion => match button {
            Some(button) if drag && !button.is_wheel() => button.code() + MOTION,
            None if any_motion => NO_BUTTON + MOTION,
            _ => return None,
        },
    };
    let modifiers = 4 * u8::from(modifiers.shift)
        + 8 * u8::from(modifiers.alt)
        + 16 * u8::from(modifiers.control);
    let released = action == MouseAction::Release;

    if modes.sgr {
        let code = code + modifiers;
        let (column, row) = (column.checked_add(1)?, row.checked_add(1)?);
        let last = if released { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{column};{row}{last}").into_bytes());
    }

    // Without the `m` of SGR a release cannot name its button.
    let code = if released { NO_BUTTON } else { code };
    let mut report = vec![0x1b, b'[', b'M', OFFSET + code + modifiers];
    push_position(&mut report, column, modes.utf8)?;
    push_position(&mut report, row, modes.utf8)?;
    Some(report)
}

/// Appends a column or a row, counted from 0, in the original encoding or
/// in its UTF-8 form; `None` if it does not fit. The event code needs no
/// such care: with the buttons and keys known here it stays below 128,
/// where both forms are the same byte.
fn push_position(report: &mut Vec<u8>, index: usize, utf8: bool) -> Option<()> {
    // The program counts from 1.
    let position = u32::try_from(index).ok()?.checked_add(1)?;
    let value = position.checked_add(u32::from(OFFSET))?;
    if utf8 {
        // U+07FF is the last character of two bytes.
        if value > 0x7ff {
            return None;
        }
        let mut buffer = [0; 4];
        let character = char::from_u32(value)?;
        report.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
    } else {
        report.push(u8::try_from(value).ok()?);
    }
    Some(())
}
