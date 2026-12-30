//! The line about a yes of the user's that came to nothing (`docs/SPEC.md`,
//! "Jede Ursache hat ihre eigene Meldung und eine Zeile im Protokoll"): the
//! word of the reason, and where they are known the directory of Mimir's it is
//! about, the error of the system and the two numbers that did not fit. Never
//! a key, what a vault, an entry or a pane says, a command or a name.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{MAX_LINE_BYTES, USER};
use crate::access::{Void, VoidReason};
use crate::trouble::Trouble;

/// The word of the entry ([`super::SEAL_ACTIONS`]).
pub const YES_VOID: &str = "yes_void";
/// The most bytes the directory may have in a line. A longer one is left out.
const MAX_PLACE_BYTES: usize = 1024;

/// What the line says beside its word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoidDetails {
    /// The word of a [`VoidReason`].
    pub why: String,
    /// The directory of Mimir's it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The kind of the error ([`Trouble::word`]) and its number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_error: Option<i32>,
    /// The count or the time the yes went by, and the one there was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<u64>,
}

fn is_place(place: &str) -> bool {
    place.starts_with('/')
        && place.len() <= MAX_PLACE_BYTES
        && !place.chars().any(char::is_control)
}

impl VoidDetails {
    pub fn of(void: &Void) -> Self {
        let place = void.place.as_deref().and_then(|place| place.to_str());
        let (expected, found) = void.counts.unzip();
        Self {
            why: void.reason.word().to_owned(),
            place: place.filter(|place| is_place(place)).map(str::to_owned),
            kind: void.trouble.map(|trouble| trouble.word().to_owned()),
            os_error: void.trouble.and_then(|trouble| trouble.os_error),
            expected,
            found,
        }
    }

    /// The reason, for the page "Log". Every line that was read has one.
    pub fn reason(&self) -> Option<VoidReason> {
        VoidReason::of_word(&self.why)
    }

    fn fit(&self) -> bool {
        self.reason().is_some()
            && self.place.as_deref().is_none_or(is_place)
            && self.kind.as_deref().is_none_or(Trouble::is_word)
    }
}

/// The line, or nothing if it holds what the log does not take.
pub(super) fn encode(time: u64, void: &VoidDetails) -> Option<String> {
    if !void.fit() {
        return None;
    }
    let said = serde_json::to_string(void).ok()?;
    let line = format!(
        "{{\"time\":{time},\"role\":\"{USER}\",\"client\":\"{}\",\"tool\":\"{YES_VOID}\",\"void\":{said},\"outcome\":\"done\"}}\n",
        crate::access::WINDOW,
    );
    (line.len() <= MAX_LINE_BYTES).then_some(line)
}

/// What stands under `void` in a line of this role and tool: `None` for a line
/// that is damaged.
pub(super) fn decode(said: Option<Value>, role: &str, tool: &str) -> Option<Option<VoidDetails>> {
    let Some(said) = said else {
        return Some(None);
    };
    if role != USER || tool != YES_VOID {
        return None;
    }
    let void: VoidDetails = serde_json::from_value(said).ok()?;
    void.fit().then_some(Some(void))
}
