//! What the window shows of the panes and their agents, for the test
//! interface ([`mimir_proto::UiRequest::PanesShown`]), and the few things a
//! test of the whole program does in the window that it cannot reach with
//! the keys and the pointer of a private display server.
//!
//! A test of the whole program has to see whether the sidebar, the page
//! "Overview" and the agent panel say the same about an agent, and how the
//! tag of a host's hooks reads, without reading the screen. Everything here
//! is said in fixed words and numbers: no label, no host, no path, no word
//! of an agent. An isolated pane is left out, as everywhere this socket
//! reaches; the program's gate leaves it out once more.
//!
//! The requests that act ([`Workspace::show_page_for_test`],
//! [`Workspace::open_profile_pane_for_test`],
//! [`Workspace::answer_hooks_offer_for_test`]) call what the user's own way
//! there calls, and only the test interface takes them: it is only there
//! with `--test-socket`. The plan of the hooks is never confirmed here:
//! that is the user's yes on the page "Hooks", which a test gives with the
//! keys.

use gpui::{App, Context, Window};
use mimir_proto::{AgentShown, HostHooksChange, PaneId, PaneShown, TestPage, UiResponse, WaitsFor};

use super::Workspace;
use crate::hooks_page::{HooksTag, HostOutcome};
use crate::overview_page::{AgentLine, OverviewView, Source};
use crate::sidebar::{AgentRow, Manager};
use crate::theme::AgentState;

/// The state of an agent in a fixed word.
fn state_word(state: Option<AgentState>) -> &'static str {
    match state {
        Some(AgentState::Working) => "working",
        Some(AgentState::Waiting) => "waiting",
        Some(AgentState::Done) => "done",
        Some(AgentState::Failed) => "failed",
        None => "unknown",
    }
}

/// What an agent waits for, in a fixed word.
fn waits_word(waits_for: WaitsFor) -> &'static str {
    match waits_for {
        WaitsFor::Permission => "permission",
        WaitsFor::Input => "input",
        WaitsFor::Subagents => "subagents",
    }
}

fn agent_shown(state: Option<AgentState>, manager: Manager) -> AgentShown {
    AgentShown {
        state: state_word(state).to_owned(),
        waits_for: manager.waits_for.map(|waits| waits_word(waits).to_owned()),
        subagents: manager.subagents,
    }
}

/// Where the overview says the state of an agent comes from.
fn source_word(source: Source) -> &'static str {
    match source {
        Source::Hooks => "hooks",
        Source::SessionFile => "file",
    }
}

fn view_word(view: OverviewView) -> &'static str {
    match view {
        OverviewView::Terminals => "terminals",
        OverviewView::Agents => "agents",
    }
}

/// A plan for the hooks of a host that waits for the user's yes.
fn plan_word(change: HostHooksChange) -> &'static str {
    match change {
        HostHooksChange::SetUp => "set_up",
        HostHooksChange::Remove => "remove",
    }
}

/// What the last setup or removal on a host came to.
fn outcome_word(outcome: &HostOutcome) -> &'static str {
    match outcome {
        HostOutcome::Applied(HostHooksChange::SetUp) => "set_up",
        HostOutcome::Applied(HostHooksChange::Remove) => "removed",
        HostOutcome::Failed(_) => "failed",
    }
}

/// The tag of the hooks of a host or of this machine in a fixed word: the
/// same three states as the tag in the sidebar and the overview
/// ([`HooksTag::decide`]).
fn tag_word(tag: HooksTag) -> &'static str {
    match tag {
        HooksTag::On => "on",
        HooksTag::OnWithoutEvents => "no_events",
        HooksTag::Off => "off",
        HooksTag::NotKnown => "not_known",
    }
}

impl Workspace {
    /// The row of the sidebar of a pane.
    fn sidebar_row(&self, pane: PaneId, cx: &App) -> Option<AgentRow> {
        let overview = self.sidebar.read(cx).overview();
        overview
            .hosts
            .iter()
            .flat_map(|host| &host.directories)
            .flat_map(|directory| &directory.rows)
            .chain(overview.folders.iter().flat_map(|folder| &folder.rows))
            .find(|row| row.pane == pane)
            .cloned()
    }

    /// The rows of the agents on the page "Overview": those it shows while
    /// it is open, else those it would show.
    fn overview_agents(&self, cx: &App) -> Vec<AgentLine> {
        match &self.overview {
            Some((page, _)) => page.read(cx).rows().agents.clone(),
            None => self.overview_rows(cx).agents,
        }
    }

    /// The tag of the hooks of the host of a pane as the sidebar and the
    /// overview show it; `none` where they show none.
    fn host_tag(&self, pane: PaneId) -> &'static str {
        match self.pane_profiles.get(&pane) {
            // The same decision as the sidebar's (`HooksTag::decide`).
            Some(profile) => self.host_hooks.tag_for(profile).map_or("none", tag_word),
            None => self.local_hooks_tag().map_or("none", tag_word),
        }
    }

    /// The page in the place of the panes, in a fixed word, in the order
    /// the sidebar is told it.
    fn page_word(&self) -> &'static str {
        if self.settings.is_some() {
            "settings"
        } else if self.ai.is_some() {
            "ai"
        } else if self.vault.is_some() {
            "vault"
        } else if self.hooks.is_some() {
            "hooks"
        } else if self.overview.is_some() {
            "overview"
        } else if self.record.is_some() {
            "record"
        } else if self.known_hosts.is_some() {
            "known_hosts"
        } else if self.past.page.is_some() {
            "sessions"
        } else if self.ssh_shown {
            "ssh"
        } else if self.audit_shown {
            "audit"
        } else {
            "none"
        }
    }

    /// What the sidebar says of the checking hook for the agent of a pane,
    /// in fixed words: `asking <rule>` or `denied <count> <rule>`, as its
    /// tag shows it (`crate::tags::check_words`); `None` without a tag.
    fn check_word(&self, pane: PaneId) -> Option<String> {
        let checks = self.host_hooks.pane_checks.get(&pane)?;
        if let Some(rule) = &checks.asking {
            Some(format!("asking {rule}"))
        } else if checks.lost_lines > 0 {
            Some(format!("lost {}", checks.lost_lines))
        } else if checks.denied > 0 {
            let rule = checks.rule.as_deref().unwrap_or("");
            Some(format!("denied {} {rule}", checks.denied))
        } else {
            None
        }
    }

    /// What the window shows of the panes and their agents, for the test
    /// interface. Isolated panes are left out.
    pub fn panes_shown(&self, window: &Window, cx: &App) -> UiResponse {
        let agents = self.overview_agents(cx);
        let panes = self
            .panes_in_order()
            .into_iter()
            .filter(|pane| !self.isolated.contains(pane))
            .map(|pane| {
                let sidebar = self
                    .sidebar_row(pane, cx)
                    .filter(|row| row.agent.is_some())
                    .map(|row| agent_shown(row.state, row.manager));
                let line = agents.iter().find(|line| line.pane == pane);
                PaneShown {
                    pane,
                    sidebar,
                    overview: line.map(|line| agent_shown(line.state, line.manager)),
                    source: line.map(|line| source_word(line.source).to_owned()),
                    host_tag: self.host_tag(pane).to_owned(),
                    check: self.check_word(pane),
                }
            })
            .collect();
        let overview_view = self
            .overview
            .as_ref()
            .map(|(page, _)| view_word(page.read(cx).view()).to_owned());
        let keyboard = self
            .hooks
            .as_ref()
            .and_then(|(page, _)| page.read(cx).keyboard_on(window))
            .map(str::to_owned);
        let hosts = self.host_hooks_views();
        let host_plan = hosts
            .iter()
            .find_map(|host| host.plan.as_ref())
            .map(|plan| plan_word(plan.change).to_owned());
        let host_outcome = hosts
            .iter()
            .find_map(|host| host.outcome.as_ref())
            .map(|outcome| outcome_word(outcome).to_owned());
        UiResponse::PanesShown {
            page: self.page_word().to_owned(),
            overview_view,
            keyboard,
            hooks_offer: self
                .hooks_offer()
                .map(|(_, pane)| pane)
                .filter(|pane| !self.isolated.contains(pane)),
            host_plan,
            host_busy: hosts.iter().any(|host| host.busy),
            host_outcome,
            panes,
        }
    }

    /// Test only: shows a page, or the panes again, as the user's way there
    /// does.
    pub fn show_page_for_test(
        &mut self,
        page: TestPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match page {
            TestPage::Panes => self.close_settings(window, cx),
            TestPage::OverviewTerminals => {
                self.show_overview(OverviewView::Terminals, true, window, cx)
            }
            TestPage::OverviewAgents => self.show_overview(OverviewView::Agents, true, window, cx),
            TestPage::Hooks => self.show_hooks(window, cx),
            TestPage::Ssh => self.show_ssh(window, cx),
            TestPage::Vault => self.show_vault(window, cx),
            TestPage::Settings => self.show_settings(window, cx),
        }
    }

    /// Test only: the page "SSH" with the editor of a profile the window
    /// knows, or of a new one, as "Edit" and "New profile" open it.
    /// `false` for a profile the window does not know.
    pub fn edit_profile_for_test(
        &mut self,
        profile: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if profile.is_some_and(|id| !self.profiles.iter().any(|known| known.id == id)) {
            return false;
        }
        self.show_ssh(window, cx);
        let Some(page) = self.ssh_page().cloned() else {
            return false;
        };
        page.update(cx, |page, cx| match profile {
            Some(id) => page.edit_profile(id, window, cx),
            None => page.new_profile(window, cx),
        });
        true
    }

    /// Test only: the bar of public keys for a pane, as "Insert public
    /// key…" in its menu opens it. `false` for a pane that is not there.
    pub fn open_key_picker_for_test(&mut self, pane: PaneId, cx: &mut Context<Self>) -> bool {
        if !self.panes.contains_key(&pane) {
            return false;
        }
        self.open_key_picker(pane, cx);
        true
    }

    /// Test only: a pane on the host of a profile the window knows, as
    /// "Connect" on the page "SSH" opens it. `false` for a profile the
    /// window does not know.
    pub fn open_profile_pane_for_test(
        &mut self,
        profile: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.profiles.iter().any(|known| known.id == profile) {
            return false;
        }
        self.connect(profile, window, cx);
        true
    }

    /// Test only: the answer to the offer to set up the hooks of a host, as
    /// its buttons give it. `false` where no offer stands.
    pub fn answer_hooks_offer_for_test(
        &mut self,
        set_up: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.hooks_offer().is_none() {
            return false;
        }
        if set_up {
            self.accept_hooks_offer(window, cx);
        } else {
            self.decline_hooks_offer(window, cx);
        }
        true
    }
}
