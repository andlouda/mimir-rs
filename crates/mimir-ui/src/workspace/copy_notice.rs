//! What the window says after a copy that left something out
//! (docs/SPEC.md, "Kopiert und gelesen wird, was zu sehen ist": "Nie
//! still"). A copy takes what the screen shows and drops the frame of a
//! whole box; the user is told, and the menu of the pane offers the text
//! as it is.

use rust_i18n::t;

/// What the line of notices says after a copy that left something out:
/// how many cells hold what the screen does not show, and that the frame
/// of a box went. Never what was left out.
pub(super) fn copy_left_out(blanked: usize, frame: bool) -> String {
    match (blanked, frame) {
        (0, _) => t!("notice.copy_frame").into_owned(),
        (count, false) => t!("notice.copy_blanked", count = count).into_owned(),
        (count, true) => t!("notice.copy_blanked_and_frame", count = count).into_owned(),
    }
}
