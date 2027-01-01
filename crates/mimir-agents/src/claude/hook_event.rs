//! An event as a hook of Claude Code tells it, and what it says in the
//! neutral words of [`mimir_proto::agent_event`]. The names and the fields
//! are Claude Code's own; nothing outside this adapter reads them.

use mimir_proto::{AgentEvent, AgentEventKind, AgentKind};
use serde_json::{Map, Value};

use crate::transcript::SUBAGENT_TOOLS;

/// The notice that asks the user for a permission.
const ASKING_PERMISSION: &str = "permission_prompt";
/// The notices that ask the user for an input.
const ASKING_INPUT: [&str; 2] = ["elicitation_dialog", "agent_needs_input"];
/// The notice that says it sits idle at its prompt.
const IDLE: &str = "idle_prompt";
/// What Mimir's own hook says in the place of a reason: of a `Stop`, that
/// nothing runs on that could ask the user; of a `UserPromptSubmit`, that
/// Claude Code sent it itself. Claude Code gives neither event a reason, and
/// an older Mimir reads the line all the same.
const AT_REST: &str = "at_rest";
const SELF_MADE: &str = "self_made";
/// The source of a `SessionStart` after the session was made shorter.
const COMPACTED: &str = "compact";

/// The events Mimir takes from a hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HookEventName {
    SessionStart,
    SessionEnd,
    UserPromptSubmit,
    PreToolUse,
    PostToolUse,
    PostToolUseFailure,
    PermissionRequest,
    Notification,
    Stop,
    SubagentStart,
    SubagentStop,
    PreCompact,
}

impl HookEventName {
    pub const ALL: [Self; 12] = [
        Self::SessionStart,
        Self::SessionEnd,
        Self::UserPromptSubmit,
        Self::PreToolUse,
        Self::PostToolUse,
        Self::PostToolUseFailure,
        Self::PermissionRequest,
        Self::Notification,
        Self::Stop,
        Self::SubagentStart,
        Self::SubagentStop,
        Self::PreCompact,
    ];

    /// The name as Claude Code writes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::SessionEnd => "SessionEnd",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::PostToolUseFailure => "PostToolUseFailure",
            Self::PermissionRequest => "PermissionRequest",
            Self::Notification => "Notification",
            Self::Stop => "Stop",
            Self::SubagentStart => "SubagentStart",
            Self::SubagentStop => "SubagentStop",
            Self::PreCompact => "PreCompact",
        }
    }

    /// The event of this name, written exactly so.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|event| event.name() == name)
    }
}

/// An event as a hook told it, with the fields Mimir takes, each of the
/// form its rule asks for. Nothing in it is a text an agent or the user
/// wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookEvent {
    pub name: HookEventName,
    /// 1 to 64 of `A-Z a-z 0-9 -`.
    pub session_id: Option<String>,
    /// An absolute path of at most 1024 bytes without a control character.
    pub transcript_path: Option<String>,
    /// 1 to 48 of ASCII letters, digits, `_ - .`.
    pub tool_name: Option<String>,
    /// 1 to 64 of `A-Z a-z 0-9 _ -`.
    pub tool_use_id: Option<String>,
    /// 1 to 64 of `A-Z a-z 0-9 _ -`.
    pub agent_id: Option<String>,
    /// 1 to 32 of `a-z _`.
    pub notification_type: Option<String>,
    /// 1 to 32 of `a-z _`.
    pub source: Option<String>,
    /// 1 to 32 of `a-z _`. Of a `Stop` and a prompt a word of Mimir's hook.
    pub reason: Option<String>,
}

impl HookEvent {
    /// An event with nothing but its name.
    pub fn named(name: HookEventName) -> Self {
        Self {
            name,
            session_id: None,
            transcript_path: None,
            tool_name: None,
            tool_use_id: None,
            agent_id: None,
            notification_type: None,
            source: None,
            reason: None,
        }
    }

    /// What it says in the words of no agent.
    pub fn neutral(self) -> AgentEvent {
        use AgentEventKind as K;
        let kind = match self.name {
            HookEventName::SessionStart if self.source.as_deref() == Some(COMPACTED) => {
                K::SessionWentOn
            }
            HookEventName::SessionStart => K::SessionBegan,
            HookEventName::SessionEnd => K::SessionEnded,
            HookEventName::UserPromptSubmit => K::Prompt,
            HookEventName::PreToolUse => K::CallBegan,
            HookEventName::PostToolUse => K::CallEnded,
            HookEventName::PostToolUseFailure => K::CallFailed,
            HookEventName::PermissionRequest => K::AsksPermission,
            HookEventName::Notification => match self.notification_type.as_deref() {
                Some(ASKING_PERMISSION) => K::AsksPermission,
                Some(kind) if ASKING_INPUT.contains(&kind) => K::AsksInput,
                Some(IDLE) => K::Idle,
                _ => K::OtherNotice,
            },
            HookEventName::Stop => K::TurnEnded,
            HookEventName::SubagentStart => K::SubagentBegan,
            HookEventName::SubagentStop => K::SubagentEnded,
            HookEventName::PreCompact => K::HistoryShortens,
        };
        let says = |word| self.reason.as_deref() == Some(word);
        AgentEvent {
            agent: AgentKind::ClaudeCode,
            kind,
            at_rest: kind == K::Idle || (kind == K::TurnEnded && says(AT_REST)),
            self_made: kind == K::Prompt && says(SELF_MADE),
            by_notice: self.name == HookEventName::Notification,
            fits_host_command: self.fits_host_command(),
            starts_subagent: self
                .tool_name
                .as_deref()
                .is_some_and(|name| SUBAGENT_TOOLS.contains(&name)),
            session: self.session_id,
            session_file: self.transcript_path,
            tool: self.tool_name,
            call: self.tool_use_id,
            subagent: self.agent_id,
        }
    }

    /// Whether Mimir's command on an SSH host can have sent it
    /// ([`super::REPORT_PERL`]): the name of the event and, for a notice,
    /// its kind; the ids that tell the calls apart: the session, the call
    /// of a tool, the subagent; and for a `SessionStart` its source. A line
    /// with a path, a tool name or a reason is not Mimir's.
    fn fits_host_command(&self) -> bool {
        self.transcript_path.is_none()
            && self.tool_name.is_none()
            && self.reason.is_none()
            && (self.source.is_none() || self.name == HookEventName::SessionStart)
            && (self.notification_type.is_none() || self.name == HookEventName::Notification)
    }
}

/// 1 to `most` bytes, each one that `allowed` takes.
fn made_of(text: &str, most: usize, allowed: impl Fn(u8) -> bool) -> bool {
    (1..=most).contains(&text.len()) && text.bytes().all(allowed)
}

pub fn is_session_id(text: &str) -> bool {
    made_of(text, 64, |byte| {
        byte.is_ascii_alphanumeric() || byte == b'-'
    })
}

fn is_transcript_path(text: &str) -> bool {
    text.starts_with('/') && text.len() <= 1024 && !text.chars().any(char::is_control)
}

fn is_tool_name(text: &str) -> bool {
    made_of(text, 48, |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')
    })
}

fn is_id(text: &str) -> bool {
    made_of(text, 64, |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
    })
}

fn is_word(text: &str) -> bool {
    made_of(text, 32, |byte| byte.is_ascii_lowercase() || byte == b'_')
}

/// The event in the object of a line, by the rules of [`HookEvent`].
pub fn event_from(mut fields: Map<String, Value>) -> Option<HookEvent> {
    let mut take = |key: &str, fits: fn(&str) -> bool| -> Result<Option<String>, ()> {
        match fields.remove(key) {
            None => Ok(None),
            Some(Value::String(text)) if fits(&text) => Ok(Some(text)),
            Some(_) => Err(()),
        }
    };
    let name = take("hook_event_name", |name| {
        HookEventName::from_name(name).is_some()
    })
    .ok()??;
    let event = HookEvent {
        name: HookEventName::from_name(&name)?,
        session_id: take("session_id", is_session_id).ok()?,
        transcript_path: take("transcript_path", is_transcript_path).ok()?,
        tool_name: take("tool_name", is_tool_name).ok()?,
        tool_use_id: take("tool_use_id", is_id).ok()?,
        agent_id: take("agent_id", is_id).ok()?,
        notification_type: take("notification_type", is_word).ok()?,
        source: take("source", is_word).ok()?,
        reason: take("reason", is_word).ok()?,
    };
    // A key of no field.
    fields.is_empty().then_some(event)
}
