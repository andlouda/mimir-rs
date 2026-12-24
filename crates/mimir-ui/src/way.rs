//! The way to the host of a profile in words (`docs/SPEC.md`, "Ketten von
//! Jump Hosts"): from this machine through every jump host to the host. The
//! form of a profile, the pane while it connects and the questions about a
//! profile all say it with these words. Every host came from a file or was
//! typed: data.

use mimir_proto::ssh::{HopAt, SshProfile, WayHop};
use rust_i18n::t;

use crate::ai_page::{as_asked, as_data};

/// What stands between two hosts of a way.
const STEP: &str = " \u{2192} ";

/// The parts one after the other, in the order of the way.
pub fn joined(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().collect::<Vec<_>>().join(STEP)
}

/// Hosts of a way with user and port, as data. Empty for none.
pub fn hops(hops: &[WayHop]) -> String {
    joined(hops.iter().map(|hop| as_data(&hop.to_string())))
}

/// The same where the user is asked to confirm them: nothing in them can
/// pose as words of Mimir's ([`as_asked`]).
pub fn hops_asked(hops: &[WayHop]) -> String {
    joined(hops.iter().map(|hop| as_asked(&hop.to_string())))
}

/// "This machine → hop → … → host", by the names of the hosts.
pub fn line<'a>(hosts: impl IntoIterator<Item = &'a str>) -> String {
    let named = hosts.into_iter().map(|host| match host.trim() {
        "" => t!("ssh.way_unnamed").into_owned(),
        host => as_data(host),
    });
    joined(std::iter::once(t!("ssh.way_here").into_owned()).chain(named))
}

/// The same for a profile; `None` for one that is reached directly.
pub fn of_profile(profile: &SshProfile) -> Option<String> {
    (!profile.jumps.is_empty()).then(|| {
        line(
            profile
                .jumps
                .iter()
                .map(|jump| jump.host.as_str())
                .chain([profile.host.as_str()]),
        )
    })
}

/// "Jump host 2 (gate.example)".
pub fn hop(hop: &HopAt, locale: &str) -> String {
    t!(
        "ssh.hop_at",
        locale = locale,
        number = hop.number,
        host = as_data(&hop.host)
    )
    .into_owned()
}

/// The same inside a question the user answers ([`as_asked`]).
pub fn hop_asked(hop: &HopAt, locale: &str) -> String {
    t!(
        "ssh.hop_at",
        locale = locale,
        number = hop.number,
        host = as_asked(&hop.host)
    )
    .into_owned()
}
