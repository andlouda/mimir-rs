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
//! it, quieter, the last thing the user typed there. The lines are cut at
//! the edge, never wrapped apart, so the page reads the same in a narrow
//! window and in a wide one. The notes stand in the rail beside the list
//! where the window is wide ([`page::is_wide`]), else under it.
//!
//! # The keyboard
//!
//! Tab walks everything that can be pressed, in the order it is read. Up
//! and Down go from session to session. Enter and Space press what has the
//! keyboard: on a session that resumes it. The page keys scroll, Escape
//! leaves the page.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    actions, div, point, prelude::*, px, rgb, AnyElement, App, Context, Div, EventEmitter,
    FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, MouseDownEvent, ScrollHandle,
    SharedString, Stateful, Window,
};
use mimir_proto::{PaneId, PastSession, MAX_PAST_PROMPT_CHARS};
use rust_i18n::t;

use crate::agent_panel::cleaned;
use crate::ai_page::{as_data, utc_day};
use crate::page::{self, Tone};
use crate::sidebar::session_age_text;
use crate::theme::{
    self, m, INDENT, MONO_FONT, PAD, PAD_SMALL, ROW_HEIGHT, SURFACE_RAISED, TEXT, TEXT_FAINT,
    TEXT_LINE, TEXT_MUTED, TEXT_SIZE,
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
/// How wide a sentence that explains gets at most.
const PROSE_WIDTH: f32 = INDENT * 36.;
/// When a session was changed last: 12 cells, `2026-12-03` has ten.
const WHEN_COLUMN: f32 = INDENT * 6.;
/// The pane that shows a session: 10 cells, "Pane 1234" has nine.
const PANE_COLUMN: f32 = INDENT * 5.;
/// After how long a session is told by its day and not by its age.
const DAYS_AS_AGE: u64 = 30;
/// The most parts of a directory a row shows: the last ones.
const DIRECTORY_PARTS: usize = 4;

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
}

/// A machine whose sessions the page can list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// The id of its SSH profile; `None` for this machine.
    pub profile: Option<String>,
    /// What the user calls it: the label of the profile. Empty for this
    /// machine, which the page names itself.
    pub label: String,
}

impl Machine {
    /// This machine.
    pub fn this() -> Self {
        Self {
            profile: None,
            label: String::new(),
        }
    }
}

/// What the core said of the sessions of the chosen machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// The core has not answered yet.
    Asking,
    /// Its answer, and the time of this machine when it came, in
    /// milliseconds since the Unix epoch.
    Answered {
        connected: bool,
        readable: bool,
        sessions: Vec<PastSession>,
        more: u32,
        now_ms: u64,
    },
    /// The core refused, in its words.
    Refused(String),
}

/// Why the page shows no session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Empty {
    /// No connection to the host stands: a pane there brings it.
    NotConnected,
    /// The host lets no files be read.
    NotReadable,
    /// Claude Code has kept no session there yet.
    NoSessions,
}

/// What the page asks of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionsPageEvent {
    /// The user wants back to the panes.
    Closed,
    /// The sessions of this machine are wanted from the core: the page was
    /// told to read again, or another machine was chosen.
    ListRequested(Option<String>),
    /// The user wants this session resumed. `pane` is the pane that shows
    /// it already, if the core named one.
    ResumeRequested {
        profile: Option<String>,
        project: String,
        session: String,
        pane: Option<PaneId>,
    },
}

/// Where a session ran, as a row shows it: the path as data
/// ([`as_data`]), and of a long one "…/" and its last
/// [`DIRECTORY_PARTS`] parts. `None` for a directory the core did not
/// read, and for one that is not an absolute path.
pub fn directory_text(session: &PastSession) -> Option<String> {
    let directory = session.directory.as_deref()?;
    if !directory.starts_with('/') {
        return None;
    }
    let parts: Vec<&str> = directory.split('/').filter(|part| !part.is_empty()).collect();
    let shown = if parts.len() > DIRECTORY_PARTS {
        format!("…/{}", parts[parts.len() - DIRECTORY_PARTS..].join("/"))
    } else {
        directory.to_owned()
    };
    Some(as_data(&shown))
}

/// The last thing the user typed in a session, as a row shows it: cleaned
/// as the agent panel cleans every text of a session ([`cleaned`]), on one
/// line, and cut after [`MAX_PAST_PROMPT_CHARS`] characters with the sign
/// of a cut. `None` where the core read none, or nothing of it shows.
pub fn prompt_text(session: &PastSession) -> Option<String> {
    let said = session.last_prompt.as_ref()?.as_str();
    // No more of a long text is walked through than is shown.
    let head: String = said.chars().take(4 * MAX_PAST_PROMPT_CHARS).collect();
    let clean = cleaned(&head);
    let mut line = String::new();
    let mut kept = 0;
    for word in clean.split_whitespace() {
        // A blank between two words, none before the first.
        let gap = kept > 0;
        for character in std::iter::once(' ')
            .filter(move |_| gap)
            .chain(word.chars())
        {
            if kept == MAX_PAST_PROMPT_CHARS {
                line.push('…');
                return Some(line);
            }
            line.push(character);
            kept += 1;
        }
    }
    (!line.is_empty()).then_some(line)
}

/// When a session was changed last, coarsely: its age in minutes, hours or
/// days for [`DAYS_AS_AGE`] days, its day after that. The clock of a host
/// may be ahead of this machine's: a change in the future was "just now".
pub fn changed_text(modified_ms: u64, now_ms: u64) -> String {
    let age = Duration::from_millis(now_ms.saturating_sub(modified_ms));
    if age < Duration::from_secs(60) {
        t!("sessions.just_now").into_owned()
    } else if age < Duration::from_secs(DAYS_AS_AGE * 24 * 60 * 60) {
        t!("sessions.ago", age = session_age_text(age)).into_owned()
    } else {
        utc_day(modified_ms)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    Again,
    Back,
    /// The machine at this place in the choice.
    Machine(usize),
    /// "Resume" at the session in this row.
    Row(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Close,
    Again,
    Choose(usize),
    Resume(usize),
}

/// The page "Sessions". See the module documentation.
pub struct SessionsPage {
    machines: Vec<Machine>,
    /// The place of the chosen machine in `machines`.
    chosen: usize,
    listing: Listing,
    handles: HashMap<Stop, FocusHandle>,
    order: Vec<Stop>,
    place: HashMap<Stop, usize>,
    placed: usize,
    reveal: Option<Stop>,
    scroll: ScrollHandle,
    rail_scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<SessionsPageEvent> for SessionsPage {}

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
        Self {
            machines,
            chosen: 0,
            listing: Listing::Asking,
            handles: HashMap::new(),
            order: Vec::new(),
            place: HashMap::new(),
            placed: 0,
            reveal: None,
            scroll: ScrollHandle::new(),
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
    pub fn set_listing(
        &mut self,
        profile: Option<&str>,
        listing: Listing,
        cx: &mut Context<Self>,
    ) {
        if self.machine().profile.as_deref() != profile {
            return;
        }
        self.listing = listing;
        cx.notify();
    }

    pub fn listing(&self) -> &Listing {
        &self.listing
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
        if self.sessions().is_empty() {
            Stop::Back
        } else {
            Stop::Row(0)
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
        let stop = match at {
            Some(at) if forward => self.order[(at + 1) % count],
            Some(at) => self.order[(at + count - 1) % count],
            None => self.first_stop(),
        };
        self.focus_stop(stop, window, cx);
    }

    /// From session to session. From anything else Down goes to the newest
    /// session and Up to the oldest one shown.
    fn step_row(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.sessions().len();
        if count == 0 {
            return;
        }
        let row = match self.focused_stop(window) {
            Some(Stop::Row(row)) if down => (row + 1).min(count - 1),
            Some(Stop::Row(row)) => row.saturating_sub(1),
            _ if down => 0,
            _ => count - 1,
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
                let wish = SessionsPageEvent::ResumeRequested {
                    profile: self.machine().profile.clone(),
                    project: session.project.clone(),
                    session: session.session.clone(),
                    pane: session.pane,
                };
                cx.emit(wish);
            }
        }
        cx.notify();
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
        let stop = self.first_stop();
        let handle = self.handle(stop, cx);
        window.defer(cx, move |window, cx| handle.focus(window, cx));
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

    /// What a machine is called in the choice.
    fn machine_name(machine: &Machine) -> String {
        match machine.profile {
            None => t!("sessions.this_machine").into_owned(),
            Some(_) => as_data(&machine.label),
        }
    }

    /// The machines to choose from, side by side; what does not fit goes to
    /// the next line, whole. The chosen one is filled.
    fn machine_choice(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut choice = div()
            .debug_selector(|| "sessions-machines".into())
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD_SMALL));
        for place in 0..self.machines.len() {
            let chosen = place == self.chosen;
            let name = Self::machine_name(&self.machines[place]);
            let selector = if chosen {
                format!("sessions-machine-chosen-{place}")
            } else {
                format!("sessions-machine-{place}")
            };
            let tone = if chosen { Tone::Primary } else { Tone::Plain };
            let button = self.button(
                (Stop::Machine(place), Act::Choose(place)),
                selector,
                name,
                tone,
                window,
                cx,
            );
            choice = choice.child(button.max_w_full().overflow_hidden());
        }
        choice
    }

    /// The names of the columns of the first line of a session.
    fn column_heads() -> Div {
        block()
            .mt(m(PAD))
            .flex()
            .items_center()
            .gap(m(PAD))
            .child(page::cell(WHEN_COLUMN).child(page::column_head(
                t!("sessions.column_changed").into_owned(),
            )))
            .child(page::cell(PANE_COLUMN).child(page::column_head(
                t!("sessions.column_pane").into_owned(),
            )))
            .child(page::column_head(
                t!("sessions.column_directory").into_owned(),
            ))
    }

    /// One session: its line, and under it what was typed last.
    fn session_block(
        &mut self,
        row: usize,
        session: &PastSession,
        now_ms: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // A session a pane shows is not resumed a second time: its action
        // says where it leads.
        let label = match session.pane {
            Some(_) => t!("sessions.go_to_pane").into_owned(),
            None => t!("sessions.resume").into_owned(),
        };
        // The next step where the keyboard is.
        let tone = if self.has_keyboard(Stop::Row(row), window) {
            Tone::Primary
        } else {
            Tone::Plain
        };
        let resume = self.button(
            (Stop::Row(row), Act::Resume(row)),
            format!("sessions-resume-{row}"),
            label,
            tone,
            window,
            cx,
        );
        let when = page::cell(WHEN_COLUMN)
            .debug_selector(move || format!("sessions-when-{row}"))
            .truncate()
            .child(changed_text(session.modified_ms, now_ms));
        let pane = page::cell(PANE_COLUMN)
            .debug_selector(move || format!("sessions-pane-{row}"))
            .truncate()
            .text_color(rgb(TEXT))
            .children(
                session
                    .pane
                    .map(|pane| t!("sessions.in_pane", pane = pane.0).into_owned()),
            );
        let directory = match directory_text(session) {
            Some(directory) => div()
                .text_color(rgb(TEXT))
                .font_weight(FontWeight::BOLD)
                .child(directory),
            None => div()
                .text_color(rgb(TEXT_FAINT))
                .child(t!("sessions.directory_unread").into_owned()),
        }
        .debug_selector(move || format!("sessions-directory-{row}"))
        .flex_1()
        .min_w_0()
        .truncate();
        let first = div()
            .w_full()
            .flex()
            .items_center()
            .gap(m(PAD))
            .child(when)
            .child(pane)
            .child(directory)
            .child(resume);
        let prompt = match prompt_text(session) {
            Some(prompt) => div().child(prompt),
            None => div()
                .text_color(rgb(TEXT_FAINT))
                .child(t!("sessions.prompt_unread").into_owned()),
        }
        .debug_selector(move || format!("sessions-prompt-{row}"))
        .w_full()
        .min_w_0()
        .truncate()
        // Under the directory: the two columns before it hold nothing here.
        .pl(m(WHEN_COLUMN + PANE_COLUMN + 2. * PAD));
        block()
            .debug_selector(move || format!("sessions-row-{row}"))
            .mt(m(PAD_SMALL))
            .flex()
            .flex_col()
            .child(first)
            .child(prompt)
    }

    /// What stands where the sessions would: that the core is asked, why it
    /// refused, or what is missing and how to get there.
    fn word_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        let on_host = self.machine().profile.is_some();
        let (selector, words): (&'static str, Vec<String>) = match (&self.listing, self.empty()) {
            (Listing::Asking, _) => ("sessions-asking", vec![t!("sessions.asking").into_owned()]),
            (Listing::Refused(reason), _) => (
                "sessions-refused",
                vec![t!("sessions.refused", reason = as_data(reason)).into_owned()],
            ),
            (_, Some(Empty::NotConnected)) => (
                "sessions-not-connected",
                vec![
                    t!("sessions.not_connected").into_owned(),
                    t!("sessions.not_connected_way").into_owned(),
                ],
            ),
            (_, Some(Empty::NotReadable)) => (
                "sessions-not-readable",
                vec![
                    t!("sessions.not_readable").into_owned(),
                    if on_host {
                        t!("sessions.not_readable_host").into_owned()
                    } else {
                        t!("sessions.not_readable_here").into_owned()
                    },
                ],
            ),
            (_, Some(Empty::NoSessions)) => (
                "sessions-none",
                vec![
                    if on_host {
                        t!("sessions.none_host").into_owned()
                    } else {
                        t!("sessions.none_here").into_owned()
                    },
                    t!("sessions.none_way").into_owned(),
                ],
            ),
            (Listing::Answered { .. }, None) => return,
        };
        let mut words = words.into_iter();
        let first = said(words.next().unwrap_or_default())
            .text_color(rgb(TEXT))
            .debug_selector(move || selector.into());
        self.push(blocks, block().mt(m(PAD)).child(first));
        for more in words {
            self.push(blocks, block().mt(m(PAD_SMALL)).child(said(more)));
        }
    }

    fn session_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Listing::Answered { more, now_ms, .. } = &self.listing else {
            return;
        };
        let (more, now_ms) = (*more, *now_ms);
        let sessions = self.sessions().to_vec();
        if sessions.is_empty() {
            return;
        }
        self.push(blocks, Self::column_heads());
        for (row, session) in sessions.iter().enumerate() {
            let entry = self.session_block(row, session, now_ms, window, cx);
            self.push(blocks, entry);
        }
        if more > 0 {
            let older = said(t!("sessions.more", count = more).into_owned())
                .debug_selector(|| "sessions-more".into());
            self.push(blocks, block().mt(m(PAD)).child(older));
        }
    }

    /// The sentences that explain: what "Resume" does, where the list comes
    /// from, and what never happens.
    fn notes() -> Vec<Div> {
        vec![
            page::note_title(t!("sessions.note_resume_title").into_owned()),
            page::note(t!("sessions.note_resume").into_owned()),
            page::note_title(t!("sessions.note_list_title").into_owned()),
            page::note(t!("sessions.note_list").into_owned()),
            page::note(t!("sessions.note_clean").into_owned()),
        ]
    }

    fn rail(&self, notes: Vec<Div>) -> Stateful<Div> {
        page::rail()
            .id("sessions-rail")
            .debug_selector(|| "sessions-rail".into())
            .overflow_y_scroll()
            .track_scroll(&self.rail_scroll)
            .children(notes)
    }
}

/// A part of the main part that lies directly in it: as wide as the main
/// part, with its content kept away from the edges, and never squeezed when
/// the list is taller than the window.
fn block() -> Div {
    div().flex_none().w_full().px(m(PAD))
}

/// A sentence in the main part, no wider than can be read.
fn said(text: String) -> Div {
    page::note(text).max_w(m(PROSE_WIDTH))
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

        // The order of building is the order of reading, and so the order
        // of Tab: the band, the machines, the sessions.
        let band = self.band(window, cx);
        let mut blocks = Vec::new();
        let machines = self.machine_choice(window, cx);
        self.push(&mut blocks, block().child(machines));
        self.word_blocks(&mut blocks);
        self.session_blocks(&mut blocks, window, cx);
        let notes = Self::notes();
        let rail = if page::is_wide(window) {
            Some(self.rail(notes))
        } else {
            self.push(&mut blocks, block().mt(m(2. * PAD)).child(page::rule()));
            for note in notes {
                let note = note.max_w(m(PROSE_WIDTH));
                self.push(&mut blocks, block().mt(m(PAD)).child(note));
            }
            None
        };
        self.settle_keyboard(window, cx);

        // Only the main part scrolls, and its blocks are its only children:
        // the scroll handle counts them the way `place` does.
        let main = div()
            .id("sessions-main")
            .debug_selector(|| "sessions-main".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .max_w(page::main_width())
            .py(m(PAD))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(blocks);
        let below = div().flex_1().min_h_0().flex().child(main).children(rail);

        div()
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
            .child(below)
    }
}
