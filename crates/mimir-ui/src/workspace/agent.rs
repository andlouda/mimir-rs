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

use std::collections::HashMap;
use std::time::Duration;

use gpui::{Context, Entity, Focusable, Window};
use mimir_proto::{
    AgentKind, AgentPart, AgentReport, AgentState, AgentTurn, PaneAgent, PaneId, Request, Response,
};
use rust_i18n::t;

use super::{ToggleAgentPanel, Workspace};
use crate::agent_panel::{
    AgentPanel, AgentPanelEvent, PanelContent, PanelPart, PanelState, PanelTurn,
};
use crate::theme;

/// How often the core is asked while the panel is shown.
pub const AGENT_EVERY: Duration = Duration::from_millis(1500);
/// How often the core is asked what the agents of all panes do.
pub const AGENTS_EVERY: Duration = Duration::from_secs(2);
/// How wide the panel is, if the window has the room.
pub const AGENT_WIDTH: f32 = 440.;
/// How narrow the panel may get.
pub const AGENT_LEAST: f32 = 320.;
/// How much of the window's width the panel takes at most.
pub const AGENT_MOST: f32 = 0.5;

/// The width of the panel in a window this wide.
pub fn agent_width(window: f32) -> f32 {
    AGENT_WIDTH.min(window * AGENT_MOST).max(AGENT_LEAST)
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

    pub(super) fn toggle_agent_panel(
        &mut self,
        _: &ToggleAgentPanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.agent_shown {
            self.hide_agent_panel(window, cx);
        } else {
            self.show_agent_panel(cx);
        }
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
        self.agent_watch = None;
        self.agent_shows = None;
        self.agent_panel
            .update(cx, |panel, cx| panel.set_content(None, cx));
        // A panel that is put away cannot keep the keyboard.
        if self
            .agent_panel
            .focus_handle(cx)
            .contains_focused(window, cx)
        {
            match self.active {
                Some(active) => self.activate(active, window, cx),
                None => self.focus_handle.focus(window, cx),
            }
        }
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
            AgentPanelEvent::LinkChosen(url) => cx.open_url(url),
        }
    }

    /// Asks the core which agent runs in the active pane and what it said.
    /// Nothing is asked while the panel is put away or an answer is still
    /// on its way.
    pub(super) fn ask_agent(&mut self, cx: &mut Context<Self>) {
        if !self.agent_shown || self.agent_asking {
            return;
        }
        let Some(pane) = self.active.filter(|pane| self.panes.contains_key(pane)) else {
            self.agent_shows = None;
            self.show_in_agent_panel(None, cx);
            return;
        };
        // What the panel shows of this pane already is not sent again.
        let known = match &self.agent_shows {
            Some((shown, stamp)) if *shown == pane => stamp.clone(),
            _ => None,
        };
        self.agent_asking = true;
        let response = self.client.send(Request::Agent { pane, known });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                this.agent_asking = false;
                this.agent_answered(pane, response, cx);
            });
        })
        .detach();
    }

    fn agent_answered(&mut self, pane: PaneId, response: Response, cx: &mut Context<Self>) {
        if !self.agent_shown {
            return;
        }
        // The answer is about a pane that is not the active one any more:
        // the panel is for the active pane, so it is asked about at once.
        if self.active != Some(pane) {
            self.ask_agent(cx);
            return;
        }
        let agent = match response {
            Response::AgentUnchanged => return,
            Response::Agent { agent } => agent,
            // The core cannot tell what runs in this pane: there is no
            // agent to show.
            _ => None,
        };
        let stamp = agent
            .as_ref()
            .and_then(|agent| agent.session.as_ref())
            .map(|session| session.stamp.clone());
        self.agent_shows = Some((pane, stamp));
        self.show_in_agent_panel(agent.map(panel_content), cx);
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
    pub(super) fn watch_agents(&mut self, cx: &mut Context<Self>) {
        self._agents_watch = Some(cx.spawn(async move |this, cx| loop {
            let Ok(response) = this.update(cx, |this, _| this.client.send(Request::Agents {}))
            else {
                break;
            };
            let response = response.await;
            if this
                .update(cx, |this, cx| this.agents_answered(response, cx))
                .is_err()
            {
                break;
            }
            // The next question waits for the answer and then a while: a
            // core that is slow is not asked faster than it answers.
            cx.background_executor().timer(AGENTS_EVERY).await;
        }));
    }

    fn agents_answered(&mut self, response: Response, cx: &mut Context<Self>) {
        // An answer that is none says nothing about any pane. What stood
        // at the panes is then not left standing as if it were still true:
        // the lamp says who waits now.
        let agents: HashMap<PaneId, PaneAgent> = match response {
            Response::Agents { agents } => agents
                .into_iter()
                .map(|agent| (agent.pane, agent))
                .collect(),
            _ => HashMap::new(),
        };
        if agents != self.agents {
            self.agents = agents;
            self.update_sidebar(cx);
            cx.notify();
        }
    }

    /// The agent of a pane and what it does, as its row in the sidebar
    /// shows them. A state that is not known is no state: no mark says
    /// more than Mimir knows.
    pub(super) fn agent_in_sidebar(
        &self,
        pane: PaneId,
    ) -> (Option<theme::AgentKind>, Option<theme::AgentState>) {
        let Some(agent) = self.agents.get(&pane) else {
            return (None, None);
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
        (Some(kind), state)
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
