//! What the panes of a core run in (`docs/SPEC.md`, "Laufzeit eines Panes"):
//! what is set, what was asked for one pane, and what each really has.

use std::collections::HashMap;
use std::sync::Arc;

use mimir_proto::{Event, PaneId, PaneRunsIn, PaneRuntime, PlainWhy, Response, WhyNoBox};
use tokio::sync::oneshot;

use super::boxed_panes::BoxedInTmux;
use super::hands::Hands;
use super::State;
use crate::audit::{AuditEntry, PANE_OPENED};
use crate::host::{Host, RunsIn, Wanted};
use crate::pane_box::Boxes;

/// What was said about the runtime of panes, and how those of this machine
/// were started.
#[derive(Debug, Default)]
pub(super) struct Runtimes {
    /// What is set; no box until the user chooses it.
    set: PaneRuntime,
    /// What was asked for one pane that is not opened yet, by its session
    /// (or none). Taken by the start it was said for, and thrown away by any
    /// other for that session: a wish that is left never opens a later pane.
    asked: HashMap<Option<String>, PaneRuntime>,
    /// How each pane of this machine was started.
    started: HashMap<PaneId, RunsIn>,
    /// What tmux said of the first processes of its panes.
    pub(super) boxed: Arc<BoxedInTmux>,
    /// Which boxes name no sender any more.
    pub(super) hands: Hands,
}

impl Runtimes {
    pub(super) fn set(&mut self, runtime: PaneRuntime) {
        self.set = runtime;
    }

    /// Before a pane is opened: with what was asked for it alone, or with
    /// nothing.
    pub(super) fn ask(&mut self, session: Option<&str>, runtime: Option<PaneRuntime>) {
        let session = session.map(str::to_owned);
        match runtime {
            Some(runtime) => self.asked.insert(session, runtime),
            None => self.asked.remove(&session),
        };
    }

    /// What the pane that is started now is wanted in. A host that was given
    /// nothing to make boxes with says itself that it cannot.
    pub(super) fn wanted(&mut self, session: Option<&str>) -> Wanted {
        match self.asked.remove(&session.map(str::to_owned)) {
            Some(runtime) => Wanted::Exactly(runtime),
            None => Wanted::AsSet(self.set),
        }
    }

    pub(super) fn started(&mut self, pane: PaneId, runs_in: RunsIn) {
        self.started.insert(pane, runs_in);
    }

    /// Whether the core itself started this pane in a box.
    pub(super) fn was_started_in_a_box(&self, pane: PaneId) -> bool {
        self.started
            .get(&pane)
            .is_some_and(|started| started.runtime == PaneRuntime::Box)
    }

    pub(super) fn forget(&mut self, pane: PaneId) {
        self.started.remove(&pane);
        self.hands.forget(pane);
    }
}

/// What a pane of this machine runs in, from how it was started and, for one
/// in a session, from what tmux says of that session (`None` where it said
/// nothing). A pane counts as boxed only where nothing speaks against it.
fn runs_in(
    pane: PaneId,
    started: Option<RunsIn>,
    of_session: Option<Option<PaneRuntime>>,
) -> PaneRunsIn {
    let here = match of_session {
        None => started.map(|started| started.runtime),
        Some(said) => said,
    };
    match (here, started) {
        (Some(PaneRuntime::Box), _) => PaneRunsIn::boxed(pane),
        (None, _) => PaneRunsIn::plain(pane, PlainWhy::NotKnown),
        (Some(PaneRuntime::Plain), Some(started)) => {
            let why = match (started.why_no_box, started.runtime) {
                (Some(why), _) => PlainWhy::NoBox(why),
                (None, PaneRuntime::Plain) => PlainWhy::Chosen,
                // It was taken up as it was.
                (None, PaneRuntime::Box) => PlainWhy::StartedSo,
            };
            PaneRunsIn::plain(pane, why)
        }
        (Some(PaneRuntime::Plain), None) => PaneRunsIn::plain(pane, PlainWhy::StartedSo),
    }
}

/// One pane of this machine that is asked about.
struct Asked {
    pane: PaneId,
    started: Option<RunsIn>,
    session: Option<String>,
}

async fn found_out(host: &dyn Host, asked: Asked) -> PaneRunsIn {
    let of_session = match &asked.session {
        Some(session) => Some(host.runtime_of(session).await.ok().flatten()),
        None => None,
    };
    runs_in(asked.pane, asked.started, of_session)
}

/// What a reason speaks of, as it was found when the box was refused: the
/// link, or for a failure nothing else explains what the box said of it.
fn link_of(why: WhyNoBox, boxes: Option<&Boxes>) -> Option<String> {
    match why {
        WhyNoBox::LinkOnTheWay => Some(boxes?.link()?.display().to_string()),
        WhyNoBox::Unknown => boxes?.said(),
        _ => None,
    }
}

impl State {
    fn asked_about(&self, pane: PaneId) -> Asked {
        Asked {
            pane,
            started: self.runtimes.started.get(&pane).copied(),
            session: self.sessions.get(&pane).cloned(),
        }
    }

    /// Answers `Request::PaneRuntimes`, away from the core: tmux is asked for
    /// every session, and the first time a box is tried.
    pub(super) fn tell_runtimes(&self, reply: oneshot::Sender<Response>) {
        let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
        panes.sort_unstable();
        let (of_hosts, here): (Vec<PaneId>, Vec<PaneId>) = panes
            .into_iter()
            .partition(|pane| self.pane_hosts.contains_key(pane));
        let here: Vec<Asked> = here
            .into_iter()
            .map(|pane| self.asked_about(pane))
            .collect();
        let (host, set) = (Arc::clone(&self.host), self.runtimes.set);
        let boxes = self.options.boxes.clone();
        tokio::spawn(async move {
            let why = PlainWhy::NoBox(WhyNoBox::Host);
            let mut panes: Vec<PaneRunsIn> = of_hosts
                .into_iter()
                .map(|pane| PaneRunsIn::plain(pane, why))
                .collect();
            for asked in here {
                panes.push(found_out(host.as_ref(), asked).await);
            }
            panes.sort_unstable_by_key(|one| one.pane);
            let no_box = host.can_box().await.err();
            let _ = reply.send(Response::PaneRuntimes {
                set,
                no_box,
                link: no_box.and_then(|why| link_of(why, boxes.as_deref())),
                panes,
            });
        });
    }

    /// The answer where no pane was opened for want of a box.
    pub(super) fn no_box(&self, why: WhyNoBox) -> Response {
        Response::NoBox {
            why,
            link: link_of(why, self.options.boxes.as_deref()),
        }
    }

    /// The line of the log for a pane that was opened, with what it really
    /// runs in; one on a host has no box. Only for a core that makes boxes:
    /// without them there is nothing to tell apart.
    pub(super) fn note_runtime(&self, pane: PaneId) {
        if self.options.boxes.is_none() {
            return;
        }
        let (host, log) = (Arc::clone(&self.host), self.core_log.clone());
        let events = self.events.clone();
        let on_a_host = self.pane_hosts.contains_key(&pane);
        let asked = self.asked_about(pane);
        tokio::spawn(async move {
            let found = if on_a_host {
                PaneRunsIn::plain(pane, PlainWhy::NoBox(WhyNoBox::Host))
            } else {
                found_out(host.as_ref(), asked).await
            };
            let word = PANE_OPENED[usize::from(found.runtime == PaneRuntime::Plain)];
            let entry = AuditEntry {
                pane: Some(pane.0),
                ..crate::vault_lock::vault_entry(word)
            };
            let _ = events.send(Event::PaneRuns { runs: found }).await;
            // The log writes to the disk.
            let _ = tokio::task::spawn_blocking(move || log.after(entry)).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: PaneId = PaneId(3);

    fn started(runtime: PaneRuntime, why_no_box: Option<WhyNoBox>) -> Option<RunsIn> {
        Some(RunsIn {
            runtime,
            why_no_box,
        })
    }

    /// Fails if a pane counts as boxed on Mimir's own word where tmux says
    /// otherwise or nothing, or if the reason is not the one that holds.
    #[test]
    fn a_pane_is_boxed_only_where_nothing_speaks_against_it() {
        use PaneRuntime::{Box, Plain};
        let plain = |why| PaneRunsIn::plain(PANE, why);
        let policy = Some(WhyNoBox::Policy);
        for (started, of_session, expected) in [
            // Without a session the start is all there is.
            (started(Box, None), None, PaneRunsIn::boxed(PANE)),
            (started(Plain, None), None, plain(PlainWhy::Chosen)),
            (
                started(Plain, policy),
                None,
                plain(PlainWhy::NoBox(WhyNoBox::Policy)),
            ),
            (None, None, plain(PlainWhy::NotKnown)),
            // A session is what tmux says it is.
            (
                started(Plain, None),
                Some(Some(Box)),
                PaneRunsIn::boxed(PANE),
            ),
            (
                started(Box, None),
                Some(Some(Plain)),
                plain(PlainWhy::StartedSo),
            ),
            (started(Box, None), Some(None), plain(PlainWhy::NotKnown)),
            (
                started(Plain, None),
                Some(Some(Plain)),
                plain(PlainWhy::Chosen),
            ),
        ] {
            assert_eq!(runs_in(PANE, started, of_session), expected);
        }
    }

    /// Fails if a wish for one pane opens another: a pane that was asked for
    /// without a box and never came must not make the next one plain.
    #[test]
    fn a_wish_holds_for_one_start_and_no_other() {
        let mut runtimes = Runtimes::default();
        assert_eq!(runtimes.wanted(None), Wanted::AsSet(PaneRuntime::Plain));
        runtimes.set(PaneRuntime::Box);
        let as_set = Wanted::AsSet(PaneRuntime::Box);
        assert_eq!(runtimes.wanted(Some("pane-1")), as_set);
        runtimes.ask(Some("pane-1"), Some(PaneRuntime::Plain));
        assert_eq!(runtimes.wanted(Some("pane-2")), as_set);
        let plain = Wanted::Exactly(PaneRuntime::Plain);
        assert_eq!(runtimes.wanted(Some("pane-1")), plain);
        assert_eq!(runtimes.wanted(Some("pane-1")), as_set);
        // Asked again without a wish: the old one is gone.
        runtimes.ask(None, Some(PaneRuntime::Plain));
        runtimes.ask(None, None);
        assert_eq!(runtimes.wanted(None), as_set);
        // What is set holds for all.
        runtimes.set(PaneRuntime::Plain);
        assert_eq!(runtimes.wanted(None), Wanted::AsSet(PaneRuntime::Plain));
    }
}
