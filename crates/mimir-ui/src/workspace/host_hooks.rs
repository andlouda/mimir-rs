//! The hooks of Claude Code on SSH hosts in the window (docs/SPEC.md,
//! "Hooks über SSH").
//!
//! The window never assumes how the hooks of a host stand: it asks the
//! core ([`Request::ListHostHooks`]) at the start, after every connect and
//! every pane of a host that goes, after a profile changed and after a
//! setup or a removal, and with every round of the agents while panes on
//! SSH hosts are open (a connection or its forwarding can change on its
//! own; the core asks no host for the list), and hands the answer to the sidebar and the overview
//! ("Hooks on"/"Hooks off" at each host) and to the page "Hooks" (a section
//! per host).
//!
//! # The offer in the pane
//!
//! On the first connect to a host where Claude Code is found (in the
//! settings file the core reads there, or as an agent in a pane of that
//! host) and Mimir's hooks are not on, a line in that pane, between its
//! header and its terminal, offers to set them up. It is offered once per
//! host and run, and never for a profile whose user said "Not for this
//! host" (kept in the profile, `hooks_declined`). "Set up" leads to the
//! page "Hooks", where the core's plan is shown before anything is written.
//!
//! # Nothing without the user's yes
//!
//! A setup or a removal is two requests: [`Request::PlanHostHooks`] makes a
//! plan and writes nothing; [`Request::ApplyHostHooks`] carries out exactly
//! that plan, by its token, and is only sent when the user presses "Yes,
//! write exactly this" under the plan. No tool of the control interface
//! reaches any of this.

use std::collections::{BTreeMap, HashMap, HashSet};

use gpui::{div, prelude::*, rgb, Context, Div, MouseButton, Window};
use mimir_proto::{
    AgentKind, HostChecking, HostHooks, HostHooksChange, HostHooksForward, HostHooksPlan,
    HostSettingsFile, PaneChecks, PaneId, Request, Response,
};
use rust_i18n::t;

use super::Workspace;
use crate::hooks_page::{HooksTag, HostOutcome, HostView};
use crate::theme;

mod entries;
mod left;

/// What the window knows about the hooks of one host besides what the
/// core lists: the file it read there, a plan, and what came of the last
/// write.
#[derive(Debug, Clone, Default)]
pub(super) struct HostState {
    file: Option<HostSettingsFile>,
    plan: Option<HostHooksPlan>,
    /// Requests about this host on their way.
    busy: usize,
    outcome: Option<HostOutcome>,
}

/// The hooks of the SSH hosts as the window holds them.
#[derive(Default)]
pub(super) struct HostHooksState {
    /// What the core said last about the hosts this run reached.
    listed: Vec<HostHooks>,
    /// The rest, by the id of the profile.
    hosts: HashMap<String, HostState>,
    /// The profiles whose settings file was asked for on its own in this
    /// run, to see whether Claude Code is there.
    file_asked: HashSet<String>,
    /// The profiles that were offered the setup in this run: never twice.
    offered: HashSet<String>,
    /// The profiles whose line about the forwarded agent the user has read
    /// in this run.
    forward_read: HashSet<String>,
    /// The profile whose offer stands in a pane now.
    offer: Option<String>,
    /// The profiles the user asked to delete in this run while Mimir's
    /// hooks stood on their host: the first asking led to the removal, the
    /// second deletes (`left.rs`).
    leave_asked: HashSet<String>,
    /// Whether the hooks of the panes on this machine reach Mimir, as the
    /// core says of this machine (`HostCapabilities::hooks`); `None` while
    /// it has not said.
    local: Option<bool>,
    /// How the checking hook stands on each host, by the id of its
    /// profile, as the core said last ("Hooks prüfen (PreToolUse)").
    checks: HashMap<String, HostChecking>,
    /// What the checking hook decided for the agent of each pane, as the
    /// core said last. Counts and rules only.
    pub(super) pane_checks: HashMap<PaneId, PaneChecks>,
}

impl Workspace {
    /// Asks the core how the hooks of the SSH hosts stand, and tells the
    /// sidebar, the overview and the page "Hooks". An answer that is none
    /// leaves nothing standing that may be untrue.
    pub(super) fn ask_host_hooks(&mut self, cx: &mut Context<Self>) {
        let response = self.client.send(Request::ListHostHooks {});
        // This machine is asked as well: whether its hooks reach Mimir is
        // what the core says it can do, never assumed.
        let local = self.client.send(Request::Host {});
        // And how the checking hook stands, with what it decided for the
        // agents of the panes.
        let checks = self.client.send(Request::ListChecks {});
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let local = match local.await {
                Response::Host { capabilities, .. } => Some(capabilities.hooks),
                _ => None,
            };
            let (host_checks, pane_checks) = match checks.await {
                Response::Checks { hosts, panes } => (hosts, panes),
                _ => (Vec::new(), Vec::new()),
            };
            let _ = this.update(cx, |this, cx| {
                this.host_hooks.local = local;
                this.host_hooks.checks = host_checks
                    .into_iter()
                    .map(|checking| (checking.profile.clone(), checking))
                    .collect();
                let pane_checks: HashMap<PaneId, PaneChecks> = pane_checks
                    .into_iter()
                    .map(|seen| (seen.pane, seen))
                    .collect();
                if pane_checks != this.host_hooks.pane_checks {
                    this.host_hooks.pane_checks = pane_checks;
                    this.update_sidebar(cx);
                }
                this.host_hooks.listed = match response {
                    Response::HostHooksList { hosts } => hosts,
                    _ => Vec::new(),
                };
                this.look_for_claude(cx);
                if this.hooks.is_some() {
                    this.read_unread_hosts(cx);
                }
                this.tell_host_hooks(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the core only what the checking hook decided for the agents of
    /// the panes, and tells the sidebar, the overview and the inbox ("Hooks
    /// prüfen (PreToolUse)"). An answer that is none takes away what stood.
    pub(super) fn ask_checks(&mut self, cx: &mut Context<Self>) {
        let checks = self.client.send(Request::ListChecks {});
        cx.spawn(async move |this, cx| {
            let (hosts, panes) = match checks.await {
                Response::Checks { hosts, panes } => (hosts, panes),
                _ => (Vec::new(), Vec::new()),
            };
            let _ = this.update(cx, |this, cx| {
                let pane_checks: HashMap<PaneId, PaneChecks> =
                    panes.into_iter().map(|seen| (seen.pane, seen)).collect();
                // How the checking hook of each host stands comes with the
                // same answer, and with it how the entry on the host stands
                // against its profile.
                let host_checks: HashMap<String, HostChecking> = hosts
                    .into_iter()
                    .map(|checking| (checking.profile.clone(), checking))
                    .collect();
                let hosts_changed = host_checks != this.host_hooks.checks;
                let panes_changed = pane_checks != this.host_hooks.pane_checks;
                if hosts_changed {
                    this.host_hooks.checks = host_checks;
                }
                if panes_changed {
                    this.host_hooks.pane_checks = pane_checks;
                    this.update_sidebar(cx);
                }
                if hosts_changed || panes_changed {
                    this.tell_host_hooks(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// On the first connect to a host that does not report its hooks, and
    /// whose user has not declined them, asks once in the run whether
    /// Claude Code is there: the core reads the settings file on the host.
    fn look_for_claude(&mut self, cx: &mut Context<Self>) {
        let ask: Vec<String> = self
            .host_hooks
            .listed
            .iter()
            .filter(|host| host.connected && self.may_offer(&host.profile))
            .filter(|host| self.has_pane(&host.profile))
            .filter(|host| !self.host_hooks.file_asked.contains(&host.profile))
            .map(|host| host.profile.clone())
            .collect();
        for profile in ask {
            self.host_hooks.file_asked.insert(profile.clone());
            self.ask_host_file(profile, cx);
        }
    }

    /// While the page "Hooks" is shown: the file of every host it shows
    /// that is connected and was not asked for yet in this run. Read again
    /// on the page asks once more.
    fn read_unread_hosts(&mut self, cx: &mut Context<Self>) {
        let unread: Vec<String> = self
            .host_views()
            .into_iter()
            .filter(|view| view.hooks.connected && view.file.is_none() && !view.busy)
            .filter(|view| !self.host_hooks.file_asked.contains(&view.hooks.profile))
            .map(|view| view.hooks.profile)
            .collect();
        for profile in unread {
            self.ask_host_file(profile, cx);
        }
    }

    /// Reads the settings file on the host of a profile through the core.
    pub(super) fn ask_host_file(&mut self, profile: String, cx: &mut Context<Self>) {
        self.host_hooks.file_asked.insert(profile.clone());
        self.host_hooks
            .hosts
            .entry(profile.clone())
            .or_default()
            .busy += 1;
        let response = self.client.send(Request::HostHooksFile {
            profile: profile.clone(),
        });
        self.tell_host_hooks(cx);
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                let state = this.host_hooks.hosts.entry(profile.clone()).or_default();
                state.busy = state.busy.saturating_sub(1);
                let mut found = false;
                // Only the file of the host that was asked about.
                if let Response::HostHooksFile { file } = response {
                    if file.profile == profile {
                        found = file.claude_found;
                        state.file = Some(*file);
                    }
                }
                if found {
                    this.offer_hooks(&profile, cx);
                }
                this.tell_host_hooks(cx);
                // The core has just read the file on the host: how its
                // checking entry stands against the profile may be new.
                this.ask_checks(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Everything about the hosts read again: the list, and the file of
    /// every host the page shows that is connected.
    pub(super) fn read_all_hosts(&mut self, cx: &mut Context<Self>) {
        let connected: Vec<String> = self
            .host_views()
            .into_iter()
            .filter(|view| view.hooks.connected)
            .map(|view| view.hooks.profile)
            .collect();
        for profile in connected {
            self.ask_host_file(profile, cx);
        }
        self.ask_host_hooks(cx);
    }

    /// A Claude Code agent was found in panes of these hosts: their offer,
    /// where it was not made yet.
    pub(super) fn offer_hooks_for_agents(&mut self, cx: &mut Context<Self>) {
        let profiles: Vec<String> = self
            .agents
            .values()
            .filter(|agent| agent.kind == AgentKind::ClaudeCode)
            .filter_map(|agent| self.pane_profiles.get(&agent.pane).cloned())
            .collect();
        for profile in profiles {
            self.offer_hooks(&profile, cx);
        }
    }

    /// Whether the setup may be offered for the host of a profile: its
    /// hooks are not switched on and its user has not declined them, as
    /// far as the profile and the core say.
    fn may_offer(&self, profile: &str) -> bool {
        let kept = self.profiles.iter().find(|known| known.id == profile);
        // A server is never offered the hooks (`docs/SPEC.md`, "Wofür ein
        // Profil ist"), and its host is not asked for Claude Code.
        if kept.is_some_and(|kept| kept.is_server()) {
            return false;
        }
        let listed = self
            .host_hooks
            .listed
            .iter()
            .find(|host| host.profile == profile);
        if kept.is_none() && listed.is_none() {
            return false;
        }
        let kept_ok = kept.is_none_or(|kept| !kept.hooks && !kept.hooks_declined);
        let listed_ok = listed.is_none_or(|host| !host.switched_on && !host.declined);
        kept_ok && listed_ok
    }

    /// Whether a pane of a profile is there or on its way.
    fn has_pane(&self, profile: &str) -> bool {
        self.pane_profiles.values().any(|id| id == profile)
    }

    /// The first pane of a profile that is there, by its number.
    fn pane_of_profile(&self, profile: &str) -> Option<PaneId> {
        self.pane_profiles
            .iter()
            .filter(|(pane, id)| *id == profile && self.panes.contains_key(pane))
            .map(|(pane, _)| *pane)
            .min()
    }

    /// Shows the offer for the host of a profile in one of its panes, once
    /// per host and run.
    fn offer_hooks(&mut self, profile: &str, cx: &mut Context<Self>) {
        // An offer whose host has no pane any more makes room.
        let standing = self
            .host_hooks
            .offer
            .as_ref()
            .is_some_and(|shown| self.has_pane(shown));
        if self.host_hooks.offered.contains(profile)
            || standing
            || !self.may_offer(profile)
            || !self.has_pane(profile)
        {
            return;
        }
        self.host_hooks.offered.insert(profile.to_owned());
        self.host_hooks.offer = Some(profile.to_owned());
        cx.notify();
    }

    /// "Set up" in the offer: the page "Hooks" with the plan of the core
    /// for that host. Nothing is written yet.
    pub(super) fn accept_hooks_offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.host_hooks.offer.take() else {
            return;
        };
        self.show_hooks(window, cx);
        self.plan_host_hooks(profile, HostHooksChange::SetUp, cx);
    }

    /// "Not for this host": kept in the profile, so that the offer does not
    /// come again. The page "Hooks" still offers the setup.
    pub(super) fn decline_hooks_offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.host_hooks.offer.take() else {
            return;
        };
        cx.notify();
        let Some(mut profile) = self.profiles.iter().find(|known| known.id == id).cloned() else {
            return;
        };
        let host = profile.label();
        profile.hooks_declined = true;
        let response = self.client.send(Request::SaveProfile {
            profile: Box::new(profile),
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match response {
                    Response::ProfileSaved { .. } => {}
                    other => {
                        let reason = match other {
                            Response::Error { message, .. } => message,
                            _ => String::new(),
                        };
                        this.notice = Some(
                            t!("hooks_offer.decline_failed", host = host, reason = reason)
                                .into_owned(),
                        );
                    }
                }
                // The profiles are the core's: the page "SSH" and the
                // window read them again, and with them the hooks.
                this.load_profiles(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the core what a setup or a removal would write on the host of
    /// a profile. The page shows the plan; nothing is written.
    pub(super) fn plan_host_hooks(
        &mut self,
        profile: String,
        change: HostHooksChange,
        cx: &mut Context<Self>,
    ) {
        let state = self.host_hooks.hosts.entry(profile.clone()).or_default();
        state.busy += 1;
        state.plan = None;
        state.outcome = None;
        let response = self.client.send(Request::PlanHostHooks {
            profile: profile.clone(),
            change,
        });
        self.tell_host_hooks(cx);
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                let state = this.host_hooks.hosts.entry(profile.clone()).or_default();
                state.busy = state.busy.saturating_sub(1);
                match response {
                    // Only a plan for the host and the change that were
                    // asked for.
                    Response::HostHooksPlan { plan }
                        if plan.profile == profile && plan.change == change =>
                    {
                        state.plan = Some(*plan);
                    }
                    Response::Error { code, message } => {
                        let reason = crate::refusal::reason(code, &message);
                        state.outcome = Some(HostOutcome::Failed(reason));
                    }
                    _ => state.outcome = Some(HostOutcome::Failed(String::new())),
                }
                this.tell_host_hooks(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The user's yes to the plan with this token, the one the page showed:
    /// the core carries out exactly that plan.
    pub(super) fn apply_host_hooks(
        &mut self,
        profile: String,
        token: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.host_hooks.hosts.entry(profile.clone()).or_default();
        // Only the plan that stands, and only once.
        let Some(plan) = state.plan.take_if(|plan| plan.token == token) else {
            return;
        };
        state.busy += 1;
        let change = plan.change;
        let response = self.client.send(Request::ApplyHostHooks {
            profile: profile.clone(),
            plan: token,
        });
        self.tell_host_hooks(cx);
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let state = this.host_hooks.hosts.entry(profile.clone()).or_default();
                state.busy = state.busy.saturating_sub(1);
                // A setup or a removal was carried out: the next asking
                // to delete this profile leads to the plan again where
                // Mimir's hooks stand (finding HT-L9 of the review of 25
                // December 2026).
                if matches!(response, Response::Done) {
                    this.host_hooks.leave_asked.remove(&profile);
                }
                let state = this.host_hooks.hosts.entry(profile.clone()).or_default();
                state.outcome = Some(match response {
                    Response::Done => HostOutcome::Applied(change),
                    Response::Error { code, message } => {
                        HostOutcome::Failed(crate::refusal::reason(code, &message))
                    }
                    _ => HostOutcome::Failed(String::new()),
                });
                // The switch of the profile changed, and the file: both are
                // read again, never assumed.
                this.load_profiles(window, cx);
                this.ask_host_file(profile, cx);
                this.tell_host_hooks(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The user does not want the plan for this profile.
    pub(super) fn drop_host_plan(&mut self, profile: &str, cx: &mut Context<Self>) {
        if let Some(state) = self.host_hooks.hosts.get_mut(profile) {
            state.plan = None;
        }
        self.tell_host_hooks(cx);
        cx.notify();
    }

    /// The user read what the last setup or removal on a host came to.
    pub(super) fn close_host_outcome(&mut self, profile: &str, cx: &mut Context<Self>) {
        if let Some(state) = self.host_hooks.hosts.get_mut(profile) {
            state.outcome = None;
        }
        self.tell_host_hooks(cx);
        cx.notify();
    }

    /// The sections of the page "Hooks": every host whose switch is on,
    /// where Claude Code was found or that is given the user's SSH agent,
    /// and every host the user asked about,
    /// in the order the core listed them.
    fn host_views(&self) -> Vec<HostView> {
        let mut views: Vec<HostView> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for hooks in &self.host_hooks.listed {
            seen.insert(&hooks.profile);
            let state = self.host_hooks.hosts.get(&hooks.profile);
            let found = state
                .and_then(|state| state.file.as_ref())
                .is_some_and(|file| file.claude_found);
            let asked = state.is_some_and(|state| {
                state.plan.is_some() || state.outcome.is_some() || state.busy > 0
            });
            // And every host on which the core read something of Mimir's,
            // whatever the switch says: it can be removed only where it is
            // shown (finding M2 of the audit of 25 December 2026).
            let stands = self
                .host_hooks
                .checks
                .get(&hooks.profile)
                .is_some_and(|checking| checking.standing.has_mimirs());
            if hooks.switched_on || found || asked || hooks.forwards_agent || stands {
                views.push(self.host_view(hooks.clone()));
            }
        }
        // A host the user asked about that the core has not listed: it was
        // not reached in this run.
        let mut rest: Vec<&String> = self
            .host_hooks
            .hosts
            .iter()
            .filter(|(profile, state)| {
                !seen.contains(profile.as_str())
                    && (state.plan.is_some() || state.outcome.is_some() || state.busy > 0)
            })
            .map(|(profile, _)| profile)
            .collect();
        // And every profile whose switch is on, reached in this run or
        // not: the page says for it that it is not connected.
        for kept in &self.profiles {
            if kept.hooks && !seen.contains(kept.id.as_str()) && !rest.contains(&&kept.id) {
                rest.push(&kept.id);
            }
        }
        rest.sort();
        for profile in rest {
            let kept = self.profiles.iter().find(|known| known.id == *profile);
            let hooks = HostHooks {
                profile: profile.clone(),
                switched_on: kept.is_some_and(|kept| kept.hooks),
                declined: kept.is_some_and(|kept| kept.hooks_declined),
                connected: false,
                active: false,
                forward: HostHooksForward::Off,
                sender: None,
                dropped: 0,
                lines: Default::default(),
                forwards_agent: false,
            };
            views.push(self.host_view(hooks));
        }
        views
    }

    fn host_view(&self, hooks: HostHooks) -> HostView {
        let label = self.profile_label(&hooks.profile);
        let mut view = HostView::new(label, hooks);
        if let Some(state) = self.host_hooks.hosts.get(&view.hooks.profile) {
            view.file = state.file.clone();
            view.plan = state.plan.clone();
            view.busy = state.busy > 0;
            view.outcome = state.outcome.clone();
        }
        view.checking = self.host_hooks.checks.get(&view.hooks.profile).cloned();
        view.bypassing = self.bypassing(Some(&view.hooks.profile));
        if let Some(profile) = self
            .profiles
            .iter()
            .find(|known| known.id == view.hooks.profile)
        {
            view.record = profile.records();
        }
        view
    }

    /// How many agents of the panes on the host of this profile (`None`: on
    /// this machine) said last that they run with permissions bypassed.
    pub(super) fn bypassing(&self, profile: Option<&str>) -> usize {
        let bypass = Some(mimir_proto::PermissionMode::BypassPermissions);
        self.host_hooks
            .pane_checks
            .values()
            .filter(|checks| checks.permission_mode == bypass)
            .filter(|checks| self.pane_profiles.get(&checks.pane).map(String::as_str) == profile)
            .count()
    }

    /// What a profile is called: its name or `user@host`, as the sidebar
    /// says it; the id where the window does not know the profile.
    fn profile_label(&self, profile: &str) -> String {
        self.profiles
            .iter()
            .find(|known| known.id == profile)
            .map(|known| known.label())
            .unwrap_or_else(|| profile.to_owned())
    }

    /// How the hooks of this machine and of each SSH host of the panes
    /// stand, by the name of the host in the sidebar, in its order. A host
    /// the core said nothing about says nothing.
    fn hooks_by_host(&self) -> Vec<(String, HooksTag)> {
        let mut hosts: Vec<(String, HooksTag)> = Vec::new();
        let by_host = self.panes_by_host();
        // This machine first, where it has panes and the core has said.
        if let (Some((host, panes)), Some(tag)) = (by_host.first(), self.local_hooks_tag()) {
            if !panes.is_empty() {
                hosts.push((host.clone(), tag));
            }
        }
        for (host, panes) in by_host.into_iter().skip(1) {
            let tag = panes.iter().find_map(|pane| {
                let profile = self.pane_profiles.get(pane)?;
                self.host_hooks.tag_for(profile)
            });
            if let Some(tag) = tag {
                hosts.push((host, tag));
            }
        }
        hosts
    }

    /// What the agents of each SSH host of the panes are, by the name of
    /// the host in the sidebar, for the hosts whose profile has the hooks
    /// check ("Wenn Mimir fehlt").
    fn agents_by_host(&self) -> BTreeMap<String, mimir_proto::ssh::HostAgents> {
        let mut agents = BTreeMap::new();
        for (host, panes) in self.panes_by_host().into_iter().skip(1) {
            let profile = panes.iter().find_map(|pane| {
                let id = self.pane_profiles.get(pane)?;
                self.profiles.iter().find(|known| &known.id == id)
            });
            if let Some(profile) = profile.filter(|profile| profile.checks_tool_calls()) {
                agents.insert(host, profile.agents);
            }
        }
        agents
    }

    /// The hosts of the panes whose profile has the checking hook decide
    /// nothing but its bar list, by their names in the sidebar; this machine
    /// where its own entry says so and counts.
    fn only_bar_hosts(&self) -> std::collections::BTreeSet<String> {
        let by_host = self.panes_by_host();
        let here = by_host.first().map(|(host, _)| host.clone());
        let here = here.filter(|_| self.ai_state.local_hook.counts);
        by_host
            .into_iter()
            .skip(1)
            .filter(|(_, panes)| {
                panes
                    .iter()
                    .find_map(|pane| {
                        let id = self.pane_profiles.get(pane)?;
                        self.profiles.iter().find(|known| &known.id == id)
                    })
                    .is_some_and(|profile| {
                        profile.checks_tool_calls()
                            && profile.hooks_mode == mimir_proto::ssh::HookMode::OnlyBar
                    })
            })
            .map(|(host, _)| host)
            .chain(here)
            .collect()
    }

    /// How the hooks of this machine stand, once the core has said whether
    /// it serves their socket. This machine has no switch: serving the
    /// socket stands for it. Where Mimir's own settings file and the
    /// user's, read now, hold none of Mimir's hooks, nothing can arrive:
    /// "on, no events" ([`HooksTag::decide`]).
    pub(super) fn local_hooks_tag(&self) -> Option<HooksTag> {
        let serving = self.host_hooks.local?;
        let set_up = if serving {
            crate::hooks_page::local_reporting_set_up(&self.hooks_setup)
        } else {
            None
        };
        Some(HooksTag::decide(serving, serving, set_up))
    }

    /// Hands what the window knows about the hooks of the hosts to the
    /// sidebar, the overview and the page "Hooks".
    pub(super) fn tell_host_hooks(&mut self, cx: &mut Context<Self>) {
        let by_host = self.hooks_by_host();
        let map: BTreeMap<String, HooksTag> = by_host.iter().cloned().collect();
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_host_hooks(map, cx));
        if let Some((page, _)) = &self.overview {
            let checks = self.host_hooks.pane_checks.clone();
            let agents = self.agents_by_host();
            let only_bar = self.only_bar_hosts();
            let entries = self.check_entries_by_host();
            page.update(cx, |page, cx| {
                page.set_host_hooks(by_host, cx);
                page.set_host_agents(agents, cx);
                page.set_only_bar(only_bar, cx);
                page.set_check_entries(entries, cx);
                page.set_checks(checks, cx);
            });
        }
        if self.hooks.is_some() {
            let views = self.host_views();
            if let Some((page, _)) = &self.hooks {
                page.update(cx, |page, cx| page.set_hosts(views, cx));
            }
            // How many agents of this machine run without a question.
            self.tell_bars(cx);
        }
    }

    /// The offer that is shown and its pane: the profile and the first pane
    /// of that profile. For tests.
    pub fn hooks_offer(&self) -> Option<(String, PaneId)> {
        let profile = self.host_hooks.offer.clone()?;
        // Switched on or declined meanwhile, on the page "SSH": gone.
        if !self.may_offer(&profile) {
            return None;
        }
        let pane = self.pane_of_profile(&profile)?;
        Some((profile, pane))
    }

    /// Whether this pane says that the user's SSH settings forward their
    /// agent to its host: the first pane of a host agents run on, until the
    /// user has read it.
    pub fn agent_forward_shown(&self, pane: PaneId) -> bool {
        self.pane_profiles.get(&pane).is_some_and(|profile| {
            self.host_hooks
                .listed_for(profile)
                .is_some_and(|host| host.forwards_agent)
                && !self.host_hooks.forward_read.contains(profile)
                && self.pane_of_profile(profile) == Some(pane)
        })
    }

    /// The user has read that line; it does not come again for this profile.
    pub(super) fn close_agent_forward(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let Some(profile) = self.pane_profiles.get(&pane).cloned() else {
            return;
        };
        let host = crate::ai_page::as_data(&self.profile_label(&profile));
        self.host_hooks.forward_read.insert(profile);
        crate::closing::keep(t!("agent_forward.text", host = host).into_owned(), cx);
        cx.notify();
    }

    /// That line, between the header of the pane and its terminal.
    pub(super) fn agent_forward_line(&self, pane: PaneId) -> Option<Div> {
        if !self.agent_forward_shown(pane) {
            return None;
        }
        let profile = self.pane_profiles.get(&pane)?.clone();
        let host = crate::ai_page::as_data(&self.profile_label(&profile));
        let weak = self.weak.clone();
        let words = t!("agent_forward.text", host = host).into_owned();
        let read = div()
            .id("agent-forward-read")
            .debug_selector(|| "agent-forward-read".into())
            .flex_none()
            .px(theme::m(theme::PAD))
            .border_1()
            .border_color(rgb(theme::LINE))
            .hover(|style| style.bg(rgb(theme::SURFACE_RAISED)))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = crate::triggers::agent_forward_read();
                cx.stop_propagation();
                let _ = weak.update(cx, |this, cx| this.close_agent_forward(pane, cx));
            })
            .child(t!("other_keys.dismiss").into_owned());
        Some(
            div()
                .debug_selector(move || format!("agent-forward-{pane}"))
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme::m(theme::PAD))
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_b_1()
                .border_color(rgb(theme::LINE))
                .bg(rgb(theme::SURFACE_RAISED))
                .text_color(rgb(theme::TEXT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                .child(div().flex_1().min_w_0().child(words))
                .child(read),
        )
    }

    /// What the page "Hooks" shows about the SSH hosts, as the window
    /// would hand it over now. For tests.
    pub fn host_hooks_views(&self) -> Vec<HostView> {
        self.host_views()
    }

    /// The line with the offer in a pane, between its header and its
    /// terminal, if the offer stands for this pane.
    pub(super) fn hooks_offer_line(&self, pane: PaneId) -> Option<Div> {
        let (profile, at) = self.hooks_offer()?;
        if at != pane {
            return None;
        }
        let host = crate::ai_page::as_data(&self.profile_label(&profile));
        let weak = self.weak.clone();
        let button = |name: &'static str, label: String| {
            div()
                .id(name)
                .debug_selector(move || name.into())
                .flex_none()
                .px(theme::m(theme::PAD))
                .border_1()
                .border_color(rgb(theme::LINE))
                .text_color(rgb(theme::TEXT))
                .hover(|style| style.bg(rgb(theme::SURFACE_RAISED)))
                .child(label)
        };
        let set_up = {
            let weak = weak.clone();
            button("hooks-offer-set-up", t!("hooks_offer.set_up").into_owned()).on_mouse_down(
                MouseButton::Left,
                move |_, window, cx| {
                    // The click is the pane's no more.
                    cx.stop_propagation();
                    let _ = weak.update(cx, |this, cx| this.accept_hooks_offer(window, cx));
                },
            )
        };
        let decline = button(
            "hooks-offer-decline",
            t!("hooks_offer.decline").into_owned(),
        )
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            let _ = weak.update(cx, |this, cx| this.decline_hooks_offer(window, cx));
        });
        Some(
            div()
                .debug_selector(move || format!("hooks-offer-{pane}"))
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme::m(theme::PAD))
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_b_1()
                .border_color(rgb(theme::LINE))
                .bg(rgb(theme::SURFACE_RAISED))
                .text_color(rgb(theme::TEXT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(t!("hooks_offer.text", host = host).into_owned()),
                )
                .child(set_up)
                .child(decline),
        )
    }
}

impl HostHooksState {
    /// What the core listed last about the host of a profile, if it did.
    pub(super) fn listed_for(&self, profile: &str) -> Option<&HostHooks> {
        self.listed.iter().find(|host| host.profile == profile)
    }

    /// The tag of the host of a profile, from what the core listed and the
    /// settings file the window read there, if it did; `None` where the
    /// core listed nothing about it.
    pub(super) fn tag_for(&self, profile: &str) -> Option<HooksTag> {
        let listed = self.listed_for(profile)?;
        let file = self
            .hosts
            .get(profile)
            .and_then(|state| state.file.as_ref());
        // Whether Mimir's reporting entries stand on the host is what the
        // core read there, where it did (finding H1 of the audit of
        // 25 December 2026); the file the window read once is the fallback.
        // Where the core answered about the host at all, that is the one
        // source, "not known" included; the window's own file is no
        // fallback for it (finding HT-M1 of the review of that day).
        Some(match self.checks.get(profile) {
            Some(checking) => HooksTag::of_standing(listed, &checking.standing),
            None => HooksTag::of_host(listed, file),
        })
    }

    /// Whether the hooks of this machine reach Mimir, as the core said;
    /// `None` while it has not said.
    pub(super) fn local_hooks(&self) -> Option<bool> {
        self.local
    }
}
