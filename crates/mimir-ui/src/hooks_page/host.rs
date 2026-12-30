//! The hooks of Claude Code on SSH hosts, on the page "Hooks"
//! (docs/SPEC.md, "Hooks über SSH").
//!
//! An SSH host is where agents mostly run, so its sections stand first on
//! the page: one for every profile whose switch is on or on whose host
//! Mimir found Claude Code. A section says in words whether the hooks of
//! that host reach Mimir, whether the socket is forwarded and why not, which
//! program on the host sends the lines, how many lines were dropped, and
//! the settings file on the host with Mimir's entries, on or missing.
//!
//! The page asks nothing itself: its owner asks the core and hands the
//! answers over ([`HooksPage::set_hosts`]); the page tells its owner what
//! the user wants ([`HooksPageEvent`]). Setting up and removing go in two
//! steps: the core makes a plan of exactly what it would write where, the
//! page shows that plan as it is, and only the user's click on "Yes, write
//! exactly this" sends the plan's token back. Everything that came from the
//! host (paths, the member `hooks`) is data and shown as such.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div};
use mimir_proto::{
    CheckState, HookSenderKind, HostChecking, HostFileAfter, HostFileProblem, HostFileReadOnly,
    HostHooks, HostHooksChange, HostHooksForward, HostHooksPlan, HostHooksProblem,
    HostSettingsFile,
};
use rust_i18n::t;

use super::{
    control, marked, prose_row, value_row, HooksPage, HooksPageEvent, Stop, TabStops, COLUMN_GAP,
    EVENT_COLUMN, FAILED_MARK, KEPT_MARK, MATCHER_COLUMN, MISSING_MARK, NAME_COLUMN, ON_MARK,
    ROW_INSET,
};
use crate::ai_page::as_data;
use crate::closing;
use crate::page::{self, Tone};
use crate::theme::{m, INDENT, PAD, PAD_SMALL, ROW_HEIGHT, TEXT, TEXT_FAINT, TEXT_MUTED};

/// What the page shows about the hooks of the host of one SSH profile.
/// Everything in it is what the core said last; what came from the host
/// is data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostView {
    /// What the profile is called: its name, or `user@host`.
    pub label: String,
    pub hooks: HostHooks,
    /// The settings file on the host as it was read last, if it was.
    pub file: Option<HostSettingsFile>,
    /// A plan that waits for the user's yes.
    pub plan: Option<HostHooksPlan>,
    /// The owner waits for the core about this host: a plan, a write or a
    /// reading. The actions do nothing meanwhile.
    pub busy: bool,
    /// What the last setup or removal came to.
    pub outcome: Option<HostOutcome>,
    /// How the checking hook of the host stands, as the core said last;
    /// `None` before it said ("Hooks prüfen (PreToolUse)").
    pub checking: Option<HostChecking>,
    /// The level of the record of the agents on this host, as its profile
    /// says ("Aufzeichnung der Agenten").
    pub record: mimir_proto::RecordLevel,
    /// How many agents of panes on this host said last that they run with
    /// permissions bypassed (`docs/SPEC.md`, "Der Modus des Agenten").
    pub bypassing: usize,
}

impl HostView {
    /// A host as the core listed it, with nothing read or planned yet.
    pub fn new(label: String, hooks: HostHooks) -> Self {
        Self {
            label,
            hooks,
            file: None,
            plan: None,
            busy: false,
            outcome: None,
            checking: None,
            record: mimir_proto::RecordLevel::default(),
            bypassing: 0,
        }
    }

    /// The id of its profile.
    pub fn profile(&self) -> &str {
        &self.hooks.profile
    }
}

/// What a setup or a removal on a host came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostOutcome {
    /// The plan was carried out.
    Applied(HostHooksChange),
    /// The core did not carry it out, or made no plan; its words.
    Failed(String),
}

/// What a control of a host section was, as it was painted: the profile
/// and the token of the plan it showed. A click acts on what was seen,
/// even if the list changed since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ShownHost {
    pub(super) profile: String,
    pub(super) token: Option<String>,
}

/// Whether the hooks of a host reach Mimir, with the mark, and why not.
///
/// Switched on without events, the sentence says why and that Mimir reads
/// the session files of the agents meanwhile; on a host without a sender
/// that stays so, and the sentence says that Mimir installs nothing there.
pub fn host_state_text(hooks: &HostHooks) -> (&'static str, String) {
    host_state_text_for(hooks, None)
}

/// [`host_state_text`] with the settings file of the host as the window
/// read it: where it holds none of Mimir's hooks, no event can arrive, and
/// the sentence says so ([`HooksTag::decide`]).
pub fn host_state_text_for(
    hooks: &HostHooks,
    file: Option<&HostSettingsFile>,
) -> (&'static str, String) {
    host_state_text_of(hooks, HooksTag::of_host(hooks, file))
}

/// [`host_state_text`] for a tag that is decided already.
pub fn host_state_text_of(hooks: &HostHooks, tag: HooksTag) -> (&'static str, String) {
    if hooks.active && tag == HooksTag::OnWithoutEvents {
        let why = t!("hooks.not_set_up_yet").into_owned();
        let said = t!("hooks.host_on_without_events", why = why).into_owned();
        return (MISSING_MARK, said);
    }
    if tag == HooksTag::On {
        return (ON_MARK, t!("hooks.host_on").into_owned());
    }
    if !hooks.switched_on {
        let why = t!("hooks.host_off_switch").into_owned();
        return (MISSING_MARK, t!("hooks.host_off", why = why).into_owned());
    }
    let no_sender = HostHooksForward::Failed {
        problem: HostHooksProblem::NoSender,
    };
    if hooks.connected && hooks.forward == no_sender {
        return (MISSING_MARK, t!("hooks.host_on_no_sender").into_owned());
    }
    let why = if !hooks.connected {
        t!("hooks.host_off_not_connected").into_owned()
    } else {
        match hooks.forward {
            HostHooksForward::Failed { problem } => problem_text(problem),
            HostHooksForward::Off => t!("hooks.host_off_not_forwarded").into_owned(),
            HostHooksForward::Up => t!("hooks.host_off_no_sender").into_owned(),
        }
    };
    let said = t!("hooks.host_on_without_events", why = why).into_owned();
    (MISSING_MARK, said)
}

/// How the checking hook of a host stands, with the mark, in one sentence:
/// on, on but not reaching Mimir (and why, and that Claude Code asks for
/// every checked call meanwhile), or off.
pub fn host_checking_text(checking: &HostChecking) -> (&'static str, String) {
    // Where the core read on the host that it stands otherwise than the
    // switch says, that is what the row says (finding H1 of the audit of
    // 25 December 2026): switched on and no entry there, or switched off
    // and the entry still there, where it runs at every call.
    if let Some(said) = super::standing::checking_override(checking) {
        return said;
    }
    // Switched on and reachable, but the host has no checking entry:
    // nothing checks there (finding S4).
    if let Some(said) = super::check_entry::not_set_up_text(checking) {
        return said;
    }
    match checking.state {
        CheckState::On => (ON_MARK, t!("hooks.host_checking_on").into_owned()),
        CheckState::Off => (MISSING_MARK, t!("hooks.host_checking_off").into_owned()),
        CheckState::Unreachable
            if checking.connected
                && checking.problem == Some(HostHooksProblem::DeadlineRefused) =>
        {
            // Every checked call asks, on every host: not what "Without
            // Mimir" says.
            let why = problem_text(HostHooksProblem::DeadlineRefused);
            (
                FAILED_MARK,
                t!("hooks.host_checking_deadline_refused", why = why).into_owned(),
            )
        }
        CheckState::Unreachable => {
            let why = if !checking.connected {
                t!("hooks.host_off_not_connected").into_owned()
            } else if let Some(problem) = checking.problem {
                problem_text(problem)
            } else if checking.checker.is_none() {
                t!("hooks.host_checking_no_checker").into_owned()
            } else {
                t!("hooks.host_off_not_forwarded").into_owned()
            };
            (
                FAILED_MARK,
                t!("hooks.host_checking_unreachable", why = why).into_owned(),
            )
        }
    }
}

/// What the agents of a host are and what the checking hook does for them
/// while Mimir cannot be reached ("Wenn Mimir fehlt").
pub fn agents_text(agents: mimir_proto::ssh::HostAgents) -> String {
    match agents {
        mimir_proto::ssh::HostAgents::Personal => {
            t!("hooks.agents_personal", directory = own_directory()).into_owned()
        }
        mimir_proto::ssh::HostAgents::Autonomous => {
            t!("hooks.agents_autonomous", directory = own_directory()).into_owned()
        }
    }
}

/// What the checking hook of a host does ("Was der prüfende Hook auf einem
/// Host tut").
pub fn mode_text(mode: mimir_proto::ssh::HookMode) -> String {
    match mode {
        mimir_proto::ssh::HookMode::AskAtDangers => t!("hooks.mode_ask").into_owned(),
        mimir_proto::ssh::HookMode::OnlyBar => t!("hooks.mode_only_bar").into_owned(),
    }
}

/// What is to be said where the hook only bars and agents run with
/// permissions bypassed: then nobody decides about what the list does not
/// name. Said by what the agents say of themselves, so its absence proves
/// nothing, and the sentence says that.
pub(super) fn bypass_block(mode: mimir_proto::ssh::HookMode, agents: usize) -> Option<Div> {
    let met = mode == mimir_proto::ssh::HookMode::OnlyBar && agents > 0;
    met.then(|| {
        marked(
            FAILED_MARK,
            t!("hooks.mode_meets_bypass", count = agents).into_owned(),
        )
        .max_w(m(super::PROSE_WIDTH))
        .text_color(rgb(TEXT))
    })
}

/// The short word for what the agents of a host are, for the tag of the
/// overview.
pub fn agents_word(agents: mimir_proto::ssh::HostAgents) -> String {
    match agents {
        mimir_proto::ssh::HostAgents::Personal => t!("hooks.agents_personal_word").into_owned(),
        mimir_proto::ssh::HostAgents::Autonomous => t!("hooks.agents_autonomous_word").into_owned(),
    }
}

/// What the sidebar and the overview say about the hooks of a host, as a
/// quiet tag at its heading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HooksTag {
    /// Events of the host reach Mimir.
    On,
    /// The switch of the profile is on, but no events reach Mimir; the
    /// page "Hooks" says why.
    OnWithoutEvents,
    /// The switch of the profile is off.
    Off,
    /// The switch is on and the core could not say what the host has: its
    /// settings file was not read in this run, or cannot be read (finding
    /// HT-M1 of the review of 25 December 2026). Never "on".
    NotKnown,
}

impl HooksTag {
    /// The one place that decides how hooks stand (docs/SPEC.md, "Hooks
    /// über SSH"), for a host and for this machine alike: `switched_on`
    /// (this machine: the core serves the socket), `active` (the way for
    /// events stands) and, where the window read a settings file, whether
    /// any of Mimir's reporting hooks is set up in it. "On" means events
    /// arrive: with a read file that holds none of Mimir's hooks nothing
    /// can arrive, so that is "on, no events". A switched-on host never
    /// says "off".
    pub fn decide(switched_on: bool, active: bool, set_up: Option<bool>) -> Self {
        if !switched_on {
            Self::Off
        } else if active && set_up != Some(false) {
            Self::On
        } else {
            Self::OnWithoutEvents
        }
    }

    /// The tag of a host as the core listed it, with nothing known of its
    /// settings file.
    pub fn of(hooks: &HostHooks) -> Self {
        Self::of_host(hooks, None)
    }

    /// The tag of a host as the core listed it, with its settings file as
    /// the window read it last, if it did.
    pub fn of_host(hooks: &HostHooks, file: Option<&HostSettingsFile>) -> Self {
        Self::decide(
            hooks.switched_on,
            hooks.active,
            file.and_then(reporting_set_up),
        )
    }

    /// The tag of a host the core answered about ([`HostStanding`]): the
    /// one source of what the host has. The file the window read is not
    /// asked. "On" needs a file that was read and holds Mimir's reporting
    /// entries; with the switch on and nothing read it is "not known".
    pub fn of_standing(hooks: &HostHooks, standing: &mimir_proto::HostStanding) -> Self {
        if !hooks.switched_on {
            return Self::Off;
        }
        match standing.read {
            mimir_proto::HostFileRead::Read => Self::decide(
                true,
                hooks.active,
                Some(
                    standing.reporting_on > 0
                        && standing.reporting == mimir_proto::PartStanding::AsWanted,
                ),
            ),
            _ => Self::NotKnown,
        }
    }

    /// The short words of the tag.
    pub fn text(self) -> String {
        match self {
            Self::On => t!("hooks.host_tag_on").into_owned(),
            Self::OnWithoutEvents => t!("hooks.host_tag_no_events").into_owned(),
            Self::Off => t!("hooks.host_tag_off").into_owned(),
            Self::NotKnown => t!("hooks.host_tag_not_known").into_owned(),
        }
    }
}

/// The short words of a host's hooks, as the sidebar and the overview
/// show them.
pub fn host_tag_text(hooks: &HostHooks) -> String {
    HooksTag::of(hooks).text()
}

/// Whether Mimir's entries are set up in a settings file on a host, as it
/// was read: `Some(false)` where Mimir offers entries there and none of
/// them is on; `None` where it offers none and so cannot tell.
pub fn reporting_set_up(file: &HostSettingsFile) -> Option<bool> {
    if file.entries.is_empty() {
        return None;
    }
    Some(file.entries.iter().any(|entry| entry.on))
}

/// Whether the socket is forwarded, in words.
pub fn forward_text(forward: HostHooksForward) -> String {
    match forward {
        HostHooksForward::Off => t!("hooks.host_forward_off").into_owned(),
        HostHooksForward::Up => t!("hooks.host_forward_up").into_owned(),
        HostHooksForward::Failed { problem } => {
            let problem = problem_text(problem);
            t!("hooks.host_forward_failed", problem = problem).into_owned()
        }
    }
}

/// Why the hooks of a host do not reach Mimir, in words.
pub fn problem_text(problem: HostHooksProblem) -> String {
    let key = match problem {
        HostHooksProblem::NoHookServer => "hooks.host_problem_no_hook_server",
        HostHooksProblem::NoSender => "hooks.host_problem_no_sender",
        HostHooksProblem::DirectoryUnsafe => "hooks.host_problem_directory_unsafe",
        HostHooksProblem::PathUnusable => "hooks.host_problem_path_unusable",
        HostHooksProblem::ForwardRefused => "hooks.host_problem_forward_refused",
        HostHooksProblem::NotConnected => "hooks.host_problem_not_connected",
        HostHooksProblem::HostFailed => "hooks.host_problem_host_failed",
        HostHooksProblem::SocketGone => "hooks.host_problem_socket_gone",
        HostHooksProblem::SocketReplaced => "hooks.host_problem_socket_replaced",
        HostHooksProblem::DeadlineRefused => "hooks.host_problem_deadline_refused",
    };
    t!(key, directory = own_directory()).into_owned()
}

/// Mimir's directory on a host, for the texts that name it.
fn own_directory() -> String {
    mimir_core::remote_hooks::remote_directory()
}

/// Which program on the host sends the lines, in words.
pub fn sender_text(sender: Option<HookSenderKind>) -> String {
    match sender {
        Some(HookSenderKind::Perl) => "perl".to_owned(),
        Some(HookSenderKind::Python3) => "python3".to_owned(),
        None => t!("hooks.host_sender_unknown").into_owned(),
    }
}

/// How the settings file on a host stands, in words, with its mark.
pub fn host_file_text(file: &HostSettingsFile) -> (&'static str, String) {
    let (mark, text) = match (file.exists, file.problem) {
        (false, _) => (MISSING_MARK, t!("hooks.state_missing").into_owned()),
        (true, None) => (ON_MARK, t!("hooks.state_valid").into_owned()),
        (true, Some(problem)) => {
            let key = match problem {
                HostFileProblem::TooLarge => "hooks.invalid_too_large",
                HostFileProblem::NotJson => "hooks.host_invalid_not_json",
                HostFileProblem::NotObject => "hooks.invalid_not_object",
                HostFileProblem::NotRegularFile => "hooks.invalid_not_file",
                HostFileProblem::Unreadable => "hooks.host_invalid_unreadable",
            };
            (FAILED_MARK, t!(key).into_owned())
        }
    };
    match file.read_only {
        // Where `~/.claude` is a link the core does not look at the file and
        // hands on neither a problem nor hooks: nothing says it is valid.
        Some(HostFileReadOnly::Link)
            if file.exists && file.problem.is_none() && file.hooks.is_none() =>
        {
            (MISSING_MARK, t!("hooks.state_link").into_owned())
        }
        Some(HostFileReadOnly::Link) => {
            (MISSING_MARK, format!("{text}; {}", t!("hooks.state_link")))
        }
        Some(HostFileReadOnly::Foreign) => (
            MISSING_MARK,
            format!("{text}; {}", t!("hooks.state_foreign")),
        ),
        Some(HostFileReadOnly::OpenToOthers(place)) => (
            MISSING_MARK,
            format!("{text}; {}", crate::open_place::state(place, true)),
        ),
        None => (mark, text),
    }
}

/// Whether Mimir writes the settings file on a host at all.
fn writable(file: &HostSettingsFile) -> bool {
    file.problem.is_none() && file.read_only.is_none()
}

/// What a write does to the settings file, in words.
pub fn file_after_text(after: HostFileAfter) -> String {
    let key = match after {
        HostFileAfter::Written => "hooks.host_after_written",
        HostFileAfter::Restored => "hooks.host_after_restored",
        HostFileAfter::Removed => "hooks.host_after_removed",
        HostFileAfter::Unchanged => "hooks.host_after_unchanged",
    };
    t!(key).into_owned()
}

/// What the last setup or removal came to, in words.
pub fn host_outcome_text(outcome: &HostOutcome) -> String {
    match outcome {
        HostOutcome::Applied(HostHooksChange::SetUp) => t!("hooks.host_done_set_up").into_owned(),
        HostOutcome::Applied(HostHooksChange::Remove) => t!("hooks.host_done_removed").into_owned(),
        HostOutcome::Failed(reason) => {
            let reason = as_data(reason);
            t!("hooks.host_failed", reason = reason).into_owned()
        }
    }
}

/// What a plan does with the directory of the socket on the host, in
/// words. A removal takes this device's socket out and the directory only
/// if nothing else is in it: another device's socket keeps it, and the
/// plan does not say otherwise.
pub fn plan_socket_text(plan: &HostHooksPlan) -> String {
    let directory = as_data(&plan.socket_directory);
    match plan.change {
        HostHooksChange::SetUp => directory,
        HostHooksChange::Remove => {
            t!("hooks.host_plan_socket_remove", directory = directory).into_owned()
        }
    }
}

/// The member `hooks` of a plan as lines to show: indented where it is
/// JSON, as it came where it is not, every line as data.
pub(super) fn json_lines(text: &str) -> Vec<String> {
    let pretty = serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|value| serde_json::to_string_pretty(&value).ok())
        .unwrap_or_else(|| text.to_owned());
    pretty.lines().map(as_data).collect()
}

impl HooksPage {
    /// Replaces what the page shows about the SSH hosts. The owner hands
    /// over what the core said; the page keeps nothing of its own about
    /// them.
    pub fn set_hosts(&mut self, hosts: Vec<HostView>, cx: &mut Context<Self>) {
        if self.hosts != hosts {
            self.hosts = hosts;
            cx.notify();
        }
    }

    /// What the page shows about the SSH hosts.
    pub fn hosts(&self) -> &[HostView] {
        &self.hosts
    }

    /// A control of a host section was used: the owner is asked for what
    /// it stands for, for the host that was painted there.
    pub(super) fn host_pressed(&mut self, stop: Stop, cx: &mut Context<Self>) {
        let index = match stop {
            Stop::HostSetUp(index)
            | Stop::HostRemove(index)
            | Stop::HostRead(index)
            | Stop::HostConfirm(index)
            | Stop::HostCancel(index) => index,
            _ => return,
        };
        let Some(shown) = self.shown_hosts.get(index).cloned() else {
            return;
        };
        let busy = self
            .hosts
            .iter()
            .find(|host| host.profile() == shown.profile)
            .is_none_or(|host| host.busy);
        // While the core is asked, a second click sends nothing; Cancel
        // only forgets a plan and may always be used.
        if busy && !matches!(stop, Stop::HostCancel(_)) {
            return;
        }
        let profile = shown.profile;
        let event = match stop {
            Stop::HostSetUp(_) => HooksPageEvent::HostPlanRequested {
                profile,
                change: HostHooksChange::SetUp,
            },
            Stop::HostRemove(_) => HooksPageEvent::HostPlanRequested {
                profile,
                change: HostHooksChange::Remove,
            },
            Stop::HostRead(_) => HooksPageEvent::HostReadRequested { profile },
            Stop::HostConfirm(_) => {
                // Only the plan that was painted: no token, no yes.
                let Some(plan) = shown.token else {
                    return;
                };
                HooksPageEvent::HostApplyRequested { profile, plan }
            }
            _ => HooksPageEvent::HostPlanDropped { profile },
        };
        cx.emit(event);
    }

    /// The sections of the SSH hosts, in the order the owner gave them,
    /// under a heading of their own; then the bar lists, and the heading of
    /// this machine.
    pub(super) fn host_blocks(
        &mut self,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        self.shown_hosts = self
            .hosts
            .iter()
            .map(|host| ShownHost {
                profile: host.profile().to_owned(),
                token: host.plan.as_ref().map(|plan| plan.token.clone()),
            })
            .collect();
        if self.hosts.is_empty() && !self.bars.known() {
            return;
        }
        let hosts = self.hosts.clone();
        for (index, host) in hosts.iter().enumerate() {
            self.host_section(index, host, stops, blocks, cx);
        }
        // The lists the hooks of hosts and of this machine go by.
        self.bar_blocks(stops, blocks, cx);
        let title = t!("hooks.this_machine_title").into_owned();
        stops.section(blocks, title, "hooks-this-machine".to_owned());
    }

    fn host_section(
        &self,
        index: usize,
        host: &HostView,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let name = move |part: &str| format!("hooks-host-{index}-{part}");
        let label = as_data(&host.label);
        let title = t!("hooks.host_title", host = label).into_owned();
        stops.section(blocks, title, name("section"));
        let hooks = &host.hooks;
        // Where the core answered about the host, what it read there is
        // the one source of this row; the file the window read once is
        // asked only where the core said nothing at all (finding HT-M1).
        let standing = host.checking.as_ref().map(|checking| &checking.standing);
        let (mark, state) = standing
            .and_then(|standing| super::standing::reporting_override(standing, hooks.switched_on))
            .unwrap_or_else(|| match standing {
                Some(standing) => host_state_text_of(hooks, HooksTag::of_standing(hooks, standing)),
                None => host_state_text_for(hooks, host.file.as_ref()),
            });
        let selector = name("state");
        stops.push(
            blocks,
            false,
            value_row(
                t!("hooks.host_hooks").into_owned(),
                marked(mark, state).debug_selector(move || selector),
            ),
        );
        let switch = match (hooks.switched_on, hooks.declined) {
            (true, _) => t!("hooks.host_switch_on").into_owned(),
            (false, false) => t!("hooks.host_switch_off").into_owned(),
            (false, true) => t!("hooks.host_switch_declined").into_owned(),
        };
        let connection = if hooks.connected {
            t!("hooks.host_connected").into_owned()
        } else {
            t!("hooks.host_not_connected").into_owned()
        };
        let rows = [
            ("switch", t!("hooks.host_profile").into_owned(), switch),
            (
                "connection",
                t!("hooks.host_connection").into_owned(),
                connection,
            ),
            (
                "forward",
                t!("hooks.host_forward").into_owned(),
                forward_text(hooks.forward),
            ),
            (
                "sender",
                t!("hooks.host_sender").into_owned(),
                sender_text(hooks.sender),
            ),
            (
                "dropped",
                t!("hooks.host_dropped").into_owned(),
                t!("hooks.host_dropped_count", count = hooks.dropped).into_owned(),
            ),
        ];
        for (part, title, value) in rows {
            let selector = name(part);
            stops.push(
                blocks,
                false,
                value_row(title, div().child(value).debug_selector(move || selector)),
            );
        }
        // A host whose lines name no session reports without the ids of
        // its calls: said here, and only then (finding AI-1).
        if let Some((mark, text)) = super::line_ids::without_ids_text(hooks) {
            let selector = name("ids");
            stops.push(
                blocks,
                false,
                value_row(
                    super::line_ids::ids_title(),
                    marked(mark, text).debug_selector(move || selector),
                ),
            );
        }
        if hooks.forwards_agent {
            let selector = name("agent-forward");
            let text = t!("hooks.host_agent_forward").into_owned();
            stops.push(
                blocks,
                false,
                value_row(
                    t!("hooks.host_agent").into_owned(),
                    marked(MISSING_MARK, text).debug_selector(move || selector),
                ),
            );
        }
        if let Some(checking) = &host.checking {
            let (mark, state) = host_checking_text(checking);
            let selector = name("checking");
            stops.push(
                blocks,
                false,
                value_row(
                    t!("hooks.checking").into_owned(),
                    marked(mark, state).debug_selector(move || selector),
                ),
            );
            // What stands on the host against what the profile says: the
            // rows below are the profile's wish until this row says that
            // the host has it (finding S4).
            let (mark, state) = super::check_entry::entry_text(checking.entry);
            let selector = name("entry");
            stops.push(
                blocks,
                false,
                value_row(
                    t!("hooks.entry").into_owned(),
                    marked(mark, state).debug_selector(move || selector),
                ),
            );
        }
        let decides = host
            .checking
            .as_ref()
            .filter(|checking| super::check_entry::has_a_say(checking));
        if let Some(checking) = decides {
            // What the hook does at all.
            let selector = name("mode");
            let mode = super::check_entry::as_wish(checking.entry, mode_text(checking.mode));
            stops.push(
                blocks,
                false,
                value_row(
                    t!("hooks.mode").into_owned(),
                    div().child(mode).debug_selector(move || selector),
                ),
            );
            if let Some(warning) = bypass_block(checking.mode, host.bypassing) {
                let selector = name("bypass");
                stops.push(blocks, false, warning.debug_selector(move || selector));
            }
            // What the hook does while Mimir cannot be reached.
            let selector = name("agents");
            stops.push(
                blocks,
                false,
                value_row(
                    t!("hooks.agents").into_owned(),
                    div()
                        .child(super::check_entry::as_wish(
                            checking.entry,
                            super::check_entry::agents_text_in(checking.agents, checking.mode),
                        ))
                        .debug_selector(move || selector),
                ),
            );
        }
        // What the core read on the host, part by part against the
        // profile: the rows above say what the profile wants, these say
        // what the host has (finding H1 of the audit of 25 December 2026).
        self.standing_blocks(index, host, stops, blocks);
        // Report, check and record in one place, with the choice of the
        // level of the record and the way to it.
        self.three_switches_row(index, host, stops, blocks);
        self.record_blocks(Some(index), host.record, stops, blocks, cx);
        self.host_file_blocks(index, host, stops, blocks);
        // The whole member `hooks` of the file there, as data.
        self.member_blocks(index, host, stops, blocks);
        self.host_action_blocks(index, host, stops, blocks, cx);
        if let Some(plan) = &host.plan {
            let block = self.plan_block(index, host, plan, stops, cx);
            stops.push(blocks, false, block);
        }
        if host.busy {
            let selector = name("busy");
            stops.push(
                blocks,
                false,
                marked(KEPT_MARK, t!("hooks.host_busy").into_owned())
                    .mt(m(PAD_SMALL))
                    .debug_selector(move || selector),
            );
        }
        if let Some(outcome) = &host.outcome {
            let mark = match outcome {
                HostOutcome::Applied(_) => ON_MARK,
                HostOutcome::Failed(_) => FAILED_MARK,
            };
            let selector = name("note");
            let profile = host.hooks.profile.clone();
            let close = closing::control(
                name("note-close"),
                cx.listener(move |this, _, _, cx| this.close_host_outcome(&profile, cx)),
            );
            stops.push(
                blocks,
                false,
                closing::row(marked(mark, host_outcome_text(outcome)), close)
                    .mt(m(PAD_SMALL))
                    .text_color(rgb(TEXT))
                    .debug_selector(move || selector),
            );
        }
    }

    /// The settings file on the host: where it is, how it stands, whether
    /// Claude Code is there, and Mimir's entries, on or missing.
    fn host_file_blocks(
        &self,
        index: usize,
        host: &HostView,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
    ) {
        let name = move |part: &str| format!("hooks-host-{index}-{part}");
        let Some(file) = &host.file else {
            let selector = name("file-unread");
            stops.push(
                blocks,
                false,
                value_row(
                    t!("hooks.path").into_owned(),
                    div()
                        .text_color(rgb(TEXT_FAINT))
                        .child(t!("hooks.host_file_unread").into_owned())
                        .debug_selector(move || selector),
                ),
            );
            return;
        };
        let selector = name("file");
        stops.push(
            blocks,
            false,
            value_row(
                t!("hooks.path").into_owned(),
                div()
                    .child(as_data(&file.path))
                    .debug_selector(move || selector),
            ),
        );
        let (mark, state) = host_file_text(file);
        let selector = name("file-state");
        stops.push(
            blocks,
            false,
            value_row(
                t!("hooks.state").into_owned(),
                marked(mark, state).debug_selector(move || selector),
            ),
        );
        let claude = if file.claude_found {
            t!("hooks.host_claude_found").into_owned()
        } else {
            t!("hooks.host_claude_missing").into_owned()
        };
        let selector = name("claude");
        stops.push(
            blocks,
            false,
            value_row(
                t!("hooks.host_claude").into_owned(),
                div().child(claude).debug_selector(move || selector),
            ),
        );
        let on = file.entries.iter().filter(|entry| entry.on).count();
        let head = if file.entries.is_empty() {
            t!("hooks.host_no_entries").into_owned()
        } else {
            let all = file.entries.len();
            t!("hooks.summary", on = on, all = all).into_owned()
        };
        let selector = name("summary");
        stops.push(
            blocks,
            false,
            value_row(
                t!("hooks.recommended").into_owned(),
                div().child(head).debug_selector(move || selector),
            )
            .mt(m(PAD)),
        );
        // The matchers stand whole: their column is as wide as the longest
        // of them (a cell is half of an indent), and where the page is too
        // narrow even for that, a matcher wraps rather than being cut.
        let longest = file
            .entries
            .iter()
            .filter_map(|entry| entry.matcher.as_deref())
            .map(|matcher| as_data(matcher).chars().count())
            .max()
            .unwrap_or(0);
        let matcher_column = MATCHER_COLUMN.max(INDENT * 0.5 * (longest as f32 + 1.));
        for (place, entry) in file.entries.iter().enumerate() {
            let (mark, word, colour) = if entry.on {
                (ON_MARK, t!("hooks.on").into_owned(), TEXT)
            } else {
                (MISSING_MARK, t!("hooks.missing").into_owned(), TEXT_MUTED)
            };
            let selector = name(&format!("entry-{place}"));
            let matcher_selector = name(&format!("entry-{place}-matcher"));
            let word_selector = name(&format!("entry-{place}-word"));
            stops.push(
                blocks,
                false,
                // In a narrow page the matcher and the word go into the
                // next line under the event rather than past the edge.
                div()
                    .min_h(m(ROW_HEIGHT))
                    .flex()
                    .items_start()
                    .gap(m(COLUMN_GAP))
                    .text_color(rgb(colour))
                    .child(page::cell(NAME_COLUMN))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(m(COLUMN_GAP))
                            .child(div().h(m(ROW_HEIGHT)).w(m(INDENT)).flex_none().child(mark))
                            .child(
                                page::cell(EVENT_COLUMN)
                                    .h(m(ROW_HEIGHT))
                                    .truncate()
                                    .child(as_data(&entry.event)),
                            )
                            .child(
                                div()
                                    .w(m(matcher_column))
                                    .max_w_full()
                                    .flex_none()
                                    .py(m(ROW_INSET))
                                    .child(
                                        entry.matcher.as_deref().map(as_data).unwrap_or_default(),
                                    )
                                    .debug_selector(move || matcher_selector),
                            )
                            .child(
                                div()
                                    .h(m(ROW_HEIGHT))
                                    .flex_none()
                                    .child(word)
                                    .debug_selector(move || word_selector),
                            ),
                    )
                    .debug_selector(move || selector),
            );
        }
        if !writable(file) {
            let selector = name("read-only");
            stops.push(
                blocks,
                false,
                prose_row(t!("hooks.not_written_here").into_owned())
                    .debug_selector(move || selector),
            );
        }
    }

    /// Set up, Remove and Read again, where they can be used. Without a
    /// connection there is nothing to read or write on the host.
    fn host_action_blocks(
        &self,
        index: usize,
        host: &HostView,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let name = move |part: &str| format!("hooks-host-{index}-{part}");
        if !host.hooks.connected {
            let selector = name("connect-first");
            stops.push(
                blocks,
                false,
                prose_row(t!("hooks.host_connect_first").into_owned())
                    .debug_selector(move || selector),
            );
            return;
        }
        let file = host.file.as_ref();
        let can_write = file.is_none_or(writable);
        // Mimir offers its entries only where the host can send them.
        let offered = file.is_none_or(|file| !file.entries.is_empty());
        let all_on = file.is_some_and(|file| file.entries.iter().all(|entry| entry.on));
        let any_on = file.is_some_and(|file| file.entries.iter().any(|entry| entry.on));
        // Whether the core read anything of Mimir's on the host: then it
        // can be removed, whatever the switch says and whether or not the
        // host could send (finding M2 of the audit of 25 December 2026).
        let stands = host
            .checking
            .as_ref()
            .is_some_and(|checking| checking.standing.has_mimirs());
        let differs = host
            .checking
            .as_ref()
            .is_some_and(|checking| checking.standing.differs());
        let mut row = div().mt(m(PAD_SMALL)).flex().flex_wrap().gap(m(PAD));
        if can_write && offered && host.plan.is_none() {
            let missing = !(all_on && host.hooks.switched_on) || differs;
            row = row.child(control(
                stops,
                Stop::HostSetUp(index),
                name("set-up"),
                t!("hooks.host_set_up").into_owned(),
                if missing { Tone::Primary } else { Tone::Plain },
                cx,
            ));
        }
        if can_write
            && host.plan.is_none()
            && (stands || (offered && (any_on || host.hooks.switched_on)))
        {
            row = row.child(control(
                stops,
                Stop::HostRemove(index),
                name("remove"),
                t!("hooks.host_remove").into_owned(),
                Tone::Plain,
                cx,
            ));
        }
        row = row.child(control(
            stops,
            Stop::HostRead(index),
            name("read"),
            t!("hooks.host_read").into_owned(),
            Tone::Plain,
            cx,
        ));
        stops.push(blocks, false, row);
        if file.is_some() && !offered {
            let selector = name("no-sender");
            stops.push(
                blocks,
                false,
                prose_row(t!("hooks.host_no_sender_offer").into_owned())
                    .debug_selector(move || selector),
            );
        }
    }

    /// The plan, exactly as the core made it, and the two answers. Nothing
    /// is written before the first of them is used.
    fn plan_block(
        &self,
        index: usize,
        host: &HostView,
        plan: &HostHooksPlan,
        stops: &mut TabStops,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = move |part: &str| format!("hooks-host-{index}-{part}");
        let label = as_data(&host.label);
        let title = match plan.change {
            HostHooksChange::SetUp => t!("hooks.host_plan_set_up", host = label),
            HostHooksChange::Remove => t!("hooks.host_plan_remove", host = label),
        };
        let json = |text: &Option<String>, part: &str| {
            let selector = name(part);
            let lines = match text {
                Some(text) => json_lines(text),
                None => vec![t!("hooks.host_plan_none").into_owned()],
            };
            div()
                .debug_selector(move || selector)
                .flex()
                .flex_col()
                .children(lines.into_iter().map(|line| div().child(line)))
        };
        let confirm = control(
            stops,
            Stop::HostConfirm(index),
            name("confirm"),
            t!("hooks.host_plan_confirm").into_owned(),
            Tone::Primary,
            cx,
        );
        let cancel = control(
            stops,
            Stop::HostCancel(index),
            name("cancel"),
            t!("hooks.host_plan_cancel").into_owned(),
            Tone::Plain,
            cx,
        );
        let selector = name("plan");
        div()
            .debug_selector(move || selector)
            .my(m(PAD_SMALL))
            .ml(m(COLUMN_GAP))
            .pl(m(PAD))
            .border_l_1()
            .border_color(rgb(TEXT_FAINT))
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(div().text_color(rgb(TEXT)).child(title.into_owned()))
            .child(value_row(
                t!("hooks.path").into_owned(),
                div().child(as_data(&plan.path)).debug_selector({
                    let selector = name("plan-path");
                    move || selector
                }),
            ))
            .child(value_row(
                t!("hooks.host_plan_socket").into_owned(),
                div().child(plan_socket_text(plan)).debug_selector({
                    let selector = name("plan-socket");
                    move || selector
                }),
            ))
            .child(value_row(
                t!("hooks.host_plan_file").into_owned(),
                div()
                    .child(file_after_text(plan.file_after))
                    .debug_selector({
                        let selector = name("plan-after");
                        move || selector
                    }),
            ))
            .child(value_row(
                t!("hooks.host_plan_before").into_owned(),
                json(&plan.hooks_before, "plan-before"),
            ))
            .child(value_row(
                t!("hooks.host_plan_after").into_owned(),
                json(&plan.hooks_after, "plan-hooks-after"),
            ))
            // The checking hook and its rules for permissions, where the
            // plan touches them: said in words, then shown as they are.
            .when(plan.checking, |block| {
                block.child(value_row(
                    t!("hooks.checking").into_owned(),
                    div()
                        .child(t!("hooks.host_plan_checking").into_owned())
                        .debug_selector({
                            let selector = name("plan-checking");
                            move || selector
                        }),
                ))
            })
            // How the hook this plan writes decides, and that the bar list
            // is written with it: in words, not only in the JSON above.
            .when_some(super::check_entry::plan_mode_text(plan), |block, mode| {
                block.child(value_row(
                    t!("hooks.host_plan_mode").into_owned(),
                    div().child(mode).debug_selector({
                        let selector = name("plan-mode");
                        move || selector
                    }),
                ))
            })
            .when(
                plan.permissions_before.is_some() || plan.permissions_after.is_some(),
                |block| {
                    block
                        .child(value_row(
                            t!("hooks.host_plan_permissions_before").into_owned(),
                            json(&plan.permissions_before, "plan-permissions-before"),
                        ))
                        .child(value_row(
                            t!("hooks.host_plan_permissions_after").into_owned(),
                            json(&plan.permissions_after, "plan-permissions-after"),
                        ))
                },
            )
            // Which rules stay although they equal Mimir's, and for a
            // removal everything of Mimir's on the host with what goes and
            // what stays, and why (findings M1 and M2).
            .children(super::standing::plan_rows(index, plan))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(m(PAD))
                    .child(confirm)
                    .child(cancel),
            )
    }
}
