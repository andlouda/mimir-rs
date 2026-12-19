//! The sidebar: every agent by host and directory, under the lamp that says
//! how many of them wait.
//!
//! The sidebar shows what it is given and keeps no clock. Its owner replaces
//! the whole [`Overview`] whenever something changes, and once a second while
//! a tool call runs, so that the durations move. It asks nobody for anything
//! either: what the user wants comes out as a [`SidebarEvent`], and the owner
//! decides what follows from it.
//!
//! The first row is the lamp. It is lit while at least one agent waits and
//! leads to the inbox; otherwise it is dark and says that nobody waits. Below
//! it are the hosts, their directories and the agents in them. A group can be
//! folded away, but nothing that waits can be hidden that way: a folded group
//! lights a small lamp of its own with the number of agents that wait in it.
//!
//! Painting and the keyboard walk the same list, [`visible_lines`], so the
//! cursor can only be on something that is shown.

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui::{
    actions, div, img, prelude::*, px, rgb, transparent_black, App, Context, Div, EventEmitter,
    FocusHandle, Focusable, Hsla, Image, ImageFormat, KeyBinding, MouseButton, ScrollHandle,
    Stateful, Window,
};
use mimir_proto::PaneId;
use rust_i18n::t;

use crate::theme::{
    AgentKind, AgentState, FAILED, GAP, INDENT, LINE, MONO_FONT, ON_LAMP, PAD, PAD_SMALL, RADIUS,
    ROW_HEIGHT, SIDEBAR_WIDTH, SURFACE, SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED,
    TEXT_SIZE, TEXT_SMALL, WAITING,
};

actions!(
    sidebar,
    [
        /// Moves the cursor to the line above.
        MoveUp,
        /// Moves the cursor to the line below.
        MoveDown,
        /// Does what a click on the line with the cursor does.
        Activate,
        /// Folds the group the cursor is on.
        Fold,
        /// Unfolds the group the cursor is on.
        Unfold,
    ]
);

const KEY_CONTEXT: &str = "Sidebar";
/// How thick the outline of the line with the cursor is. Every line keeps
/// room for it, so that nothing moves when the cursor comes.
const OUTLINE: f32 = 1.;

/// Registers the key bindings of the sidebar. They only apply while the
/// sidebar has the keyboard.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", MoveUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", MoveDown, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Activate, Some(KEY_CONTEXT)),
        KeyBinding::new("left", Fold, Some(KEY_CONTEXT)),
        KeyBinding::new("right", Unfold, Some(KEY_CONTEXT)),
    ]);
}

/// Everything the sidebar shows, as its owner knows it. A host is in it
/// once, a directory once per host and a pane once.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overview {
    pub hosts: Vec<HostGroup>,
}

/// The directories on one host.
#[derive(Debug, Clone, PartialEq)]
pub struct HostGroup {
    pub host: String,
    pub directories: Vec<DirectoryGroup>,
}

/// The panes in one directory of a host.
#[derive(Debug, Clone, PartialEq)]
pub struct DirectoryGroup {
    pub path: String,
    pub rows: Vec<AgentRow>,
}

/// One pane, with the agent in it if there is one.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRow {
    pub pane: PaneId,
    /// Branch or worktree; for a pane without an agent the title of the pane.
    pub label: String,
    pub agent: Option<AgentKind>,
    /// `None` without an agent.
    pub state: Option<AgentState>,
    /// The tool call that runs right now.
    pub tool: Option<ToolCall>,
    /// Whether the pane is out of the arrangement. Choosing its row brings
    /// it back.
    pub minimized: bool,
    /// The digit that, with Ctrl and Shift, gives the keyboard to this
    /// pane: 1 to 9 for the first nine.
    pub digit: Option<u8>,
}

/// A tool call of an agent.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub name: String,
    pub summary: String,
    pub running_for: Duration,
}

/// How many agents wait for the user.
pub fn waiting_count(overview: &Overview) -> usize {
    overview
        .hosts
        .iter()
        .flat_map(|host| &host.directories)
        .flat_map(|directory| &directory.rows)
        .filter(|row| row.state == Some(AgentState::Waiting))
        .count()
}

/// What the lamp row says for a number of agents that wait.
pub fn lamp_text(waiting: usize) -> String {
    match waiting {
        0 => t!("sidebar.waiting_none").into_owned(),
        1 => t!("sidebar.waiting_one").into_owned(),
        count => t!("sidebar.waiting_many", count = count).into_owned(),
    }
}

/// A duration in its two largest units: `7 s`, `3 min 05 s`, `1 h 02 min`.
/// There is no unit above the hour; a call that runs for days is counted in
/// hours.
pub fn format_duration(duration: Duration) -> String {
    let total = duration.as_secs();
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    // The smaller unit has two digits, so that the text keeps its width
    // while it counts.
    if hours > 0 {
        let hours = hours.to_string();
        let minutes = format!("{minutes:02}");
        t!("sidebar.duration_hours", hours = hours, minutes = minutes).into_owned()
    } else if minutes > 0 {
        let minutes = minutes.to_string();
        let seconds = format!("{seconds:02}");
        t!(
            "sidebar.duration_minutes",
            minutes = minutes,
            seconds = seconds
        )
        .into_owned()
    } else {
        let seconds = seconds.to_string();
        t!("sidebar.duration_seconds", seconds = seconds).into_owned()
    }
}

/// The groups the user has folded away. They are kept by name, so that a
/// group stays folded when the overview is replaced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folded {
    hosts: BTreeSet<String>,
    /// Host and path.
    directories: BTreeSet<(String, String)>,
}

impl Folded {
    /// Whether the host is folded.
    pub fn host(&self, host: &str) -> bool {
        self.hosts.contains(host)
    }

    /// Whether the directory is folded. This says nothing about its host.
    pub fn directory(&self, host: &str, path: &str) -> bool {
        self.directories
            .contains(&(host.to_owned(), path.to_owned()))
    }

    pub fn set_host(&mut self, host: &str, folded: bool) {
        if folded {
            self.hosts.insert(host.to_owned());
        } else {
            self.hosts.remove(host);
        }
    }

    pub fn set_directory(&mut self, host: &str, path: &str, folded: bool) {
        let directory = (host.to_owned(), path.to_owned());
        if folded {
            self.directories.insert(directory);
        } else {
            self.directories.remove(&directory);
        }
    }
}

/// What a group holds: its rows, and how many of them light a lamp.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub rows: usize,
    pub waiting: usize,
    pub failed: usize,
}

impl Tally {
    fn of_host(host: &HostGroup) -> Self {
        let mut tally = Self::default();
        for directory in &host.directories {
            tally.count(&directory.rows);
        }
        tally
    }

    fn of_directory(directory: &DirectoryGroup) -> Self {
        let mut tally = Self::default();
        tally.count(&directory.rows);
        tally
    }

    fn count(&mut self, rows: &[AgentRow]) {
        for row in rows {
            self.rows += 1;
            match row.state {
                Some(AgentState::Waiting) => self.waiting += 1,
                Some(AgentState::Failed) => self.failed += 1,
                Some(AgentState::Working | AgentState::Done) | None => {}
            }
        }
    }

    /// The lamp a folded group lights for what it hides: its colour and the
    /// number on it. Amber goes before red, because whoever waits is held
    /// up, and a failure stays where it is.
    pub fn lamp(&self) -> Option<(u32, usize)> {
        if self.waiting > 0 {
            Some((WAITING, self.waiting))
        } else if self.failed > 0 {
            Some((FAILED, self.failed))
        } else {
            None
        }
    }
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Host {
        host: String,
        folded: bool,
        /// Everything on the host, shown or not.
        tally: Tally,
    },
    Directory {
        host: String,
        path: String,
        folded: bool,
        /// Everything in the directory, shown or not.
        tally: Tally,
    },
    /// A pane in a directory.
    Agent(AgentRow),
    /// A pane whose directory is not known: it stands right under its host.
    Pane(AgentRow),
}

impl Line {
    /// How far the line is indented: a host not at all, a directory and a
    /// pane without one a step, a pane in a directory two.
    pub fn depth(&self) -> usize {
        match self {
            Line::Host { .. } => 0,
            Line::Directory { .. } | Line::Pane(_) => 1,
            Line::Agent(_) => 2,
        }
    }

    /// What the line stands for.
    pub fn target(&self) -> Target {
        match self {
            Line::Host { host, .. } => Target::Host(host.clone()),
            Line::Directory { host, path, .. } => Target::Directory {
                host: host.clone(),
                path: path.clone(),
            },
            Line::Agent(agent) | Line::Pane(agent) => Target::Pane(agent.pane),
        }
    }
}

/// What the cursor can be on, and what a click or Enter acts on. Groups and
/// panes are named, not counted, so that the cursor stays with its line when
/// the list changes around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// The lamp row. Only while it is lit.
    Lamp,
    Host(String),
    Directory {
        host: String,
        path: String,
    },
    Pane(PaneId),
}

/// The lines that are shown, top to bottom: every host, under it its
/// directories unless the host is folded, under each directory its agents
/// unless the directory is folded.
pub fn visible_lines(overview: &Overview, folded: &Folded) -> Vec<Line> {
    let mut lines = Vec::new();
    for host in &overview.hosts {
        let host_folded = folded.host(&host.host);
        lines.push(Line::Host {
            host: host.host.clone(),
            folded: host_folded,
            tally: Tally::of_host(host),
        });
        if host_folded {
            continue;
        }
        for directory in &host.directories {
            // Panes whose directory is not known stand under the host, one
            // step in like a directory would.
            if directory.path.is_empty() {
                lines.extend(directory.rows.iter().cloned().map(Line::Pane));
                continue;
            }
            let directory_folded = folded.directory(&host.host, &directory.path);
            lines.push(Line::Directory {
                host: host.host.clone(),
                path: directory.path.clone(),
                folded: directory_folded,
                tally: Tally::of_directory(directory),
            });
            if directory_folded {
                continue;
            }
            lines.extend(directory.rows.iter().cloned().map(Line::Agent));
        }
    }
    lines
}

/// Everything the cursor can stand on, top to bottom: the lamp while it is
/// lit, then every line.
fn stops_of(lit: bool, lines: &[Line]) -> Vec<Target> {
    let mut stops = Vec::with_capacity(lines.len() + 1);
    if lit {
        stops.push(Target::Lamp);
    }
    stops.extend(lines.iter().map(Line::target));
    stops
}

/// What the sidebar asks of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarEvent {
    /// The user wants to work in this pane.
    PaneChosen(PaneId),
    /// The user wants to see who waits.
    InboxRequested,
    /// The user wants the page with the settings.
    SettingsRequested,
    /// The user wants the page about AI.
    AiRequested,
    /// The user wants the page with the SSH profiles.
    SshRequested,
    /// The user wants the page with the log.
    AuditRequested,
}

/// The mark of a pane that is minimised: a stroke on the ground line.
const MINIMIZED_MARK: &str = "\u{2581}";
/// The name of the program, the same in every language.
const NAME: &str = "Mimir";
/// How large the mark is drawn in its row, in pixels.
const LOGO_SIZE: f32 = 16.;

/// The mark of Mimir, as it is built into the program: the rune with the
/// cursor stroke, taken over from the Go version.
fn logo() -> Arc<Image> {
    static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
    LOGO.get_or_init(|| {
        let bytes = include_bytes!("../assets/logo-64.png").to_vec();
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes))
    })
    .clone()
}

/// The first row of the sidebar: the mark and the name. It is as high as
/// the header of the pane beside it.
fn brand_row() -> Div {
    div()
        .debug_selector(|| "sidebar-brand".into())
        .h(px(ROW_HEIGHT))
        .flex_none()
        .px(px(PAD))
        .flex()
        .items_center()
        .gap(px(PAD))
        .child(
            img(logo())
                .debug_selector(|| "sidebar-logo".into())
                .size(px(LOGO_SIZE))
                .flex_none(),
        )
        .child(NAME)
}

pub struct Sidebar {
    /// How many AI clients are connected right now.
    ai_clients: usize,
    overview: Overview,
    folded: Folded,
    /// The pane that has the keyboard in the workspace.
    active: Option<PaneId>,
    /// What the cursor was put on last. Where the cursor is follows from it
    /// in [`Sidebar::cursor`]: the thing may be gone or folded away.
    cursor: Option<Target>,
    /// Whether the sidebar had the keyboard in the last frame.
    had_keyboard: bool,
    /// How wide the sidebar is, in pixels.
    width: f32,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<SidebarEvent> for Sidebar {}

impl Sidebar {
    /// A sidebar with nothing in it.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            ai_clients: 0,
            overview: Overview::default(),
            folded: Folded::default(),
            active: None,
            cursor: None,
            had_keyboard: false,
            width: SIDEBAR_WIDTH,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// Replaces everything that is shown. What is folded stays folded.
    pub fn set_overview(&mut self, overview: Overview, cx: &mut Context<Self>) {
        // The owner hands the overview over every second; most of the time
        // nothing in it is new.
        if self.overview != overview {
            self.overview = overview;
            cx.notify();
        }
    }

    /// How wide the sidebar is, in pixels.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Makes the sidebar this wide. Its owner knows how much room there is.
    /// Tells the sidebar how many AI clients are connected right now. Its
    /// row for the page about AI says so, so that it is seen while the
    /// page is closed.
    pub fn set_ai_clients(&mut self, clients: usize, cx: &mut Context<Self>) {
        if self.ai_clients != clients {
            self.ai_clients = clients;
            cx.notify();
        }
    }

    /// What the row for the page about AI says.
    pub fn ai_label(&self) -> String {
        match self.ai_clients {
            0 => t!("sidebar.ai").into_owned(),
            clients => t!("sidebar.ai_connected", count = clients).into_owned(),
        }
    }

    pub fn set_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if self.width != width {
            self.width = width;
            cx.notify();
        }
    }

    pub fn overview(&self) -> &Overview {
        &self.overview
    }

    /// The pane that has the keyboard in the workspace; its row is picked
    /// out. The cursor starts from there the next time the keyboard comes
    /// to the sidebar.
    pub fn set_active(&mut self, pane: Option<PaneId>, cx: &mut Context<Self>) {
        if self.active != pane {
            self.active = pane;
            self.cursor = None;
            cx.notify();
        }
    }

    pub fn active(&self) -> Option<PaneId> {
        self.active
    }

    /// The lines of the list as they are shown now.
    pub fn lines(&self) -> Vec<Line> {
        visible_lines(&self.overview, &self.folded)
    }

    /// What the cursor is on. It is only shown while the sidebar has the
    /// keyboard. `None` if there is nothing it could be on.
    pub fn cursor(&self) -> Option<Target> {
        self.cursor_among(&self.stops())
    }

    fn stops(&self) -> Vec<Target> {
        stops_of(waiting_count(&self.overview) > 0, &self.lines())
    }

    /// Where the cursor is, given everything it can be on: where it was put
    /// if that is still there, else where the active pane is, else at the
    /// top.
    fn cursor_among(&self, stops: &[Target]) -> Option<Target> {
        let kept = self.cursor.clone().filter(|cursor| stops.contains(cursor));
        kept.or_else(|| self.home().filter(|home| stops.contains(home)))
            .or_else(|| stops.first().cloned())
    }

    /// Where the active pane is in the list: its own line, or the folded
    /// group that holds it.
    fn home(&self) -> Option<Target> {
        let active = self.active?;
        for host in &self.overview.hosts {
            for directory in &host.directories {
                if !directory.rows.iter().any(|row| row.pane == active) {
                    continue;
                }
                let home = if self.folded.host(&host.host) {
                    Target::Host(host.host.clone())
                } else if self.folded.directory(&host.host, &directory.path) {
                    Target::Directory {
                        host: host.host.clone(),
                        path: directory.path.clone(),
                    }
                } else {
                    Target::Pane(active)
                };
                return Some(home);
            }
        }
        None
    }

    /// Puts the cursor on something and brings its line into view. The lamp
    /// row is always in view.
    fn put_cursor(&mut self, target: Target, cx: &mut Context<Self>) {
        let line = self.lines().iter().position(|line| line.target() == target);
        if let Some(line) = line {
            self.scroll.scroll_to_item(line);
        }
        self.cursor = Some(target);
        cx.notify();
    }

    /// Moves the cursor by one stop and keeps it at the ends.
    fn move_cursor(&mut self, down: bool, cx: &mut Context<Self>) {
        let stops = self.stops();
        let Some(cursor) = self.cursor_among(&stops) else {
            return;
        };
        let at = stops
            .iter()
            .position(|stop| *stop == cursor)
            .unwrap_or_default();
        let to = if down {
            (at + 1).min(stops.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        self.put_cursor(stops[to].clone(), cx);
    }

    /// Does what a line is there for: the lamp leads to the inbox, an agent
    /// to its pane, a group folds or unfolds.
    fn activate(&mut self, target: Target, cx: &mut Context<Self>) {
        // A click comes from a listener as old as the last frame; what it
        // was on may be gone, and a dark lamp does nothing.
        if !self.stops().contains(&target) {
            return;
        }
        match &target {
            Target::Lamp => cx.emit(SidebarEvent::InboxRequested),
            Target::Pane(pane) => cx.emit(SidebarEvent::PaneChosen(*pane)),
            Target::Host(_) | Target::Directory { .. } => {
                let folded = self.is_folded(&target);
                self.set_folded(&target, !folded, cx);
            }
        }
    }

    fn is_folded(&self, target: &Target) -> bool {
        match target {
            Target::Host(host) => self.folded.host(host),
            Target::Directory { host, path } => self.folded.directory(host, path),
            Target::Lamp | Target::Pane(_) => false,
        }
    }

    /// Folds or unfolds a group. The lamp and the line of an agent have
    /// nothing to fold.
    fn set_folded(&mut self, target: &Target, folded: bool, cx: &mut Context<Self>) {
        match target {
            Target::Host(host) => self.folded.set_host(host, folded),
            Target::Directory { host, path } => self.folded.set_directory(host, path, folded),
            Target::Lamp | Target::Pane(_) => return,
        }
        // The cursor stays on the group, also if it was only there because
        // it had not been put anywhere yet.
        self.cursor = Some(target.clone());
        cx.notify();
    }

    /// The left button went down on a line or on the lit lamp.
    fn clicked(&mut self, target: Target, cx: &mut Context<Self>) {
        self.cursor = Some(target.clone());
        self.activate(target, cx);
        cx.notify();
    }

    fn move_up(&mut self, _: &MoveUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(false, cx);
    }

    fn move_down(&mut self, _: &MoveDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(true, cx);
    }

    fn activate_cursor(&mut self, _: &Activate, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cursor) = self.cursor() {
            self.activate(cursor, cx);
        }
    }

    fn fold_cursor(&mut self, _: &Fold, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cursor) = self.cursor() {
            self.set_folded(&cursor, true, cx);
        }
    }

    fn unfold_cursor(&mut self, _: &Unfold, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cursor) = self.cursor() {
            self.set_folded(&cursor, false, cx);
        }
    }

    /// The first row: a lit tile across the row while someone waits, a dark
    /// row that says so while nobody does.
    fn lamp_row(waiting: usize, on_cursor: bool, cx: &mut Context<Self>) -> Div {
        let lit = waiting > 0;
        let tile = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            // The text starts where the names of the hosts start.
            .px(px(PAD - 2. * OUTLINE))
            .rounded(px(RADIUS))
            .child(div().min_w_0().truncate().child(lamp_text(waiting)));
        let tile = if lit {
            tile.bg(rgb(WAITING)).text_color(rgb(ON_LAMP))
        } else {
            tile.text_color(rgb(TEXT_FAINT))
        };
        div()
            .debug_selector(|| "sidebar-lamp".into())
            .h(px(ROW_HEIGHT))
            .flex_none()
            .flex()
            // The tile keeps a pixel away from the outline, so that the
            // outline of the cursor shows against the lit lamp.
            .p(px(OUTLINE))
            .border_1()
            .border_color(outline(on_cursor))
            .child(tile)
            .when(lit, |row| {
                row.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        // Where the keyboard goes from here is up to the
                        // owner; it does not stop at the sidebar on the way.
                        window.prevent_default();
                        this.clicked(Target::Lamp, cx);
                    }),
                )
            })
    }

    /// A row at the bottom of the sidebar that leads to a page.
    fn page_row(
        selector: &'static str,
        label: String,
        event: SidebarEvent,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .h(px(ROW_HEIGHT))
            .flex_none()
            .px(px(PAD))
            .flex()
            .items_center()
            .text_color(rgb(TEXT_MUTED))
            .hover(|row| row.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(div().min_w_0().truncate().child(label))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, window, cx| {
                    // The owner shows the page; the keyboard does not stop
                    // at the sidebar on the way.
                    window.prevent_default();
                    cx.emit(event.clone());
                }),
            )
    }

    /// One line of the list.
    fn line_row(
        &self,
        index: usize,
        line: &Line,
        on_cursor: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let left = PAD - OUTLINE + INDENT * line.depth() as f32;
        // The id lets the line repaint when the pointer comes or goes.
        let row = div()
            .id(("sidebar-line", index))
            .debug_selector(move || format!("sidebar-line-{index}"))
            .h(px(ROW_HEIGHT))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(PAD))
            .pr(px(PAD - OUTLINE))
            .overflow_hidden()
            .border_1()
            .border_color(outline(on_cursor))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)));
        match line {
            Line::Host {
                host: name,
                folded,
                tally,
            }
            | Line::Directory {
                path: name,
                folded,
                tally,
                ..
            } => {
                let name = div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(name.clone());
                let name = match line {
                    // Directories differ at the end of their paths, so a
                    // path that does not fit is cut at its start.
                    Line::Directory { .. } => name.text_ellipsis_start(),
                    Line::Host { .. } | Line::Agent(_) | Line::Pane(_) => name.text_ellipsis(),
                };
                let target = line.target();
                row.pl(px(left))
                    .text_color(rgb(TEXT_MUTED))
                    .child(name)
                    .children(folded_mark(*folded, *tally))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.clicked(target.clone(), cx)),
                    )
            }
            Line::Agent(agent) | Line::Pane(agent) => {
                let pane = agent.pane;
                // The digit stands at the very start of the line, in the
                // room the indentation leaves.
                let digit = agent.digit.map(|digit| {
                    div()
                        .debug_selector(move || format!("sidebar-digit-{digit}"))
                        .absolute()
                        .left(px(PAD))
                        .top_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .text_size(px(TEXT_SMALL))
                        .text_color(rgb(TEXT_FAINT))
                        .child(digit.to_string())
                });
                // The tile has padding of its own; the marks still stand
                // two steps in.
                row.pl(px(left - PAD_SMALL))
                    .relative()
                    .when(self.active == Some(pane), |row| row.bg(rgb(SURFACE_RAISED)))
                    .children(digit)
                    .child(state_tile(agent))
                    .children(running(agent))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            // The owner gives the keyboard to the pane; it
                            // does not stop at the sidebar on the way.
                            window.prevent_default();
                            this.clicked(Target::Pane(pane), cx);
                        }),
                    )
            }
        }
    }
}

/// The outline of a line: in the colour of text where the cursor is, not to
/// be seen elsewhere.
fn outline(on_cursor: bool) -> Hsla {
    if on_cursor {
        rgb(TEXT).into()
    } else {
        transparent_black()
    }
}

/// The mark and the label of a pane. A state that lights a lamp makes the
/// two a lit tile; the other states only differ in their mark and in how
/// bright they are.
fn state_tile(agent: &AgentRow) -> Div {
    let lamp = agent.state.and_then(AgentState::lamp);
    let colour = match (agent.state, lamp) {
        (_, Some(_)) => ON_LAMP,
        (Some(state), None) => state.text(),
        // A pane without an agent is read like any other row; one that is
        // put away steps back.
        (None, None) if agent.minimized => TEXT_FAINT,
        (None, None) => TEXT_MUTED,
    };
    let mark = match agent.state {
        Some(state) => div().flex_none().child(state.mark()),
        // One cell wide like a mark, so that the label of a pane without an
        // agent starts where the other labels start.
        None => div().flex_none().w(px(INDENT / 2.)),
    };
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(PAD_SMALL))
        .px(px(PAD_SMALL))
        .rounded(px(RADIUS))
        .overflow_hidden()
        .text_color(rgb(colour))
        .when_some(lamp, |tile, lamp| tile.bg(rgb(lamp)))
        .child(mark)
        .child(div().min_w_0().truncate().child(agent.label.clone()))
}

/// What an agent at work runs right now and for how long, for the right end
/// of its line. The two are set apart by room, not by a sign, and are never
/// cut short.
fn running(agent: &AgentRow) -> Option<Div> {
    if agent.minimized {
        // A stroke on the ground line: the pane is put away. It stands where
        // the running tool would, because a pane that is not shown has to
        // be told apart first.
        return Some(
            div()
                .debug_selector(|| "sidebar-minimized".into())
                .flex_none()
                .text_color(rgb(TEXT_FAINT))
                .child(MINIMIZED_MARK),
        );
    }
    if agent.state != Some(AgentState::Working) {
        return None;
    }
    let tool = agent.tool.as_ref()?;
    Some(
        div()
            .flex_none()
            .flex()
            .gap(px(PAD))
            .whitespace_nowrap()
            .text_size(px(TEXT_SMALL))
            .text_color(rgb(TEXT_MUTED))
            .child(tool.name.clone())
            .child(format_duration(tool.running_for)),
    )
}

/// What stands at the right end of a folded group. If agents in it wait or
/// have failed, that is a lit tile with their number, so that folding hides
/// nothing that needs a hand. Otherwise it is the number of rows folded
/// away, which also tells a folded group from an open one.
fn folded_mark(folded: bool, tally: Tally) -> Option<Div> {
    if !folded {
        return None;
    }
    let mark = div()
        .flex_none()
        .px(px(PAD_SMALL))
        .rounded(px(RADIUS))
        .text_size(px(TEXT_SMALL));
    Some(match tally.lamp() {
        Some((lamp, count)) => mark
            .bg(rgb(lamp))
            .text_color(rgb(ON_LAMP))
            .child(count.to_string()),
        None => mark
            .text_color(rgb(TEXT_FAINT))
            .child(tally.rows.to_string()),
    })
}

impl Focusable for Sidebar {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = waiting_count(&self.overview);
        let lines = self.lines();
        let has_keyboard = self.focus_handle.is_focused(window);
        // The cursor is only to be seen while the keys come here.
        let cursor = if has_keyboard {
            self.cursor_among(&stops_of(waiting > 0, &lines))
        } else {
            None
        };
        if has_keyboard && !self.had_keyboard {
            // The keyboard has just come: the line it starts on has to be
            // in view.
            let line = cursor
                .as_ref()
                .and_then(|cursor| lines.iter().position(|line| line.target() == *cursor));
            if let Some(line) = line {
                self.scroll.scroll_to_item(line);
            }
        }
        self.had_keyboard = has_keyboard;

        let mut rows = Vec::with_capacity(lines.len());
        for (index, line) in lines.iter().enumerate() {
            let on_cursor = cursor
                .as_ref()
                .is_some_and(|cursor| line.target() == *cursor);
            rows.push(self.line_row(index, line, on_cursor, cx));
        }
        let lamp = Self::lamp_row(waiting, cursor == Some(Target::Lamp), cx);

        div()
            .debug_selector(|| "sidebar".into())
            .w(px(self.width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::activate_cursor))
            .on_action(cx.listener(Self::fold_cursor))
            .on_action(cx.listener(Self::unfold_cursor))
            .bg(rgb(SURFACE))
            .border_r_1()
            .border_color(rgb(LINE))
            .font_family(MONO_FONT)
            .text_size(px(TEXT_SIZE))
            .line_height(px(TEXT_LINE))
            .text_color(rgb(TEXT))
            .child(brand_row())
            .child(lamp)
            .child(div().h(px(GAP)).flex_none().bg(rgb(LINE)))
            .child(
                // The lines are the only children: the scroll handle counts
                // them the way the list does.
                div()
                    .id("sidebar-lines")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
            .child(div().h(px(GAP)).flex_none().bg(rgb(LINE)))
            .child(Self::page_row(
                "sidebar-ssh",
                t!("sidebar.ssh").into_owned(),
                SidebarEvent::SshRequested,
                cx,
            ))
            .child(Self::page_row(
                "sidebar-ai",
                self.ai_label(),
                SidebarEvent::AiRequested,
                cx,
            ))
            .child(Self::page_row(
                "sidebar-audit",
                t!("sidebar.audit").into_owned(),
                SidebarEvent::AuditRequested,
                cx,
            ))
            .child(Self::page_row(
                "sidebar-settings",
                t!("sidebar.settings").into_owned(),
                SidebarEvent::SettingsRequested,
                cx,
            ))
    }
}
