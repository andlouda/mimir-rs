//! Talking to the agent in a pane in auto mode, switched by the user
//! (docs/SPEC.md, "Mit dem Programm im Pane sprechen"): AI clients send
//! text and Enter to that agent without a question, so that one AI can
//! instruct another.
//!
//! The switch lives in the core's gate, on the entry of auto mode of the
//! pane, in memory, and is for one process. So the window asks the core
//! which agent sits at the terminal of the pane before it asks the user: the
//! bar of `confirm_lift` names it, and the yes is for it alone
//! ([`WorkspaceEvent::Talking`]). Where none is proven, and in a pane on an
//! SSH host, where nothing can prove it, there is no bar and the line at the
//! bottom of the window says why. Switching it off happens at once.
//!
//! What the gate says afterwards comes back in the state of AI access
//! ([`AiState::auto_talking`]), and only that is shown. While it is on the
//! window asks the core with every round of the agents who sits there and
//! hands the answer to the gate ([`WorkspaceEvent::TalkingLooked`]), so that
//! the mark goes with the agent and not only at the next call.

use gpui::Context;
use mimir_core::access::Widening;
use mimir_proto::{AgentInFront, AgentKind, AgentProgram, InFront, PaneId, Request, Response};
use rust_i18n::t;

use super::{agent_product, ToggleTalking, Workspace, WorkspaceEvent};
use crate::ai_page::AiState;
use crate::tags::Tag;

/// What an agent program is called.
fn product(program: AgentProgram) -> String {
    match program {
        AgentProgram::ClaudeCode => agent_product(AgentKind::ClaudeCode),
        AgentProgram::OpenCode => agent_product(AgentKind::OpenCode),
        AgentProgram::Codex => t!("lift.talking_codex").into_owned(),
    }
}

impl Workspace {
    /// Whether clients may talk to an agent in the pane, as the gate said
    /// last. Never without its auto mode.
    pub fn in_talking(&self, pane: PaneId) -> bool {
        self.in_auto_mode(pane) && self.ai_state.auto_talking.contains_key(&pane.0)
    }

    /// The mark of a pane in auto mode to whose agent clients may talk;
    /// `None` for any other. While the standing approvals rest everything
    /// asks there too, and the mark of auto mode says that instead.
    pub(super) fn talking_tag(&self, pane: PaneId) -> Option<Tag> {
        let counts = self.in_talking(pane) && !self.ai_state.auto_rests;
        counts.then(crate::tags::talking_tag)
    }

    /// What the bar says before talking goes on: to which program, what goes
    /// through, that Mimir cannot read what the agent makes of it, and that
    /// a client can answer the agent's own questions. Fixed words, a pane
    /// and a process number: nothing a client or a program wrote.
    pub(super) fn talking_lift_words(&self, pane: PaneId, with: AgentInFront) -> String {
        t!(
            "lift.talking",
            pane = pane.0,
            program = product(with.program),
            process = with.process
        )
        .into_owned()
    }

    fn say_of_talking(&mut self, said: String, cx: &mut Context<Self>) {
        self.note = Some(said);
        cx.notify();
    }

    /// Asks the gate to switch talking in a pane the other way round from
    /// what it said last. Where the gate would refuse, the window says why
    /// and asks nothing.
    pub(super) fn toggle_talking_of(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        if self.ai_state.auto_talking.contains_key(&pane.0) {
            // A no: at once, without a question.
            cx.emit(WorkspaceEvent::Talking { pane, with: None });
            return;
        }
        if !self.in_auto_mode(pane) {
            self.say_of_talking(
                t!("notice.talking_needs_auto", pane = pane.0).into_owned(),
                cx,
            );
            return;
        }
        if !self.is_local_pane(pane) {
            self.say_of_talking(
                t!("notice.talking_not_on_hosts", pane = pane.0).into_owned(),
                cx,
            );
            return;
        }
        let asked = self.client.send(Request::AgentInFront { pane });
        cx.spawn(async move |this, cx| {
            let front = match asked.await {
                Response::AgentInFront { front } => front,
                _ => InFront::Unknown,
            };
            let _ = this.update(cx, |this, cx| this.ask_to_talk(pane, front, cx));
        })
        .detach();
    }

    /// The core said who sits at the terminal of the pane in which the user
    /// wants clients to talk: the bar asks about that agent, or the window
    /// says that there is none.
    fn ask_to_talk(&mut self, pane: PaneId, front: InFront, cx: &mut Context<Self>) {
        // Asked a moment ago: the pane may have gone, or auto mode in it.
        if !self.panes.contains_key(&pane) || !self.in_auto_mode(pane) || self.in_talking(pane) {
            return;
        }
        match front {
            InFront::Agent(with) => {
                self.ask_to_lift(Widening::Talking { pane: pane.0, with }, None, cx)
            }
            InFront::Other => self.say_of_talking(
                t!("notice.talking_no_agent", pane = pane.0).into_owned(),
                cx,
            ),
            InFront::Unknown => self.say_of_talking(
                t!("notice.talking_not_proven", pane = pane.0).into_owned(),
                cx,
            ),
        }
    }

    /// Ctrl+Shift+Alt+Y: the active pane.
    pub(super) fn toggle_talking(
        &mut self,
        _: &ToggleTalking,
        _: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.active {
            self.toggle_talking_of(pane, cx);
        }
    }

    /// The user said yes to the bar about talking to this agent.
    pub(super) fn talking_confirmed(
        &mut self,
        pane: PaneId,
        with: AgentInFront,
        cx: &mut Context<Self>,
    ) {
        if self.in_auto_mode(pane) {
            cx.emit(WorkspaceEvent::Talking {
                pane,
                with: Some(with),
            });
        }
    }

    /// Asks the core who sits at the terminal of every pane in which clients
    /// may talk, and hands each answer to the gate, which decides.
    pub(super) fn look_at_talking(&mut self, cx: &mut Context<Self>) {
        for (pane, with) in self.ai_state.auto_talking.clone() {
            let pane = PaneId(pane);
            let asked = self.client.send(Request::AgentInFront { pane });
            cx.spawn(async move |this, cx| {
                let Response::AgentInFront { front } = asked.await else {
                    return;
                };
                if front == InFront::Unknown || front == InFront::Agent(with) {
                    return;
                }
                let _ = this.update(cx, |_, cx| {
                    cx.emit(WorkspaceEvent::TalkingLooked { pane, with, front });
                });
            })
            .detach();
        }
    }

    /// What changed about talking between the state the window had and the
    /// one the gate says now: the line at the bottom of the window says it
    /// for the panes that are still there, where auto mode did not end with
    /// it (that has its own line). A bar that asks for it goes where its
    /// pane left auto mode. `true` if a mark changed.
    pub(super) fn talking_changed(
        &mut self,
        before: &AiState,
        now: &AiState,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(Widening::Talking { pane, .. }) = self.lift_asked() {
            if !now.auto_mode.contains(&pane) {
                self.drop_lift(cx);
            }
        }
        if before.auto_talking == now.auto_talking {
            return false;
        }
        let is_there = |pane: &u64| self.panes.contains_key(&PaneId(*pane));
        let ended = before
            .auto_talking
            .keys()
            .filter(|pane| !now.auto_talking.contains_key(*pane))
            .filter(|pane| is_there(pane) && now.auto_mode.contains(*pane))
            .map(|pane| t!("notice.talking_off", pane = *pane).into_owned());
        let begun = now
            .auto_talking
            .iter()
            .filter(|(pane, with)| before.auto_talking.get(*pane) != Some(*with))
            .filter(|(pane, _)| is_there(pane))
            .map(|(pane, with)| {
                t!(
                    "notice.talking_on",
                    pane = *pane,
                    program = product(with.program)
                )
                .into_owned()
            });
        let said: Vec<String> = ended.chain(begun).collect();
        if !said.is_empty() {
            self.note = Some(said.join(" "));
        }
        true
    }
}
