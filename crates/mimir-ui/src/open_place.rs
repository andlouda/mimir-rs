//! Which place others can change beside a settings file of Claude Code, and
//! how Mimir knows, in words (`docs/SPEC.md`, "Nur dort, wo niemand sonst
//! schreibt"; review of the patch, S4).
//!
//! The rule fails closed, so its words have to say what would open it: which
//! of the three places it is, and whether somebody *can* write there or
//! Mimir only *cannot prove* that nobody else can. Each reason names what
//! takes it away.

use mimir_proto::{OpenPart, OpenPlace, OpenWhy};
use rust_i18n::t;

/// The place, as it is called on this machine or on a host.
pub fn part(place: OpenPlace, on_host: bool) -> String {
    match (place.part, on_host) {
        (OpenPart::File, false) => t!("hooks.open_part_file"),
        (OpenPart::Directory, false) => t!("hooks.open_part_directory"),
        (OpenPart::Above, false) => t!("hooks.open_part_above"),
        (OpenPart::File, true) => t!("hooks.host_open_part_file"),
        (OpenPart::Directory, true) => t!("hooks.host_open_part_directory"),
        (OpenPart::Above, true) => t!("hooks.host_open_part_above"),
    }
    .into_owned()
}

/// The reason, with what takes it away.
pub fn why(place: OpenPlace) -> String {
    match place.why {
        OpenWhy::Everybody => t!("hooks.open_why_everybody"),
        OpenWhy::Group => t!("hooks.open_why_group"),
        OpenWhy::AccessList => t!("hooks.open_why_access_list"),
        OpenWhy::Owner => t!("hooks.open_why_owner"),
        OpenWhy::NotRead => t!("hooks.open_why_not_read"),
    }
    .into_owned()
}

/// The state of a file that is not written for it, on the page of the
/// hooks.
pub fn state(place: OpenPlace, on_host: bool) -> String {
    let (part, why) = (part(place, on_host), why(place));
    if on_host {
        t!("hooks.host_state_open", part = part, why = why)
    } else {
        t!("hooks.state_open", part = part, why = why)
    }
    .into_owned()
}

/// Why a save on this machine did not happen.
pub fn save_error(place: OpenPlace) -> String {
    t!(
        "hooks.error_open",
        part = part(place, false),
        why = why(place)
    )
    .into_owned()
}
