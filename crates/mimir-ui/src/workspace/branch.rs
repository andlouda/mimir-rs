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
//!
//! With the branch the core tells the top of the worktree a pane works in,
//! as a header shows a directory. Under its host a pane stands in the
//! group of that directory ([`Workspace::by_directory`]): panes outside a
//! repository first, right under the host, then one group for each
//! directory in the order of its first pane; in a group the panes by their
//! numbers. Nothing is reordered by what an agent does, so that a row
//! never jumps away under the pointer or its digit. The window takes a
//! directory only as [`shown_directory`] lets it through. No tool of the
//! control interface is told the directory, nor the order it makes.

use std::collections::HashMap;
use std::time::Duration;

use gpui::Context;
use mimir_proto::{GitAt, GitHead, HostLoad, PaneForeground, PaneId, Request, Response};
use rust_i18n::t;

use super::Workspace;

/// How often the core is asked where in Git the panes work.
pub const BRANCHES_EVERY: Duration = Duration::from_secs(10);

/// The most characters of a Git directory the window shows as a group. The
/// core tells at most four parts of 64 characters each after "…/" or
/// "~/"; more is not what the core tells.
pub const MAX_SHOWN_DIRECTORY: usize = 300;

/// A Git directory as the core told it, if the window can show it as it
/// is: not blank, at most [`MAX_SHOWN_DIRECTORY`] characters, and no
/// control character, none without width and none that turns the
/// direction of writing. Anything else is no group; nothing of it is
/// cleaned and shown.
pub fn shown_directory(top: &str) -> Option<&str> {
    let fits = !top.trim().is_empty()
        && top.chars().count() <= MAX_SHOWN_DIRECTORY
        && !top.chars().any(mimir_core::pane_name::is_refused);
    fits.then_some(top)
}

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
            // Where the shells of the sessions of this machine work, in
            // the same while, for the list of open sessions: only while
            // sessions are kept, and only if a pane shows one.
            let Ok(asked) = this.update(cx, |this, _| {
                this.asks_for_directories()
                    .then(|| this.client.send(Request::SessionDirectories {}))
            }) else {
                break;
            };
            if let Some(response) = asked {
                let response = response.await;
                if this
                    .update(cx, |this, cx| this.directories_answered(response, cx))
                    .is_err()
                {
                    break;
                }
            }
            // The next question waits for the answer and then a while.
            cx.background_executor().timer(BRANCHES_EVERY).await;
        }));
    }

    fn branches_answered(&mut self, response: Response, cx: &mut Context<Self>) {
        let mut heard: HashMap<PaneId, GitHead> = HashMap::new();
        let mut tops: HashMap<PaneId, String> = HashMap::new();
        // The core could not say: no branch and no group stands as if it
        // were known.
        if let Response::PaneBranches { branches } = response {
            for branch in branches {
                if !self.panes.contains_key(&branch.pane) {
                    continue;
                }
                if let Some(top) = branch.top.as_deref().and_then(shown_directory) {
                    tops.insert(branch.pane, top.to_owned());
                }
                heard.insert(branch.pane, branch.head);
            }
        }
        if heard != self.branches || tops != self.git_tops {
            self.branches = heard;
            self.git_tops = tops;
            self.update_sidebar(cx);
            cx.notify();
        }
    }

    /// The panes of one host, in the order of their numbers, in groups by
    /// the Git directory they work in: first those of no directory the
    /// window knows (with an empty path, and always there while no pane
    /// has a directory), then a group for each directory in the order of
    /// its first pane. In each group the panes keep their order.
    pub(super) fn by_directory(&self, panes: Vec<PaneId>) -> Vec<(String, Vec<PaneId>)> {
        let mut groups: Vec<(String, Vec<PaneId>)> = vec![(String::new(), Vec::new())];
        for pane in panes {
            let path = self.git_tops.get(&pane).cloned().unwrap_or_default();
            match groups.iter_mut().find(|(known, _)| *known == path) {
                Some((_, panes)) => panes.push(pane),
                None => groups.push((path, vec![pane])),
            }
        }
        if groups.len() > 1 && groups[0].1.is_empty() {
            groups.remove(0);
        }
        groups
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
