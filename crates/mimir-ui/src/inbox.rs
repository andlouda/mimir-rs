//! The inbox: everyone who waits for the user, over all hosts, in the place
//! of the agent panel (docs/SPEC.md, "Aufbau" and "Agentenmanagement").
//!
//! # What it shows
//!
//! One entry for each agent that waits, the one that has waited longest
//! first. An entry names the agent, the host of its pane (or this
//! machine), the directory it works in, and the last tool it called with
//! the exact command. The lamp in the sidebar leads here.
//!
//! ```text
//! +----------------------------------------------+
//! | Inbox                                [Close] |  the band
//! +----------------------------------------------+
//! | [* Claude Code]  Build box                   |  agent, host
//! | /home/dev/src/project                        |  directory
//! | Bash  cargo test --workspace                 |  tool, exact command
//! |----------------------------------------------|
//! | [* OpenCode]  This machine                   |
//! | /home/me/notes                               |
//! | Isolated: what it waits for is not shown     |  an isolated pane
//! +----------------------------------------------+
//! | [Enter] to the pane   [Esc] close            |  the keys
//! +----------------------------------------------+
//! ```
//!
//! # The rules
//!
//! - **Everything is data.** Host, directory, tool and command come from a
//!   host and a session file. They are shown as they are, characters that
//!   do not show are made visible, and nothing of them is read as an
//!   instruction or written to a log. The command is not cut short and
//!   keeps its lines: it is what the user goes to the pane to decide
//!   about. It comes as it was written and is cleaned here and nowhere
//!   before, by the one rule for the text of a command
//!   ([`command_text`]). A [`InboxCall`] prints how long the command is,
//!   never the command.
//! - **An isolated pane keeps its session to itself.** Its entry says that
//!   the agent waits, and where, but not what it called.
//! - **The inbox reads nothing itself.** Its owner hands it the entries
//!   ([`Inbox::set_entries`]) and hears which one the user chose
//!   ([`InboxEvent::Chosen`]).
//! - **The lamp's colour is the agent waiting.** Every entry has its agent
//!   in a lit tile, as the agent panel has it while its agent waits: here
//!   is something to do.
//!
//! # The keyboard
//!
//! The keys apply while the inbox has the keyboard. The arrow keys move
//! between the entries, Enter goes to the pane of the entry, Escape asks
//! the owner to close the inbox.
//!
//! Like the agent panel, the inbox paints no background behind its text.

use std::fmt;

use gpui::{
    actions, div, prelude::*, rgb, App, Context, Div, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyBinding, MouseButton, MouseDownEvent, ScrollHandle, Window,
};
use mimir_proto::{AgentPart, AgentTurn, PaneId};
use rust_i18n::t;

pub mod command_text;

pub use command_text::{shown_exactly, COMMAND_SHOWN};

use crate::ai_page::as_data;
use crate::page::{self, Tone};
use crate::shortcuts;
use crate::theme::{
    m, AgentState, LINE, MONO_FONT, ON_LAMP, PAD, PAD_SMALL, RADIUS, ROW_HEIGHT, SURFACE_RAISED,
    TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE, TEXT_SMALL, WAITING,
};

actions!(
    inbox,
    [
        /// Asks the owner to take the inbox away.
        Close,
        /// Moves to the next entry.
        Next,
        /// Moves to the entry before.
        Previous,
        /// Goes to the pane of the entry, as a click does.
        Choose,
    ]
);

const KEY_CONTEXT: &str = "Inbox";
/// Above and below the text of a row, so that a row with one line of text
/// is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;

/// Registers the key bindings of the inbox. They apply only while the
/// inbox has the keyboard, so the arrow keys in a pane stay input for its
/// program.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("down", Next, Some(KEY_CONTEXT)),
        KeyBinding::new("up", Previous, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Choose, Some(KEY_CONTEXT)),
    ]);
}

/// One agent that waits, as its owner knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxEntry {
    pub pane: PaneId,
    /// What the agent is called, e.g. "Claude Code".
    pub agent: String,
    /// The label of the pane's host, or the word for this machine.
    pub host: String,
    /// The directory the agent works in, if the host told.
    pub directory: Option<String>,
    pub call: InboxCall,
    /// What the checking hook decided for the agent, in fixed words: that
    /// Claude Code asks because of Mimir, with the rule ("Hooks prüfen
    /// (PreToolUse)"). `None` where it decided nothing that stands now.
    pub check: Option<String>,
}

/// What the agent called last, as far as the inbox may show it.
#[derive(Clone, PartialEq, Eq)]
pub enum InboxCall {
    /// The pane is isolated: nothing of its session is shown.
    Isolated,
    /// The session has not been read yet, or shows no tool call.
    Unknown,
    /// A tool, and on what it was called: for Bash the command. `on` is
    /// the text as the agent wrote it, not cleaned; it reaches the screen
    /// only through [`InboxCall::command_shown`].
    Tool { name: String, on: String },
}

impl InboxCall {
    /// The command as the entry shows it ([`shown_exactly`]); `None` where
    /// the entry shows none.
    pub fn command_shown(&self) -> Option<String> {
        match self {
            InboxCall::Tool { on, .. } => Some(shown_exactly(on)),
            InboxCall::Isolated | InboxCall::Unknown => None,
        }
    }
}

/// The last tool the agent called in a session, and what on, as the
/// session says it: the newest first, whatever came after it. What it was
/// called on is not cleaned ([`InboxCall::Tool`]).
pub fn last_tool(turns: Vec<AgentTurn>) -> Option<(String, String)> {
    turns
        .into_iter()
        .rev()
        .filter(|turn| !turn.from_user)
        .find_map(|turn| {
            turn.parts.into_iter().rev().find_map(|part| match part {
                AgentPart::Tool { name, on } => Some((name, on.into_string())),
                AgentPart::Text { .. } => None,
            })
        })
}

impl fmt::Debug for InboxCall {
    // What an agent ran is its data: printing an entry shows how long the
    // command is and nothing of it, so that it reaches no log by the way
    // of a message that is printed.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InboxCall::Isolated => write!(formatter, "Isolated"),
            InboxCall::Unknown => write!(formatter, "Unknown"),
            InboxCall::Tool { name, on } => {
                write!(formatter, "Tool({name}, {} bytes)", on.len())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxEvent {
    /// The user wants to work in the pane of this entry.
    Chosen(PaneId),
    /// The user wants the inbox gone.
    Closed,
}

pub struct Inbox {
    /// The oldest wait first.
    entries: Vec<InboxEntry>,
    /// The entry the keyboard is on.
    cursor: usize,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<InboxEvent> for Inbox {}

impl Inbox {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            entries: Vec::new(),
            cursor: 0,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// The entries, the oldest wait first.
    pub fn entries(&self) -> &[InboxEntry] {
        &self.entries
    }

    /// The pane of the entry the keyboard is on, if there is an entry.
    pub fn cursor(&self) -> Option<PaneId> {
        self.entries.get(self.cursor).map(|entry| entry.pane)
    }

    /// Replaces the entries. The keyboard stays on the entry it was on as
    /// long as that one is there: a list that changes under the user does
    /// not move the choice to someone else.
    pub fn set_entries(&mut self, entries: Vec<InboxEntry>, cx: &mut Context<Self>) {
        if self.entries == entries {
            return;
        }
        let on = self.cursor();
        self.cursor = on
            .and_then(|pane| entries.iter().position(|entry| entry.pane == pane))
            .unwrap_or_else(|| self.cursor.min(entries.len().saturating_sub(1)));
        self.entries = entries;
        cx.notify();
    }

    /// Puts the keyboard on the longest wait, as when the inbox is opened.
    pub fn to_first(&mut self, cx: &mut Context<Self>) {
        if self.cursor != 0 {
            self.cursor = 0;
            self.scroll.scroll_to_item(0);
            cx.notify();
        }
    }

    fn move_cursor(&mut self, to: usize, cx: &mut Context<Self>) {
        if to < self.entries.len() && to != self.cursor {
            self.cursor = to;
            self.scroll.scroll_to_item(to);
            cx.notify();
        }
    }

    fn next(&mut self, _: &Next, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(self.cursor + 1, cx);
    }

    fn previous(&mut self, _: &Previous, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = self.cursor.checked_sub(1) {
            self.move_cursor(to, cx);
        }
    }

    fn choose(&mut self, _: &Choose, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.cursor() {
            cx.emit(InboxEvent::Chosen(pane));
        }
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InboxEvent::Closed);
    }

    /// The band: the name of the inbox, and the way out.
    fn band(cx: &Context<Self>) -> Div {
        let close = div()
            .id("inbox-close")
            .debug_selector(|| "inbox-close".into())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, event: &MouseDownEvent, window, cx| {
                    // Where the keyboard goes from here is up to the owner.
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count <= 1 {
                        cx.emit(InboxEvent::Closed);
                    }
                }),
            );
        let close = page::button_look(close, Tone::Plain, false)
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(t!("inbox.close").into_owned());
        page::band()
            .debug_selector(|| "inbox-band".into())
            .child(
                page::band_title(t!("inbox.title").into_owned())
                    .debug_selector(|| "inbox-title".into()),
            )
            .child(close)
    }

    /// One entry. The one the keyboard is on has its frame in the colour
    /// of text while the inbox has the keyboard.
    fn entry(&self, index: usize, focused: bool, cx: &Context<Self>) -> impl IntoElement {
        let entry = &self.entries[index];
        let pane = entry.pane;
        let number = pane.0;
        // The agent in the lamp's tile: it waits.
        let agent = div()
            .debug_selector(move || format!("inbox-agent-{number}"))
            .flex_none()
            .whitespace_nowrap()
            .px(m(PAD_SMALL))
            .rounded(m(RADIUS))
            .bg(rgb(WAITING))
            .text_color(rgb(ON_LAMP))
            .font_weight(FontWeight::BOLD)
            .child(format!(
                "{} {}",
                AgentState::Waiting.mark(),
                as_data(&entry.agent)
            ));
        let host = div()
            .debug_selector(move || format!("inbox-host-{number}"))
            .min_w_0()
            .text_color(rgb(TEXT))
            .child(as_data(&entry.host));
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(m(PAD))
            .child(agent)
            .child(host);
        let directory = entry.directory.as_deref().map(|directory| {
            div()
                .debug_selector(move || format!("inbox-directory-{number}"))
                .min_w_0()
                .text_color(rgb(TEXT_MUTED))
                .child(as_data(directory))
        });
        // Why Claude Code asks, where Mimir made it ask: fixed words.
        let check = entry.check.as_deref().map(|check| {
            div()
                .debug_selector(move || format!("inbox-check-{number}"))
                .min_w_0()
                .text_color(rgb(TEXT))
                .child(check.to_owned())
        });
        let command = entry.call.command_shown().unwrap_or_default();
        let call = match &entry.call {
            InboxCall::Isolated => div()
                .debug_selector(move || format!("inbox-isolated-{number}"))
                .text_color(rgb(TEXT_FAINT))
                .child(t!("inbox.isolated").into_owned()),
            InboxCall::Unknown => div()
                .debug_selector(move || format!("inbox-no-call-{number}"))
                .text_color(rgb(TEXT_FAINT))
                .child(t!("inbox.no_call").into_owned()),
            InboxCall::Tool { name, .. } => div()
                .flex()
                .items_start()
                .gap(m(PAD))
                .child(
                    div()
                        .debug_selector(move || format!("inbox-tool-{number}"))
                        .flex_none()
                        .text_color(rgb(TEXT_MUTED))
                        .child(as_data(name)),
                )
                .child(
                    // The command as it is, on as many lines as it takes.
                    div()
                        .debug_selector(move || format!("inbox-command-{number}"))
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb(TEXT))
                        .child(command),
                ),
        };
        let on_cursor = focused && index == self.cursor;
        let inner = div()
            .px(m(PAD - 1.))
            .py(m(ROW_INSET + PAD_SMALL - 1.))
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .border_1()
            .border_color(page::outline(on_cursor))
            .child(head)
            .children(directory)
            .children(check)
            .child(call);
        div()
            .id(("inbox-entry", index))
            .debug_selector(move || format!("inbox-entry-{number}"))
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(rgb(LINE))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(SURFACE_RAISED)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The keyboard goes to the pane, not into the inbox on
                    // the way.
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count <= 1 {
                        if let Some(index) = this.entries.iter().position(|e| e.pane == pane) {
                            this.cursor = index;
                        }
                        cx.emit(InboxEvent::Chosen(pane));
                    }
                }),
            )
            .child(inner)
    }

    /// The keys of the inbox, at its foot.
    fn foot() -> Div {
        let pair = |keys: &str, words: String| {
            div()
                .flex()
                .items_center()
                .gap(m(PAD_SMALL))
                .child(page::keys(&shortcuts::display(keys)))
                .child(words)
        };
        div()
            .debug_selector(|| "inbox-foot".into())
            .flex_none()
            .w_full()
            .px(m(PAD))
            .py(m(ROW_INSET))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(m(2. * PAD))
            .gap_y(m(PAD_SMALL))
            .border_t_1()
            .border_color(rgb(LINE))
            .text_size(m(TEXT_SMALL))
            .text_color(rgb(TEXT_FAINT))
            .child(pair("enter", t!("inbox.key_choose").into_owned()))
            .child(pair("escape", t!("inbox.key_close").into_owned()))
    }
}

impl Focusable for Inbox {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Inbox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let list = div()
            .id("inbox-entries")
            .debug_selector(|| "inbox-entries".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        let list = if self.entries.is_empty() {
            list.child(
                page::note(t!("inbox.empty").into_owned())
                    .debug_selector(|| "inbox-empty".into())
                    .px(m(PAD))
                    .py(m(PAD)),
            )
        } else {
            let view: &Context<Self> = cx;
            list.children((0..self.entries.len()).map(|index| self.entry(index, focused, view)))
        };
        // No background: see the module documentation.
        div()
            .debug_selector(|| "inbox".into())
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::previous))
            .on_action(cx.listener(Self::choose))
            // The hairline between the panes and the inbox.
            .border_l_1()
            .border_color(rgb(LINE))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(Self::band(cx))
            .child(list)
            .child(Self::foot())
    }
}
