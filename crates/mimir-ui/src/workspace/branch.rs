//! Where in Git each pane works, for its row in the sidebar.
//!
//! The window asks the core ([`Request::PaneBranches`]) about all panes at
//! once: when it opens, and then every [`BRANCHES_EVERY`], each question
//! only after the answer to the one before. That is less often than it
//! asks what the agents do: a branch changes seldom, and on a host every
//! question costs a few trips over the connection.
//!
//! The row of a pane says, in this order: the name the user gave it; else
//! the linked worktree it works in, the branch, or the commit of a
//! detached head ([`branch_text`]); else the title of the pane, as before.
//! What is said about the state of the pane (ended, isolated ...) follows
//! as it follows a title. An isolated pane shows its branch too: the
//! sidebar is the user's view. No tool of the control interface is told
//! any of this.
//!
//! In the same round the window asks how loaded the hosts of the panes
//! are ([`Request::PaneLoads`]), for the last tag of each header
//! (`tags::load_tag`).
//!
//! What the core hands on comes from a host and is data; it was held to
//! one line of plain text there. An answer that is none leaves no branch
//! standing: the rows show their titles until the core can say again.

use std::collections::HashMap;
use std::time::Duration;

use gpui::Context;
use mimir_proto::{GitAt, GitHead, HostLoad, PaneForeground, PaneId, Request, Response};
use rust_i18n::t;

use super::Workspace;

/// How often the core is asked where in Git the panes work.
pub const BRANCHES_EVERY: Duration = Duration::from_secs(10);

/// What the row of a pane says of where in Git it works: the linked
/// worktree by its name, else the branch as it is, else the short id of
/// the commit of a detached head, said as such.
pub fn branch_text(head: &GitHead) -> String {
    match (&head.worktree, &head.at) {
        (Some(worktree), _) => t!("sidebar.worktree", name = worktree).into_owned(),
        (None, GitAt::Branch { name }) => name.clone(),
        (None, GitAt::Detached { commit }) => t!("sidebar.detached", commit = commit).into_owned(),
    }
}

impl Workspace {
    /// Starts asking the core, again and again, where in Git the panes
    /// work.
    pub(super) fn watch_branches(&mut self, cx: &mut Context<Self>) {
        self._branches_watch = Some(cx.spawn(async move |this, cx| loop {
            let Ok(response) =
                this.update(cx, |this, _| this.client.send(Request::PaneBranches {}))
            else {
                break;
            };
            let response = response.await;
            if this
                .update(cx, |this, cx| this.branches_answered(response, cx))
                .is_err()
            {
                break;
            }
            // What runs in the foreground of the panes, in the same while.
            let Ok(response) =
                this.update(cx, |this, _| this.client.send(Request::PaneForegrounds {}))
            else {
                break;
            };
            let response = response.await;
            if this
                .update(cx, |this, cx| this.foregrounds_answered(response, cx))
                .is_err()
            {
                break;
            }
            // How loaded the hosts of the panes are, in the same while:
            // each host is asked once, however many panes it has.
            let Ok(response) = this.update(cx, |this, _| this.client.send(Request::PaneLoads {}))
            else {
                break;
            };
            let response = response.await;
            if this
                .update(cx, |this, cx| this.loads_answered(response, cx))
                .is_err()
            {
                break;
            }
            // The next question waits for the answer and then a while.
            cx.background_executor().timer(BRANCHES_EVERY).await;
        }));
    }

    fn branches_answered(&mut self, response: Response, cx: &mut Context<Self>) {
        let heard: HashMap<PaneId, GitHead> = match response {
            Response::PaneBranches { branches } => branches
                .into_iter()
                .filter(|branch| self.panes.contains_key(&branch.pane))
                .map(|branch| (branch.pane, branch.head))
                .collect(),
            // The core could not say: no branch stands as if it were known.
            _ => HashMap::new(),
        };
        if heard != self.branches {
            self.branches = heard;
            self.update_sidebar(cx);
            cx.notify();
        }
    }

    fn foregrounds_answered(&mut self, response: Response, cx: &mut Context<Self>) {
        let heard: HashMap<PaneId, PaneForeground> = match response {
            Response::PaneForegrounds { foregrounds } => foregrounds
                .into_iter()
                .filter(|front| self.panes.contains_key(&front.pane))
                .map(|front| (front.pane, front))
                .collect(),
            // The core could not say: nothing stands as if it were known.
            _ => HashMap::new(),
        };
        if heard != self.foregrounds {
            self.foregrounds = heard;
            self.update_sidebar(cx);
            cx.notify();
        }
    }

    fn loads_answered(&mut self, response: Response, cx: &mut Context<Self>) {
        let heard: HashMap<PaneId, HostLoad> = match response {
            Response::PaneLoads { loads } => loads
                .into_iter()
                .filter(|load| self.panes.contains_key(&load.pane))
                .map(|load| (load.pane, load.load))
                .collect(),
            // The core could not say: no load stands as if it were known.
            _ => HashMap::new(),
        };
        if heard != self.loads {
            self.loads = heard;
            cx.notify();
        }
    }

    /// Where in Git a pane works, in the words of its row in the sidebar;
    /// `None` where the core did not say.
    pub fn pane_branch(&self, pane: PaneId) -> Option<String> {
        self.branches.get(&pane).map(branch_text)
    }

    /// What the row of a pane in the sidebar says: the name the user gave
    /// it, else where in Git it works, else what the header says without
    /// the host, under which the row stands anyway; each with what is to
    /// be said about the state of the pane.
    pub(super) fn sidebar_label(&self, pane: PaneId) -> Option<String> {
        let caption = self.pane_caption(pane)?;
        let label = match self.pane_branch(pane) {
            Some(branch) if !self.names.contains_key(&pane) => branch,
            _ => caption,
        };
        Some(self.described(pane, label))
    }
}
