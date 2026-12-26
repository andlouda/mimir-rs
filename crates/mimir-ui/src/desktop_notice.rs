//! A notice on the desktop when an agent waits or is done and its pane is
//! not in front (docs/SPEC.md, "Agentenmanagement", "Übersicht"), and when
//! an AI client asks the user something while the window is not the active
//! one (docs/SPEC.md, "Rückbestätigung"; [`question_notice`]).
//!
//! # What a notice says
//!
//! Only metadata, never anything from a pane or from a session: which
//! agent, that it waits or is done, the host of its pane (or "this
//! machine"), and the number of the pane as the sidebar shows it. Not the
//! directory, because the names of projects would stand on a locked
//! screen; not the title of the pane, because programs set it and it is
//! terminal content; nothing an agent said. [`notice_for`] is the one place
//! a notice is made, and it is handed nothing else.
//!
//! # When there is one
//!
//! [`notices`] decides, from what the core said about the agents last time
//! and what it says now:
//!
//! - A notice when the agent of a pane changes into "waits" or into "is
//!   done". An agent that is new and waits counts; one that is new and done
//!   does not: it did nothing while Mimir looked.
//! - None for the first answer of a run. The lamp in the sidebar says who
//!   waits; a burst of notices at every start says nothing new.
//! - None for an isolated pane: nothing of it leaves Mimir.
//! - None for the pane in front: the active pane, while the window is the
//!   active one, the pane is not minimised and no page covers the panes.
//!   The user sees it already.
//! - One per pane and change. Nothing is repeated while the state stays.
//!
//! A change is not a notice yet. [`pace::Pace`] decides when it is told:
//! "is done" only once it has held for one more answer of the core, and one
//! pane at most one notice of the same state in
//! [`pace::SAME_NOTICE_EVERY`], also when the state went away and came
//! back. The owner hands every answer first to [`notices`] and then to
//! [`pace::Pace::round`], and shows what that returns.
//!
//! # Where it goes
//!
//! [`SystemNotifier`] hands a notice to the desktop's notification service
//! over the session bus, on a thread of its own, so that a service that is
//! slow or hangs never holds up the window. A notice that cannot be shown
//! is dropped without a word: the window shows everything a notice would
//! say. Tests and the test interface never get this notifier; the window
//! starts with [`SilentNotifier`] and only the program sets the real one.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, SyncSender};

use mimir_proto::{AgentKind, AgentState, PaneAgent, PaneId};
use rust_i18n::t;

pub mod pace;

/// How many notices may wait for a service that is slow. Beyond that a
/// notice is dropped: a service that hangs must not make Mimir keep an
/// ever longer queue, and the window says it all anyway.
const QUEUE: usize = 16;

/// A notice as the desktop shows it: a line that stands out, and one under
/// it. Plain text, built from metadata alone ([`notice_for`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopNotice {
    pub summary: String,
    pub body: String,
}

/// Whoever shows notices on the desktop.
pub trait DesktopNotifier {
    fn show(&self, notice: &DesktopNotice);
}

/// Shows nothing. What the window has until the program gives it the real
/// notifier, and all a test ever has.
pub struct SilentNotifier;

impl DesktopNotifier for SilentNotifier {
    fn show(&self, _notice: &DesktopNotice) {}
}

/// What a notice is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeState {
    Waiting,
    Done,
}

/// The panes whose agent changed in a way that is worth a notice, in the
/// order of their numbers. When the notice is told, and whether at all, is
/// for [`pace::Pace`] to say: this is only the change.
///
/// `before` is what the core said about the agents the last time it said
/// something, `now` what it says now. `front` is the pane in front, if one
/// is (see the module documentation). `first_answer` is whether `now` is
/// the first answer of the run.
pub fn notices(
    before: &HashMap<PaneId, PaneAgent>,
    now: &HashMap<PaneId, PaneAgent>,
    front: Option<PaneId>,
    isolated: &HashSet<PaneId>,
    first_answer: bool,
) -> Vec<PaneId> {
    if first_answer {
        return Vec::new();
    }
    let mut panes: Vec<PaneId> = now
        .values()
        .filter(|agent| {
            let was = before.get(&agent.pane).map(|agent| agent.state);
            match agent.state {
                // From no agent, too: an agent that has just started and
                // asks something waits for the user like any other.
                AgentState::Waiting => was != Some(AgentState::Waiting),
                // Only an agent that was there before and did something
                // else: a new one that is done did nothing while Mimir
                // looked.
                AgentState::Done => was.is_some_and(|was| was != AgentState::Done),
                AgentState::Working | AgentState::Unknown => false,
            }
        })
        .map(|agent| agent.pane)
        .filter(|pane| !isolated.contains(pane) && Some(*pane) != front)
        .collect();
    panes.sort_unstable();
    panes
}

/// The notice for an agent. Everything it can say is handed in here, and
/// nothing else is: the directory, the title of the pane and what the
/// agent said cannot reach it. `host` is the label of the pane's host, or
/// `None` for this machine; `number` is the number of the pane as the
/// sidebar shows it.
pub fn notice_for(
    kind: AgentKind,
    state: NoticeState,
    host: Option<&str>,
    number: usize,
) -> DesktopNotice {
    let agent = match kind {
        AgentKind::ClaudeCode => t!("agent_panel.kind_claude_code"),
        AgentKind::OpenCode => t!("agent_panel.kind_open_code"),
    };
    let summary = match state {
        NoticeState::Waiting => t!("desktop_notice.waits", agent = agent),
        NoticeState::Done => t!("desktop_notice.done", agent = agent),
    };
    let host = match host {
        Some(host) => host.to_owned(),
        None => t!("desktop_notice.this_machine").into_owned(),
    };
    DesktopNotice {
        summary: summary.into_owned(),
        body: t!("desktop_notice.body", pane = number, host = host).into_owned(),
    }
}

/// The notice for a question of an AI client that the user has to answer
/// in Mimir's window, while the window is not the one the user works in.
/// `tool` is the fixed name of the tool ([`mimir_proto::control::Tool::name`]),
/// `number` the number of its pane as the question in the window names it,
/// for a tool that names a pane; not its place in the sidebar, which is
/// another number and counts the isolated panes. Nothing else reaches it: not the name the client
/// gave itself, not the text, command, address or name it wants to send.
pub fn question_notice(tool: &str, number: Option<u64>) -> DesktopNotice {
    let body = match number {
        Some(number) => t!("desktop_notice.question_body", tool = tool, pane = number).into_owned(),
        None => tool.to_owned(),
    };
    DesktopNotice {
        summary: t!("desktop_notice.question").into_owned(),
        body,
    }
}

/// Hands notices to the desktop's notification service over the session
/// bus (the freedesktop interface `org.freedesktop.Notifications`).
///
/// The bus is spoken to on a thread of its own: a notice goes into a short
/// queue and the window goes on at once. Where the thread cannot be
/// started, or the queue is full, or the service is not there, the notice
/// is dropped without a word.
pub struct SystemNotifier {
    queue: Option<SyncSender<DesktopNotice>>,
}

impl SystemNotifier {
    pub fn new() -> Self {
        let (queue, notices) = mpsc::sync_channel::<DesktopNotice>(QUEUE);
        let started = std::thread::Builder::new()
            .name("desktop-notices".to_owned())
            .spawn(move || {
                for notice in notices {
                    // A failure is not said anywhere: there is nothing in
                    // a notice that the window does not show.
                    let _ = notify_rust::Notification::new()
                        .appname(&mimir_core::instance::current().window_title())
                        .summary(&notice.summary)
                        .body(&escaped(&notice.body))
                        .show();
                }
            });
        Self {
            queue: started.ok().map(|_| queue),
        }
    }
}

impl Default for SystemNotifier {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopNotifier for SystemNotifier {
    fn show(&self, notice: &DesktopNotice) {
        if let Some(queue) = &self.queue {
            let _ = queue.try_send(notice.clone());
        }
    }
}

/// The body of a notice as the service takes it. A service may read the
/// body as markup; the name of a host is the user's own words and is shown
/// as it is written, never as markup.
pub fn escaped(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    for character in body.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}
