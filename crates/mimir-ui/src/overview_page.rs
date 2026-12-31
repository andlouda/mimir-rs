//! The page "Overview", shown in the place of the panes: every terminal and
//! every agent of the window in one table (docs/SPEC.md, "Übersicht der
//! Terminals und der Agenten").
//!
//! # What the page is for
//!
//! The sidebar lists the panes where they stand, under their folders and
//! hosts, in a column that is narrow. The overview lays the same panes out
//! across the room of the panes, one row each, so that what tells them
//! apart can be read side by side: where they run, what runs in them, and
//! what their agents do. Two views share the page and are switched in its
//! band: **Terminals** (a row for each pane) and **Agents** (a row for each
//! agent Mimir found).
//!
//! - **It shows what it is given.** The owner builds the rows from what it
//!   holds ([`overview_rows`], a pure function with its own tests) and
//!   hands them over ([`OverviewPage::set_rows`]); the page reads nothing.
//! - **A row is the way to its pane.** A click or Enter on a row asks the
//!   owner for that pane ([`OverviewPageEvent::Chosen`]); the owner brings
//!   it back if it is minimised and leaves the page.
//! - **Never two rows alike.** The label of a pane is what the sidebar
//!   shows, told apart from the others in the same way ([`crate::distinct`]).
//! - **Isolated panes are listed**, as everywhere in the window, and
//!   marked: the page is the user's own view and goes to no client.
//!
//! # The look
//!
//! ```text
//! +----------------------------------------------------------------------+
//! | Overview          [Terminals] [Agents]           [Back to the panes] |
//! +-----------------------------------------------------+----------------+
//! | No. Pane          State  Directory  Host  Program  | What the       |
//! | 1   Claude Code   open   ~/mimir    pi5   claude   | overview shows |
//! | 2   bash · ~      open   ~          pi5   bash     | ...            |
//! +-----------------------------------------------------+----------------+
//! ```
//!
//! Built like the other pages ([`crate::page`]): the band with the name, the
//! two views and the way back; the table from the first row on, with the
//! names of its columns faint above it; the notes in a rail beside it, or
//! under it in a window too narrow for both. The chosen view is filled and
//! has a bar under its word: it is told by that shape, not by the shade
//! alone. The state of an agent has the mark of the sidebar (ring, disc,
//! tick); only an agent that waits for the user is amber.
//!
//! # A narrow window
//!
//! Every column but the label has a width of its own and keeps it. Where a
//! row has no room for all of them, columns are left out whole, never cut,
//! in a fixed order ([`columns`]): the columns that always stay stand first
//! (number, label, state, and for an agent what it waits for), the others
//! after them, the one left out first at the right end. The names above the
//! rows are laid out the same way, so they leave out the same columns. The
//! label takes the room the others leave; only where even the columns that
//! always stay do not fit does it get narrower than its least width.
//!
//! # The keyboard
//!
//! The page has the keyboard when the user opened it. Up and down move the
//! row cursor, whose frame is in the colour of text; Enter goes to its pane;
//! Tab takes the keyboard to the two views, where left and right or Enter
//! switch them, and back; Ctrl+Shift+X asks to switch simple AI commands in
//! the pane of the row (as it does for the active pane elsewhere); Escape
//! leaves the page.

use gpui::{
    actions, div, prelude::*, rgb, transparent_black, App, Context, Div, EventEmitter, FocusHandle,
    Focusable, KeyBinding, MouseButton, MouseDownEvent, ScrollHandle, Stateful, Window,
};
use mimir_proto::{PaneChecks, PaneId};
use rust_i18n::t;

use crate::ai_page::as_data;
use crate::distinct::{self, Facts};
use crate::hooks_page::HooksTag;
use crate::page::{self, Tone};
use crate::page_layout::{self, LaidOut, PageLayout};
use crate::sidebar::{format_duration, Manager, ToolCall, FOLDER_MARK};
use crate::theme::{
    m, AgentKind, AgentState, CONTROL_GAP, INDENT, LINE, MONO_FONT, PAD, PAD_SMALL, ROW_HEIGHT,
    SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE,
};

actions!(
    overview_page,
    [
        /// Leaves the page for the panes.
        Close,
        /// Takes the keyboard from the rows to the views, or back.
        FocusNext,
        /// The same the other way round; with two places it is the same.
        FocusPrevious,
        /// Moves the row cursor down.
        Next,
        /// Moves the row cursor up.
        Previous,
        /// Goes to the pane of the row with the cursor.
        Choose,
        /// Shows the other view, while the views have the keyboard.
        SwitchView,
        /// Asks to let simple AI commands run unasked in the pane of the
        /// row with the cursor, or to have them asked again.
        ToggleSimpleCommands,
    ]
);

const KEY_CONTEXT: &str = "OverviewPage";
/// The context of the two views while they have the keyboard: only there
/// do left, right and Enter switch the view.
const SWITCH_CONTEXT: &str = "OverviewSwitch";
/// How high the bar under the chosen view is, and how far it stands from
/// the lower edge of its button: as on the settings page.
const CHOSEN_BAR: f32 = 2.;
/// Between two columns: two cells.
const COLUMN_GAP: f32 = INDENT;
/// How wide the notes get where they follow the table.
const NOTES_WIDTH: f32 = INDENT * 33.;
/// What a cell shows where there is nothing to say. A sign, the same in
/// every language.
const NOTHING: &str = "\u{2013}";

// The widths of the columns, in steps of the terminal's cell (half an
// indent). The label of the pane takes the room the others leave.
const NUMBER_WIDTH: f32 = INDENT * 1.5;
/// The least room of the label before a column is left out: 20 cells.
const LABEL_LEAST: f32 = INDENT * 10.;
/// What the label keeps where even the columns that stay do not fit beside
/// it: 6 cells, room for its name above the rows and the start of a pane's
/// name.
const LABEL_NARROWEST: f32 = INDENT * 3.;
const HOST_WIDTH: f32 = INDENT * 6.;
const DIRECTORY_WIDTH: f32 = INDENT * 9.;
const PROGRAM_WIDTH: f32 = INDENT * 5.;
const TMUX_WIDTH: f32 = INDENT * 2.5;
const FOLDER_WIDTH: f32 = INDENT * 6.;
/// Room for the longest single mark, "isolated elsewhere": a mark that says
/// who reaches a pane is not cut.
const STATE_WIDTH: f32 = INDENT * 9.;
const PROJECT_WIDTH: f32 = INDENT * 7.;
const AGENT_STATE_WIDTH: f32 = INDENT * 8.;
/// 13 cells: room for its name, "Unteragenten".
const SUBAGENTS_WIDTH: f32 = INDENT * 6.5;
const WAITS_WIDTH: f32 = INDENT * 9.;
const SINCE_WIDTH: f32 = INDENT * 7.;
/// 13 cells: room for its longest word, "Sitzungsdatei".
const SOURCE_WIDTH: f32 = INDENT * 6.5;

/// A column of a view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Column {
    /// What it is called in the names for tests: `overview-head-<tag>`
    /// above the rows, `overview-<tag>-<pane>` in a row.
    pub tag: &'static str,
    /// The key of its name.
    pub name: &'static str,
    /// How wide it is; `None` for the label, which takes the room the
    /// others leave.
    pub width: Option<f32>,
    /// Whether it stays in every width. The others are left out from the
    /// right end where they do not fit.
    pub stays: bool,
}

const fn column(tag: &'static str, name: &'static str, width: f32, stays: bool) -> Column {
    Column {
        tag,
        name,
        width: Some(width),
        stays,
    }
}

const LABEL: Column = Column {
    tag: "label",
    name: "overview.column_pane",
    width: None,
    stays: true,
};

/// The columns of the view "Terminals", in the order they stand. Left out
/// first: tmux, then the folder, the program, the host, the directory.
const TERMINAL_COLUMNS: [Column; 8] = [
    column("number", "overview.column_number", NUMBER_WIDTH, true),
    LABEL,
    column("state", "overview.column_state", STATE_WIDTH, true),
    column(
        "directory",
        "overview.column_directory",
        DIRECTORY_WIDTH,
        false,
    ),
    column("host", "overview.column_host", HOST_WIDTH, false),
    column("program", "overview.column_program", PROGRAM_WIDTH, false),
    column("folder", "overview.column_folder", FOLDER_WIDTH, false),
    column("tmux", "overview.column_tmux", TMUX_WIDTH, false),
];

/// The columns of the view "Agents", in the order they stand. Left out
/// first: the subagents, then since when, the project, the source. The
/// source is left out last: on an SSH host it says whether the hooks
/// reach Mimir or only the session file is read, and that is the point of
/// the view there. At 1200 pixels with the sidebar at its usual width only
/// the subagents are left out; "waits for" still names them.
const AGENT_COLUMNS: [Column; 8] = [
    column("number", "overview.column_number", NUMBER_WIDTH, true),
    LABEL,
    column(
        "agent-state",
        "overview.column_state",
        AGENT_STATE_WIDTH,
        true,
    ),
    column("waits", "overview.column_waits_for", WAITS_WIDTH, true),
    column("source", "overview.column_source", SOURCE_WIDTH, false),
    column("project", "overview.column_project", PROJECT_WIDTH, false),
    column("since", "overview.column_since", SINCE_WIDTH, false),
    column(
        "subagents",
        "overview.column_subagents",
        SUBAGENTS_WIDTH,
        false,
    ),
];

/// The columns of a view, in the order they stand: those that stay first,
/// then the others, the one left out first at the end.
pub fn columns(view: OverviewView) -> &'static [Column] {
    match view {
        OverviewView::Terminals => &TERMINAL_COLUMNS,
        OverviewView::Agents => &AGENT_COLUMNS,
    }
}

/// How wide the columns that stay are together, the label at its least,
/// with the room between them.
fn staying_width(view: OverviewView) -> f32 {
    let staying: Vec<f32> = columns(view)
        .iter()
        .filter(|column| column.stays)
        .map(|column| column.width.unwrap_or(LABEL_LEAST))
        .collect();
    let gaps = staying.len().saturating_sub(1) as f32;
    staying.iter().sum::<f32>() + gaps * COLUMN_GAP
}

/// Registers the key bindings of the page. They apply only while the page
/// has the keyboard, so the keys stay input for a pane elsewhere.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("down", Next, Some(KEY_CONTEXT)),
        KeyBinding::new("up", Previous, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Choose, Some(KEY_CONTEXT)),
        // The key the window has for the active pane, for the row here.
        KeyBinding::new("ctrl-shift-x", ToggleSimpleCommands, Some(KEY_CONTEXT)),
        KeyBinding::new("left", SwitchView, Some(SWITCH_CONTEXT)),
        KeyBinding::new("right", SwitchView, Some(SWITCH_CONTEXT)),
        KeyBinding::new("enter", SwitchView, Some(SWITCH_CONTEXT)),
        KeyBinding::new("space", SwitchView, Some(SWITCH_CONTEXT)),
    ]);
}

/// The two views of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverviewView {
    /// A row for each pane.
    #[default]
    Terminals,
    /// A row for each agent Mimir found in a pane.
    Agents,
}

impl OverviewView {
    /// Both, in the order the band shows them.
    pub const ALL: [OverviewView; 2] = [OverviewView::Terminals, OverviewView::Agents];

    /// The other one.
    pub const fn other(self) -> Self {
        match self {
            OverviewView::Terminals => OverviewView::Agents,
            OverviewView::Agents => OverviewView::Terminals,
        }
    }

    const fn tag(self) -> &'static str {
        match self {
            OverviewView::Terminals => "terminals",
            OverviewView::Agents => "agents",
        }
    }

    fn word(self) -> String {
        match self {
            OverviewView::Terminals => t!("overview.view_terminals").into_owned(),
            OverviewView::Agents => t!("overview.view_agents").into_owned(),
        }
    }
}

/// How the program of a pane that stays has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// It ended, in whatever way.
    Ended,
    /// Its host cannot be reached any more.
    Unreachable,
}

/// What the owner knows of an agent, for its row.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentFacts {
    pub kind: AgentKind,
    /// `None` where its state is not known.
    pub state: Option<AgentState>,
    /// Where the agent works, as the host said.
    pub directory: Option<String>,
    /// How many subagents it runs and what it waits for.
    pub manager: Manager,
    /// The tool call that runs, as the sidebar computes it.
    pub tool: Option<ToolCall>,
    /// The state comes from the hooks, not from the session file.
    pub from_hooks: bool,
}

/// What the owner knows of a pane, in the order of the sidebar.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneFacts {
    pub pane: PaneId,
    /// What tells the pane apart: its label as the sidebar has it before
    /// it is told apart from the others, its directory (in the `~` form of
    /// the core), its host and its session.
    pub facts: Facts,
    /// The program in its foreground, if the host said.
    pub program: Option<String>,
    /// Whether it is held in a tmux session.
    pub tmux: bool,
    /// The name of its folder, if it is in one.
    pub folder: Option<String>,
    pub minimized: bool,
    pub isolated: bool,
    /// Its session is isolated in another window, as the gate said.
    pub isolated_elsewhere: bool,
    /// The user lets simple AI commands run unasked in it, as the core
    /// said.
    pub simple_commands_unasked: bool,
    /// The user has it in auto mode, as the core said.
    pub auto_mode: bool,
    /// It is a pane of a server for maintenance (`docs/SPEC.md`, "Wofür ein
    /// Profil ist").
    pub server: bool,
    pub ending: Option<Ending>,
    pub agent: Option<AgentFacts>,
}

/// What a pane is in, besides running: the words of its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneMark {
    /// A pane of a server: said first.
    Server,
    Minimized,
    Isolated,
    /// Isolated in another window, and so out of reach here too.
    IsolatedElsewhere,
    /// Simple AI commands run unasked in it.
    SimpleCommandsUnasked,
    /// It is in auto mode, which says more than the one before.
    AutoMode,
    Ended,
    Unreachable,
}

impl PaneMark {
    fn word(self) -> String {
        match self {
            PaneMark::Server => t!("overview.state_server").into_owned(),
            PaneMark::Minimized => t!("overview.state_minimized").into_owned(),
            PaneMark::Isolated => t!("overview.state_isolated").into_owned(),
            PaneMark::IsolatedElsewhere => t!("overview.state_isolated_elsewhere").into_owned(),
            PaneMark::SimpleCommandsUnasked => t!("overview.state_simple_unasked").into_owned(),
            PaneMark::AutoMode => t!("overview.state_auto_mode").into_owned(),
            PaneMark::Ended => t!("overview.state_ended").into_owned(),
            PaneMark::Unreachable => t!("overview.state_unreachable").into_owned(),
        }
    }
}

/// A row of the view "Terminals".
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalRow {
    pub pane: PaneId,
    /// Its place in the sidebar, from 1: what Ctrl+Shift+digit reaches for
    /// the first nine.
    pub number: usize,
    /// What the sidebar calls it: never the same as another row.
    pub label: String,
    pub host: String,
    pub directory: Option<String>,
    pub program: Option<String>,
    pub tmux: bool,
    pub folder: Option<String>,
    /// Minimised, isolated, ended or not reachable; none for a pane that
    /// simply runs.
    pub marks: Vec<PaneMark>,
}

/// Where an agent works, as its row says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Project {
    /// The folder its pane is in.
    Folder(String),
    /// The last part of its directory.
    Directory(String),
}

/// Where the state of an agent comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Hooks,
    SessionFile,
}

/// A row of the view "Agents".
#[derive(Debug, Clone, PartialEq)]
pub struct AgentLine {
    pub pane: PaneId,
    pub number: usize,
    /// The label of its pane, as in the view "Terminals".
    pub label: String,
    pub project: Option<Project>,
    pub kind: AgentKind,
    pub state: Option<AgentState>,
    pub manager: Manager,
    pub tool: Option<ToolCall>,
    pub source: Source,
    pub isolated: bool,
    pub minimized: bool,
}

/// What the page shows, in both views.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OverviewRows {
    pub terminals: Vec<TerminalRow>,
    pub agents: Vec<AgentLine>,
}

/// The rows of both views from what the owner knows of its panes, given
/// in the order of the sidebar. The labels are told apart as the sidebar
/// tells them apart: over all panes, in the order of their numbers.
pub fn overview_rows(panes: &[PaneFacts]) -> OverviewRows {
    let mut by_pane: Vec<usize> = (0..panes.len()).collect();
    by_pane.sort_by_key(|&index| panes[index].pane);
    let facts: Vec<Facts> = by_pane
        .iter()
        .map(|&index| panes[index].facts.clone())
        .collect();
    let mut labels = vec![String::new(); panes.len()];
    for (&index, label) in by_pane.iter().zip(distinct::distinct_labels(&facts)) {
        labels[index] = label;
    }
    let mut rows = OverviewRows::default();
    for (index, (pane, label)) in panes.iter().zip(labels).enumerate() {
        let number = index + 1;
        let mut marks = Vec::new();
        if pane.server {
            marks.push(PaneMark::Server);
        }
        if pane.minimized {
            marks.push(PaneMark::Minimized);
        }
        if pane.isolated {
            marks.push(PaneMark::Isolated);
        } else if pane.isolated_elsewhere {
            marks.push(PaneMark::IsolatedElsewhere);
        }
        if pane.auto_mode {
            marks.push(PaneMark::AutoMode);
        } else if pane.simple_commands_unasked {
            marks.push(PaneMark::SimpleCommandsUnasked);
        }
        match pane.ending {
            Some(Ending::Ended) => marks.push(PaneMark::Ended),
            Some(Ending::Unreachable) => marks.push(PaneMark::Unreachable),
            None => {}
        }
        if let Some(agent) = &pane.agent {
            let directory = agent
                .directory
                .as_deref()
                .or(pane.facts.directory.as_deref())
                .map(distinct::last_part)
                .filter(|part| !part.is_empty());
            let project = match &pane.folder {
                Some(folder) => Some(Project::Folder(folder.clone())),
                None => directory.map(Project::Directory),
            };
            rows.agents.push(AgentLine {
                pane: pane.pane,
                number,
                label: label.clone(),
                project,
                kind: agent.kind,
                state: agent.state,
                manager: agent.manager,
                tool: agent.tool.clone(),
                source: if agent.from_hooks {
                    Source::Hooks
                } else {
                    Source::SessionFile
                },
                isolated: pane.isolated || pane.isolated_elsewhere,
                minimized: pane.minimized,
            });
        }
        rows.terminals.push(TerminalRow {
            pane: pane.pane,
            number,
            label,
            host: pane.facts.host.clone().unwrap_or_default(),
            directory: pane.facts.directory.clone(),
            program: pane.program.clone(),
            tmux: pane.tmux,
            folder: pane.folder.clone(),
            marks,
        });
    }
    rows
}

/// What the state column of a terminal says: its marks in words, or that
/// it is open.
pub fn marks_text(marks: &[PaneMark]) -> String {
    if marks.is_empty() {
        return t!("overview.state_open").into_owned();
    }
    marks
        .iter()
        .map(|mark| mark.word())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The state of an agent in words, as the agent panel says it.
pub fn agent_state_text(state: Option<AgentState>) -> String {
    match state {
        Some(AgentState::Working) => t!("agent_panel.state_working").into_owned(),
        Some(AgentState::Waiting) => t!("agent_panel.state_waiting").into_owned(),
        Some(AgentState::Done) => t!("agent_panel.state_done").into_owned(),
        Some(AgentState::Failed) => t!("overview.state_failed").into_owned(),
        None => t!("agent_panel.state_unknown").into_owned(),
    }
}

/// What an agent waits for, in the words of the sidebar, without the
/// number of its subagents: that has a column of its own.
pub fn waits_text(manager: Manager) -> Option<String> {
    let waits_for = manager.waits_for?;
    Manager {
        subagents: 0,
        waits_for: Some(waits_for),
    }
    .words()
}

/// What an agent waits for, what the checking hook decided for it, and the
/// permission mode its hook named last, in one cell: "waits for a permission
/// · Mimir asks · rm · mode plan".
pub fn waits_and_checks(manager: Manager, checks: Option<&PaneChecks>) -> Option<String> {
    let checked = crate::tags::check_words(checks).map(|(words, _)| words);
    let mode = checks.and_then(|checks| checks.permission_mode);
    let parts: Vec<String> = [
        waits_text(manager),
        checked,
        mode.map(crate::tags::mode_words),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Since when an agent does what it does: the tool call that runs and how
/// long it runs, as the sidebar computes it.
pub fn since_text(tool: Option<&ToolCall>) -> Option<String> {
    let tool = tool?;
    let name = as_data(&tool.name);
    Some(match tool.running_for {
        Some(running) => {
            let duration = format_duration(running);
            t!("overview.since_tool", tool = name, duration = duration).into_owned()
        }
        None => name,
    })
}

/// Where the state of an agent comes from, in words.
pub fn source_text(source: Source) -> String {
    match source {
        Source::Hooks => t!("overview.source_hooks").into_owned(),
        Source::SessionFile => t!("overview.source_file").into_owned(),
    }
}

/// What the page asks of its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverviewPageEvent {
    /// The user wants back to the panes.
    Closed,
    /// The user wants to work in this pane.
    Chosen(PaneId),
    /// The user switched to this view.
    ViewChosen(OverviewView),
    /// The user wants simple AI commands in this pane switched the other
    /// way round (Ctrl+Shift+X on its row). The owner asks the core.
    SimpleCommandsRequested(PaneId),
    /// The user wants the page with the earlier sessions of Claude Code
    /// ("Earlier sessions" in the band).
    SessionsRequested,
}

pub struct OverviewPage {
    view: OverviewView,
    rows: OverviewRows,
    /// The pane of the row the cursor is on, in the view that is shown.
    /// Rows come and go under the user: the cursor stays with its pane.
    cursor: Option<PaneId>,
    /// The keyboard on the two views.
    switch_focus: FocusHandle,
    /// How the hooks of each SSH host of the panes stand, by the name of
    /// the host, in the order of the sidebar.
    host_hooks: Vec<(String, HooksTag)>,
    /// What the agents of each SSH host whose hooks check are, by the
    /// name of the host ("Wenn Mimir fehlt").
    host_agents: std::collections::BTreeMap<String, mimir_proto::ssh::HostAgents>,
    /// The hosts whose checking hook decides nothing but its bar list, as
    /// their profiles say.
    only_bar: std::collections::BTreeSet<String>,
    /// How the checking entry on each host stands against its profile, as
    /// the core said last, by the name of the host. A host that is not in
    /// it was not read.
    check_entries: std::collections::BTreeMap<String, mimir_proto::HostCheckEntry>,
    /// What the checking hook decided for the agent of each pane: said in
    /// the column "waits for" beside what the agent waits for.
    checks: std::collections::HashMap<PaneId, PaneChecks>,
    scroll: ScrollHandle,
    /// How the page is laid out at the width it has.
    layout: PageLayout,
    focus_handle: FocusHandle,
}

impl EventEmitter<OverviewPageEvent> for OverviewPage {}

impl LaidOut for OverviewPage {
    fn page_layout(&mut self) -> &mut PageLayout {
        &mut self.layout
    }
}

impl OverviewPage {
    pub fn new(view: OverviewView, rows: OverviewRows, cx: &mut Context<Self>) -> Self {
        let scroll = ScrollHandle::new();
        let mut page = Self {
            view,
            rows,
            cursor: None,
            switch_focus: cx.focus_handle(),
            host_hooks: Vec::new(),
            host_agents: std::collections::BTreeMap::new(),
            only_bar: std::collections::BTreeSet::new(),
            check_entries: std::collections::BTreeMap::new(),
            checks: std::collections::HashMap::new(),
            layout: PageLayout::new(&scroll),
            scroll,
            focus_handle: cx.focus_handle(),
        };
        page.cursor = page.panes().first().copied();
        page
    }

    /// The view that is shown.
    pub fn view(&self) -> OverviewView {
        self.view
    }

    /// The rows of both views.
    pub fn rows(&self) -> &OverviewRows {
        &self.rows
    }

    /// The pane of the row the cursor is on.
    pub fn cursor(&self) -> Option<PaneId> {
        self.cursor
    }

    /// Whether the views have the keyboard.
    pub fn switch_has_keyboard(&self, window: &Window) -> bool {
        self.switch_focus.is_focused(window)
    }

    /// The panes of the rows of the view that is shown, in their order.
    fn panes(&self) -> Vec<PaneId> {
        match self.view {
            OverviewView::Terminals => self.rows.terminals.iter().map(|row| row.pane).collect(),
            OverviewView::Agents => self.rows.agents.iter().map(|row| row.pane).collect(),
        }
    }

    /// Where the cursor is among the rows shown.
    fn cursor_index(&self) -> Option<usize> {
        let cursor = self.cursor?;
        self.panes().iter().position(|pane| *pane == cursor)
    }

    /// Puts the cursor on a row that is there: where it was if its pane is
    /// still listed, else on the first row.
    fn settle_cursor(&mut self) {
        let panes = self.panes();
        if !self.cursor.is_some_and(|cursor| panes.contains(&cursor)) {
            self.cursor = panes.first().copied();
        }
    }

    /// Replaces the rows. Nothing changes where nothing is new.
    pub fn set_rows(&mut self, rows: OverviewRows, cx: &mut Context<Self>) {
        if self.rows == rows {
            return;
        }
        self.rows = rows;
        self.settle_cursor();
        cx.notify();
    }

    /// Tells the page for every SSH host of the panes how its hooks
    /// stand. Above the table each host says "Hooks on", "Hooks on, no
    /// events" or "Hooks off", quietly; without hosts nothing stands there.
    pub fn set_host_hooks(&mut self, hooks: Vec<(String, HooksTag)>, cx: &mut Context<Self>) {
        if self.host_hooks != hooks {
            self.host_hooks = hooks;
            cx.notify();
        }
    }

    /// What the page says above the table about the hooks of the hosts.
    pub fn host_hooks(&self) -> &[(String, HooksTag)] {
        &self.host_hooks
    }

    /// The hosts whose checking hook only bars, by their names.
    pub fn set_only_bar(
        &mut self,
        hosts: std::collections::BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        if self.only_bar != hosts {
            self.only_bar = hosts;
            cx.notify();
        }
    }

    /// Tells the page how the checking entry on each host stands against
    /// its profile: a host that still has the old entry says so in its tag
    /// instead of what the profile wishes (finding S4 of the second review
    /// of 24 December 2026).
    pub fn set_check_entries(
        &mut self,
        entries: std::collections::BTreeMap<String, mimir_proto::HostCheckEntry>,
        cx: &mut Context<Self>,
    ) {
        if self.check_entries != entries {
            self.check_entries = entries;
            cx.notify();
        }
    }

    /// Tells the page what the agents of each host whose hooks check are;
    /// its tag says it beside how the hooks stand.
    pub fn set_host_agents(
        &mut self,
        agents: std::collections::BTreeMap<String, mimir_proto::ssh::HostAgents>,
        cx: &mut Context<Self>,
    ) {
        if self.host_agents != agents {
            self.host_agents = agents;
            cx.notify();
        }
    }

    /// What the page knows of the agents of the hosts.
    pub fn host_agents(&self) -> &std::collections::BTreeMap<String, mimir_proto::ssh::HostAgents> {
        &self.host_agents
    }

    /// Tells the page what the checking hook decided for the agents of the
    /// panes ("Hooks prüfen (PreToolUse)").
    pub fn set_checks(
        &mut self,
        checks: std::collections::HashMap<PaneId, PaneChecks>,
        cx: &mut Context<Self>,
    ) {
        if self.checks != checks {
            self.checks = checks;
            cx.notify();
        }
    }

    /// The hosts and their hooks as quiet tags in a row, above the names of
    /// the columns; `None` without SSH hosts.
    fn host_hooks_row(&self) -> Option<Div> {
        if self.host_hooks.is_empty() {
            return None;
        }
        let tags = self
            .host_hooks
            .iter()
            .enumerate()
            .map(|(place, (host, hooks))| {
                let agents = self.host_agents.get(host).copied();
                let only_bar = self.only_bar.contains(host);
                let entry = self.check_entries.get(host).copied().unwrap_or_default();
                let host = as_data(host);
                let state = match agents {
                    Some(agents) => t!(
                        "overview.host_hooks_agents",
                        state = hooks.text(),
                        agents = crate::hooks_page::agents_word(agents)
                    )
                    .into_owned(),
                    None => hooks.text(),
                };
                let state = crate::hooks_page::check_entry::overview_state(state, entry, only_bar);
                let tag = crate::tags::Tag {
                    text: t!("overview.host_hooks", host = host, state = state).into_owned(),
                    look: crate::tags::TagLook::Quiet,
                };
                // It says a whole sentence: in a narrow row it takes another line.
                crate::tags::chip(&tag, format!("overview-host-hooks-{place}"))
                    .flex_shrink(1.)
                    .max_w_full()
                    .whitespace_normal()
            });
        Some(
            div()
                .debug_selector(|| "overview-host-hooks".into())
                .flex_none()
                .min_h(m(ROW_HEIGHT))
                .px(m(PAD))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(m(PAD_SMALL))
                .child(page::column_head(
                    t!("overview.host_hooks_title").into_owned(),
                ))
                .children(tags),
        )
    }

    /// Shows this view, as the owner asks. It is not told back.
    pub fn set_view(&mut self, view: OverviewView, cx: &mut Context<Self>) {
        if self.view != view {
            self.view = view;
            self.settle_cursor();
            self.scroll.scroll_to_item(0);
            cx.notify();
        }
    }

    /// The user chose a view.
    fn choose_view(&mut self, view: OverviewView, cx: &mut Context<Self>) {
        if self.view != view {
            self.set_view(view, cx);
            cx.emit(OverviewPageEvent::ViewChosen(view));
        }
    }

    fn switch_view(&mut self, _: &SwitchView, _window: &mut Window, cx: &mut Context<Self>) {
        self.choose_view(self.view.other(), cx);
    }

    fn move_cursor(&mut self, forward: bool, cx: &mut Context<Self>) {
        let panes = self.panes();
        let to = match (self.cursor_index(), forward) {
            (None, _) => 0,
            (Some(at), true) => at + 1,
            (Some(at), false) => match at.checked_sub(1) {
                Some(before) => before,
                None => return,
            },
        };
        if let Some(pane) = panes.get(to) {
            self.cursor = Some(*pane);
            // The head row is the first child of the table.
            self.scroll.scroll_to_item(to + 1);
            cx.notify();
        }
    }

    fn next(&mut self, _: &Next, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(true, cx);
    }

    fn previous(&mut self, _: &Previous, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(false, cx);
    }

    fn choose(&mut self, _: &Choose, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.cursor.filter(|pane| self.panes().contains(pane)) {
            cx.emit(OverviewPageEvent::Chosen(pane));
        }
    }

    fn toggle_simple_commands(
        &mut self,
        _: &ToggleSimpleCommands,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.cursor.filter(|pane| self.panes().contains(pane)) {
            cx.emit(OverviewPageEvent::SimpleCommandsRequested(pane));
        }
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(OverviewPageEvent::Closed);
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_focus(window, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_focus(window, cx);
    }

    /// Tab: from the rows to the views, and back.
    fn switch_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switch_focus.is_focused(window) {
            self.focus_handle.focus(window, cx);
        } else {
            self.switch_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// The two views in the band, a button each. The chosen one is filled
    /// and has a bar under its word.
    fn views(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let focused = self.switch_focus.is_focused(window);
        let mut views = div()
            .debug_selector(|| "overview-views".into())
            .track_focus(&self.switch_focus)
            .key_context(SWITCH_CONTEXT)
            .on_action(cx.listener(Self::switch_view))
            .flex_none()
            .flex()
            .items_center()
            // The two views are neighbours like any two controls.
            .gap(m(CONTROL_GAP));
        for view in OverviewView::ALL {
            let tag = view.tag();
            let chosen = view == self.view;
            let button = div()
                .id(("overview-view", view as usize))
                .debug_selector(move || format!("overview-view-{tag}"))
                .relative()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.choose_view(view, cx)),
                );
            let tone = if chosen { Tone::Primary } else { Tone::Plain };
            let button = page::button_look(button, tone, focused && chosen)
                .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
                .child(view.word())
                .when(chosen, |button| button.child(chosen_bar(tag)));
            views = views.child(button);
        }
        views
    }

    /// The way to the earlier sessions of Claude Code, in the band before
    /// the way back: the overview is the way in to the agents, and the
    /// sessions that ended belong to them. For the pointer; the key for it
    /// is in the list of shortcuts.
    fn sessions(cx: &mut Context<Self>) -> Stateful<Div> {
        let sessions = div()
            .id("overview-sessions")
            .debug_selector(|| "overview-sessions".into())
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, window, cx| {
                    // The owner shows the page and says where the keyboard
                    // goes.
                    window.prevent_default();
                    cx.emit(OverviewPageEvent::SessionsRequested);
                }),
            )
            .child(t!("overview.sessions").into_owned());
        page::button_look(sessions, Tone::Plain, false)
    }

    /// The way back to the panes, the last thing in the band.
    fn back(cx: &mut Context<Self>) -> Stateful<Div> {
        let back = div()
            .id("overview-back")
            .debug_selector(|| "overview-back".into())
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, window, cx| {
                    // Where the keyboard goes from here is up to the owner.
                    window.prevent_default();
                    cx.emit(OverviewPageEvent::Closed);
                }),
            )
            .child(t!("overview.back").into_owned());
        page::button_look(back, Tone::Plain, false)
    }

    /// A row of the table: the way to its pane. The row with the cursor
    /// has its frame in the colour of text while the page has the
    /// keyboard.
    fn row(
        &self,
        index: usize,
        pane: PaneId,
        on_cursor: bool,
        cells: Div,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let number = pane.0;
        div()
            .id(("overview-row", index))
            .debug_selector(move || format!("overview-row-{number}"))
            .h(m(ROW_HEIGHT))
            .flex_none()
            .px(m(PAD - 1.))
            .flex()
            .items_center()
            .overflow_hidden()
            .border_1()
            .border_color(page::outline(on_cursor))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(SURFACE_RAISED)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The keyboard goes to the pane, not to the page on the
                    // way.
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count <= 1 {
                        this.cursor = Some(pane);
                        cx.emit(OverviewPageEvent::Chosen(pane));
                    }
                }),
            )
            .child(cells)
    }

    /// The names of the columns above the table. Its cells stand where
    /// those of the rows stand: the same room at the sides (the frame of a
    /// row is there, unseen), the same columns left out.
    fn head(view: OverviewView) -> Div {
        let cells = columns(view)
            .iter()
            .map(|column| {
                let tag = column.tag;
                let cell = match column.width {
                    Some(width) => page::cell(width),
                    None => label_cell(),
                };
                // A name too long for its cell is cut with the sign of a
                // cut and never lies over the next one.
                cell.debug_selector(move || format!("overview-head-{tag}"))
                    .overflow_hidden()
                    .child(page::column_head(t!(column.name).into_owned()).truncate())
            })
            .collect();
        div()
            .debug_selector(|| "overview-head".into())
            .flex_none()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .h(m(ROW_HEIGHT))
                    .px(m(PAD - 1.))
                    .border_x_1()
                    .border_color(transparent_black())
                    .flex()
                    .items_center()
                    .child(line(view, cells)),
            )
    }

    /// The table of the terminals.
    fn terminals(&self, focused: bool, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let cursor = self.cursor;
        let rows = self.rows.terminals.clone();
        rows.into_iter()
            .enumerate()
            .map(|(index, row)| {
                let cells = columns(OverviewView::Terminals)
                    .iter()
                    .map(|column| terminal_cell(&row, column.tag))
                    .collect();
                let on_cursor = focused && cursor == Some(row.pane);
                let cells = line(OverviewView::Terminals, cells);
                self.row(index, row.pane, on_cursor, cells, cx)
            })
            .collect()
    }

    /// The table of the agents.
    fn agents(&self, focused: bool, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let cursor = self.cursor;
        let rows = self.rows.agents.clone();
        rows.into_iter()
            .enumerate()
            .map(|(index, row)| {
                let cells = columns(OverviewView::Agents)
                    .iter()
                    .map(|column| agent_cell(&row, column.tag, self.checks.get(&row.pane)))
                    .collect();
                let on_cursor = focused && cursor == Some(row.pane);
                let cells = line(OverviewView::Agents, cells);
                self.row(index, row.pane, on_cursor, cells, cx)
            })
            .collect()
    }

    /// The notes: what the page shows, where the state of an agent comes
    /// from, and the keys.
    fn notes() -> Div {
        let note = |title: &str, text: &str, selector: &'static str| {
            div()
                .debug_selector(move || selector.into())
                .flex_none()
                .flex()
                .flex_col()
                .gap(m(PAD_SMALL))
                .child(page::note_title(t!(title).into_owned()))
                .child(page::note(t!(text).into_owned()))
        };
        div()
            .debug_selector(|| "overview-notes".into())
            .flex_none()
            .flex()
            .flex_col()
            .gap(m(2. * PAD))
            .child(note(
                "overview.note_what_title",
                "overview.note_what",
                "overview-note-what",
            ))
            .child(note(
                "overview.note_source_title",
                "overview.note_source",
                "overview-note-source",
            ))
            .child(note(
                "overview.note_keys_title",
                "overview.note_keys",
                "overview-note-keys",
            ))
    }
}

/// The mark of the chosen view: a bar under its word, inside its frame.
fn chosen_bar(tag: &'static str) -> Div {
    div()
        .debug_selector(move || format!("overview-view-chosen-{tag}"))
        .absolute()
        .left(m(PAD_SMALL))
        .right(m(PAD_SMALL))
        .bottom(m(CHOSEN_BAR))
        .h(m(CHOSEN_BAR))
        .bg(rgb(TEXT))
}

/// The cell of the label: the room the other columns leave. Its least
/// width is kept by [`line`], which leaves other columns out first.
fn label_cell() -> Div {
    div().flex_1().min_w(m(LABEL_NARROWEST))
}

/// The cells of a row, or the names above the rows, in the order of
/// [`columns`], one line high. The columns that stay are one group that
/// takes the room the others leave. Each of the others follows on the same
/// line where it fits whole; where it does not, it and those after it go
/// to a second line, which is not shown.
fn line(view: OverviewView, cells: Vec<Div>) -> Div {
    let mut staying = div()
        .flex_grow(1.)
        .flex_shrink(1.)
        .flex_basis(m(staying_width(view)))
        .min_w_0()
        .flex()
        .items_center()
        .gap(m(COLUMN_GAP));
    let mut others = Vec::new();
    for (column, cell) in columns(view).iter().zip(cells) {
        if column.stays {
            // Where even the columns that stay have no room beside the
            // least label (a page of 375 pixels at the largest text), they
            // give way together, and what stands in them is cut with the
            // sign of a cut: before, they kept their widths and lay over
            // each other and past the edge. The number stays whole: a pane
            // is named by it.
            let gives_way = column.width.is_some() && column.tag != "number";
            staying = staying.child(cell.when(gives_way, |cell| cell.flex_shrink(1.)));
        } else {
            others.push(cell);
        }
    }
    div()
        .flex_1()
        .min_w_0()
        .h(m(TEXT_LINE))
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(m(COLUMN_GAP))
        // The second line starts well below the first: nothing of it
        // shows in the row.
        .gap_y(m(ROW_HEIGHT))
        .overflow_hidden()
        .child(staying)
        .children(others)
}

/// A cell of a row of the view "Terminals".
fn terminal_cell(row: &TerminalRow, tag: &'static str) -> Div {
    let number = row.pane.0;
    let cell = match tag {
        "number" => number_cell(row.number),
        "label" => {
            let isolated = row
                .marks
                .iter()
                .any(|mark| matches!(mark, PaneMark::Isolated | PaneMark::IsolatedElsewhere));
            label_cell()
                .truncate()
                .text_color(rgb(TEXT))
                .when(isolated, |cell| cell.font_weight(gpui::FontWeight::BOLD))
                .child(as_data(&row.label))
        }
        "state" => {
            // The name for tests is on the text, which is as wide as the
            // cell.
            let state = div()
                .debug_selector(move || format!("overview-state-{number}"))
                .truncate()
                .text_color(rgb(if row.marks.is_empty() {
                    TEXT_FAINT
                } else {
                    TEXT
                }))
                .child(marks_text(&row.marks));
            return page::cell(STATE_WIDTH).child(state);
        }
        "directory" => text_cell(DIRECTORY_WIDTH, row.directory.as_deref().map(as_data)),
        "host" => text_cell(HOST_WIDTH, Some(as_data(&row.host))),
        "program" => text_cell(PROGRAM_WIDTH, row.program.as_deref().map(as_data)),
        "folder" => text_cell(
            FOLDER_WIDTH,
            row.folder
                .as_deref()
                .map(|folder| format!("{FOLDER_MARK} {}", as_data(folder))),
        ),
        _ => text_cell(
            TMUX_WIDTH,
            Some(if row.tmux {
                t!("overview.tmux_yes").into_owned()
            } else {
                t!("overview.tmux_no").into_owned()
            }),
        ),
    };
    cell.debug_selector(move || format!("overview-{tag}-{number}"))
}

/// A cell of a row of the view "Agents".
fn agent_cell(row: &AgentLine, tag: &'static str, checks: Option<&PaneChecks>) -> Div {
    let number = row.pane.0;
    let cell = match tag {
        "number" => number_cell(row.number),
        // The label of an isolated pane says so already, as it does in the
        // sidebar; the weight of its words marks it too.
        "label" => label_cell()
            .truncate()
            .text_color(rgb(TEXT))
            .when(row.isolated, |cell| {
                cell.font_weight(gpui::FontWeight::BOLD)
            })
            .child(as_data(&row.label)),
        "agent-state" => {
            // The mark of the state, and its colour where it lights a
            // lamp: amber only for an agent that waits for the user.
            let (mark, colour) = match row.state {
                Some(state) => (state.mark(), state.text()),
                None => (NOTHING, TEXT_FAINT),
            };
            // The name for tests is on what the cell holds, which is as
            // wide as the cell.
            let state = div()
                .debug_selector(move || format!("overview-agent-state-{number}"))
                .flex()
                .items_center()
                .gap(m(PAD_SMALL))
                .overflow_hidden()
                .child(div().flex_none().text_color(rgb(colour)).child(mark))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(TEXT))
                        .child(agent_state_text(row.state)),
                );
            return page::cell(AGENT_STATE_WIDTH).child(state);
        }
        "waits" => text_cell(WAITS_WIDTH, waits_and_checks(row.manager, checks)),
        "project" => {
            let project = row.project.as_ref().map(|project| match project {
                Project::Folder(name) => format!("{FOLDER_MARK} {}", as_data(name)),
                Project::Directory(directory) => as_data(directory),
            });
            text_cell(PROJECT_WIDTH, project)
        }
        "since" => text_cell(SINCE_WIDTH, since_text(row.tool.as_ref())),
        "subagents" => {
            let subagents = (row.manager.subagents > 0).then(|| row.manager.subagents.to_string());
            text_cell(SUBAGENTS_WIDTH, subagents)
        }
        _ => text_cell(SOURCE_WIDTH, Some(source_text(row.source))),
    };
    cell.debug_selector(move || format!("overview-{tag}-{number}"))
}

/// The cell of the number of a row.
fn number_cell(number: usize) -> Div {
    page::cell(NUMBER_WIDTH)
        .text_color(rgb(TEXT_MUTED))
        .child(number.to_string())
}

/// A cell with a text, cut with the sign of a cut where it is too long;
/// faint with a dash where there is nothing to say.
fn text_cell(width: f32, text: Option<String>) -> Div {
    let cell = page::cell(width).truncate();
    match text {
        Some(text) => cell.text_color(rgb(TEXT_MUTED)).child(text),
        None => cell.text_color(rgb(TEXT_FAINT)).child(NOTHING),
    }
}

impl Focusable for OverviewPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for OverviewPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.layout.step(window);
        let wide = step.notes_beside();
        let focused = self.focus_handle.is_focused(window);
        let band = page::band()
            .debug_selector(|| "overview-band".into())
            .child(
                page::band_title(t!("overview.title").into_owned())
                    .debug_selector(|| "overview-title".into()),
            )
            .child(self.views(window, cx))
            .child(Self::sessions(cx))
            .child(Self::back(cx));
        let (rows, empty) = match self.view {
            OverviewView::Terminals => (
                self.terminals(focused, cx),
                t!("overview.no_panes").into_owned(),
            ),
            OverviewView::Agents => (
                self.agents(focused, cx),
                t!("overview.no_agents").into_owned(),
            ),
        };
        // The hooks of the hosts stand with the names of the columns: the
        // rows stay the children that follow them, as the cursor counts.
        let head = match self.host_hooks_row() {
            Some(hosts) => div()
                .flex_none()
                .flex()
                .flex_col()
                .child(hosts)
                .child(Self::head(self.view))
                .into_any_element(),
            None => Self::head(self.view).into_any_element(),
        };
        let is_empty = rows.is_empty();
        // The table: the names of the columns, then a row each. The rows
        // are children of the part that scrolls, so that the cursor can be
        // brought into view by its place.
        let mut table = page_layout::main_part("overview-main", &self.scroll, page::MAIN_MAX_WIDTH)
            .px(m(PAD))
            .pb(m(2. * PAD))
            .child(head)
            .children(rows);
        if is_empty {
            table = table.child(
                page::note(empty)
                    .debug_selector(|| "overview-empty".into())
                    .px(m(PAD))
                    .py(m(PAD)),
            );
        }
        if !wide {
            table = table
                .child(page::rule().mt(m(2. * PAD)))
                .child(Self::notes().mt(m(PAD)).max_w(m(NOTES_WIDTH)));
        }
        let rail = wide.then(|| {
            page::rail("overview-rail")
                .debug_selector(|| "overview-rail".into())
                .child(Self::notes())
                .into_any_element()
        });
        let body = page_layout::body(table, rail);
        div()
            .id("overview-page")
            .debug_selector(|| "overview-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::previous))
            .on_action(cx.listener(Self::choose))
            .on_action(cx.listener(Self::toggle_simple_commands))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(band)
            .child(body)
            .child(self.layout.measure(step, cx))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// Seen in the built program on 31 December 2026: "anderswo isol…". The
    /// production change this fails for: a mark, or the column, being changed
    /// so that one mark alone does not fit. A cell is half an indent.
    #[test]
    fn every_single_mark_fits_the_column_of_the_state() {
        let marks = [
            "open",
            "minimized",
            "isolated",
            "isolated_elsewhere",
            "simple_unasked",
            "auto_mode",
            "server",
            "ended",
            "unreachable",
            "failed",
        ];
        for mark in marks {
            for language in ["de", "en"] {
                let says = crate::text(&format!("overview.state_{mark}"), language);
                let room = says.chars().count() as f32 * INDENT / 2.;
                assert!(room <= STATE_WIDTH, "{language}: {says}");
            }
        }
    }
    use mimir_proto::WaitsFor;

    fn shell(pane: u64, label: &str, directory: Option<&str>) -> PaneFacts {
        PaneFacts {
            pane: PaneId(pane),
            facts: Facts {
                label: label.to_owned(),
                fixed: false,
                directory: directory.map(str::to_owned),
                host: Some("pi5".to_owned()),
                session: None,
                pane,
            },
            program: Some("bash".to_owned()),
            tmux: false,
            folder: None,
            minimized: false,
            isolated: false,
            isolated_elsewhere: false,
            simple_commands_unasked: false,
            auto_mode: false,
            server: false,
            ending: None,
            agent: None,
        }
    }

    fn claude(from_hooks: bool) -> AgentFacts {
        AgentFacts {
            kind: AgentKind::ClaudeCode,
            state: Some(AgentState::Working),
            directory: Some("/home/u/mimir-rs".to_owned()),
            manager: Manager::default(),
            tool: None,
            from_hooks,
        }
    }

    #[test]
    fn a_pane_whose_simple_ai_commands_run_unasked_is_marked_after_its_isolation_and_ends() {
        let mut pane = shell(2, "bash", None);
        pane.simple_commands_unasked = true;
        pane.minimized = true;
        let rows = overview_rows(&[pane, shell(3, "zsh", None)]);
        assert_eq!(
            rows.terminals[0].marks,
            [PaneMark::Minimized, PaneMark::SimpleCommandsUnasked]
        );
        assert!(rows.terminals[1].marks.is_empty());
    }

    #[test]
    fn two_equal_panes_get_two_rows_that_do_not_look_alike() {
        let panes = [
            shell(1, "bash · ada", Some("~/a/ada")),
            shell(2, "bash · ada", Some("~/b/ada")),
        ];
        let rows = overview_rows(&panes);
        assert_eq!(rows.terminals.len(), 2);
        assert_ne!(rows.terminals[0].label, rows.terminals[1].label);
        // Numbered in the order given: that of the sidebar.
        assert_eq!(rows.terminals[0].number, 1);
        assert_eq!(rows.terminals[1].number, 2);
        // Told apart as the sidebar tells them apart.
        let facts: Vec<Facts> = panes.iter().map(|pane| pane.facts.clone()).collect();
        let labels: Vec<String> = rows.terminals.iter().map(|row| row.label.clone()).collect();
        assert_eq!(labels, distinct::distinct_labels(&facts));
        // Without an agent there is no row among the agents.
        assert!(rows.agents.is_empty());
    }

    #[test]
    fn the_labels_are_told_apart_in_the_order_of_the_panes_whatever_the_order_of_the_rows() {
        // The sidebar order puts pane 3 (in a folder) first; the labels are
        // still those the sidebar computes over the panes by number.
        let mut first = shell(3, "Shell", None);
        first.folder = Some("ops".to_owned());
        let panes = [first, shell(1, "Shell", None)];
        let rows = overview_rows(&panes);
        assert_eq!(rows.terminals[0].pane, PaneId(3));
        assert_eq!(rows.terminals[0].label, "Shell #3");
        assert_eq!(rows.terminals[1].label, "Shell #1");
    }

    #[test]
    fn a_row_says_its_host_directory_program_tmux_and_folder() {
        let mut pane = shell(4, "vim · src", Some("~/src"));
        pane.program = Some("vim".to_owned());
        pane.tmux = true;
        pane.folder = Some("mimir".to_owned());
        let rows = overview_rows(&[pane]);
        let row = &rows.terminals[0];
        assert_eq!(row.host, "pi5");
        assert_eq!(row.directory.as_deref(), Some("~/src"));
        assert_eq!(row.program.as_deref(), Some("vim"));
        assert!(row.tmux);
        assert_eq!(row.folder.as_deref(), Some("mimir"));
        assert!(row.marks.is_empty());
        assert_eq!(marks_text(&row.marks), "open");
    }

    #[test]
    fn minimised_isolated_and_ended_panes_are_listed_and_marked() {
        let mut minimised = shell(1, "one", None);
        minimised.minimized = true;
        let mut isolated = shell(2, "two", None);
        isolated.isolated = true;
        isolated.agent = Some(claude(true));
        let mut ended = shell(3, "three", None);
        ended.ending = Some(Ending::Ended);
        let mut lost = shell(4, "four", None);
        lost.ending = Some(Ending::Unreachable);
        lost.minimized = true;
        let rows = overview_rows(&[minimised, isolated, ended, lost]);
        let marks: Vec<Vec<PaneMark>> =
            rows.terminals.iter().map(|row| row.marks.clone()).collect();
        assert_eq!(
            marks,
            [
                vec![PaneMark::Minimized],
                vec![PaneMark::Isolated],
                vec![PaneMark::Ended],
                vec![PaneMark::Minimized, PaneMark::Unreachable],
            ]
        );
        assert_eq!(marks_text(&marks[3]), "minimised, not reachable");
        // The agent of an isolated pane is listed, and marked.
        assert_eq!(rows.agents.len(), 1);
        assert!(rows.agents[0].isolated);
        assert_eq!(rows.agents[0].pane, PaneId(2));
    }

    #[test]
    fn an_agent_from_the_hooks_with_subagents_says_what_it_waits_for() {
        let mut pane = shell(5, "Claude Code", Some("~/mimir-rs"));
        let mut agent = claude(true);
        agent.manager = Manager {
            subagents: 3,
            waits_for: Some(WaitsFor::Subagents),
        };
        agent.tool = Some(ToolCall {
            name: "Agent".to_owned(),
            running_for: Some(Duration::from_secs(75)),
        });
        pane.agent = Some(agent);
        let rows = overview_rows(&[pane]);
        let line = &rows.agents[0];
        assert_eq!(line.number, 1);
        assert_eq!(line.label, "Claude Code");
        assert_eq!(line.source, Source::Hooks);
        assert_eq!(line.manager.subagents, 3);
        // The directory of the agent, its last part: no folder.
        assert_eq!(
            line.project,
            Some(Project::Directory("mimir-rs".to_owned()))
        );
        assert_eq!(
            waits_text(line.manager).as_deref(),
            Some("waits for subagents")
        );
        let since = since_text(line.tool.as_ref()).expect("a tool runs");
        assert!(since.starts_with("Agent"), "{since}");
        assert!(since.contains(&crate::sidebar::format_duration(Duration::from_secs(75))));
        assert_eq!(source_text(line.source), "hooks");
        assert_eq!(agent_state_text(line.state), "working");
    }

    #[test]
    fn an_agent_from_the_session_file_in_a_folder_names_the_folder() {
        let mut pane = shell(6, "Claude Code", Some("~/x"));
        pane.folder = Some("ops".to_owned());
        let mut agent = claude(false);
        agent.state = None;
        agent.directory = None;
        pane.agent = Some(agent);
        let rows = overview_rows(&[pane]);
        let line = &rows.agents[0];
        assert_eq!(line.source, Source::SessionFile);
        assert_eq!(line.project, Some(Project::Folder("ops".to_owned())));
        assert_eq!(waits_text(line.manager), None);
        assert_eq!(since_text(line.tool.as_ref()), None);
        assert_eq!(source_text(line.source), "session file");
        assert_eq!(agent_state_text(line.state), "state unknown");
    }

    #[test]
    fn without_a_directory_of_its_own_an_agent_takes_that_of_its_pane() {
        let mut pane = shell(7, "Claude Code", Some("~/proj/web"));
        let mut agent = claude(true);
        agent.directory = None;
        pane.agent = Some(agent);
        let rows = overview_rows(&[pane]);
        assert_eq!(
            rows.agents[0].project,
            Some(Project::Directory("web".to_owned()))
        );
    }
}
