//! How a call is said to a core of any age.

use std::os::unix::net::UnixStream;
use std::time::Instant;

use mimir_judge::call::{self, Call, Decision, Verdict, MAX_CHECK_LINE};

use super::verdict_from;

/// The call as it is said to a core: the newest form first, and each older
/// one for a core that does not read the one before (finding J8). With the
/// id of the call, with the permission mode, with where the call runs, and with neither.
#[derive(Clone)]
pub(super) struct Lines {
    newer: Vec<Vec<u8>>,
    plain: Vec<u8>,
}

impl Lines {
    /// `None` if the call is too large for a line.
    pub(super) fn of(
        call: &Call,
        mark: Option<&str>,
        mode: Option<&'static str>,
        id: Option<&str>,
    ) -> Option<Self> {
        let plain = call.plain_check_line(mark);
        if plain.len() > MAX_CHECK_LINE + 1 {
            return None;
        }
        let named = id.map(|id| call.named_check_line(mark, mode, id));
        let moded = mode.map(|mode| call.moded_check_line(mark, mode));
        let placed = call.is_placed().then(|| call.check_line(mark));
        let newer = [named, moded, placed]
            .into_iter()
            .flatten()
            .filter(|line| line.len() <= MAX_CHECK_LINE + 1)
            .collect();
        Some(Self { newer, plain })
    }

    /// Asks whoever is at the other end of `first`, until `until`: in the
    /// newest form, and in the next older one, over a connection that
    /// `again` makes, as often as the core says that it does not read that.
    /// Nobody at the other end is "unreachable".
    pub(super) fn ask(
        &self,
        first: Option<UnixStream>,
        until: Instant,
        again: impl Fn() -> Option<UnixStream>,
    ) -> Verdict {
        let say = |stream: Option<UnixStream>, line: &[u8]| match stream {
            Some(stream) => verdict_from(stream, line, until),
            None => Verdict::ask("mimir_unreachable"),
        };
        let mut stream = first;
        for line in &self.newer {
            let told = say(stream, line);
            let not_read =
                told.decision == Decision::Ask && matches!(told.rule, "unreadable" | call::NEWER);
            if !not_read {
                return told;
            }
            stream = again();
        }
        say(stream, &self.plain)
    }
}
