//! Whether a session is isolated in another window right now, as the entries
//! on the disk say (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus
//! gilt", "Dieselbe Sitzung in zwei Fenstern"; finding M3 of the second
//! review of auto mode, 30 December 2026).
//!
//! Each window has a core and a gate of its own, and an isolation was told to
//! the gate of its window alone. The entry of it is the one thing both can
//! see. Everything else that is asked of the entries is asked once, when a
//! pane enters a session (`super::IsolatedPanes`); this is asked again and
//! again, by the gate, before each command.
//!
//! **What it cannot say.** The entries are plain files: whoever writes them
//! can take a mark away. A session that was renamed on the tmux server since
//! is not found by its old name.

use super::known::Word;
use super::pane_records::{held_as, Entries, Made};

/// A session a pane of this window shows.
#[derive(Debug, Clone)]
pub(crate) struct ShownHere {
    /// The id of the profile of its host; `None` for this machine.
    pub(crate) profile: Option<String>,
    pub(crate) session: String,
    /// When tmux made it, in seconds, where that is known.
    pub(crate) made: Option<u64>,
    /// When the user lifted the isolation of the pane in this window, by the
    /// clock of the entries: what began up to then is over for this window,
    /// whether or not the disk has heard of it yet.
    pub(crate) lifted_here: Option<u64>,
}

/// Whether the isolation of this session stands. The rule is the one of a
/// pane that enters a session ([`Word`]): one that stood, unless a later one
/// was lifted. An entry that names the session and does not read as a whole
/// counts as one that stands.
pub(crate) fn stands(entries: &Entries, shown: &ShownHere) -> bool {
    let held = held_as(&shown.session);
    let made = shown.made.map(|at| Made { at, id: None });
    let mut word = Word::default();
    for kept in &entries.kept {
        let entry = &kept.entry;
        let is_of_it = entry.marks()
            && entry.profile == shown.profile
            && entry.held_in.as_deref() == Some(held.as_str())
            && match (made, entry.made()) {
                (Some(made), Some(its)) => made.could_be(its),
                _ => true,
            };
        let is_over_here = shown.lifted_here.is_some_and(|at| entry.since_ms <= at);
        if is_of_it && !is_over_here {
            word.take(None, entry, true);
        }
    }
    entries.half_read.contains(&(shown.profile.clone(), held)) || word.stands(true)
}

#[cfg(test)]
mod tests {
    use mimir_proto::IsolatedHow;

    use super::super::pane_records::{Ended, Kept, PaneEntry};
    use super::*;

    fn entry(since_ms: u64, ended: Option<(Ended, u64)>) -> PaneEntry {
        PaneEntry {
            pane: 4,
            held_in: Some("pane-1".to_owned()),
            profile: None,
            session_made: Some(100),
            session_id: Some(3),
            since_ms,
            until_ms: ended.map(|(_, at)| at),
            ended: ended.map(|(how, _)| how),
            lifted_ms: ended.and_then(|(how, at)| (how == Ended::Lifted).then_some(at)),
            how: IsolatedHow::User,
            session_over_ms: None,
        }
    }

    fn entries(all: Vec<PaneEntry>) -> Entries {
        let kept = all.into_iter().enumerate().map(|(at, entry)| Kept {
            id: format!("{at:032x}"),
            modified: 0,
            device: String::new(),
            entry,
        });
        Entries {
            kept: kept.collect(),
            ..Entries::default()
        }
    }

    fn shown(made: Option<u64>, lifted_here: Option<u64>) -> ShownHere {
        ShownHere {
            profile: None,
            session: "pane-1".to_owned(),
            made,
            lifted_here,
        }
    }

    /// The production change this fails for: an isolation of another window
    /// not standing here, or one that was lifted, or another session's,
    /// standing.
    #[test]
    fn the_isolation_of_another_window_stands_until_it_is_lifted() {
        let open = entries(vec![entry(10, None)]);
        assert!(stands(&open, &shown(Some(100), None)));
        assert!(stands(&open, &shown(None, None)), "nobody knows the time");
        assert!(!stands(&open, &shown(Some(200), None)), "another session");
        let other = ShownHere {
            session: "pane-2".to_owned(),
            ..shown(Some(100), None)
        };
        assert!(!stands(&open, &other));
        let on_a_host = ShownHere {
            profile: Some("0123456789abcdef0123456789abcdef".to_owned()),
            ..shown(Some(100), None)
        };
        assert!(!stands(&open, &on_a_host));

        let lifted = entries(vec![entry(10, Some((Ended::Lifted, 20)))]);
        assert!(!stands(&lifted, &shown(Some(100), None)));
        let gone = entries(vec![entry(10, Some((Ended::Gone, 20)))]);
        assert!(stands(&gone, &shown(Some(100), None)));
        let gone_and_lifted = entries(vec![
            entry(10, Some((Ended::Gone, 20))),
            entry(30, Some((Ended::Lifted, 40))),
        ]);
        assert!(!stands(&gone_and_lifted, &shown(Some(100), None)));

        // The user lifted it here; one that began later stands again.
        assert!(!stands(&open, &shown(Some(100), Some(15))));
        let again = entries(vec![entry(10, None), entry(20, None)]);
        assert!(stands(&again, &shown(Some(100), Some(15))));

        let half = Entries {
            half_read: vec![(None, "pane-1".to_owned())],
            ..Entries::default()
        };
        assert!(stands(&half, &shown(Some(100), None)));
    }
}
