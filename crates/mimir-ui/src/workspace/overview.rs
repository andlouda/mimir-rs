//! The page "Overview" in the window: every pane and every agent in one
//! table (docs/SPEC.md, "Übersicht der Terminals und der Agenten").
//!
//! The rows are built from what the window holds already: the panes in the
//! order of the sidebar, what the sidebar calls them, the foregrounds, the
//! folders, the sessions and the agents as the core said last. Nothing is
//! asked of the core for the page. It is built anew whenever the sidebar is
//! ([`Workspace::update_overview`]), so that the two never say different
//! things, and durations move with the sidebar's.
//!
//! # For AI clients
//!
//! `show_terminal_overview` and `show_agent_overview` bring the page out in
//! a view, as `show_inbox` brings out the inbox: the keyboard stays where it
//! is. A page that is open stays (leaving it would move the keyboard, and
//! some pages drop what was typed into them); the overview comes when the
//! user leaves that page. Nothing of the page goes to the client: the tools
//! answer that they are done.

use gpui::{App, AppContext as _, Context, Entity, Focusable, Window};
use mimir_proto::PaneId;

use super::{Exit, Workspace};
use crate::overview_page::{
    overview_rows, AgentFacts, Ending, OverviewPage, OverviewPageEvent, OverviewRows, OverviewView,
    PaneFacts,
};

impl Workspace {
    /// The rows of the page, from what the window holds now.
    pub(super) fn overview_rows(&self, cx: &App) -> OverviewRows {
        let now = cx.background_executor().now();
        let facts: Vec<PaneFacts> = self
            .panes_in_order()
            .into_iter()
            .map(|pane| {
                let agent = self.agents.get(&pane).and_then(|found| {
                    let (kind, state, tool) = self.agent_in_sidebar(pane, now);
                    Some(AgentFacts {
                        kind: kind?,
                        state,
                        directory: found.directory.clone(),
                        manager: self.manager_of(pane),
                        tool,
                        from_hooks: found.from_hooks,
                    })
                });
                PaneFacts {
                    pane,
                    facts: self.facts(pane, self.sidebar_label(pane).unwrap_or_default()),
                    program: self
                        .foregrounds
                        .get(&pane)
                        .and_then(|front| front.program.clone()),
                    // Held in a tmux session, as the tag "tx" says.
                    tmux: self.can_detach(pane),
                    folder: self
                        .pane_folder
                        .get(&pane)
                        .and_then(|id| self.folders.iter().find(|folder| folder.id == *id))
                        .map(|folder| folder.name.clone()),
                    minimized: self.is_minimized(pane),
                    isolated: self.isolated.contains(&pane),
                    isolated_elsewhere: self.ai_state.isolated_elsewhere.contains(&pane.0),
                    simple_commands_unasked: self.simple_commands_unasked(pane),
                    auto_mode: self.in_auto_mode(pane),
                    server: self.is_server_pane(pane),
                    ending: self.ended.get(&pane).map(|exit| match exit {
                        Exit::Lost => Ending::Unreachable,
                        _ => Ending::Ended,
                    }),
                    agent,
                }
            })
            .collect();
        overview_rows(&facts)
    }

    /// The overview in the view it had, with the keyboard: what its entry
    /// in the foot asks for.
    pub(super) fn show_overview_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.overview_view(cx);
        self.show_overview(view, true, window, cx);
    }

    /// The view the overview shows, or the first one where it is not shown.
    pub(super) fn overview_view(&self, cx: &Context<Self>) -> OverviewView {
        self.overview
            .as_ref()
            .map(|(page, _)| page.read(cx).view())
            .unwrap_or_default()
    }

    /// Shows the page "Overview" in this view in the place of the panes.
    /// With `take_keyboard` the page gets it, as when the user opened it.
    pub(super) fn show_overview(
        &mut self,
        view: OverviewView,
        take_keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings = None;
        self.ai = None;
        self.vault = None;
        self.hooks = None;
        self.known_hosts = None;
        self.past.page = None;
        self.ssh_shown = false;
        self.audit_shown = false;
        self.overview_pending = None;
        let rows = self.overview_rows(cx);
        if let Some((page, _)) = &self.overview {
            page.update(cx, |page, cx| {
                page.set_rows(rows, cx);
                page.set_view(view, cx);
            });
        } else {
            let page = cx.new(|cx| OverviewPage::new(view, rows, cx));
            let events = cx.subscribe_in(&page, window, Self::handle_overview_event);
            self.overview = Some((page, events));
            self.tell_open_page(cx);
            // The hosts of the panes with their hooks.
            self.tell_host_hooks(cx);
        }
        self.drag = None;
        self.hovered = None;
        if take_keyboard {
            if let Some((page, _)) = &self.overview {
                page.focus_handle(cx).focus(window, cx);
            }
        }
        cx.notify();
    }

    /// `Tool::ShowTerminalOverview` and `Tool::ShowAgentOverview`: the page
    /// in this view, without the keyboard. Where the overview is shown it
    /// only changes its view; where another page is open, the overview
    /// comes when the user leaves that page.
    pub(super) fn show_overview_for_client(
        &mut self,
        view: OverviewView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((page, _)) = &self.overview {
            // The user is in the overview with the keyboard: its view is
            // theirs, and their next key acts on the rows they see
            // (`users_place`). A client changes it only where the page
            // came without the keyboard.
            if !page.focus_handle(cx).contains_focused(window, cx) {
                page.update(cx, |page, cx| page.set_view(view, cx));
            }
            return;
        }
        if self.page_open() {
            self.overview_pending = Some(view);
            // The last wish of a client counts.
            self.page_pending = None;
            return;
        }
        // The page covers the panes. A pane that had the keyboard is not
        // drawn any more, and the keys of the user would reach nothing that
        // is shown, not even the Escape that takes him back: the window
        // keeps them (not the page, which the client may not give them).
        let in_a_pane = self
            .panes
            .values()
            .any(|pane| pane.view.focus_handle(cx).contains_focused(window, cx));
        self.show_overview(view, false, window, cx);
        if in_a_pane {
            self.focus_handle.focus(window, cx);
        }
    }

    /// Whether the overview is shown and the keyboard is not in it: a
    /// client brought it out.
    pub(super) fn overview_without_keyboard(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.overview
            .as_ref()
            .is_some_and(|(page, _)| !page.focus_handle(cx).contains_focused(window, cx))
    }

    /// Hands the page the rows as they are now, if it is shown.
    pub(super) fn update_overview(&mut self, cx: &mut Context<Self>) {
        // The sessions that run are the agents of these same rows.
        self.tell_running_sessions(cx);
        if self.overview.is_none() {
            return;
        }
        let rows = self.overview_rows(cx);
        if let Some((page, _)) = &self.overview {
            page.update(cx, |page, cx| page.set_rows(rows, cx));
        }
    }

    fn handle_overview_event(
        &mut self,
        _page: &Entity<OverviewPage>,
        event: &OverviewPageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            OverviewPageEvent::Closed => self.close_settings(window, cx),
            OverviewPageEvent::SessionsRequested => self.show_sessions(window, cx),
            // The pane of the row gets the keyboard, which closes the page;
            // a minimised one comes back for it.
            OverviewPageEvent::Chosen(pane) => self.go_to_pane(*pane, window, cx),
            // The page keeps its view itself.
            OverviewPageEvent::ViewChosen(_) => cx.notify(),
            // The page stays; its row says what the core decides.
            OverviewPageEvent::SimpleCommandsRequested(pane) => {
                self.toggle_simple_commands_of(*pane, cx)
            }
        }
    }

    /// Gives a pane the keyboard, and brings it back first if it is
    /// minimised. The way of a row of the overview and of a tab of the
    /// strip at the top of the window (`titlebar`).
    pub(super) fn go_to_pane(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        if self.is_minimized(pane) {
            self.restore(pane, window, cx);
        } else {
            self.activate(pane, window, cx);
        }
    }
}
