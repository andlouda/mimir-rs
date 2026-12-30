//! What the user changes about sets of approvals and bar lists, handed to
//! the thread that may wait for the log ([`GateWork`]).
//!
//! Two kinds of change go two ways (`docs/SPEC.md`, "Was der Nutzer am Zugang
//! der KI ändert"). What takes something away holds when the function here
//! returns, before the thread has its turn. What gives is only queued, and
//! carries the moment of the click along ([`GateWork::give`]): if the user
//! took something away before its turn came, the gate does not write it.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AsyncApp, Entity, WindowHandle};
use mimir_core::access::{
    BarStanding, Begun, Clicked, Gate, ListInForce, UserChange, Void, VoidReason,
};
use mimir_core::Core;
use mimir_proto::{ErrorCode, IsolatedHow, PaneId, Request, Response};
use rust_i18n::t;
use tokio::sync::{mpsc, oneshot, watch};

use crate::access::GateWork;
use crate::ai_page::AiPageEvent;
use crate::hooks_page::BarChange;
use crate::isolation_marks::{outcome, Outcome};
use crate::void_texts::yes_void;
use crate::workspace::Workspace;

/// Makes, confirms, takes from a file or writes into one a set of approvals,
/// as the user asked on the page "AI". What the window says about it; `None`
/// where the page itself shows what came of it. Reads and writes the disk:
/// not for the window's thread.
pub fn change_sets(gate: &Gate, clicked: Clicked, event: &AiPageEvent) -> Option<String> {
    use mimir_core::sets;
    let failed = match event {
        AiPageEvent::SetAdded(name) => gate
            .add_set(clicked, name)
            .is_none()
            .then(|| t!("notice.set_failed")),
        AiPageEvent::SetConfirmed(id, shown) => {
            (!gate.confirm_set(clicked, id, shown)).then(|| t!("notice.set_failed"))
        }
        AiPageEvent::SetImportRequested(path) => {
            let taken = sets::read_file(path).and_then(|bytes| gate.import_set(clicked, &bytes));
            taken.is_none().then(|| t!("notice.set_import_failed"))
        }
        AiPageEvent::SetExportRequested(id, path) => {
            let written = gate
                .export_set(id)
                .is_some_and(|bytes| sets::write_file(path, &bytes).is_ok());
            // Nothing on the page tells of a file that was written.
            Some(if written {
                t!("notice.set_exported")
            } else {
                t!("notice.set_export_failed")
            })
        }
        _ => None,
    };
    failed.map(|said| said.into_owned())
}

/// Begins a change of the bar lists that only takes: a rule that is put in,
/// or a hook that is to ask again, holds when this returns. `None` for a
/// change that gives, which is made as a whole by [`finish_bars`].
fn begin_bars(gate: &Gate, change: &BarChange) -> Option<Begun> {
    match change {
        BarChange::RuleAdded { list, rule } => Some(gate.begin(UserChange::BarRuleAdded {
            list: list.clone(),
            rule: rule.clone(),
        })),
        BarChange::LocalAsks => Some(gate.begin(UserChange::LocalHookAsks)),
        BarChange::ListAdded(_)
        | BarChange::ListNamed { .. }
        | BarChange::ListRemoved(_)
        | BarChange::RuleRemoved { .. }
        | BarChange::LocalOnlyBar(_) => None,
    }
}

/// Finishes what [`begin_bars`] began, or makes the change that gives.
/// `false` where nothing came of it. May wait: not for the window's thread.
///
/// `list`: the one the hook of this machine is to bar by, as it stood at the
/// click.
fn finish_bars(
    gate: &Gate,
    clicked: Clicked,
    begun: Option<Begun>,
    list: Option<ListInForce>,
    change: &BarChange,
) -> bool {
    if let Some(begun) = begun {
        return gate.finish(begun);
    }
    match change {
        BarChange::ListAdded(name) => gate.add_bar_list(name).is_some(),
        BarChange::ListNamed { list, name } => gate.name_bar_list(clicked, list, name),
        BarChange::ListRemoved(list) => gate.remove_bar_list(clicked, list),
        BarChange::RuleRemoved { list, rule } => gate.remove_bar_rule(clicked, list, rule),
        BarChange::LocalOnlyBar(_) => {
            list.is_some_and(|list| gate.local_hook_only_bar_by(clicked, &list))
        }
        // Begun at the click, always.
        BarChange::RuleAdded { .. } | BarChange::LocalAsks => false,
    }
}

/// Whether what the change asks for is so already: a rule that is in the list,
/// a hook that asks. Then nothing had to be written, and nothing failed.
fn is_so(gate: &Gate, change: &BarChange) -> bool {
    match change {
        BarChange::RuleAdded { list, rule } => gate.bar_lists().iter().any(|known| {
            known.id == *list && known.standing == BarStanding::Stands && known.rules.contains(rule)
        }),
        BarChange::LocalAsks => gate.local_hook_mode().says.is_none(),
        _ => false,
    }
}

/// A change of the bar lists or of the hook of this machine, as the user has
/// just chosen it: for the window's thread. `after` is called on the other
/// one, with whether it was made.
pub fn change_bars(
    work: &GateWork,
    gate: &Arc<Gate>,
    change: BarChange,
    after: impl FnOnce(bool) + Send + 'static,
) {
    let begun = begin_bars(gate, &change);
    let list = match &change {
        BarChange::LocalOnlyBar(list) => gate.list_at_click(list.as_deref()),
        _ => None,
    };
    if begun.is_some() {
        // It takes, and holds since the click: no yes that could come to
        // nothing, whatever the log says to it.
        let (gate, clicked) = (Arc::clone(gate), gate.clicked());
        work.push(move || {
            after(finish_bars(&gate, clicked, begun, list, &change) || is_so(&gate, &change));
        });
        return;
    }
    work.give(gate, move |gate, clicked| {
        after(finish_bars(gate, clicked, begun, list, &change) || is_so(gate, &change));
    });
}

/// The user confirmed that the isolation of a pane ends
/// (`WorkspaceEvent::LiftWanted`). First the core closes what the pane has
/// shown until now and writes that down; only then the gate decides, and the
/// window hears what came of it. So no client reads the pane before the mark
/// of its isolated time is on the disk (`docs/SPEC.md`, "Isolation: was über
/// ein Terminal hinaus gilt", I4). The moment of the yes is taken here: what
/// the user takes away while the core writes is the later word.
///
/// Where the core could not write, nothing is lifted. Where the gate does
/// not let the pane go, the window isolates it once more
/// ([`Workspace::lift_decided`]) and says so as for every isolation
/// (`WorkspaceEvent::Isolated`): the core writes it down, clients that were
/// let in meanwhile are looked at again, and the user is told if the mark
/// was not written. Nothing here tells the core beside that. Without a
/// gate no client gets in, and there is nothing to decide. A gate that never
/// answers has not let the pane go.
pub fn lift(
    work: &Arc<GateWork>,
    gate: Option<&Arc<Gate>>,
    core: &Core,
    workspace: &Entity<Workspace>,
    (pane, number): (PaneId, u64),
    cx: &mut App,
) {
    let at_gate = gate.map(|gate| (Arc::clone(gate), gate.clicked()));
    let written = core.send(Request::SealRecord {
        pane,
        isolated: false,
        how: IsolatedHow::default(),
    });
    let work = Arc::clone(work);
    let workspace = workspace.downgrade();
    cx.spawn(async move |cx| {
        let came = lift_in_order(&work, at_gate, pane, written).await;
        let _ = workspace.update(cx, |workspace, cx| match came {
            Lifted::NotWritten { code, message } => {
                workspace.lift_not_written(pane, number, code, &message, cx)
            }
            Lifted::Yes => workspace.lift_decided(pane, number, Ok(()), cx),
            Lifted::NotByTheGate(why) => workspace.lift_decided(pane, number, Err(why), cx),
        });
    })
    .detach();
}

/// What came of a lifting the user confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lifted {
    /// The mark is written, and the gate has let the pane go.
    Yes,
    /// The core could not write the mark: the gate was not asked.
    NotWritten { code: ErrorCode, message: String },
    /// The mark is written, and the gate has not let the pane go, for this: it
    /// is isolated once more, and everybody has to hear that.
    NotByTheGate(Void),
}

/// The two steps of a lifting in their order: `written` is the core's answer
/// to the mark, and the gate, with the moment of the yes, is asked only once
/// that says that it is written. `None` for a run without a gate.
pub async fn lift_in_order(
    work: &GateWork,
    at_gate: Option<(Arc<Gate>, Clicked)>,
    pane: PaneId,
    written: impl Future<Output = Response>,
) -> Lifted {
    if let Outcome::NotLifted { code, message } = outcome(false, true, &written.await) {
        return Lifted::NotWritten { code, message };
    }
    let Some((gate, clicked)) = at_gate else {
        return Lifted::Yes;
    };
    let (tell, told) = oneshot::channel();
    work.lift_clicked(&gate, pane.0, clicked, move |lifted| {
        let _ = tell.send(lifted);
    });
    match told.await {
        Ok(Ok(())) => Lifted::Yes,
        Ok(Err(why)) => Lifted::NotByTheGate(why),
        // The thread broke off, and nobody knows why.
        Err(_) => Lifted::NotByTheGate(VoidReason::Unknown.into()),
    }
}

/// Says at the bottom of the window whenever the user confirmed something and
/// the gate did not do it (`GateWork::tell_void`): what they see on the page
/// is then not what they said yes to. Each reason has its own words, with what
/// the user can do about it (`crate::void_texts`).
pub fn say_what_came_to_nothing(
    work: &GateWork,
    window: WindowHandle<Workspace>,
    cx: &mut AsyncApp,
) {
    // The last one stands in the end, so none of them is left out: there are as
    // many as the user clicked.
    let (void, mut voids) = mpsc::unbounded_channel::<Void>();
    work.tell_void(move |why| {
        let _ = void.send(why);
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(why) = voids.recv().await {
            let said = yes_void(&why);
            let is_the_log = why.reason.is_the_log();
            let shown = cx.update(|cx| {
                window.update(cx, |workspace, _, cx| {
                    workspace.say_void(said, is_the_log, cx)
                })
            });
            if shown.is_err() {
                break;
            }
        }
    })
    .detach();
}

/// How often a line the log refused is tried again.
pub const OWED_EVERY: Duration = Duration::from_secs(60);

/// Has the gate try again every minute to write what the user took away and the
/// log refused ([`GateWork::log_what_is_owed`]).
pub fn log_what_is_owed(work: &Arc<GateWork>, gate: &Arc<Gate>, cx: &mut AsyncApp) {
    let (work, gate) = (Arc::clone(work), Arc::downgrade(gate));
    cx.spawn(async move |cx: &mut AsyncApp| loop {
        cx.background_executor().timer(OWED_EVERY).await;
        let Some(gate) = gate.upgrade() else {
            break;
        };
        work.log_what_is_owed(&gate);
    })
    .detach();
}

/// Says at the bottom of the window whenever more lines of Mimir's own log
/// could not be written than before (`mimir_core::security_log`): what they
/// speak of has happened all the same. The page "Log" goes on saying how many.
pub fn say_what_is_not_logged(
    mut unwritten: watch::Receiver<u64>,
    window: WindowHandle<Workspace>,
    cx: &mut AsyncApp,
) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut before = 0;
        loop {
            // The number of now, before the next change is waited for: some
            // may be missing since before the window opened.
            let now = *unwritten.borrow_and_update();
            if now > before {
                let said = t!("notice.core_log_unwritten", count = now).into_owned();
                let shown = cx.update(|cx| {
                    window.update(cx, |workspace, _, cx| workspace.say_unwritten(said, cx))
                });
                if shown.is_err() {
                    break;
                }
            }
            before = now;
            if unwritten.changed().await.is_err() {
                break;
            }
        }
    })
    .detach();
}
