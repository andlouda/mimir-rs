//! The agent panel in the window: shown at the right of the panes and fed
//! from the core.
//!
//! The panel shows what the agent in the active pane said. It reads nothing
//! itself; the window asks the core ([`Request::Agent`]) when the panel is
//! brought out, when another pane becomes the active one, and every
//! [`AGENT_EVERY`] for as long as the panel is shown, because the agent
//! writes on. Each question names what the panel shows already, so that the
//! core sends a session only when it has changed. While the panel is put
//! away nothing is asked.
//!
//! What comes back is data from a session file on some host. The panel
//! shows it as data; nothing of it is kept here beyond what the panel
//! shows, and nothing of it is printed.
//!
//! # References
//!
//! A merge request or an issue named by its number (`!243`, `#17`) is a
//! link in a pane and in the panel once the Git remote of the pane's
//! directory is known. The window asks the core for it
//! ([`Request::PaneRemote`]; the core asks the host over the connection
//! that stands, never over a new one) when a pane wants it
//! (`TerminalViewEvent::RemoteWanted`: Ctrl over the pane, or its menu)
//! and when the panel shows an answer that names a reference. The pane
//! keeps the answer and does not ask again for
//! [`crate::terminal::REMOTE_FRESH`]; the panel is handed the remote of
//! the pane it shows.
//!
//! # As the user left it
//!
//! Whether the panel is out and how wide the user made it is kept between
//! runs ([`Workspace::agent_panel_place`], [`Workspace::restore_agent_panel`]).
//! The width is kept as it was chosen and held to the window at every use
//! ([`held_agent_width`]): the window may be a smaller one now, and it may
//! grow again.
//!
//! # The inbox in its place
//!
//! The lamp in the sidebar brings out the inbox ([`crate::inbox`]) in the
//! place of the panel: everyone who waits, over all hosts. The key of the
//! panel and the action in the header of a pane bring the agent back; an
//! entry that is chosen gives its pane the keyboard and shows its agent.
//! While the inbox is shown the window asks the core, every
//! [`AGENT_EVERY`], for the session of each agent that waits, for the last
//! tool it called. The agent of an isolated pane is not asked about: its
//! entry shows nothing of its session. What comes back is shown as data
//! and never printed.
//!
//! # For AI clients
//!
//! Tools of the control interface show the inbox (`show_inbox`), show the
//! panel for a pane (`show_agent_panel`) and hide either (`hide_agent_panel`).
//! None of them takes the keyboard from where the user has it, except that
//! the panel for a pane gives that pane the keyboard, as `focus_pane` does.
//! `read_inbox` tells a client who waits, and no more
//! ([`Workspace::waiting_for_client`]); `list_panes` tells each agent's
//! state ([`Workspace::told_agents`]). Both follow the one rule of the core,
//! [`mimir_core::access::told_agents`].
//!
//! # The tool that runs
//!
//! Each answer about the agents of all panes names, for an agent at work,
//! the tool call that runs: its name and when it was called, by the clock
//! of its host ([`mimir_proto::RunningTool`]). The window counts from the
//! first answer that names a call: how long it had run then, by the clock
//! of this machine, and from there on by its own clock
//! ([`RunningClock`]). While a call runs, the sidebar is drawn anew every
//! [`RUNNING_EVERY`]; the core is not asked more often for it. The tool is
//! shown at an isolated pane too: the sidebar is the user's own view, and
//! the name of a tool is no more than the state.
//!
//! # Desktop notices
//!
//! Each answer about the agents of all panes is held against the one
//! before ([`crate::desktop_notice::notices`]), and what changed is told
//! when [`crate::desktop_notice::pace::Pace`] lets it: "is done" once it
//! has held for one more answer, and one pane at most one notice of a
//! state in a while. A notice holds metadata alone; see
//! [`crate::desktop_notice`] for what it says and when.
//!
//! # Without its key
//!
//! - The edge between the panes and the panel can be dragged, like the
//!   edge of the sidebar.
//! - The header of every pane has an action that brings the panel out for
//!   that pane, and puts it away where it is out for that pane.
//! - The key that moves the keyboard to the pane on the right moves it
//!   into the panel where no pane is further right, and the key for the
//!   left moves it back to the pane it came from. That pane stays the
//!   active one all the while: the panel shows its agent.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{App, Context, Entity, Focusable, Pixels, Point, Task, Window};
use mimir_core::access::told_agents;
use mimir_proto::control::{AgentStatus, WaitingInfo};
use mimir_proto::{
    AgentKind, AgentPart, AgentReport, AgentState, AgentTurn, PaneAgent, PaneId, Request, Response,
    RunningTool,
};
use rust_i18n::t;

use super::{Drag, ToggleAgentPanel, Workspace};
use crate::agent_panel::{
    names_references, AgentPanel, AgentPanelEvent, PanelContent, PanelPart, PanelState, PanelTurn,
};
use crate::desktop_notice::{notice_for, notices, DesktopNotice, DesktopNotifier, NoticeState};
use crate::inbox::{last_tool, Inbox, InboxCall, InboxEntry, InboxEvent};
use crate::layout::PanelPlace;
use crate::link_opener::LinkOpener;
use crate::sidebar::{Manager, ToolCall};
use crate::theme;

/// How often the core is asked while the panel is shown.
pub const AGENT_EVERY: Duration = Duration::from_millis(1500);
/// How often the core is asked what the agents of all panes do.
pub const AGENTS_EVERY: Duration = Duration::from_secs(2);
/// How often the sidebar is drawn anew while a tool call runs, so that its
/// duration moves.
pub const RUNNING_EVERY: Duration = Duration::from_secs(1);
/// How wide the panel is, if the window has the room and the user has
/// chosen no other width.
pub const AGENT_WIDTH: f32 = 440.;
/// How narrow the panel may get: the least it can be read at.
pub const AGENT_LEAST: f32 = 320.;
/// How much of the window's width the panel takes at most.
pub const AGENT_MOST: f32 = 0.5;

/// The width of the panel in a window this wide, while the user has chosen
/// none.
pub fn agent_width(window: f32) -> f32 {
    held_agent_width(AGENT_WIDTH, window)
}

/// A width for the panel, held to what a window this wide allows: no wider
/// than its share of the window, and no narrower than it can be read at.
/// The least wins where the two meet, because a panel nobody can read is
/// of no use.
pub fn held_agent_width(wanted: f32, window: f32) -> f32 {
    wanted.min(window * AGENT_MOST).max(AGENT_LEAST)
}

impl Workspace {
    /// Whether the agent panel is shown at the right of the panes.
    pub fn agent_panel_shown(&self) -> bool {
        self.agent_shown
    }

    /// The agent panel, for whoever looks at what it shows.
    pub fn agent_panel(&self) -> &Entity<AgentPanel> {
        &self.agent_panel
    }

    /// Whether the panel is out and shows the agent of this pane. The
    /// action in the header of that pane says so. The inbox in the place
    /// of the panel shows no agent.
    pub fn agent_panel_out_for(&self, pane: PaneId) -> bool {
        self.agent_shown && !self.inbox_shown && self.active == Some(pane)
    }

    /// Whether the inbox is shown in the place of the agent panel.
    pub fn inbox_shown(&self) -> bool {
        self.agent_shown && self.inbox_shown
    }

    /// The inbox, for whoever looks at what it shows.
    pub fn inbox(&self) -> &Entity<Inbox> {
        &self.inbox
    }

    /// Who shows notices on the desktop from now on. The program sets the
    /// one that speaks to the desktop; tests and the test interface never
    /// do, and the window has a silent one until then.
    pub fn set_notifier(&mut self, notifier: Rc<dyn DesktopNotifier>) {
        self.notifier = notifier;
    }

    /// Who opens an address the user chooses from now on. The program sets
    /// the one that starts the user's browser; the window has one that
    /// opens nothing until then.
    pub fn set_link_opener(&mut self, opener: Rc<dyn LinkOpener>) {
        self.link_opener = opener;
    }

    /// What is to be kept of the panel between runs: whether it is out, and
    /// the width the user gave it, if they gave it one.
    pub fn agent_panel_place(&self) -> PanelPlace {
        PanelPlace {
            shown: self.agent_shown,
            width: self.agent_wanted,
        }
    }

    /// Takes what the last run left of the panel: it is out or put away as
    /// it was, and as wide as it was.
    ///
    /// What is handed in is checked like what a file says, wherever it
    /// comes from: a width that is none leaves the panel its usual one. A
    /// width that is one is kept as it is and held to the window where the
    /// panel is shown, not here: the window may grow again.
    pub fn restore_agent_panel(
        &mut self,
        place: PanelPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.agent_wanted = place.width.filter(|width| width.is_finite() && *width > 0.);
        match (place.shown, self.agent_shown) {
            (true, false) => self.show_agent_panel(cx),
            (false, true) => self.hide_agent_panel(window, cx),
            _ => cx.notify(),
        }
    }

    /// How wide the panel is shown in a window this wide: as wide as the
    /// user made it, or as it comes, held to what the window allows.
    pub(super) fn agent_width_in(&self, window: f32) -> f32 {
        held_agent_width(self.agent_wanted.unwrap_or(AGENT_WIDTH), window)
    }

    /// Whether the panel is to be seen: out, and no page in the place of
    /// the panes and of what belongs to them.
    fn agent_panel_seen(&self) -> bool {
        self.agent_shown && !self.page_open()
    }

    /// Whether the keyboard is in the panel, or in the inbox in its place.
    pub(super) fn agent_has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.agent_panel
            .focus_handle(cx)
            .contains_focused(window, cx)
            || self.inbox.focus_handle(cx).contains_focused(window, cx)
    }

    pub(super) fn toggle_agent_panel(
        &mut self,
        _: &ToggleAgentPanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.agent_shown && self.inbox_shown {
            // The inbox stands where the panel stands: the key brings the
            // agent back rather than taking the side away.
            self.show_agent_instead_of_inbox(window, cx);
        } else if self.agent_shown {
            self.hide_agent_panel(window, cx);
        } else {
            self.show_agent_panel(cx);
        }
    }

    /// The action in the header of a pane: brings the panel out for that
    /// pane, which gets the keyboard, or puts the panel away if it is out
    /// for that pane.
    pub(super) fn toggle_agent_panel_for(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.agent_panel_out_for(pane) {
            self.hide_agent_panel(window, cx);
            return;
        }
        // The inbox gives way to the agent of this pane.
        self.inbox_shown = false;
        // The panel is for the pane with the keyboard. With the panel out
        // already this asks the core about that pane at once.
        self.activate(pane, window, cx);
        if !self.agent_shown {
            self.show_agent_panel(cx);
        }
    }

    /// Gives the keyboard to the panel, if the panel is to be seen. The
    /// pane it shows the agent of stays the active one: the keyboard goes
    /// back to it.
    pub(super) fn enter_agent_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent_panel_seen() {
            if self.inbox_shown {
                self.inbox.focus_handle(cx).focus(window, cx);
            } else {
                self.agent_panel.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        }
    }

    /// Takes the keyboard out of the panel and gives it to the pane it came
    /// from. Returns whether the panel had it.
    pub(super) fn leave_agent_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.agent_has_keyboard(window, cx) {
            return false;
        }
        match self.active {
            Some(active) => self.activate(active, window, cx),
            None => self.focus_handle.focus(window, cx),
        }
        true
    }

    /// The left button went down on the edge between the panes and the
    /// panel: the edge follows the pointer from now on.
    ///
    /// Everything the drag needs is taken here, once: where the pointer is
    /// relative to the edge, and how wide the window is. A pointer reports
    /// more often than the window is painted. A move that looked again at
    /// where the last frame had the edge would set that old place against
    /// a width the drag has changed since, and the edge would run ahead
    /// and jump back.
    pub(super) fn grab_agent_edge(
        &mut self,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // The listener that calls this is as old as the last frame; the
        // panel may be put away since.
        if !self.agent_shown {
            return;
        }
        let window = f32::from(window.viewport_size().width);
        // The panel ends where the window ends: its edge is its width away
        // from there.
        let edge = window - self.agent_width_in(window);
        self.drag = Some(Drag::AgentEdge {
            grab: f32::from(position.x) - edge,
            window,
            start: self.agent_wanted,
        });
        cx.notify();
    }

    /// Puts the edge of the panel as near to `edge`, a distance from the
    /// left of a window `window` wide, as the limits of the panel allow
    /// there. The width it has then is the one the user chose.
    pub(super) fn set_agent_edge(&mut self, edge: f32, window: f32, cx: &mut Context<Self>) {
        let width = held_agent_width(window - edge, window);
        if self.agent_wanted != Some(width) {
            self.agent_wanted = Some(width);
            cx.notify();
        }
    }

    /// Gives up a drag of the edge of the panel: the panel is as wide as
    /// it was when the pointer took hold. `start` is what the user had
    /// chosen then.
    pub(super) fn put_agent_edge_back(&mut self, start: Option<f32>, cx: &mut Context<Self>) {
        self.agent_wanted = start;
        cx.notify();
    }

    /// Brings the panel out and starts asking the core. The keyboard stays
    /// where it is: the panel is read while the pane is typed into.
    fn show_agent_panel(&mut self, cx: &mut Context<Self>) {
        self.agent_shown = true;
        self.ask_agent(cx);
        self.agent_watch = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(AGENT_EVERY).await;
            if this.update(cx, |this, cx| this.ask_agent(cx)).is_err() {
                break;
            }
        }));
        cx.notify();
    }

    /// Puts the panel away. Nothing is asked any more, and what the panel
    /// showed is given up.
    fn hide_agent_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_shown = false;
        self.inbox_shown = false;
        self.agent_watch = None;
        self.agent_shows = None;
        self.agent_panel
            .update(cx, |panel, cx| panel.set_content(None, cx));
        // An edge that is gone cannot be held: a drag of it is given up,
        // as Escape gives it up.
        if let Some(Drag::AgentEdge { start, .. }) = self.drag {
            self.drag = None;
            self.put_agent_edge_back(start, cx);
        }
        // A panel that is put away cannot keep the keyboard.
        self.leave_agent_panel(window, cx);
        cx.notify();
    }

    pub(super) fn handle_agent_panel_event(
        &mut self,
        _panel: &Entity<AgentPanel>,
        event: &AgentPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            AgentPanelEvent::Closed => self.hide_agent_panel(window, cx),
            // The panel lets only plain addresses on the web through, and
            // it has shown where this one leads. The system opens it with
            // the program the user set for the web; Mimir connects to
            // nothing itself.
            AgentPanelEvent::LinkChosen(url) => self.link_opener.open(url),
            // The record of what the agent of the active pane did.
            AgentPanelEvent::RecordRequested => {
                if let Some(pane) = self.active {
                    self.show_pane_record(pane, window, cx);
                }
            }
        }
    }

    /// Asks the core which agent runs in the active pane and what it said.
    /// Nothing is asked while the panel is put away or an answer about
    /// that pane is still on its way. An answer still on its way about
    /// another pane does not hold the question back: the panel follows the
    /// active pane at once. While the inbox is in its place, the sessions
    /// of the agents that wait are asked for instead.
    pub(super) fn ask_agent(&mut self, cx: &mut Context<Self>) {
        if self.agent_shown && self.inbox_shown {
            self.ask_inbox(cx);
            return;
        }
        if !self.agent_shown {
            return;
        }
        let Some(pane) = self.active.filter(|pane| self.panes.contains_key(pane)) else {
            self.agent_shows = None;
            self.agent_panel
                .update(cx, |panel, cx| panel.set_untold(false, cx));
            self.show_in_agent_panel(None, cx);
            return;
        };
        if self.agent_asking.contains(&pane) {
            return;
        }
        // What the panel shows of this pane already is not sent again.
        let known = match &self.agent_shows {
            Some((shown, stamp)) if *shown == pane => stamp.clone(),
            _ => None,
        };
        self.agent_asking.insert(pane);
        let response = self.client.send(Request::Agent { pane, known });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                this.agent_asking.remove(&pane);
                this.agent_answered(pane, response, cx);
            });
        })
        .detach();
    }

    fn agent_answered(&mut self, pane: PaneId, response: Response, cx: &mut Context<Self>) {
        // The inbox may have taken the place of the panel meanwhile; the
        // panel asks again when it is back.
        if !self.agent_shown || self.inbox_shown {
            return;
        }
        // The answer is about a pane that is not the active one any more:
        // it is not shown, because the panel is for the active pane. That
        // pane was asked about when it became the active one; where that
        // question is not on its way any more, it is asked about now.
        if self.active != Some(pane) {
            self.ask_agent(cx);
            return;
        }
        let (agent, untold) = match response {
            Response::AgentUnchanged => return,
            Response::Agent { agent } => (agent, false),
            // The core cannot tell what runs in this pane: there is no
            // agent to show, and the panel says that it cannot be told,
            // not that no agent runs there.
            _ => (None, true),
        };
        self.agent_panel
            .update(cx, |panel, cx| panel.set_untold(untold, cx));
        let stamp = agent
            .as_ref()
            .and_then(|agent| agent.session.as_ref())
            .map(|session| session.stamp.clone());
        self.agent_shows = Some((pane, stamp));
        self.tell_panel_manager(cx);
        let content = agent.map(panel_content);
        // References in the answers lead where the remote of this pane
        // says. The pane asks for it where an answer names one and what it
        // knows is not fresh.
        let view = self.panes.get(&pane).map(|shown| shown.view.clone());
        let remote = match &view {
            Some(view) => view.read(cx).remote().map(str::to_owned),
            None => None,
        };
        self.agent_panel
            .update(cx, |panel, cx| panel.set_remote(remote, cx));
        if let Some(view) = view.filter(|_| content.as_ref().is_some_and(names_references)) {
            view.update(cx, |view, cx| view.want_remote(cx));
        }
        self.show_in_agent_panel(content, cx);
    }

    /// Asks the core for the Git remote of the directory a pane works in,
    /// for the references such as `!243` in it and in the panel.
    pub(super) fn ask_remote(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let response = self.client.send(Request::PaneRemote { pane });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| this.remote_answered(pane, response, cx));
        })
        .detach();
    }

    /// Hands the remote the core told to the pane, and to the panel where
    /// it shows the agent of that pane. Every answer is one, also one that
    /// is no remote: the pane asks again only once it is old.
    fn remote_answered(&mut self, pane: PaneId, response: Response, cx: &mut Context<Self>) {
        let remote = match response {
            Response::PaneRemote { remote } => remote,
            _ => None,
        };
        // It comes from a host: only a remote of a form that is read is
        // taken, as the core gave it.
        let remote = remote.filter(|remote| mimir_core::forge::parse_remote(remote).is_some());
        let Some(view) = self.panes.get(&pane).map(|shown| shown.view.clone()) else {
            return;
        };
        view.update(cx, |view, cx| view.set_remote(remote.clone(), cx));
        if self.agent_panel_out_for(pane) {
            self.agent_panel
                .update(cx, |panel, cx| panel.set_remote(remote, cx));
        }
    }

    /// Hands the panel what it is to show, unless it shows just that.
    fn show_in_agent_panel(&mut self, content: Option<PanelContent>, cx: &mut Context<Self>) {
        if self.agent_panel.read(cx).content() == content.as_ref() {
            return;
        }
        self.agent_panel
            .update(cx, |panel, cx| panel.set_content(content, cx));
    }
}

impl Workspace {
    /// Starts asking the core, again and again, which panes have an agent
    /// and what each of them does. The sidebar shows it at the pane, and
    /// its lamp counts who waits. This goes on whether the agent panel is
    /// shown or not: who waits for the user is what Mimir is there to
    /// say. The answer holds nothing an agent said.
    ///
    /// The window is needed for the answer: whether it is the active one
    /// decides whether the active pane is in front (no desktop notice for
    /// it).
    pub(super) fn watch_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._agents_watch = Some(cx.spawn_in(window, async move |this, cx| loop {
            let Ok(response) = this.update(cx, |this, _| this.client.send(Request::Agents {}))
            else {
                break;
            };
            let response = response.await;
            if this
                .update_in(cx, |this, window, cx| {
                    this.agents_answered(response, window, cx)
                })
                .is_err()
            {
                break;
            }
            // The next question waits for the answer and then a while: a
            // core that is slow is not asked faster than it answers.
            cx.background_executor().timer(AGENTS_EVERY).await;
        }));
        // The durations move by the clock of the window, not by asking.
        self.running_tools._tick = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(RUNNING_EVERY).await;
            if this.update(cx, |this, cx| this.running_moved(cx)).is_err() {
                break;
            }
        }));
    }

    /// Draws the sidebar anew if a tool call runs whose duration is known:
    /// that duration has moved on.
    fn running_moved(&mut self, cx: &mut Context<Self>) {
        let counting = self
            .running_tools
            .anchors
            .values()
            .any(|anchor| anchor.ran.is_some());
        if counting {
            self.update_sidebar(cx);
        }
    }

    /// Takes in the tool calls that run as the core said last. A call that
    /// was heard before keeps the moment it was first heard; one that is new
    /// is counted from now, with how long it had run by the time it names
    /// and the clock of this machine. A time in the future (the clocks of
    /// host and machine differ) counts as none at all.
    fn hear_running(&mut self, agents: &HashMap<PaneId, PaneAgent>, cx: &App) {
        let now = cx.background_executor().now();
        let wall_ms = wall_clock_ms();
        let anchors = &mut self.running_tools.anchors;
        anchors.retain(|pane, anchor| agents.get(pane).and_then(running_of) == Some(&anchor.call));
        for agent in agents.values() {
            let Some(call) = running_of(agent) else {
                continue;
            };
            anchors.entry(agent.pane).or_insert_with(|| Anchor {
                call: call.clone(),
                ran: call.since_ms.map(|since| ran_by(wall_ms, since)),
                heard: now,
            });
        }
    }

    fn agents_answered(&mut self, response: Response, window: &Window, cx: &mut Context<Self>) {
        // While the user's one switch is on, a pane that came since is told
        // to the gate (`open_mode`).
        self.open_looks(cx);
        // With the agents, while there are panes on SSH hosts: whether the
        // hooks of those hosts reach Mimir can change with a connection
        // (the core asks no host for it).
        if !self.pane_profiles.is_empty() {
            self.ask_host_hooks(cx);
        } else {
            // Only panes on this machine: what the checking hook decided
            // for their agents comes with the agents all the same.
            self.ask_checks(cx);
        }
        // An answer that is none says nothing about any pane. What stood
        // at the panes is then not left standing as if it were still true:
        // the lamp says who waits now.
        let heard: Option<HashMap<PaneId, PaneAgent>> = match response {
            Response::Agents { agents } => Some(
                agents
                    .into_iter()
                    .map(|agent| (agent.pane, agent))
                    .collect(),
            ),
            _ => None,
        };
        if let Some(now) = heard.as_ref() {
            // By the clock of the window, which a test moves by hand.
            let at = cx.background_executor().now();
            self.tell_desktop(now, at, window);
            self.agents_heard = Some(now.clone());
        }
        let agents = heard.unwrap_or_default();
        self.hear_running(&agents, cx);
        if agents != self.agents {
            self.order_waits(&agents);
            self.agents = agents;
            // Claude Code in a pane of a host without Mimir's hooks: the
            // offer to set them up, once per host and run.
            self.offer_hooks_for_agents(cx);
            self.tell_agents();
            self.tell_panel_manager(cx);
            self.update_sidebar(cx);
            self.update_inbox(cx);
            // Someone new may wait: the inbox, if it is shown, asks for
            // what they called now and not at its next round.
            self.ask_inbox(cx);
            cx.notify();
        }
    }

    /// Keeps in which order the agents that wait began to. An agent that
    /// waits on stays where it is; one that begins to comes last; one
    /// that waits no more is forgotten. Agents that begin in the same
    /// answer come in the order of their panes.
    fn order_waits(&mut self, agents: &HashMap<PaneId, PaneAgent>) {
        self.wait_order.retain(|pane, _| {
            agents
                .get(pane)
                .is_some_and(|agent| agent.state == AgentState::Waiting)
        });
        let mut new: Vec<PaneId> = agents
            .values()
            .filter(|agent| agent.state == AgentState::Waiting)
            .map(|agent| agent.pane)
            .filter(|pane| !self.wait_order.contains_key(pane))
            .collect();
        new.sort_unstable();
        for pane in new {
            self.wait_order.insert(pane, self.next_wait);
            self.next_wait += 1;
        }
    }

    /// The pane in front: the active pane, while the window is the active
    /// one, the pane is not minimised and no page covers the panes. The
    /// user sees what happens there; it gets no desktop notice.
    fn front_pane(&self, window: &Window) -> Option<PaneId> {
        if !window.is_window_active() || self.page_open() {
            return None;
        }
        self.active
            .filter(|pane| self.panes.contains_key(pane) && !self.is_minimized(*pane))
    }

    /// Shows the notices on the desktop that are due with this answer of
    /// the core, heard at the moment `at`: which agents have begun to wait
    /// or have finished since the last answer is for
    /// [`crate::desktop_notice::notices`] to say, and when that is told
    /// for [`crate::desktop_notice::pace::Pace`].
    fn tell_desktop(&mut self, now: &HashMap<PaneId, PaneAgent>, at: Instant, window: &Window) {
        let empty = HashMap::new();
        let (before, first) = match &self.agents_heard {
            Some(before) => (before, false),
            None => (&empty, true),
        };
        let front = self.front_pane(window);
        let changed = notices(before, now, front, &self.isolated, first);
        let due = self
            .notice_pace
            .round(&changed, now, front, &self.isolated, at);
        // A notice says the state the agent has now; a notice is only due
        // for that state.
        for (pane, _) in due {
            if let Some(notice) = now.get(&pane).and_then(|agent| self.desktop_notice(agent)) {
                self.notifier.show(&notice);
            }
        }
    }

    /// The notice for the agent of a pane: its kind, what it does, the
    /// host of the pane and the number the sidebar shows. Nothing else of
    /// the pane is handed on (see [`crate::desktop_notice::notice_for`]).
    /// None for a pane the window does not show.
    fn desktop_notice(&self, agent: &PaneAgent) -> Option<DesktopNotice> {
        let state = match agent.state {
            AgentState::Waiting => NoticeState::Waiting,
            AgentState::Done => NoticeState::Done,
            AgentState::Working | AgentState::Unknown => return None,
        };
        let number = self
            .panes_in_order()
            .iter()
            .position(|pane| *pane == agent.pane)?
            + 1;
        let host = self.pane_hosts.get(&agent.pane).map(String::as_str);
        Some(notice_for(agent.kind, state, host, number))
    }

    /// How many subagents the agent of a pane runs and what it waits for,
    /// as the core said last; the default for a pane without an agent.
    pub(super) fn manager_of(&self, pane: PaneId) -> Manager {
        self.agents
            .get(&pane)
            .map_or_else(Manager::default, |agent| Manager {
                subagents: agent.subagents,
                waits_for: agent.waits_for,
            })
    }

    /// Tells the panel how many subagents the agent it shows runs and what
    /// it waits for.
    fn tell_panel_manager(&mut self, cx: &mut Context<Self>) {
        let manager = self
            .agent_shows
            .as_ref()
            .map_or_else(Manager::default, |(pane, _)| self.manager_of(*pane));
        let told = self
            .agent_shows
            .as_ref()
            .and_then(|(pane, _)| self.agents.get(pane))
            .filter(|agent| agent.from_hooks)
            .map(|agent| match agent.state {
                AgentState::Working => PanelState::Working,
                AgentState::Waiting => PanelState::Waiting,
                AgentState::Done => PanelState::Done,
                AgentState::Unknown => PanelState::Unknown,
            });
        self.agent_panel.update(cx, |panel, cx| {
            panel.set_manager(manager, cx);
            panel.set_told(told, cx);
        });
    }

    /// The agent of a pane, what it does and the tool call that runs, as
    /// its row in the sidebar shows them; `now` by the clock of the window.
    /// A state that is not known is no state: no mark says more than Mimir
    /// knows.
    pub(super) fn agent_in_sidebar(
        &self,
        pane: PaneId,
        now: Instant,
    ) -> (
        Option<theme::AgentKind>,
        Option<theme::AgentState>,
        Option<ToolCall>,
    ) {
        let Some(agent) = self.agents.get(&pane) else {
            return (None, None, None);
        };
        let kind = match agent.kind {
            AgentKind::ClaudeCode => theme::AgentKind::ClaudeCode,
            AgentKind::OpenCode => theme::AgentKind::OpenCode,
        };
        let state = match agent.state {
            AgentState::Working => Some(theme::AgentState::Working),
            AgentState::Waiting => Some(theme::AgentState::Waiting),
            AgentState::Done => Some(theme::AgentState::Done),
            AgentState::Unknown => None,
        };
        let tool = self
            .running_tools
            .anchors
            .get(&pane)
            .filter(|anchor| running_of(agent) == Some(&anchor.call))
            .map(|anchor| ToolCall {
                name: anchor.call.name.clone(),
                running_for: anchor
                    .ran
                    .map(|ran| ran + now.saturating_duration_since(anchor.heard)),
            });
        (Some(kind), state, tool)
    }
}

/// Since when the window counts the tool call that runs in each pane, and
/// what draws the sidebar anew while one does.
#[derive(Default)]
pub(super) struct RunningClock {
    anchors: HashMap<PaneId, Anchor>,
    _tick: Option<Task<()>>,
}

/// A tool call that runs, as the window first heard of it.
struct Anchor {
    /// The call, as the core named it.
    call: RunningTool,
    /// How long it had run when the window first heard of it; `None` if
    /// the session names no time for it.
    ran: Option<Duration>,
    /// When the window first heard of it, by its own clock.
    heard: Instant,
}

/// The tool call that runs in the pane of an agent, while the agent works.
fn running_of(agent: &PaneAgent) -> Option<&RunningTool> {
    match agent.state {
        AgentState::Working => agent.running.as_ref(),
        AgentState::Waiting | AgentState::Done | AgentState::Unknown => None,
    }
}

/// How long a call has run at `wall_ms` that was made at `since_ms`; none
/// at all if it was made later, by a clock that goes ahead.
fn ran_by(wall_ms: u64, since_ms: u64) -> Duration {
    Duration::from_millis(wall_ms.saturating_sub(since_ms))
}

/// The time by the clock of this machine, in milliseconds since the Unix
/// epoch; 0 if the clock stands before it.
fn wall_clock_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

impl Workspace {
    /// Brings out the inbox in the place of the agent panel, with the
    /// keyboard in it: the lamp was chosen to see who waits. A page in the
    /// place of the panes goes, because the inbox belongs to them.
    pub(super) fn show_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page_open() {
            self.close_settings(window, cx);
        }
        self.inbox_shown = true;
        self.update_inbox(cx);
        self.inbox.update(cx, |inbox, cx| inbox.to_first(cx));
        if self.agent_shown {
            self.ask_inbox(cx);
        } else {
            // Starts the round that asks the core; with the inbox shown it
            // asks for the sessions of those who wait.
            self.show_agent_panel(cx);
        }
        self.inbox.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Puts the agent of the active pane back in the place of the inbox.
    /// The keyboard, if it was in the inbox, goes back to that pane.
    fn show_agent_instead_of_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had_keyboard = self.inbox.focus_handle(cx).contains_focused(window, cx);
        self.inbox_shown = false;
        if had_keyboard {
            match self.active {
                Some(active) => self.activate(active, window, cx),
                None => self.focus_handle.focus(window, cx),
            }
        }
        self.ask_agent(cx);
        cx.notify();
    }

    pub(super) fn handle_inbox_event(
        &mut self,
        _inbox: &Entity<Inbox>,
        event: &InboxEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // The pane of the entry gets the keyboard, and its agent the
            // place of the inbox. A minimised pane comes back for it.
            InboxEvent::Chosen(pane) => {
                let pane = *pane;
                if !self.panes.contains_key(&pane) {
                    return;
                }
                self.inbox_shown = false;
                if self.is_minimized(pane) {
                    self.restore(pane, window, cx);
                } else {
                    self.activate(pane, window, cx);
                }
                cx.notify();
            }
            InboxEvent::Closed => self.hide_agent_panel(window, cx),
        }
    }

    /// `Tool::ShowInbox`: brings out the inbox in the place of the panel, as
    /// the lamp does, but the keyboard stays where it is: a client does not
    /// take it from the user. Where the keyboard was in the panel, which
    /// goes, the window itself keeps it (`users_place`): a client does not
    /// choose that the inbox gets it. A page in the
    /// place of the panes stays (leaving it would move the keyboard, and
    /// some pages drop what was typed into them): the inbox is there when
    /// the user leaves the page.
    pub(super) fn show_inbox_for_client(&mut self, cx: &mut Context<Self>) {
        if self.agent_shown && self.inbox_shown {
            return;
        }
        self.inbox_shown = true;
        self.update_inbox(cx);
        self.inbox.update(cx, |inbox, cx| inbox.to_first(cx));
        if self.agent_shown {
            self.ask_inbox(cx);
        } else {
            self.show_agent_panel(cx);
        }
        cx.notify();
    }

    /// `Tool::ShowAgentPanel`: the panel with the agent of this pane, if
    /// it is the user's own pane (the active one); a minimised one comes
    /// back. The panel shows the agent of the active pane, and which pane
    /// that is only the user decides (`users_place`): for another pane the
    /// pane is marked as with `focus_pane`, the panel stays as it is, and
    /// `false` comes back. Not a toggle: with the panel out for the pane
    /// already, nothing changes.
    pub(super) fn show_agent_panel_for_client(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.panes.contains_key(&pane) {
            return false;
        }
        if self.is_minimized(pane) {
            self.restore(pane, window, cx);
        }
        if self.active != Some(pane) {
            self.point_out(pane, cx);
            return false;
        }
        // The inbox gives way to the agent of this pane.
        self.inbox_shown = false;
        if self.agent_shown {
            self.ask_agent(cx);
        } else {
            self.show_agent_panel(cx);
        }
        cx.notify();
        true
    }

    /// `Tool::HideAgentPanel`: puts the panel or the inbox in its place
    /// away. If it had the keyboard, the active pane gets it back. Nothing
    /// changes where it is away already.
    pub(super) fn hide_agent_panel_for_client(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.agent_shown {
            self.hide_agent_panel(window, cx);
        }
    }

    /// The agents of the panes as a client may be told them, by the one
    /// rule of the core ([`told_agents`]): a state from the hooks of a pane
    /// on this machine is told; every other state, from a session file or
    /// from hooks on an SSH host, is told as unknown, isolated panes or
    /// not; isolated panes are left out.
    pub(super) fn told_agents(&self) -> BTreeMap<u64, AgentStatus> {
        told_agents(
            self.agents.values(),
            |pane| self.isolated.contains(&PaneId(pane)),
            |pane| self.is_local_pane(PaneId(pane)),
        )
    }

    /// Hands the agents of the panes to `sink` now and whenever they
    /// change, with the panes that are on an SSH host. The gate of the
    /// control interface waits on them (`wait_for`); it applies the same
    /// rule as [`Workspace::told_agents`] with its own isolated panes.
    pub fn tell_agents_to(&mut self, sink: impl Fn(Vec<PaneAgent>, BTreeSet<u64>) + 'static) {
        self.agents_told = Some(Box::new(sink));
        self.tell_agents();
    }

    /// Tells the agents to whoever wants them.
    fn tell_agents(&self) {
        let Some(sink) = &self.agents_told else {
            return;
        };
        let agents: Vec<PaneAgent> = self.agents.values().cloned().collect();
        let remote: BTreeSet<u64> = agents
            .iter()
            .map(|agent| agent.pane)
            .filter(|pane| !self.is_local_pane(*pane))
            .map(|pane| pane.0)
            .collect();
        sink(agents, remote);
    }

    /// Whether a pane runs on this machine: it has no SSH host and no
    /// profile.
    pub(super) fn is_local_pane(&self, pane: PaneId) -> bool {
        !self.pane_hosts.contains_key(&pane) && !self.pane_profiles.contains_key(&pane)
    }

    /// `Tool::ReadInbox`: who waits, as a client may be told it, in the
    /// order of the inbox. Pane, agent and host; nothing of a session.
    ///
    /// Only the panes whose agent waits as [`Workspace::told_agents`] tells
    /// it: a waiting the hooks on this machine do not prove is told as
    /// unknown there and left out here. Isolated panes are left out
    /// themselves.
    pub(super) fn waiting_for_client(&self) -> Vec<WaitingInfo> {
        let told = self.told_agents();
        self.waiting_panes()
            .into_iter()
            .filter(|pane| !self.isolated.contains(pane))
            .filter_map(|pane| {
                let status = told.get(&pane.0)?;
                if status.state != AgentState::Waiting {
                    return None;
                }
                let host = match self.pane_hosts.get(&pane) {
                    Some(host) => host.clone(),
                    None => self.host.clone(),
                };
                Some(WaitingInfo {
                    pane: pane.0,
                    agent: status.kind,
                    host,
                })
            })
            .collect()
    }

    /// The panes of the agents that wait and that the window shows, the
    /// one that has waited longest first.
    fn waiting_panes(&self) -> Vec<PaneId> {
        let mut waiting: Vec<PaneId> = self
            .agents
            .values()
            .filter(|agent| agent.state == AgentState::Waiting)
            .map(|agent| agent.pane)
            .filter(|pane| self.panes.contains_key(pane))
            .collect();
        waiting.sort_by_key(|pane| {
            (
                self.wait_order.get(pane).copied().unwrap_or(u64::MAX),
                *pane,
            )
        });
        waiting
    }

    /// Asks the core for the session of every agent that waits, for the
    /// last tool it called. Not for an isolated pane, and not again for a
    /// pane whose answer is still on its way. Each question names the
    /// session the inbox knows already, so that the core sends one only
    /// when it has changed.
    fn ask_inbox(&mut self, cx: &mut Context<Self>) {
        if !self.agent_shown || !self.inbox_shown {
            return;
        }
        for pane in self.waiting_panes() {
            if self.isolated.contains(&pane) || self.inbox_asking.contains(&pane) {
                continue;
            }
            let known = self
                .inbox_calls
                .get(&pane)
                .and_then(|(stamp, _)| stamp.clone());
            self.inbox_asking.insert(pane);
            let response = self.client.send(Request::Agent { pane, known });
            cx.spawn(async move |this, cx| {
                let response = response.await;
                let _ = this.update(cx, |this, cx| {
                    this.inbox_asking.remove(&pane);
                    this.inbox_answered(pane, response, cx);
                });
            })
            .detach();
        }
    }

    fn inbox_answered(&mut self, pane: PaneId, response: Response, cx: &mut Context<Self>) {
        match response {
            Response::AgentUnchanged => return,
            Response::Agent { agent } => {
                let session = agent.and_then(|agent| agent.session);
                let stamp = session.as_ref().map(|session| session.stamp.clone());
                let call = session.and_then(|session| last_tool(session.turns));
                self.inbox_calls.insert(pane, (stamp, call));
            }
            // The core cannot say: nothing is shown as if it were known.
            _ => {
                self.inbox_calls.remove(&pane);
            }
        }
        self.update_inbox(cx);
    }

    /// Hands the inbox its entries: everyone who waits, as the core said
    /// last. What was read of a pane that waits no more, or that is
    /// isolated now, is given up.
    pub(super) fn update_inbox(&mut self, cx: &mut Context<Self>) {
        let waiting = self.waiting_panes();
        let isolated = &self.isolated;
        self.inbox_calls
            .retain(|pane, _| waiting.contains(pane) && !isolated.contains(pane));
        let entries = waiting
            .into_iter()
            .filter_map(|pane| {
                let agent = self.agents.get(&pane)?;
                let name = match agent.kind {
                    AgentKind::ClaudeCode => t!("agent_panel.kind_claude_code"),
                    AgentKind::OpenCode => t!("agent_panel.kind_open_code"),
                };
                let host = match self.pane_hosts.get(&pane) {
                    Some(host) => host.clone(),
                    None => t!("inbox.this_machine").into_owned(),
                };
                let call = if self.isolated.contains(&pane) {
                    InboxCall::Isolated
                } else {
                    match self.inbox_calls.get(&pane) {
                        Some((_, Some((name, on)))) => InboxCall::Tool {
                            name: name.clone(),
                            on: on.clone(),
                        },
                        _ => InboxCall::Unknown,
                    }
                };
                // Why Claude Code asks, where the checking hook of Mimir made
                // it ask now: the rule, in fixed words.
                let check = crate::tags::check_words(self.host_hooks.pane_checks.get(&pane))
                    .filter(|(_, look)| *look == crate::tags::TagLook::Waits)
                    .map(|(words, _)| words);
                Some(InboxEntry {
                    pane,
                    agent: name.into_owned(),
                    host,
                    directory: agent.directory.clone(),
                    call,
                    check,
                })
            })
            .collect();
        self.inbox
            .update(cx, |inbox, cx| inbox.set_entries(entries, cx));
    }
}

/// What the core reports about an agent, as the panel shows it.
fn panel_content(agent: AgentReport) -> PanelContent {
    let name = match agent.kind {
        AgentKind::ClaudeCode => t!("agent_panel.kind_claude_code"),
        AgentKind::OpenCode => t!("agent_panel.kind_open_code"),
    };
    let (state, turns, skipped) = match agent.session {
        Some(session) => (
            match session.state {
                AgentState::Working => PanelState::Working,
                AgentState::Waiting => PanelState::Waiting,
                AgentState::Done => PanelState::Done,
                AgentState::Unknown => PanelState::Unknown,
            },
            session.turns.into_iter().map(panel_turn).collect(),
            usize::try_from(session.damaged).unwrap_or(usize::MAX),
        ),
        None => (PanelState::Unknown, Vec::new(), 0),
    };
    PanelContent {
        agent: name.into_owned(),
        place: agent.directory.unwrap_or_default(),
        state,
        turns,
        skipped,
    }
}

fn panel_turn(turn: AgentTurn) -> PanelTurn {
    PanelTurn {
        from_user: turn.from_user,
        time_ms: turn.time_ms,
        parts: turn
            .parts
            .into_iter()
            .map(|part| match part {
                AgentPart::Text { text } => PanelPart::Text(text.into_string()),
                AgentPart::Tool { name, on } => PanelPart::Tool {
                    name,
                    on: on.into_string(),
                },
            })
            .collect(),
    }
}
