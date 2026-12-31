//! What the workspace says before its owner listens (`docs/SPEC.md`,
//! "Dieselbe Sitzung in zwei Fenstern"; found on 31 December 2026 in the
//! built program).
//!
//! The window opens with its first panes, and the core may answer for them
//! before the program has put together what listens to the workspace: the gate
//! then never heard that the first pane shows a session, or that it came back
//! isolated, and listed it to clients. So the events are kept from the moment
//! the workspace is there, and told once more, in their order, as soon as the
//! owner listens.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, Entity, Subscription};

use crate::workspace::{Workspace, WorkspaceEvent};

/// Keeps every event of a workspace until [`EarlyEvents::tell_again`].
pub struct EarlyEvents {
    kept: Rc<RefCell<Vec<WorkspaceEvent>>>,
    _keeps: Subscription,
}

impl EarlyEvents {
    /// To be called in the update that made the workspace, before anything
    /// else is done with it.
    pub fn of(workspace: &Entity<Workspace>, cx: &mut App) -> Self {
        let kept = Rc::new(RefCell::new(Vec::new()));
        let into = kept.clone();
        let keeps = cx.subscribe(workspace, move |_, event: &WorkspaceEvent, _| {
            into.borrow_mut().push(event.clone());
        });
        Self {
            kept,
            _keeps: keeps,
        }
    }

    /// To be called in the very update in which the owner began to listen:
    /// between the two nothing can be said, so nothing is lost or told twice.
    pub fn tell_again(self, workspace: &Entity<Workspace>, cx: &mut App) {
        let early = self.kept.take();
        workspace.update(cx, |_, cx| {
            for event in early {
                cx.emit(event);
            }
        });
    }
}
