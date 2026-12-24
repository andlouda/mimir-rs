//! Whether the typefaces Mimir is drawn in are installed (`docs/SPEC.md`,
//! "Schriften"; finding P8 of the audit of 25 December 2026).
//!
//! Mimir names two families ([`MONO_FONT`], [`PROSE_FONT`]) and ships no
//! font file. On a machine without them GPUI draws in whatever it falls
//! back to, possibly a proportional face: the columns of the terminal then
//! do not line up, and nothing said why. The start looks, and says it with
//! the package to install.

use rust_i18n::t;

use crate::theme::{MONO_FONT, PROSE_FONT};

/// The families Mimir needs, in the order they are named to the user.
pub const NEEDED: [&str; 2] = [MONO_FONT, PROSE_FONT];

/// Which of the needed families are not among the installed ones. Names
/// are compared without regard to case, as font systems do.
pub fn missing(installed: &[String]) -> Vec<&'static str> {
    NEEDED
        .into_iter()
        .filter(|needed| {
            !installed
                .iter()
                .any(|family| family.eq_ignore_ascii_case(needed))
        })
        .collect()
}

/// What the window says at the start where a family is missing; `None`
/// where both are there. An empty list of installed families says nothing
/// either way: a text system that cannot list its fonts (the one of the
/// tests) is no machine without fonts.
pub fn notice(installed: &[String]) -> Option<String> {
    if installed.is_empty() {
        return None;
    }
    let missing = missing(installed);
    (!missing.is_empty())
        .then(|| t!("notice.fonts_missing", fonts = missing.join(", ")).into_owned())
}
