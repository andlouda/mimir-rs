//! The small tags beside the name of a pane: which agent runs in it and
//! what it does, how many subagents it has started, whether the pane is
//! held in a tmux session, and in the header of a pane its host where the
//! header does not name it already.
//!
//! A tag is a quiet chip: the terminal's type, small and faint, inside a
//! hairline. Nothing is filled but the tag of an agent that waits for the
//! user, which is a lit amber tile like every other place where someone
//! waits. An agent that waits for its own subagents is at work and lights
//! nothing; one that is done is never told as waiting.
//!
//! What a tag says comes from the core and the user: data. The words are
//! the interface's own (`locales/`), the host is a name from a profile.
//! Tags are what the user sees; no tool of the control interface returns
//! them.
//!
//! Where room is short, tags give way before the name and before the
//! buttons of a header: [`fitting`] keeps as many from the front as fit,
//! counted in cells of the terminal's type, so that no tag is ever cut in
//! half.

use gpui::{div, prelude::*, rgb, Div};
use mimir_proto::{AgentKind, AgentState, PaneAgent, WaitsFor};
use rust_i18n::t;

use crate::theme::{
    m, INDENT, LINE, ON_LAMP, PAD_SMALL, RADIUS, TEXT_FAINT, TEXT_MUTED, TEXT_SIZE, TEXT_SMALL,
    WAITING,
};

/// How a tag looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagLook {
    /// Faint, in a hairline: most tags.
    Quiet,
    /// A lit amber tile: the agent waits for the user.
    Waits,
    /// The user lets simple AI commands run unasked in the pane
    /// (docs/SPEC.md, "Einfache Befehle ohne Frage, je Pane"): a hairline
    /// and words a step stronger than the quiet tags, no fill. It never
    /// gives way where the others do.
    Unasked,
}

/// One tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub text: String,
    pub look: TagLook,
}

impl Tag {
    fn quiet(text: String) -> Self {
        Self {
            text,
            look: TagLook::Quiet,
        }
    }
}

/// The short word for an agent, the same in every language: "CC" for
/// Claude Code, "OC" for OpenCode.
pub fn agent_short(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::ClaudeCode => "CC",
        AgentKind::OpenCode => "OC",
    }
}

/// The tags of a pane, in their order: the agent and its state, how many
/// subagents it runs (only where it runs some), `tx` where the pane is
/// held in a tmux session (`held`), and the host where one is given (the
/// header gives it; the sidebar does not, its rows stand under their host).
pub fn agent_tags(agent: Option<&PaneAgent>, held: bool, host: Option<&str>) -> Vec<Tag> {
    let mut tags = Vec::new();
    if let Some(agent) = agent {
        let short = agent_short(agent.kind);
        // Waiting for its own subagents is work: no lamp, and never done.
        let (word, look) = if agent.waits_for == Some(WaitsFor::Subagents) {
            (Some(t!("tag.subagents_wait").into_owned()), TagLook::Quiet)
        } else {
            match agent.state {
                AgentState::Working => (Some(t!("tag.working").into_owned()), TagLook::Quiet),
                AgentState::Waiting => {
                    let word = match agent.waits_for {
                        Some(WaitsFor::Permission) => t!("tag.waits_permission"),
                        _ => t!("tag.waits"),
                    };
                    (Some(word.into_owned()), TagLook::Waits)
                }
                AgentState::Done => (Some(t!("tag.done").into_owned()), TagLook::Quiet),
                AgentState::Unknown => (None, TagLook::Quiet),
            }
        };
        let text = match word {
            Some(word) => t!("tag.agent_state", agent = short, state = word).into_owned(),
            None => short.to_owned(),
        };
        tags.push(Tag { text, look });
        if agent.subagents > 0 {
            tags.push(Tag::quiet(
                t!("tag.subagents", count = agent.subagents).into_owned(),
            ));
        }
    }
    if held {
        tags.push(Tag::quiet(t!("tag.tmux").into_owned()));
    }
    if let Some(host) = host.map(str::trim).filter(|host| !host.is_empty()) {
        tags.push(Tag::quiet(host.to_owned()));
    }
    tags
}

/// One cell of the small type in pixels at the default text size, as a
/// tag is counted: a little more than the typeface takes, so that what is
/// counted to fit does fit.
const CELL_SMALL: f32 = INDENT / 2. * TEXT_SMALL / TEXT_SIZE;
/// The hairline of a chip on each side.
const HAIRLINE: f32 = 1.;
/// The room between two tags, and between the name and the first.
pub const TAG_GAP: f32 = PAD_SMALL;

/// How wide a tag is at the default text size: its words, the room
/// inside its hairline and the hairline.
pub fn tag_width(tag: &Tag) -> f32 {
    tag.text.chars().count() as f32 * CELL_SMALL + 2. * (PAD_SMALL + HAIRLINE)
}

/// The tags that fit into `room` pixels at the default text size, from
/// the front: a tag that has no room ends the row, and nothing behind it
/// takes its place. Each tag counts the gap before it.
pub fn fitting(tags: &[Tag], room: f32) -> Vec<Tag> {
    let mut left = room;
    let mut kept = Vec::new();
    for tag in tags {
        let width = TAG_GAP + tag_width(tag);
        if width > left {
            break;
        }
        left -= width;
        kept.push(tag.clone());
    }
    kept
}

/// A tag as it is drawn. `selector` names it for tests.
pub fn chip(tag: &Tag, selector: String) -> Div {
    let chip = div()
        .debug_selector(move || selector)
        .flex_none()
        .px(m(PAD_SMALL))
        .rounded(m(RADIUS))
        .border_1()
        .whitespace_nowrap()
        .text_size(m(TEXT_SMALL))
        .child(tag.text.clone());
    match tag.look {
        TagLook::Quiet => chip.border_color(rgb(LINE)).text_color(rgb(TEXT_FAINT)),
        // Quiet, but not to be overlooked: what an AI may do here unasked.
        TagLook::Unasked => chip
            .border_color(rgb(TEXT_FAINT))
            .text_color(rgb(TEXT_MUTED)),
        // The lamp: the one tag with a fill.
        TagLook::Waits => chip
            .border_color(rgb(WAITING))
            .bg(rgb(WAITING))
            .text_color(rgb(ON_LAMP)),
    }
}
