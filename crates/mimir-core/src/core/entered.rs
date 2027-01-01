//! Which session a new pane of this machine is really in, asked once its
//! program has started (`docs/SPEC.md`, "Isolation: was über ein Terminal
//! hinaus gilt", "Welche Sitzung ein Pane wirklich betreten hat"; findings M1
//! and M6 of the review of 27 December 2026).
//!
//! What `core/closed.rs` asks tmux before a start is about a name, and the
//! start waits in a queue after it. In that time a session can appear under
//! the name, or the one under it can be another one. So the word of the
//! pane's own tmux client is taken: whether it made the session, and tmux's
//! id of it ([`crate::tmux::Entered`]). Only a session that client made is
//! new. By the id, tmux's list says when the session was made, and that is
//! compared with the marks and with the time since which the record is whole.
//!
//! Everything here can only close and isolate more than was said before the
//! start ([`judged`]).

use std::sync::Arc;
use std::time::Duration;

use mimir_proto::ClosedWhy;
use tokio::sync::watch;
use tokio::time::timeout;

use super::closed::{list, made_of, Entering};
use crate::host::Host;
use crate::isolated_panes::pane_records::Made;
use crate::isolated_panes::{IsolatedPanes, Marked};
use crate::sessions_listed::Listed;
use crate::tmux::Entered;

/// How long the client of a new pane gets to say which session it is in.
/// It says so within milliseconds; after this nobody knows it.
const ENTERED_PATIENCE: Duration = Duration::from_secs(10);

/// What a new pane is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Came {
    /// A session its own client made, with what tells it from every other.
    Made(Option<Made>),
    /// A session that was there already.
    There(Option<Made>),
    /// Its client ended before it was in any: the pane shows why.
    Nowhere,
    /// Nobody can say.
    Unknown,
}

impl Came {
    /// What tells the session from every other, where that is known.
    pub(super) fn made(self) -> Option<Made> {
        match self {
            Came::Made(made) | Came::There(made) => made,
            Came::Nowhere | Came::Unknown => None,
        }
    }

    /// Whether the session may have run before its pane: only one that its
    /// own client made did not.
    pub(super) fn may_have_run_before(self) -> bool {
        match self {
            Came::Made(_) | Came::Nowhere => false,
            Came::There(_) | Came::Unknown => true,
        }
    }
}

/// What was found behind a start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Arrived {
    pub(super) came: Came,
    /// Since when the record says of a session that it did not run isolated
    /// ([`IsolatedPanes::speaks`]).
    pub(super) speaks_since: Option<u64>,
    /// Whether what the record says or lacks of this session proves anything:
    /// not while there is a vault and it carries no seal, and not of the time
    /// of a run that ended without a word or owed something.
    pub(super) vouched: bool,
}

/// Looks at which session a program has entered.
pub(super) struct Look {
    pub(super) host: Arc<dyn Host>,
    pub(super) panes: IsolatedPanes,
}

impl Look {
    pub(super) async fn at(self, entered: watch::Receiver<Option<Entered>>) -> Arrived {
        let came = self.came(entered).await;
        let panes = self.panes;
        let made = came.made();
        let speaks = tokio::task::spawn_blocking(move || panes.speaks(made));
        // A look that was cut off says nothing.
        let (speaks_since, vouched) = speaks.await.unwrap_or((None, false));
        Arrived {
            came,
            speaks_since,
            vouched,
        }
    }

    async fn came(&self, mut entered: watch::Receiver<Option<Entered>>) -> Came {
        let entered = match timeout(ENTERED_PATIENCE, entered.wait_for(Option::is_some)).await {
            Ok(Ok(entered)) => *entered,
            Ok(Err(_)) => return Came::Nowhere,
            Err(_) => return Came::Unknown,
        };
        let Some(Entered { session, created }) = entered else {
            return Came::Unknown;
        };
        let made = match list(&*self.host).await {
            Some(Listed::Whole(sessions)) => sessions
                .iter()
                .find(|one| one.id == Some(u64::from(session)))
                .and_then(made_of),
            _ => None,
        };
        if created {
            Came::Made(made)
        } else {
            Came::There(made)
        }
    }
}

/// How the pane begins, once it is known what it is in: `entering` is what
/// was said before the start, `marks` are those of this machine,
/// `made_here` the sessions panes of this run made, `keeps` says that there
/// is a record at all.
///
/// - A session its own client made shows nothing of before.
/// - One that was there although tmux had said that there is none of its
///   name, or that was made after the pane was asked for, appeared while the
///   start waited: isolated.
/// - One that could be a marked one is that one, whatever it is called.
/// - One nothing is known of is closed: only a record that is whole since
///   before it was made, or that it was made in this run, says that no pane
///   ran isolated in it.
/// - **Where the record proves nothing of it** (there is a vault, and it
///   carries no seal; or a run of its time ended without a word, or owed
///   something) one that was there before is isolated as well, whatever
///   the record says or lacks: a lifting, an end of the session and a missing
///   entry are then only a plain file's word (finding M1 of the review of 28
///   December 2026). Only what this run knows itself counts: that a pane of
///   it made the session, or what it noted of it last.
pub(super) fn judged(
    mut entering: Entering,
    arrived: Arrived,
    marks: &[Marked],
    made_here: &[Made],
    keeps: bool,
) -> Entering {
    let made = match arrived.came {
        Came::Nowhere => return entering,
        Came::Made(_) => {
            entering.new = true;
            return entering;
        }
        Came::Unknown => {
            entering.appeared();
            return entering;
        }
        Came::There(made) => made,
    };
    if entering.new || made.is_some_and(|made| made.at > entering.asked_s) {
        entering.appeared();
    }
    for mark in marks {
        let could_be = match (mark.made, made) {
            (Some(marked), Some(made)) => marked.could_be(made),
            (Some(_), None) => true,
            // By its name alone, and that was asked before the start.
            (None, _) => false,
        };
        if could_be {
            entering.closed.get_or_insert(ClosedWhy::SessionUnjudged);
            entering.isolated |= mark.stood;
        }
    }
    let is_ours = made.is_some_and(|made| made_here.contains(&made));
    let known = is_ours
        || made.is_some_and(|made| {
            arrived
                .speaks_since
                .is_some_and(|since| made.at.saturating_mul(1000) >= since)
        });
    if keeps && !known {
        entering.closed.get_or_insert(ClosedWhy::BeforeTheRecord);
    }
    if keeps && !arrived.vouched && !is_ours && !entering.spoken {
        entering.closed.get_or_insert(ClosedWhy::BeforeTheRecord);
        entering.isolated = true;
    }
    entering
}

#[cfg(test)]
#[path = "entered_tests.rs"]
mod tests;
