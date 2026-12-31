//! The line of a pane in the sidebar, and where its marks stand.
//!
//! The width of the sidebar is the user's (`docs/SPEC.md`, "Sidebar",
//! "Breite"): nothing a pane does may move its edge. The marks that never
//! give way ("Server", "isolated", "vault shut", what an AI may do unasked)
//! are whole at every width all the same. What gives way is the height:
//!
//! ```text
//! 1    zsh  isolated         all of them beside the name, where it keeps
//!                            its first characters
//! 2    ○ Claude Code   Bash  else on lines of their own under it, mark by
//!      Server  isolated      mark, and the name has its line to itself
//! ```
//!
//! Everything here counts in measures of the default text size, as the
//! tags do ([`tags::tag_width`]); `width` is the width of the sidebar in
//! them. A line's height is never counted: the list lays the lines out,
//! and whoever needs to know where one is asks the list.

use gpui::{div, prelude::*, rgb, Context, Div, MouseButton, MouseDownEvent, Stateful};
use mimir_proto::PaneId;

use super::{
    format_duration, right_end, state_tile, About, AgentRow, Dragged, ProfileRow, Sidebar, Target,
    CELL, CELL_SMALL, HOST_NAME_KEPT, OUTLINE,
};
use crate::tags::{self, Tag};
use crate::theme::{
    m, AgentState, GAP, INDENT, PAD, PAD_SMALL, ROW_HEIGHT, SIDEBAR_MIN_WIDTH, SURFACE_RAISED,
    TEXT_FAINT, TEXT_SMALL,
};

/// How many characters of a label a row keeps before its tags have room.
const LABEL_KEPT: usize = 12;

/// How many characters of a name (all of a shorter one) stay beside the
/// marks that never give way. Where fewer would, the marks go under it. As
/// many as a host keeps beside the tag of its hooks.
const NAME_BESIDE_MARKS: usize = HOST_NAME_KEPT;

/// The room for the tool an agent runs and for how long, in characters,
/// that is counted in the line of an agent also while it runs none: so the
/// line does not change its height with every tool that starts and ends.
const TOOL_KEPT: usize = 20;

/// The least width the edge of the sidebar can be dragged to, at the
/// default text size: room for a mark and a few characters
/// ([`SIDEBAR_MIN_WIDTH`]), and for the widest single mark that never gives
/// way on a line of its own. It hangs on no pane, so that what runs in the
/// panes changes nothing about where the edge can go.
pub fn least_width() -> f32 {
    let mark = tags::widest_never_giving_way();
    (mark + GAP + 2. * OUTLINE + 2. * LEAST_INSET)
        .ceil()
        .max(SIDEBAR_MIN_WIDTH)
}

/// The least room between the outline of a line and what stands in it.
const LEAST_INSET: f32 = PAD - OUTLINE;

/// The room between an inset at the left and the padding at the right of a
/// line.
fn room_from(inset: f32, width: f32) -> f32 {
    width - GAP - 2. * OUTLINE - inset - LEAST_INSET
}

/// How wide these marks are in one row, each with the gap before it.
fn beside_width(marks: &[Tag]) -> f32 {
    marks
        .iter()
        .map(|mark| tags::TAG_GAP + tags::tag_width(mark))
        .sum()
}

/// Whether the marks of a line that never give way go under its name:
/// where they, what stands at the end of the line (`end`) and the first
/// characters of the name do not fit into `room` together.
fn marks_go_beneath(marks: &[Tag], name: &str, end: f32, room: f32) -> bool {
    let kept = name.chars().count().min(NAME_BESIDE_MARKS) as f32 * CELL;
    !marks.is_empty() && kept + beside_width(marks) + end > room
}

/// The marks of a line on lines of their own, mark by mark. They start at
/// `left`, or as much further to the left as the widest of them needs. In a
/// sidebar narrower than a single mark (dragged at a small text, which has
/// grown since) that mark breaks within itself: it is never cut, and the
/// edge never moves for it.
fn marks_beneath(marks: &[Tag], left: f32, width: f32, name: impl Fn(&Tag) -> String) -> Div {
    let widest = marks.iter().map(tags::tag_width).fold(0., f32::max);
    let inset = left.min((room_from(0., width) - widest).max(LEAST_INSET));
    let room = room_from(inset, width);
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(m(tags::TAG_GAP))
        .pl(m(inset))
        .pr(m(LEAST_INSET))
        .pb(m(PAD_SMALL))
        .children(marks.iter().map(|mark| {
            let chip = tags::chip(mark, name(mark));
            if tags::tag_width(mark) > room {
                chip.w(m(room.max(0.))).whitespace_normal()
            } else {
                chip
            }
        }))
}

/// Turns a row into one with two storeys: `first`, as high as a row, and
/// the marks under it. The row is as high as the two are, and one place to
/// click, to drag and for the cursor.
fn two_storeys(row: Stateful<Div>, first: Div, marks: Div) -> Stateful<Div> {
    row.h_auto()
        .min_h(m(ROW_HEIGHT))
        .flex_col()
        .items_stretch()
        .justify_start()
        .gap(m(0.))
        .pl(m(0.))
        .pr(m(0.))
        .child(first.flex_none().h(m(ROW_HEIGHT - 2. * OUTLINE)))
        .child(marks)
}

/// What a test finds a mark that never gives way by.
fn mark_name(mark: &Tag, pane: PaneId) -> String {
    let kind = if mark.look == tags::TagLook::Unasked {
        "simple"
    } else if tags::is_server(mark) {
        "server"
    } else if tags::is_withheld(mark) {
        "withheld"
    } else {
        "isolated"
    };
    format!("sidebar-{kind}-{}", pane.0)
}

/// How wide what runs is at the end of a row, at the default text size.
fn running_width(agent: &AgentRow) -> f32 {
    if agent.minimized {
        return CELL + PAD;
    }
    if agent.state != Some(AgentState::Working) {
        return 0.;
    }
    agent.tool.as_ref().map_or(0., |tool| {
        let duration = tool.running_for.map_or(0, |running_for| {
            format_duration(running_for).chars().count()
        });
        PAD + (tool.name.chars().count() + duration + 1) as f32 * CELL_SMALL + PAD
    })
}

/// The room at the end of a row that the marks beside the name leave free:
/// what runs and what the agent waits for, and for an agent at least the
/// room of a tool ([`TOOL_KEPT`]).
fn end_width(agent: &AgentRow) -> f32 {
    if agent.state.is_none() {
        return running_width(agent);
    }
    let note = agent
        .manager
        .words()
        .map_or(0., |words| PAD + words.chars().count() as f32 * CELL_SMALL);
    let tool = 2. * PAD + TOOL_KEPT as f32 * CELL_SMALL;
    (running_width(agent) + note).max(tool)
}

impl Sidebar {
    /// The line of a pane, in `row`, which every line starts from.
    pub(super) fn pane_line(
        &self,
        row: Stateful<Div>,
        agent: &AgentRow,
        left: f32,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pane = agent.pane;
        // The marks that never give way stand right after the label or, where
        // that would leave too little of it, under it. The other tags, and in
        // a folder the host, take the room the label leaves: they give way
        // before it, whole or not at all.
        let (fixed, mut wanted): (Vec<Tag>, Vec<Tag>) =
            agent.tags.iter().cloned().partition(tags::never_gives_way);
        if let Some(host) = &agent.host {
            wanted.push(Tag {
                text: host.clone(),
                look: tags::TagLook::Quiet,
            });
        }
        // The room for the label, the marks and the end of the line.
        let room = width - GAP - left - PAD - 2. * PAD_SMALL - CELL;
        let beneath = marks_go_beneath(&fixed, &agent.label, end_width(agent), room);
        let beside: &[Tag] = if beneath { &[] } else { &fixed };
        let shown = tags::fitting(
            &wanted,
            room - CELL * agent.label.chars().count().min(LABEL_KEPT) as f32
                - running_width(agent)
                - beside_width(beside),
        );
        let tag_row =
            (!shown.is_empty()).then(|| {
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(m(tags::TAG_GAP))
                    .children(shown.iter().enumerate().map(|(place, tag)| {
                        tags::chip(tag, format!("sidebar-tag-{}-{place}", pane.0))
                    }))
            });
        // The digit stands at the very start of the line, in the room the
        // indentation leaves.
        let digit = agent.digit.map(|digit| {
            div()
                .debug_selector(move || format!("sidebar-digit-{digit}"))
                .absolute()
                .left(m(PAD))
                .top_0()
                .h_full()
                .flex()
                .items_center()
                .text_size(m(TEXT_SMALL))
                .text_color(rgb(TEXT_FAINT))
                .child(digit.to_string())
        });
        let named = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(m(tags::TAG_GAP))
            .child(state_tile(agent))
            .children(
                beside
                    .iter()
                    .map(|mark| tags::chip(mark, mark_name(mark, pane))),
            )
            .children(tag_row);
        // The tile has padding of its own; the marks still stand two steps
        // in.
        let inset = m(left - PAD_SMALL);
        let row = if beneath {
            let first = div()
                .relative()
                .flex()
                .items_center()
                .justify_between()
                .gap(m(PAD))
                .pl(inset)
                .pr(m(LEAST_INSET))
                .children(digit)
                .child(named)
                .children(right_end(agent));
            let marks = marks_beneath(&fixed, left, width, |mark| mark_name(mark, pane));
            two_storeys(row, first, marks)
        } else {
            row.pl(inset)
                .relative()
                .children(digit)
                .child(named)
                .children(right_end(agent))
        };
        row.when(self.active == Some(pane), |row| row.bg(rgb(SURFACE_RAISED)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The owner gives the keyboard to the pane; it does not
                    // stop at the sidebar on the way.
                    window.prevent_default();
                    this.clicked(Target::Pane(pane), window, cx);
                    // And the row may follow the pointer into a folder or
                    // out of one.
                    if event.click_count <= 1 {
                        this.hold_row(Dragged::Pane(pane), event.position, false);
                    }
                }),
            )
            // What can be done with the pane: its folder.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.show_choices(About::Pane(pane), cx);
                }),
            )
    }
}

/// Puts what the line of a profile without a pane shows into its row:
/// `named` (its mark and its name) and `words` (what choosing it does). The
/// tag of a server stays whole: after the name, which is cut first, or
/// where that would leave too little of the name, under it.
pub(super) fn profile_line(
    row: Stateful<Div>,
    profile: &ProfileRow,
    place: usize,
    width: f32,
    named: Div,
    words: Div,
) -> Stateful<Div> {
    let left = LEAST_INSET;
    let server: Vec<Tag> = profile.server.then(tags::server_tag).into_iter().collect();
    let selector = move |_: &Tag| format!("sidebar-profile-{place}-server");
    let room = room_from(left, width) - INDENT;
    if marks_go_beneath(&server, &profile.label, 0., room) {
        let first = div()
            .flex()
            .items_center()
            .justify_between()
            .pl(m(left))
            .pr(m(LEAST_INSET))
            .child(named)
            .child(words);
        // Under the name, which stands a step in behind its mark.
        let marks = marks_beneath(&server, left + INDENT, width, selector);
        return two_storeys(row, first, marks);
    }
    row.pl(m(left))
        .gap(m(0.))
        .child(named.children(server.iter().map(|tag| {
            tags::chip(tag, selector(tag))
                .flex_none()
                .ml(m(tags::TAG_GAP))
        })))
        .child(words)
}
