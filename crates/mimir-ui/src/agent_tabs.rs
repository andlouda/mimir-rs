//! The tabs of the agents in the strip at the top of the window
//! (`docs/SPEC.md`, "Fensterleiste und Tabs der Agenten").
//!
//! The strip is an annunciator: a row of equal slots, one for each pane in
//! which an agent runs, dark while the agent works or is done and lit
//! across when it waits for the user. It answers one question at a glance,
//! "who waits for me", and a click or a key leads there.
//!
//! ```text
//! | 1 ○ mimir-rs   2 [● api-gateway]  3 ✓ docs ⊘  build   +4 |
//!   digit, mark,     a lit tile: it     isolated,  host    tabs without
//!   name             waits              and done           a slot
//! ```
//!
//! # A tab is a line of the sidebar laid on its side
//!
//! A tab holds the [`AgentRow`] the sidebar was given for the same pane and
//! draws it with the sidebar's own tile ([`state_tile`]): the same name from
//! the same source, the same mark, the same colours, the same lamp. Nothing
//! is mapped a second time, and nothing an agent wrote stands in a tab that
//! does not stand in the sidebar in the same form. What a tab adds are
//! marks of the pane the sidebar says in words: `?` behind a state that was
//! read from the session file and not told by a hook, the sign of an
//! isolated pane, the mark of a pane in which an AI runs commands unasked,
//! the mark of a minimised pane, and the host of a pane on an SSH host.
//!
//! While the sidebar is put away its lines stand nowhere else, so the owner
//! hands every pane over then, with an agent or without (`crate::corner`).
//! The tab of a pane without an agent is the same line laid on its side: a
//! quiet name with no mark of a state, and the same marks of the pane.
//!
//! # A place is a promise
//!
//! - **The order is the sidebar's** ([`rows_in_order`]), and so are the
//!   digits. Tabs are never sorted by urgency: a tab that jumped to the
//!   front when its agent begins to wait would move under the pointer.
//! - **Every slot is as wide as every other** ([`plan`]). What a tab says
//!   never moves its neighbours.
//! - **What waits keeps a slot.** Where not every tab has one, the agents
//!   that wait get theirs first, then those that failed, then the pane
//!   with the keyboard, then the others from the front. The rest is
//!   counted at the end, and the count is a lit lamp if one of them waits,
//!   as a folded group of the sidebar lights its own ([`Tally::lamp`]). The
//!   strip does not scroll: what can be scrolled away can hide a lamp.
//! - **A slot has to have stood** ([`SLOT_REST`]). The owner of the strip
//!   takes no click on a slot that showed another tab a moment ago.
//!
//! Everything here counts in measures of the default text size, as the
//! tags and the foot of the sidebar do; the owner divides the width of the
//! window by the scale of the text.
//!
//! Nothing here keeps state or takes the keyboard. The owner (the
//! workspace, `workspace/titlebar.rs`) builds the tabs from what it tells
//! the sidebar, puts its handlers on what it gets from here, and decides
//! what a click leads to.

use std::time::Duration;

use gpui::{actions, div, prelude::*, px, rgb, Div, KeyBinding, Stateful};
use rust_i18n::t;

use crate::overview_page::agent_state_text;
use crate::page_parts::Status;
use crate::shortcuts;
use crate::sidebar::{state_tile, AgentRow, Overview, Tally, MINIMIZED_MARK};
use crate::tags::{self, TagLook};
use crate::theme::{
    m, AgentState, INDENT, ON_LAMP, PAD_SMALL, RADIUS, SURFACE_RAISED, TEXT, TEXT_FAINT,
    TEXT_MUTED, TEXT_SMALL,
};

actions!(
    agent_tabs,
    [
        /// Gives the keyboard to the pane of the next tab in the strip, and
        /// from the last to the first.
        NextAgent,
        /// Gives the keyboard to the pane of the tab before, and from the
        /// first to the last.
        PreviousAgent,
    ]
);

/// The keys of [`NextAgent`] and [`PreviousAgent`], as GPUI writes them.
/// Ctrl+Shift like Mimir's other keys, so that nothing a shell uses is
/// taken; Page Down and Page Up as on the pages, where they go from
/// section to section.
pub const NEXT_KEYS: &str = "ctrl-shift-pagedown";
pub const PREVIOUS_KEYS: &str = "ctrl-shift-pageup";

/// The bindings of the two keys, for the whole window.
pub fn keys(context: &'static str) -> [KeyBinding; 2] {
    [
        KeyBinding::new(NEXT_KEYS, NextAgent, Some(context)),
        KeyBinding::new(PREVIOUS_KEYS, PreviousAgent, Some(context)),
    ]
}

/// One cell of the terminal's type in pixels at the default text size, as
/// the chrome counts it: a little more than the typeface takes.
const CELL: f32 = INDENT / 2.;
/// One cell of the small type.
const CELL_SMALL: f32 = CELL * TEXT_SMALL / crate::theme::TEXT_SIZE;
/// The most a slot is wide: 22 cells. A name longer than that is cut; the
/// whole of it is said on hover.
pub const TAB_MOST: f32 = 22. * CELL;
/// The least a slot is wide: 7 cells. That holds the mark of the state
/// and every mark that is never cut, whatever a pane has of them
/// ([`least_needed`]).
pub const TAB_LEAST: f32 = 7. * CELL;
/// Between two slots: lit tiles of neighbours do not touch.
pub const TAB_GAP: f32 = 2.;
/// The room the count of the tabs without a slot keeps at the end.
pub const MORE_WIDTH: f32 = 6. * CELL;
/// Between the edge of a slot and what stands in it, and between its parts.
const SLOT_PAD: f32 = 2.;
/// The tile of [`state_tile`] with no name in it: its padding at both ends,
/// the mark, and the room between mark and name.
const TILE_EMPTY: f32 = 3. * PAD_SMALL + CELL;
/// A mark behind the tile with the room before it.
const MARK: f32 = CELL + SLOT_PAD;
/// How much of a name stays before the digit, the mark of a minimised pane
/// or the host give way to it: two cells, a character and the sign of a
/// cut.
const NAME_KEPT: f32 = 2. * CELL;
/// How much of a name stays before the host has room beside it.
const NAME_BESIDE_HOST: f32 = 8. * CELL;
/// How high the bar under the tab of the pane with the keyboard is.
const ACTIVE_BAR: f32 = 2.;

/// How long a slot has to have shown its tab before it takes a click, once
/// another tab came to stand in it: the rest of a link under the pointer
/// (`terminal::LINK_REST`), for the same reason. The click leads to the
/// pane the user types into next.
pub const SLOT_REST: Duration = crate::terminal::LINK_REST;

/// One tab: a pane with an agent, as the strip shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentTab {
    /// The line of the pane, exactly as the sidebar was given it: the
    /// label, the agent, its state, the digit, whether it is minimised.
    pub row: AgentRow,
    /// The host of a pane on an SSH host; `None` on this machine.
    pub host: Option<String>,
    /// The state was read from the session file of the agent, not told by
    /// one of its hooks: it may be older than it looks.
    pub guessed: bool,
    /// The pane is isolated, here or in another window: no AI client gets
    /// it. Which of the two is said on hover ([`hover_lines`]).
    pub isolated: bool,
    /// What the mark of the pane says where an AI runs commands in it
    /// unasked, in the words of the header and the sidebar; `None` where
    /// every command asks.
    pub unasked: Option<String>,
    /// The pane has or last had the keyboard.
    pub active: bool,
}

impl AgentTab {
    /// The tab of a line of the sidebar. Whether the pane is isolated and
    /// what an AI does in it unasked are read from the tags of that line,
    /// so that a tab marks exactly what the sidebar marks.
    ///
    /// Auto mode of a pane comes as a tag of the look [`TagLook::Unasked`]
    /// too and needs nothing here.
    pub fn of(row: &AgentRow, host: Option<String>, guessed: bool, active: bool) -> Self {
        let isolated = row.tags.iter().any(tags::says_isolated);
        let unasked = row
            .tags
            .iter()
            .find(|tag| tag.look == TagLook::Unasked)
            .map(|tag| tag.text.clone());
        Self {
            row: row.clone(),
            host,
            guessed,
            isolated,
            unasked,
            active,
        }
    }

    /// Whether the agent waits for the user.
    pub fn waits(&self) -> bool {
        self.row.state == Some(AgentState::Waiting)
    }

    /// Whether the tab says its state is a guess: there is a state, and no
    /// hook told it.
    pub fn looks_guessed(&self) -> bool {
        self.guessed && self.row.state.is_some()
    }

    /// Who keeps a slot first where there are too few: who waits, who
    /// failed, the pane with the keyboard, everyone else. Amber goes before
    /// red, as in the sidebar: whoever waits is held up.
    fn rank(&self) -> u8 {
        match self.row.state {
            Some(AgentState::Waiting) => 0,
            Some(AgentState::Failed) => 1,
            _ if self.active => 2,
            _ => 3,
        }
    }
}

/// The lines of the panes in the order the sidebar lists them, folded or
/// not: the folders first, then the hosts with their directories. The
/// digits follow the same order (`Workspace::panes_in_order`).
pub fn rows_in_order(overview: &Overview) -> Vec<&AgentRow> {
    let in_folders = overview.folders.iter().flat_map(|folder| &folder.rows);
    let on_hosts = overview
        .hosts
        .iter()
        .flat_map(|host| &host.directories)
        .flat_map(|directory| &directory.rows);
    in_folders.chain(on_hosts).collect()
}

/// Which tabs have a slot, and how wide a slot is.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The tabs with a slot, as places in the list of the tabs, in the
    /// order of that list.
    pub shown: Vec<usize>,
    /// How wide every slot is.
    pub width: f32,
    /// The tabs without a slot, counted as the sidebar counts a folded
    /// group. Nothing where every tab has one.
    pub hidden: Tally,
}

impl Plan {
    /// Whether the count of the tabs without a slot stands at the end.
    pub fn counts(&self) -> bool {
        self.hidden.rows > 0
    }
}

/// How many slots of the least width fit into `room`, with the room between
/// them.
fn slots_in(room: f32) -> usize {
    if room < TAB_LEAST {
        return 0;
    }
    ((room + TAB_GAP) / (TAB_LEAST + TAB_GAP)).floor() as usize
}

/// How wide each of `count` slots is in `room`: what they share, and no
/// more than [`TAB_MOST`].
fn slot_width(count: usize, room: f32) -> f32 {
    if count == 0 {
        return TAB_LEAST;
    }
    let gaps = (count - 1) as f32 * TAB_GAP;
    ((room - gaps) / count as f32).clamp(TAB_LEAST, TAB_MOST)
}

/// Lays the tabs out in `room` pixels (at the default text size).
///
/// All of them where they fit at the least width, each as wide as they can
/// share. Otherwise the count takes its room at the end, and the slots that
/// are left go to the tabs by [`AgentTab::rank`], within a rank from the
/// front; the tabs with a slot stand in the order they had.
pub fn plan(tabs: &[AgentTab], room: f32) -> Plan {
    let count = tabs.len();
    if count <= slots_in(room) {
        return Plan {
            shown: (0..count).collect(),
            width: slot_width(count, room),
            hidden: Tally::default(),
        };
    }
    let room = room - MORE_WIDTH - TAB_GAP;
    let slots = slots_in(room);
    let mut first: Vec<usize> = (0..count).collect();
    first.sort_by_key(|place| (tabs[*place].rank(), *place));
    let mut shown: Vec<usize> = first.into_iter().take(slots).collect();
    shown.sort_unstable();
    let hidden = Tally::of_rows(
        tabs.iter()
            .enumerate()
            .filter(|(place, _)| !shown.contains(place))
            .map(|(_, tab)| &tab.row),
    );
    Plan {
        width: slot_width(shown.len(), room),
        shown,
        hidden,
    }
}

/// What of a tab gives way in a narrow slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    /// The digit of the sidebar.
    pub digit: bool,
    /// The mark of a minimised pane.
    pub minimized: bool,
    /// The host.
    pub host: bool,
}

/// The room a slot needs for what is never cut in this tab: the mark of
/// its state in its tile, `?`, the sign of isolation and the mark of an AI
/// that runs commands unasked. Never more than [`TAB_LEAST`].
pub fn least_needed(tab: &AgentTab) -> f32 {
    let marks = [tab.looks_guessed(), tab.isolated, tab.unasked.is_some()];
    let marks = marks.into_iter().filter(|there| *there).count() as f32;
    2. * SLOT_PAD + TILE_EMPTY + marks * MARK
}

/// How wide the host of a tab is where it is shown.
fn host_width(host: &str) -> f32 {
    host.chars().count() as f32 * CELL_SMALL + SLOT_PAD
}

/// What a slot of this width shows of a tab beside what is never cut. The
/// digit goes last, then the mark of a minimised pane, and the host first:
/// each is there only where the name keeps its first characters beside it.
pub fn parts(tab: &AgentTab, width: f32) -> Parts {
    let name = tab.row.label.chars().count() as f32 * CELL;
    let mut left = width - least_needed(tab);
    let mut takes = |there: bool, needs: f32, name_kept: f32| {
        let fits = there && left >= needs + name.min(name_kept);
        if fits {
            left -= needs;
        }
        fits
    };
    let digit = takes(tab.row.digit.is_some(), MARK, NAME_KEPT);
    let minimized = takes(tab.row.minimized, MARK, NAME_KEPT);
    let host = takes(
        tab.host.is_some(),
        tab.host.as_deref().map_or(0., host_width),
        NAME_BESIDE_HOST,
    );
    Parts {
        digit,
        minimized,
        host,
    }
}

/// What a tab says while the pointer rests on it, a line each: the name of
/// the pane as the sidebar has it, then in Mimir's own words the agent and
/// its state, where the state comes from if no hook told it, what the
/// agent waits for and how many subagents it runs, the host, what marks
/// the pane, and the keys that lead to it. The slot is narrow; here
/// everything is whole. The first line is data, as in the sidebar; every
/// other line is the interface's own.
pub fn hover_lines(tab: &AgentTab) -> Vec<String> {
    let mut lines = vec![tab.row.label.clone()];
    if let Some(agent) = tab.row.agent {
        let state = agent_state_text(tab.row.state);
        lines.push(
            t!(
                "agent_tabs.hover_state",
                agent = agent.name(),
                state = state
            )
            .into_owned(),
        );
    }
    if tab.looks_guessed() {
        lines.push(t!("agent_tabs.hover_guessed").into_owned());
    }
    lines.extend(tab.row.manager.words());
    if let Some(host) = &tab.host {
        lines.push(t!("agent_tabs.hover_host", host = host).into_owned());
    }
    // A pane of a server for maintenance says so: its tag has no sign in a
    // tab and no words of its own on hover.
    let server = tab.row.tags.iter().filter(|tag| tags::is_server(tag));
    lines.extend(server.map(|tag| tag.text.clone()));
    // What "isolated" means, and until when a seal keeps a pane back: the
    // words the tags of the header say on hover.
    lines.extend(tab.row.tags.iter().filter_map(tags::hover_words));
    lines.extend(tab.unasked.clone());
    if tab.row.minimized {
        lines.push(t!("agent_tabs.hover_minimized").into_owned());
    }
    if let Some(digit) = tab.row.digit {
        lines.push(shortcuts::display(&format!("alt-{digit}")));
    }
    lines
}

/// The colour of what stands in a tab beside its tile: as bright as the
/// state, and muted for a pane whose state is not known.
fn beside_tile(tab: &AgentTab) -> u32 {
    tab.row.state.map_or(TEXT_MUTED, AgentState::text)
}

/// The tab of an agent in a slot of this width. The owner puts its
/// handlers on it; it says its words on hover by itself.
///
/// From the left: the digit of the sidebar, the sidebar's tile with mark
/// and name (lit where the state lights a lamp), then what is never cut,
/// then what gives way. The tab of the pane with the keyboard is raised
/// and has a bar under it in the colour of text: told by that shape, not
/// by the shade alone.
pub fn tab(tab: &AgentTab, width: f32) -> Stateful<Div> {
    let pane = tab.row.pane;
    let shows = parts(tab, width);
    let beside = beside_tile(tab);
    let digit = tab.row.digit.filter(|_| shows.digit).map(|digit| {
        div()
            .debug_selector(move || format!("agent-tab-digit-{pane}"))
            .flex_none()
            .text_color(rgb(TEXT_MUTED))
            .child(digit.to_string())
    });
    let guessed = tab.looks_guessed().then(|| {
        div()
            .debug_selector(move || format!("agent-tab-guessed-{pane}"))
            .flex_none()
            .text_color(rgb(beside))
            .child(GUESSED_MARK)
    });
    // The sign the header of a pane uses where the word has no room.
    let isolated = tab.isolated.then(|| {
        div()
            .debug_selector(move || format!("agent-tab-isolated-{pane}"))
            .flex_none()
            .text_color(rgb(TEXT))
            .child(tags::isolated_sign_tag().text)
    });
    // As chosen, and wider than the safe state: the mark of the pages.
    let unasked = tab.unasked.is_some().then(|| {
        div()
            .debug_selector(move || format!("agent-tab-unasked-{pane}"))
            .flex_none()
            .text_color(rgb(Status::Risky.colour()))
            .child(Status::Risky.mark())
    });
    let minimized = (tab.row.minimized && shows.minimized).then(|| {
        div()
            .debug_selector(move || format!("agent-tab-minimized-{pane}"))
            .flex_none()
            .text_color(rgb(TEXT_FAINT))
            .child(MINIMIZED_MARK)
    });
    let host = tab.host.clone().filter(|_| shows.host).map(|host| {
        div()
            .debug_selector(move || format!("agent-tab-host-{pane}"))
            .flex_none()
            .whitespace_nowrap()
            .text_size(m(TEXT_SMALL))
            .text_color(rgb(TEXT_FAINT))
            .child(host)
    });
    div()
        .id(("agent-tab", pane.0))
        .debug_selector(move || format!("agent-tab-{pane}"))
        .relative()
        .w(m(width))
        .h_full()
        .flex_none()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(m(SLOT_PAD))
        .px(m(SLOT_PAD))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(SURFACE_RAISED)))
        .when(tab.active, |slot| {
            slot.bg(rgb(SURFACE_RAISED)).child(
                div()
                    .debug_selector(|| "agent-tab-active".into())
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(ACTIVE_BAR))
                    .bg(rgb(TEXT)),
            )
        })
        .children(digit)
        .child(state_tile(&tab.row))
        .children(guessed)
        .children(isolated)
        .children(unasked)
        .children(minimized)
        .children(host)
        .tooltip(tags::hover(hover_lines(tab)))
}

/// The sign behind a state no hook told.
pub const GUESSED_MARK: &str = "?";

/// The count of the tabs without a slot, at the end of the strip: `+7`,
/// and before it, where one of them lights a lamp, that lamp with its
/// number, as a folded group of the sidebar has it. Amber goes before
/// red. The owner puts its handler on it.
pub fn more(hidden: Tally) -> Stateful<Div> {
    let lamp = hidden.lamp().map(|(colour, count)| {
        div()
            .debug_selector(|| "agent-tabs-more-lamp".into())
            .flex_none()
            .px(m(PAD_SMALL))
            .rounded(m(RADIUS))
            .bg(rgb(colour))
            .text_color(rgb(ON_LAMP))
            .child(count.to_string())
    });
    let mut lines = vec![match hidden.rows {
        1 => t!("agent_tabs.more_one").into_owned(),
        count => t!("agent_tabs.more_many", count = count).into_owned(),
    }];
    if hidden.waiting > 0 {
        lines.push(crate::sidebar::lamp_text(hidden.waiting));
    }
    div()
        .id("agent-tabs-more")
        .debug_selector(|| "agent-tabs-more".into())
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .gap(m(PAD_SMALL))
        .px(m(SLOT_PAD))
        .whitespace_nowrap()
        .text_size(m(TEXT_SMALL))
        .text_color(rgb(TEXT_MUTED))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
        .children(lamp)
        .child(format!("+{}", hidden.rows))
        .tooltip(tags::hover(lines))
}

/// What the strip says while it has no tab, in one line: that an agent has
/// its tab here as soon as one runs in a pane, and the keys that open a
/// pane. The name of the program stands in the corner before it
/// (`crate::corner`). Where the line has no room it ends with the sign of a
/// cut.
pub fn empty_line() -> Div {
    // The keys the list of the shortcuts has for a new pane.
    let keys = shortcuts::all()
        .iter()
        .find(|shortcut| shortcut.label == "keys.split_right")
        .map(|shortcut| shortcuts::display(shortcut.keys));
    let mut words = t!("agent_tabs.none").into_owned();
    if let Some(keys) = keys {
        words.push(' ');
        words.push_str(&t!("agent_tabs.new_pane", keys = keys));
    }
    div()
        .debug_selector(|| "agent-tabs-empty".into())
        .min_w_0()
        .flex()
        .items_center()
        .child(
            div()
                .debug_selector(|| "agent-tabs-empty-words".into())
                .min_w_0()
                .truncate()
                .text_size(m(TEXT_SMALL))
                .text_color(rgb(TEXT_FAINT))
                .child(words),
        )
}
