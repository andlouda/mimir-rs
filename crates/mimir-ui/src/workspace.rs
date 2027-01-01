//! The workspace of a window: terminal panes in splits, wired to the core.
//!
//! The core owns the programs. The workspace asks it for panes, hands it
//! what the user types and pastes, and shows what its events report. How the
//! panes share the window is the workspace's own business: keys move the
//! keyboard between them, the pointer drags their borders and the panes
//! themselves, and the core hears of none of it.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;

/// Folders with their panes, in the order of the folders.
type FolderPanes = Vec<(Folder, Vec<PaneId>)>;
/// Hosts with their panes that are in no folder.
type HostPanes = Vec<(String, Vec<PaneId>)>;
/// Who is told the agents of the panes, with the panes on an SSH host.
type AgentsSink = Box<dyn Fn(Vec<mimir_proto::PaneAgent>, std::collections::BTreeSet<u64>)>;

use gpui::{
    actions, div, fill, font, outline, point, prelude::*, px, relative, rgb, rgba, size,
    AnyElement, App, BorderStyle, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase,
    ElementId, Entity, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hitbox,
    HitboxBehavior, ImageFormat, InspectorElementId, KeyBinding, KeyDownEvent, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Position,
    SharedString, Style, Subscription, Task, TextAlign, TextRun, WeakEntity, Window,
};
use mimir_core::access::{Carried, Refusal, Void, SERVER_PROFILE};
use mimir_proto::control::{Change, RefusalCode};
use mimir_proto::{
    AgentStamp, ErrorCode, Event, Exit, GitHead, PaneAgent, PaneId, Request, Response, SecretSlot,
    SecretText, UploadSource, VaultStatus,
};
use mimir_term::{Terminal, TerminalOptions};
use rust_i18n::t;

use crate::agent_panel::{self, AgentPanel};
use crate::ai_page::{self, AiPage, AiPageEvent, AiState};
use crate::audit_page::{self, AuditPage, AuditPageEvent, AuditState};
use crate::client::CoreClient;
use crate::desktop_notice::{DesktopNotifier, SilentNotifier};
use crate::distinct::{self, Facts};
use crate::hooks_page::{self, HooksPage, HooksPageEvent, HooksSetup};
use crate::inbox::{self, Inbox};
use crate::known_hosts_page::{self, KnownHostsPage};
use crate::layout::{self, Layout};
use crate::link_opener::{LinkOpener, NoLinkOpener};
use crate::overview_page::{self, OverviewPage, OverviewView};
use crate::pane_folders::{Folder, PaneFolders};
use crate::pane_names::{self, PaneNames, SessionKey};
use crate::record_page::{self, RecordPage};
use crate::settings_entries::SettingsEntries;
use crate::settings_page::{
    self, KeyringHeld, PlaceKind, SettingsInfo, SettingsPage, SettingsPageEvent, TextSizeKept,
};
use crate::sidebar::{
    self, AgentRow, DirectoryGroup, FolderGroup, HostGroup, Overview, PageKind, ProfileRow,
    SessionRow, Sidebar, SidebarEvent,
};
use crate::split::{Axis, Border, Edge, Node, Rect, SplitTree};
use crate::ssh_page::{self, SaveRequest, SshPage, SshPageEvent};
use crate::startup::{Persistence, Settings};
use crate::tags;
use crate::terminal::{self, TerminalView, TerminalViewEvent};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{self, TextSize};
use crate::vault_content::VaultClipboard;
use crate::vault_page::{
    self, ImportHolds, KeptKey, KeptRow, KnownProfile, VaultPage, VaultPageEvent, VaultRefusal,
    VaultView,
};

mod access;
mod agent;
mod arrange;
mod asking_bar;
mod auto_mode;
mod bars;
mod branch;
pub mod button_hint;
mod client_forwards;
mod client_key;
mod closed;
mod confirm_lift;
mod connection_test;
mod copy_notice;
mod corner;
mod forwards;
mod held_calls;
mod held_input;
mod host_clipboard;
mod host_hooks;
mod hosts_without_pane;
mod known_hosts;
mod open_mode;
mod overview;
mod pane_access;
mod pane_rights;
mod past_sessions;
mod presets;
mod reads;
mod record;
mod restarted;
mod runtimes;
mod said;
mod shell_tag;
// What the window tells a test of itself, and the few things only a test
// does in it: only in a program built with test mode (docs/SPEC.md,
// "Testmodus").
#[cfg(feature = "test-mode")]
mod shown;
mod simple_commands;
mod ssh_keys;
mod standing;
mod titlebar;
mod tmux_offer;
mod unreached;
mod users_place;
mod way_line;
pub mod why_once;

pub use agent::{
    agent_width, held_agent_width, AGENTS_EVERY, AGENT_EVERY, AGENT_LEAST, AGENT_MOST, AGENT_WIDTH,
};

pub use access::{
    question_most, time_left_text, visible_text, Ask, ANSWER_REST, BLANK_RUN, QUESTION_LINES,
    QUESTION_SHARE, SHOW_QUESTIONS_KEYS,
};
pub(crate) use auto_mode::vault_lock_words;
pub use branch::BRANCHES_EVERY;
pub use hosts_without_pane::HOSTS_WITHOUT_PANE_EVERY;
pub use past_sessions::{Patience as ResumePatience, HELD_BACK};
pub use said::MessageKind;
pub use ssh_keys::{switch_offer_words, switched_words};

actions!(
    workspace,
    [
        /// Opens a pane to the right of the active one.
        SplitRight,
        /// Opens a pane below the active one.
        SplitDown,
        /// Ends the program of the active pane and closes the pane.
        ClosePane,
        /// Puts the sidebar away or brings it back.
        ToggleSidebar,
        /// Brings out the panel that shows what the agent of the active
        /// pane said, or puts it away.
        ToggleAgentPanel,
        /// Takes the active pane out of the arrangement; its program runs on.
        MinimizePane,
        /// Brings back the pane that was minimised last.
        RestorePane,
        /// Gives the active pane the room of all panes, or takes it back.
        ZoomPane,
        /// Opens the field in the header of the active pane in which the
        /// user names it.
        RenamePane,
        /// Shows the page with the settings in the place of the panes.
        OpenSettings,
        /// Shows the page with the SSH profiles in the place of the panes.
        OpenSsh,
        /// Shows the page with the log in the place of the panes.
        OpenAudit,
        /// Shows the page with the vault in the place of the panes.
        OpenVault,
        /// Shows the page with the earlier sessions of Claude Code in the
        /// place of the panes.
        OpenSessions,
        /// Isolates the active pane from AI clients, or ends its isolation.
        ToggleIsolation,
        /// Switches "AI may work" on (confirmed in the bar that comes) for
        /// every pane that is not isolated, or off at once.
        ToggleAutoMode,
        /// Ends that and auto mode of every pane at once.
        EndAllAutoMode,
        /// Shows the page "Verlauf" with the record of what the agents of
        /// the active pane did.
        ShowRecord,
        /// Says yes to what an AI client asks to do.
        AllowAi,
        /// Says no to what an AI client asks to do.
        RefuseAi,
        /// Brings the questions back that the user has hidden.
        ShowQuestions,
        /// Give the keyboard to the pane with this digit in the sidebar.
        Pane1,
        Pane2,
        Pane3,
        Pane4,
        Pane5,
        Pane6,
        Pane7,
        Pane8,
        Pane9,
        /// Gives the keyboard to the pane left of the active one.
        FocusLeft,
        /// Gives the keyboard to the pane right of the active one.
        FocusRight,
        /// Gives the keyboard to the pane above the active one.
        FocusUp,
        /// Gives the keyboard to the pane below the active one.
        FocusDown,
    ]
);

const KEY_CONTEXT: &str = "Workspace";
/// The size a pane is asked for before it has been laid out.
/// What a client is told about a session it may not reach: the same for
/// one that is not there, one a pane shows and one that is kept from
/// clients, so that the three cannot be told apart.
const NO_SESSION_WITHOUT_PANE: &str = "There is no such session without a pane.";

/// A refusal for a call that names something that is not there.
fn no_such(words: &str) -> Refusal {
    Refusal {
        code: RefusalCode::Invalid,
        message: words.to_owned(),
    }
}

/// What a client is told when the core did not open or end a forward:
/// fixed sentences, nothing of the host.
fn forward_refusal(problem: mimir_proto::ForwardProblem) -> Refusal {
    use mimir_proto::ForwardProblem as Problem;
    let (code, message) = match problem {
        Problem::NotConnected => (
            RefusalCode::Busy,
            "There is no connection to the host of this profile; a pane has to connect first. \
             Mimir does not log in for a forward.",
        ),
        Problem::PortTaken => (
            RefusalCode::Busy,
            "This port on this machine is forwarded already.",
        ),
        Problem::TooMany => (
            RefusalCode::Busy,
            "This profile has as many forwards as Mimir allows; end one first.",
        ),
        Problem::Refused => (
            RefusalCode::Busy,
            "The connection did not take the forward: another program on this machine may use \
             the port.",
        ),
        Problem::NotForwarded => (
            RefusalCode::Invalid,
            "No forward of this profile listens on this port.",
        ),
        Problem::UnknownProfile | Problem::NotSupported => {
            (RefusalCode::Invalid, "This profile cannot forward ports.")
        }
        Problem::LocalPort | Problem::RemotePort | Problem::RemoteHost => (
            RefusalCode::Invalid,
            "Mimir does not accept this forward as it is written.",
        ),
    };
    Refusal {
        code,
        message: message.to_owned(),
    }
}

const FIRST_COLUMNS: u16 = 80;
const FIRST_ROWS: u16 = 24;
// Colours become a theme with the settings.
const DIVIDER: u32 = theme::LINE;
const HEADER_ACTIVE: u32 = theme::SURFACE_RAISED;
const HEADER_INACTIVE: u32 = theme::SURFACE;
const HEADER_TEXT_ACTIVE: u32 = theme::TEXT;
const HEADER_TEXT_INACTIVE: u32 = theme::TEXT_MUTED;
/// Laid over the half of a pane on whose side a dragged pane would go, with
/// transparency so that the pane under it stays readable.
pub const DROP_ZONE: u32 = theme::DROP_VEIL;
const HEADER_HEIGHT: f32 = theme::ROW_HEIGHT;
/// The gap between neighbouring panes. The background shows through it as
/// the divider.
const GAP: f32 = 1.;
/// How wide the area is in which the pointer takes hold of a divider; the
/// line itself is too thin to hit.
const GRIP_WIDTH: f32 = 6.;
/// How far the pointer moves with a header held before the pane follows it.
/// Less than that is a click with an unsteady hand.
const DRAG_DISTANCE: f32 = 4.;

/// Registers the key bindings of the workspace and of its panes.
pub fn init(cx: &mut App) {
    terminal::init(cx);
    sidebar::init(cx);
    settings_page::init(cx);
    ai_page::init(cx);
    audit_page::init(cx);
    record_page::init(cx);
    known_hosts_page::init(cx);
    crate::sessions_page::init(cx);
    hooks_page::init(cx);
    overview_page::init(cx);
    ssh_page::init(cx);
    vault_page::init(cx);
    agent_panel::init(cx);
    inbox::init(cx);
    cx.bind_keys([
        KeyBinding::new("ctrl-,", OpenSettings, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-s", OpenSsh, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-k", OpenVault, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-l", OpenAudit, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-g", OpenSessions, Some(KEY_CONTEXT)),
        // The pane menu shows these keys beside its entries.
        KeyBinding::new(terminal::ISOLATION_KEYS, ToggleIsolation, Some(KEY_CONTEXT)),
        KeyBinding::new(terminal::AUTO_MODE_KEYS, ToggleAutoMode, Some(KEY_CONTEXT)),
        KeyBinding::new(
            terminal::AUTO_ALL_OFF_KEYS,
            EndAllAutoMode,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new(terminal::RECORD_KEYS, ShowRecord, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-y", AllowAi, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-n", RefuseAi, Some(KEY_CONTEXT)),
        KeyBinding::new(SHOW_QUESTIONS_KEYS, ShowQuestions, Some(KEY_CONTEXT)),
        crate::closing::key(KEY_CONTEXT),
        // With Shift a digit key arrives on Linux as the sign above the
        // digit; `digit_of_shifted_key` takes care of that. Alt and a digit
        // work on every layout that has its digits without Shift.
        KeyBinding::new("ctrl-shift-1", Pane1, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-2", Pane2, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-3", Pane3, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-4", Pane4, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-5", Pane5, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-6", Pane6, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-7", Pane7, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-8", Pane8, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-9", Pane9, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-1", Pane1, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-2", Pane2, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-3", Pane3, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-4", Pane4, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-5", Pane5, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-6", Pane6, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-7", Pane7, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-8", Pane8, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-9", Pane9, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-b", ToggleSidebar, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-p", ToggleAgentPanel, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-m", MinimizePane, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-o", RestorePane, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-z", ZoomPane, Some(KEY_CONTEXT)),
        KeyBinding::new(terminal::RENAME_KEYS, RenamePane, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-d", SplitRight, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-e", SplitDown, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-w", ClosePane, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-left", FocusLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-right", FocusRight, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-up", FocusUp, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-down", FocusDown, Some(KEY_CONTEXT)),
    ]);
    // The two keys that walk the tabs of the agents (`titlebar`).
    cx.bind_keys(crate::agent_tabs::keys(KEY_CONTEXT));
}

/// What a workspace starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstPanes {
    /// One pane. The programs of this workspace end with Mimir.
    Plain,
    /// As `Plain`, in a Mimir that was started beside another one: the
    /// sessions of this machine are the other one's, so this workspace
    /// neither asks for them nor offers them (docs/SPEC.md, "Zwei Mimir
    /// nebeneinander").
    Beside,
    /// Panes in tmux sessions: one for each of these sessions that Mimir
    /// made in an earlier run, or one in a new session if there is none.
    /// The sessions are asked for before the window opens; a workspace
    /// that asked by itself would wait for its answer behind the first
    /// frame, and that takes seconds with software rendering.
    Sessions(Vec<String>),
    /// As `Sessions`, and besides those the sessions of this machine that
    /// the last run kept and that are gone (the machine was started anew):
    /// each gets a new pane in a new session of the same name, in its old
    /// place, said to be new (docs/SPEC.md, "Lokale Panes nach einem
    /// Neustart des Rechners").
    Restarted {
        sessions: Vec<String>,
        anew: Vec<Anew>,
    },
}

/// A session of this machine that the last run kept and that is gone, to
/// be opened anew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anew {
    /// Its name, one of Mimir's making.
    pub session: String,
    /// Where its shell worked, as far as the last run knew.
    pub directory: Option<String>,
    /// Its pane was isolated: its new shell keeps its history in no file
    /// (docs/SPEC.md, "Kein gemeinsamer Verlauf der Shell"). Known here,
    /// because the pane is asked for before the window has the layout.
    pub isolated: bool,
}

/// The panes of this machine in the layout of the last run whose sessions
/// do not run (`running` is what Mimir's tmux server has): each with the
/// directory its shell worked in, as far as it is known, in the order of
/// their numbers. Only names of Mimir's making on this machine: a session
/// on a host has another, and a session whose pane had gone before the
/// last run ended is no pane to bring back.
pub fn gone_after_restart(layout: &Layout, running: &[String]) -> Vec<Anew> {
    let mut named: Vec<String> = Vec::new();
    if let Some(tree) = &layout.tree {
        let _ = tree.filter_map(&mut |name: &String| {
            named.push(name.clone());
            Some(())
        });
    }
    named.extend(layout.minimized.iter().cloned());
    let mut gone: Vec<(u64, String)> = named
        .into_iter()
        .filter(|name| !running.contains(name))
        .filter_map(|name| Some((session_number(&name)?, name)))
        .collect();
    gone.sort();
    gone.dedup();
    gone.into_iter()
        .map(|(_, session)| Anew {
            directory: layout.directories.get(&session).cloned(),
            isolated: layout.isolated.contains(&session),
            session,
        })
        .collect()
}

/// What the window knows of a pane that was opened anew after a restart
/// of the machine, for the line it shows until the pane is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reopened {
    /// The directory the shell was to start in.
    pub(crate) directory: Option<String>,
    /// Whether that directory was gone and the shell started at home.
    pub(crate) at_home: bool,
}

/// What the workspace tells its window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceEvent {
    /// The last pane is gone.
    Empty,
    /// The user isolated a pane or ended its isolation. Whoever lets AI
    /// clients in has to know before the next call.
    Isolated { pane: PaneId, isolated: bool },
    /// The user confirmed that the isolation of a pane ends. The pane stays
    /// isolated, here and in what is saved, until the owner says that the
    /// gate has let it go, or has not ([`Workspace::lift_decided`] with the
    /// same number).
    LiftWanted { pane: PaneId, number: u64 },
    /// The user said yes to the bar that asks before an isolation is
    /// lifted or simple commands run unasked (`confirm_lift`), by this
    /// way: for the audit log. What was confirmed follows as its own
    /// event.
    Confirmed {
        ticket: u64,
        what: mimir_core::access::Widening,
        way: mimir_core::access::AnswerWay,
    },
    /// The window asks the user whether to give an AI more: the gate is
    /// told, and holds the ticket of that number (`confirm_lift`).
    WideningAsked {
        ticket: u64,
        what: mimir_core::access::Widening,
    },
    /// The same for several things the user is asked about with one yes, all
    /// of them or none: the levels the page "AI" wants on at once. The gate
    /// holds one ticket for the list.
    WideningsAsked {
        ticket: u64,
        what: Vec<mimir_core::access::Widening>,
    },
    /// The bar with that ticket went without a yes.
    WideningDropped { ticket: u64 },
    /// The user asks something about settings presets on the page "Settings":
    /// the owner answers with [`Workspace::preset_narrowed`] or
    /// [`Workspace::say_of_presets`].
    Preset(settings_page::PresetRequest),
    /// The window asks the user before a preset opens these, all of them with
    /// one yes: the gate holds the ticket (`presets`).
    PresetAsked {
        ticket: u64,
        what: Vec<mimir_core::access::Widening>,
    },
    /// The user said yes to all of it, by this way. The owner answers with
    /// [`Workspace::preset_opened`].
    PresetConfirmed {
        ticket: u64,
        way: mimir_core::access::AnswerWay,
    },
    /// The user wants simple AI commands of a pane asked about again. The
    /// gate of the core says so in the next state of AI access; `site` is
    /// where the pane runs. Nothing in the window switches them on, so
    /// there is no word for it here.
    SimpleCommandsOff {
        pane: PaneId,
        site: mimir_core::access::PaneSite,
    },
    /// The gate said that this pane, which an AI client opened, takes auto
    /// mode over from the pane it was opened beside: now is the moment. The
    /// gate decides again and logs it.
    AutoInherit { pane: PaneId },
    /// The user ends auto mode of every pane, at once.
    AutoModeAllOff,
    /// The user's one switch, "AI may work": on (after the bar that asks) or
    /// off (at once). Only the gate decides, and says so in the next state
    /// of AI access.
    OpenMode { on: bool },
    /// While that switch is on: this pane is there and not isolated. The
    /// gate decides whether it becomes an open one, and logs it.
    OpenTakes {
        pane: PaneId,
        site: mimir_core::access::PaneSite,
    },
    /// The user asked for something on the page about AI that the
    /// workspace does not decide: a switch, a disconnect. Or that page was
    /// opened and asks for what is true now.
    Ai(AiPageEvent),
    /// The user changes the bar lists of the checking hook on the page
    /// "Hooks": the gate does it, and the next state of AI access says what
    /// holds.
    Bars(crate::hooks_page::BarChange),
    /// The page with the log wants the log read: it was opened, or the
    /// user asked for it. The log is on the disk and not the window's to
    /// read.
    AuditRequested,
    /// A pane shows a remembered session again whose entry (this id) says
    /// it was not isolated: whoever lets AI clients in holds it to the seal
    /// of that entry, before the next call.
    Held { pane: PaneId, entry: String },
    /// A pane on a host, with the id of its profile: whoever lets AI
    /// clients in keeps it from them while the profile counts as a server.
    PaneProfile { pane: PaneId, profile: String },
    /// The window knows now which session a pane shows, by its host and its
    /// name, also on the host of a server: whoever keeps the highest level
    /// of panes has to know before the next call
    /// (`Gate::set_pane_place`), so that a pane that comes back is never
    /// without the lower level the user gave it.
    SessionNamed {
        pane: PaneId,
        profile: Option<String>,
        session: String,
        /// Mimir made the session itself just now, and did not find it
        /// running.
        new: bool,
    },
    /// The window knows now which tmux session a pane shows, on the host of
    /// this profile or on this machine: whoever keeps the switches of panes
    /// asks the core when that session was made (`Request::SessionMade`)
    /// and tells the gate (`Gate::set_pane_session`).
    SessionShown {
        pane: PaneId,
        profile: Option<String>,
        session: String,
    },
    /// The pane that showed this session was closed, let go or lost for
    /// good, and no other pane shows it: what the user had switched on for
    /// it ends (`Gate::end_switch`), whether the session runs on or not. Its
    /// highest level and what they switched off stay with the session.
    /// Never said when Mimir itself ends.
    SessionLeft {
        pane: PaneId,
        profile: Option<String>,
        session: String,
    },
    /// The vault was opened, locked or changed (another format, another
    /// key, a way more or less, its seals made anew): what its seals let
    /// through is to be read anew (`docs/SPEC.md`, "Siegel über Einträge").
    VaultChanged,
}

struct Pane {
    view: Entity<TerminalView>,
    /// The title the program set.
    title: Option<String>,
    _subscriptions: [Subscription; 2],
}

/// The field in the header of a pane in which the user names it.
struct Naming {
    pane: PaneId,
    field: Entity<TextField>,
    /// What the field says, and that it lost the keyboard.
    _subscriptions: [Subscription; 2],
}

/// What the pointer does to the arrangement while its left button is held.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    /// A border between panes follows the pointer.
    Border {
        /// The border as `SplitTree::move_divider` knows it.
        pane: PaneId,
        edge: Edge,
        /// How far the pointer is ahead of the border in the direction the
        /// border moves in, so that the border does not jump to the pointer.
        grab: f32,
        /// Where the border was when the pointer took hold of it.
        start: f32,
    },
    /// The edge between the panes and the agent panel follows the pointer.
    /// What a move needs is all in here and was taken when the pointer
    /// took hold, see `Workspace::grab_agent_edge`.
    AgentEdge {
        /// How far the pointer was right of the edge then.
        grab: f32,
        /// How wide the window was then. The panel ends where the window
        /// ends, so this is the side of the panel that stays where it is,
        /// and what the limits of the panel follow from.
        window: f32,
        /// The width the user had chosen for the panel until then, if they
        /// had chosen one.
        start: Option<f32>,
    },
    /// The header of a pane is held.
    Pane {
        pane: PaneId,
        /// Where the button went down.
        pressed: Point<Pixels>,
        /// Whether the pointer has moved far enough for the pane to follow
        /// it. Until then a release is a click.
        moved: bool,
        /// Whether the press was on the name of the pane: a click there
        /// opens the field in which the pane is named.
        on_name: bool,
        /// The pane under the pointer and the side of it the dragged pane
        /// would take.
        target: Option<(PaneId, Edge)>,
    },
    /// The edge between the sidebar and the panes follows the pointer.
    ///
    /// Everything the drag needs is taken once, when the pointer takes
    /// hold, and kept here. A move computes the width from the pointer and
    /// these numbers alone: the room of the panes is as old as the last
    /// painted frame, and a pointer reports more often than a frame is
    /// painted, so a width that the drag itself has just changed must
    /// never be combined with it.
    Sidebar {
        /// Where the pointer was when it took hold, from the left of the
        /// window.
        pressed: f32,
        /// How wide the sidebar was when the pointer took hold of its edge.
        start: f32,
        /// The widest the sidebar may get in this drag: half of what it
        /// and the panes had together.
        most: f32,
        /// The width the user had chosen until then, if they had chosen one:
        /// what giving up the drag goes back to. The width at first follows
        /// the text size, and a number in its place would not.
        chosen: Option<f32>,
    },
}

/// A button in the header of a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderButton {
    /// Brings out the agent panel for this pane, which gets the keyboard,
    /// or puts the panel away if it is out for this pane. The only button
    /// that says what it is in a word, see `paint_button`.
    AgentPanel,
    /// Opens a pane to the right of this one.
    SplitRight,
    /// Opens a pane below this one.
    SplitDown,
    /// Gives this pane the room of all panes, or takes it back.
    Zoom,
    /// Takes this pane out of the arrangement.
    Minimize,
    /// Ends the program of this pane and closes it.
    Close,
}

/// The buttons from left to right. Where a header is too narrow for all of
/// them, the ones at the left go first.
const HEADER_BUTTONS: [HeaderButton; 6] = [
    HeaderButton::AgentPanel,
    HeaderButton::SplitRight,
    HeaderButton::SplitDown,
    HeaderButton::Zoom,
    HeaderButton::Minimize,
    HeaderButton::Close,
];
/// A button is a square of the header's height, with its sign in the
/// middle. This and the measures below are those at the default text size;
/// they are scaled where they are used.
const BUTTON_WIDTH: f32 = theme::ROW_HEIGHT;
/// How wide and how high the sign of a button is at most.
const SIGN: (f32, f32) = (12., 10.);
/// What a header keeps for its title before it shows a button.
const TITLE_ROOM: f32 = 72.;
/// One cell of the terminal's type in pixels, as the width of a word on a
/// button is counted: a little more than the typeface takes, so that what
/// is counted to fit does fit.
const CELL: f32 = theme::INDENT / 2.;
/// The least room a header keeps for the name of an isolated pane beside
/// the tags that never give way, in words: four characters. Where less is
/// left, "isolated" stands as its sign (`Workspace::isolated_as_sign`).
const NAME_BESIDE_MARKS: f32 = 4. * CELL;

/// How wide a button is. All are squares but the one for the agent panel:
/// that one has its sign in a square like the others and its word behind
/// it, with as much room after the word as a sign has beside it.
fn button_width(button: HeaderButton, scale: f32) -> f32 {
    // As high as the header, in whole pixels.
    let square = f32::from(theme::raster(BUTTON_WIDTH, scale));
    match button {
        HeaderButton::AgentPanel => {
            let word = t!("pane.agent_panel").chars().count() as f32 * CELL * scale;
            (square + word + (square - SIGN.0 * scale) / 2.).ceil()
        }
        HeaderButton::SplitRight
        | HeaderButton::SplitDown
        | HeaderButton::Zoom
        | HeaderButton::Minimize
        | HeaderButton::Close => square,
    }
}

/// The buttons a header shows and where, at its right end, at a text size
/// of this scale. The action for the agent panel only where `agent` says
/// so; the others stand where they stand either way.
/// `steadfast`: the width of the tags that never give way ("AI unasked",
/// "Server", "isolated") at the default text size; the buttons give way
/// before them.
fn header_buttons(
    header: Rect,
    scale: f32,
    agent: bool,
    steadfast: f32,
) -> Vec<(HeaderButton, Rect)> {
    let mut room = header.width - TITLE_ROOM * scale - steadfast * scale;
    let mut right = header.x + header.width;
    let mut shown = Vec::with_capacity(HEADER_BUTTONS.len());
    // From the right end, so that a button stands where it stands whatever
    // is left of it. The first that has no room ends the row: nothing
    // further left is shown in its place.
    for button in HEADER_BUTTONS.into_iter().rev() {
        if button == HeaderButton::AgentPanel && !agent {
            continue;
        }
        let width = button_width(button, scale);
        if width > room {
            break;
        }
        room -= width;
        right -= width;
        let place = Rect {
            x: right,
            width,
            ..header
        };
        shown.push((button, place));
    }
    shown.reverse();
    shown
}

/// The panes of a host by the Git directory they work in, as the sidebar
/// groups them: the host's name, and each directory with its panes.
type HostGroups = (String, Vec<(String, Vec<PaneId>)>);

/// A pane that is out of the arrangement. Its view and its program go on.
struct Minimized {
    pane: PaneId,
    /// The arrangement with the pane in it, and what was left without it.
    /// If nothing has changed since, the pane goes back exactly where it
    /// was, with the sizes of that time.
    before: SplitTree<PaneId>,
    after: SplitTree<PaneId>,
    /// Otherwise it goes beside this pane, on this side of it, if that pane
    /// is still shown.
    beside: Option<(PaneId, Edge)>,
}

pub struct Workspace {
    client: Rc<dyn CoreClient>,
    panes: HashMap<PaneId, Pane>,
    tree: SplitTree<PaneId>,
    /// The pane that has or last had the keyboard.
    active: Option<PaneId>,
    /// Where panes go that the core has answered for but not announced yet.
    placements: HashMap<PaneId, (PaneId, Edge)>,
    /// Something went wrong that the user has to know about.
    notice: Option<String>,
    /// What the start had to say, until the user closes it, one by one
    /// ([`Self::set_start_notices`]).
    start_notices: Vec<String>,
    /// What holds for the whole run: the vault is shut because of how Mimir
    /// was started, the sockets lie in a fallback directory. It is shown
    /// whenever nothing else is, until the user closes it, one by one
    /// ([`Self::set_standing_notices`]).
    standing: Vec<String>,
    /// The standing notices the user closed in this run.
    standing_closed: HashSet<String>,
    /// The panes whose box names no sender any more, each with its words,
    /// until the user closes them or the pane goes (`runtimes`).
    box_senders: Vec<(PaneId, String)>,
    /// The kinds whose words the user closed although what they say still
    /// holds (`said`). Nothing but the bars reads this.
    said_closed: HashSet<MessageKind>,
    /// The start shut the vault for this whole run
    /// ([`Self::set_vault_shut_by_start`]).
    vault_shut_by_start: bool,
    /// Something the user is told that is no failure: what was done at
    /// their wish, what an AI client did. It is said in the same place and
    /// without the colour of a failure, and a failure is read first.
    note: Option<String>,
    /// What the window said last about a yes that came to nothing
    /// (`said`): it goes with the next question.
    void_said: Option<String>,
    /// It was the log that took no entry.
    void_is_the_log: bool,
    /// The data directory does not open: what the window says about it for
    /// as long as it runs, in a bar of its own before every other notice
    /// (`standing`). While it is there every pane begins isolated.
    data_unusable: Option<String>,
    /// The panes whose login waits for the vault to be opened, with what
    /// the window says about it: it goes when the login waits no longer or
    /// the pane goes.
    vault_wanted: HashMap<PaneId, String>,
    /// The panes whose login asks the system's keyring right now, each
    /// with what the window says about it: gone when it asks no longer.
    keyring_asked: HashMap<PaneId, String>,
    /// The room all panes share, as painted in the last frame. Where each
    /// pane, header and border is follows from it and the tree.
    ///
    /// It is as old as the last painted frame. A handler that changes what
    /// the room depends on (the width of the sidebar, of the agent panel)
    /// must not compute from it again before the next frame: a pointer
    /// reports more often than a frame is painted. A drag takes what it
    /// needs once, when the pointer takes hold (see [`Drag::Sidebar`]).
    room: Option<Bounds<Pixels>>,
    drag: Option<Drag>,
    /// Whether new panes get a tmux session. Falls back to `None` for the
    /// rest of the run when tmux turns out not to be there.
    persistence: Persistence,
    /// The sessions of this machine belong to another Mimir that runs
    /// beside this one ([`FirstPanes::Beside`]).
    sessions_are_anothers: bool,
    /// The number in the name of the next new session.
    next_session: u64,
    /// The panes that are out of the arrangement, the one minimised last at
    /// the end.
    minimized: Vec<Minimized>,
    /// The pane that has the room of all panes for now.
    zoomed: Option<PaneId>,
    /// The button of a header the pointer is over.
    hovered: Option<(PaneId, HeaderButton)>,
    /// The tmux session of every pane that has one, as the core said when
    /// it opened the pane. The layout that is kept between runs names panes
    /// by it.
    sessions: HashMap<PaneId, String>,
    /// How many panes were asked for and not answered yet.
    awaited: usize,
    /// The layout of the last run, until every session has its pane.
    saved: Option<Layout>,
    /// The list of all panes at the left of the window.
    sidebar: Entity<Sidebar>,
    sidebar_shown: bool,
    /// What the sidebar calls this machine.
    host: String,
    _sidebar_events: Subscription,
    /// The panel that shows what the agent of the active pane said.
    agent_panel: Entity<AgentPanel>,
    _agent_panel_events: Subscription,
    /// Whether it is shown at the right of the panes.
    agent_shown: bool,
    /// How wide the user made it by dragging its edge, in this run or in
    /// an earlier one. `None` until they did: it then has its usual width.
    /// It is kept as it was chosen and held to the window where it is
    /// used.
    agent_wanted: Option<f32>,
    /// The pane the panel shows the agent of, with the stamp of the
    /// session it shows, if it shows one.
    agent_shows: Option<(PaneId, Option<AgentStamp>)>,
    /// The panes a question about the agent is on its way to the core
    /// for. A pane is not asked about again while its question is open.
    agent_asking: HashSet<PaneId>,
    /// Asks the core again and again while the panel is shown.
    agent_watch: Option<Task<()>>,
    /// The agent of every pane that has one, and what it does, as the core
    /// said last. The sidebar shows it.
    agents: HashMap<PaneId, PaneAgent>,
    /// Asks the core what the agents do, for as long as the window is
    /// there.
    _agents_watch: Option<Task<()>>,
    /// What the core last said about the agents when it said something:
    /// what a desktop notice is decided against. `None` until the first
    /// answer of the run. An answer that is none leaves it as it was, so
    /// that a core that could not look for a moment does not make every
    /// agent that waits look new.
    agents_heard: Option<HashMap<PaneId, PaneAgent>>,
    /// When a change of an agent is told on the desktop: "is done" once it
    /// has held, and one pane at most one notice of a state in a while
    /// ([`crate::desktop_notice::pace::Pace`]).
    notice_pace: crate::desktop_notice::pace::Pace,
    /// Since when the window counts each tool call that runs, and what
    /// draws the sidebar anew while one does.
    running_tools: agent::RunningClock,
    /// In which order the agents that wait began to: the inbox lists the
    /// one that has waited longest first.
    wait_order: HashMap<PaneId, u64>,
    next_wait: u64,
    /// The list of everyone who waits, shown in the place of the agent
    /// panel while `inbox_shown`.
    inbox: Entity<Inbox>,
    _inbox_events: Subscription,
    inbox_shown: bool,
    /// The last tool call of each agent that waits, as the core read it
    /// for the inbox, with the stamp of the session it was read from.
    inbox_calls: HashMap<PaneId, ReadCall>,
    /// The panes whose session is being asked for, for the inbox.
    inbox_asking: HashSet<PaneId>,
    /// Shows a notice on the desktop when an agent waits or is done and
    /// its pane is not in front. Silent until the program sets the real
    /// one ([`Workspace::set_notifier`]).
    notifier: Rc<dyn DesktopNotifier>,
    /// Opens the addresses the user chooses. Opens nothing until the
    /// program sets the real one ([`Workspace::set_link_opener`]).
    link_opener: Rc<dyn LinkOpener>,
    /// The page with the settings, while it is shown in the place of the
    /// panes, and what tells the workspace that the user wants back.
    settings: Option<(Entity<SettingsPage>, Subscription)>,
    /// What the page says about this installation.
    settings_info: SettingsInfo,
    /// How large the text is in the whole window. The window's rem size
    /// follows it (see `theme`); the workspace computes the headers of the
    /// panes from it.
    text_size: TextSize,
    /// The settings file a chosen text size is written to, if its place is
    /// known and the file was valid at the start.
    text_size_file: Option<PathBuf>,
    /// The settings as entries, where a chosen text size is kept since the
    /// settings file was taken over. Wins over `text_size_file`.
    text_size_entries: Option<SettingsEntries>,
    /// What the user asked for the pane that is requested right now, and for
    /// it alone (`runtimes`).
    wished_runtime: Option<mimir_proto::PaneRuntime>,
    /// The core said that this machine makes no box in this run, for a reason
    /// of its own (`WhyNoBox::is_machines`).
    machine_has_no_box: bool,
    /// The panes that run in a box, as the core said when it opened them.
    boxed: HashSet<PaneId>,
    /// Where the text size that is shown is kept, for the settings page.
    text_size_kept: TextSizeKept,
    /// The name of the keyboard layout, for the digits behind shifted keys.
    keyboard_layout: String,
    /// The page about AI, while it is shown in the place of the panes. Of
    /// the two pages one is shown at a time.
    ai: Option<(Entity<AiPage>, Subscription)>,
    /// What the page about AI shows, as its owner said last, and the time
    /// that state is of.
    ai_state: AiState,
    ai_now: Option<u64>,
    /// The page with the SSH profiles. Once opened it lives on, so that
    /// what was typed into it stays; `ssh_shown` says whether it is in the
    /// place of the panes right now.
    ssh: Option<(Entity<SshPage>, Subscription)>,
    ssh_shown: bool,
    /// The page with the log. Like the page with the profiles it lives on
    /// once opened, so that a filter set there stays.
    audit: Option<(Entity<AuditPage>, Subscription)>,
    audit_shown: bool,
    /// The page "Verlauf" with the record of the agents of a pane or a
    /// host, while it stands in the place of the panes.
    record: Option<(Entity<RecordPage>, Subscription)>,
    /// The page "Known hosts", while it stands in the place of the panes,
    /// and the pane whose host sent another key, if it is about one.
    known_hosts: Option<(Entity<KnownHostsPage>, Subscription)>,
    /// The page "Sessions", and what is held for resuming an earlier
    /// session of Claude Code (`past_sessions`).
    past: past_sessions::Past,
    /// The strip at the top of the window: the tabs of the agents, and the
    /// bar of the window where Mimir draws it (`titlebar`).
    strip: titlebar::Strip,
    changed_key_of: Option<PaneId>,
    /// How many times the vault was locked while this window ran. A read
    /// of something sealed with the vault that was asked for before a lock
    /// and is answered after it is dropped (finding M9 of the third review).
    vault_locks: u64,
    /// What "Copy the list" of the page "Verlauf" put on the clipboard from
    /// a record sealed with the vault.
    vault_clipboard: Entity<VaultClipboard>,
    /// The level of the record of this machine, as the core said it last.
    record_local: mimir_proto::RecordLevel,
    /// What the store says of that level where the core does not follow it
    /// (`RecordStatus::local_stored`), for the page "Hooks".
    record_stored: Option<mimir_proto::RecordLevel>,
    /// The page with the vault while it is shown. It is not kept behind
    /// the panes: what was typed into it goes with it.
    vault: Option<(Entity<VaultPage>, Subscription)>,
    /// The page with the hooks of Claude Code while it is shown. It reads
    /// the files anew each time it is opened.
    hooks: Option<(Entity<HooksPage>, Subscription)>,
    /// The page "Overview" while it is shown in the place of the panes. It
    /// is built anew from what the window holds whenever the sidebar is.
    overview: Option<(Entity<OverviewPage>, Subscription)>,
    /// The view of the overview an AI client asked for while another page
    /// was open: the overview comes when the user leaves that page.
    overview_pending: Option<OverviewView>,
    /// The page Settings, SSH or Log an AI client asked for while another
    /// page was open: it comes, without the keyboard, when the user leaves
    /// that page. Only the last wish of a client counts, the overview's or
    /// this.
    page_pending: Option<mimir_proto::control::Page>,
    /// What the calls of AI clients left for what comes later; see
    /// `users_place`.
    clients_hand: users_place::ClientsHand,
    /// The port forwards an AI client opened (profile and port here) that
    /// nobody has ended or replaced since; see `client_forwards`.
    client_forwards: HashSet<(String, u16)>,
    /// What the window asks the user to confirm before it widens what AI
    /// clients reach in a pane; see `confirm_lift`.
    lifting: Option<confirm_lift::Lift>,
    /// The same before a settings preset opens something; see `presets`.
    /// Never both.
    preset_asked: Option<presets::PresetQuestion>,
    /// How many such bars there were: each has its own number.
    lifts_asked: u64,
    /// What the user has just confirmed there, for the moment in which the
    /// window does it.
    lift_confirmed: Option<mimir_core::access::Widening>,
    /// The panes an AI client opened of whose auto mode the window has told
    /// the gate: each once; see `auto_mode`.
    auto_settled: std::collections::BTreeSet<u64>,
    /// The panes the window has told the gate of since the user's one switch
    /// went on, each once per state it was in; see `open_mode`.
    open_told: std::collections::BTreeSet<u64>,
    /// How the vault locks itself, as the core said it last: auto mode of
    /// every pane ends with it; see `auto_mode`. `None` until it said so.
    vault_auto_lock: Option<mimir_proto::VaultAutoLock>,
    /// Where the pane a client is just having opened begins
    /// ([`Ask::OpenIn`]).
    wished_directory: Option<String>,
    /// What that page works with: the two files, Mimir's hook and the
    /// audit log, as the owner said.
    hooks_setup: HooksSetup,
    /// How the vault stood when the core last said so, and what it keeps.
    vault_state: Option<(VaultStatus, Vec<mimir_proto::KeptSecret>)>,
    /// The profiles whose own shell settings the vault keeps, by id.
    vault_shell_settings: Vec<String>,
    /// The name of the vault and the ways into it, as the core last named
    /// them.
    vault_ways: Option<(String, Vec<mimir_proto::VaultWay>)>,
    /// What the hardware key that is plugged in said about itself when the
    /// page "Vault" last asked.
    vault_key: Option<mimir_proto::KeyStatus>,
    /// What that page shows, as its owner read it last, and the time that
    /// state is of.
    audit_state: AuditState,
    audit_now: Option<u64>,
    /// The profiles as the core listed them last, for what a host is
    /// called.
    profiles: Vec<mimir_proto::ssh::SshProfile>,
    /// What Mimir holds in the system's keyring, as the core said it last;
    /// `None` until it did. The settings page lists it.
    keyring_held: Option<KeyringHeld>,
    /// What the sidebar calls the host of a pane that is not on this
    /// machine.
    pane_hosts: HashMap<PaneId, String>,
    /// The panes whose profile asks for a session on the host that
    /// outlives the connection.
    wants_session: HashSet<PaneId>,
    /// The id of the SSH profile of every pane on a host: with it a pane
    /// comes back to its session.
    pane_profiles: HashMap<PaneId, String>,
    /// The panes for which a way back to their session is being asked for.
    coming_back: HashSet<PaneId>,
    /// The sessions of each profile on its host, as the core found them
    /// last over the connection that stands: with and without a pane.
    host_sessions: HashMap<String, Vec<String>>,
    /// The sessions on Mimir's own tmux server of this machine that no
    /// pane shows, as the core said last: only those of Mimir's making.
    local_sessions: Vec<String>,
    /// The sessions for which a pane is being asked for, on a host or on
    /// this machine.
    opening: HashSet<String>,
    /// The profiles for which a new pane is being asked for.
    connecting: HashSet<String>,
    /// The panes that are kept in a session on their host.
    kept: HashSet<PaneId>,
    /// The panes on a host that are known to have no session: their
    /// profile asks for none, or the host keeps none. What runs in them
    /// ends with the connection, and they say so where they are named.
    no_session: HashSet<PaneId>,
    /// The panes that take up a session an earlier run left, until the
    /// core says what they found there.
    taken_up: HashSet<PaneId>,
    /// Panes whose session on a host was made just now, until the session is
    /// told ([`WorkspaceEvent::SessionNamed`]).
    new_on_host: HashSet<PaneId>,
    /// The panes that came back to a session that was gone: their program
    /// is a new one. Said until the pane is used.
    restarted: HashSet<PaneId>,
    /// The panes of this machine opened anew after a restart of the
    /// machine, with where they were to start: for the line in the pane,
    /// shown while the pane is in `restarted`.
    reopened: HashMap<PaneId, Reopened>,
    /// Where the shell of each session of this machine works, as the core
    /// said last (session name to path): kept in the list of open
    /// sessions for a restart of the machine.
    directories: BTreeMap<String, String>,
    /// Where the window heard last what runs in the sessions of this
    /// machine without a pane and since when.
    local_details: Option<hosts_without_pane::Described>,
    /// The panes on a host whose shell started anew in this run: a new
    /// session, or a shell without one (`shell_tag`).
    fresh_shells: HashSet<PaneId>,
    /// How the shell of each such pane started, as its profile said when
    /// it did (`shell_tag`).
    shell_starts: HashMap<PaneId, mimir_proto::ssh::SshShell>,
    /// The profiles of which this run said that a settings file of the host
    /// may give an isolated shell a history file again.
    history_told: HashSet<String>,
    /// The panes whose host said that it keeps no session, before the
    /// window knew what their profile asks for.
    not_kept: HashSet<PaneId>,
    /// The panes that stay although their program has ended, and how it
    /// ended.
    ended: HashMap<PaneId, Exit>,
    /// The panes no AI client is told about. Only the user changes this,
    /// here in the window, and the profile of a server, whose panes begin
    /// isolated.
    isolated: HashSet<PaneId>,
    /// The panes in whose line an Escape was typed since the last Enter: a
    /// shell with the keys of vi reads what follows as commands
    /// ([`Workspace::note_keys`]).
    escaped: HashSet<PaneId>,

    /// The panes of this machine whose shell started isolated and keeps its
    /// history in no file. The shell of any other pane that is isolated,
    /// but for those of servers, began before, and the user is told so.
    no_history_file: HashSet<PaneId>,
    /// How many panes of servers are on their way: while one is, a pane
    /// the core announces before the window knows whose it is begins
    /// isolated (`docs/SPEC.md`, "Wofür ein Profil ist").
    server_opening: usize,
    /// The panes isolated only because a pane of a server was on its way
    /// when they came. They are let go once it is known that they are
    /// not one.
    unclaimed: HashSet<PaneId>,
    /// Panes whose session the user had isolated, as the core said
    /// ([`Event::PaneWasIsolated`]): isolated from the moment they are
    /// known, whatever else is not known of them yet, until the user lifts
    /// it.
    was_isolated: HashSet<PaneId>,
    /// Panes this window isolated because nothing proves that their session
    /// did not run isolated: one the kept list does not name, one that is
    /// resumed isolated. Until the user lifts it.
    unproven: HashSet<PaneId>,
    /// Panes whose isolation the user lifted, and not something the window
    /// learned about them.
    lifted_by_user: HashSet<PaneId>,
    /// The panes whose isolation the user confirmed to end and the gate has
    /// not decided on yet, with the number of the last yes.
    lifts_waiting: HashMap<PaneId, u64>,
    /// The panes whose title is not told to a client: it is of a time that
    /// is closed to clients (`closed`). With each how many more places the
    /// core will say it closes; at none, the next title is told again.
    titles_held: HashMap<PaneId, u8>,
    /// The panes whose output is closed to clients as the window feeds it
    /// into its own copy of the terminal (`closed`): from the user's
    /// lifting until the core has said where it closed (`None`), and for
    /// the pieces it closes behind that (their number).
    closes_as_fed: HashMap<PaneId, Option<u8>>,
    /// The panes whose request the core has answered: the window knows
    /// what they are.
    answered: HashSet<PaneId>,
    /// How many files are on their way to the host of a pane.
    uploads: HashMap<PaneId, usize>,
    /// What AI clients ask to do and the user has not answered yet, the
    /// oldest first.
    questions: VecDeque<access::Question>,
    /// Draws the bar anew once a second while a question stands, for the
    /// time it has left, and shows the question at the front once the
    /// window is the active one. `None` while no question stands.
    question_clock: Option<Task<()>>,
    /// How many of the offered words the user kept for "commands that
    /// begin so", for the question that stands (by its id).
    question_words: Option<(u64, usize)>,
    /// The question that stood at the front of the bar when the questions
    /// last changed, by its id. Another one that takes the front rests anew
    /// (`access`, `rest_new_front`): a key held down for the one before it
    /// answers nothing.
    question_front: Option<u64>,
    /// The question the bar was drawn with last, by its id: the one the
    /// keys answer.
    question_drawn: std::cell::Cell<Option<u64>>,
    /// What the window offers for hosts that keep no session although the
    /// profile of a pane asks for one, the oldest first. Nothing of it is
    /// kept beyond the run.
    tmux_offers: Vec<tmux_offer::ShownOffer>,
    /// The bar of "Insert public key…" of the pane menu, while it is open.
    key_picker: Option<ssh_keys::KeyPicker>,
    /// Mimir's SSH keys as the core last listed them: the page "Vault"
    /// shows them among what the vault keeps, since their secret part is
    /// there.
    ssh_key_list: Vec<mimir_proto::ssh::SshKeyInfo>,
    /// The words of each pane's row as the sidebar was last told them,
    /// for the places that name a pane as the sidebar does.
    shown_labels: HashMap<PaneId, String>,
    /// The panes in which `ssh-keygen` makes a key on the hardware key.
    keygens: HashMap<PaneId, ssh_keys::Keygen>,
    /// The key the hardware key refused `verify-required` for, while the
    /// window offers to make it without.
    keygen_retry: Option<ssh_keys::Keygen>,
    /// The panes that test the login of a profile, with the name of the
    /// profile (`docs/SPEC.md`, "Verbindung testen").
    /// The panes that test a login: the profile's name and how it logs in.
    connection_tests: HashMap<PaneId, (String, String)>,
    /// The profile a test of the connection is offered for, by its id,
    /// after it was switched to a key of Mimir's.
    test_offer: Option<String>,
    /// Why the connection of a pane on a host was not made, as the core
    /// said it: shown in the pane in Mimir's own words until it goes.
    unreached: HashMap<PaneId, mimir_proto::ssh::ConnectFailure>,
    /// Which key got in, for panes whose login with a chosen key went as
    /// the user's SSH settings say, until the user has read it.
    logged_in: HashMap<PaneId, mimir_proto::ssh::AcceptedKey>,
    /// What the window says once the core has failed
    /// ([`Event::CoreFailed`]): for good, and its panes keep what they
    /// showed.
    core_failed: Option<String>,
    /// What the window says while the core takes no turn and the watch over
    /// the vault has locked it ([`Event::CoreStalled`]), or once that watch
    /// cannot run ([`Event::VaultWatchFailed`]).
    core_stalled: Option<String>,
    /// The panes that did not take what was typed, with the number of the
    /// last input the core refused for them (`held_input`).
    input_held: HashMap<PaneId, u64>,
    /// The panes where the user closed the words about that, with the
    /// number of the last input sent until then: a later one that is
    /// refused says it again.
    input_held_closed: HashMap<PaneId, u64>,
    /// The panes where the user closed the words about a connection that
    /// was not made.
    unreached_closed: HashSet<PaneId>,
    /// How many inputs went to the core.
    inputs_sent: u64,
    /// The panes of connection tests that ask about the other keys of the
    /// SSH settings: their answer starts a test again, not a pane.
    login_tests: HashSet<PaneId>,
    /// The names the user gave panes. The user's text, never an
    /// instruction. AI clients are told them by `list_panes`, as data; no
    /// tool sets one.
    names: HashMap<PaneId, String>,
    /// Where the names of panes with a kept session are kept; `None`
    /// without a place for Mimir's data, and then a name lasts for the run.
    pane_names: Option<PaneNames>,
    /// The sessions this run made new. A name kept for such a session is
    /// left from a session of the same name that is gone: it is removed,
    /// not taken over.
    new_sessions: HashSet<String>,
    /// Every session of this machine that this run made, for as long as
    /// it runs (`standing`): any other one is from before this run.
    made_here: HashSet<String>,
    /// The sessions the list of the last run names, where this run keeps
    /// one (`standing`): a session from before that it does not name
    /// begins isolated.
    named_sessions: Option<std::collections::BTreeSet<String>>,
    /// The field in which the user names a pane, while it is open.
    naming: Option<Naming>,
    /// The folders of the sidebar, in their order. Kept in the store where
    /// there is one; for the run otherwise.
    folders: Vec<Folder>,
    /// The folder each pane in one is in, by the id of the folder.
    pane_folder: HashMap<PaneId, String>,
    /// Who is told the agents of the panes whenever they change: the gate
    /// of the control interface, for `wait_for`. With the panes that are
    /// on an SSH host.
    agents_told: Option<AgentsSink>,
    /// Where the folders and which session's pane is in which are kept;
    /// `None` without a place for Mimir's data.
    pane_folders: Option<PaneFolders>,
    /// Where the name of each pane stands in its header, as painted in the
    /// last frame: a click there opens the field for its name.
    name_spots: Vec<(PaneId, Bounds<Pixels>)>,
    /// The panes for which the core is being asked whether their shell
    /// waits, before they are closed.
    asking_to_close: HashSet<PaneId>,
    /// The panes that are being let go while their session runs on. Their
    /// name stays with the session.
    detaching: HashSet<PaneId>,
    /// Where in Git each pane works, as the core said last: what its row
    /// in the sidebar shows unless the user named the pane.
    branches: HashMap<PaneId, GitHead>,
    /// The top of the worktree each pane works in, as the core said last
    /// and as far as the window can show it: the group its row stands in
    /// under its host. Never told to a client.
    git_tops: HashMap<PaneId, String>,
    /// What runs in the foreground of each pane and where, as the core
    /// said last: what the header says where nothing better is known.
    foregrounds: HashMap<PaneId, mimir_proto::PaneForeground>,
    /// How loaded the host of each pane is, as the core said last: the
    /// last tag of its header.
    loads: HashMap<PaneId, mimir_proto::HostLoad>,
    /// Asks the core where in Git the panes work, for as long as the
    /// window is there.
    _branches_watch: Option<Task<()>>,
    /// What each host said last of its sessions: what runs in them and
    /// since when, by the id of the profile. For the sidebar alone.
    host_details: HashMap<String, hosts_without_pane::Described>,
    /// Tells the sidebar the ages of the sessions anew, and asks whether
    /// the connections of hosts without a pane stand, while there is
    /// anything of that to do (`hosts_watching`).
    _hosts_watch: Option<Task<()>>,
    hosts_watching: bool,
    /// The sessions whose pane was isolated when it went. No AI client is
    /// told of them, and a pane that shows one again is isolated.
    isolated_without_pane: HashSet<String>,
    /// The remembered sessions whose entry says they were not isolated,
    /// with the id of that entry, until a pane shows each again: that pane
    /// is held to the seal of the entry (`Gate::hold_pane`).
    held_sessions: HashMap<String, String>,
    /// The panes held so, with the id of their entry: a pane that takes the
    /// place of one is held as well.
    held_panes: HashMap<PaneId, String>,
    /// The sessions a seal keeps isolated (`Gate::isolated_by_seal`) whose
    /// panes this window isolated for it, once each in a run: the user may
    /// lift that isolation again, as any of the user's own.
    sealed_isolation_applied: HashSet<String>,
    /// The hooks of the SSH hosts: what the core said, what was read on a
    /// host, plans and the offer in a pane.
    host_hooks: host_hooks::HostHooksState,
    /// The window itself, for the listeners of what a pane shows.
    weak: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
}

/// The last tool call of an agent as the inbox shows it (name and on
/// what), with the stamp of the session it was read from.
type ReadCall = (Option<AgentStamp>, Option<(String, String)>);

impl EventEmitter<WorkspaceEvent> for Workspace {}

impl Workspace {
    /// A workspace that asks the core for its first panes right away.
    pub fn new(
        client: Rc<dyn CoreClient>,
        first: FirstPanes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sessions_are_anothers = first == FirstPanes::Beside;
        let persistence = match &first {
            FirstPanes::Plain | FirstPanes::Beside => Persistence::None,
            FirstPanes::Sessions(_) | FirstPanes::Restarted { .. } => Persistence::Tmux,
        };
        let sidebar = cx.new(Sidebar::new);
        let sidebar_events = cx.subscribe_in(&sidebar, window, Self::handle_sidebar_event);
        // The user comes to the window: a question that waited for that is
        // seen from now on.
        cx.observe_window_activation(window, |this, window, cx| {
            this.mark_front_shown(window, cx);
        })
        .detach();
        let agent_panel = cx.new(AgentPanel::new);
        let agent_panel_events =
            cx.subscribe_in(&agent_panel, window, Self::handle_agent_panel_event);
        let inbox = cx.new(Inbox::new);
        let inbox_events = cx.subscribe_in(&inbox, window, Self::handle_inbox_event);
        let mut workspace = Self {
            client,
            panes: HashMap::new(),
            tree: SplitTree::new(),
            active: None,
            placements: HashMap::new(),
            notice: None,
            note: None,
            void_said: None,
            void_is_the_log: false,
            vault_wanted: HashMap::new(),
            keyring_asked: HashMap::new(),
            room: None,
            drag: None,
            persistence,
            sessions_are_anothers,
            next_session: 1,
            minimized: Vec::new(),
            zoomed: None,
            hovered: None,
            sessions: HashMap::new(),
            awaited: 0,
            saved: None,
            sidebar,
            sidebar_shown: true,
            // The core says what the machine is called; until then a word
            // for it.
            host: t!("sidebar.this_machine").into_owned(),
            _sidebar_events: sidebar_events,
            agent_panel,
            _agent_panel_events: agent_panel_events,
            agent_shown: false,
            agent_wanted: None,
            agent_shows: None,
            agent_asking: HashSet::new(),
            agent_watch: None,
            agents: HashMap::new(),
            _agents_watch: None,
            agents_heard: None,
            notice_pace: crate::desktop_notice::pace::Pace::default(),
            running_tools: agent::RunningClock::default(),
            wait_order: HashMap::new(),
            next_wait: 0,
            inbox,
            _inbox_events: inbox_events,
            inbox_shown: false,
            inbox_calls: HashMap::new(),
            inbox_asking: HashSet::new(),
            notifier: Rc::new(SilentNotifier),
            link_opener: Rc::new(NoLinkOpener),
            settings: None,
            settings_info: SettingsInfo::default(),
            text_size: TextSize::DEFAULT,
            text_size_file: None,
            text_size_entries: None,
            wished_runtime: None,
            machine_has_no_box: false,
            boxed: HashSet::new(),
            text_size_kept: TextSizeKept::NoFile,
            keyboard_layout: cx.keyboard_layout().name().to_owned(),
            ssh: None,
            ssh_shown: false,
            audit: None,
            audit_shown: false,
            record: None,
            known_hosts: None,
            past: past_sessions::Past::default(),
            strip: titlebar::Strip::default(),
            changed_key_of: None,
            vault_locks: 0,
            vault_clipboard: cx.new(|_| VaultClipboard::default()),
            record_local: mimir_proto::RecordLevel::default(),
            record_stored: None,
            vault: None,
            hooks: None,
            overview: None,
            overview_pending: None,
            page_pending: None,
            clients_hand: users_place::ClientsHand::default(),
            client_forwards: HashSet::new(),
            lifting: None,
            preset_asked: None,
            lifts_asked: 0,
            lift_confirmed: None,
            auto_settled: std::collections::BTreeSet::new(),
            open_told: std::collections::BTreeSet::new(),
            vault_auto_lock: None,
            wished_directory: None,
            hooks_setup: HooksSetup::default(),
            vault_state: None,
            vault_shell_settings: Vec::new(),
            vault_ways: None,
            vault_key: None,
            audit_state: AuditState::default(),
            audit_now: None,
            profiles: Vec::new(),
            keyring_held: None,
            pane_hosts: HashMap::new(),
            wants_session: HashSet::new(),
            pane_profiles: HashMap::new(),
            coming_back: HashSet::new(),
            connecting: HashSet::new(),
            host_sessions: HashMap::new(),
            local_sessions: Vec::new(),
            opening: HashSet::new(),
            kept: HashSet::new(),
            no_session: HashSet::new(),
            taken_up: HashSet::new(),
            new_on_host: HashSet::new(),
            restarted: HashSet::new(),
            reopened: HashMap::new(),
            directories: BTreeMap::new(),
            local_details: None,
            fresh_shells: HashSet::new(),
            shell_starts: HashMap::new(),
            history_told: HashSet::new(),
            not_kept: HashSet::new(),
            ended: HashMap::new(),
            isolated: HashSet::new(),
            escaped: HashSet::new(),

            no_history_file: HashSet::new(),
            server_opening: 0,
            unclaimed: HashSet::new(),
            data_unusable: None,
            was_isolated: HashSet::new(),
            unproven: HashSet::new(),
            lifted_by_user: HashSet::new(),
            lifts_waiting: HashMap::new(),
            titles_held: HashMap::new(),
            closes_as_fed: HashMap::new(),
            answered: HashSet::new(),
            uploads: HashMap::new(),
            questions: VecDeque::new(),
            question_clock: None,
            question_words: None,
            question_front: None,
            question_drawn: std::cell::Cell::new(None),
            tmux_offers: Vec::new(),
            key_picker: None,
            ssh_key_list: Vec::new(),
            shown_labels: HashMap::new(),
            keygens: HashMap::new(),
            keygen_retry: None,
            connection_tests: HashMap::new(),
            test_offer: None,
            unreached: HashMap::new(),
            logged_in: HashMap::new(),
            login_tests: HashSet::new(),
            core_failed: None,
            start_notices: Vec::new(),
            standing: Vec::new(),
            standing_closed: HashSet::new(),
            box_senders: Vec::new(),
            said_closed: HashSet::new(),
            vault_shut_by_start: false,
            core_stalled: None,
            input_held: HashMap::new(),
            input_held_closed: HashMap::new(),
            unreached_closed: HashSet::new(),
            inputs_sent: 0,
            names: HashMap::new(),
            pane_names: None,
            new_sessions: HashSet::new(),
            made_here: HashSet::new(),
            named_sessions: None,
            naming: None,
            folders: Vec::new(),
            pane_folder: HashMap::new(),
            agents_told: None,
            pane_folders: None,
            name_spots: Vec::new(),
            asking_to_close: HashSet::new(),
            detaching: HashSet::new(),
            branches: HashMap::new(),
            git_tops: HashMap::new(),
            foregrounds: HashMap::new(),
            loads: HashMap::new(),
            _branches_watch: None,
            host_details: HashMap::new(),
            _hosts_watch: None,
            hosts_watching: false,
            isolated_without_pane: HashSet::new(),
            held_sessions: HashMap::new(),
            held_panes: HashMap::new(),
            sealed_isolation_applied: HashSet::new(),
            ai: None,
            ai_state: AiState::default(),
            ai_now: None,
            host_hooks: host_hooks::HostHooksState::default(),
            weak: cx.weak_entity(),
            focus_handle: cx.focus_handle(),
        };
        match first {
            FirstPanes::Plain | FirstPanes::Beside => workspace.open_pane(None, window, cx),
            FirstPanes::Sessions(sessions) => {
                workspace.reopen_sessions(&sessions, Vec::new(), window, cx)
            }
            FirstPanes::Restarted { sessions, anew } => {
                workspace.reopen_sessions(&sessions, anew, window, cx)
            }
        }
        // After the first panes were asked for: their sessions are on their
        // way to a pane and are not listed as without one.
        workspace.look_at_this_machine(window, cx);
        workspace.watch_agents(window, cx);
        workspace.watch_branches(cx);
        // How the hooks of the SSH hosts stand is the core's to say.
        workspace.ask_host_hooks(cx);
        workspace
    }

    /// Shows the sessions that are left from the last run, oldest first,
    /// and opens anew those of the last run that are gone; opens a first
    /// pane if there are none of Mimir's making either way.
    fn reopen_sessions(
        &mut self,
        sessions: &[String],
        anew: Vec<Anew>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut numbers: Vec<u64> = sessions
            .iter()
            .filter_map(|name| session_number(name))
            .collect();
        numbers.sort_unstable();
        numbers.dedup();
        // Only names of Mimir's making that do not run, each once, oldest
        // first.
        let mut anew: Vec<(u64, Anew)> = anew
            .into_iter()
            .filter_map(|gone| Some((session_number(&gone.session)?, gone)))
            .filter(|(number, _)| numbers.binary_search(number).is_err())
            .collect();
        anew.sort_by_key(|(number, _)| *number);
        anew.dedup_by_key(|(number, _)| *number);
        let last = numbers
            .last()
            .copied()
            .into_iter()
            .chain(anew.last().map(|(number, _)| *number))
            .max();
        match last {
            Some(last) => {
                // A name is never used twice, so that a session that is
                // still ending cannot be mistaken for a new one; a gone
                // one comes back under its own name, which no other has.
                self.next_session = last.saturating_add(1);
                for number in numbers {
                    self.request_pane(None, Some(session_name(number)), None, window, cx);
                }
                for (_, gone) in anew {
                    self.request_anew(gone, window, cx);
                }
            }
            None => self.open_pane(None, window, cx),
        }
    }

    /// The list of all panes.
    pub fn sidebar(&self) -> &Entity<Sidebar> {
        &self.sidebar
    }

    pub fn sidebar_shown(&self) -> bool {
        self.sidebar_shown
    }

    /// Whether the page with the settings is shown in the place of the
    /// panes.
    pub fn settings_shown(&self) -> bool {
        self.settings.is_some()
    }

    /// The page with the settings, while it is shown.
    pub fn settings_page(&self) -> Option<&Entity<SettingsPage>> {
        self.settings.as_ref().map(|(page, _)| page)
    }

    /// Tells the workspace what the settings page says about this
    /// installation.
    pub fn set_settings_info(&mut self, info: SettingsInfo, cx: &mut Context<Self>) {
        self.settings_info = info.clone();
        if let Some((page, _)) = &self.settings {
            page.update(cx, |page, cx| page.set_info(info, cx));
        }
    }

    /// The text size the window is drawn at.
    pub fn text_size(&self) -> TextSize {
        self.text_size
    }

    /// How much larger every measure is than at the default text size.
    fn scale(&self) -> f32 {
        self.text_size.scale()
    }

    /// Says where a text size the user chooses is written: the settings
    /// file, if its place is known. A file that was invalid at the start
    /// (`refused`) is never written; the choice then holds for this run,
    /// and the settings page says why.
    pub fn keep_text_size_in(&mut self, file: Option<PathBuf>, refused: bool) {
        self.text_size_kept = match (&file, refused) {
            (_, true) => TextSizeKept::FileInvalid,
            (None, false) => TextSizeKept::NoFile,
            (Some(_), false) => TextSizeKept::InFile,
        };
        self.text_size_file = file.filter(|_| !refused);
        self.text_size_entries = None;
    }

    /// Says that a text size the user chooses is kept as the setting
    /// `text_size`, an entry of its own (docs/SPEC.md, "Was Mimir sich über
    /// einen Neustart merkt, und wo").
    pub fn keep_text_size_in_entries(&mut self, entries: SettingsEntries) {
        self.text_size_kept = TextSizeKept::InEntry;
        self.text_size_file = None;
        self.text_size_entries = Some(entries);
    }

    /// Draws the whole window at this text size from the next frame on,
    /// without writing it anywhere. The panes find room for other numbers
    /// of cells and tell the core, which tells their programs.
    pub fn set_text_size(&mut self, size: TextSize, window: &mut Window, cx: &mut Context<Self>) {
        self.text_size = size;
        theme::apply_text_size(size, window);
        // The sidebar's width at first follows the text size; one the user
        // made holds.
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_scale(size.scale(), cx));
        self.tell_settings_text_size(cx);
        cx.notify();
    }

    /// The user chose a text size on the settings page: it applies at once
    /// and is written to the settings file, where there is one to write.
    pub fn choose_text_size(
        &mut self,
        size: TextSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(entries) = &self.text_size_entries {
            self.text_size_kept = match entries.save_text_size(size) {
                Ok(()) => TextSizeKept::InEntry,
                Err(error) => TextSizeKept::NotWritten(error.to_string()),
            };
        } else if let Some(file) = &self.text_size_file {
            self.text_size_kept = match Settings::save_text_size(file, size) {
                Ok(()) => TextSizeKept::InFile,
                Err(error) => TextSizeKept::NotWritten(error.to_string()),
            };
        }
        self.set_text_size(size, window, cx);
    }

    /// Tells the settings page, while it is shown, the text size and where
    /// it is kept.
    fn tell_settings_text_size(&self, cx: &mut Context<Self>) {
        if let Some((page, _)) = &self.settings {
            let (size, kept) = (self.text_size, self.text_size_kept.clone());
            page.update(cx, |page, cx| page.set_text_size(size, kept, cx));
        }
    }

    /// Tells the workspace what the core calls the machine the panes run
    /// on. An empty name changes nothing.
    pub fn set_host(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() || name == self.host {
            return;
        }
        self.host = name.to_owned();
        self.update_sidebar(cx);
    }

    /// Tells the workspace which keyboard layout is in use, by the name the
    /// system gives it. It decides which sign means which digit with Ctrl
    /// and Shift.
    pub fn set_keyboard_layout(&mut self, name: &str) {
        self.keyboard_layout = name.to_owned();
    }

    /// Whether the page with the SSH profiles is shown in the place of the
    /// panes.
    pub fn ssh_shown(&self) -> bool {
        self.ssh_shown
    }

    /// The page with the SSH profiles, once it was opened.
    pub fn ssh_page(&self) -> Option<&Entity<SshPage>> {
        self.ssh.as_ref().map(|(page, _)| page)
    }

    /// The page with the vault, while it is shown in the place of the
    /// panes.
    pub fn vault_page(&self) -> Option<&Entity<VaultPage>> {
        self.vault.as_ref().map(|(page, _)| page)
    }

    /// Tells the workspace where the settings files of Claude Code are,
    /// where Mimir's hook is, and which log a write of hooks goes into.
    pub fn set_hooks_setup(&mut self, setup: HooksSetup, cx: &mut Context<Self>) {
        self.hooks_setup = setup.clone();
        if let Some((page, _)) = &self.hooks {
            page.update(cx, |page, cx| page.set_setup(setup, cx));
        }
    }

    /// What a look at the program of the checking hook found: the page shows
    /// it, and what the user has to hear is said in a notice, whatever is on
    /// the screen.
    pub fn set_hook_program(&mut self, look: crate::hook_watch::Look, cx: &mut Context<Self>) {
        self.hooks_setup.compared = Some(look.program);
        self.hooks_setup.put_back |= look.put_back;
        let put_back = self.hooks_setup.put_back;
        if let Some((page, _)) = &self.hooks {
            page.update(cx, |page, cx| page.set_compared(look.program, put_back, cx));
        }
        if look.tell {
            let path = self.hooks_setup.hook_program.as_ref();
            let path = path.map(|path| path.display().to_string());
            let said = crate::hook_watch::text(look.program, &path.unwrap_or_default());
            self.show_notice(said, cx);
        }
    }

    /// The page with the hooks, while it is shown in the place of the
    /// panes.
    pub fn hooks_page(&self) -> Option<&Entity<HooksPage>> {
        self.hooks.as_ref().map(|(page, _)| page)
    }

    /// The page "Overview", while it is shown in the place of the panes.
    pub fn overview_page(&self) -> Option<&Entity<OverviewPage>> {
        self.overview.as_ref().map(|(page, _)| page)
    }

    /// Whether the page with the log is shown in the place of the panes.
    pub fn audit_shown(&self) -> bool {
        self.audit_shown
    }

    /// The page with the log, once it was opened.
    pub fn audit_page(&self) -> Option<&Entity<AuditPage>> {
        self.audit.as_ref().map(|(page, _)| page)
    }

    /// Tells the workspace what the log holds, as its owner just read it.
    /// `now` is the time of that reading, in milliseconds since the Unix
    /// epoch.
    pub fn set_audit_state(&mut self, mut state: AuditState, now: u64, cx: &mut Context<Self>) {
        self.name_profiles(&mut state.entries);
        self.audit_state = state.clone();
        self.audit_now = Some(now);
        if let Some((page, _)) = &self.audit {
            page.update(cx, |page, cx| {
                page.set_state(state, cx);
                page.set_now(now, cx);
            });
        }
    }

    /// Puts what the user calls a profile in the place of its id in the
    /// rows of the log. The id of a profile that is not there stays: the
    /// log does not pretend to know more than it holds.
    fn name_profiles(&self, rows: &mut [crate::ai_page::LogRow]) {
        for row in rows {
            let name = row.profile.as_ref().and_then(|id| {
                let profile = self.profiles.iter().find(|profile| profile.id == *id)?;
                Some(profile.label())
            });
            if name.is_some() {
                row.profile = name;
            }
            // The same for a client the user made or changed.
            let client = row
                .allowed_by
                .as_deref()
                .and_then(mimir_core::client_keys::read_named)
                .and_then(|id| {
                    self.ai_state
                        .ai_clients
                        .iter()
                        .find(|client| client.id == id)
                });
            if let Some(client) = client {
                row.allowed_by = Some(mimir_core::client_keys::named_in_log(&client.name));
            }
        }
    }

    /// Whether the page about AI is shown in the place of the panes.
    pub fn ai_shown(&self) -> bool {
        self.ai.is_some()
    }

    /// The page about AI, while it is shown.
    pub fn ai_page(&self) -> Option<&Entity<AiPage>> {
        self.ai.as_ref().map(|(page, _)| page)
    }

    /// What the window says at its top while the developer mode is on;
    /// `None` while it is off.
    pub fn developer_mark(&self) -> Option<String> {
        let mode = self.ai_state.developer;
        // Switched on and not holding (no seal, or the vault is locked):
        // the window does not say it is on.
        if !mode.on || self.ai_state.developer_withheld {
            return None;
        }
        Some(if mode.ssh {
            t!("developer.mark_ssh").into_owned()
        } else {
            t!("developer.mark").into_owned()
        })
    }

    /// Tells the workspace what is true of AI access right now: the page
    /// about AI shows it, and the sidebar says whether clients are
    /// connected. `now` is the time this state is of, in milliseconds
    /// since the Unix epoch.
    pub fn set_ai_state(&mut self, state: AiState, now: u64, cx: &mut Context<Self>) {
        let clients = state.clients.len();
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_ai_clients(clients, cx));
        // The mark of the developer mode is drawn by the workspace itself.
        if self.ai_state.developer != state.developer
            || self.ai_state.developer_withheld != state.developer_withheld
        {
            cx.notify();
        }
        // The marks of the panes a seal keeps back follow at once: opening
        // the vault takes them away without a restart.
        // So do those of the panes isolated in another window. What the mark
        // says hangs on the state of the vault as well (`withheld_mark`).
        let withheld_changed = self.ai_state.withheld_panes != state.withheld_panes
            || self.ai_state.seals != state.seals
            || self.ai_state.isolated_elsewhere != state.isolated_elsewhere;
        let before = std::mem::replace(&mut self.ai_state, state.clone());
        if before.levels_wait.is_some() && state.levels_wait.is_none() {
            self.take_back_void();
            cx.notify();
        }
        // A pane that shows a session a seal keeps isolated is isolated as
        // soon as the gate can tell (the vault opened), once in the run.
        if before.isolated_by_seal != state.isolated_by_seal {
            self.isolate_sealed_sessions(cx);
        }
        if withheld_changed {
            self.update_sidebar(cx);
            cx.notify();
        }
        // The marks of the panes whose simple AI commands run unasked, and
        // the words of their menus, follow what the gate says.
        if self.simple_commands_changed(&before, &state) {
            self.update_sidebar(cx);
            cx.notify();
        }
        if self.auto_mode_changed(&before, &state, cx) {
            self.update_sidebar(cx);
            cx.notify();
        }
        // The user's one switch: what it says, and the panes it opens.
        if self.open_mode_changed(&before, &state, cx) {
            cx.notify();
        }
        // So does the mark of a pane with a lower level of its own, which
        // hangs on the switches of the levels as well.
        // And the mark of a pane with sets of approvals on.
        if before.pane_levels != state.pane_levels
            || before.levels != state.levels
            || before.pane_sets != state.pane_sets
        {
            self.update_sidebar(cx);
            cx.notify();
        }
        self.ai_now = Some(now);
        self.tell_bars(cx);
        // The overview says where the checking hook only bars.
        if before.local_hook != state.local_hook {
            self.tell_host_hooks(cx);
        }
        // The page "Vault" says how many entries wait to be confirmed.
        if before.unconfirmed.len() != state.unconfirmed.len() {
            let view = self.vault_view();
            if let Some((page, _)) = &self.vault {
                page.update(cx, |page, cx| page.set_view(view, cx));
            }
        }
        if let Some((page, _)) = &self.settings {
            page.update(cx, |page, cx| page.set_presets(&state, cx));
        }
        if let Some((page, _)) = &self.ai {
            let rows = self.pane_rows();
            page.update(cx, |page, cx| {
                page.set_state(state, cx);
                page.set_panes(rows, cx);
                page.set_now(now, cx);
            });
        }
    }

    /// The panes that are minimised, the one minimised last at the end.
    pub fn minimized_panes(&self) -> Vec<PaneId> {
        self.minimized.iter().map(|entry| entry.pane).collect()
    }

    /// The pane that has the room of all panes, if one has.
    pub fn zoomed_pane(&self) -> Option<PaneId> {
        self.zoomed
    }

    fn is_minimized(&self, pane: PaneId) -> bool {
        self.minimized.iter().any(|entry| entry.pane == pane)
    }

    pub fn tree(&self) -> &SplitTree<PaneId> {
        &self.tree
    }

    pub fn active_pane(&self) -> Option<PaneId> {
        self.active
    }

    pub fn pane_view(&self, pane: PaneId) -> Option<&Entity<TerminalView>> {
        self.panes.get(&pane).map(|pane| &pane.view)
    }

    /// What a pane is called without the name the user gave it: the title
    /// its program set, or what the pane is if the program set none. This
    /// is the title AI clients are told; the name the user gave is told
    /// beside it, as data (`list_panes`).
    pub fn pane_label(&self, pane: PaneId) -> Option<String> {
        let title = self.panes.get(&pane)?.title.as_deref().map(str::trim);
        let label = match title {
            Some(title) if !title.is_empty() => title.to_owned(),
            _ => t!("pane.shell").into_owned(),
        };
        Some(self.described_with_isolation(pane, label))
    }

    /// What the header of a pane says (`docs/SPEC.md`, "Panes",
    /// Kopfzeile): the name the user gave it, else the agent Mimir found
    /// in it, else the title its program set, else the program in its
    /// foreground and where that works, else "Shell"; for a pane on an SSH
    /// host without a name with the host behind it; with what is to be
    /// said about the state of the pane.
    pub fn pane_heading(&self, pane: PaneId) -> Option<String> {
        let label = self.distinct_heading(pane)?;
        Some(self.described(pane, label))
    }

    /// What tells a pane apart from the others it would look like, for its
    /// header: see `distinct`. A name the user gave stays as it is.
    fn distinct_heading(&self, pane: PaneId) -> Option<String> {
        self.panes.get(&pane)?;
        let mut all: Vec<PaneId> = self.panes.keys().copied().collect();
        all.sort_unstable();
        let facts: Vec<Facts> = all
            .iter()
            .map(|other| self.facts(*other, self.plain_heading(*other).unwrap_or_default()))
            .collect();
        all.iter()
            .zip(distinct::distinct_labels(&facts))
            .find(|(other, _)| **other == pane)
            .map(|(_, label)| label)
    }

    /// What is known of a pane for telling it apart, with the label it
    /// would have.
    pub(crate) fn facts(&self, pane: PaneId, label: String) -> Facts {
        Facts {
            label,
            fixed: self.names.contains_key(&pane),
            directory: self
                .foregrounds
                .get(&pane)
                .and_then(|front| front.directory.clone()),
            host: Some(
                self.pane_hosts
                    .get(&pane)
                    .cloned()
                    .unwrap_or_else(|| self.host.clone()),
            ),
            session: self.sessions.get(&pane).cloned(),
            pane: pane.0,
        }
    }

    /// The header of a pane before it is told apart from the others.
    fn plain_heading(&self, pane: PaneId) -> Option<String> {
        let label = self.pane_caption(pane)?;
        // The user's own name stands as they wrote it.
        let host = self
            .pane_hosts
            .get(&pane)
            .filter(|_| !self.names.contains_key(&pane));
        Some(match host {
            Some(host) => t!("pane.on_host", label = label, host = host).into_owned(),
            None => label,
        })
    }

    /// What tells a pane apart, without its host and its state: the name,
    /// the agent, the title, the program in the foreground, "Shell".
    pub(crate) fn pane_caption(&self, pane: PaneId) -> Option<String> {
        let held = self.panes.get(&pane)?;
        if let Some(name) = self.names.get(&pane) {
            return Some(name.clone());
        }
        // `ssh-keygen` making a key: said by what it does, not as a shell.
        if let Some(keygen) = self.keygen_caption(pane) {
            return Some(keygen);
        }
        if let Some(agent) = self.agents.get(&pane) {
            return Some(agent_product(agent.kind));
        }
        if let Some(title) = held.title.as_deref().and_then(shown_title) {
            return Some(title);
        }
        let front = self.foregrounds.get(&pane);
        let program = front.and_then(|front| front.program.clone());
        // The last part of where it works; the home directory is "~".
        let directory = front
            .and_then(|front| front.directory.as_deref())
            .map(distinct::last_part)
            .filter(|part| !part.is_empty());
        Some(match (program, directory) {
            (Some(program), Some(directory)) => {
                t!("pane.program_in", program = program, directory = directory).into_owned()
            }
            (Some(only), None) | (None, Some(only)) => only,
            (None, None) => t!("pane.shell").into_owned(),
        })
    }

    /// The name the user gave a pane, if they gave it one.
    pub fn pane_name(&self, pane: PaneId) -> Option<&str> {
        self.names.get(&pane).map(String::as_str)
    }

    /// The pane whose name is being edited in its header, and what the
    /// field holds right now.
    pub fn naming(&self, cx: &App) -> Option<(PaneId, String)> {
        self.naming
            .as_ref()
            .map(|naming| (naming.pane, naming.field.read(cx).text().to_owned()))
    }

    /// From now on the names of panes with a kept session are kept in this
    /// store, and come back with their sessions. To be called right after
    /// [`Workspace::new`], before the core has answered for a pane.
    pub fn keep_pane_names(&mut self, names: PaneNames) {
        self.pane_names = Some(names);
    }

    /// From now on the folders of the sidebar, and which session's pane is
    /// in which, are kept in this store; the folders it holds are shown
    /// at once. To be called right after [`Workspace::new`], like
    /// [`Workspace::keep_pane_names`].
    pub fn keep_pane_folders(&mut self, folders: PaneFolders) {
        match folders.folders() {
            Ok(kept) => self.folders = kept,
            Err(_) => self.notice = Some(t!("notice.folders_not_read").into_owned()),
        }
        self.pane_folders = Some(folders);
    }

    /// The folders of the sidebar in their order: id and name.
    pub fn folders(&self) -> Vec<(String, String)> {
        self.folders
            .iter()
            .map(|folder| (folder.id.clone(), folder.name.clone()))
            .collect()
    }

    /// The id of the folder a pane is in, if it is in one.
    pub fn pane_folder(&self, pane: PaneId) -> Option<&str> {
        self.pane_folder.get(&pane).map(String::as_str)
    }

    /// The field for the name of a folder in the sidebar, while it is
    /// open, and what it holds.
    pub fn folder_naming(&self, cx: &App) -> Option<String> {
        self.sidebar.read(cx).folder_name_field(cx)
    }

    /// Makes a folder at the end of the folders and puts `pane` into it,
    /// if one is named. The name has to be one the field for names leaves
    /// and not empty; otherwise no folder is made. Returns its id.
    pub fn create_folder(
        &mut self,
        name: &str,
        pane: Option<PaneId>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let Ok(Some(name)) = pane_names::normalized(name) else {
            return None;
        };
        let Ok(id) = mimir_core::store::Store::new_id() else {
            self.notice = Some(t!("notice.folder_not_made").into_owned());
            cx.notify();
            return None;
        };
        if let Some(store) = &self.pane_folders {
            if store.create_with_id(&id, &name).is_err() {
                self.notice = Some(t!("notice.folder_not_kept").into_owned());
            }
        }
        self.folders.push(Folder {
            id: id.clone(),
            name,
        });
        if let Some(pane) = pane {
            self.put_in_folder(pane, Some(id.clone()), cx);
        }
        self.update_sidebar(cx);
        cx.notify();
        Some(id)
    }

    /// Gives a folder another name. `false` if there is no such folder or
    /// the name is none a folder may have.
    pub fn rename_folder(&mut self, id: &str, name: &str, cx: &mut Context<Self>) -> bool {
        let Ok(Some(name)) = pane_names::normalized(name) else {
            return false;
        };
        let Some(folder) = self.folders.iter_mut().find(|folder| folder.id == id) else {
            return false;
        };
        folder.name = name.clone();
        if let Some(store) = &self.pane_folders {
            if store.rename(id, &name).is_err() {
                self.notice = Some(t!("notice.folder_not_kept").into_owned());
            }
        }
        self.update_sidebar(cx);
        cx.notify();
        true
    }

    /// Moves a folder one place up or down. `false` if there is no such
    /// folder; at the top or the bottom it stays and that is no failure.
    pub fn move_folder(&mut self, id: &str, up: bool, cx: &mut Context<Self>) -> bool {
        let Some(place) = self.folders.iter().position(|folder| folder.id == id) else {
            return false;
        };
        let to = if up {
            place.checked_sub(1)
        } else {
            Some(place + 1).filter(|to| *to < self.folders.len())
        };
        if let Some(to) = to {
            self.place_folder(id, to, cx);
        }
        true
    }

    /// Puts a folder at this place among the folders, counted from 0 in
    /// the order the others have without it; a place past the end is the
    /// end. This is where a folder dragged in the sidebar goes, and what
    /// moving it up or down does one place at a time. `false` if there is
    /// no such folder.
    pub fn place_folder(&mut self, id: &str, place: usize, cx: &mut Context<Self>) -> bool {
        let Some(from) = self.folders.iter().position(|folder| folder.id == id) else {
            return false;
        };
        let to = place.min(self.folders.len() - 1);
        if from != to {
            let folder = self.folders.remove(from);
            self.folders.insert(to, folder);
            if let Some(store) = &self.pane_folders {
                let order: Vec<String> = self.folders.iter().map(|f| f.id.clone()).collect();
                if store.reorder(&order).is_err() {
                    self.notice = Some(t!("notice.folder_not_kept").into_owned());
                }
            }
            self.update_sidebar(cx);
            cx.notify();
        }
        true
    }

    /// Removes a folder. Its panes stay open and stand under their hosts
    /// again: no pane is closed and no program ends. `false` if there is
    /// no such folder.
    pub fn remove_folder(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let before = self.folders.len();
        self.folders.retain(|folder| folder.id != id);
        if self.folders.len() == before {
            return false;
        }
        self.pane_folder.retain(|_, folder| folder != id);
        if let Some(store) = &self.pane_folders {
            if store.remove(id).is_err() {
                self.notice = Some(t!("notice.folder_not_kept").into_owned());
            }
        }
        self.update_sidebar(cx);
        cx.notify();
        true
    }

    /// Puts a pane into a folder, or with `None` out of its folder, and
    /// keeps that with its session if it has one. `false` if there is no
    /// such pane or folder.
    pub fn put_in_folder(
        &mut self,
        pane: PaneId,
        folder: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.panes.contains_key(&pane) {
            return false;
        }
        if let Some(folder) = &folder {
            if !self.folders.iter().any(|known| known.id == *folder) {
                return false;
            }
        }
        match &folder {
            Some(folder) => self.pane_folder.insert(pane, folder.clone()),
            None => self.pane_folder.remove(&pane),
        };
        if let (Some(key), Some(store)) = (self.name_key(pane), &self.pane_folders) {
            let kept = match &folder {
                Some(folder) => store.put_member(&key, folder).is_ok(),
                None => store.remove_member(&key).is_ok(),
            };
            if !kept {
                self.notice = Some(t!("notice.folder_not_kept").into_owned());
            }
        }
        self.update_sidebar(cx);
        cx.notify();
        true
    }

    /// The session of a pane has become known: a folder the pane is in
    /// already is kept for the session; otherwise the folder kept for the
    /// session, if one is and it is there, is the pane's. A session this
    /// run made new takes over nothing.
    fn folder_session_known(
        &mut self,
        pane: PaneId,
        key: &SessionKey,
        new: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = &self.pane_folders else {
            return;
        };
        let kept = match self.pane_folder.get(&pane) {
            Some(folder) => store.put_member(key, folder).is_ok(),
            None if new => store.remove_member(key).is_ok(),
            None => {
                let folder = store
                    .member(key)
                    .filter(|folder| self.folders.iter().any(|known| known.id == *folder));
                if let Some(folder) = folder {
                    self.pane_folder.insert(pane, folder);
                    self.update_sidebar(cx);
                    cx.notify();
                }
                true
            }
        };
        if !kept {
            self.notice = Some(t!("notice.folder_not_kept").into_owned());
        }
    }

    /// What a pane is called in its header and its row of the sidebar,
    /// with what is to be said about its state. That it is isolated is a
    /// tag there (`pane_tags`), not words of its name.
    fn described(&self, pane: PaneId, label: String) -> String {
        self.described_as(pane, label, false)
    }

    /// What a pane is called where no tag stands beside the name, with
    /// what is to be said about its state: an isolated pane says so in its
    /// title.
    fn described_with_isolation(&self, pane: PaneId, label: String) -> String {
        self.described_as(pane, label, true)
    }

    fn described_as(&self, pane: PaneId, label: String, isolation: bool) -> String {
        // A pane that stays although its program has ended says so.
        let label = match self.ended.get(&pane) {
            Some(Exit::Code(code)) => {
                t!("pane.ended_code", title = label, code = code).into_owned()
            }
            Some(Exit::Signal(signal)) => {
                t!("pane.ended_signal", title = label, signal = signal).into_owned()
            }
            Some(Exit::Unknown) => t!("pane.ended", title = label).into_owned(),
            Some(Exit::Lost) => t!("pane.unreachable", title = label).into_owned(),
            None if self.restarted.contains(&pane) => {
                t!("pane.restarted", title = label).into_owned()
            }
            // A program on a host that nothing keeps ends with the
            // connection: said at the pane, so that nobody relies on it.
            None if self.no_session.contains(&pane) => {
                t!("pane.no_session", title = label).into_owned()
            }
            None => label,
        };
        let label = if isolation && self.isolated.contains(&pane) {
            t!("pane.isolated", title = label).into_owned()
        } else {
            label
        };
        // A pane that something is being put on the host of says so.
        if self.uploads.contains_key(&pane) {
            t!("pane.uploading", title = label).into_owned()
        } else {
            label
        }
    }

    /// The session the name of a pane belongs to: the pane's kept session,
    /// with the profile of its host. `None` for a pane without a kept
    /// session, and for a pane on a host while its profile is not known
    /// yet: the host may name the session before the core's answer says
    /// whose pane it is.
    fn name_key(&self, pane: PaneId) -> Option<SessionKey> {
        let session = self.sessions.get(&pane)?;
        match self.pane_profiles.get(&pane) {
            Some(profile) => Some(SessionKey::host(profile.clone(), session.clone())),
            None if !self.pane_hosts.contains_key(&pane) && session_number(session).is_some() => {
                Some(SessionKey::local(session.clone()))
            }
            None => None,
        }
    }

    /// The session of a pane has become known. A name the pane has already
    /// is kept for the session; otherwise the name kept for the session, if
    /// one is, is the pane's. A session this run made new takes over no
    /// name: one kept for its name is left from a session that is gone.
    fn session_known(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        // The profile of the pane may have come after its shell started.
        self.note_shell_start(pane);
        let Some(key) = self.name_key(pane) else {
            return;
        };
        // Also for the pane of a server: the profile may become another
        // kind while the pane is open.
        let new = match &key.profile {
            None => self.new_sessions.contains(&key.session),
            Some(_) => self.new_on_host.remove(&pane),
        };
        cx.emit(WorkspaceEvent::SessionNamed {
            pane,
            profile: key.profile.clone(),
            session: key.session.clone(),
            new,
        });
        // Nothing is asked of the host of a server: no AI reaches it.
        if !self.is_server_pane(pane) {
            cx.emit(WorkspaceEvent::SessionShown {
                pane,
                profile: key.profile.clone(),
                session: key.session.clone(),
            });
        }
        let new = key.profile.is_none() && self.new_sessions.remove(&key.session);
        self.folder_session_known(pane, &key, new, cx);
        let Some(store) = &self.pane_names else {
            return;
        };
        let kept = match self.names.get(&pane) {
            Some(name) => store.put(&key, name).is_ok(),
            None if new => store.remove(&key).is_ok(),
            None => {
                if let Some(name) = store.name(&key) {
                    self.names.insert(pane, name);
                    self.update_sidebar(cx);
                    cx.notify();
                }
                true
            }
        };
        if !kept {
            self.notice = Some(t!("notice.pane_name_not_kept").into_owned());
        }
    }

    /// Removes the name kept for a session from the disk, and which folder
    /// its pane was in: both went with the session.
    fn forget_name(&mut self, key: &SessionKey) {
        if let Some(folders) = &self.pane_folders {
            if folders.remove_member(key).is_err() {
                self.notice = Some(t!("notice.folder_not_kept").into_owned());
            }
        }
        let Some(store) = &self.pane_names else {
            return;
        };
        if store.remove(key).is_err() {
            self.notice = Some(t!("notice.pane_name_not_removed").into_owned());
        }
    }

    /// Gives a pane a name, or takes its name away, and keeps that with
    /// its session if it has one.
    fn set_pane_name(&mut self, pane: PaneId, name: Option<String>, cx: &mut Context<Self>) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        self.give_name(pane, name, cx);
    }

    /// Gives a pane the core has just opened for a client the name the
    /// client asked for. The core has answered with its number; its view
    /// may come a moment later, and the name waits for it.
    fn name_new_pane(&mut self, pane: PaneId, name: String, cx: &mut Context<Self>) {
        self.give_name(pane, Some(name), cx);
    }

    /// The name of a pane in memory and, with its session, on the disk.
    fn give_name(&mut self, pane: PaneId, name: Option<String>, cx: &mut Context<Self>) {
        match &name {
            Some(name) => self.names.insert(pane, name.clone()),
            None => self.names.remove(&pane),
        };
        if let (Some(key), Some(store)) = (self.name_key(pane), &self.pane_names) {
            let kept = match &name {
                Some(name) => store.put(&key, name).is_ok(),
                None => store.remove(&key).is_ok(),
            };
            if !kept {
                self.notice = Some(t!("notice.pane_name_not_kept").into_owned());
            }
        }
        self.update_sidebar(cx);
        cx.notify();
    }

    /// Opens the field in the header of a pane, with the name the pane has,
    /// and gives it the keyboard. Only a pane that is shown can be named.
    fn start_naming(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panes.contains_key(&pane) || !self.tree.contains(pane) {
            return;
        }
        // The pane is to be seen: a page in its place goes, and so does a
        // field open in another header.
        self.activate(pane, window, cx);
        let old = self.names.get(&pane).cloned().unwrap_or_default();
        let field = cx.new(|cx| {
            let mut field = TextField::new(cx);
            field.set_text(old, cx);
            // What is typed takes the place of the old name.
            field.select_all(cx);
            field.set_placeholder(t!("pane.name_placeholder").into_owned(), cx);
            field
        });
        let events = cx.subscribe_in(
            &field,
            window,
            move |this, field, event: &TextFieldEvent, window, cx| {
                this.name_field_event(pane, field, event, window, cx)
            },
        );
        let field_id = field.entity_id();
        let handle = field.focus_handle(cx);
        let blurred = cx.on_blur(&handle, window, move |this, _, cx| {
            // The keyboard went elsewhere: what was typed is dropped.
            let open = this.naming.as_ref();
            if open.is_some_and(|naming| naming.field.entity_id() == field_id) {
                this.naming = None;
                cx.notify();
            }
        });
        handle.focus(window, cx);
        self.naming = Some(Naming {
            pane,
            field,
            _subscriptions: [events, blurred],
        });
        cx.notify();
    }

    fn rename_active(&mut self, _: &RenamePane, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.active {
            self.start_naming(pane, window, cx);
        }
    }

    /// What the field in a header says: an edit, Enter or Escape.
    fn name_field_event(
        &mut self,
        pane: PaneId,
        field: &Entity<TextField>,
        event: &TextFieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.naming.as_ref();
        if !open.is_some_and(|naming| naming.pane == pane && naming.field == *field) {
            return;
        }
        match event {
            // The field takes no character a name may not have, and no
            // more of them than a name may have.
            TextFieldEvent::Changed => {
                let typed = field.read(cx).text().to_owned();
                let accepted = pane_names::accepted(&typed);
                if accepted != typed {
                    field.update(cx, |field, cx| field.set_text(accepted, cx));
                }
            }
            TextFieldEvent::Submitted => {
                let typed = field.read(cx).text().to_owned();
                self.naming = None;
                match pane_names::normalized(&typed) {
                    Ok(name) => self.set_pane_name(pane, name, cx),
                    // The field lets no such name through; if one comes,
                    // the old name stays.
                    Err(_) => {
                        self.notice = Some(t!("notice.pane_name_refused").into_owned());
                    }
                }
                self.activate(pane, window, cx);
            }
            TextFieldEvent::Cancelled => {
                self.naming = None;
                self.activate(pane, window, cx);
            }
        }
    }

    /// The panes no AI client is told about, in the order they were
    /// opened.
    pub fn isolated_panes(&self) -> Vec<PaneId> {
        let mut panes: Vec<PaneId> = self.isolated.iter().copied().collect();
        panes.sort_unstable();
        panes
    }

    /// Files that were dropped onto a pane. On a host each is put there
    /// and the core types its path into the pane. On this machine a file
    /// has a path already: the paths are typed, each as one word for a
    /// shell, and nothing is copied.
    fn take_files(&mut self, pane: PaneId, files: &[PathBuf], cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        if self.pane_hosts.contains_key(&pane) {
            for file in files {
                let source = UploadSource::File {
                    path: file.to_string_lossy().into_owned(),
                };
                self.upload(pane, source, cx);
            }
            return;
        }
        // A name may hold anything: a line break in it would be typed as
        // Enter, and a name without it would be another file's.
        let typed_as_is = |file: &PathBuf| !file.to_string_lossy().chars().any(char::is_control);
        if !files.iter().all(typed_as_is) {
            self.notice = Some(t!("notice.dropped_name_refused").into_owned());
            cx.notify();
            return;
        }
        let words: Vec<String> = files
            .iter()
            .map(|file| shell_word(&file.to_string_lossy()))
            .collect();
        let request = Request::Paste {
            pane,
            text: words.join(" "),
            confirmed: true,
        };
        self.send_input(pane, request, cx);
    }

    /// A picture the user pasted. On a host it becomes a file there; on
    /// this machine Mimir writes no file for it, and says so.
    fn take_picture(
        &mut self,
        pane: PaneId,
        bytes: &[u8],
        format: ImageFormat,
        cx: &mut Context<Self>,
    ) {
        if !self.pane_hosts.contains_key(&pane) {
            self.notice = Some(t!("notice.picture_local").into_owned());
            cx.notify();
            return;
        }
        let extension = match format {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Webp => "webp",
            ImageFormat::Gif => "gif",
            ImageFormat::Bmp => "bmp",
            _ => {
                self.notice = Some(t!("notice.picture_kind").into_owned());
                cx.notify();
                return;
            }
        };
        let source = UploadSource::Image {
            bytes: bytes.to_vec(),
            extension: extension.to_owned(),
        };
        self.upload(pane, source, cx);
    }

    /// Asks the core to put something on the host of a pane. While it is
    /// on its way the pane says so; a failure is said with its reason.
    fn upload(&mut self, pane: PaneId, source: UploadSource, cx: &mut Context<Self>) {
        *self.uploads.entry(pane).or_default() += 1;
        self.update_sidebar(cx);
        cx.notify();
        // The core types the path into the pane at the end: input like any
        // other, and a pane that does not take it says so where the user
        // looks (finding C8 of the review of 24 December 2026).
        let number = self.next_input_number();
        let response = self.client.send(Request::UploadToPane { pane, source });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                this.input_answered(pane, number, &response, cx);
                if let Some(count) = this.uploads.get_mut(&pane) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        this.uploads.remove(&pane);
                    }
                }
                if let Response::Error { code, message } = response {
                    let reason = crate::refusal::reason(code, &message);
                    this.notice = Some(t!("notice.upload_failed", reason = reason).into_owned());
                }
                this.update_sidebar(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Isolates a pane from AI clients or ends its isolation, and says so
    /// to whoever lets clients in.
    fn set_isolated(&mut self, pane: PaneId, isolated: bool, cx: &mut Context<Self>) {
        let changed = if isolated {
            self.isolated.insert(pane)
        } else {
            self.isolated.remove(&pane)
        };
        if changed {
            // What the pane showed until now stays the user's: the core is
            // told by the owner (`Request::SealRecord`), and the view knows
            // what the last command wrote.
            if !isolated {
                if let Some(held) = self.panes.get(&pane) {
                    held.view.update(cx, |view, _| view.close_to_clients());
                }
                // Nor the title it has from that time.
                self.hold_title(pane);
            }
            // An isolated pane's entry in the inbox shows no more than
            // that its agent waits.
            self.update_inbox(cx);
            cx.emit(WorkspaceEvent::Isolated { pane, isolated });
            self.update_sidebar(cx);
            cx.notify();
        }
    }

    fn toggle_isolation(&mut self, _: &ToggleIsolation, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.active {
            self.isolate_by_user(pane, !self.isolated.contains(&pane), cx);
        }
    }

    /// The user isolates a pane or ends its isolation, wherever they do so.
    /// A shell that runs already has its history file, and Mimir types
    /// nothing into it: the user is told so, and what to do (docs/SPEC.md,
    /// "Kein gemeinsamer Verlauf der Shell").
    pub(super) fn isolate_by_user(&mut self, pane: PaneId, isolated: bool, cx: &mut Context<Self>) {
        // While the data directory does not open, only a pane this run
        // made is let go (`standing`, finding SO-2).
        if !isolated && self.refuses_to_let_go(pane, cx) {
            return;
        }
        // Lifting an isolation never happens at one key press or click:
        // the user confirms it first (`confirm_lift`). Isolating does.
        let lifted = mimir_core::access::Widening::IsolationLifted { pane: pane.0 };
        if !isolated && self.isolated.contains(&pane) && !self.lift_is_confirmed(&lifted) {
            self.ask_to_lift(lifted, None, cx);
            return;
        }
        // Confirmed: the gate decides, and the pane is let go when it has
        // ([`Workspace::lift_decided`]).
        if !isolated && self.isolated.contains(&pane) {
            let number = self.lifts_asked;
            self.lifts_waiting.insert(pane, number);
            cx.emit(WorkspaceEvent::LiftWanted { pane, number });
            return;
        }
        // Isolated again while a yes waits: the pane is isolated still, and
        // the gate and the core have to hear the later word all the same.
        // And isolated already, but only until the window knew whose pane
        // it is: the core wrote nothing down for that, and hears that the
        // user means it (`Workspace::isolation_began`).
        let was_provisional = self.unclaimed.remove(&pane) && self.isolated.contains(&pane);
        let was_lifting = isolated && self.lifts_waiting.remove(&pane).is_some();
        if was_lifting || (isolated && was_provisional) {
            cx.emit(WorkspaceEvent::Isolated { pane, isolated });
        }
        let was = self.isolated.contains(&pane);
        if isolated && !was {
            // Now it is the user's.
            self.unproven.remove(&pane);
        }
        self.decided_by_user(pane, isolated, cx);
        let said = t!("notice.isolated_shell_history", pane = pane.0).into_owned();
        if !isolated {
            if self.note.as_deref() == Some(said.as_str()) {
                self.note = None;
            }
            return;
        }
        let without_file = self.no_history_file.contains(&pane) || self.is_server_pane(pane);
        if !was && !without_file && !self.ended.contains_key(&pane) {
            self.note = Some(said);
        }
    }

    /// What the user decided about the isolation of a pane holds in the
    /// window from now on, and is no longer provisional.
    fn decided_by_user(&mut self, pane: PaneId, isolated: bool, cx: &mut Context<Self>) {
        self.unclaimed.remove(&pane);
        if isolated {
            self.lifted_by_user.remove(&pane);
        } else {
            self.was_isolated.remove(&pane);
            self.unproven.remove(&pane);
            self.lifted_by_user.insert(pane);
        }
        self.set_isolated(pane, isolated, cx);
    }

    /// The gate has let the pane go, or has not and says why
    /// ([`WorkspaceEvent::LiftWanted`]; finding M4 of the review of 26
    /// December 2026: the window showed and saved a pane as open which the
    /// gate kept from clients, and the next start believed it). An answer to
    /// a yes that is not the last one changes nothing.
    ///
    /// A pane the gate has not let go is isolated once more, the way every
    /// isolation goes ([`WorkspaceEvent::Isolated`]): the core has written
    /// "lifted" by then, and a client may have been let in on that word
    /// (finding N1 of the review of 27 December 2026).
    pub fn lift_decided(
        &mut self,
        pane: PaneId,
        number: u64,
        lifted: Result<(), Void>,
        cx: &mut Context<Self>,
    ) {
        if self.lifts_waiting.get(&pane) != Some(&number) {
            return;
        }
        if let Err(why) = lifted {
            // The yes still waits here: that is what makes the word go out
            // although the window shows no change.
            self.isolate_by_user(pane, true, cx);
            self.notice = Some(crate::void_texts::lift_void(pane.0, &why));
        } else {
            self.lifts_waiting.remove(&pane);
            self.decided_by_user(pane, false, cx);
            let said = t!("notice.isolated_shell_history", pane = pane.0).into_owned();
            if self.note.as_deref() == Some(said.as_str()) {
                self.note = None;
            }
        }
        cx.notify();
    }

    /// The core could not write the mark of an isolation the user confirmed
    /// to end ([`WorkspaceEvent::LiftWanted`]): the gate was not asked, the
    /// pane stays isolated, and the user is told why. An answer to a yes
    /// that is not the last one changes nothing.
    pub fn lift_not_written(
        &mut self,
        pane: PaneId,
        number: u64,
        code: ErrorCode,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        if self.lifts_waiting.get(&pane) == Some(&number) {
            self.isolation_not_lifted(pane, code, message, cx);
        }
    }

    /// Whether the isolation of a pane, or its end, is to be kept with its
    /// session ([`Request::KeepIsolation`]): not one that only stands until
    /// the window knows whose pane it is.
    pub fn is_isolation_kept(&self, pane: PaneId, isolated: bool) -> bool {
        if isolated {
            !self.unclaimed.contains(&pane)
        } else {
            self.lifted_by_user.contains(&pane)
        }
    }

    /// Isolates a pane as the user's own isolation: the user took away, on
    /// the page "AI", the entry that said its session was not isolated.
    pub fn isolate_pane(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if self.panes.contains_key(&pane) {
            self.isolate_by_user(pane, true, cx);
        }
    }

    /// The remembered sessions whose entry says they were not isolated,
    /// with the ids of those entries (`session_list::not_isolated_entries`).
    /// Every pane that shows one of them again, in the whole run, is held
    /// to the seal of its entry from the moment it is known
    /// (`Gate::hold_pane`), and the gate releases it when that seal reads;
    /// it is not isolated as the user's isolation, and nothing about it is
    /// written.
    pub fn hold_sessions(&mut self, held: HashMap<String, String>) {
        self.held_sessions = held;
    }

    /// What the seals say of the remembered sessions beyond their entries
    /// at the start, before the gate is first asked
    /// (`mimir_core::access::isolated_by_seal`): until the first state of
    /// AI access comes, it is what keeps a session from clients.
    pub fn set_isolated_by_seal(&mut self, isolated: mimir_core::access::IsolatedBySeal) {
        self.ai_state.isolated_by_seal = isolated;
    }

    /// Holds a pane that shows a remembered session again to the seal of
    /// its entry. Every pane of it, not only the first: a session held is
    /// held until its entry carries its seal, which the gate checks on
    /// every look (the third review of 22 December 2026, M5: the session's
    /// second pane in a run went free).
    fn hold_if_remembered(&mut self, pane: PaneId, name: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self.held_sessions.get(name).cloned() {
            self.held_panes.insert(pane, entry.clone());
            cx.emit(WorkspaceEvent::Held { pane, entry });
        }
    }

    /// What the window does as soon as a pane shows a session, before
    /// anybody can ask for it: holds it to the seal of its entry, and
    /// isolates it where a seal keeps the session isolated while its entry
    /// is gone or says otherwise (M6).
    fn session_shown(&mut self, pane: PaneId, name: &str, cx: &mut Context<Self>) {
        self.hold_if_remembered(pane, name, cx);
        if self.ai_state.isolated_by_seal.isolates(name) {
            self.sealed_isolation_applied.insert(name.to_owned());
            self.set_isolated(pane, true, cx);
        }
    }

    /// Isolates the panes of every session a seal keeps isolated that this
    /// window did not isolate for it yet in this run.
    fn isolate_sealed_sessions(&mut self, cx: &mut Context<Self>) {
        let due: Vec<(PaneId, String)> = self
            .sessions
            .iter()
            .filter(|(_, name)| {
                self.ai_state.isolated_by_seal.isolates(name)
                    && !self.sealed_isolation_applied.contains(*name)
            })
            .map(|(pane, name)| (*pane, name.clone()))
            .collect();
        for (pane, name) in due {
            self.sealed_isolation_applied.insert(name);
            self.set_isolated(pane, true, cx);
        }
    }

    /// Isolates every pane that shows this session, as the user's own
    /// isolation: the user kept it isolated on the page "AI".
    pub fn isolate_session(&mut self, name: &str, cx: &mut Context<Self>) {
        let panes: Vec<PaneId> = self
            .sessions
            .iter()
            .filter(|(_, shown)| shown.as_str() == name)
            .map(|(pane, _)| *pane)
            .collect();
        for pane in panes {
            self.isolate_by_user(pane, true, cx);
        }
    }

    /// Whether the pane of this session was isolated, as far as the window
    /// remembers: when it went in this run, in the last run, or by a seal.
    fn remembered_isolated(&self, name: &str) -> bool {
        self.isolated_without_pane.contains(name)
            || self
                .saved
                .as_ref()
                .is_some_and(|saved| saved.isolated.iter().any(|kept| kept == name))
            || self.ai_state.isolated_by_seal.isolates(name)
    }

    /// Notes the profile of a pane on a host, and tells whoever lets AI
    /// clients in: a pane whose profile counts as a server is kept from
    /// them, also where only its missing seal makes it one.
    fn note_pane_profile(&mut self, pane: PaneId, profile: String, cx: &mut Context<Self>) {
        self.pane_profiles.insert(pane, profile.clone());
        cx.emit(WorkspaceEvent::PaneProfile { pane, profile });
    }

    /// Whether a seal keeps this pane from AI clients right now, as the gate
    /// said last: it is marked "locked until the vault is open", apart from
    /// the user's own isolation.
    pub fn is_withheld(&self, pane: PaneId) -> bool {
        self.ai_state.withheld_panes.contains(&pane.0)
    }

    /// Whether the profile with this id is a server for maintenance, as
    /// the window knows the profiles.
    pub(crate) fn is_server_profile(&self, id: &str) -> bool {
        self.profiles
            .iter()
            .any(|profile| profile.id == id && profile.is_server())
    }

    /// Whether a pane is on the host of a server. A pane whose profile the
    /// window no longer has (deleted, or not handed out because it cannot
    /// be read) counts as one, as the gate counts it (`docs/SPEC.md`,
    /// "Siegel über Einträge, die Rechte geben oder etwas verbergen"):
    /// nothing says any more that it may be reached.
    pub(crate) fn is_server_pane(&self, pane: PaneId) -> bool {
        self.pane_profiles
            .get(&pane)
            .is_some_and(|id| self.is_server_or_gone(id))
    }

    /// Whether what still lives of the profile with this id (a pane, a
    /// forward) is kept from AI clients as the window knows the profiles:
    /// it is a server, or the window does not have it.
    fn is_server_or_gone(&self, id: &str) -> bool {
        !self
            .profiles
            .iter()
            .any(|profile| profile.id == id && !profile.is_server())
    }

    /// A pane of a server is asked for: until its answer comes, every pane
    /// the window cannot place begins isolated.
    fn server_on_its_way(&mut self) {
        self.server_opening += 1;
    }

    /// The answer about a pane of a server came, whatever it said. Once
    /// none is on its way, a pane isolated only for that is let go.
    fn server_arrived(&mut self, cx: &mut Context<Self>) {
        self.server_opening = self.server_opening.saturating_sub(1);
        if self.server_opening == 0 {
            let unclaimed: Vec<PaneId> = self.unclaimed.drain().collect();
            for pane in unclaimed {
                if !self.is_server_pane(pane) && !self.was_isolated.contains(&pane) {
                    self.set_isolated(pane, false, cx);
                }
            }
        }
    }

    /// The core answered which pane a request became, and whether it is a
    /// pane of a server. Called first, before anything else is said about
    /// the pane: a pane of a server is isolated from here on, and one that
    /// was isolated only because its origin was not known is let go.
    fn pane_answered(&mut self, pane: PaneId, server: bool, cx: &mut Context<Self>) {
        self.answered.insert(pane);
        if server {
            self.unclaimed.remove(&pane);
            self.set_isolated(pane, true, cx);
        } else if self.unclaimed.remove(&pane) && !self.was_isolated.contains(&pane) {
            self.set_isolated(pane, false, cx);
        }
    }

    pub fn pane_title(&self, pane: PaneId) -> Option<&str> {
        self.panes.get(&pane)?.title.as_deref()
    }

    /// Where a pane is in the window, its header included; `None` before
    /// the first frame.
    pub fn pane_bounds(&self, pane: PaneId) -> Option<Bounds<Pixels>> {
        self.pane_rect(pane).map(to_bounds)
    }

    /// Where the header of a pane is in the window.
    pub fn header_bounds(&self, pane: PaneId) -> Option<Bounds<Pixels>> {
        let rect = self.pane_rect(pane)?;
        Some(to_bounds(header_of(rect, self.scale())))
    }

    /// Where a button in the header of a pane is in the window; `None` if
    /// the header is too narrow to show it, or the pane is not shown.
    pub fn header_button_bounds(
        &self,
        pane: PaneId,
        button: HeaderButton,
    ) -> Option<Bounds<Pixels>> {
        let header = header_of(self.pane_rect(pane)?, self.scale());
        header_buttons(
            header,
            self.scale(),
            self.has_agent_action(pane),
            self.steadfast_width(pane),
        )
        .into_iter()
        .find(|(other, _)| *other == button)
        .map(|(_, place)| to_bounds(place))
    }

    /// Whether the header of a pane has the action for the agent panel:
    /// where the core found an agent in the pane, and while the panel is
    /// out for it, so that it can be put away where it was brought out.
    /// Ctrl+Shift+P brings the panel for every pane all the same.
    pub fn has_agent_action(&self, pane: PaneId) -> bool {
        let out_here = self.agent_shown && !self.inbox_shown && self.active == Some(pane);
        self.agents.contains_key(&pane) || out_here
    }

    /// How Mimir was started shuts the vault for this whole run: known before
    /// the window opens, so the page "Vault" shows no field for a secret from
    /// its first frame on.
    pub fn set_vault_shut_by_start(&mut self) {
        self.vault_shut_by_start = true;
    }

    /// Takes an event of the core.
    pub fn handle_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        // The panes of a core that failed end with it. They stay as they
        // are: taken out one by one, the last would close the window with
        // the only word about what happened, and the list of sessions
        // would lose those that go on in tmux.
        if self.core_failed.is_some()
            && matches!(event, Event::PaneExited { .. } | Event::PaneClosed { .. })
        {
            return;
        }
        match event {
            Event::CoreFailed {} => {
                self.say_again(MessageKind::CoreFailed);
                self.core_failed = Some(t!("notice.core_failed").into_owned());
                // The core locked the vault before it said this. Should
                // that word be missing, the window lets go all the same:
                // it stays as it is for good, and nothing locks any more.
                self.forget_what_the_vault_gave(cx);
                cx.emit(WorkspaceEvent::VaultChanged);
                cx.notify();
            }
            // The core hangs, and the vault is locked until the user opens
            // it again (`docs/SPEC.md`, "Ein Kern, der hängt"). The lock itself
            // came as its own event before this one; should that word be
            // missing, the window lets go all the same.
            Event::CoreStalled {} => {
                self.say_again(MessageKind::CoreStalled);
                self.core_stalled = Some(t!("notice.core_stalled").into_owned());
                self.forget_what_the_vault_gave(cx);
                cx.emit(WorkspaceEvent::VaultChanged);
                cx.notify();
            }
            // The core turns again: the standing notice goes, and what it
            // said of the vault stays true (locked until the user opens
            // it), said once as an ordinary notice.
            Event::CoreRecovered {} => {
                if self.core_stalled.take().is_some() {
                    self.notice = Some(t!("notice.core_recovered").into_owned());
                    cx.emit(WorkspaceEvent::VaultChanged);
                    cx.notify();
                }
            }
            // Nothing watches the vault any more: it is locked for the rest
            // of the run, and that stands until Mimir is ended.
            Event::VaultWatchFailed {} => {
                self.say_again(MessageKind::CoreStalled);
                self.core_stalled = Some(t!("notice.vault_watch_failed").into_owned());
                self.forget_what_the_vault_gave(cx);
                cx.emit(WorkspaceEvent::VaultChanged);
                cx.notify();
            }
            // "Only on screen lock and suspend" lost what heard the screen
            // lock: said once, and the page reads anew what holds now.
            Event::VaultTimeCountsAgain {} => {
                self.notice = Some(t!("notice.vault_time_counts_again").into_owned());
                self.ask_vault_locking(window, cx);
                cx.notify();
            }
            Event::PaneOpened {
                pane,
                columns,
                rows,
            } => self.add_pane(pane, columns, rows, window, cx),
            Event::Output { pane, bytes } => {
                // Output of a time that is closed to clients is closed in
                // the same turn it is fed: no client reads the window's
                // copy in between.
                let closes = self.closes_fed_piece(pane);
                if let Some(pane) = self.panes.get(&pane) {
                    let mouse_changed = pane.view.update(cx, |view, cx| {
                        let before = view.program_has_mouse();
                        view.feed(&bytes, cx);
                        // As the core closes behind the same piece: an update
                        // it left open ends first, or what it holds back
                        // would land behind the closing.
                        if closes {
                            view.mark(mimir_proto::PaneMark::UpdateEnds, cx);
                            view.close_to_clients();
                        }
                        view.program_has_mouse() != before
                    });
                    // The header says whether the program has the mouse;
                    // only then is the workspace drawn anew for output.
                    if mouse_changed {
                        cx.notify();
                    }
                }
            }
            Event::Mark { pane, mark } => {
                // A mark can let output land that was held back: of a time
                // that is closed to clients it is closed in the same turn.
                let closes = self.closes_as_fed.contains_key(&pane);
                if let Some(pane) = self.panes.get(&pane) {
                    pane.view.update(cx, |view, cx| {
                        view.mark(mark, cx);
                        if closes {
                            view.close_to_clients();
                        }
                    });
                }
            }
            Event::Resized {
                pane,
                columns,
                rows,
            } => {
                if let Some(pane) = self.panes.get(&pane) {
                    pane.view
                        .update(cx, |view, cx| view.resize_grid(columns, rows, cx));
                }
            }
            Event::Title { pane, title } => {
                self.title_was_set(pane);
                if let Some(pane) = self.panes.get_mut(&pane) {
                    pane.title = title;
                    self.update_sidebar(cx);
                    cx.notify();
                }
            }
            // Neither a sound nor a flash yet.
            Event::Bell { .. } => {}
            Event::ClipboardWrite {
                pane,
                primary,
                text,
            } => self.host_wrote_clipboard(pane, primary, text, cx),
            // A pane that is kept in a session is what the profile asked
            // for and needs no word.
            Event::PaneKept {
                pane,
                session: Some(name),
                resumed,
            } => {
                self.kept.insert(pane);
                // A new session has a shell that started as its profile
                // says; one that was taken up keeps the shell it had.
                if !resumed {
                    self.shell_started(pane);
                    self.new_on_host.insert(pane);
                }
                // The layout names a pane by its session: with the name the
                // next run finds the place of this one. One that shows a
                // remembered session is held or isolated as every other.
                self.session_shown(pane, &name, cx);
                self.sessions.insert(pane, name);
                self.session_known(pane, cx);
                // The connection stands now: the host can say which other
                // sessions of the profile it has.
                if let Some(profile) = self.pane_profiles.get(&pane).cloned() {
                    self.look_at_host(profile, window, cx);
                }
                // A pane that was to come back to its program and found
                // the session gone has a new one. Nobody is to take that
                // for what ran before.
                if self.taken_up.remove(&pane) && !resumed {
                    self.restarted.insert(pane);
                }
                self.update_sidebar(cx);
                cx.notify();
            }
            Event::PaneKept {
                pane,
                session: None,
                ..
            } => {
                self.no_session.insert(pane);
                // A shell without a session is always a new one.
                self.shell_started(pane);
                self.update_sidebar(cx);
                cx.notify();
                if self.wants_session.contains(&pane) {
                    self.say_not_kept(pane, cx);
                    cx.notify();
                } else {
                    // The answer that says whose pane this is may still be
                    // on its way.
                    self.not_kept.insert(pane);
                }
            }
            Event::PaneRuns { runs } => self.pane_runs_in(runs, cx),
            Event::BoxSendersUnnamed { pane } => self.say_senders_unnamed(pane, cx),
            // Mimir's own words for a connection that was not made; the
            // end of the pane comes right after.
            Event::PaneUnreached { pane, failure } => {
                if let Some(shown) = self.panes.get(&pane) {
                    // Other keys of the settings: a question in the pane,
                    // answered by the user alone.
                    if let mimir_proto::ssh::ConnectFailure::OtherKeys {
                        offered,
                        blocked,
                        hops,
                    } = &failure
                    {
                        let (offered, blocked) = (offered.clone(), *blocked);
                        let locale = rust_i18n::locale();
                        let hops = hops.iter().map(|hop| crate::way::hop_asked(hop, &locale));
                        let hops = crate::way::joined(hops);
                        if self.connection_tests.contains_key(&pane) {
                            self.login_tests.insert(pane);
                        }
                        shown.view.update(cx, |view, cx| {
                            view.ask_about_keys(offered, blocked, cx);
                            view.keys_asked_at(hops, cx);
                        });
                    }
                    // A profile without a seal that counts: where it leads,
                    // asked before anything connects.
                    if let mimir_proto::ssh::ConnectFailure::UnconfirmedWay { way } = &failure {
                        let way = (**way).clone();
                        if self.connection_tests.contains_key(&pane) {
                            self.login_tests.insert(pane);
                        }
                        shown
                            .view
                            .update(cx, |view, cx| view.ask_about_way(way, cx));
                    }
                    self.unreached_closed.remove(&pane);
                    self.unreached.insert(pane, failure);
                    cx.notify();
                }
            }
            // Which key got in where the login went as the user's settings
            // say: said in the pane, and by a test that passes.
            Event::PaneLoggedIn { pane, key } => {
                if self.panes.contains_key(&pane) {
                    self.connection_test_logged_in(pane, &key);
                    self.logged_in.insert(pane, key);
                    cx.notify();
                }
            }
            Event::PaneExited { pane, exit } => {
                if !self.panes.contains_key(&pane) {
                    return;
                }
                // A connection that ended: how the hooks of its host stand.
                if self.pane_profiles.contains_key(&pane) {
                    self.ask_host_hooks(cx);
                }
                // A pane that tested a login: the window says how it went.
                self.connection_test_ended(pane, exit);
                // A connection that ended badly leaves its pane: what ssh
                // said there is the only place that says why, and it must
                // not vanish with the pane. The user closes it.
                let stays = match exit {
                    // Nothing says that the program has ended, and what
                    // happened is written in the pane and nowhere else.
                    Exit::Lost => true,
                    // `ssh-keygen` that made no key: its words are read.
                    _ if self.keeps_keygen_pane(pane, exit) => true,
                    Exit::Code(0) => false,
                    // Of a session all that is ever known is that it is
                    // over.
                    Exit::Unknown if self.kept.contains(&pane) => false,
                    _ => self.pane_hosts.contains_key(&pane),
                };
                if stays {
                    self.ended.insert(pane, exit);
                    // The session may run on: the user has to know that,
                    // and how to get back to it.
                    if exit == Exit::Lost && self.sessions.contains_key(&pane) {
                        self.notice = Some(t!("notice.pane_lost").into_owned());
                    }
                    self.update_sidebar(cx);
                    cx.notify();
                    return;
                }
                // A pane whose program has ended has nothing left to do.
                drop(self.client.send(Request::ClosePane { pane }));
            }
            Event::PaneClosed { pane } => self.remove_pane(pane, window, cx),
            // A PIN goes to the hardware key: the page that sent it says
            // which touch the key waits for. Without that page there is
            // nobody to tell.
            Event::KeyWaits {} => {
                if let Some((page, _)) = &self.vault {
                    page.update(cx, |page, cx| page.key_waits(cx));
                }
            }
            // The login in a pane on a host would use a stored secret and
            // the vault is locked: the user is told which pane waits and
            // where the vault is opened. The page does not open by itself;
            // whoever types goes on typing where they were.
            Event::LoginWantsVault { pane, waits } => {
                if !waits {
                    self.vault_waits_no_longer(pane);
                } else if self.panes.contains_key(&pane) {
                    let host = self.pane_hosts.get(&pane).cloned().unwrap_or_default();
                    let said =
                        t!("notice.login_wants_vault", pane = pane.0, host = host).into_owned();
                    self.note = Some(said.clone());
                    self.vault_wanted.insert(pane, said);
                }
                cx.notify();
            }
            // The login in a pane asks the system's keyring for the stored
            // secret of its profile. The keyring may put its own question
            // on the screen, in a window that is not Mimir's: the user is
            // told which pane it is for, as long as it is asked.
            Event::LoginAsksKeyring { pane, asks } => {
                if !asks {
                    if let Some(said) = self.keyring_asked.remove(&pane) {
                        if self.note.as_deref() == Some(said.as_str()) {
                            self.note = None;
                        }
                    }
                } else if self.panes.contains_key(&pane) {
                    let host = self.pane_hosts.get(&pane).cloned().unwrap_or_default();
                    let said =
                        t!("notice.login_asks_keyring", pane = pane.0, host = host).into_owned();
                    self.note = Some(said.clone());
                    self.keyring_asked.insert(pane, said);
                }
                cx.notify();
            }
            // A pane on a host was opened with its profile read
            // restrictively: the user is told why and what that means. Said
            // even before the pane is known here: the word may come first.
            Event::PaneProfileRestricted { pane, why } => {
                let said = match why {
                    mimir_proto::ProfileRestriction::VaultLocked => {
                        t!("notice.profile_restricted_vault_locked", pane = pane.0)
                    }
                    mimir_proto::ProfileRestriction::SealsUnreadable => {
                        t!("notice.profile_restricted_seals_unreadable", pane = pane.0)
                    }
                    mimir_proto::ProfileRestriction::NotConfirmed => {
                        t!("notice.profile_restricted_not_confirmed", pane = pane.0)
                    }
                    // Reasons of a question alone: nothing was restricted.
                    mimir_proto::ProfileRestriction::ShellSettingsChanged
                    | mimir_proto::ProfileRestriction::ShellSettingsNotSealed => return,
                };
                self.note = Some(said.into_owned());
                cx.notify();
            }
            // Before anybody can ask for the pane, or as good as: the core
            // says it before it answers whose pane it is.
            Event::PaneWasIsolated { pane } => {
                self.was_isolated.insert(pane);
                self.set_isolated(pane, true, cx);
            }
            // The core closed what the pane holds at this place of its
            // stream. The window's copy closed with the mark in the output;
            // the title of before is held back, and the user is told why
            // a pane begins closed.
            Event::PaneClosedToClients { pane, why } => self.closed_to_clients(pane, why, cx),
            Event::IsolatedEntriesUnread { files } => self.isolated_entries_unread(files, cx),
            Event::IsolatedRecordIncomplete { why } => self.isolated_record_incomplete(why, cx),
            Event::ClientTurnedAway { placed } => self.client_turned_away(placed, cx),
            // Mimir's checking hook holds a call of an agent: the question
            // stands in the bar until it is answered or over (`held_calls`).
            Event::CallHeld { call } => self.call_held(call, window, cx),
            Event::HeldCallOver { question, conflict } => {
                self.held_call_over(question, window, cx);
                if conflict {
                    self.show_notice(t!("notice.held_conflict").into_owned(), cx);
                }
            }
            // `ssh-keygen` for a key on the hardware key has ended.
            Event::SshKeyMade { pane, outcome } => self.keygen_ended(pane, outcome, window, cx),
            // The vault was locked (`docs/SPEC.md`, "Selbstsperre des
            // Tresors"): what the window holds of it goes, and its state is
            // read again. The one place that takes this event. A lock the
            // user did not ask for is said.
            Event::VaultLocked { why } => {
                let said = match why {
                    mimir_proto::VaultLockReason::Asked => None,
                    mimir_proto::VaultLockReason::Idle => Some(t!("notice.vault_locked_idle")),
                    mimir_proto::VaultLockReason::Suspend => {
                        Some(t!("notice.vault_locked_suspend"))
                    }
                    mimir_proto::VaultLockReason::ScreenLock => {
                        Some(t!("notice.vault_locked_screen"))
                    }
                    mimir_proto::VaultLockReason::KeyReplaced => {
                        Some(t!("notice.vault_locked_key_replaced"))
                    }
                    mimir_proto::VaultLockReason::NewKeyUnproved => {
                        Some(t!("notice.vault_locked_key_unproved"))
                    }
                    mimir_proto::VaultLockReason::Unnamed => {
                        Some(t!("notice.vault_locked_unnamed"))
                    }
                    // That the core failed is said by itself, for good.
                    mimir_proto::VaultLockReason::CoreEnded => None,
                };
                // What the window shows or holds that came out of the vault
                // goes with the lock, and so do passwords typed for a
                // profile: the user is told that those are gone.
                let typed_went = self.forget_what_the_vault_gave(cx);
                let typed = typed_went.then(|| t!("notice.typed_secrets_emptied"));
                let sentences: Vec<String> = said
                    .into_iter()
                    .chain(typed)
                    .map(|sentence| sentence.into_owned())
                    .collect();
                if !sentences.is_empty() {
                    self.note = Some(sentences.join(" "));
                }
                // Nothing counts as sealed from now on: the panes a seal
                // kept back are marked so at once.
                cx.emit(WorkspaceEvent::VaultChanged);
                self.load_profiles(window, cx);
                cx.notify();
            }
        }
    }

    /// The login in this pane waits for the vault no longer: what the
    /// window said about it goes, if it still says it.
    fn vault_waits_no_longer(&mut self, pane: PaneId) {
        if let Some(said) = self.vault_wanted.remove(&pane) {
            if self.note.as_deref() == Some(said.as_str()) {
                self.note = None;
            }
        }
    }

    /// Asks the core for a new pane; `placement` is the pane it goes next
    /// to and on which side.
    fn open_pane(
        &mut self,
        placement: Option<(PaneId, Edge)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A pane beside one on a host is a pane on that host: whoever
        // splits a pane wants more room for the same work.
        let host = placement.and_then(|(beside, _)| {
            let profile = self.pane_profiles.get(&beside)?.clone();
            let label = self.pane_hosts.get(&beside)?.clone();
            Some((beside, profile, label))
        });
        match host {
            Some((beside, profile, label)) => {
                self.open_beside_on_host(beside, placement, profile, label, window, cx);
            }
            None => self.open_pane_for(placement, None, window, cx),
        }
    }

    /// Asks the core for another pane on the host of `beside`, for the
    /// same profile. It gets a session of its own if the profile asks for
    /// sessions, and no second login: the connection is shared.
    fn open_beside_on_host(
        &mut self,
        beside: PaneId,
        placement: Option<(PaneId, Edge)>,
        profile: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What the profile asks for; if the window does not have the
        // profile, what holds for the pane that is split.
        let wants_session = self
            .profiles
            .iter()
            .find(|known| known.id == profile)
            .map_or_else(|| !self.no_session.contains(&beside), |known| known.tmux);
        // A pane beside one of a server is one of a server.
        let server = self.is_server_profile(&profile);
        if server {
            self.server_on_its_way();
        }
        let response = self.client.send(Request::OpenSshPane {
            profile: profile.clone(),
            session: None,
            columns: FIRST_COLUMNS,
            rows: FIRST_ROWS,
            for_client: false,
            isolated: false,
        });
        self.awaited += 1;
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.awaited = this.awaited.saturating_sub(1);
                if let Response::PaneOpened { pane } = &response {
                    this.pane_answered(*pane, server, cx);
                }
                if server {
                    this.server_arrived(cx);
                }
                match response {
                    Response::PaneOpened { pane } => {
                        this.pane_hosts.insert(pane, label);
                        this.note_pane_profile(pane, profile, cx);
                        // A connect: how the hooks of the host stand now.
                        this.ask_host_hooks(cx);
                        // The host may have named the session before this
                        // answer came.
                        this.session_known(pane, cx);
                        let not_kept = this.not_kept.remove(&pane);
                        if wants_session {
                            this.wants_session.insert(pane);
                            if not_kept {
                                this.say_not_kept(pane, cx);
                            }
                        } else {
                            this.no_session.insert(pane);
                        }
                        this.place(pane, placement, cx);
                        this.update_sidebar(cx);
                    }
                    Response::Error { message, .. } => {
                        this.notice = Some(t!("notice.open_failed", reason = message).into_owned());
                    }
                    _ => {}
                }
                this.arrange_as_saved(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The same, and `opened` hears which pane it became, or that none
    /// did.
    fn open_pane_for(
        &mut self,
        placement: Option<(PaneId, Edge)>,
        opened: Option<access::Opened>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = (self.persistence == Persistence::Tmux).then(|| {
            let name = session_name(self.next_session);
            self.next_session = self.next_session.saturating_add(1);
            // Nothing that is kept for a session of this name is this
            // session's.
            self.new_sessions.insert(name.clone());
            self.made_here.insert(name.clone());
            name
        });
        self.request_pane(placement, session, opened, window, cx);
    }

    /// Asks the core for a pane, in the given tmux session if there is one.
    fn request_pane(
        &mut self,
        placement: Option<(PaneId, Edge)>,
        session: Option<String>,
        opened: Option<access::Opened>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = session.clone();
        // The user's own resume of a session listens for its pane too.
        let by_client = matches!(opened, Some((access::Opener::Client, _)));
        if by_client {
            self.client_pane_coming();
        }
        // While its pane is on its way, a session is not one without a pane.
        if let Some(name) = &name {
            self.opening.insert(name.clone());
        }
        // For this pane and no other; kept for the second try below.
        let directory = self.wished_directory.take();
        let request = self.request_for_pane(session, by_client, directory.clone());
        let response = self.client.send(request);
        self.awaited += 1;
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.awaited = this.awaited.saturating_sub(1);
                if let Some(name) = &name {
                    this.opening.remove(name);
                }
                // A pane of this machine is no server's.
                match &response {
                    Response::PaneOpened { pane } => {
                        this.pane_answered(*pane, false, cx);
                        // Whose pane it is decides who gets the keyboard.
                        if by_client {
                            this.client_pane_opened(*pane, cx);
                        } else {
                            this.users_pane_opened(*pane, window, cx);
                        }
                    }
                    _ if by_client => this.client_pane_failed(),
                    _ => {}
                }
                match response {
                    Response::PaneOpened { pane } => {
                        if let Some(name) = name {
                            this.in_session_here(pane, name, cx);
                        }
                        this.place(pane, placement, cx);
                        if let Some((_, opened)) = opened {
                            let _ = opened.send(Ok(Carried::Opened { pane: pane.0 }));
                        }
                    }
                    Response::Error {
                        code: ErrorCode::Spawn,
                        message,
                    } if name.is_some() && this.persistence == Persistence::Tmux => {
                        // No tmux: the pane opens all the same, and so do
                        // the ones after it. The user has to know what that
                        // means.
                        this.persistence = Persistence::None;
                        this.notice =
                            Some(t!("notice.tmux_missing", reason = message).into_owned());
                        this.wished_directory = directory;
                        this.request_pane(placement, None, opened, window, cx);
                        cx.notify();
                    }
                    // A client's pane, on a machine that makes none in this
                    // run: it opens as every other pane does there.
                    Response::NoBox { why, .. } if by_client && why.is_machines() => {
                        this.machine_has_no_box = true;
                        this.wished_directory = directory;
                        this.request_pane(placement, name, opened, window, cx);
                    }
                    // Never without one instead: that is the user's to ask
                    // for, on the page Settings.
                    Response::NoBox { why, link } => {
                        this.say_no_box(why, link.as_deref());
                        if let Some((_, opened)) = opened {
                            let _ = opened.send(Err(Refusal {
                                code: RefusalCode::Busy,
                                message: "No box can be made for the pane; none was opened."
                                    .to_owned(),
                            }));
                        }
                        cx.notify();
                    }
                    Response::Error { message, .. } => {
                        this.notice = Some(t!("notice.open_failed", reason = message).into_owned());
                        if let Some((_, opened)) = opened {
                            let _ = opened.send(Err(Refusal {
                                code: RefusalCode::Busy,
                                message: "The pane could not be opened.".to_owned(),
                            }));
                        }
                        cx.notify();
                    }
                    _ => {}
                }
                this.arrange_as_saved(window, cx);
            });
        })
        .detach();
    }

    /// Notes that a pane of this machine shows a session. A pane that was
    /// isolated in the last run, or whose session's pane was isolated when
    /// it went, is isolated from the moment it is known, before anybody
    /// can ask for it.
    fn in_session_here(&mut self, pane: PaneId, name: String, cx: &mut Context<Self>) {
        let isolated_here = self.isolated_without_pane.remove(&name);
        let was_isolated = isolated_here
            || self
                .saved
                .as_ref()
                .is_some_and(|saved| saved.isolated.contains(&name));
        // One the list says was not isolated waits for the seal of its
        // entry, and one a seal keeps isolated is isolated, before anybody
        // can ask for it.
        self.session_shown(pane, &name, cx);
        // A session from before this run that nothing kept names: nothing
        // says that it was not isolated (`standing`, finding SO-1).
        let unnamed = self.is_unnamed_from_before(&name);
        self.sessions.insert(pane, name);
        if was_isolated {
            self.set_isolated(pane, true, cx);
        }
        if unnamed {
            self.was_isolated.insert(pane);
            if !was_isolated {
                self.unproven.insert(pane);
            }
            self.set_isolated(pane, true, cx);
        }
        self.session_known(pane, cx);
        self.tell_detachable(pane, cx);
    }

    /// Asks the core for a new pane in a new session for a session of this
    /// machine that the last run kept and that is gone, in the directory
    /// its shell worked in (docs/SPEC.md, "Lokale Panes nach einem Neustart
    /// des Rechners"). The pane takes the place of the session in the
    /// layout of the last run by the name, and says that it is new until
    /// it is used.
    fn request_anew(&mut self, gone: Anew, window: &mut Window, cx: &mut Context<Self>) {
        let name = gone.session.clone();
        self.opening.insert(name.clone());
        let response = self.client.send(Request::ReopenPane {
            session: gone.session,
            directory: gone.directory.clone(),
            columns: FIRST_COLUMNS,
            rows: FIRST_ROWS,
            isolated: gone.isolated,
        });
        self.awaited += 1;
        let directory = gone.directory;
        let isolated = gone.isolated;
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.awaited = this.awaited.saturating_sub(1);
                this.opening.remove(&name);
                match response {
                    Response::PaneReopened {
                        pane,
                        anew,
                        at_home,
                    } => {
                        // A pane of this machine is no server's.
                        this.pane_answered(pane, false, cx);
                        this.in_session_here(pane, name, cx);
                        // A session that was there after all is shown as
                        // it is, like any other.
                        if anew {
                            if isolated {
                                this.no_history_file.insert(pane);
                            }
                            this.restarted.insert(pane);
                            this.reopened.insert(pane, Reopened { directory, at_home });
                        }
                        this.update_sidebar(cx);
                        cx.notify();
                    }
                    Response::Error {
                        code: ErrorCode::Spawn,
                        message,
                    } if this.persistence == Persistence::Tmux => {
                        // No tmux: as at any start without it.
                        this.persistence = Persistence::None;
                        this.notice =
                            Some(t!("notice.tmux_missing", reason = message).into_owned());
                        this.request_pane(None, None, None, window, cx);
                        cx.notify();
                    }
                    Response::NoBox { why, link } => {
                        this.say_no_box(why, link.as_deref());
                        cx.notify();
                    }
                    Response::Error { message, .. } => {
                        this.notice = Some(t!("notice.open_failed", reason = message).into_owned());
                        cx.notify();
                    }
                    _ => {}
                }
                this.arrange_as_saved(window, cx);
            });
        })
        .detach();
    }

    /// Notes where a pane belongs. The core announces a pane on another
    /// path than it answers the request, so the pane may be there already.
    fn place(&mut self, pane: PaneId, placement: Option<(PaneId, Edge)>, cx: &mut Context<Self>) {
        let Some((neighbour, edge)) = placement else {
            return;
        };
        if self.tree.contains(pane) {
            self.tree.move_to(pane, neighbour, edge);
            // What the pointer held is no longer where it was.
            self.drag = None;
            cx.notify();
        } else {
            self.placements.insert(pane, (neighbour, edge));
        }
    }

    fn add_pane(
        &mut self,
        id: PaneId,
        columns: u16,
        rows: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panes.contains_key(&id) {
            return;
        }
        // A pane of a server may be on its way, and this may be it: until
        // the core's answer says whose it is, no client hears of it.
        if self.server_opening > 0 && !self.answered.contains(&id) {
            self.unclaimed.insert(id);
            self.set_isolated(id, true, cx);
        }
        // The data directory does not open (`standing`): which pane the
        // user had isolated cannot be read, so each begins isolated, as one
        // that was isolated before. The user ends it in the window.
        if self.data_unusable.is_some() {
            self.was_isolated.insert(id);
            self.set_isolated(id, true, cx);
        }
        // The same rows as the grid in the core: the same scrollback (the
        // core's is this default too), and nothing else of the options
        // has a say in what a grid holds. Whether the host may write to
        // the clipboard is the core's to know; this grid answers nothing.
        let terminal =
            Terminal::with_options(columns.into(), rows.into(), TerminalOptions::default());
        let view = cx.new(|cx| {
            let mut view = TerminalView::new(terminal, cx);
            // The window asks the core for the remote of the pane when the
            // pane needs it for a reference such as `!243`.
            view.watch_remote();
            view
        });
        let events = cx.subscribe_in(
            &view,
            window,
            move |this, _, event: &TerminalViewEvent, window, cx| {
                this.handle_pane_event(id, event, window, cx)
            },
        );
        let focus = cx.on_focus_in(&view.focus_handle(cx), window, move |this, _, cx| {
            if this.active != Some(id) {
                this.active = Some(id);
                this.update_sidebar(cx);
                // A click into the pane gives it the keyboard without
                // `activate`: the agent panel is for this pane now, and
                // asks about it at once, not at its next round.
                this.ask_agent(cx);
                cx.notify();
            }
        });
        self.panes.insert(
            id,
            Pane {
                view,
                title: None,
                _subscriptions: [events, focus],
            },
        );

        let placement = self
            .placements
            .remove(&id)
            .filter(|(neighbour, _)| self.tree.contains(*neighbour))
            .or_else(|| {
                let beside = self.active.filter(|active| self.tree.contains(*active));
                beside
                    .or_else(|| self.tree.panes().last().copied())
                    .map(|neighbour| (neighbour, Edge::Right))
            });
        match placement {
            Some((neighbour, edge)) => self.tree.insert(id, Some(neighbour), edge),
            None => self.tree.insert(id, None, Edge::Right),
        };
        // A border or a pane the pointer holds is no longer where it was,
        // and its name may now mean another one.
        self.drag = None;
        self.new_pane_arrived(id, window, cx);
        // The core may have said already that the pane is in a session.
        self.tell_detachable(id, cx);
        // This may be the pane the layout of the last run waited for.
        self.arrange_as_saved(window, cx);
    }

    fn remove_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        self.vault_waits_no_longer(id);
        self.box_senders.retain(|(pane, _)| *pane != id);
        self.not_kept.remove(&id);
        self.unclaimed.remove(&id);
        self.was_isolated.remove(&id);
        self.unproven.remove(&id);
        self.lifted_by_user.remove(&id);
        self.lifts_waiting.remove(&id);
        self.titles_held.remove(&id);
        self.closes_as_fed.remove(&id);
        self.answered.remove(&id);
        self.asking_to_close.remove(&id);
        self.lift_gone_with(id, cx);
        let went = self.pane_goes(id, window, cx);
        let detached = self.detaching.remove(&id);
        // An offer for the host of a pane goes with the pane, and so do
        // the bar of its keys and its run of `ssh-keygen`.
        self.tmux_offers.retain(|shown| shown.pane != id);
        if self
            .key_picker
            .as_ref()
            .is_some_and(|picker| picker.pane == id)
        {
            self.key_picker = None;
        }
        // A key made at the request of the page "SSH": back to that page
        // once its pane has gone (`ssh_keys`).
        let back_to_ssh = self.panes.contains_key(&id) && self.keygen_pane_gone(id);
        self.unreached.remove(&id);
        self.unreached_closed.remove(&id);
        self.logged_in.remove(&id);
        self.login_tests.remove(&id);
        self.input_held.remove(&id);
        self.input_held_closed.remove(&id);
        self.branches.remove(&id);
        self.loads.remove(&id);
        self.git_tops.remove(&id);
        if self.panes.remove(&id).is_none() {
            return;
        }
        // The session of an isolated pane may run on without it: it stays
        // kept from clients, and comes back isolated.
        if self.isolated.contains(&id) {
            if let Some(session) = self.sessions.get(&id) {
                self.isolated_without_pane.insert(session.clone());
            }
        }
        // A pane in a session on this machine may leave it behind, let go
        // or lost: this machine says which of its sessions have no pane.
        let local_session = !self.pane_hosts.contains_key(&id)
            && !self.pane_profiles.contains_key(&id)
            && self.sessions.contains_key(&id);
        self.minimized.retain(|entry| entry.pane != id);
        // A pane that had lost the way to its session goes, and the
        // session does not: closing such a pane ends nothing on the host.
        // The user is told which session runs on and where. A pane whose
        // session another pane has taken up has no session any more: the
        // session was handed over to that pane, and nothing is said.
        let lost = self.ended.get(&id) == Some(&Exit::Lost);
        if let (true, Some(session)) = (lost, self.sessions.get(&id)) {
            let host = self
                .pane_hosts
                .get(&id)
                .cloned()
                .unwrap_or_else(|| self.host.clone());
            // What was said when the pane was cut off is said by this now.
            if self.notice.as_deref() == Some(&*t!("notice.pane_lost")) {
                self.notice = None;
            }
            self.note =
                Some(t!("notice.session_runs_on", session = session, host = host).into_owned());
        }
        // A pane that was let go: its session runs on, and the user is told
        // where.
        if let (true, Some(session)) = (detached, self.sessions.get(&id)) {
            self.note = Some(match self.pane_hosts.get(&id) {
                Some(host) => {
                    t!("notice.session_runs_on", session = session, host = host).into_owned()
                }
                None => t!("notice.session_detached_here", session = session).into_owned(),
            });
        }
        // The name goes with the pane, also from the disk: a later session
        // of the same name is not to inherit it. A session that went over
        // to another pane took its name along, and a session whose pane was
        // let go keeps it: it runs on and comes back.
        if let Some(key) = self.name_key(id) {
            let shown_elsewhere = self
                .panes
                .keys()
                .any(|other| self.name_key(*other).as_ref() == Some(&key));
            if !shown_elsewhere {
                if !detached {
                    self.forget_name(&key);
                }
                // The switch of the pane goes with it in either case: it
                // holds while both the pane and its session are there.
                cx.emit(WorkspaceEvent::SessionLeft {
                    pane: id,
                    profile: key.profile,
                    session: key.session,
                });
            }
        }
        self.names.remove(&id);
        // The folder lets the pane go; the folder stays, empty or not.
        self.pane_folder.remove(&id);
        if self.naming.as_ref().is_some_and(|naming| naming.pane == id) {
            self.naming = None;
        }
        self.sessions.remove(&id);
        self.pane_hosts.remove(&id);
        self.boxed.remove(&id);
        self.wants_session.remove(&id);
        // A pane of a host that goes may leave its session behind, or have
        // taken it along: the host says which.
        if let Some(profile) = self.pane_profiles.remove(&id) {
            // Also when no pane of the profile is left: the host stays
            // listed with its sessions without a pane for as long as its
            // connection stands, and the core answers over that alone.
            self.look_at_host(profile, window, cx);
            // The connection may be gone with it: the core says.
            self.ask_host_hooks(cx);
        }
        self.coming_back.remove(&id);
        self.kept.remove(&id);
        self.no_session.remove(&id);
        self.forget_shell_start(id);
        self.taken_up.remove(&id);
        self.new_on_host.remove(&id);
        self.restarted.remove(&id);
        self.reopened.remove(&id);
        self.ended.remove(&id);
        self.isolated.remove(&id);
        self.escaped.remove(&id);

        self.no_history_file.remove(&id);
        self.held_panes.remove(&id);
        self.uploads.remove(&id);
        self.wait_order.remove(&id);
        self.inbox_calls.remove(&id);
        if self.zoomed == Some(id) {
            self.zoomed = None;
        }
        let next = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom]
            .into_iter()
            .find_map(|edge| self.tree.neighbour(id, edge));
        self.tree.remove(id);
        self.placements.remove(&id);
        self.placements.retain(|_, (neighbour, _)| *neighbour != id);
        // The pane the pointer holds may be this one, and a border it holds
        // may be gone or have its name passed on to another one.
        self.drag = None;
        if self.active == Some(id) {
            self.active = None;
            let next = next.or_else(|| self.tree.panes().first().copied());
            // Only a pane the user closed hands the keyboard on
            // (`users_place`).
            self.hand_on_after(went, next, window, cx);
        }
        // Minimised panes are not gone: the window stays for them.
        if self.panes.is_empty() {
            cx.emit(WorkspaceEvent::Empty);
        }
        if local_session {
            self.look_at_this_machine(window, cx);
        }
        // Not for a client's close, and never over the page Vault.
        if back_to_ssh && !went.by_client && !self.secret_page_open() {
            self.show_ssh(window, cx);
        }
        self.update_sidebar(cx);
        self.update_inbox(cx);
        cx.notify();
    }

    /// Gives a pane the keyboard.
    fn activate(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        // Never for a call of an AI client (`users_place`).
        if self.keyboard_stays_for_client(id) {
            return;
        }
        if let Some(pane) = self.panes.get(&id) {
            // A field in which a pane was being named loses the keyboard:
            // what was typed into it is dropped.
            self.naming = None;
            // A pane that gets the keyboard is to be seen: a page in the
            // place of the panes goes.
            self.settings = None;
            self.ai = None;
            self.vault = None;
            self.hooks = None;
            self.overview = None;
            self.record = None;
            self.known_hosts = None;
            self.past.page = None;
            // The user chose a pane: an overview or a page a client asked
            // for while a page was open does not come any more.
            self.overview_pending = None;
            self.page_pending = None;
            self.ssh_shown = false;
            self.audit_shown = false;
            // Another pane than the zoomed one is to be seen.
            if self.zoomed.is_some_and(|zoomed| zoomed != id) {
                self.zoomed = None;
            }
            self.active = Some(id);
            pane.view.focus_handle(cx).focus(window, cx);
            self.update_sidebar(cx);
            self.ask_agent(cx);
            cx.notify();
        }
    }

    /// Shows the page with the settings in the place of the panes. Their
    /// programs run on behind it.
    fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.known_hosts = None;
        self.past.page = None;
        self.ai = None;
        self.vault = None;
        self.hooks = None;
        self.overview = None;
        self.record = None;
        self.ssh_shown = false;
        self.audit_shown = false;
        if self.settings.is_none() {
            let info = self.settings_info.clone();
            let (size, kept) = (self.text_size, self.text_size_kept.clone());
            let held = self.keyring_held.clone();
            let presets = self.ai_state.clone();
            let page = cx.new(|cx| {
                let mut page = SettingsPage::new(info, cx);
                page.set_presets(&presets, cx);
                page.set_text_size(size, kept, cx);
                if let Some(held) = held {
                    page.set_keyring_held(held, cx);
                }
                page
            });
            let closed = cx.subscribe_in(
                &page,
                window,
                |this, _, event: &SettingsPageEvent, window, cx| match event {
                    SettingsPageEvent::Closed => this.close_settings(window, cx),
                    SettingsPageEvent::TextSizeChosen(size) => {
                        this.choose_text_size(*size, window, cx)
                    }
                    SettingsPageEvent::CopyProfilesRequested => {
                        this.copy_production_profiles(window, cx)
                    }
                    SettingsPageEvent::PaneRuntimeChosen(runtime) => {
                        this.choose_pane_runtime(*runtime, window, cx)
                    }
                    SettingsPageEvent::PaneWithoutBoxRequested => this.open_without_box(window, cx),
                    SettingsPageEvent::WindowBarChosen(choice) => {
                        this.choose_window_bar(*choice, window, cx)
                    }
                },
            );
            // Ends with the page.
            cx.subscribe(
                &page,
                |this, _, request: &settings_page::PresetRequest, cx| this.ask_preset(request, cx),
            )
            .detach();
            self.settings = Some((page, closed));
            self.tell_open_page(cx);
            // What Mimir holds in the system's keyring, read anew for the
            // list of what it keeps.
            self.ask_keyring(window, cx);
            self.ask_runtimes(window, cx);
            // Who draws the bar of the window, and why (`titlebar`).
            self.tell_window_bar(window, cx);
            // What holds may have changed since the gate was last asked.
            cx.emit(WorkspaceEvent::Ai(AiPageEvent::StateRequested));
        }
        // Nothing the pointer held in the panes is there any more.
        self.drag = None;
        self.hovered = None;
        if let Some((page, _)) = &self.settings {
            page.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Asks the core what Mimir holds in the system's keyring and hands
    /// the answer to the settings page, which lists it by description.
    fn ask_keyring(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let response = self.client.send(Request::KeyringEntries {});
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                this.take_keyring_held(&response, cx);
            });
        })
        .detach();
    }

    /// Keeps what the core said of the system's keyring and shows it on
    /// the settings page if that is open. An answer that is none (a core
    /// that does not know the question) changes nothing.
    fn take_keyring_held(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(held) = keyring_held(response, &self.profiles) else {
            return;
        };
        self.keyring_held = Some(held.clone());
        if let Some((page, _)) = &self.settings {
            page.update(cx, |page, cx| page.set_keyring_held(held, cx));
        }
    }

    /// Shows the page about AI in the place of the panes.
    fn show_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.known_hosts = None;
        self.past.page = None;
        self.settings = None;
        self.vault = None;
        self.hooks = None;
        self.overview = None;
        self.record = None;
        self.ssh_shown = false;
        self.audit_shown = false;
        if self.ai.is_none() {
            let state = self.ai_state.clone();
            let rows = self.pane_rows();
            let now = self.ai_now;
            let vault_locks = self.vault_auto_lock;
            let page = cx.new(|cx| {
                // The one switch first; everything else is folded in.
                let mut page = AiPage::folded(state, cx);
                page.set_panes(rows, cx);
                page.set_vault_locks(vault_locks, cx);
                if let Some(now) = now {
                    page.set_now(now, cx);
                }
                page
            });
            let closed =
                cx.subscribe_in(&page, window, |this, _, event: &AiPageEvent, window, cx| {
                    match event {
                        AiPageEvent::Closed => this.close_settings(window, cx),
                        // The way to the log does what the key for it does.
                        AiPageEvent::LogRequested => this.show_audit(window, cx),
                        AiPageEvent::HooksRequested => this.show_hooks(window, cx),
                        // From the part about seals: the vault is to be
                        // opened or set up.
                        AiPageEvent::VaultRequested => this.show_vault(window, cx),
                        // The seals are to be made anew: on the page Vault,
                        // where the way in is given once more, with the
                        // form open (`docs/SPEC.md`, "Siegel neu anlegen").
                        AiPageEvent::SealsAnewRequested => {
                            this.show_vault(window, cx);
                            if let Some((page, _)) = &this.vault {
                                page.update(cx, |page, cx| page.open_seals_anew(cx));
                            }
                        }
                        // The user's word that the missing vault is gone:
                        // the window's own request, as on the page Vault.
                        AiPageEvent::VaultGoneConfirmed => this.confirm_vault_gone(window, cx),
                        AiPageEvent::CommandCopied => {
                            if let Some(command) = this.ai_state.command.clone() {
                                cx.write_to_clipboard(ClipboardItem::new_string(command));
                            }
                        }
                        AiPageEvent::ClientCommandCopied(client) => {
                            let command = this.ai_state.client_commands.get(client).cloned();
                            if let Some(command) = command {
                                cx.write_to_clipboard(ClipboardItem::new_string(command));
                            }
                        }
                        // What the keys and the menu of a pane do as well.
                        pane if this.pane_switched_on_page(pane, cx) => {}
                        // The switches decide nothing here: whoever owns
                        // the gate hears of them and says what is true
                        // afterwards; one that gives an AI more, after the
                        // user's yes to the bar (`confirm_lift`).
                        other => this.page_asks(other, cx),
                    }
                });
            self.ai = Some((page, closed));
            self.ask_runtimes(window, cx);
            self.tell_open_page(cx);
            // What the page shows may be old: its owner is asked.
            cx.emit(WorkspaceEvent::Ai(AiPageEvent::StateRequested));
        }
        self.drag = None;
        self.hovered = None;
        if let Some((page, _)) = &self.ai {
            page.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Goes back from a page to the panes; the pane that had the keyboard
    /// has it again.
    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An overview a client asked for while this page was open comes
        // now; activating the pane below would forget it.
        let pending = self.overview_pending.take();
        // So does a page a client asked for.
        let page_pending = self.page_pending.take();
        let ssh = std::mem::take(&mut self.ssh_shown);
        let audit = std::mem::take(&mut self.audit_shown);
        let vault = self.vault.take().is_some();
        let hooks = self.hooks.take().is_some();
        let overview = self.overview.take().is_some();
        let record = self.record.take().is_some();
        let settings = self.settings.take().is_some();
        let ai = self.ai.take().is_some();
        let known = self.known_hosts.take().is_some();
        let sessions = self.past.page.take().is_some();
        if ![
            settings, ai, ssh, audit, vault, hooks, overview, record, known, sessions,
        ]
        .contains(&true)
        {
            return;
        }
        match self.active {
            Some(active) => self.activate(active, window, cx),
            None => self.focus_handle.focus(window, cx),
        }
        // Not the page itself that the user just left.
        let left = |page: mimir_proto::control::Page| match page {
            mimir_proto::control::Page::Settings => settings,
            mimir_proto::control::Page::Ssh => ssh,
            mimir_proto::control::Page::Log => audit,
            mimir_proto::control::Page::Sessions => sessions,
        };
        match (pending, page_pending) {
            // Not the overview itself: it was what the user just left.
            (Some(view), _) if !overview => self.show_overview(view, false, window, cx),
            (_, Some(page)) if !left(page) => self.show_page_without_keyboard(page, window, cx),
            _ => self.tell_open_page(cx),
        }
        cx.notify();
    }

    /// Tells the sidebar which page stands in the place of the panes, so
    /// that its foot can show where the user is.
    fn tell_open_page(&mut self, cx: &mut Context<Self>) {
        let page = if self.settings.is_some() {
            Some(PageKind::Settings)
        } else if self.ai.is_some() {
            Some(PageKind::Ai)
        } else if self.vault.is_some() {
            Some(PageKind::Vault)
        } else if self.hooks.is_some() {
            Some(PageKind::Hooks)
        } else if self.past.page.is_some() {
            Some(PageKind::Sessions)
        } else if self.overview.is_some() {
            Some(PageKind::Overview)
        } else if self.ssh_shown || self.known_hosts.is_some() {
            // The page "Known hosts" belongs to the page "SSH".
            Some(PageKind::Ssh)
        } else if self.audit_shown {
            Some(PageKind::Audit)
        } else {
            None
        };
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_open_page(page, cx));
    }

    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.show_settings(window, cx);
    }

    fn open_ssh(&mut self, _: &OpenSsh, window: &mut Window, cx: &mut Context<Self>) {
        self.show_ssh(window, cx);
    }

    fn open_audit(&mut self, _: &OpenAudit, window: &mut Window, cx: &mut Context<Self>) {
        self.show_audit(window, cx);
    }

    fn open_vault(&mut self, _: &OpenVault, window: &mut Window, cx: &mut Context<Self>) {
        self.show_vault(window, cx);
    }

    fn open_sessions(&mut self, _: &OpenSessions, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sessions(window, cx);
    }

    /// Shows the page with the hooks of Claude Code in the place of the
    /// panes. It reads the files as they are now.
    fn show_hooks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.known_hosts = None;
        self.past.page = None;
        self.settings = None;
        self.ai = None;
        self.vault = None;
        self.overview = None;
        self.record = None;
        self.ssh_shown = false;
        self.audit_shown = false;
        if self.hooks.is_none() {
            let setup = self.hooks_setup.clone();
            let page = cx.new(|cx| HooksPage::new(setup, cx));
            let events = cx.subscribe_in(
                &page,
                window,
                |this, _, event: &HooksPageEvent, window, cx| match event {
                    HooksPageEvent::Closed => this.close_settings(window, cx),
                    // A page of the documentation the user chose: the
                    // system opens it with the program it has for the web.
                    // Mimir connects to nothing itself.
                    HooksPageEvent::LinkChosen(url) => this.link_opener.open(url),
                    HooksPageEvent::HostsReadRequested => this.read_all_hosts(cx),
                    HooksPageEvent::HostReadRequested { profile } => {
                        this.ask_host_file(profile.clone(), cx);
                        this.ask_host_hooks(cx);
                    }
                    HooksPageEvent::HostPlanRequested { profile, change } => {
                        this.plan_host_hooks(profile.clone(), *change, cx)
                    }
                    HooksPageEvent::HostApplyRequested { profile, plan } => {
                        this.apply_host_hooks(profile.clone(), plan.clone(), window, cx)
                    }
                    HooksPageEvent::HostPlanDropped { profile } => this.drop_host_plan(profile, cx),
                    HooksPageEvent::HostOutcomeClosed { profile } => {
                        this.close_host_outcome(profile, cx)
                    }
                    HooksPageEvent::RecordLevelChosen { profile, level } => {
                        this.choose_record_level(profile.clone(), *level, cx)
                    }
                    HooksPageEvent::RecordRequested { profile } => {
                        this.show_host_record(profile.clone(), window, cx)
                    }
                    HooksPageEvent::Bars(change) => cx.emit(WorkspaceEvent::Bars(change.clone())),
                },
            );
            let level = self.record_local;
            page.update(cx, |page, cx| page.set_record_level(level, cx));
            self.hooks = Some((page, events));
            self.tell_bars(cx);
            // The level of the record of this machine is the core's.
            self.ask_record_status(cx);
            self.tell_open_page(cx);
            // The SSH hosts: what the window knows now, and what the core
            // says now.
            self.tell_host_hooks(cx);
            self.ask_host_hooks(cx);
        }
        self.drag = None;
        self.hovered = None;
        if let Some((page, _)) = &self.hooks {
            page.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Shows the page with the vault in the place of the panes and asks
    /// the core how the vault stands: that is the core's to say.
    fn show_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.known_hosts = None;
        self.past.page = None;
        self.settings = None;
        self.ai = None;
        self.hooks = None;
        self.overview = None;
        self.record = None;
        self.ssh_shown = false;
        self.audit_shown = false;
        if self.vault.is_none() {
            // Nothing is taken from an earlier look at the vault: until
            // the core answers, the page says that it does not know.
            self.vault_state = None;
            self.vault_ways = None;
            self.vault_key = None;
            let view = self.vault_view();
            let memory = self
                .vault_shut_by_start
                .then_some(mimir_proto::VaultMemory::SHUT_BY_START);
            let page = cx.new(|cx| VaultPage::new(view, memory, cx));
            let events = cx.subscribe_in(&page, window, Self::handle_vault_event);
            self.vault = Some((page, events));
            self.keep_asking_vault_locking(window, cx);
            self.tell_open_page(cx);
        }
        self.drag = None;
        self.hovered = None;
        if let Some((page, _)) = &self.vault {
            page.focus_handle(cx).focus(window, cx);
        }
        // The names of the profiles come with it: a secret is named by
        // the profile it belongs to.
        self.load_profiles(window, cx);
        // Mimir's SSH keys, whose secret part the vault keeps too.
        self.load_ssh_keys(cx);
        cx.notify();
    }

    /// What the profiles that log in with one of Mimir's SSH keys are
    /// called, sorted and each once.
    fn key_users(&self) -> Vec<String> {
        let mut users: Vec<String> = self
            .profiles
            .iter()
            .filter(|profile| {
                profile
                    .login
                    .key()
                    .is_some_and(|key| self.ssh_key_list.iter().any(|kept| kept.id == key))
            })
            .map(|profile| profile.label())
            .collect();
        users.sort();
        users.dedup();
        users
    }

    /// What the page "Vault" shows, from what the core last said.
    fn vault_view(&self) -> VaultView {
        let directory = self
            .settings_info
            .places
            .iter()
            .find(|place| place.kind == PlaceKind::Vault)
            .map(|place| place.path.clone());
        let (status, kept) = match &self.vault_state {
            Some((status, kept)) => (Some(*status), kept.as_slice()),
            None => (None, &[][..]),
        };
        let kept = kept
            .iter()
            .map(|secret| {
                let mut profiles = self.profiles.iter();
                let profile = profiles.find(|profile| profile.id == secret.profile);
                let hop = profile
                    .filter(|profile| profile.jumps.len() > 1)
                    .and_then(|profile| {
                        let mut jumps = profile.jumps.iter();
                        jumps.find(|jump| secret.slot.jump() == Some(jump.slot))
                    });
                KeptRow {
                    profile: secret.profile.clone(),
                    name: profile.map(|profile| profile.label()),
                    slot: secret.slot,
                    hop: hop.map(|jump| jump.host.clone()),
                }
            })
            .collect();
        let (name, ways) = self.vault_ways.clone().unwrap_or_default();
        let ssh_keys = self
            .ssh_key_list
            .iter()
            .map(|key| KeptKey {
                name: key.name.clone(),
                kind: key.kind,
            })
            .collect();
        let key_users = self.key_users();
        // What the profiles of this machine are called: the page names a
        // secret of an export file by its profile before it is imported.
        let profiles = self
            .profiles
            .iter()
            .map(|profile| KnownProfile {
                id: profile.id.clone(),
                name: profile.label(),
            })
            .collect();
        VaultView {
            status,
            kept,
            ssh_keys,
            key_users,
            profiles,
            directory,
            name,
            ways,
            key: self.vault_key,
            to_confirm: self.ai_state.unconfirmed.len(),
            shell_settings: self
                .vault_shell_settings
                .iter()
                .map(|id| KnownProfile {
                    id: id.clone(),
                    name: self
                        .profiles
                        .iter()
                        .find(|profile| profile.id == *id)
                        .map(|profile| profile.label())
                        .unwrap_or_default(),
                })
                .collect(),
        }
    }

    /// Asks the core for what the user asked of the vault. A master
    /// password or a PIN goes from the page's event into the request and
    /// nowhere else.
    fn handle_vault_event(
        &mut self,
        _page: &Entity<VaultPage>,
        event: &VaultPageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What a "no" of the core means depends on what was asked. It is
        // worked out now, so that nothing typed is kept for the answer.
        let refusals = event.refusals();
        let request = match event {
            VaultPageEvent::Closed => return self.close_settings(window, cx),
            VaultPageEvent::RightsRequested => return self.show_ai(window, cx),
            VaultPageEvent::SetUpRequested(master) => Request::SetUpVault {
                master: master.clone(),
            },
            VaultPageEvent::UnlockRequested(master) => Request::UnlockVault {
                master: master.clone(),
            },
            VaultPageEvent::LockRequested => Request::LockVault {},
            VaultPageEvent::GoneConfirmed => Request::ConfirmVaultGone {},
            VaultPageEvent::ForgetRequested { profile, slot } => Request::ForgetSecret {
                profile: profile.clone(),
                slot: *slot,
            },
            VaultPageEvent::KeyStatusRequested => {
                // What the key said before is not what it says now.
                self.vault_key = None;
                Request::HardwareKey {}
            }
            VaultPageEvent::UnlockWithKeyRequested {
                way,
                pin,
                confirmed,
            } => Request::UnlockVaultWithKey {
                way: way.clone(),
                pin: pin.clone(),
                confirmed: *confirmed,
            },
            VaultPageEvent::ProveForNewKeyRequested {
                way,
                pin,
                confirmed,
            } => Request::ProveForVaultKey {
                way: way.clone(),
                pin: pin.clone(),
                confirmed: *confirmed,
            },
            VaultPageEvent::ProofForgotten => {
                // Nothing to wait for and nothing to show.
                let forgotten = self.client.send(Request::ForgetVaultProof {});
                cx.spawn_in(window, async move |_, _| {
                    forgotten.await;
                })
                .detach();
                return;
            }
            VaultPageEvent::SetMasterByKeyRequested {
                way,
                pin,
                confirmed,
                new,
            } => Request::SetMasterByKey {
                way: way.clone(),
                pin: pin.clone(),
                confirmed: *confirmed,
                new: new.clone(),
            },
            VaultPageEvent::AddKeyRequested {
                proof,
                name,
                pin,
                confirmed,
            } => Request::AddVaultKey {
                proof: proof.clone(),
                name: name.clone(),
                pin: pin.clone(),
                confirmed: *confirmed,
            },
            VaultPageEvent::KeepOnlyRequested { proof, drop, new } => Request::KeepOnlyVaultWays {
                proof: proof.clone(),
                drop: drop.clone(),
                new: new.clone(),
            },
            VaultPageEvent::RemoveWayRequested { proof, way } => Request::RemoveVaultWay {
                proof: proof.clone(),
                way: way.clone(),
            },
            VaultPageEvent::ChangePasswordRequested { old, new } => Request::ChangeMasterPassword {
                old: old.clone(),
                new: new.clone(),
            },
            VaultPageEvent::DeleteVaultRequested { proof, name } => Request::DeleteVault {
                proof: proof.clone(),
                name: name.clone(),
            },
            VaultPageEvent::ExportRequested {
                proof,
                file,
                passphrase,
            } => Request::ExportVault {
                proof: proof.clone(),
                file: file.clone(),
                passphrase: passphrase.clone(),
            },
            VaultPageEvent::ImportReadRequested { file, passphrase } => Request::ReadVaultExport {
                file: file.clone(),
                passphrase: passphrase.clone(),
            },
            VaultPageEvent::ImportRequested {
                file,
                passphrase,
                replace,
            } => Request::ImportVault {
                file: file.clone(),
                passphrase: passphrase.clone(),
                replace: replace.clone(),
            },
            VaultPageEvent::NewKeyAnswerRequested {
                way,
                pin,
                confirmed,
            } => Request::AnswerForNewVaultKey {
                way: way.clone(),
                pin: pin.clone(),
                confirmed: *confirmed,
            },
            VaultPageEvent::TakeOverRequested { proof } => Request::TakeOverVault {
                proof: proof.clone(),
            },
            VaultPageEvent::AutoLockChosen(choice) => {
                Request::SetVaultAutoLock { auto_lock: *choice }
            }
            // Answered with how the vault locks itself, which holds the
            // choice: the page shows it from there.
            VaultPageEvent::OpenUnprotectedRequested => Request::OpenVaultUnprotected {},
            VaultPageEvent::SealsAnewRequested { proof } => Request::StartSealsAnew {
                proof: proof.clone(),
            },
            VaultPageEvent::RecordKeyAnewRequested { proof } => Request::MakeRecordKeyAnew {
                proof: proof.clone(),
            },
        };
        // Whether what the seals let through may be another afterwards, also
        // where the vault is as open or as locked as before.
        let changes_vault = event.changes_vault();
        // Made anew, the seals let through what the user confirms from now
        // on: the page says so.
        let seals_anew = matches!(event, VaultPageEvent::SealsAnewRequested { .. });
        let response = self.client.send(request);
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let refusal = match response {
                    // A key answered for a new key, or the vault was
                    // taken over: the page shows how the vault stands
                    // now, and the lists are read anew.
                    Response::VaultHealth { health } => {
                        if let Some((page, _)) = &this.vault {
                            page.update(cx, |page, cx| page.answered(*health, cx));
                        }
                        this.load_profiles(window, cx);
                        None
                    }
                    // The time without use was kept: the page marks it.
                    Response::VaultLocking { locking } => {
                        this.vault_locks_by_itself(&locking, cx);
                        if let Some((page, _)) = &this.vault {
                            page.update(cx, |page, cx| page.set_locking(locking, cx));
                        }
                        None
                    }
                    // A key proved itself: the form goes on to the new one.
                    Response::VaultProofKept { .. } => {
                        if let Some((page, _)) = &this.vault {
                            page.update(cx, |page, cx| page.proof_kept(cx));
                        } else {
                            // The page is gone: nobody will use the proof.
                            let forgotten = this.client.send(Request::ForgetVaultProof {});
                            cx.spawn_in(window, async move |_, _| {
                                forgotten.await;
                            })
                            .detach();
                        }
                        None
                    }
                    // What the key says about itself: the page shows it.
                    Response::HardwareKey { status } => {
                        this.vault_key = Some(status);
                        if let Some((page, _)) = &this.vault {
                            let view = this.vault_view();
                            page.update(cx, |page, cx| page.set_view(view, cx));
                        }
                        None
                    }
                    Response::Error { code, message } => {
                        let refusal = refusals.of(code);
                        if let Some((page, _)) = &this.vault {
                            page.update(cx, |page, _| page.refused_with(code, &message));
                        }
                        if refusal == VaultRefusal::Failed {
                            // What the core says is the kind of the
                            // failure, never anything of a secret. What
                            // the page has its own words for, it says
                            // itself, at the place it is about.
                            this.notice =
                                Some(t!("notice.vault_failed", reason = message).into_owned());
                        }
                        Some(refusal)
                    }
                    Response::KeyHeld { why, tries } => Some(VaultRefusal::KeyHeld { why, tries }),
                    Response::KeyRefused { why, tries } => {
                        Some(VaultRefusal::KeyRefused { why, tries })
                    }
                    // What an export file holds: the page shows it and
                    // asks what to do with each conflict. Nothing changed.
                    Response::VaultExportHolds {
                        new,
                        same,
                        conflicts,
                    } => {
                        if let Some((page, _)) = &this.vault {
                            let holds = ImportHolds {
                                new,
                                same,
                                conflicts,
                            };
                            page.update(cx, |page, cx| page.show_import(holds, cx));
                        }
                        None
                    }
                    // An export or an import is done: the page says what
                    // came of it, then how the vault stands now.
                    Response::VaultExported { secrets } => {
                        if let Some((page, _)) = &this.vault {
                            page.update(cx, |page, cx| page.exported(secrets, cx));
                        }
                        this.load_profiles(window, cx);
                        None
                    }
                    Response::VaultImported {
                        added,
                        replaced,
                        kept,
                        same,
                    } => {
                        if let Some((page, _)) = &this.vault {
                            page.update(cx, |page, cx| {
                                page.imported(added, replaced, kept, same, cx)
                            });
                        }
                        this.load_profiles(window, cx);
                        None
                    }
                    // The seals are made anew: the page says so.
                    Response::Done if seals_anew => {
                        if let Some((page, _)) = &this.vault {
                            page.update(cx, |page, cx| page.seals_made_anew(cx));
                        }
                        this.load_profiles(window, cx);
                        None
                    }
                    // Done: the page shows how the vault stands now.
                    _ => {
                        this.load_profiles(window, cx);
                        None
                    }
                };
                // The one place that says so for everything the page asked
                // for: the marks of the panes and the page "AI" are read
                // anew. `load_profiles` says it only where the vault went
                // from open to locked or back.
                if changes_vault && refusal.is_none() {
                    cx.emit(WorkspaceEvent::VaultChanged);
                }
                // A wrong master password, or one not tried yet, changes
                // how long the next one waits: the page reads it again.
                // Every other answer that changes the vault reads the state
                // anew (`load_profiles`), and the locking with it.
                let master_counted = matches!(
                    refusal,
                    Some(VaultRefusal::Wrong | VaultRefusal::WrongProof | VaultRefusal::TryLater)
                );
                if let (Some(refusal), Some((page, _))) = (refusal, &this.vault) {
                    page.update(cx, |page, cx| page.refuse(refusal, cx));
                }
                if master_counted {
                    this.ask_vault_locking(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The user's word, from the page about AI, that the missing vault is
    /// gone (`Request::ConfirmVaultGone`): then the state of the vault is
    /// read anew, and with it what the seals let through. A "no" of the
    /// core is said in the notice.
    fn confirm_vault_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let response = self.client.send(Request::ConfirmVaultGone {});
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Response::Error { message, .. } = response {
                    this.notice = Some(t!("notice.vault_failed", reason = message).into_owned());
                }
                this.load_profiles(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the core how the vault locks itself and how the master
    /// password may be tried now, for the page "Vault" if it is shown.
    /// There is no clock of the window for it: it is read when the page is
    /// shown and after every answer about the vault.
    ///
    /// The page asks for no secret before it knows whether the vault may be
    /// opened in this run: see [`Workspace::keep_asking_vault_locking`].
    fn ask_vault_locking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault.is_none() {
            return;
        }
        let response = self.client.send(Request::VaultLocking {});
        cx.spawn_in(window, async move |this, cx| {
            let said = response.await;
            let _ = this.update(cx, |this, cx| {
                let Response::VaultLocking { locking } = said else {
                    return;
                };
                this.vault_locks_by_itself(&locking, cx);
                if let Some((page, _)) = &this.vault {
                    page.update(cx, |page, cx| page.set_locking(locking, cx));
                }
            });
        })
        .detach();
    }

    /// Asks every second for as long as this page is there and does not know
    /// how the vault stands or whether it may be opened. The clock runs from the moment the page
    /// is made and waits for nobody: not for an answer that never comes, and
    /// not for the profiles, whose answer brings the first question along
    /// (findings M6.1 and M6.2 of the review of the fixes of 25 December 2026:
    /// either left the page shut for good).
    fn keep_asking_vault_locking(&self, window: &mut Window, cx: &mut Context<Self>) {
        /// How long until it is asked again.
        const AGAIN: std::time::Duration = std::time::Duration::from_secs(1);
        let Some(asked_for) = self.vault.as_ref().map(|(page, _)| page.entity_id()) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(AGAIN).await;
            let unknown = this.update_in(cx, |this, window, cx| {
                let memory_unknown = match &this.vault {
                    Some((page, _)) if page.entity_id() == asked_for => {
                        page.read(cx).memory_unknown()
                    }
                    _ => return false,
                };
                if this.vault_state.is_none() {
                    // How the vault stands is asked with the profiles known
                    // so far, and how it locks itself with it.
                    this.show_profiles(this.profiles.clone(), window, cx);
                    return true;
                }
                if memory_unknown {
                    this.ask_vault_locking(window, cx);
                }
                memory_unknown
            });
            if !matches!(unknown, Ok(true)) {
                return;
            }
        })
        .detach();
    }

    /// Shows the page with the log in the place of the panes and asks its
    /// owner to read the log.
    fn show_audit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.known_hosts = None;
        self.past.page = None;
        self.settings = None;
        self.ai = None;
        self.vault = None;
        self.hooks = None;
        self.overview = None;
        self.record = None;
        self.ssh_shown = false;
        if self.audit.is_none() {
            let state = self.audit_state.clone();
            let now = self.audit_now;
            let page = cx.new(|cx| {
                let mut page = AuditPage::new(state, cx);
                if let Some(now) = now {
                    page.set_now(now, cx);
                }
                page
            });
            let events = cx.subscribe_in(
                &page,
                window,
                |this, _, event: &AuditPageEvent, window, cx| match event {
                    AuditPageEvent::Closed => this.close_settings(window, cx),
                    AuditPageEvent::RefreshRequested => cx.emit(WorkspaceEvent::AuditRequested),
                },
            );
            self.audit = Some((page, events));
        }
        self.audit_shown = true;
        self.tell_open_page(cx);
        self.drag = None;
        self.hovered = None;
        if let Some((page, _)) = &self.audit {
            page.focus_handle(cx).focus(window, cx);
        }
        // What the page shows may be old.
        cx.emit(WorkspaceEvent::AuditRequested);
        cx.notify();
    }

    /// Shows the page with the SSH profiles in the place of the panes and
    /// asks the core for them: the list is the core's.
    fn show_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.known_hosts = None;
        self.past.page = None;
        self.settings = None;
        self.ai = None;
        self.vault = None;
        self.hooks = None;
        self.overview = None;
        self.record = None;
        self.audit_shown = false;
        if self.ssh.is_none() {
            let page = cx.new(SshPage::new);
            let events = cx.subscribe_in(&page, window, Self::handle_ssh_event);
            self.ssh = Some((page, events));
            self.tell_bars(cx);
        }
        self.ssh_shown = true;
        self.tell_open_page(cx);
        self.drag = None;
        self.hovered = None;
        if let Some((page, _)) = &self.ssh {
            page.focus_handle(cx).focus(window, cx);
        }
        self.load_profiles(window, cx);
        // The SSH keys of Mimir, for the way of a login with one.
        self.load_ssh_keys(cx);
        cx.notify();
    }

    /// Asks the core for the profiles and hands them to the page "SSH" and
    /// to the sidebar. The owner calls this at the start; the workspace
    /// itself after every change to a profile.
    pub fn load_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let response = self.client.send(Request::ListProfiles {});
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match response {
                    Response::Profiles { profiles, damaged } => {
                        if damaged > 0 {
                            this.notice =
                                Some(t!("notice.profiles_damaged", count = damaged).into_owned());
                        }
                        this.profiles = profiles.clone();
                        // A shell that started before the profile was known
                        // takes its start now; one that was known keeps it.
                        this.note_shell_starts();
                        // The sidebar lists those that have no pane.
                        this.update_sidebar(cx);
                        // A switch for the hooks may have changed.
                        this.ask_host_hooks(cx);
                        this.show_profiles(profiles, window, cx);
                    }
                    Response::Error { message, .. } => {
                        this.notice = Some(t!("notice.failed", reason = message).into_owned());
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Hands the profiles to the page "SSH", with what the vault says is
    /// kept for them. A vault that cannot be asked keeps nothing as far as
    /// the page knows.
    fn show_profiles(
        &mut self,
        profiles: Vec<mimir_proto::ssh::SshProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let response = self.client.send(Request::Vault {});
        // How the vault locks itself, for the page that shows it: read
        // with the state, as the page is shown and after every change.
        self.ask_vault_locking(window, cx);
        // The ways into the vault come with its state, for the page that
        // shows them. Both are handed over together: the page offers
        // nothing for ways it has not been told of.
        let ways = self
            .vault
            .is_some()
            .then(|| self.client.send(Request::VaultWays {}));
        // How the vault stands as a whole (its format, what its index
        // found, which keys answered for a new key), for the same page.
        let health = self
            .vault
            .is_some()
            .then(|| self.client.send(Request::VaultHealth {}));
        // Whether a profile may keep its secrets in the system's keyring.
        let sources = self.client.send(Request::SecretSources {});
        // And what Mimir holds there, for the profiles that keep their
        // secrets in it. Only where a profile names the keyring: whoever
        // has no such profile never has the keyring asked by a list of
        // profiles (finding VK-M3). The settings page asks for itself.
        let names_keyring = profiles
            .iter()
            .any(|profile| profile.secret_source.as_deref() == Some("keyring"));
        let in_keyring = names_keyring.then(|| self.client.send(Request::KeyringEntries {}));
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let ways = match ways {
                Some(ways) => Some(ways.await),
                None => None,
            };
            let health = match health {
                Some(health) => match health.await {
                    Response::VaultHealth { health } => Some(*health),
                    _ => None,
                },
                None => None,
            };
            let keyring = matches!(
                sources.await,
                Response::SecretSources { sources } if sources.iter().any(|name| name == "keyring")
            );
            let in_keyring = match in_keyring {
                Some(in_keyring) => in_keyring.await,
                // Not asked: an answer that is no list changes nothing.
                None => Response::Done,
            };
            let _ = this.update(cx, |this, cx| {
                this.take_keyring_held(&in_keyring, cx);
                this.vault_ways = match ways {
                    Some(Response::VaultWays { name, ways }) => Some((name, ways)),
                    _ => None,
                };
                let (in_file, kept) = match response {
                    Response::Vault {
                        status,
                        kept,
                        shell_settings,
                    } => {
                        this.vault_shell_settings = shell_settings;
                        let was = this.vault_state.as_ref().map(|(status, _)| *status);
                        this.vault_state = Some((status, kept.clone()));
                        // Opened, locked, set up or ended: what the seals
                        // let through is read anew, and panes a seal kept
                        // back are released at once.
                        if was != Some(status) {
                            cx.emit(WorkspaceEvent::VaultChanged);
                        }
                        (status != VaultStatus::Unavailable, kept)
                    }
                    _ => {
                        this.vault_state = None;
                        (false, Vec::new())
                    }
                };
                if let Some((page, _)) = &this.vault {
                    let view = this.vault_view();
                    page.update(cx, |page, cx| {
                        page.set_view(view, cx);
                        if let Some(health) = health {
                            page.set_health(health, cx);
                        }
                    });
                }
                // Kept for a profile is what its own source holds: the
                // keyring for a profile that names it, the vault for the
                // others. (The page of the vault lists all the vault
                // holds, from `vault_state`.)
                let names_keyring = |id: &str| {
                    profiles.iter().any(|profile| {
                        profile.id == id && profile.secret_source.as_deref() == Some("keyring")
                    })
                };
                let kept = kept
                    .into_iter()
                    .filter(|secret| !names_keyring(&secret.profile))
                    .chain(kept_in_keyring(&in_keyring, &profiles))
                    .map(|secret| crate::ssh_page::KeptSecret {
                        id: secret.profile,
                        slot: secret.slot,
                    })
                    .collect();
                if let Some((page, _)) = &this.ssh {
                    page.update(cx, |page, cx| {
                        page.set_profiles(profiles, kept, cx);
                        // Secrets are in the sealed file, not in a keyring
                        // of the system: the page says where.
                        page.set_secrets_in_file(in_file, cx);
                        page.set_keyring(keyring, cx);
                    });
                }
                // With the profiles, what is forwarded for them now.
                this.ask_forwards(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn handle_ssh_event(
        &mut self,
        _page: &Entity<SshPage>,
        event: &SshPageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SshPageEvent::Closed => self.close_settings(window, cx),
            SshPageEvent::ImportRequested => self.import_profiles(window, cx),
            SshPageEvent::KnownHostsRequested => self.show_known_hosts(None, window, cx),
            // The page "Hooks" shows the core's plan; nothing is written
            // before the user says yes there.
            SshPageEvent::HooksSetUpRequested { id } => {
                self.show_hooks(window, cx);
                self.plan_host_hooks(id.clone(), mimir_proto::HostHooksChange::SetUp, cx);
            }
            SshPageEvent::ConnectRequested { id } => self.connect(id.clone(), window, cx),
            SshPageEvent::ForwardRequested(forward) => {
                self.add_forward_from_page(forward.clone(), cx)
            }
            SshPageEvent::EndForwardRequested {
                profile,
                local_port,
            } => self.remove_forward_from_page(profile.clone(), *local_port, cx),
            SshPageEvent::SaveRequested(request) => self.save_profile(request, window, cx),
            SshPageEvent::DeleteRequested { id } => {
                // Mimir's hooks on the host of the profile are not left
                // there without a word: first the plan of their removal
                // (`workspace/host_hooks/left.rs`).
                if self.leads_to_removal_before_delete(id, window, cx) {
                    return;
                }
                let response = self.client.send(Request::DeleteProfile { id: id.clone() });
                cx.spawn_in(window, async move |this, cx| {
                    let response = response.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Response::Error { code, message } = response {
                            let reason = crate::refusal::reason(code, &message);
                            this.notice = Some(t!("notice.failed", reason = reason).into_owned());
                        }
                        this.load_profiles(window, cx);
                    });
                })
                .detach();
            }
            SshPageEvent::KeysRequested => {
                let response = self.client.send(Request::ListKeys {});
                cx.spawn_in(window, async move |this, cx| {
                    let keys = match response.await {
                        Response::Keys { keys } => keys,
                        _ => Vec::new(),
                    };
                    let _ = this.update_in(cx, |this, _, cx| {
                        if let Some((page, _)) = &this.ssh {
                            page.update(cx, |page, cx| page.set_keys(keys, cx));
                        }
                    });
                })
                .detach();
            }
            // The SSH keys of Mimir: the user's own acts, no tool.
            SshPageEvent::MakeVaultKeyRequested { name } => self.make_vault_key(name.clone(), cx),
            SshPageEvent::MakeHardwareKeyRequested { name } => {
                self.make_hardware_key(name.clone(), true, true, window, cx)
            }
            SshPageEvent::DeleteKeyRequested { id } => self.delete_ssh_key(id.clone(), cx),
            SshPageEvent::KeyIntoPaneRequested { id } => self.key_into_pane_from_page(id, cx),
            SshPageEvent::TestRequested { id } => self.test_connection(id.clone(), window, cx),
            // Nothing is kept yet, so there is nothing to forget.
            SshPageEvent::ForgetSecretRequested { id, slot } => {
                let response = self.client.send(Request::ForgetSecret {
                    profile: id.clone(),
                    slot: *slot,
                });
                cx.spawn_in(window, async move |this, cx| {
                    let response = response.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Response::Error { message, .. } = response {
                            this.notice = Some(
                                t!("notice.secret_not_forgotten", reason = message).into_owned(),
                            );
                        }
                        this.load_profiles(window, cx);
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    /// Hands a profile to the core, which checks and stores it. A password
    /// or passphrase typed with it goes into the vault once the profile is
    /// saved, under the id the core gave it. If the vault does not take
    /// it, the user is told so instead of believing it was kept.
    ///
    /// A form that was opened with an older profile than the window knows by
    /// now is not sent: it would take back what was restricted since. The core
    /// compares what the form was opened with once more, with what is stored.
    fn save_profile(&mut self, request: &SaveRequest, window: &mut Window, cx: &mut Context<Self>) {
        if self.form_is_older(request, cx) {
            self.notice = Some(t!("notice.profile_changed_since").into_owned());
            if let Some(page) = self.ssh_page().cloned() {
                page.update(cx, |page, cx| page.save_refused(Vec::new(), cx));
            }
            cx.notify();
            return;
        }
        // What was typed, wrapped at once in the form that does not show
        // itself and is wiped when it is dropped.
        let own = request.secret.clone();
        let typed: Vec<(SecretSlot, SecretText)> = own
            .map(|secret| (SecretSlot::Login, secret))
            .into_iter()
            .chain(request.jump_secrets.iter().cloned())
            .collect();
        let profile = Box::new(request.profile.clone());
        let opened = self
            .ssh_page()
            .and_then(|page| page.read(cx).opened_profile().cloned());
        let response = self.client.send(match opened {
            Some(opened) => Request::SaveProfileForm {
                profile,
                opened: Box::new(opened),
            },
            None => Request::SaveProfile { profile },
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(page) = this.ssh_page().cloned() else {
                    return;
                };
                match response {
                    Response::ProfileSaved { profile } => {
                        page.update(cx, |page, cx| page.save_done(cx));
                        this.keep_secrets(profile.id.clone(), typed, window, cx);
                        this.load_profiles(window, cx);
                        // Hooks switched off while Mimir's entries stand on
                        // the host: said, with the way to their removal.
                        this.after_profile_saved(&profile, window, cx);
                    }
                    Response::ProfileRefused { problems } => {
                        page.update(cx, |page, cx| page.save_refused(problems, cx));
                    }
                    other => {
                        let reason = match other {
                            Response::Error { code, message } => {
                                crate::refusal::profile_not_saved(code, &message)
                            }
                            _ => String::new(),
                        };
                        this.notice =
                            Some(t!("notice.profile_not_saved", reason = reason).into_owned());
                        page.update(cx, |page, cx| page.save_refused(Vec::new(), cx));
                        // Perhaps another window changed it: opened again,
                        // the editor shows what it says now.
                        this.load_profiles(window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether the open editor began with something else than the window knows
    /// of this profile by now, in what its seal covers. Never for a profile
    /// that becomes a server: no AI reaches it then.
    fn form_is_older(&self, request: &SaveRequest, cx: &App) -> bool {
        use mimir_core::seal::{sealed_content, PROFILE_KIND};
        if request.profile.purpose == Some(mimir_proto::ssh::SshPurpose::Server) {
            return false;
        }
        let Some(page) = self.ssh_page() else {
            return false;
        };
        let Some(opened) = page.read(cx).opened_profile() else {
            return false;
        };
        let sealed = |profile: &mimir_proto::ssh::SshProfile| {
            let content = serde_json::to_value(profile).unwrap_or_default();
            sealed_content(PROFILE_KIND, &content)
        };
        opened.id == request.profile.id
            && self
                .profiles
                .iter()
                .find(|known| known.id == opened.id)
                .is_some_and(|known| sealed(known) != sealed(opened))
    }

    /// Puts what was typed for a profile into the vault. A vault that is
    /// not open takes nothing; the user is told, and how to get it kept.
    fn keep_secrets(
        &mut self,
        profile: String,
        typed: Vec<(SecretSlot, SecretText)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (slot, secret) in typed {
            let response = self.client.send(Request::StoreSecret {
                profile: profile.clone(),
                slot,
                secret,
            });
            cx.spawn_in(window, async move |this, cx| {
                let response = response.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    match response {
                        Response::Error {
                            code: ErrorCode::Locked,
                            ..
                        } => {
                            this.notice = Some(t!("notice.secret_vault_closed").into_owned());
                        }
                        Response::Error { message, .. } => {
                            this.notice =
                                Some(t!("notice.secret_not_kept", reason = message).into_owned());
                        }
                        // Kept: the list says so at the profile.
                        _ => this.load_profiles(window, cx),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Opens a pane with a shell on the host of a profile. What `ssh` asks
    /// on the way is asked in that pane.
    fn connect(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.connect_for(id, None, window, cx);
    }

    /// The same, for the user or for a client of the control interface:
    /// `asked` is the client's call, which is answered with the new pane or
    /// with why there is none.
    fn connect_for(
        &mut self,
        id: String,
        asked: Option<access::Answer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connect_answered(id, asked, None, window, cx);
    }

    /// The same, where `answered` is the user's answer in a pane to what it
    /// asked before its login (`unreached::LoginAnswer`): the new pane logs
    /// in that way.
    pub(super) fn connect_answered(
        &mut self,
        id: String,
        asked: Option<access::Answer>,
        answered: Option<(PaneId, unreached::LoginAnswer)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let refuse = |asked: Option<access::Answer>, code, words: &str| {
            if let Some(asked) = asked {
                let _ = asked.send(Err(mimir_core::access::Refusal {
                    code,
                    message: words.to_owned(),
                }));
            }
        };
        // Only a profile the core keeps, and one pane for one wish: a key
        // that is held down asks again before the core has answered.
        let Some(profile) = self.profiles.iter().find(|profile| profile.id == id) else {
            return refuse(
                asked,
                RefusalCode::Invalid,
                "There is no profile with this id.",
            );
        };
        if !self.connecting.insert(id.clone()) {
            return refuse(
                asked,
                RefusalCode::Busy,
                "A pane for this profile is on its way already.",
            );
        }
        let by_client = asked.is_some();
        // An earlier session the user wants resumed with this connect.
        let resume = self
            .past
            .wish_for_connect(answered.map(|(pane, _)| pane), by_client);
        let placement = asked
            .as_ref()
            .and_then(|_| self.beside_for_client())
            .map(|pane| (pane, Edge::Right));
        let label = profile.label();
        // Whether the profile asks for a session that outlives the
        // connection. If the host cannot keep one, the user is told.
        let wants_session = profile.tmux;
        // A server: its pane begins isolated, and no client opens one (the
        // gate refused already; this is the second layer).
        let server = profile.is_server();
        if server && by_client {
            self.connecting.remove(&id);
            return refuse(asked, RefusalCode::Barred, SERVER_PROFILE);
        }
        if server {
            self.server_on_its_way();
        }
        // The page "SSH" shows at the profile that a pane is on its way,
        // if it was ever opened. The sidebar leads here without it.
        let page = self.ssh_page().cloned();
        if let Some(page) = &page {
            page.update(cx, |page, cx| page.set_connecting(&id, true, cx));
        }
        let response = self.client.send(match answered {
            Some((pane, answer)) => answer.request(pane, false),
            // For a client the core opens the pane only with the profile
            // as it reaches clients when it reads it, from that one read.
            None => Request::OpenSshPane {
                profile: id.clone(),
                session: None,
                columns: FIRST_COLUMNS,
                rows: FIRST_ROWS,
                for_client: by_client,
                isolated: false,
            },
        });
        if by_client {
            self.client_pane_coming();
        }
        self.awaited += 1;
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.awaited = this.awaited.saturating_sub(1);
                this.connecting.remove(&id);
                if let Some(page) = &page {
                    page.update(cx, |page, cx| page.set_connecting(&id, false, cx));
                }
                if let Response::PaneOpened { pane } = &response {
                    this.pane_answered(*pane, server, cx);
                } else if by_client {
                    this.client_pane_failed();
                }
                if server {
                    this.server_arrived(cx);
                }
                match response {
                    Response::PaneOpened { pane } => {
                        this.place(pane, placement, cx);
                        if by_client {
                            // The user sees that a client did this, and
                            // where it leads.
                            this.note =
                                Some(t!("notice.ai_connected", profile = label).into_owned());
                        }
                        if let Some(asked) = asked {
                            let _ = asked.send(Ok(Carried::Opened { pane: pane.0 }));
                        }
                        this.pane_hosts.insert(pane, label);
                        this.note_pane_profile(pane, id.clone(), cx);
                        if let Some(resume) = resume {
                            this.type_resume(pane, resume, cx);
                        }
                        // A connect: how the hooks of the host stand now.
                        this.ask_host_hooks(cx);
                        // The host may have named the session before this
                        // answer came.
                        this.session_known(pane, cx);
                        let not_kept = this.not_kept.remove(&pane);
                        if !wants_session {
                            // Known from the profile, before the host
                            // says anything.
                            this.no_session.insert(pane);
                        }
                        if wants_session {
                            this.wants_session.insert(pane);
                            if not_kept {
                                this.say_not_kept(pane, cx);
                            }
                        }
                        // The pane may be there already, announced by the
                        // core's event before this answer was read. A
                        // client's pane is marked and closes no page; the
                        // keyboard stays the user's (`users_place`).
                        if by_client {
                            this.client_pane_opened(pane, cx);
                        } else if this.panes.contains_key(&pane) {
                            this.activate_later(pane, window, cx);
                        } else if !this.secret_page_open() {
                            this.ssh_shown = false;
                            this.known_hosts = None;
                            this.past.page = None;
                        }
                        this.update_sidebar(cx);
                    }
                    Response::Error { code, message } => {
                        if let Some(asked) = asked {
                            // The client hears that there is no pane; the
                            // gate makes one plain line of the reason.
                            let _ = asked.send(Err(mimir_core::access::Refusal {
                                code: RefusalCode::Busy,
                                message: message.clone(),
                            }));
                        }
                        let reason = crate::refusal::reason(code, &message);
                        this.notice = Some(t!("notice.open_failed", reason = reason).into_owned());
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a pane for every session on a host that an earlier run left,
    /// each in the session it had. The panes go where the layout of that
    /// run has them, so this is to be called before the first answer of
    /// the core is read. What `ssh` asks on the way is asked in the first
    /// pane of each host.
    ///
    /// A session whose profile is gone cannot be reached; the user is told
    /// how many there are.
    pub fn reopen_host_sessions(
        &mut self,
        left: Vec<mimir_proto::HostSession>,
        profiles: Vec<mimir_proto::ssh::SshProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profiles = profiles;
        // The sidebar lists the profiles from the start, also those for
        // which nothing comes back.
        self.update_sidebar(cx);
        let mut without_profile = 0;
        for session in left {
            let profile = self
                .profiles
                .iter()
                .find(|profile| profile.id == session.profile);
            match profile.map(|profile| profile.label()) {
                Some(label) => self.take_up(session, label, window, cx),
                None => without_profile += 1,
            }
        }
        if without_profile > 0 {
            self.notice =
                Some(t!("notice.sessions_without_profile", count = without_profile).into_owned());
            cx.notify();
        }
    }

    /// Asks the core for a pane in a session that an earlier run left.
    fn take_up(
        &mut self,
        session: mimir_proto::HostSession,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.take_up_for(session, label, None, window, cx);
    }

    /// The same, for the user or for a client of the control interface:
    /// `asked` is the client's call, which is answered with the new pane or
    /// with why there is none.
    fn take_up_for(
        &mut self,
        session: mimir_proto::HostSession,
        label: String,
        asked: Option<access::Answer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = session.session;
        let profile = session.profile.clone();
        let placement = asked
            .as_ref()
            .and_then(|_| self.beside_for_client())
            .map(|pane| (pane, Edge::Right));
        // A session of a server comes back isolated, whatever the last run
        // had.
        let server = self.is_server_profile(&profile);
        if server {
            self.server_on_its_way();
        }
        let response = self.client.send(Request::OpenSshPane {
            profile: session.profile,
            session: Some(name.clone()),
            columns: FIRST_COLUMNS,
            rows: FIRST_ROWS,
            // See `connect_answered`.
            for_client: asked.is_some(),
            // If the host has lost the session, its shell is made anew.
            isolated: self.remembered_isolated(&name),
        });
        let by_client = asked.is_some();
        if by_client {
            self.client_pane_coming();
        }
        self.awaited += 1;
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.awaited = this.awaited.saturating_sub(1);
                this.opening.remove(&name);
                match &response {
                    Response::PaneOpened { pane } => {
                        this.pane_answered(*pane, server, cx);
                        // Whose pane it is decides who gets the keyboard.
                        if by_client {
                            this.client_pane_opened(*pane, cx);
                        } else {
                            this.users_pane_opened(*pane, window, cx);
                        }
                    }
                    _ if by_client => this.client_pane_failed(),
                    _ => {}
                }
                if server {
                    this.server_arrived(cx);
                }
                match response {
                    Response::PaneOpened { pane } => {
                        this.place(pane, placement, cx);
                        // A pane that was isolated in the last run, or
                        // whose session's pane was isolated when it went,
                        // is isolated from the moment it is known, before
                        // anybody can ask for it.
                        let isolated_here = this.isolated_without_pane.remove(&name);
                        let was_isolated = isolated_here
                            || this
                                .saved
                                .as_ref()
                                .is_some_and(|saved| saved.isolated.contains(&name));
                        if asked.is_some() {
                            // The user sees that a client did this.
                            this.note = Some(
                                t!("notice.ai_opened_session", session = name, host = label)
                                    .into_owned(),
                            );
                        }
                        this.pane_hosts.insert(pane, label);
                        this.note_pane_profile(pane, profile, cx);
                        // A connect: how the hooks of the host stand now.
                        this.ask_host_hooks(cx);
                        this.wants_session.insert(pane);
                        this.taken_up.insert(pane);
                        this.session_shown(pane, &name, cx);
                        this.sessions.insert(pane, name);
                        if was_isolated {
                            this.set_isolated(pane, true, cx);
                        }
                        this.session_known(pane, cx);
                        // After the isolation is set: the gate does not
                        // pass on the number of a pane that is isolated.
                        if let Some(asked) = asked {
                            let _ = asked.send(Ok(Carried::Opened { pane: pane.0 }));
                        }
                        this.update_sidebar(cx);
                    }
                    Response::Error { message, .. } => {
                        if let Some(asked) = asked {
                            let _ = asked.send(Err(Refusal {
                                code: RefusalCode::Busy,
                                message: message.clone(),
                            }));
                        }
                        this.notice = Some(t!("notice.open_failed", reason = message).into_owned());
                    }
                    _ => {}
                }
                this.arrange_as_saved(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether Enter in this pane asks for the way back to its session:
    /// the pane has ended and stays, and Mimir knows the name of its
    /// session. A pane whose first connection failed has none.
    fn can_come_back(&self, pane: PaneId) -> bool {
        self.ended.contains_key(&pane)
            && self.sessions.contains_key(&pane)
            && !self.coming_back.contains(&pane)
            // A pane on a host needs its profile for the way.
            && (!self.pane_hosts.contains_key(&pane) || self.pane_profiles.contains_key(&pane))
    }

    /// Takes the session of an ended pane up again: a new pane enters the
    /// session and gets the place of the old one, which is closed.
    /// Closing it ends no session; it has no way to one.
    fn come_back(&mut self, lost: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.sessions.get(&lost).cloned() else {
            return;
        };
        let host = self
            .pane_profiles
            .get(&lost)
            .cloned()
            .zip(self.pane_hosts.get(&lost).cloned());
        // Where the session is gone by now its shell is made anew: that of
        // an isolated pane keeps its history in no file.
        let isolated = self.isolated.contains(&lost);
        let request = match &host {
            Some((profile, _)) => Request::OpenSshPane {
                profile: profile.clone(),
                session: Some(name.clone()),
                columns: FIRST_COLUMNS,
                rows: FIRST_ROWS,
                for_client: false,
                isolated,
            },
            // A session on this machine.
            None if isolated => Request::ReopenPane {
                session: name.clone(),
                directory: self.directories.get(&name).cloned(),
                columns: FIRST_COLUMNS,
                rows: FIRST_ROWS,
                isolated,
            },
            None => Request::OpenPane {
                command: None,
                directory: None,
                session: Some(name.clone()),
                columns: FIRST_COLUMNS,
                rows: FIRST_ROWS,
            },
        };
        self.coming_back.insert(lost);
        let server = host
            .as_ref()
            .is_some_and(|(profile, _)| self.is_server_profile(profile));
        if server {
            self.server_on_its_way();
        }
        let response = self.client.send(request);
        self.awaited += 1;
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.awaited = this.awaited.saturating_sub(1);
                this.coming_back.remove(&lost);
                // The same answer in the words of the other request.
                let response = match response {
                    Response::PaneReopened { pane, anew, .. } => {
                        if anew {
                            this.no_history_file.insert(pane);
                        }
                        Response::PaneOpened { pane }
                    }
                    other => other,
                };
                if let Response::PaneOpened { pane } = &response {
                    this.pane_answered(*pane, server, cx);
                }
                if server {
                    this.server_arrived(cx);
                }
                match response {
                    Response::PaneOpened { pane } => {
                        // What held for the old pane holds for the one in
                        // its place from this moment on, before anybody
                        // can ask for it.
                        if let Some(entry) = this.held_panes.get(&lost).cloned() {
                            this.held_panes.insert(pane, entry.clone());
                            cx.emit(WorkspaceEvent::Held { pane, entry });
                        }
                        if this.isolated.contains(&lost) {
                            this.set_isolated(pane, true, cx);
                        }
                        if let Some((profile, label)) = host {
                            this.pane_hosts.insert(pane, label);
                            this.note_pane_profile(pane, profile, cx);
                            this.wants_session.insert(pane);
                            // A connect: how the hooks of the host stand.
                            this.ask_host_hooks(cx);
                        }
                        // The session has one pane: the new one. Its name
                        // goes along.
                        this.sessions.remove(&lost);
                        this.sessions.insert(pane, name);
                        if let Some(name) = this.names.get(&lost).cloned() {
                            this.names.insert(pane, name);
                        }
                        this.session_known(pane, cx);
                        this.place(pane, Some((lost, Edge::Right)), cx);
                        // The user asked for the session back: the pane
                        // that had lost it goes by their word.
                        this.close_for_user(lost, cx);
                        this.update_sidebar(cx);
                    }
                    Response::NoBox { why, link } => this.say_no_box(why, link.as_deref()),
                    Response::Error { message, .. } => {
                        this.notice = Some(t!("notice.open_failed", reason = message).into_owned());
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the core to take over the SSH profiles and the known hosts of
    /// the old Mimir, says what came of both and shows the list as it is
    /// afterwards.
    fn import_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let response = self.client.send(Request::ImportGoProfiles {});
        let hosts = self.client.send(Request::ImportGoKnownHosts {});
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let hosts = hosts.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let locale = rust_i18n::locale();
                let (said, failed) = import_outcome(&response, &hosts, &locale);
                if let Some(said) = said {
                    if failed {
                        this.notice = Some(said);
                    } else {
                        this.note = Some(said);
                    }
                }
                this.load_profiles(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the core to copy the SSH profiles of the user's own Mimir into
    /// this instance, and says what came of it.
    fn copy_production_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let response = self.client.send(Request::CopyProductionProfiles {});
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match response {
                    Response::ProfilesImported {
                        added,
                        known,
                        skipped,
                        to_adjust,
                        left_behind,
                    } => {
                        let counts = crate::copied_profiles::Counts {
                            added,
                            known,
                            skipped,
                        };
                        let words = crate::copied_profiles::said(counts, &to_adjust, &left_behind);
                        this.note = Some(words);
                        // A copy that could not be taken over as it is
                        // goes into the form, with what is wrong with it:
                        // the user adjusts and saves it there.
                        if let Some(first) = to_adjust.into_iter().next() {
                            this.show_ssh(window, cx);
                            if let Some(page) = this.ssh_page().cloned() {
                                page.update(cx, |page, cx| {
                                    page.adjust_copy(*first.profile, first.problems, window, cx);
                                });
                            }
                        }
                    }
                    Response::Error { message, .. } => {
                        let words = t!("notice.profiles_not_copied", reason = message);
                        this.notice = Some(words.into_owned());
                    }
                    _ => {}
                }
                this.load_profiles(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Tells the user that the host of this pane keeps no session for it,
    /// although its profile asks for one: nobody is to rely on a program
    /// that ends with the connection.
    fn say_not_kept(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let host = self.pane_hosts.get(&pane).cloned().unwrap_or_default();
        self.notice = Some(t!("notice.ssh_without_tmux", host = host).into_owned());
        // What can be done about it: the core says whether and how tmux
        // can be installed there.
        self.ask_tmux_offer(pane, cx);
    }

    /// Takes a pane out of the arrangement. Its program runs on and its
    /// view keeps taking what the program writes; the sidebar still lists
    /// it.
    fn minimize(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tree.contains(pane) {
            return;
        }
        // The middle of the pane as it is shown now: whoever gets that
        // place gets the keyboard.
        let middle = self
            .pane_rect(pane)
            .map(|rect| (rect.x + rect.width / 2., rect.y + rect.height / 2.));
        let beside = self.put_away(pane);
        if self.active == Some(pane) {
            self.active = None;
            let heir = self
                .room
                .zip(middle)
                .and_then(|(room, (x, y))| self.tree.pane_at(to_rect(room), GAP, x, y))
                .map(|(heir, _)| heir)
                .or_else(|| beside.map(|(neighbour, _)| neighbour))
                .or_else(|| self.tree.panes().first().copied());
            match heir {
                Some(heir) => self.activate(heir, window, cx),
                // Nothing is shown: the keys of the workspace still have to
                // work, so that a pane can be brought back.
                None => self.focus_handle.focus(window, cx),
            }
        }
        self.update_sidebar(cx);
        cx.notify();
    }

    /// Takes a pane out of the tree and notes where it stood. Returns the
    /// pane it stood beside and on which side of that one.
    fn put_away(&mut self, pane: PaneId) -> Option<(PaneId, Edge)> {
        let beside = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom]
            .into_iter()
            .find_map(|edge| Some((self.tree.neighbour(pane, edge)?, opposite(edge))));
        if self.zoomed == Some(pane) {
            self.zoomed = None;
        }
        let before = self.tree.clone();
        self.tree.remove(pane);
        self.minimized.push(Minimized {
            pane,
            before,
            after: self.tree.clone(),
            beside,
        });
        self.drag = None;
        beside
    }

    /// The tree with every minimised pane back where it comes back to.
    fn tree_with_minimized(&self) -> SplitTree<PaneId> {
        let mut tree = self.tree.clone();
        for entry in self.minimized.iter().rev() {
            if tree == entry.after {
                tree = entry.before.clone();
                continue;
            }
            let beside = entry
                .beside
                .filter(|(neighbour, _)| tree.contains(*neighbour))
                .or_else(|| tree.panes().last().map(|last| (*last, Edge::Right)));
            match beside {
                Some((neighbour, edge)) => tree.insert(entry.pane, Some(neighbour), edge),
                None => tree.insert(entry.pane, None, Edge::Right),
            };
        }
        tree
    }

    /// The arrangement as it is kept between runs: the panes by their
    /// sessions, the minimised ones where they come back to. A pane without
    /// a session is not in it; it cannot come back.
    pub fn layout_snapshot(&self, cx: &App) -> Layout {
        // Until the layout of the last run is in place, that one is the
        // arrangement to keep.
        if let Some(saved) = &self.saved {
            return saved.clone();
        }
        let tree = self.tree_with_minimized();
        let tree = tree
            .root()
            .and_then(|root| root.filter_map(&mut |pane| self.sessions.get(pane).cloned()));
        Layout {
            version: layout::VERSION,
            tree,
            minimized: self
                .minimized
                .iter()
                .filter_map(|entry| self.sessions.get(&entry.pane).cloned())
                .collect(),
            isolated: {
                let mut isolated: Vec<String> = self
                    .isolated_panes()
                    .iter()
                    .filter_map(|pane| self.sessions.get(pane).cloned())
                    .collect();
                // And the sessions whose pane went while it was isolated.
                let mut without_pane: Vec<&String> = self.isolated_without_pane.iter().collect();
                without_pane.sort();
                for session in without_pane {
                    if !isolated.contains(session) {
                        isolated.push(session.clone());
                    }
                }
                isolated
            },
            // The width the user made, or the one at first, which follows
            // the text size.
            sidebar_width: self.sidebar.read(cx).kept_width(),
            sidebar_shown: self.sidebar_shown,
            // Where the shells of the sessions of this machine that panes
            // show work, as far as the core told it.
            directories: self
                .directories
                .iter()
                .filter(|(session, _)| {
                    self.sessions.iter().any(|(pane, shown)| {
                        shown == *session && !self.pane_profiles.contains_key(pane)
                    })
                })
                .map(|(session, directory)| (session.clone(), directory.clone()))
                .collect(),
        }
    }

    /// Takes the layout the last run left. The sidebar is as it was at
    /// once; the panes are put where they stood as soon as every session
    /// has its pane.
    pub fn restore_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.sidebar_shown = layout.sidebar_shown;
        // The tabs of the strip follow: every pane has one while the
        // sidebar is away.
        self.tabs_follow_the_sidebar(cx);
        // Until the core says where the shells work, they work where they
        // did.
        self.directories = layout.directories.clone();
        let width = layout.sidebar_width.max(theme::SIDEBAR_MIN_WIDTH);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.restore_width(width, cx));
        self.saved = Some(layout);
        cx.notify();
    }

    /// Puts the panes where the layout of the last run has their sessions,
    /// once all of them are there. Sessions that have ended since are left
    /// out, and panes the layout does not know stand at the end.
    fn arrange_as_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saved.is_none() || self.awaited > 0 {
            return;
        }
        // The core announces a pane on another path than it answers.
        if self
            .sessions
            .keys()
            .any(|pane| !self.panes.contains_key(pane))
        {
            return;
        }
        let Some(saved) = self.saved.take() else {
            return;
        };
        let by_session: HashMap<String, PaneId> = self
            .sessions
            .iter()
            .map(|(pane, name)| (name.clone(), *pane))
            .collect();
        let root = saved
            .tree
            .as_ref()
            .and_then(|tree| tree.filter_map(&mut |name: &String| by_session.get(name).copied()));
        // A layout that no tree could have was damaged or made by hand: the
        // panes stay as they came.
        let Some(mut tree) = SplitTree::from_root(root) else {
            return;
        };
        let mut rest: Vec<PaneId> = self
            .panes
            .keys()
            .copied()
            .filter(|pane| !tree.contains(*pane))
            .collect();
        rest.sort_unstable();
        for pane in rest {
            let last = tree.panes().last().copied();
            tree.insert(pane, last, Edge::Right);
        }
        self.tree = tree;
        self.minimized.clear();
        self.zoomed = None;
        self.drag = None;
        for name in &saved.minimized {
            if let Some(pane) = by_session.get(name).copied() {
                if self.tree.contains(pane) {
                    self.put_away(pane);
                }
            }
        }
        let shown = self
            .active
            .filter(|active| self.tree.contains(*active))
            .or_else(|| self.tree.panes().first().copied());
        // This runs when the last awaited pane has come, also in the
        // answer to a client's call: it closes no page and takes no
        // keyboard from one (`users_place`).
        match shown {
            Some(pane) if self.page_open() => self.active = Some(pane),
            Some(pane) => self.activate(pane, window, cx),
            None if self.page_open() => self.active = None,
            None => {
                self.active = None;
                self.focus_handle.focus(window, cx);
            }
        }
        self.update_sidebar(cx);
        cx.notify();
    }

    /// Brings a minimised pane back: exactly where it was if the
    /// arrangement is as it was left, otherwise beside the pane it stood
    /// beside, otherwise beside the active pane.
    fn restore(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.minimized.iter().position(|entry| entry.pane == pane) else {
            return;
        };
        let entry = self.minimized.remove(index);
        if !self.panes.contains_key(&pane) {
            return;
        }
        if self.tree == entry.after {
            self.tree = entry.before;
        } else {
            let beside = entry
                .beside
                .filter(|(neighbour, _)| self.tree.contains(*neighbour))
                .or_else(|| {
                    let active = self.active.filter(|active| self.tree.contains(*active));
                    active
                        .or_else(|| self.tree.panes().last().copied())
                        .map(|neighbour| (neighbour, Edge::Right))
                });
            match beside {
                Some((neighbour, edge)) => self.tree.insert(pane, Some(neighbour), edge),
                None => self.tree.insert(pane, None, Edge::Right),
            };
        }
        self.drag = None;
        self.activate(pane, window, cx);
    }

    fn minimize_active(&mut self, _: &MinimizePane, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.active {
            self.minimize(pane, window, cx);
        }
    }

    fn restore_last(&mut self, _: &RestorePane, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.minimized.last().map(|entry| entry.pane) {
            self.restore(pane, window, cx);
        }
    }

    /// Gives the active pane the room of all panes, or takes it back.
    fn zoom_active(&mut self, _: &ZoomPane, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.active {
            self.toggle_zoom(pane, window, cx);
        }
    }

    /// The panes in the order the sidebar lists them: those in folders
    /// first, folder by folder, then the others by host, and on each host
    /// by their Git directory ([`Workspace::by_directory`]); in each group
    /// as they were opened, minimised ones included. The digits and the
    /// desktop notices follow it; no client is told it.
    fn panes_in_order(&self) -> Vec<PaneId> {
        let (folders, hosts) = self.panes_by_folder_and_host();
        let in_folders = folders.into_iter().flat_map(|(_, panes)| panes);
        let on_hosts = hosts.into_iter().flat_map(|(_, panes)| {
            self.by_directory(panes)
                .into_iter()
                .flat_map(|(_, panes)| panes)
        });
        in_folders.chain(on_hosts).collect()
    }

    /// The panes as the sidebar shows them: each folder with its panes, in
    /// the order of the folders, and the panes in no folder by host as
    /// [`Workspace::panes_by_host`] has them.
    fn panes_by_folder_and_host(&self) -> (FolderPanes, HostPanes) {
        let mut folders: Vec<(Folder, Vec<PaneId>)> = self
            .folders
            .iter()
            .map(|folder| (folder.clone(), Vec::new()))
            .collect();
        let mut in_folder = HashSet::new();
        let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
        panes.sort_unstable();
        for pane in panes {
            let Some(folder) = self.pane_folder.get(&pane) else {
                continue;
            };
            if let Some((_, panes)) = folders.iter_mut().find(|(known, _)| known.id == *folder) {
                panes.push(pane);
                in_folder.insert(pane);
            }
        }
        let mut hosts: HostPanes = self
            .panes_by_host()
            .into_iter()
            .enumerate()
            .filter_map(|(place, (host, panes))| {
                let panes: Vec<PaneId> = panes
                    .into_iter()
                    .filter(|pane| !in_folder.contains(pane))
                    .collect();
                // This machine is always listed; another host only while it
                // has a pane outside the folders or a session without one.
                let listed = place == 0
                    || !panes.is_empty()
                    || !self.sessions_without_pane(&host).is_empty();
                listed.then_some((host, panes))
            })
            .collect();
        // A host whose last pane has gone stands after those with panes,
        // for as long as its connection stands and it has sessions
        // without a pane.
        for profile in self.hosts_without_pane() {
            let host = self.host_label(&profile);
            let known = hosts.iter().any(|(name, _)| *name == host);
            if !known && !self.sessions_without_pane(&host).is_empty() {
                hosts.push((host, Vec::new()));
            }
        }
        (folders, hosts)
    }

    /// The row of a pane in the sidebar, with its digit and its tags. A
    /// pane in a folder carries its host.
    fn agent_row(
        &self,
        pane: PaneId,
        index: usize,
        label: String,
        in_folder: bool,
        now: std::time::Instant,
    ) -> AgentRow {
        let (agent, state, tool) = self.agent_in_sidebar(pane, now);
        AgentRow {
            pane,
            label,
            agent,
            state,
            tool,
            minimized: self.is_minimized(pane),
            // The first nine can be reached with Ctrl+Shift+digit.
            digit: u8::try_from(index).ok().filter(|digit| *digit <= 9),
            host: in_folder.then(|| {
                self.pane_hosts
                    .get(&pane)
                    .cloned()
                    .unwrap_or_else(|| self.host.clone())
            }),
            // What an AI may do here unasked comes first, then "Server" for a
            // pane of a server and the tags of the agent with what the
            // checking hook decided ("Hooks prüfen (PreToolUse)").
            tags: self
                .unasked_tag(pane)
                .into_iter()
                .chain(self.pane_tags(pane, None))
                .collect(),
            manager: self.manager_of(pane),
        }
    }

    /// The tags of a pane in the header and the sidebar, in their order:
    /// "Server" first for a pane of a server, then "isolated" for an
    /// isolated pane (neither ever gives way), then the highest level of the
    /// pane where it is lower than the switches of the levels, then that sets
    /// of approvals are on, then that it runs in a box, then those of its agent with what the checking hook decided, tmux and the host
    /// where one is given. The mark of simple commands that run unasked and the load
    /// are added where they stand.
    fn pane_tags(&self, pane: PaneId, host: Option<&str>) -> Vec<tags::Tag> {
        let server = self.is_server_pane(pane).then(tags::server_tag);
        let isolated = self
            .isolated
            .contains(&pane)
            .then(tags::isolated_tag)
            .or_else(|| self.isolated_elsewhere_tag(pane));
        // Kept back by a seal: a mark of its own, never the user's isolation.
        let withheld = self.withheld_mark(pane);
        // Where no AI comes at all, a level says nothing.
        let reached = server.is_none() && isolated.is_none() && withheld.is_none();
        let level = self
            .ai_state
            .lower_level(pane.0)
            .filter(|_| reached)
            .and_then(tags::level_tag);
        // The gate names no pane here that a client does not reach. Below
        // level 4 no command runs, so a set says nothing either.
        let runs = self
            .ai_state
            .pane_levels
            .get(&pane.0)
            .is_none_or(|highest| *highest == mimir_proto::control::Level::Run);
        let sets = self
            .ai_state
            .pane_sets
            .get(&pane.0)
            .filter(|_| reached && runs)
            .and_then(|sets| tags::sets_tag(sets.on.len()));
        // The pane an AI client points at says so before everything else.
        self.pointed_tag(pane)
            .into_iter()
            .chain(server)
            .chain(isolated)
            .chain(withheld)
            .chain(level)
            .chain(sets)
            .chain(self.boxed.contains(&pane).then(tags::box_tag))
            .chain(tags::with_check_tag(
                tags::agent_tags(self.agents.get(&pane), self.can_detach(pane), host),
                self.host_hooks.pane_checks.get(&pane),
            ))
            .collect()
    }

    /// What the sidebar calls each pane, told apart where two in the same
    /// group (a folder, or a Git directory under its host) would look
    /// alike (see `distinct`). Rows of different groups are told apart by
    /// the headings of their groups.
    fn sidebar_labels(&self, groups: &[&[PaneId]]) -> HashMap<PaneId, String> {
        let mut all: Vec<PaneId> = Vec::new();
        let mut group: Vec<usize> = Vec::new();
        for (place, panes) in groups.iter().enumerate() {
            all.extend(panes.iter().copied());
            group.extend(std::iter::repeat_n(place, panes.len()));
        }
        let facts: Vec<Facts> = all
            .iter()
            .map(|pane| self.facts(*pane, self.sidebar_label(*pane).unwrap_or_default()))
            .collect();
        all.into_iter()
            .zip(distinct::distinct_labels_in_groups(&facts, &group))
            .collect()
    }

    /// The panes as the sidebar lists them: those of this machine first,
    /// then those of each host in the order the hosts came, each group in
    /// the order its panes were opened. A machine without a pane is not
    /// in the list, except this one.
    fn panes_by_host(&self) -> Vec<(String, Vec<PaneId>)> {
        let mut panes: Vec<PaneId> = self.panes.keys().copied().collect();
        panes.sort_unstable();
        let mut groups: Vec<(String, Vec<PaneId>)> = vec![(self.host.clone(), Vec::new())];
        let mut hosts: Vec<(String, Vec<PaneId>)> = Vec::new();
        for pane in panes {
            match self.pane_hosts.get(&pane) {
                None => groups[0].1.push(pane),
                Some(host) => match hosts.iter_mut().find(|(name, _)| name == host) {
                    Some((_, panes)) => panes.push(pane),
                    None => hosts.push((host.clone(), vec![pane])),
                },
            }
        }
        groups.extend(hosts);
        groups
    }

    /// Gives the keyboard to the pane with this digit in the sidebar, and
    /// brings it back first if it is minimised.
    fn go_to_digit(&mut self, digit: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = digit
            .checked_sub(1)
            .and_then(|index| self.panes_in_order().get(index).copied())
        else {
            return;
        };
        if self.is_minimized(pane) {
            self.restore(pane, window, cx);
        } else {
            self.activate(pane, window, cx);
        }
    }

    /// Tells the sidebar which panes there are, by folder, by host and by
    /// Git directory, each group in the order its panes were opened; which
    /// one has the keyboard; and which agent runs in each and what it
    /// does, as far as the core said.
    fn update_sidebar(&mut self, cx: &mut Context<Self>) {
        // What the sidebar is told follows what the core said of the panes;
        // so does whether each pane can be detached.
        let panes: Vec<PaneId> = self.panes.keys().copied().collect();
        for pane in panes {
            self.tell_detachable(pane, cx);
        }
        self.tell_closed(cx);
        let mut index = 0;
        let now = cx.background_executor().now();
        let (in_folders, by_host) = self.panes_by_folder_and_host();
        let by_host: Vec<HostGroups> = by_host
            .into_iter()
            .map(|(host, panes)| (host, self.by_directory(panes)))
            .collect();
        // A row is told apart from the rows of its own group: a folder, or
        // a Git directory under its host.
        let groups: Vec<&[PaneId]> = in_folders
            .iter()
            .map(|(_, panes)| panes.as_slice())
            .chain(
                by_host
                    .iter()
                    .flat_map(|(_, directories)| directories.iter())
                    .map(|(_, panes)| panes.as_slice()),
            )
            .collect();
        let mut labels = self.sidebar_labels(&groups);
        self.shown_labels = labels.clone();
        let folders = in_folders
            .into_iter()
            .map(|(folder, panes)| {
                let rows = panes
                    .into_iter()
                    .map(|pane| {
                        index += 1;
                        let label = labels.remove(&pane).unwrap_or_default();
                        self.agent_row(pane, index, label, true, now)
                    })
                    .collect();
                FolderGroup {
                    id: folder.id,
                    name: folder.name,
                    rows,
                }
            })
            .collect();
        let hosts = by_host
            .into_iter()
            .enumerate()
            .map(|(place, (host, directories))| {
                let directories = directories
                    .into_iter()
                    .map(|(path, panes)| {
                        let rows = panes
                            .into_iter()
                            .map(|pane| {
                                index += 1;
                                let label = labels.remove(&pane).unwrap_or_default();
                                self.agent_row(pane, index, label, false, now)
                            })
                            .collect();
                        DirectoryGroup { path, rows }
                    })
                    .collect();
                // This machine comes first.
                let without_pane = if place == 0 {
                    self.local_sessions_without_pane()
                } else {
                    self.sessions_without_pane(&host)
                };
                HostGroup {
                    host,
                    directories,
                    without_pane,
                }
            })
            .collect();
        // The profiles nothing of which is open: one step from here to a
        // pane on their host. A profile with a pane stands with the hosts.
        let profiles = self
            .profiles
            .iter()
            .filter(|profile| {
                !self
                    .pane_profiles
                    .iter()
                    .any(|(pane, id)| *id == profile.id && self.panes.contains_key(pane))
            })
            .map(|profile| ProfileRow {
                id: profile.id.clone(),
                label: profile.label(),
                server: profile.is_server(),
            })
            .collect();
        let overview = Overview {
            hosts,
            profiles,
            folders,
        };
        // The strip at the top of the window shows the same rows: a tab for
        // each one with an agent (`titlebar`).
        self.tell_tabs(&overview, cx);
        let active = self.active;
        self.sidebar.update(cx, |sidebar, cx| {
            sidebar.set_overview(overview, cx);
            sidebar.set_active(active, cx);
        });
        // A pane that got the keyboard has taken the place of a page.
        self.tell_open_page(cx);
        // The overview shows the same panes.
        self.update_overview(cx);
        // So does the page "AI", with what an AI may do in each.
        self.tell_pane_rows(cx);
        // The hosts the panes are on, with their hooks.
        self.tell_host_hooks(cx);
        // What runs in the sessions without a pane, and since when.
        self.tell_session_about(cx);
    }

    fn handle_sidebar_event(
        &mut self,
        _sidebar: &Entity<Sidebar>,
        event: &SidebarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SidebarEvent::PaneChosen(pane) if self.is_minimized(*pane) => {
                self.restore(*pane, window, cx)
            }
            SidebarEvent::PaneChosen(pane) => self.activate(*pane, window, cx),
            SidebarEvent::InboxRequested => self.show_inbox(window, cx),
            SidebarEvent::OverviewRequested => self.show_overview_again(window, cx),
            SidebarEvent::SessionsRequested => self.show_sessions(window, cx),
            SidebarEvent::SettingsRequested => self.show_settings(window, cx),
            SidebarEvent::AiRequested => self.show_ai(window, cx),
            SidebarEvent::HooksRequested => self.show_hooks(window, cx),
            SidebarEvent::SshRequested => self.show_ssh(window, cx),
            SidebarEvent::AuditRequested => self.show_audit(window, cx),
            SidebarEvent::VaultRequested => self.show_vault(window, cx),
            // A session on this machine has no profile.
            SidebarEvent::SessionOpenRequested { profile, session } if profile.is_empty() => {
                self.open_local_session(session.clone(), window, cx);
            }
            SidebarEvent::SessionOpenRequested { profile, session } => {
                self.open_session(profile.clone(), session.clone(), window, cx);
            }
            SidebarEvent::SessionEndRequested { profile, session } if profile.is_empty() => {
                self.end_local_session(session.clone(), window, cx);
            }
            SidebarEvent::SessionEndRequested { profile, session } => {
                self.end_session(profile.clone(), session.clone(), window, cx);
            }
            SidebarEvent::ConnectRequested { profile } => {
                self.connect(profile.clone(), window, cx);
            }
            SidebarEvent::FolderCreateRequested { name, pane } => {
                self.create_folder(name, *pane, cx);
            }
            SidebarEvent::FolderRenameRequested { folder, name } => {
                self.rename_folder(folder, name, cx);
            }
            SidebarEvent::FolderMoveRequested { folder, up } => {
                self.move_folder(folder, *up, cx);
            }
            SidebarEvent::FolderRemoveRequested { folder } => {
                self.remove_folder(folder, cx);
            }
            SidebarEvent::PaneFolderRequested { pane, folder } => {
                self.put_in_folder(*pane, folder.clone(), cx);
            }
            SidebarEvent::FolderPlaceRequested { folder, place } => {
                self.place_folder(folder, *place, cx);
            }
        }
    }

    /// The sessions on the host of this name that no pane shows: what the
    /// core found there for the profiles of the host's panes, without the
    /// sessions that have a pane or are getting one.
    fn sessions_without_pane(&self, host: &str) -> Vec<SessionRow> {
        // The profiles whose host is called so: by their panes, or by what
        // the user calls the profile where none is left.
        let mut profiles: Vec<&String> = self
            .host_sessions
            .keys()
            .filter(|profile| self.host_label(profile) == host)
            .collect();
        profiles.sort_unstable();
        profiles.dedup();
        let mut rows: Vec<SessionRow> = profiles
            .into_iter()
            .flat_map(|profile| {
                let found = self.host_sessions.get(profile).into_iter().flatten();
                found.map(move |session| SessionRow {
                    profile: profile.clone(),
                    session: session.clone(),
                })
            })
            .filter(|row| {
                !self.opening.contains(&row.session)
                    && !self.sessions.values().any(|shown| *shown == row.session)
            })
            .collect();
        rows.sort_by(|a, b| a.session.cmp(&b.session));
        rows
    }

    /// The sessions on this machine that no pane shows: what the core
    /// found on Mimir's own tmux server, without the sessions that have a
    /// pane or are getting one. They have no profile.
    fn local_sessions_without_pane(&self) -> Vec<SessionRow> {
        let mut rows: Vec<SessionRow> = self
            .local_sessions
            .iter()
            .filter(|session| {
                session_number(session).is_some()
                    && !self.opening.contains(*session)
                    && !self.sessions.values().any(|shown| shown == *session)
            })
            .map(|session| SessionRow {
                profile: String::new(),
                session: session.clone(),
            })
            .collect();
        // In the order they were made: by their numbers.
        rows.sort_by_key(|row| session_number(&row.session));
        rows
    }

    /// Asks the core which sessions on Mimir's own tmux server of this
    /// machine have no pane. Asked when the window starts and when a
    /// session of this machine may have lost or got its pane, never in a
    /// rhythm. An answer that is none lists nothing.
    fn look_at_this_machine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sessions_are_anothers {
            return;
        }
        // Described for the sidebar: what runs in each session and since
        // when. Clients are told names only, from `ListSessionsWithoutPane`.
        let response = self.client.send(Request::DescribeSessionsWithoutPane {});
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                let described = match response {
                    Response::SessionsOnHostDescribed { sessions, .. } => sessions,
                    _ => Vec::new(),
                };
                let sessions = described.iter().map(|one| one.session.clone()).collect();
                let seen = cx.background_executor().now();
                this.local_details = Some(hosts_without_pane::Described {
                    sessions: described,
                    seen,
                });
                this.local_sessions_heard(sessions, cx);
                this.watch_hosts_without_pane(cx);
            });
        })
        .detach();
    }

    /// Takes what the core said of the sessions on this machine that have
    /// no pane: only names of Mimir's making.
    fn local_sessions_heard(&mut self, sessions: Vec<String>, cx: &mut Context<Self>) {
        self.local_sessions = sessions
            .into_iter()
            .filter(|name| session_number(name).is_some())
            .collect();
        // A new pane never gets the name of a session that runs.
        let last = self
            .local_sessions
            .iter()
            .filter_map(|name| session_number(name))
            .max();
        if let Some(last) = last {
            self.next_session = self.next_session.max(last.saturating_add(1));
        }
        self.update_sidebar(cx);
        cx.notify();
    }

    /// Opens a pane for a session on this machine that has none. Asked for
    /// again while the pane is on its way, nothing more happens.
    fn open_local_session(&mut self, session: String, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.sessions.values().any(|name| *name == session);
        if shown || self.opening.contains(&session) || session_number(&session).is_none() {
            return;
        }
        self.request_pane(None, Some(session), None, window, cx);
        self.update_sidebar(cx);
    }

    /// Ends a session on this machine, and the program in it. The user has
    /// said so twice in the sidebar.
    fn end_local_session(&mut self, session: String, window: &mut Window, cx: &mut Context<Self>) {
        let key = SessionKey::local(session.clone());
        let response = self.client.send(Request::EndSession { session });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match response {
                    Response::Error { message, .. } => {
                        this.notice =
                            Some(t!("notice.session_not_ended", reason = message).into_owned());
                    }
                    // A session that has ended keeps no name.
                    _ => this.forget_name(&key),
                }
                // Whatever came of it, this machine says what is there now.
                this.look_at_this_machine(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the core which sessions of a profile are on its host. It
    /// answers over the connection that stands and makes none; without one
    /// nothing is known about the host, and nothing is listed.
    fn look_at_host(&mut self, profile: String, window: &mut Window, cx: &mut Context<Self>) {
        // Described for the sidebar: what runs in each session and since
        // when. Clients are told names only, from `ListSessionsOnHost`.
        let response = self.client.send(Request::DescribeSessionsOnHost {
            profile: profile.clone(),
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                this.host_described(profile, response, cx);
            });
        })
        .detach();
    }

    /// Opens a pane for a session on a host that has none. Asked for
    /// again while the pane is on its way, nothing more happens.
    fn open_session(
        &mut self,
        profile: String,
        session: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.sessions.values().any(|name| *name == session);
        if shown || !self.opening.insert(session.clone()) {
            return;
        }
        // What the sidebar calls the host: the panes of the profile say,
        // and the profile where none of them is left.
        let label = self.host_label(&profile);
        let left = mimir_proto::HostSession { profile, session };
        self.take_up(left, label, window, cx);
        self.update_sidebar(cx);
    }

    /// Ends a session on a host, and the program in it. The user has said
    /// so twice in the sidebar.
    fn end_session(
        &mut self,
        profile: String,
        session: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = SessionKey::host(profile.clone(), session.clone());
        let response = self.client.send(Request::EndHostSession {
            profile: profile.clone(),
            session,
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match response {
                    Response::Error { message, .. } => {
                        this.notice =
                            Some(t!("notice.session_not_ended", reason = message).into_owned());
                    }
                    // A session that has ended keeps no name.
                    _ => this.forget_name(&key),
                }
                // Whatever came of it, the host says what is there now.
                this.look_at_host(profile, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// What the user calls a profile; nothing for one that is not there.
    pub(crate) fn profile_name(&self, id: &str) -> String {
        self.profiles
            .iter()
            .find(|profile| profile.id == id)
            .map(|profile| profile.label())
            .unwrap_or_default()
    }

    /// Whether a client of the control interface may be told of a session
    /// on a host, open a pane for it or end it: only one that runs
    /// without a pane. A session a pane shows is that pane's and is
    /// reached as a pane, with the rules of panes, or not at all if the
    /// pane is isolated. A session whose pane was isolated in the last
    /// run is kept from clients as well.
    ///
    /// Entries are files anybody of the user's can write: an entry that is
    /// gone releases nothing (the third review of 22 December 2026, M5 and
    /// M6). A session whose entry says it is not isolated is kept from
    /// clients while there is a vault until that entry carries its seal; a
    /// session a seal keeps isolated is kept from them whatever its entry
    /// says or whether there is one; and while the seals of a vault were
    /// not read in this run every session without a pane is.
    fn client_may_reach(&self, session: &str) -> bool {
        let held = self.held_sessions.get(session).is_some_and(|entry| {
            let waits = self.ai_state.unconfirmed.iter().any(|waiting| {
                waiting.kind == mimir_core::access::SealedKind::Session && waiting.id == *entry
            });
            // Without a vault every session is released but those that wait
            // for the user's word.
            waits
                || (self.ai_state.seals != Some(mimir_core::seal::SealState::NoVault)
                    && !self.ai_state.released_sessions.contains(entry))
        });
        !self.sessions.values().any(|shown| shown == session)
            && !self.opening.contains(session)
            && !self.isolated_without_pane.contains(session)
            && !held
            && !self.ai_state.isolated_by_seal.keeps_from_clients(session)
            && !self
                .saved
                .as_ref()
                .is_some_and(|saved| saved.isolated.iter().any(|kept| kept == session))
    }

    /// `Tool::ListHostSessions`: asks the host and tells the client the
    /// sessions it may reach.
    pub(crate) fn sessions_for_client(
        &mut self,
        profile: String,
        asked: access::Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.profiles.iter().any(|known| known.id == profile) {
            let _ = asked.send(Err(no_such("There is no profile with this id.")));
            return;
        }
        let response = self
            .client
            .send_for_client(Request::ListSessionsOnHost { profile });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, _| {
                let answer = match response {
                    Response::SessionsOnHost {
                        connected,
                        sessions,
                    } => Ok(Carried::HostSessions {
                        connected,
                        sessions: sessions
                            .into_iter()
                            .filter(|session| this.client_may_reach(session))
                            .collect(),
                    }),
                    Response::Error { message, .. } => Err(Refusal {
                        code: RefusalCode::Busy,
                        message,
                    }),
                    _ => Err(Refusal {
                        code: RefusalCode::Busy,
                        message: "The host did not say which sessions it has.".to_owned(),
                    }),
                };
                let _ = asked.send(answer);
            });
        })
        .detach();
    }

    /// `Tool::OpenHostSession`: a pane for a session that has none.
    pub(crate) fn open_session_for_client(
        &mut self,
        profile: String,
        session: String,
        asked: access::Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known = self.profiles.iter().find(|known| known.id == profile);
        let Some(label) = known.map(|known| known.label()) else {
            let _ = asked.send(Err(no_such("There is no profile with this id.")));
            return;
        };
        if !self.client_may_reach(&session) {
            let _ = asked.send(Err(no_such(NO_SESSION_WITHOUT_PANE)));
            return;
        }
        self.opening.insert(session.clone());
        let left = mimir_proto::HostSession { profile, session };
        self.take_up_for(left, label, Some(asked), window, cx);
        self.update_sidebar(cx);
    }

    /// `Tool::EndHostSession`: ends a session that has no pane, and the
    /// program in it.
    pub(crate) fn end_session_for_client(
        &mut self,
        profile: String,
        session: String,
        asked: access::Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known = self.profiles.iter().find(|known| known.id == profile);
        let Some(label) = known.map(|known| known.label()) else {
            let _ = asked.send(Err(no_such("There is no profile with this id.")));
            return;
        };
        if !self.client_may_reach(&session) {
            let _ = asked.send(Err(no_such(NO_SESSION_WITHOUT_PANE)));
            return;
        }
        let response = self.client.send_for_client(Request::EndHostSession {
            profile: profile.clone(),
            session: session.clone(),
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let answer = match response {
                    Response::Error { message, .. } => {
                        this.notice = Some(
                            t!("notice.session_not_ended", reason = message.clone()).into_owned(),
                        );
                        Err(Refusal {
                            code: RefusalCode::Busy,
                            message,
                        })
                    }
                    _ => {
                        // The user sees that a client did this.
                        this.note = Some(
                            t!("notice.ai_ended_session", session = session, host = label)
                                .into_owned(),
                        );
                        Ok(Carried::Changed(Change::SessionEnded {}))
                    }
                };
                let _ = asked.send(answer);
                // Whatever came of it, the host says what is there now.
                this.look_at_host(profile, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// `Tool::ListHostSessions` for this machine (`THIS_MACHINE`): asks
    /// the core which sessions on Mimir's own tmux server have no pane,
    /// takes the answer as the sidebar does, and tells the client those it
    /// may reach: never one whose pane was isolated.
    pub(crate) fn local_sessions_for_client(
        &mut self,
        asked: access::Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let response = self.client.send(Request::ListSessionsWithoutPane {});
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                let answer = match response {
                    Response::Sessions { sessions } => {
                        this.local_sessions_heard(sessions, cx);
                        let sessions = this
                            .local_sessions
                            .iter()
                            .filter(|session| this.client_may_reach(session))
                            .cloned()
                            .collect();
                        Ok(Carried::HostSessions {
                            connected: true,
                            sessions,
                        })
                    }
                    Response::Error { message, .. } => Err(Refusal {
                        code: RefusalCode::Busy,
                        message,
                    }),
                    _ => Err(Refusal {
                        code: RefusalCode::Busy,
                        message: "This machine did not say which sessions it has.".to_owned(),
                    }),
                };
                let _ = asked.send(answer);
            });
        })
        .detach();
    }

    /// Whether a client may open or end this session on this machine: one
    /// the core listed without a pane, of Mimir's making, and none whose
    /// pane was isolated.
    fn local_session_reachable(&self, session: &str) -> bool {
        session_number(session).is_some()
            && self.local_sessions.iter().any(|known| known == session)
            && self.client_may_reach(session)
    }

    /// `Tool::OpenHostSession` for this machine: a pane for a session that
    /// has none, as choosing it in the sidebar opens one.
    pub(crate) fn open_local_session_for_client(
        &mut self,
        session: String,
        asked: access::Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.local_session_reachable(&session) {
            let _ = asked.send(Err(no_such(NO_SESSION_WITHOUT_PANE)));
            return;
        }
        // The user sees that a client did this.
        self.note =
            Some(t!("notice.ai_opened_local_session", session = session.as_str()).into_owned());
        self.request_pane(
            None,
            Some(session),
            Some((access::Opener::Client, asked)),
            window,
            cx,
        );
        self.update_sidebar(cx);
    }

    /// `Tool::EndHostSession` for this machine: ends a session that has no
    /// pane, and the program in it.
    pub(crate) fn end_local_session_for_client(
        &mut self,
        session: String,
        asked: access::Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.local_session_reachable(&session) {
            let _ = asked.send(Err(no_such(NO_SESSION_WITHOUT_PANE)));
            return;
        }
        let key = SessionKey::local(session.clone());
        let response = self.client.send(Request::EndSession {
            session: session.clone(),
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let answer = match response {
                    Response::Error { message, .. } => {
                        this.notice = Some(
                            t!("notice.session_not_ended", reason = message.clone()).into_owned(),
                        );
                        Err(Refusal {
                            code: RefusalCode::Busy,
                            message,
                        })
                    }
                    _ => {
                        // A session that has ended keeps no name, and the
                        // user sees that a client ended it.
                        this.forget_name(&key);
                        this.note = Some(
                            t!("notice.ai_ended_local_session", session = session.as_str())
                                .into_owned(),
                        );
                        Ok(Carried::Changed(Change::SessionEnded {}))
                    }
                };
                let _ = asked.send(answer);
                // Whatever came of it, this machine says what is there now.
                this.look_at_this_machine(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, window: &mut Window, cx: &mut Context<Self>) {
        self.set_sidebar_shown(!self.sidebar_shown, window, cx);
    }

    /// Shows or hides the sidebar: the one way for the key, for the control
    /// and the mark in the corner of the strip (`corner`), and for a client
    /// (`show_sidebar`, `hide_sidebar`).
    fn set_sidebar_shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_shown = shown;
        // While the sidebar is away every pane has a tab in the strip.
        self.tabs_follow_the_sidebar(cx);
        // A sidebar that is put away cannot keep the keyboard.
        if !self.sidebar_shown && self.sidebar.focus_handle(cx).contains_focused(window, cx) {
            match self.active {
                Some(active) => self.activate(active, window, cx),
                None => self.focus_handle.focus(window, cx),
            }
        }
        cx.notify();
    }

    /// Takes what a pane asks for and hands it to the core.
    fn handle_pane_event(
        &mut self,
        pane: PaneId,
        event: &TerminalViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // Enter in a pane that has ended but whose session Mimir
            // knows is no input: there is no program to take it. It asks
            // for the way back.
            TerminalViewEvent::Input(bytes)
                if bytes.as_slice() == b"\r" && self.can_come_back(pane) =>
            {
                self.come_back(pane, window, cx);
            }
            TerminalViewEvent::Input(bytes) => {
                self.note_keys(pane, bytes);
                let request = Request::Input {
                    pane,
                    bytes: bytes.clone(),
                };
                self.send_input(pane, request, cx);
                // Whoever types into a pane has seen what it says about
                // itself.
                self.reopened.remove(&pane);
                if self.restarted.remove(&pane) {
                    self.update_sidebar(cx);
                    cx.notify();
                }
            }
            TerminalViewEvent::Resize {
                columns,
                rows,
                cell_width,
                cell_height,
            } => {
                drop(self.client.send(Request::Resize {
                    pane,
                    columns: *columns,
                    rows: *rows,
                    cell_width: *cell_width,
                    cell_height: *cell_height,
                }));
            }
            TerminalViewEvent::CopyLeftOut { blanked, frame } => {
                self.notice = Some(copy_notice::copy_left_out(*blanked, *frame));
                cx.notify();
            }
            TerminalViewEvent::OutputIncomplete => {
                self.notice = Some(t!("notice.output_incomplete").into_owned());
                cx.notify();
            }
            // As for a link of the agent panel: the pane lets only plain
            // addresses on the web through, and the address is the text
            // the user clicked on. The system opens it with the program
            // the user set for the web; Mimir connects to nothing itself.
            TerminalViewEvent::LinkChosen(url) => self.link_opener.open(url),
            TerminalViewEvent::RemoteWanted => self.ask_remote(pane, cx),
            TerminalViewEvent::RenameRequested => self.start_naming(pane, window, cx),
            // The user answered the question in the pane: the program ends.
            TerminalViewEvent::CloseConfirmed => self.close_for_user(pane, cx),
            TerminalViewEvent::DetachRequested => self.detach(pane, None, window, cx),
            TerminalViewEvent::KeysAnswered { answer, always } => {
                self.answer_other_keys(pane, *answer, *always, window, cx);
            }
            TerminalViewEvent::WayAnswered { connect } => {
                self.answer_way(pane, *connect, window, cx);
            }
            TerminalViewEvent::IsolationRequested => self.access_pressed(pane, cx),
            // The entry of the menu is the user's one switch now: there is no
            // auto mode of a single pane to choose any more.
            TerminalViewEvent::AutoModeRequested => self.toggle_open_mode(cx),
            TerminalViewEvent::AutoAllOffRequested => self.auto_mode_all_off(cx),
            TerminalViewEvent::PublicKeyRequested => self.open_key_picker(pane, cx),
            // The record of the pane whose menu it was, as the action in
            // the agent panel shows it for the active pane.
            TerminalViewEvent::RecordRequested => {
                if self.panes.contains_key(&pane) {
                    self.show_pane_record(pane, window, cx);
                }
            }
            TerminalViewEvent::FilesDropped(files) => self.take_files(pane, files, cx),
            TerminalViewEvent::PasteImage { bytes, format } => {
                self.take_picture(pane, bytes, *format, cx)
            }
            TerminalViewEvent::Paste { text, confirmed } => {
                self.user_typed_into(pane, cx);
                let number = self.next_input_number();
                let response = self.client.send(Request::Paste {
                    pane,
                    text: text.clone(),
                    confirmed: *confirmed,
                });
                let text = text.clone();
                cx.spawn(async move |this, cx| {
                    let response = response.await;
                    let _ = this.update(cx, |this, cx| {
                        this.input_answered(pane, number, &response, cx);
                        match response {
                            Response::PasteNeedsConfirmation => {
                                if let Some(pane) = this.panes.get(&pane) {
                                    pane.view.update(cx, |view, cx| view.ask_to_paste(text, cx));
                                }
                            }
                            Response::Error { code, message } => {
                                let reason = crate::refusal::reason(code, &message);
                                this.notice =
                                    Some(t!("notice.paste_failed", reason = reason).into_owned());
                                cx.notify();
                            }
                            _ => {}
                        }
                    });
                })
                .detach();
            }
        }
    }

    fn split_right(&mut self, _: &SplitRight, window: &mut Window, cx: &mut Context<Self>) {
        let placement = self.active.map(|active| (active, Edge::Right));
        self.open_pane(placement, window, cx);
    }

    fn split_down(&mut self, _: &SplitDown, window: &mut Window, cx: &mut Context<Self>) {
        let placement = self.active.map(|active| (active, Edge::Bottom));
        self.open_pane(placement, window, cx);
    }

    fn close_active(&mut self, _: &ClosePane, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.active {
            self.ask_before_closing(pane, window, cx);
        }
    }

    /// The user wants a pane closed, with the key or the button. Closing
    /// ends its program; a program other than the shell waiting at its
    /// prompt is not ended without the user's yes, in the pane. Only when
    /// the core says that the shell waits does the pane close at once:
    /// where that cannot be told, the user is asked.
    fn ask_before_closing(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(held) = self.panes.get(&pane) else {
            return;
        };
        // A pane whose program has ended has nothing left to end, and one
        // that lost the way to its session ends nothing by closing.
        if self.ended.contains_key(&pane) {
            self.close_for_user(pane, cx);
            return;
        }
        // Asked once: while the question stands or is on its way, the key
        // does nothing more.
        let standing = held.view.read(cx).close_choice().is_some();
        if standing || !self.asking_to_close.insert(pane) {
            return;
        }
        let response = self.client.send(Request::ShellWaits { pane });
        // The pane the keys go to at this moment: if the user has gone on to
        // another one by the time the host answers, the question waits in
        // its pane and takes no keyboard (finding L3 of the review of 26
        // December 2026).
        let before = self.active;
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // The pane may have gone meanwhile.
                if !this.asking_to_close.remove(&pane) || !this.panes.contains_key(&pane) {
                    return;
                }
                let waits = match response {
                    Response::ShellWaits { waits } => waits,
                    // An answer that is none: nobody can tell.
                    _ => None,
                };
                let stayed = this.active == before;
                match waits {
                    _ if this.ended.contains_key(&pane) => this.close_for_user(pane, cx),
                    Some(true) => this.close_for_user(pane, cx),
                    Some(false) => this.put_close_question(pane, true, stayed, window, cx),
                    None => this.put_close_question(pane, false, stayed, window, cx),
                }
            });
        })
        .detach();
    }

    /// Asks in the pane whether to close it; `known`: a program other than
    /// the waiting shell runs in it, rather than that nobody could tell.
    fn put_close_question(
        &mut self,
        pane: PaneId,
        known: bool,
        stayed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.panes.get(&pane).map(|held| held.view.clone()) else {
            return;
        };
        let detach = self.can_detach(pane);
        view.update(cx, |view, cx| {
            view.set_detachable(detach, cx);
            view.ask_to_close(detach, known, cx);
        });
        // The answer is given in the pane: it gets the keyboard, unless a
        // page stands in the place of the panes, which keeps what was typed
        // into it, or the user went on to another pane (not `stayed`).
        if stayed && !self.page_open() && self.tree.contains(pane) {
            if self.active == Some(pane) {
                view.focus_handle(cx).focus(window, cx);
            } else {
                self.activate(pane, window, cx);
            }
        }
        cx.notify();
    }

    /// Whether the core holds the pane in a session that outlives it: on
    /// this machine one it opened the pane in (in Mimir's tmux, which it
    /// could start), on a host one it said the pane is kept in (for which
    /// it asked the host whether it can keep sessions). A pane whose
    /// program has ended, or that lost the way to its session, has none.
    fn can_detach(&self, pane: PaneId) -> bool {
        if !self.panes.contains_key(&pane) || self.ended.contains_key(&pane) {
            return false;
        }
        if self.pane_hosts.contains_key(&pane) {
            self.kept.contains(&pane) && self.sessions.contains_key(&pane)
        } else {
            self.sessions.contains_key(&pane)
        }
    }

    /// Tells the view of a pane whether it can be detached.
    fn tell_detachable(&self, pane: PaneId, cx: &mut Context<Self>) {
        let detachable = self.can_detach(pane);
        if let Some(held) = self.panes.get(&pane) {
            held.view
                .update(cx, |view, cx| view.set_detachable(detachable, cx));
        }
    }

    /// Lets a pane go while its session runs on: for the user, or for a
    /// client of the control interface (`asked`). A pane without such a
    /// session is refused with the reason, and nothing is closed. The
    /// pane goes when the core says it is closed.
    fn detach(
        &mut self,
        pane: PaneId,
        asked: Option<access::Answer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_detach(pane) {
            let reason = "The pane is not held in a session that outlives it; nothing was closed.";
            match asked {
                Some(asked) => {
                    let _ = asked.send(Err(Refusal {
                        code: RefusalCode::Invalid,
                        message: reason.to_owned(),
                    }));
                }
                None => {
                    self.notice = Some(t!("notice.detach_not_held").into_owned());
                    cx.notify();
                }
            }
            return;
        }
        // A question that stood is answered by this.
        if let Some(held) = self.panes.get(&pane) {
            held.view
                .update(cx, |view, cx| view.drop_close_question(cx));
        }
        self.detaching.insert(pane);
        let by_client = asked.is_some();
        if by_client {
            self.leaves_for_client(pane);
        } else {
            self.user_closes(pane);
        }
        let response = self.client.send(Request::DetachPane { pane });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                let answer = match response {
                    Response::Error { message, .. } => {
                        this.detaching.remove(&pane);
                        this.stays_after_all(pane);
                        this.notice =
                            Some(t!("notice.detach_failed", reason = message.clone()).into_owned());
                        Err(Refusal {
                            code: RefusalCode::Invalid,
                            message,
                        })
                    }
                    _ => {
                        if by_client {
                            // The user sees that a client did this.
                            this.note = Some(t!("notice.ai_detached", pane = pane.0).into_owned());
                        }
                        Ok(Carried::Changed(Change::Detached { pane: pane.0 }))
                    }
                };
                if let Some(asked) = asked {
                    let _ = asked.send(answer);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn focus_left(&mut self, _: &FocusLeft, window: &mut Window, cx: &mut Context<Self>) {
        // Left of the agent panel stands the pane whose agent it shows:
        // the keyboard goes back to where it came from.
        if self.leave_agent_panel(window, cx) {
            return;
        }
        self.focus_neighbour(Edge::Left, window, cx);
    }

    fn focus_right(&mut self, _: &FocusRight, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_neighbour(Edge::Right, window, cx);
    }

    fn focus_up(&mut self, _: &FocusUp, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_neighbour(Edge::Top, window, cx);
    }

    fn focus_down(&mut self, _: &FocusDown, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_neighbour(Edge::Bottom, window, cx);
    }

    /// Gives the keyboard to the pane on the given side of the active one.
    /// Without a pane there, it stays where it is, with one exception: at
    /// the right of the last pane stands the agent panel, if it is out,
    /// and the keyboard goes into it.
    fn focus_neighbour(&mut self, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
        // The agent panel has nothing at its right, above it or below it,
        // and the panes beside the active one are not beside the panel.
        if self.agent_has_keyboard(window, cx) {
            return;
        }
        let neighbour = self
            .active
            .and_then(|active| self.tree.neighbour(active, edge));
        match neighbour {
            Some(neighbour) => self.activate(neighbour, window, cx),
            None if edge == Edge::Right => self.enter_agent_panel(window, cx),
            None => {}
        }
    }

    /// Whether a page stands in the place of the panes.
    fn page_open(&self) -> bool {
        self.settings.is_some()
            || self.ai.is_some()
            || self.vault.is_some()
            || self.hooks.is_some()
            || self.overview.is_some()
            || self.record.is_some()
            || self.known_hosts.is_some()
            || self.past.page.is_some()
            || self.ssh_shown
            || self.audit_shown
    }

    /// Where every pane is in the window; nothing before the first frame.
    fn layout(&self) -> Vec<(PaneId, Rect)> {
        // Behind a page no pane is shown.
        if self.page_open() {
            return Vec::new();
        }
        match (self.room, self.zoomed) {
            // A zoomed pane has the room to itself; the others are not shown.
            (Some(room), Some(zoomed)) => vec![(zoomed, to_rect(room))],
            (Some(room), None) => self.tree.layout(to_rect(room), GAP),
            (None, _) => Vec::new(),
        }
    }

    fn pane_rect(&self, pane: PaneId) -> Option<Rect> {
        let layout = self.layout();
        let (_, rect) = layout.into_iter().find(|(other, _)| *other == pane)?;
        Some(rect)
    }

    /// The header of every pane, in the window.
    fn headers(&self) -> Vec<(PaneId, Bounds<Pixels>)> {
        self.layout()
            .into_iter()
            .map(|(pane, rect)| (pane, to_bounds(header_of(rect, self.scale()))))
            .collect()
    }

    /// The borders between panes, in the window.
    fn borders(&self) -> Vec<Border<PaneId>> {
        match self.room {
            Some(room) if self.zoomed.is_none() => self.tree.borders(to_rect(room), GAP),
            _ => Vec::new(),
        }
    }

    /// The border on the given side of a pane, where it is now.
    fn border(&self, pane: PaneId, edge: Edge) -> Option<Border<PaneId>> {
        self.borders()
            .into_iter()
            .find(|border| border.pane == pane && border.edge == edge)
    }

    /// Moves a border to a position in the direction of its split, as far
    /// as the panes beside it allow. Returns whether there is such a border.
    fn move_border(&mut self, pane: PaneId, edge: Edge, to: f32) -> bool {
        let Some(border) = self.border(pane, edge) else {
            return false;
        };
        let amount = border.amount(to - border.position());
        self.tree.move_divider(pane, edge, amount)
    }

    /// The pane under the pointer and the side of it a dragged pane would
    /// take there. Nothing over the dragged pane itself, in a gap and
    /// outside all panes.
    fn drop_target(&self, dragged: PaneId, position: Point<Pixels>) -> Option<(PaneId, Edge)> {
        // Beside a zoomed pane there is nothing to drop it on.
        if self.zoomed.is_some() {
            return None;
        }
        let room = to_rect(self.room?);
        let (x, y) = (f32::from(position.x), f32::from(position.y));
        let (pane, rect) = self.tree.pane_at(room, GAP, x, y)?;
        if pane == dragged {
            return None;
        }
        Some((pane, rect.side_at(x, y)?))
    }

    /// The half of the pane under a dragged pane on whose side the dragged
    /// one would go. It marks the side, not the room the pane gets.
    fn drop_zone(&self) -> Option<Bounds<Pixels>> {
        let target = match self.drag? {
            Drag::AgentEdge { .. } => None,
            Drag::Pane { target, .. } => target,
            Drag::Border { .. } | Drag::Sidebar { .. } => None,
        };
        let (pane, edge) = target?;
        Some(to_bounds(self.pane_rect(pane)?.half(edge)))
    }

    /// The pointer shape that says what a drag does, wherever the pointer is.
    fn drag_cursor(&self) -> Option<CursorStyle> {
        match self.drag? {
            Drag::Border { edge, .. } => Some(resize_cursor(edge.axis())),
            Drag::AgentEdge { .. } => Some(resize_cursor(Axis::Row)),
            Drag::Pane { moved: true, .. } => Some(CursorStyle::ClosedHand),
            Drag::Pane { .. } => None,
            Drag::Sidebar { .. } => Some(resize_cursor(Axis::Row)),
        }
    }

    /// The left button went down on the edge of the sidebar: the edge
    /// follows the pointer from now on.
    fn grab_sidebar(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(room) = self.room.filter(|_| self.sidebar_shown) else {
            return;
        };
        // The room and the width belong to the same frame here: the
        // press was aimed at what that frame showed.
        let start = self.sidebar.read(cx).width();
        let shared = start + f32::from(room.size.width);
        self.drag = Some(Drag::Sidebar {
            pressed: f32::from(position.x),
            start,
            most: shared / 2.,
            chosen: self.sidebar.read(cx).chosen_width(),
        });
        cx.notify();
    }

    /// Makes the sidebar as near to `width` wide as its limits allow: wide
    /// enough to show something and the marks that never give way, whole
    /// ([`Sidebar::least_width`], at this text size), and no wider than
    /// `most` where that leaves room for them.
    fn set_sidebar_width(&mut self, width: f32, most: f32, cx: &mut Context<Self>) {
        let least = self.sidebar.read(cx).least_width();
        let width = width.clamp(least, most.max(least));
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_width(width, cx));
        cx.notify();
    }

    /// The left button went down on a border: it follows the pointer from
    /// now on.
    fn grab_border(
        &mut self,
        pane: PaneId,
        edge: Edge,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        // The listener that calls this is as old as the last frame; the
        // border may be gone since.
        let Some(border) = self.border(pane, edge) else {
            return;
        };
        let start = border.position();
        self.drag = Some(Drag::Border {
            pane,
            edge,
            grab: along(edge.axis(), position) - start,
            start,
        });
        cx.notify();
    }

    /// The left button went down on a button of a header.
    fn press_button(
        &mut self,
        pane: PaneId,
        button: HeaderButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // As old as the last frame: the pane may be gone since.
        if !self.panes.contains_key(&pane) {
            return;
        }
        self.drag = None;
        match button {
            HeaderButton::AgentPanel => self.toggle_agent_panel_for(pane, window, cx),
            HeaderButton::SplitRight => self.open_pane(Some((pane, Edge::Right)), window, cx),
            HeaderButton::SplitDown => self.open_pane(Some((pane, Edge::Bottom)), window, cx),
            HeaderButton::Zoom => self.toggle_zoom(pane, window, cx),
            HeaderButton::Minimize => self.minimize(pane, window, cx),
            HeaderButton::Close => self.ask_before_closing(pane, window, cx),
        }
    }

    /// Gives a pane the room of all panes and the keyboard, or takes the
    /// room back.
    fn toggle_zoom(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tree.contains(pane) {
            return;
        }
        // A border or a pane the pointer holds is no longer where it was.
        self.drag = None;
        if self.zoomed == Some(pane) {
            self.zoomed = None;
        } else {
            self.zoomed = Some(pane);
            self.activate(pane, window, cx);
        }
        cx.notify();
    }

    /// Notes which button of a header the pointer is over, so that it can
    /// show that.
    fn hover_button(&mut self, button: Option<(PaneId, HeaderButton)>, cx: &mut Context<Self>) {
        if self.hovered != button {
            self.hovered = button;
            cx.notify();
        }
    }

    /// The left button went down on the header of a pane: the pane gets the
    /// keyboard, and it follows the pointer once that moves away.
    fn press_header(
        &mut self,
        pane: PaneId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // As old as the last frame, like the border above.
        if !self.panes.contains_key(&pane) {
            return;
        }
        self.activate(pane, window, cx);
        let on_name = self
            .name_spots
            .iter()
            .any(|(spot, bounds)| *spot == pane && bounds.contains(&position));
        self.drag = Some(Drag::Pane {
            pane,
            pressed: position,
            moved: false,
            on_name,
            target: None,
        });
    }

    /// Where the name of a pane stands in its header, as painted in the
    /// last frame: a click there opens the field for its name. `None`
    /// while the field is open, and before the first frame.
    pub fn header_name_bounds(&self, pane: PaneId) -> Option<Bounds<Pixels>> {
        self.name_spots
            .iter()
            .find(|(spot, _)| *spot == pane)
            .map(|(_, bounds)| *bounds)
    }

    /// The tags in the header of a pane as the window draws it now: those
    /// of [`tags::agent_tags`], then the load of its host, as many as fit.
    /// They stand at the right end, before the buttons, and give way
    /// first: whole or not at all, from the end, in the room the name
    /// leaves, so the load goes first; "Server" never does, the name is cut
    /// before it. Counted in measures of the default text size. None before
    /// the pane was laid out.
    pub fn header_tags(&self, pane: PaneId) -> Vec<tags::Tag> {
        let Some(rect) = self.pane_rect(pane) else {
            return Vec::new();
        };
        let scale = self.scale();
        let agent = self.has_agent_action(pane);
        let buttons: f32 = header_buttons(
            header_of(rect, scale),
            scale,
            agent,
            self.steadfast_width(pane),
        )
        .iter()
        .map(|(_, place)| place.width)
        .sum();
        let heading = self.pane_heading(pane).unwrap_or_default();
        // The mark that the user lets simple AI commands run unasked here
        // and "Server" never give way: the others give way before them.
        let room = (rect.width - buttons) / scale
            - 2. * theme::PAD
            - heading.chars().count() as f32 * CELL
            - self.steadfast_width(pane)
            - self.quiet_word_width(pane);
        // The host where the header does not name it already: a pane on a
        // host that the user named. A pane of this machine names none, as
        // its heading does not.
        let host = self
            .pane_hosts
            .get(&pane)
            .filter(|_| self.names.contains_key(&pane))
            .map(String::as_str);
        let mut wanted = self.pane_tags(pane, host);
        // How the shell started, where it started with the profile's own
        // settings or clean: after the tags above, so that it gives way
        // before them.
        wanted.extend(self.shell_start_tag(pane));
        // "Server" and "isolated" stand first and never give way, so that a
        // pane for maintenance and a pane no AI client reaches are known as
        // such at every width: the name is cut before them (`render_pane`),
        // the other tags give way before them.
        let steadfast = wanted
            .iter()
            .take_while(|tag| tags::is_steadfast(tag))
            .count();
        let mut first: Vec<tags::Tag> = wanted.drain(..steadfast).collect();
        // In a header too narrow for the word, "isolated" is its sign, with
        // the word on hover; it never gives way.
        if self.isolated_as_sign(pane) {
            for tag in &mut first {
                if tags::is_isolated(tag) {
                    *tag = tags::isolated_sign_tag();
                }
            }
        }
        // That the record keeps the prompts of this agent, quietly, before
        // the load of the host.
        if self.records_prompts(pane) {
            wanted.push(tags::prompts_tag());
        }
        wanted.extend(self.loads.get(&pane).and_then(tags::load_tag));
        first
            .into_iter()
            .chain(tags::fitting(&wanted, room))
            .collect()
    }

    /// How wide the tags of the header of a pane are that never give way:
    /// the mark of simple AI commands that run unasked, "Server" and
    /// "isolated". In measures of the default text size, each with the gap
    /// before it. The room of the other tags and the spot of the name end
    /// before them.
    fn steadfast_width(&self, pane: PaneId) -> f32 {
        let isolated: fn() -> tags::Tag = if self.isolated_as_sign(pane) {
            tags::isolated_sign_tag
        } else {
            tags::isolated_tag
        };
        self.steadfast_tags(pane, isolated)
            .map(|tag| tags::TAG_GAP + tags::tag_width(&tag))
            .sum()
    }

    /// The tags of the header of a pane that never give way, with "isolated"
    /// as `isolated` makes it.
    fn steadfast_tags(
        &self,
        pane: PaneId,
        isolated: fn() -> tags::Tag,
    ) -> impl Iterator<Item = tags::Tag> {
        self.unasked_tag(pane)
            .into_iter()
            .chain(self.is_server_pane(pane).then(tags::server_tag))
            .chain(self.isolated.contains(&pane).then(isolated))
            .chain(self.isolated_elsewhere_tag(pane))
            .chain(self.withheld_mark(pane))
    }

    /// Whether the header of an isolated pane is too narrow for the word
    /// "isolated" (`docs/SPEC.md`, "Kennzeichen \"isoliert\""; owner's
    /// decision D9): with the tags that never give way in words, less than
    /// [`NAME_BESIDE_MARKS`] would be left for the name. Then "isolated"
    /// stands as its sign, with the word on hover; it never gives way.
    /// Counted in measures of the default text size, as the tags are.
    /// Never before the pane was laid out.
    fn isolated_as_sign(&self, pane: PaneId) -> bool {
        if !self.isolated.contains(&pane) {
            return false;
        }
        let Some(rect) = self.pane_rect(pane) else {
            return false;
        };
        let words: f32 = self
            .steadfast_tags(pane, tags::isolated_tag)
            .map(|tag| tags::TAG_GAP + tags::tag_width(&tag))
            .sum();
        let inner = rect.width / self.scale() - 2. * theme::PAD;
        inner < words + NAME_BESIDE_MARKS
    }

    /// The pointer moved with the left button held.
    fn pointer_moved(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else {
            return;
        };
        match drag {
            // From where the pointer is and from what was so when it took
            // hold, and from nothing the last frame recorded: several
            // moves may come before the next frame.
            Drag::AgentEdge { grab, window, .. } => {
                self.set_agent_edge(f32::from(position.x) - grab, window, cx);
            }
            Drag::Border {
                pane, edge, grab, ..
            } => {
                let to = along(edge.axis(), position) - grab;
                if !self.move_border(pane, edge, to) {
                    self.drag = None;
                }
                cx.notify();
            }
            Drag::Sidebar {
                pressed,
                start,
                most,
                ..
            } => {
                // The edge has moved as far as the pointer has since it
                // took hold. Nothing here is read from the last frame.
                let moved = f32::from(position.x) - pressed;
                self.set_sidebar_width(start + moved, most, cx);
            }
            Drag::Pane {
                pane,
                pressed,
                moved,
                on_name,
                ..
            } => {
                let moved = moved || has_left(pressed, position);
                let target = if moved {
                    self.drop_target(pane, position)
                } else {
                    None
                };
                let next = Drag::Pane {
                    pane,
                    pressed,
                    moved,
                    on_name,
                    target,
                };
                // Only a new side to mark or a new pointer shape is worth a
                // frame.
                if drag != next {
                    self.drag = Some(next);
                    cx.notify();
                }
            }
        }
    }

    /// The left button was released: a border stays where it is, and a pane
    /// that was dragged onto another one goes to the side the pointer is on.
    fn pointer_released(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        match drag {
            Drag::Pane {
                pane, moved: true, ..
            } => {
                if let Some((target, edge)) = self.drop_target(pane, position) {
                    if self.tree.move_to(pane, target, edge) {
                        self.activate(pane, window, cx);
                    }
                }
            }
            // A click on the name, without a drag: the field for the name
            // opens, with the keyboard in it.
            Drag::Pane {
                pane,
                moved: false,
                on_name: true,
                ..
            } => self.start_naming(pane, window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// The button was released where the window did not see it. A border
    /// stays where it was dragged to. A pane stays where it was: nobody
    /// knows where it was dropped.
    fn release_missed(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    /// Gives up what the pointer is doing: a dragged pane stays where it
    /// was, and a dragged border goes back to where it was.
    fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        match drag {
            Drag::AgentEdge { start, .. } => self.put_agent_edge_back(start, cx),
            Drag::Border {
                pane, edge, start, ..
            } => {
                self.move_border(pane, edge, start);
            }
            Drag::Sidebar { chosen, .. } => {
                self.sidebar
                    .update(cx, |sidebar, cx| sidebar.put_width_back(chosen, cx));
            }
            Drag::Pane { .. } => {}
        }
        cx.notify();
    }

    /// Escape gives up a drag. The workspace takes the key before the pane
    /// sees it, so that it is not input for the program.
    fn cancel_on_escape(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drag.is_some() && event.keystroke.key == "escape" {
            self.cancel_drag(cx);
            cx.stop_propagation();
            return;
        }
        // A row dragged in the sidebar: the keyboard is in a pane then, and
        // the key is not input for its program.
        if event.keystroke.key == "escape"
            && self
                .sidebar
                .update(cx, |sidebar, cx| sidebar.cancel_drag(cx))
        {
            cx.stop_propagation();
            return;
        }
        // An overview a client brought out has not the keyboard, and so
        // not its Escape: the window takes it, and the user is back.
        if event.keystroke.key == "escape" && self.overview_without_keyboard(window, cx) {
            self.close_settings(window, cx);
            cx.stop_propagation();
            return;
        }
        // So has a page Settings, SSH or Log a client brought out, where the
        // window keeps the keyboard (`show_page`).
        if event.keystroke.key == "escape" && self.client_page_without_keyboard(window) {
            self.close_settings(window, cx);
            cx.stop_propagation();
            return;
        }
        // Ctrl+Shift+digit: the key arrives as the sign above the digit,
        // without the Shift. It is taken here, before a pane sends it on.
        let modifiers = event.keystroke.modifiers;
        if modifiers.control && !modifiers.alt && !modifiers.platform {
            let digit = digit_of_shifted_key(&event.keystroke.key, &self.keyboard_layout);
            if let Some(digit) = digit {
                self.go_to_digit(digit, window, cx);
                cx.stop_propagation();
            }
        }
    }

    fn render_node(&self, node: &Node<PaneId>, cx: &App) -> AnyElement {
        match node {
            Node::Pane(id) => match self.panes.get(id) {
                Some(pane) => self.render_pane(*id, pane, cx),
                None => div().into_any_element(),
            },
            Node::Split {
                axis,
                children,
                shares,
            } => {
                // The dividers are drawn as lines of their own. A background
                // under the whole window would be painted and then painted
                // over; in software every such layer costs time per key.
                let split = div().size_full().flex();
                let mut split = match axis {
                    Axis::Row => split.flex_row(),
                    Axis::Column => split.flex_col(),
                };
                for (index, (child, share)) in children.iter().zip(shares).enumerate() {
                    if index > 0 {
                        let divider = div().flex_none().bg(rgb(DIVIDER));
                        split = split.child(match axis {
                            Axis::Row => divider.w(px(GAP)).h_full(),
                            Axis::Column => divider.h(px(GAP)).w_full(),
                        });
                    }
                    split = split.child(
                        div()
                            .flex_basis(px(0.))
                            .flex_grow(*share)
                            .flex_shrink(1.)
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .child(self.render_node(child, cx)),
                    );
                }
                split.into_any_element()
            }
        }
    }

    fn render_pane(&self, id: PaneId, pane: &Pane, cx: &App) -> AnyElement {
        let active = self.active == Some(id);
        let (background, text) = if active {
            (HEADER_ACTIVE, HEADER_TEXT_ACTIVE)
        } else {
            (HEADER_INACTIVE, HEADER_TEXT_INACTIVE)
        };
        // As wide as the pane was in the last frame; before the first one
        // the title gets all the room.
        let scale = self.scale();
        let buttons = self.pane_rect(id).map_or(0., |rect| {
            let shown = header_buttons(
                header_of(rect, scale),
                scale,
                self.has_agent_action(id),
                self.steadfast_width(id),
            );
            shown.iter().map(|(_, place)| place.width).sum::<f32>()
        });
        // Whether AI reaches the pane stands first and never gives way: the
        // name is cut before it. It is the control for that too
        // (`pane_access`). Strong where commands run unasked: auto mode says
        // more than the switch for simple commands, so where both are on
        // its mark is the one.
        let open = self.open_word(id);
        let strong = self.unasked_tag(id).is_some();
        // The tags stand at the right end, before the buttons, and give way
        // first: whole or not at all, in the room the name leaves.
        let tags = self.header_tags(id);
        let tag_row = ((!tags.is_empty() || open.is_some())
            && self.naming.as_ref().is_none_or(|n| n.pane != id))
        .then(|| {
            div()
                .flex_none()
                .ml_auto()
                .pl(theme::m(tags::TAG_GAP))
                .flex()
                .items_center()
                .gap(theme::m(tags::TAG_GAP))
                .children(open.as_ref().map(|tag| {
                    let kind = if strong { "simple" } else { "open" };
                    self.access_chip(id, tag, format!("pane-{kind}-{id}"))
                }))
                .children(tags.iter().enumerate().map(|(place, tag)| {
                    let selector = format!("pane-tag-{id}-{place}");
                    if tags::is_isolated(tag) {
                        self.access_chip(id, tag, selector)
                    } else {
                        tags::chip_with_hover(tag, selector)
                    }
                }))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    // In whole pixels, as `header_of` has it: the workspace
                    // places the buttons and takes the pointer there.
                    .h(theme::raster(HEADER_HEIGHT, scale))
                    .flex_shrink_0()
                    .px(theme::m(theme::PAD))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .bg(rgb(background))
                    .text_color(rgb(text))
                    .font_family(theme::MONO_FONT)
                    .text_size(theme::m(theme::TEXT_SIZE))
                    .line_height(theme::m(theme::TEXT_LINE))
                    // The buttons are painted over the right end of the
                    // header; the title ends before them.
                    .pr(px(buttons))
                    .children(self.render_heading(id, pane))
                    // While the program took the mouse a click does not
                    // select; the header says so, and how to select anyway
                    // (docs/SPEC.md, "Maus beim Agenten"). It is a note,
                    // not a lamp: faint and small. In a short header it is
                    // cut off with the title, before the buttons.
                    .when(pane.view.read(cx).program_has_mouse(), |header| {
                        header.child(
                            div()
                                .debug_selector(move || format!("pane-mouse-{id}"))
                                .min_w_0()
                                .ml(theme::m(theme::PAD))
                                .truncate()
                                .text_size(theme::m(theme::TEXT_SMALL))
                                .text_color(rgb(theme::TEXT_FAINT))
                                .child(t!("pane.program_has_mouse").into_owned()),
                        )
                    })
                    .children(tag_row),
            )
            // The offer to set up the hooks of its host: a line in the
            // pane, never over it.
            .children(self.hooks_offer_line(id))
            // That the host is given the user's SSH agent, where agents
            // run: a line in the pane too.
            .children(self.agent_forward_line(id))
            // The way through the jump hosts, while the pane is on it.
            .children(self.way_line(id))
            // Why the connection was not made, in Mimir's words: a line in
            // the pane above what ssh said, never over it.
            .children(self.unreached_line(id, cx))
            // Which key got in, where the login went as the user's SSH
            // settings say.
            .children(self.logged_in_line(id))
            // That the pane is new after a restart of the machine, where it
            // starts and that nothing of before was kept: a line over the
            // lower part of the terminal until it is used. It takes no room,
            // so that nothing moves when it goes.
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(pane.view.clone())
                    .children(self.restarted_line(id))
                    // That what was typed did not arrive, over everything.
                    .children(self.held_input_line(id)),
            )
            .into_any_element()
    }
}

impl Workspace {
    /// What stands in the header of a pane left of its buttons: the field
    /// in which the pane is being named, or what the pane is called. A pane
    /// with a name has the title of its program behind the name, quieter,
    /// as far as there is room; the name gives way last.
    fn render_heading(&self, id: PaneId, pane: &Pane) -> Vec<AnyElement> {
        if let Some(naming) = self.naming.as_ref().filter(|naming| naming.pane == id) {
            return vec![div()
                .debug_selector(|| "pane-name-field".into())
                .flex_1()
                .min_w_0()
                .child(naming.field.clone())
                .into_any_element()];
        }
        let heading = div()
            .min_w_0()
            .flex_shrink(1.)
            .truncate()
            .child(self.pane_heading(id).unwrap_or_default())
            .into_any_element();
        // As the caption shows a title: it comes from a program and is data.
        let title = pane
            .title
            .as_deref()
            .and_then(shown_title)
            .filter(|_| self.names.contains_key(&id));
        let mut shown = vec![heading];
        if let Some(title) = title {
            shown.push(
                div()
                    .debug_selector(|| "pane-title-behind-name".into())
                    .min_w_0()
                    // Gives up its room long before the name does.
                    .flex_shrink(1000.)
                    .truncate()
                    .ml(theme::m(theme::PAD))
                    .text_color(rgb(theme::TEXT_FAINT))
                    .child(title)
                    .into_any_element(),
            );
        }
        shown
    }
}

/// The most characters of a title a header shows.
pub const MAX_SHOWN_TITLE: usize = 80;

/// A title as a header shows it: it comes from a program and is data.
/// Control characters, characters without width and characters that turn
/// the direction of writing fall away, space at the edges too, and what
/// is longer than [`MAX_SHOWN_TITLE`] characters is cut with "…". `None`
/// if nothing is left.
pub fn shown_title(title: &str) -> Option<String> {
    let kept: String = title
        .chars()
        .filter(|character| !mimir_core::pane_name::is_refused(*character))
        .collect();
    let kept = kept.trim();
    if kept.is_empty() {
        return None;
    }
    if kept.chars().count() <= MAX_SHOWN_TITLE {
        return Some(kept.to_owned());
    }
    let mut cut: String = kept.chars().take(MAX_SHOWN_TITLE - 1).collect();
    cut.truncate(cut.trim_end().len());
    cut.push('…');
    Some(cut)
}

/// The name of the product of an agent, as the header shows it.
fn agent_product(kind: mimir_proto::AgentKind) -> String {
    match kind {
        mimir_proto::AgentKind::ClaudeCode => t!("agent_panel.kind_claude_code").into_owned(),
        mimir_proto::AgentKind::OpenCode => t!("agent_panel.kind_open_code").into_owned(),
    }
}

/// How a button of a header looks right now.
#[derive(Clone, Copy)]
struct ButtonLook {
    /// Whether its pane has the keyboard.
    on_active: bool,
    /// Whether the pointer is over it.
    hovered: bool,
    /// Whether its pane has the room of all panes.
    zoomed: bool,
    /// Whether the agent panel is out for its pane.
    agent_out: bool,
}

/// Paints a button of a header: a small sign made of lines, on the colour
/// of the header so that a long title does not show through.
///
/// The button for the agent panel is the one that needs a word. Its sign is
/// the window in small, a frame with the panel as a column at its right,
/// and nobody has learnt that sign elsewhere the way the signs for
/// splitting and closing are learnt; so the word of the panel stands behind
/// it, in the type of the title. Whether the panel is out is told by the
/// sign and not by a colour: the column is a line while the panel is put
/// away, and filled while it is out for this pane. Then the sign and the
/// word are as bright as text that is read, the way the header of the pane
/// with the keyboard is. No lamp is lit for it: nothing waits and nothing
/// failed.
fn paint_button(
    button: HeaderButton,
    place: Bounds<Pixels>,
    look: ButtonLook,
    scale: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let ground = match (look.hovered, look.on_active) {
        (true, _) => theme::LINE,
        (false, true) => HEADER_ACTIVE,
        (false, false) => HEADER_INACTIVE,
    };
    let out = button == HeaderButton::AgentPanel && look.agent_out;
    let ink = rgb(if look.hovered || out {
        theme::TEXT
    } else {
        theme::TEXT_MUTED
    });
    window.paint_quad(fill(place, rgb(ground)));
    // The sign stands in the middle of a square at the left end of the
    // button. For every button but the one with a word that is the button.
    let square = f32::from(theme::raster(BUTTON_WIDTH, scale)).min(f32::from(place.size.width));
    let centre = point(place.left() + px(square / 2.), place.center().y);
    // The signs grow with the text, in whole pixels so that their lines
    // stay sharp.
    let frame = |width: f32, height: f32| {
        let (width, height) = (
            f32::from(theme::raster(width, scale)),
            f32::from(theme::raster(height, scale)),
        );
        Bounds::new(
            point(centre.x - px(width / 2.), centre.y - px(height / 2.)),
            size(px(width), px(height)),
        )
    };
    let line = px(1.);
    // A sign or a word in the type of the title, its line on the middle of
    // the button: from `left` on, or around the middle of the sign's
    // square without one.
    let write = |text: SharedString, left: Option<Pixels>, window: &mut Window, cx: &mut App| {
        let run = TextRun {
            len: text.len(),
            font: font(theme::MONO_FONT),
            color: ink.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let font_size = px(theme::TEXT_SIZE * scale);
        let shaped = window
            .text_system()
            .shape_line(text, font_size, &[run], None);
        let line_height = theme::raster(theme::TEXT_LINE, scale);
        let left = left.unwrap_or(centre.x - shaped.width / 2.);
        let origin = point(left, centre.y - line_height / 2.);
        let _ = shaped.paint(origin, line_height, TextAlign::Left, None, window, cx);
    };
    match button {
        HeaderButton::AgentPanel => {
            let frame = frame(SIGN.0, SIGN.1);
            window.paint_quad(outline(frame, ink, BorderStyle::Solid));
            // The panel in the sign: a third of the frame, at its right.
            let column = (frame.size.width / 3.).round();
            let width = if out { column } else { line };
            let panel = Bounds::new(
                point(frame.right() - column, frame.top()),
                size(width, frame.size.height),
            );
            window.paint_quad(fill(panel, ink));
            // The word starts where the square of the sign ends: as far
            // from the sign as the sign is from the edge of the button.
            let word = SharedString::from(t!("pane.agent_panel").into_owned());
            write(word, Some(place.left() + px(square)), window, cx);
        }
        HeaderButton::SplitRight => {
            let frame = frame(12., 10.);
            window.paint_quad(outline(frame, ink, BorderStyle::Solid));
            let middle = Bounds::new(
                point(centre.x - line / 2., frame.top()),
                size(line, frame.size.height),
            );
            window.paint_quad(fill(middle, ink));
        }
        HeaderButton::SplitDown => {
            let frame = frame(12., 10.);
            window.paint_quad(outline(frame, ink, BorderStyle::Solid));
            let middle = Bounds::new(
                point(frame.left(), centre.y - line / 2.),
                size(frame.size.width, line),
            );
            window.paint_quad(fill(middle, ink));
        }
        // A pane that has all the room shows the smaller frame it goes
        // back to.
        HeaderButton::Zoom if look.zoomed => {
            window.paint_quad(outline(frame(8., 6.), ink, BorderStyle::Solid));
        }
        HeaderButton::Zoom => {
            window.paint_quad(outline(frame(12., 10.), ink, BorderStyle::Solid));
        }
        HeaderButton::Minimize => {
            let stroke = Bounds::new(
                point(
                    centre.x - theme::raster(5., scale),
                    centre.y + theme::raster(4., scale),
                ),
                size(theme::raster(10., scale), line),
            );
            window.paint_quad(fill(stroke, ink));
        }
        HeaderButton::Close => write(SharedString::from(CLOSE_SIGN), None, window, cx),
    }
}

/// The sign on the button that closes a pane: a multiplication cross.
const CLOSE_SIGN: &str = "\u{d7}";

/// The signs above the digits 1 to 9 on the keyboard layouts that are known
/// here, by a part of the layout's name.
const SHIFTED_DIGITS: [(&str, &str); 2] = [("German", "!\"§$%&/()"), ("English", "!@#$%^&*(")];

/// The digit of a key that was pressed with Shift, from the sign it sent
/// and the name of the keyboard layout. `None` for a layout that is not
/// known: no digit is better than a wrong one.
pub fn digit_of_shifted_key(key: &str, layout: &str) -> Option<usize> {
    let mut signs = key.chars();
    let (sign, None) = (signs.next()?, signs.next()) else {
        return None;
    };
    let (_, row) = SHIFTED_DIGITS
        .iter()
        .find(|(name, _)| layout.contains(name))?;
    Some(row.chars().position(|other| other == sign)? + 1)
}

/// A path as one word for a shell: as it is if it has only plain
/// characters, in single quotes otherwise.
fn shell_word(text: &str) -> String {
    let plain = |character: char| character.is_ascii_alphanumeric() || "/._-+".contains(character);
    if !text.is_empty() && text.chars().all(plain) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// The side across from a side.
fn opposite(edge: Edge) -> Edge {
    match edge {
        Edge::Left => Edge::Right,
        Edge::Right => Edge::Left,
        Edge::Top => Edge::Bottom,
        Edge::Bottom => Edge::Top,
    }
}

/// The name of the tmux session of the pane with this number.
fn session_name(number: u64) -> String {
    mimir_proto::pane_session_name(number)
}

/// The number in a session name of Mimir's making; `None` for any other.
/// Only the name as Mimir writes it: no sign, no zeros in front. The core
/// goes by the same rule.
fn session_number(name: &str) -> Option<u64> {
    mimir_proto::pane_session_number(name)
}

/// Where the name in a header stands: from the padding at its left, as
/// wide as the text is shaped in the type of the header, and no further
/// than the room the buttons (`buttons` wide) leave. `None` for nothing.
fn name_spot(
    header: Bounds<Pixels>,
    heading: &str,
    buttons: f32,
    scale: f32,
    window: &mut Window,
) -> Option<Bounds<Pixels>> {
    if heading.is_empty() {
        return None;
    }
    let run = TextRun {
        len: heading.len(),
        font: font(theme::MONO_FONT),
        color: rgb(theme::TEXT).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(
        SharedString::from(heading.to_owned()),
        px(theme::TEXT_SIZE * scale),
        &[run],
        None,
    );
    let pad = theme::PAD * scale;
    let room = f32::from(header.size.width) - buttons - 2. * pad;
    let width = f32::from(shaped.width).min(room);
    (width > 0.).then(|| {
        Bounds::new(
            point(header.left() + px(pad), header.top()),
            size(px(width), header.size.height),
        )
    })
}

/// The header at the top of a pane, at a text size of this scale: a row of
/// chrome in whole pixels, as the pane lays it out.
fn header_of(pane: Rect, scale: f32) -> Rect {
    Rect {
        height: pane
            .height
            .min(f32::from(theme::raster(HEADER_HEIGHT, scale))),
        ..pane
    }
}

/// A position in the direction of a split: from the left for panes side by
/// side, from the top for panes above each other.
fn along(axis: Axis, position: Point<Pixels>) -> f32 {
    match axis {
        Axis::Row => position.x.into(),
        Axis::Column => position.y.into(),
    }
}

/// Whether the pointer has left the place where the button went down by
/// more than a click allows.
fn has_left(pressed: Point<Pixels>, position: Point<Pixels>) -> bool {
    let across = f32::from(position.x - pressed.x);
    let down = f32::from(position.y - pressed.y);
    across.hypot(down) > DRAG_DISTANCE
}

/// The pointer shape over the border between the children of a split.
fn resize_cursor(axis: Axis) -> CursorStyle {
    match axis {
        Axis::Row => CursorStyle::ResizeColumn,
        Axis::Column => CursorStyle::ResizeRow,
    }
}

fn to_rect(bounds: Bounds<Pixels>) -> Rect {
    Rect {
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        width: bounds.size.width.into(),
        height: bounds.size.height.into(),
    }
}

fn to_bounds(rect: Rect) -> Bounds<Pixels> {
    Bounds::new(
        point(px(rect.x), px(rect.y)),
        size(px(rect.width), px(rect.height)),
    )
}

impl Focusable for Workspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoomed = self.zoomed.and_then(|id| Some((id, self.panes.get(&id)?)));
        let panes = match (zoomed, self.tree.root()) {
            (Some((id, pane)), _) => self.render_pane(id, pane, cx),
            (None, Some(root)) => self.render_node(root, cx),
            // Every pane is put away: say where they are.
            (None, None) if !self.minimized.is_empty() => div()
                .debug_selector(|| "all-minimised".into())
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(theme::m(theme::PAD))
                .bg(rgb(theme::GROUND))
                .text_color(rgb(theme::TEXT_FAINT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                .child(t!("workspace.all_minimised").into_owned())
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };
        // The arranger comes after the panes, so that it lies over them.
        let arrangement = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .child(panes)
            .child(Arranger { view: cx.entity() });
        // A page takes the place of the panes while it is shown.
        let kept = |page: &Option<(Entity<SshPage>, Subscription)>| {
            page.as_ref()
                .map(|(page, _)| page.clone().into_any_element())
        };
        let page = if let Some((page, _)) = &self.settings {
            Some(page.clone().into_any_element())
        } else if let Some((page, _)) = &self.ai {
            Some(page.clone().into_any_element())
        } else if let Some((page, _)) = &self.vault {
            Some(page.clone().into_any_element())
        } else if let Some((page, _)) = &self.hooks {
            Some(page.clone().into_any_element())
        } else if let Some((page, _)) = &self.overview {
            Some(page.clone().into_any_element())
        } else if let Some((page, _)) = &self.record {
            Some(page.clone().into_any_element())
        } else if let Some((page, _)) = &self.known_hosts {
            Some(page.clone().into_any_element())
        } else if let Some((page, _)) = &self.past.page {
            Some(page.clone().into_any_element())
        } else if self.ssh_shown {
            kept(&self.ssh)
        } else if self.audit_shown {
            self.audit
                .as_ref()
                .map(|(page, _)| page.clone().into_any_element())
        } else {
            None
        };
        // The agent panel stands at the right of the panes, or the inbox
        // in its place. A page takes the place of the panes and of what
        // belongs to them.
        let agent_panel = (self.agent_shown && page.is_none()).then(|| {
            // Held to the window that is there now, whatever the user chose
            // in the window that was there then.
            let width = self.agent_width_in(f32::from(window.viewport_size().width));
            let shown = if self.inbox_shown {
                self.inbox.clone().into_any_element()
            } else {
                self.agent_panel.clone().into_any_element()
            };
            div().flex_none().w(px(width)).h_full().child(shown)
        });
        let main = match page {
            Some(page) => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(page)
                .into_any_element(),
            None => arrangement.into_any_element(),
        };
        // The sidebar stands left of the panes; put away, it leaves them
        // its room.
        let beside = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .children(self.sidebar_shown.then(|| self.sidebar.clone()))
            .child(main)
            .children(agent_panel);
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::split_right))
            .on_action(cx.listener(Self::split_down))
            .on_action(cx.listener(Self::close_active))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_agent_panel))
            .on_action(cx.listener(Self::minimize_active))
            .on_action(cx.listener(Self::restore_last))
            .on_action(cx.listener(Self::zoom_active))
            .on_action(cx.listener(Self::rename_active))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::open_ssh))
            .on_action(cx.listener(Self::open_audit))
            .on_action(cx.listener(Self::open_vault))
            .on_action(cx.listener(Self::open_sessions))
            .on_action(cx.listener(Self::toggle_isolation))
            .on_action(cx.listener(Self::toggle_auto_mode))
            .on_action(cx.listener(Self::end_all_auto_mode))
            .on_action(cx.listener(Self::show_active_record))
            .on_action(cx.listener(Self::allow_ai))
            .on_action(cx.listener(Self::refuse_ai))
            .on_action(cx.listener(Self::show_questions))
            .on_action(cx.listener(Self::close_message))
            .on_action(cx.listener(|this, _: &Pane1, window, cx| this.go_to_digit(1, window, cx)))
            .on_action(cx.listener(|this, _: &Pane2, window, cx| this.go_to_digit(2, window, cx)))
            .on_action(cx.listener(|this, _: &Pane3, window, cx| this.go_to_digit(3, window, cx)))
            .on_action(cx.listener(|this, _: &Pane4, window, cx| this.go_to_digit(4, window, cx)))
            .on_action(cx.listener(|this, _: &Pane5, window, cx| this.go_to_digit(5, window, cx)))
            .on_action(cx.listener(|this, _: &Pane6, window, cx| this.go_to_digit(6, window, cx)))
            .on_action(cx.listener(|this, _: &Pane7, window, cx| this.go_to_digit(7, window, cx)))
            .on_action(cx.listener(|this, _: &Pane8, window, cx| this.go_to_digit(8, window, cx)))
            .on_action(cx.listener(|this, _: &Pane9, window, cx| this.go_to_digit(9, window, cx)))
            .on_action(cx.listener(Self::focus_left))
            .on_action(cx.listener(Self::focus_right))
            .on_action(cx.listener(Self::focus_up))
            .on_action(cx.listener(Self::focus_down))
            .on_action(cx.listener(Self::next_agent))
            .on_action(cx.listener(Self::previous_agent))
            .capture_key_down(cx.listener(Self::cancel_on_escape))
            // Where the window would show what lies behind it, its whole
            // ground is painted; and the strip of the agents stands first,
            // in the place of the system's bar or under it (`titlebar`).
            .when(self.paints_ground(window), |window_root| {
                window_root.bg(rgb(theme::GROUND))
            })
            .children(self.window_strip(window, cx))
            .children(self.developer_mark().map(|mark| {
                // While the developer mode is on, the top of the window says
                // so, always in the same place.
                div()
                    .debug_selector(|| "developer-mark".into())
                    .flex_shrink_0()
                    .px(theme::m(theme::PAD))
                    .py(theme::m(theme::PAD_SMALL))
                    .border_b_1()
                    .border_color(rgb(theme::LINE))
                    .bg(rgb(theme::SURFACE_RAISED))
                    .text_color(rgb(theme::TEXT))
                    .font_family(theme::PROSE_FONT)
                    .text_size(theme::m(theme::PROSE_SIZE))
                    .line_height(theme::m(theme::PROSE_LINE))
                    .child(mark)
            }))
            .child(beside)
            .children(self.question_bar(window, cx))
            .children(self.lift_bar(window, cx))
            .children(self.preset_bar(window, cx))
            .children(self.tmux_offer_bar(window, cx))
            .children(self.ssh_key_bar(cx))
            .children(self.connection_test_bar(cx))
            // What the window says, below what it asks (`said`).
            .children(self.said_bars(cx))
            // Last, over everything: the edges of a window whose bar Mimir
            // draws (`titlebar`).
            .children(self.window_edges(window, cx))
    }
}

/// Lies over the panes and takes the pointer for what arranges them: the
/// borders between panes and their headers. It paints nothing but the mark
/// where a dragged pane would go. Its listeners are window-wide, so a drag
/// goes on wherever the pointer is.
struct Arranger {
    view: Entity<Workspace>,
}

/// What a press of the left button takes hold of.
#[derive(Clone, Copy)]
enum Grip {
    /// A pane, by its header.
    Pane(PaneId),
    Border(Border<PaneId>),
    /// The edge between the sidebar and the panes.
    Sidebar,
    /// A button in the header of a pane.
    Button(PaneId, HeaderButton),
    /// The name in the header of a pane: a click opens the field for it,
    /// a drag moves the pane as from anywhere in the header.
    Name(PaneId),
    /// The edge between the panes and the agent panel.
    AgentEdge,
}

struct ArrangerPrepaint {
    /// Where the pointer takes hold of what.
    grips: Vec<(Grip, Hitbox)>,
    /// The buttons of the headers, to be painted.
    buttons: Vec<(PaneId, HeaderButton, Bounds<Pixels>)>,
}

impl Element for Arranger {
    type RequestLayoutState = ();
    type PrepaintState = ArrangerPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Covers the room of the panes and takes none of it.
        let mut style = Style {
            position: Position::Absolute,
            ..Style::default()
        };
        style.inset.top = px(0.).into();
        style.inset.left = px(0.).into();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // Hands the room to the workspace without `cx.notify()`: this
        // records where the panes are, it does not change what is shown.
        let (headers, borders, sidebar, naming, scale) = self.view.update(cx, |workspace, _| {
            workspace.room = Some(bounds);
            (
                workspace
                    .headers()
                    .into_iter()
                    .map(|(pane, header)| {
                        (
                            pane,
                            header,
                            workspace.has_agent_action(pane),
                            workspace.pane_heading(pane).unwrap_or_default(),
                            workspace.steadfast_width(pane),
                            workspace.quiet_word_width(pane),
                        )
                    })
                    .collect::<Vec<_>>(),
                workspace.borders(),
                workspace.sidebar_shown,
                workspace.naming.as_ref().map(|naming| naming.pane),
                workspace.scale(),
            )
        });
        let mut grips = Vec::with_capacity(headers.len() + borders.len());
        let mut buttons = Vec::new();
        let mut spots = Vec::new();
        for (pane, header, agent, heading, steadfast, quiet) in headers {
            let shown = header_buttons(to_rect(header), scale, agent, steadfast);
            // The header in which a pane is being named is the field's:
            // a press there places the cursor and moves no pane.
            if naming != Some(pane) {
                let hitbox = window.insert_hitbox(header, HitboxBehavior::Normal);
                grips.push((Grip::Pane(pane), hitbox));
                // The name: where its text stands, as far as the header
                // leaves it room before the buttons and the tags that never
                // give way.
                let used: f32 = shown.iter().map(|(_, place)| place.width).sum::<f32>()
                    + (steadfast + quiet) * scale;
                if let Some(spot) = name_spot(header, &heading, used, scale, window) {
                    let hitbox = window.insert_hitbox(spot, HitboxBehavior::Normal);
                    grips.push((Grip::Name(pane), hitbox));
                    spots.push((pane, spot));
                }
            }
            // The buttons lie over the header and keep a press from it.
            for (button, place) in shown {
                let hitbox =
                    window.insert_hitbox(to_bounds(place), HitboxBehavior::BlockMouseExceptScroll);
                grips.push((Grip::Button(pane, button), hitbox));
                buttons.push((pane, button, to_bounds(place)));
            }
        }
        // A later hitbox lies over an earlier one: a border takes the
        // pointer from a header it crosses.
        for border in borders {
            let area = to_bounds(border.grip(GRIP_WIDTH));
            // The area reaches into the panes on both sides. There it keeps
            // a press from them, but the wheel still scrolls them.
            let hitbox = window.insert_hitbox(area, HitboxBehavior::BlockMouseExceptScroll);
            grips.push((Grip::Border(border), hitbox));
        }
        // The edge of the sidebar is the left edge of this room. Its area
        // reaches into the sidebar and into the panes like a border's.
        if sidebar {
            let area = Bounds::new(
                point(bounds.left() - px(GRIP_WIDTH / 2.), bounds.top()),
                size(px(GRIP_WIDTH), bounds.size.height),
            );
            let hitbox = window.insert_hitbox(area, HitboxBehavior::BlockMouseExceptScroll);
            grips.push((Grip::Sidebar, hitbox));
        }
        // The edge of the agent panel is the right edge of this room. Its
        // area reaches into the panes and into the panel like a border's,
        // and lies over everything else here: it is the last.
        if self.view.read(cx).agent_shown {
            let area = Bounds::new(
                point(bounds.right() - px(GRIP_WIDTH / 2.), bounds.top()),
                size(px(GRIP_WIDTH), bounds.size.height),
            );
            let hitbox = window.insert_hitbox(area, HitboxBehavior::BlockMouseExceptScroll);
            grips.push((Grip::AgentEdge, hitbox));
        }
        self.view
            .update(cx, |workspace, _| workspace.name_spots = spots);
        ArrangerPrepaint { grips, buttons }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (drop_zone, drag_cursor, active, zoomed, hovered, scale) = {
            let workspace = self.view.read(cx);
            (
                workspace.drop_zone(),
                workspace.drag_cursor(),
                workspace.active,
                workspace.zoomed,
                workspace.hovered,
                workspace.scale(),
            )
        };
        let agent_out = {
            let workspace = self.view.read(cx);
            // The inbox in the place of the panel is no panel for a pane.
            workspace.agent_shown && !workspace.inbox_shown
        };
        for (pane, button, place) in &prepaint.buttons {
            let look = ButtonLook {
                on_active: active == Some(*pane),
                hovered: hovered == Some((*pane, *button)),
                zoomed: zoomed == Some(*pane),
                // The panel is for the pane with the keyboard.
                agent_out: agent_out && active == Some(*pane),
            };
            paint_button(*button, *place, look, scale, window, cx);
        }
        // The button under the pointer says what it does, and for the pane
        // with the keyboard the keys that do the same. Not while something
        // is dragged: the pointer is on its way elsewhere then.
        let mut buttons = prepaint.buttons.iter();
        let pointed = buttons.find(|(pane, button, _)| hovered == Some((*pane, *button)));
        if let Some((pane, button, place)) = pointed.filter(|_| drag_cursor.is_none()) {
            let with_keys = active == Some(*pane);
            button_hint::paint(*button, with_keys, *place, bounds, scale, window, cx);
        }
        if let Some(drop_zone) = drop_zone {
            window.paint_quad(fill(drop_zone, rgba(DROP_ZONE)));
        }
        for (grip, hitbox) in &prepaint.grips {
            match grip {
                Grip::AgentEdge => window.set_cursor_style(resize_cursor(Axis::Row), hitbox),
                Grip::Border(border) => {
                    window.set_cursor_style(resize_cursor(border.edge.axis()), hitbox)
                }
                Grip::Sidebar => window.set_cursor_style(resize_cursor(Axis::Row), hitbox),
                Grip::Button(..) => window.set_cursor_style(CursorStyle::PointingHand, hitbox),
                // The name says that it can be clicked: the pointer, and a
                // faint line under it while the pointer rests there.
                Grip::Name(_) => {
                    window.set_cursor_style(CursorStyle::PointingHand, hitbox);
                    if hitbox.is_hovered(window) && drag_cursor.is_none() {
                        let line = Bounds::new(
                            point(
                                hitbox.bounds.left(),
                                hitbox.bounds.bottom() - px(4. * scale),
                            ),
                            size(hitbox.bounds.size.width, px(1.)),
                        );
                        window.paint_quad(fill(line, rgb(theme::TEXT_FAINT)));
                    }
                }
                Grip::Pane(_) => {}
            }
        }
        // During a drag the pointer leaves the border or the header it
        // started on and still shows what it is doing.
        if let Some(drag_cursor) = drag_cursor {
            window.set_window_cursor_style(drag_cursor);
        }

        // Mouse listeners are window-wide and live for one frame. This
        // element is painted last, so it hears of a press first.
        window.on_mouse_event({
            let view = self.view.clone();
            let grips = prepaint.grips.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if event.button != MouseButton::Left {
                    return;
                }
                // At most one is hovered: a border keeps the pointer from
                // everything under it.
                let pressed = grips.iter().find(|(_, hitbox)| hitbox.is_hovered(window));
                let Some((grip, _)) = pressed else {
                    return;
                };
                // The edge of the agent panel reaches into the panel, and
                // the panel is painted after this element: it would hear
                // of a press there first, take it for a click into itself
                // and take the keyboard. So a press on that edge is taken
                // on its way down, before anything else hears of it.
                // Every other press is taken on its way up, as ever.
                let early = matches!(grip, Grip::AgentEdge);
                if early != (phase == DispatchPhase::Capture) {
                    return;
                }
                view.update(cx, |workspace, cx| match *grip {
                    // The second press of a double click.
                    Grip::Pane(pane) if event.click_count >= 2 => {
                        workspace.toggle_zoom(pane, window, cx)
                    }
                    Grip::Pane(pane) | Grip::Name(pane) => {
                        workspace.press_header(pane, event.position, window, cx)
                    }
                    Grip::Button(pane, button) => workspace.press_button(pane, button, window, cx),
                    Grip::AgentEdge => workspace.grab_agent_edge(event.position, window, cx),
                    Grip::Border(border) => {
                        workspace.grab_border(border.pane, border.edge, event.position, cx)
                    }
                    Grip::Sidebar => workspace.grab_sidebar(event.position, cx),
                });
                // The press is taken: no pane starts to select, and the
                // workspace does not take the keyboard from the active pane.
                cx.stop_propagation();
            }
        });
        window.on_mouse_event({
            let view = self.view.clone();
            let grips = prepaint.grips.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                // The button under the pointer shows that it is.
                let over = grips.iter().find_map(|(grip, hitbox)| match grip {
                    Grip::Button(pane, button) if hitbox.is_hovered(window) => {
                        Some((*pane, *button))
                    }
                    _ => None,
                });
                view.update(cx, |workspace, cx| workspace.hover_button(over, cx));
                // No hitbox test from here on: a drag goes on outside the
                // panes and the window. Pointer capture does not help, the
                // hitboxes are new in every frame.
                if view.read(cx).drag.is_none() {
                    return;
                }
                view.update(cx, |workspace, cx| {
                    if event.pressed_button == Some(MouseButton::Left) {
                        workspace.pointer_moved(event.position, cx);
                    } else {
                        workspace.release_missed(cx);
                    }
                });
            }
        });
        window.on_mouse_event({
            let view = self.view.clone();
            move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    view.update(cx, |workspace, cx| {
                        workspace.pointer_released(event.position, window, cx)
                    });
                }
            }
        });
    }
}

/// What the core said Mimir holds in the system's keyring, as the settings
/// page lists it: one line an entry, by the name of its profile and what
/// of it, never a value. `None` for an answer that is no such list.
///
/// An entry under Mimir's mark that belongs to no profile listed here (a
/// profile that is gone, or something another program put there under the
/// same mark) is named as that, with the label the keyring gives it: the
/// list hides nothing that is there.
fn keyring_held(
    response: &Response,
    profiles: &[mimir_proto::ssh::SshProfile],
) -> Option<KeyringHeld> {
    let Response::KeyringEntries {
        status,
        owner,
        entries,
    } = response
    else {
        return None;
    };
    let line = |entry: &mimir_proto::KeyringEntry| {
        let of_profile = entry.secret.as_ref().and_then(|secret| {
            profiles
                .iter()
                .find(|profile| profile.id == secret.profile)
                .map(|profile| {
                    let host = profile
                        .jumps
                        .iter()
                        .find(|jump| secret.slot.jump() == Some(jump.slot));
                    (
                        profile.name.clone(),
                        secret.slot,
                        host.map(|jump| jump.host.clone()),
                    )
                })
        });
        match of_profile {
            Some((name, SecretSlot::Login, _)) => {
                t!("settings.keyring_entry_login", name = name).into_owned()
            }
            // One of several jump hosts says which: by its host, or by its
            // place where the profile has no jump host there any more.
            Some((name, SecretSlot::Hop(_), Some(host))) => {
                let host = crate::ai_page::as_data(&host);
                t!("settings.keyring_entry_hop", name = name, host = host).into_owned()
            }
            Some((name, SecretSlot::Hop(place), None)) => {
                t!("settings.keyring_entry_hop", name = name, host = place).into_owned()
            }
            Some((name, SecretSlot::Jump, _)) => {
                t!("settings.keyring_entry_jump", name = name).into_owned()
            }
            None if entry.label.is_empty() => t!("settings.keyring_entry_unnamed").into_owned(),
            None => t!("settings.keyring_entry_other", label = entry.label.clone()).into_owned(),
        }
    };
    let owner = owner
        .as_ref()
        .map(|owner| crate::keyring_words::owner_text(owner, &rust_i18n::locale()));
    Some(match status {
        mimir_proto::KeyringStatus::Absent => KeyringHeld::Absent,
        mimir_proto::KeyringStatus::Unreachable => KeyringHeld::Unreachable,
        mimir_proto::KeyringStatus::Refused => {
            owner.map_or(KeyringHeld::Unreachable, KeyringHeld::Refused)
        }
        mimir_proto::KeyringStatus::Reachable => KeyringHeld::Entries {
            by: owner,
            entries: entries.iter().map(line).collect(),
        },
    })
}

/// The secrets the system's keyring holds for profiles that name it as
/// their source. What it holds for a profile that names the vault is not
/// that profile's kept secret: such a profile never reads it.
fn kept_in_keyring(
    response: &Response,
    profiles: &[mimir_proto::ssh::SshProfile],
) -> Vec<mimir_proto::KeptSecret> {
    let Response::KeyringEntries { entries, .. } = response else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| entry.secret.clone())
        .filter(|secret| {
            profiles.iter().any(|profile| {
                profile.id == secret.profile && profile.secret_source.as_deref() == Some("keyring")
            })
        })
        .collect()
}

/// What the window says after an import from the old Mimir: what came of
/// the profiles, then what came of the known hosts, each from its parts
/// that are not zero (`crate::import_words`), and that nothing new was
/// found where nothing came of either. No key is in it. The second value
/// says whether something went wrong: then it is said as a failure.
/// `None` where the core said nothing about either.
fn import_outcome(profiles: &Response, hosts: &Response, locale: &str) -> (Option<String>, bool) {
    use crate::import_words::{hosts_said, import_said, profiles_said, HostCounts, ProfileCounts};
    let profile_counts = match profiles {
        Response::ProfilesImported {
            added,
            known,
            skipped,
            ..
        } => Some(ProfileCounts {
            added: *added,
            known: *known,
            skipped: *skipped,
        }),
        _ => None,
    };
    let profiles_failed = match profiles {
        Response::Error { message, .. } => {
            Some(t!("notice.import_failed", reason = message, locale = locale).into_owned())
        }
        _ => None,
    };
    let host_counts = match hosts {
        Response::KnownHostsImported {
            taken,
            taken_hashed,
            known,
            conflicts,
            conflicts_hashed,
            markers,
            skipped,
        } => Some(HostCounts {
            taken,
            taken_hashed: *taken_hashed,
            known: *known,
            conflicts,
            conflicts_hashed: *conflicts_hashed,
            markers: *markers,
            skipped: *skipped,
        }),
        _ => None,
    };
    let hosts_failed = match hosts {
        Response::Error { message, .. } => Some(
            t!(
                "known_hosts.import_failed",
                reason = message,
                locale = locale
            )
            .into_owned(),
        ),
        _ => None,
    };
    let failed = profiles_failed.is_some();
    // Both were answered: one sentence for both, or that nothing new was
    // found.
    if profile_counts.is_some() && hosts_failed.is_none() {
        return (
            Some(import_said(profile_counts, host_counts, locale)),
            false,
        );
    }
    // Something went wrong or was not answered: what is known, in order.
    let said: Vec<String> = [
        profiles_failed,
        profile_counts.and_then(|counts| profiles_said(counts, locale)),
        host_counts.and_then(|counts| hosts_said(counts, locale)),
        hosts_failed,
    ]
    .into_iter()
    .flatten()
    .collect();
    ((!said.is_empty()).then(|| said.join(" ")), failed)
}
