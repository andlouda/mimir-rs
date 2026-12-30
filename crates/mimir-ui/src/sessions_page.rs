//! The page "Sessions" (docs/SPEC.md, "Seite Sitzungen: frühere Sitzungen
//! fortsetzen"): the earlier sessions of Claude Code on one machine, and
//! the one action that resumes one.
//!
//! # What the page is for
//!
//! - **It shows, and decides nothing.** The owner fills in what the core
//!   answered ([`Listing`]); what the user wants comes out as a
//!   [`SessionsPageEvent`]. The page never builds a command, never names a
//!   path to anybody and never talks to a host: "resume" names the session
//!   as the core listed it, and the core reads and checks everything again.
//! - **Everything in a row is data.** The directory and the last thing the
//!   user typed were read out of a session file on a host
//!   ([`directory_text`], [`prompt_text`]): what does not show, or turns
//!   the writing around, never reaches the screen as it is, and a long text
//!   is cut.
//! - **Nothing is kept.** The page holds the last answer and drops it with
//!   itself. It asks when it is opened, when a machine is chosen and on
//!   "Read again"; it has no timer.
//! - **An empty page says what is missing and how to get there**
//!   ([`Empty`]).
//!
//! # The look
//!
//! Built like the page "Known hosts" ([`crate::known_hosts_page`]): the
//! band with the name, "Read again" and the way back; under it the machines
//! to choose from, then the sessions, the newest first. A session is two
//! lines that belong together: when it was changed last, the pane that
//! shows it, and where it ran, with "Resume" at the end of the line; under
//! it, quieter, the last thing the user typed there, and the line that
//! "Resume" will run. Where the core says that the pane of a session must
//! begin isolated ([`mimir_proto::PastSession::resume_isolated`]), the
//! action reads "Resume, isolated" and a line says why; the page decides
//! nothing about that. Below the sessions stand the panes that run or ran
//! isolated, as documentation. The lines are cut at the edge, never wrapped
//! apart, so the page reads the same in a narrow window and in a wide one.
//!
//! How wide the page gets, what stands beside what and the way from section
//! to section come from [`crate::page_layout`] (docs/UI-SEITEN.md). The main
//! part is a table, so the section that is read stands in the bar under the
//! band at every width; the notes stand in the rail where the page is very
//! wide, else under the list.
//!
//! # The keyboard
//!
//! Tab walks everything that can be pressed, in the order it is read. Up
//! and Down go from session to session. Enter and Space press what has the
//! keyboard: on a session that resumes it. The page keys scroll, with Ctrl
//! they go from section to section; Escape leaves the page.

use std::collections::HashMap;

use gpui::{
    actions, div, point, prelude::*, px, rgb, AnyElement, App, Context, Div, EventEmitter,
    FocusHandle, Focusable, KeyBinding, MouseButton, MouseDownEvent, ScrollHandle, SharedString,
    Stateful, Window,
};
use mimir_proto::PastSession;
use rust_i18n::t;

use crate::page::{self, Tone};
use crate::page_layout::{self, LaidOut, PageLayout, READING_WIDTH};
use crate::theme::{
    self, m, INDENT, MONO_FONT, PAD, PAD_SMALL, ROW_HEIGHT, SURFACE_RAISED, TEXT, TEXT_LINE,
    TEXT_MUTED, TEXT_SIZE,
};

mod records;
mod rows;
mod running;
mod words;

pub use records::{RecordLine, Records};
use rows::block;
pub use words::{
    changed_text, directory_text, line_text, prompt_text, Asked, Empty, Listing, Machine, Running,
    SessionsPageEvent,
};

actions!(
    sessions_page,
    [
        /// Goes back to the panes.
        Close,
        /// Gives the keyboard to the next control.
        FocusNext,
        /// Gives the keyboard to the one before.
        FocusPrevious,
        /// Does what a click on the action with the keyboard does.
        Press,
        /// Gives the keyboard to the session above.
        RowUp,
        /// Gives the keyboard to the session below.
        RowDown,
        /// Scrolls the page up by what the window shows of it.
        PageUp,
        /// Scrolls the page down by what the window shows of it.
        PageDown,
    ]
);

const KEY_CONTEXT: &str = "SessionsPage";
const CONTROL_CONTEXT: &str = "SessionsControl";
/// When a session was changed last: 12 cells, `2026-12-03` has ten.
const WHEN_COLUMN: f32 = INDENT * 6.;
/// The pane that shows a session: 10 cells, "Pane 1234" has nine.
const PANE_COLUMN: f32 = INDENT * 5.;

/// Registers the key bindings of the page. They only apply while the page
/// has the keyboard.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("space", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("up", RowUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", RowDown, Some(KEY_CONTEXT)),
        KeyBinding::new("pageup", PageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("pagedown", PageDown, Some(KEY_CONTEXT)),
    ]);
    cx.bind_keys(page_layout::keys(KEY_CONTEXT));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    Again,
    Back,
    /// The machine at this place in the choice.
    Machine(usize),
    /// "Resume" at the session in this row.
    Row(usize),
    /// "Go to the pane" at the running session in this row.
    Running(usize),
    /// The two answers to what the page asks.
    Yes,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Close,
    Again,
    Choose(usize),
    Resume(usize),
    GoTo(usize),
    /// The user's yes and no to what the page asks.
    Confirm,
    Cancel,
}

/// The page "Sessions". See the module documentation.
pub struct SessionsPage {
    machines: Vec<Machine>,
    /// The place of the chosen machine in `machines`.
    chosen: usize,
    listing: Listing,
    /// The sessions that run in panes right now, as the owner said last.
    running: Vec<Running>,
    /// The panes that run or ran isolated, as the core said last.
    records: Records,
    /// What the page asks the user right now, under the row it is about.
    asked: Option<Asked>,
    handles: HashMap<Stop, FocusHandle>,
    order: Vec<Stop>,
    place: HashMap<Stop, usize>,
    placed: usize,
    reveal: Option<Stop>,
    /// The sections of the page and the room it has ([`page_layout`]).
    layout: PageLayout,
    scroll: ScrollHandle,
    rail_scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<SessionsPageEvent> for SessionsPage {}

impl LaidOut for SessionsPage {
    fn page_layout(&mut self) -> &mut PageLayout {
        &mut self.layout
    }
}

impl SessionsPage {
    /// The page for these machines, the first of which is chosen. The owner
    /// asks the core for its sessions; until the answer the page says that
    /// it waits. Without a machine it is this machine's.
    pub fn new(machines: Vec<Machine>, cx: &mut Context<Self>) -> Self {
        let machines = if machines.is_empty() {
            vec![Machine::this()]
        } else {
            machines
        };
        let scroll = ScrollHandle::new();
        Self {
            machines,
            chosen: 0,
            listing: Listing::Asking,
            running: Vec::new(),
            records: Records::Asking,
            asked: None,
            handles: HashMap::new(),
            order: Vec::new(),
            place: HashMap::new(),
            placed: 0,
            reveal: None,
            layout: PageLayout::new(&scroll),
            scroll,
            rail_scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// The machines to choose from.
    pub fn machines(&self) -> &[Machine] {
        &self.machines
    }

    /// The machine whose sessions are shown.
    pub fn machine(&self) -> &Machine {
        &self.machines[self.chosen]
    }

    /// The machines as they are now. The chosen one stays chosen if it is
    /// still among them; else the first is, and nothing of the machine that
    /// went is shown any more (`true`: the owner asks for the first one).
    pub fn set_machines(&mut self, machines: Vec<Machine>, cx: &mut Context<Self>) -> bool {
        let machines = if machines.is_empty() {
            vec![Machine::this()]
        } else {
            machines
        };
        let before = self.machine().profile.clone();
        let kept = machines
            .iter()
            .position(|machine| machine.profile == before);
        self.machines = machines;
        self.chosen = kept.unwrap_or(0);
        if kept.is_none() {
            self.listing = Listing::Asking;
        }
        cx.notify();
        kept.is_none()
    }

    /// What the core said of the sessions of `profile`. An answer for
    /// another machine than the chosen one came too late and is dropped.
    pub fn set_listing(&mut self, profile: Option<&str>, listing: Listing, cx: &mut Context<Self>) {
        if self.machine().profile.as_deref() != profile {
            return;
        }
        self.listing = listing;
        // The rows are others now: a question about one of them is over.
        self.asked = None;
        cx.notify();
    }

    pub fn listing(&self) -> &Listing {
        &self.listing
    }

    /// The sessions that run in panes right now, in the order of the
    /// sidebar. The owner says them anew whenever the sidebar changes.
    pub fn set_running(&mut self, running: Vec<Running>, cx: &mut Context<Self>) {
        if self.running != running {
            self.running = running;
            cx.notify();
        }
    }

    pub fn running(&self) -> &[Running] {
        &self.running
    }

    /// Whether an earlier session stands in the list below: one whose pane
    /// is among the sessions that run stands above, once.
    fn listed_below(&self, session: &PastSession) -> bool {
        !session
            .pane
            .is_some_and(|pane| self.running.iter().any(|running| running.pane == pane))
    }

    /// The rows of the earlier sessions that are shown, by their place in
    /// the answer of the core.
    fn rows_below(&self) -> Vec<usize> {
        let sessions = self.sessions();
        (0..sessions.len())
            .filter(|row| self.listed_below(&sessions[*row]))
            .collect()
    }

    /// What the page asks the user right now.
    pub fn asked(&self) -> Option<Asked> {
        self.asked
    }

    /// The sessions the page shows, in their order.
    pub fn sessions(&self) -> &[PastSession] {
        match &self.listing {
            Listing::Answered {
                connected: true,
                readable: true,
                sessions,
                ..
            } => sessions,
            _ => &[],
        }
    }

    /// Why no session is shown, if the core has answered and there is none.
    pub fn empty(&self) -> Option<Empty> {
        match &self.listing {
            Listing::Answered {
                connected: false, ..
            } => Some(Empty::NotConnected),
            Listing::Answered {
                readable: false, ..
            } => Some(Empty::NotReadable),
            Listing::Answered { sessions, .. } if sessions.is_empty() => Some(Empty::NoSessions),
            _ => None,
        }
    }

    fn handle(&mut self, stop: Stop, cx: &mut Context<Self>) -> FocusHandle {
        self.handles
            .entry(stop)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    fn has_keyboard(&self, stop: Stop, window: &Window) -> bool {
        self.handles
            .get(&stop)
            .is_some_and(|handle| handle.is_focused(window))
    }

    fn focused_stop(&self, window: &Window) -> Option<Stop> {
        self.order
            .iter()
            .copied()
            .find(|stop| self.has_keyboard(*stop, window))
    }

    fn owns_keyboard(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
            || self
                .handles
                .values()
                .any(|handle| handle.is_focused(window))
    }

    fn focus_stop(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        self.handle(stop, cx).focus(window, cx);
        self.reveal = Some(stop);
        cx.notify();
    }

    /// The first stop the keyboard goes to: the newest session, or the way
    /// back where there is none.
    fn first_stop(&self) -> Stop {
        match self.rows_below().first() {
            Some(row) => Stop::Row(*row),
            None if !self.running.is_empty() => Stop::Running(0),
            None => Stop::Back,
        }
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.order.len();
        if count == 0 {
            return;
        }
        let at = self
            .focused_stop(window)
            .and_then(|stop| self.order.iter().position(|other| *other == stop));
        let place = |stop: &Stop| self.place.get(stop).copied();
        let landing = self
            .layout
            .take_landing()
            .and_then(|block| page_layout::landing_stop(&self.order, place, block, forward));
        let stop = match at {
            // After a jump to a section Tab goes on from there.
            _ if landing.is_some() => match landing {
                Some(stop) => stop,
                None => return,
            },
            Some(at) if forward => self.order[(at + 1) % count],
            Some(at) => self.order[(at + count - 1) % count],
            None => self.first_stop(),
        };
        self.focus_stop(stop, window, cx);
    }

    /// From session to session. From anything else Down goes to the newest
    /// session and Up to the oldest one shown.
    fn step_row(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Only the rows that are shown: a session that runs stands above.
        let rows = self.rows_below();
        let (Some(first), Some(last)) = (rows.first().copied(), rows.last().copied()) else {
            return;
        };
        let at = match self.focused_stop(window) {
            Some(Stop::Row(row)) => rows.iter().position(|shown| *shown == row),
            _ => None,
        };
        let row = match at {
            Some(at) if down => rows[(at + 1).min(rows.len() - 1)],
            Some(at) => rows[at.saturating_sub(1)],
            None if down => first,
            None => last,
        };
        self.focus_stop(Stop::Row(row), window, cx);
    }

    fn scroll_by(&mut self, down: f32, cx: &mut Context<Self>) {
        let offset = self.scroll.offset();
        self.scroll.set_offset(point(offset.x, offset.y - px(down)));
        cx.notify();
    }

    fn page_step(&self, window: &Window) -> f32 {
        let room = f32::from(self.scroll.bounds().size.height);
        let row = ROW_HEIGHT * theme::scale(window);
        (room - 2. * row).max(row)
    }

    fn pressed(&mut self, stop: Stop, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Close => cx.emit(SessionsPageEvent::Closed),
            Act::Again => {
                self.focus_stop(stop, window, cx);
                self.listing = Listing::Asking;
                cx.emit(SessionsPageEvent::ListRequested(
                    self.machine().profile.clone(),
                ));
            }
            Act::Choose(place) => {
                if place >= self.machines.len() {
                    return;
                }
                self.focus_stop(stop, window, cx);
                if place != self.chosen {
                    self.chosen = place;
                    // Nothing of the machine before is shown under the
                    // name of this one.
                    self.listing = Listing::Asking;
                    cx.emit(SessionsPageEvent::ListRequested(
                        self.machine().profile.clone(),
                    ));
                }
            }
            Act::Resume(row) => {
                let Some(session) = self.sessions().get(row) else {
                    return;
                };
                // A line that runs at once is not started unread: where the
                // row could not show it, the page asks first. Going to a
                // pane that shows the session runs nothing.
                if session.pane.is_none() && line_text(session).is_none() {
                    self.ask(Asked::Resume(row), window, cx);
                    return;
                }
                self.emit_resume(row, cx);
            }
            Act::GoTo(row) => {
                if let Some(running) = self.running.get(row) {
                    cx.emit(SessionsPageEvent::PaneRequested(running.pane));
                }
            }
            Act::Confirm => {
                if let Some(Asked::Resume(row)) = self.asked.take() {
                    self.emit_resume(row, cx);
                }
            }
            Act::Cancel => {
                let Some(Asked::Resume(row)) = self.asked.take() else {
                    return;
                };
                self.focus_stop(Stop::Row(row), window, cx);
            }
        }
        cx.notify();
    }

    /// Asks the user, under the row it is about, with the keyboard on the
    /// no: who is typing when the question appears does not say yes.
    fn ask(&mut self, asked: Asked, window: &mut Window, cx: &mut Context<Self>) {
        self.asked = Some(asked);
        self.focus_stop(Stop::No, window, cx);
    }

    fn emit_resume(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(session) = self.sessions().get(row) else {
            return;
        };
        let wish = SessionsPageEvent::ResumeRequested {
            profile: self.machine().profile.clone(),
            project: session.project.clone(),
            session: session.session.clone(),
            pane: session.pane,
        };
        cx.emit(wish);
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(SessionsPageEvent::Closed);
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step(true, window, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step(false, window, cx);
    }

    fn row_up(&mut self, _: &RowUp, window: &mut Window, cx: &mut Context<Self>) {
        self.step_row(false, window, cx);
    }

    fn row_down(&mut self, _: &RowDown, window: &mut Window, cx: &mut Context<Self>) {
        self.step_row(true, window, cx);
    }

    fn page_up(&mut self, _: &PageUp, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(-self.page_step(window), cx);
    }

    fn page_down(&mut self, _: &PageDown, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(self.page_step(window), cx);
    }

    /// Brings the stop that got the keyboard into view, and sees to it that
    /// the keyboard is on something that is shown.
    fn settle_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(stop) = self.reveal.take() {
            match self.place.get(&stop) {
                Some(0) => self.scroll.set_offset(point(px(0.), px(0.))),
                Some(block) => self.scroll.scroll_to_item(*block),
                None => {}
            }
        }
        if !self.owns_keyboard(window) || self.focused_stop(window).is_some() {
            return;
        }
        let arrives = self.focus_handle.is_focused(window);
        // The user went to a section: Tab leads on from there.
        if arrives && self.layout.has_landing() {
            return;
        }
        // Where the keyboard arrives it goes to the newest session. Where
        // what it was on is gone it goes to the way back and nowhere else: a
        // stray Enter then leaves the page and resumes no other session.
        let stop = if arrives {
            self.first_stop()
        } else {
            Stop::Back
        };
        let handle = self.handle(stop, cx);
        window.defer(cx, move |window, cx| handle.focus(window, cx));
    }

    /// Starts a section with the block that is added next: its name in the
    /// bar of the sections and on the page. The first section stands under
    /// the bar with the room its rule needs and no more. No section of this
    /// page has a mark: how many sessions run stands in the name of the
    /// first, and a mark would only say it a second time.
    fn begin_section(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        selector: &'static str,
        title: String,
    ) {
        let first = blocks.is_empty();
        self.layout.section(title.clone(), blocks.len());
        let head = page::section(title)
            .when(first, |head| {
                head.mt(m(crate::page_parts::FIRST_SECTION_GAP))
            })
            .debug_selector(move || selector.into());
        self.push(blocks, block().child(head));
    }

    /// Adds a block to the page. The stops built since the last one are in
    /// it.
    fn push(&mut self, blocks: &mut Vec<AnyElement>, block: impl IntoElement) {
        let index = blocks.len();
        for stop in &self.order[self.placed..] {
            self.place.insert(*stop, index);
        }
        self.placed = self.order.len();
        blocks.push(block.into_any_element());
    }

    fn button(
        &mut self,
        (stop, act): (Stop, Act),
        selector: String,
        label: String,
        tone: Tone,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.order.push(stop);
        let handle = self.handle(stop, cx);
        let action = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .track_focus(&handle)
            .key_context(CONTROL_CONTEXT)
            .on_action(cx.listener(move |this, _: &Press, window, cx| {
                this.pressed(stop, act, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    // The second click of a double click is no second wish.
                    if event.click_count <= 1 {
                        this.pressed(stop, act, window, cx);
                    }
                }),
            );
        page::button_look(action, tone, handle.is_focused(window))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(label)
    }

    fn band(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let again = self.button(
            (Stop::Again, Act::Again),
            "sessions-again".into(),
            t!("sessions.again").into_owned(),
            Tone::Plain,
            window,
            cx,
        );
        let back = self.button(
            (Stop::Back, Act::Close),
            "sessions-back".into(),
            t!("sessions.back").into_owned(),
            Tone::Plain,
            window,
            cx,
        );
        self.placed = self.order.len();
        page::band()
            .debug_selector(|| "sessions-band".into())
            .child(page::band_title(t!("sessions.title").into_owned()))
            .child(again)
            .child(back)
    }
}

impl Focusable for SessionsPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SessionsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.order.clear();
        self.place.clear();
        self.placed = 0;
        self.layout.begin();
        let step = self.layout.step(window);

        // The order of building is the order of reading, and so the order
        // of Tab: the band, the sessions that run, the machines, the
        // earlier sessions.
        let band = self.band(window, cx);
        let mut blocks = Vec::new();
        self.running_blocks(&mut blocks, window, cx);
        let earlier = t!("sessions.earlier_title").into_owned();
        self.begin_section(&mut blocks, "sessions-earlier", earlier);
        let machines = self.machine_choice(window, cx);
        self.push(&mut blocks, block().mt(m(PAD_SMALL)).child(machines));
        self.word_blocks(&mut blocks);
        self.all_isolated_block(&mut blocks);
        self.session_blocks(&mut blocks, window, cx);
        self.record_blocks(&mut blocks);
        let notes = Self::notes();
        let rail = if step.notes_beside() {
            Some(self.rail(notes))
        } else {
            self.push(&mut blocks, block().mt(m(2. * PAD)).child(page::rule()));
            for note in notes {
                let note = note.max_w(m(READING_WIDTH));
                self.push(&mut blocks, block().mt(m(PAD)).child(note));
            }
            None
        };
        self.settle_keyboard(window, cx);

        // Only the main part scrolls, and its blocks are its only children:
        // the scroll handle counts them the way `place` does.
        let bar = self
            .layout
            .has_sections()
            .then(|| page_layout::section_bar("sessions-section-bar", &self.layout, cx));
        let main = page_layout::main_part("sessions-main", &self.scroll, page::MAIN_MAX_WIDTH)
            .py(m(PAD))
            .children(blocks);
        let below = page_layout::body(main, rail.map(IntoElement::into_any_element));

        page_layout::with_keys(div(), cx)
            .debug_selector(|| "sessions-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::row_up))
            .on_action(cx.listener(Self::row_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_any_mouse_down(cx.listener(|this, _, window, _| {
                // A click beside the controls leaves the keyboard where it
                // is.
                if this.owns_keyboard(window) {
                    window.prevent_default();
                }
            }))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(band)
            .children(bar)
            .child(below)
            .child(self.layout.measure(step, cx))
    }
}
