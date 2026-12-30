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
//! leads to the inbox; otherwise it is dark and says that nobody waits. Its
//! words are never cut: in a sidebar too narrow for all of them it says the
//! same in fewer, and the number of agents that wait is what it gives up
//! last ([`lamp_text_at`]). Below it are the hosts, their directories and
//! the agents in them, and after them the SSH profiles nothing of which is
//! open. A group can be folded away, but nothing that waits can be hidden
//! that way: a folded group lights a small lamp of its own with the number
//! of agents that wait in it.
//!
//! Painting and the keyboard walk the same list, [`visible_lines`], so the
//! cursor can only be on something that is shown.
//!
//! # Profiles nothing of which is open
//!
//! An SSH profile without a pane and without a session is no host yet: it
//! is a place one can go to. Such profiles stand after the hosts, in the
//! order the owner gives them.
//!
//! ```text
//!  build              ⬚ 2     a host: a heading over its rows
//! 3    zsh
//!                             room, so that what follows is not read as
//!                             part of the host above
//!  ╌ staging                  such a profile: its mark, then its name
//!  ╌ ops@backup    connect    what a click does, where the pointer rests
//!                             or the keyboard is
//! ```
//!
//! - **It is told from a host by its shape.** A host is a bare name over
//!   its rows. Such a profile has a mark where that name would start,
//!   [`PROFILE_MARK`], a line in dashes. What is not there is drawn in
//!   dots or dashes here: a pane that is not shown as its outline in dots,
//!   a line to a host that is not connected in dashes. The name starts a
//!   step further in. Such a profile has no digit and no state, is never
//!   the active pane, and no lamp is lit for it. Colour comes second: at
//!   rest the name is as bright as that of a host, because it is read to
//!   be chosen; where the pointer rests or the keyboard is it brightens,
//!   which the name of a host does not.
//! - **Choosing it connects, and nothing else does.** Enter or a click asks
//!   the owner for a pane on its host, once per press. The pointer resting
//!   on it and the keyboard coming to it or passing over it ask for
//!   nothing. The line says in words what choosing it does, where the
//!   pointer rests or the keyboard is. Those words are what gives way in a
//!   narrow sidebar; the name is cut last, and with a sign.
//! - **Nothing on it can be lost.** There is nothing to end and nothing to
//!   delete: Delete and a right click do nothing on it. The line stays
//!   until the owner takes it away, and is never switched off; while the
//!   pane is on its way the owner may hand the profile over again.
//! - **Without such profiles nothing stands for them.** They have no
//!   heading either: the mark and the room above the first of them set
//!   them apart, and a heading would be one more line that says nothing
//!   the lines do not say themselves.
//!
//! # Sessions without a pane
//!
//! A session on a host that no pane shows is not lost: it has a line under
//! the panes of its host, and the host says how many there are, folded or
//! not. This machine is such a host too: its sessions on Mimir's own tmux
//! server have no profile, and their short names are shown whole.
//!
//! ```text
//!  build              ⬚ 2     the host: the mark and the number
//! 3    zsh                    a pane, with its digit
//!    ⬚ runs without… 89ab     a session: mark, words, the end of its name
//!      End the session,       the answer, only while the user has asked
//!      its program ends       for it
//!    ⬚ runs without… c3f0
//! ```
//!
//! - **It is not a pane, and looks like none.** It has no digit and is
//!   never the active pane. Its mark is the outline of a pane in dots,
//!   where a pane would be; no state of an agent has that shape. Its words
//!   say what it is, and they are the part that gives way in a narrow
//!   sidebar: the end of the name, which tells the sessions of a host
//!   apart, is never cut. No lamp is lit for it; nobody waits and nothing
//!   has failed.
//! - **Choosing it opens it.** Enter or a click asks the owner for a pane
//!   that shows the session.
//! - **Ending it takes two steps on purpose,** because the program in it
//!   ends. Delete or a right click on the session puts the answer that
//!   ends it under its line, in words that are never cut short. The cursor
//!   stays on the session, where Enter still opens it. Only Enter or a
//!   click on the answer itself ends the session. Everything else takes
//!   the answer away again: Escape, a second right click, the cursor or a
//!   click elsewhere, the keyboard leaving the sidebar, the session going
//!   away.
//! - **The answer is given once, and nothing moves when it is.** The owner
//!   is asked to end the session, and the answer stays where it is, faint
//!   and not to be chosen again, until the session leaves the list or the
//!   user turns away. A key that is held down or a double click ends
//!   nothing else and opens nothing.
//!
//! # Folders
//!
//! A folder is a place to sort panes, nothing more. The owner sorts panes
//! by project with them: the folders stand at the top of the list, in
//! their order, each a heading with its mark, its name and how many panes
//! it holds, and its panes under it, a step in. A pane in a folder carries
//! the name of its host at its end, as it does not stand under its host.
//! The panes in no folder stand under their hosts as before. The digits
//! run through the list in the order it shows.
//!
//! ```text
//!  ▭ mimir           2   a folder: mark, name, how many panes
//! 1    ○ manager  CC · working  tx  pi5
//! 2    ○ build    CC · 3 subagents  pi5
//!  ▭ notes        empty  a folder without panes
//!  pi5                   the host, with the panes in no folder
//! 3    zsh
//! ```
//!
//! - **Made, named and ordered in the list itself.** "+ Folder" in the
//!   first row and "Into a new folder" under a pane open a field in the
//!   list for the name (Enter keeps, Escape drops; an empty name makes no
//!   folder). A click on a folder's name, or "Rename" under it, opens the
//!   same field with its name. Under a folder (right click, Shift+F10)
//!   stand "Rename", "Move up", "Move down" and "Remove"; under a pane the
//!   folders it can go into and "Out of the folder". These lines are lines
//!   of the list like the answer under a session: the cursor walks over
//!   them, Enter or a click chooses, Escape or leaving takes them away.
//! - **Removing takes two steps and never closes a pane.** "Remove" (or
//!   Delete on the folder) puts "Remove the folder? Its panes stay open."
//!   under it; only choosing that removes it, and its panes go back under
//!   their hosts.
//! - **Folding a folder hides nothing that waits**, as for a host.
//! - **Rows are dragged with the pointer.** A pane's row dragged onto a
//!   folder (its heading or a row in it) goes into it, onto the rest of the
//!   list out of its folder; a folder's heading dragged among the folders
//!   takes the place over whose middle it is let go. A row follows the
//!   pointer only after it has moved a few pixels with the button held:
//!   until then letting go is a click, and on a folder's heading a click
//!   folds it or, on its name, opens the field for the name, both when the
//!   button is let go. While a row is dragged nothing in the list moves: it
//!   stays where it is, faint, a ghost of it follows the pointer, and the
//!   place it would go is marked over the rows. Letting go outside the
//!   list, or Escape, changes nothing. Alt+Up and Alt+Down move the folder
//!   the cursor is on.
//!
//! # The foot: the way to the pages
//!
//! Under the list stand the places of the program: the pages "Overview",
//! "SSH", "Vault", "AI", "Hooks", "Log" and "Settings". They are no lines
//! of the list and
//! do not look like any. The foot is a field divided by hairlines, the way
//! the room of the panes is divided: each part of it stands for something
//! that takes that room.
//!
//! ```text
//! ├──────────────────────┤   the hairline under the list
//! │ Overview             │   the way in: a row of its own across the foot
//! ├──────────┬───────────┤
//! │▌SSH      │ Vault     │   the page that is open: a bar down its entry
//! ├──────────┼───────────┤
//! │ AI     2 │ Hooks     │   two AI clients are connected
//! ├──────────┼───────────┤
//! │ Log      │ Settings  │   a row of their own each where the words of
//! └──────────┴───────────┘   both do not fit ("Einstellungen")
//! ```
//!
//! - **Every entry is the same field.** It is as high as a row of the
//!   list and draws the hairline over itself, and the one at its left
//!   where it stands in the right column. So the hairlines cost no room,
//!   no pixel between two entries is dead to a click, and the hairline
//!   under the list is the first row's own.
//! - **Every word stays whole.** Two entries stand in a row only where the
//!   words of both fit, in the language that is shown ([`foot_plan`]). The
//!   hairline between the columns stands in the middle and gives way to
//!   the side with the longer words. In a sidebar too narrow for that the
//!   entries stand one under the other, and only a word that has no room
//!   in a row of its own is cut, with the sign of a cut. There the hooks
//!   and the log have no row, so that the foot stays at six rows: the
//!   page about AI leads to both, and a key opens the log.
//! - **The overview comes first**, in a row of its own: it is the way in
//!   to all panes and agents, and the foot is never higher than six rows
//!   with it.
//! - **The open page has a shape.** Its entry has a bar down its left
//!   edge, in the colour of text. Colour comes second: the entry is picked
//!   out and its word is bright, as the line of the active pane is. The
//!   pointer brings that brightness to any entry, and never the bar.
//! - **A number is a number.** How many AI clients are connected stands
//!   behind "AI", plain and bright like the numbers in the list above. A
//!   tile is a lamp here, and no lamp is lit for a client. The word for the
//!   number follows where there is room. Room for the number is kept while
//!   nobody is connected, so that the foot does not change its form when
//!   the first client comes.
//! - **Keys where all of them have room.** In a wide sidebar each entry
//!   shows the keys that open its page, faint, each in its cap. Either
//!   every entry that has keys shows them or none does, and never at the
//!   cost of a word. The keys are read from the list of shortcuts.
//! - **Quieter than the list, and lower than it was.** Three rows where
//!   two entries stand in a row, five at most, hairlines included. Nothing
//!   in it is lit.
//! - **Resting on an entry asks for nothing.** A click asks the owner for
//!   the page, once per press; the keyboard does not stop at the sidebar
//!   on the way. Which page is open is the owner's to say
//!   ([`Sidebar::set_open_page`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui::{
    actions, anchored, canvas, deferred, div, img, point, prelude::*, px, rgb, rgba,
    transparent_black, AnyElement, App, Bounds, Context, CursorStyle, DispatchPhase, Div, Entity,
    EventEmitter, FocusHandle, Focusable, Hsla, Image, ImageFormat, KeyBinding, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle,
    SharedString, Stateful, Subscription, Task, Window,
};
use mimir_proto::{PaneId, WaitsFor};
use rust_i18n::t;

use crate::page;
use crate::shortcuts;
use crate::tags::{self, Tag};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{
    m, raster, scale, AgentKind, AgentState, DROP_VEIL, FAILED, GAP, INDENT, LINE, MONO_FONT,
    ON_LAMP, PAD, PAD_SMALL, RADIUS, ROW_HEIGHT, SIDEBAR_MIN_WIDTH, SIDEBAR_WIDTH, SURFACE,
    SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE, TEXT_SMALL, WAITING,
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
        /// Asks whether the session the cursor is on is to be ended.
        AskToEnd,
        /// Takes that question back.
        TakeBack,
        /// Shows what can be done with the pane or the folder the cursor is
        /// on, as lines under it.
        ShowChoices,
        /// Opens the field with the name of the folder the cursor is on.
        RenameFolder,
        /// Moves the folder the cursor is on one place up.
        FolderUp,
        /// Moves the folder the cursor is on one place down.
        FolderDown,
    ]
);

const KEY_CONTEXT: &str = "Sidebar";
/// How thick the outline of the line with the cursor is. Every line keeps
/// room for it, so that nothing moves when the cursor comes.
const OUTLINE: f32 = 1.;

/// Registers the key bindings of the sidebar. They only apply while the
/// sidebar has the keyboard.
pub fn init(cx: &mut App) {
    // The field in which a folder is named.
    crate::text_field::init(cx);
    cx.bind_keys([
        KeyBinding::new("up", MoveUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", MoveDown, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Activate, Some(KEY_CONTEXT)),
        KeyBinding::new("left", Fold, Some(KEY_CONTEXT)),
        KeyBinding::new("right", Unfold, Some(KEY_CONTEXT)),
        KeyBinding::new("delete", AskToEnd, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", TakeBack, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-f10", ShowChoices, Some(KEY_CONTEXT)),
        KeyBinding::new("menu", ShowChoices, Some(KEY_CONTEXT)),
        KeyBinding::new("f2", RenameFolder, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-up", FolderUp, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-down", FolderDown, Some(KEY_CONTEXT)),
    ]);
}

/// Everything the sidebar shows, as its owner knows it. A host is in it
/// once, a directory once per host and a pane once. An SSH profile is in it
/// either as a host or among [`Overview::profiles`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overview {
    pub hosts: Vec<HostGroup>,
    /// The SSH profiles that have no pane and no session without a pane,
    /// in the order they are shown.
    pub profiles: Vec<ProfileRow>,
    /// The folders the user sorts panes into, in their order. They stand
    /// above the hosts; a pane in a folder is in no host's rows.
    pub folders: Vec<FolderGroup>,
}

/// A folder and the panes in it.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderGroup {
    /// The id of the folder, as it is kept.
    pub id: String,
    /// What the user called it.
    pub name: String,
    /// Its panes, each with its host in [`AgentRow::host`].
    pub rows: Vec<AgentRow>,
}

/// An SSH profile nothing of which is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRow {
    /// The id of the profile.
    pub id: String,
    /// What the profile is called: its name, or `user@host`.
    pub label: String,
    /// The profile is a server for maintenance: its line carries the tag
    /// its panes carry (`docs/SPEC.md`, "Wofür ein Profil ist").
    pub server: bool,
}

/// The directories on one host.
#[derive(Debug, Clone, PartialEq)]
pub struct HostGroup {
    pub host: String,
    pub directories: Vec<DirectoryGroup>,
    /// The sessions on this host that run without a pane, in the order of
    /// their names.
    pub without_pane: Vec<SessionRow>,
}

/// A session on a host that no pane shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    /// The id of the SSH profile the session belongs to; empty for a
    /// session on this machine.
    pub profile: String,
    /// The name of the session on the host, e.g. "mimir-0123abcd-0123456789ab",
    /// or on this machine, e.g. "pane-3".
    pub session: String,
}

/// What the host could say of a session that runs without a pane, as the
/// owner hands it to the sidebar ([`Sidebar::set_session_about`]). It does
/// not change what the line of the session stands for: that is the
/// [`SessionRow`] alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionAbout {
    /// The id of the SSH profile of the session, as in [`SessionRow`].
    pub profile: String,
    pub session: String,
    /// What runs in front in the session; plain and short, as the core
    /// checked it.
    pub program: Option<String>,
    /// How long the session has been there, as the owner counts it now.
    pub age: Option<Duration>,
    /// Where its program works, as the owner let it through
    /// (`workspace::branch::shown_directory`).
    pub directory: Option<String>,
    /// A tmux client elsewhere is attached to it.
    pub elsewhere: bool,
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
    /// The name the user gave the pane; else its worktree or branch, where
    /// the core said one; else the title of the pane.
    pub label: String,
    pub agent: Option<AgentKind>,
    /// `None` without an agent.
    pub state: Option<AgentState>,
    /// The tool call that runs right now. Shown only while the agent
    /// works.
    pub tool: Option<ToolCall>,
    /// Whether the pane is out of the arrangement. Choosing its row brings
    /// it back.
    pub minimized: bool,
    /// The digit that, with Ctrl and Shift, gives the keyboard to this
    /// pane: 1 to 9 for the first nine.
    pub digit: Option<u8>,
    /// How many subagents the agent runs and what it waits for.
    pub manager: Manager,
    /// The host of the pane, for a pane in a folder: it does not stand
    /// under its host there. `None` under a host.
    pub host: Option<String>,
    /// The tags beside the label: the agent and what it does, its
    /// subagents, whether the pane is held in a tmux session.
    pub tags: Vec<Tag>,
}

/// How many subagents an agent runs right now and what it waits for, as
/// the core said: what tells a manager that waits for its subagents from
/// an agent that is done or waits for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Manager {
    pub subagents: u32,
    pub waits_for: Option<WaitsFor>,
}

impl Manager {
    /// The two in words, in the language of the interface, e.g. "3
    /// subagents" or "waits for 3 subagents"; nothing if there are no
    /// subagents and the agent waits for nothing.
    pub fn words(self) -> Option<String> {
        manager_words(self, |key| t!(key).into_owned())
    }

    /// [`Manager::words`] in a given language, whatever the language of the
    /// interface is. For tests and tools.
    pub fn words_in(self, locale: &str) -> Option<String> {
        manager_words(self, |key| t!(key, locale = locale).into_owned())
    }
}

/// The words of [`Manager`]. `text` looks up the text of a translation key;
/// the texts name the number themselves, as those of the lamp do.
fn manager_words(manager: Manager, text: impl Fn(&str) -> String) -> Option<String> {
    let number = manager.subagents.to_string();
    let counted = |one: &str, many: &str| {
        let key = if manager.subagents == 1 { one } else { many };
        text(key).replace(LAMP_NUMBER, &number)
    };
    let waits = match manager.waits_for {
        None => None,
        Some(WaitsFor::Permission) => Some(text("manager.waits_for_permission")),
        Some(WaitsFor::Input) => Some(text("manager.waits_for_input")),
        Some(WaitsFor::Subagents) if manager.subagents == 0 => {
            Some(text("manager.waits_for_subagents"))
        }
        // The number is in these words already.
        Some(WaitsFor::Subagents) => {
            return Some(counted(
                "manager.waits_for_subagents_one",
                "manager.waits_for_subagents_many",
            ))
        }
    };
    let count =
        (manager.subagents > 0).then(|| counted("manager.subagents_one", "manager.subagents_many"));
    match (waits, count) {
        (Some(waits), Some(count)) => Some(
            text("manager.both")
                .replace("%{waits}", &waits)
                .replace("%{subagents}", &count),
        ),
        (Some(one), None) | (None, Some(one)) => Some(one),
        (None, None) => None,
    }
}

/// A tool call of an agent that runs: the name of the tool and how long it
/// runs. Never on what it was called: the row is short, and the command
/// belongs to the inbox and the agent panel.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    /// The name of the tool, e.g. `Bash`.
    pub name: String,
    /// How long it runs; `None` if the session names no time for it. Then
    /// the name stands alone.
    pub running_for: Option<Duration>,
}

/// How many agents wait for the user.
pub fn waiting_count(overview: &Overview) -> usize {
    overview
        .hosts
        .iter()
        .flat_map(|host| &host.directories)
        .flat_map(|directory| &directory.rows)
        .chain(overview.folders.iter().flat_map(|folder| &folder.rows))
        .filter(|row| row.state == Some(AgentState::Waiting))
        .count()
}

/// What the lamp row says for a number of agents that wait, where it has
/// room for all its words.
pub fn lamp_text(waiting: usize) -> String {
    match waiting {
        0 => t!("sidebar.waiting_none").into_owned(),
        1 => t!("sidebar.waiting_one").into_owned(),
        count => t!("sidebar.waiting_many", count = count).into_owned(),
    }
}

/// What the lamp row says in a sidebar this wide, in the language of the
/// interface: [`lamp_text`] where that is whole, and the same in fewer
/// words where it is not.
pub fn lamp_text_at(waiting: usize, width: f32) -> String {
    lamp_words(waiting, width, |key| t!(key).into_owned())
}

/// [`lamp_text_at`] in a given language, whatever the language of the
/// interface is. For tests and tools.
pub fn lamp_text_in(waiting: usize, width: f32, locale: &str) -> String {
    lamp_words(waiting, width, |key| t!(key, locale = locale).into_owned())
}

/// The words of the lamp, from the most to the fewest, for no agent that
/// waits, for one and for more. Every form says the same; the shorter ones
/// leave out whom the agents wait for, and then that they are agents.
const LAMP_FORMS: [&[&str]; 3] = [
    // Mimir says what it sees: an agent it does not know may wait.
    &[
        "sidebar.waiting_none",
        "sidebar.waiting_none_seen",
        "sidebar.waiting_none_short",
    ],
    &[
        "sidebar.waiting_one",
        "sidebar.waiting_one_short",
        "sidebar.waiting_one_shortest",
    ],
    &[
        "sidebar.waiting_many",
        "sidebar.waiting_many_short",
        "sidebar.waiting_many_shortest",
    ],
];

/// Where a text of the lamp names the number of agents that wait. The
/// texts name it themselves, so that each language puts it where it
/// belongs.
const LAMP_NUMBER: &str = "%{count}";

/// The longest form of the lamp's words that is whole in a sidebar this
/// wide. `text` looks up the text of a translation key.
///
/// Like the plan of the foot this counts cells and measures nothing. Where
/// agents wait and no form has room, the number stands alone: it is what
/// the lamp is there to say, and no cut may take it. Where nobody waits
/// there is no number, and the shortest form is cut with the sign of a cut.
fn lamp_words(waiting: usize, width: f32, text: impl Fn(&str) -> String) -> String {
    let room = lamp_room(width);
    let number = waiting.to_string();
    let mut shortest = String::new();
    for &key in LAMP_FORMS[waiting.min(2)] {
        let form = text(key).replace(LAMP_NUMBER, &number);
        if cells(&form) * CELL <= room {
            return form;
        }
        shortest = form;
    }
    if waiting > 0 {
        number
    } else {
        shortest
    }
}

/// What the lit tile of the lamp keeps free at both ends of its words, so
/// that they start where the names of the hosts start.
const LAMP_PAD: f32 = PAD - 2. * OUTLINE;

/// How much room the words of the lamp have in a sidebar this wide: what is
/// left after the hairline at the edge of the sidebar, the outline of the
/// cursor and the pixel the tile keeps away from it at both ends, and the
/// room the tile keeps free around its words.
fn lamp_room(width: f32) -> f32 {
    width - GAP - 4. * OUTLINE - 2. * LAMP_PAD
}

/// The mark of a session that runs without a pane: the outline of a pane in
/// dots, where a pane would be. It stands before every such session and,
/// with their number, at their host. Like the marks of [`AgentState`] it is
/// in the terminal's typeface.
const WITHOUT_PANE_MARK: &str = "\u{2b1a}";
/// How many characters of its name the line of a session shows at least.
const TAIL: usize = 4;
/// The mark of an SSH profile nothing of which is open: a line in dashes,
/// because the line to that host is not drawn through. It stands where the
/// name of a host starts, which is what tells such a profile from a host.
/// No state of an agent has that shape, and it is no arrow: nothing moves
/// until the line is chosen. Like the other marks it is in the terminal's
/// typeface.
pub const PROFILE_MARK: &str = "\u{254c}";

/// What the line of a host says about its sessions that run without a
/// pane: their mark and how many there are. Nothing while there are none.
pub fn without_pane_text(sessions: usize) -> Option<String> {
    (sessions > 0).then(|| format!("{WITHOUT_PANE_MARK} {sessions}"))
}

/// The end of the name of a session, which is what its line shows of it:
/// the names Mimir gives are long and start alike. It is as long as it
/// takes to tell the session from the others on its host, four characters
/// at least, and a shorter name whole.
pub fn session_tail(session: &str, on_host: &[SessionRow]) -> String {
    let whole = session.chars().count();
    let mut shown = TAIL.min(whole);
    while shown < whole
        && on_host.iter().any(|other| {
            other.session != session && other.session.ends_with(end_of(session, shown))
        })
    {
        shown += 1;
    }
    end_of(session, shown).to_owned()
}

/// The last characters of a name, or all of it if it has no more.
fn end_of(name: &str, characters: usize) -> &str {
    let skipped = name.chars().count().saturating_sub(characters);
    let start = name
        .char_indices()
        .nth(skipped)
        .map_or(name.len(), |(start, _)| start);
    &name[start..]
}

/// How long a session has been there, coarsely: minutes under an hour
/// (never fewer than one), hours under a day, days after that: `5 min`,
/// `3 h`, `2 d`. Rounded down. The units are the same in every language,
/// like those of [`format_duration`].
pub fn session_age_text(age: Duration) -> String {
    const HOUR: u64 = 60 * 60;
    const DAY: u64 = 24 * HOUR;
    let seconds = age.as_secs();
    if seconds < HOUR {
        format!("{} min", (seconds / 60).max(1))
    } else if seconds < DAY {
        format!("{} h", seconds / HOUR)
    } else {
        format!("{} d", seconds / DAY)
    }
}

/// What the line of a session without a pane says before the end of its
/// name: that it runs without a pane, and what runs in it and since when
/// as far as the host could say.
pub fn session_line_text(program: Option<&str>, age: Option<Duration>) -> String {
    match (program, age.map(session_age_text)) {
        (Some(program), Some(age)) => t!(
            "sidebar.without_pane_program_since",
            program = program,
            age = age
        )
        .into_owned(),
        (Some(program), None) => t!("sidebar.without_pane_program", program = program).into_owned(),
        (None, Some(age)) => t!("sidebar.without_pane_since", age = age).into_owned(),
        (None, None) => t!("sidebar.without_pane").into_owned(),
    }
}

/// [`session_line_text`] with what more the host could say, quietly after
/// it: that a client elsewhere is attached, and where the program works.
pub fn session_line_text_with(
    program: Option<&str>,
    age: Option<Duration>,
    elsewhere: bool,
    directory: Option<&str>,
) -> String {
    let mut line = session_line_text(program, age);
    let elsewhere = elsewhere.then(|| t!("sidebar.connected_elsewhere").into_owned());
    for more in elsewhere.into_iter().chain(directory.map(str::to_owned)) {
        line = t!("sidebar.without_pane_more", line = line, more = more).into_owned();
    }
    line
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
    /// By the id of the folder.
    folders: BTreeSet<String>,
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

    /// Whether the folder with this id is folded.
    pub fn folder(&self, id: &str) -> bool {
        self.folders.contains(id)
    }

    pub fn set_folder(&mut self, id: &str, folded: bool) {
        if folded {
            self.folders.insert(id.to_owned());
        } else {
            self.folders.remove(id);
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

    fn of_folder(folder: &FolderGroup) -> Self {
        let mut tally = Self::default();
        tally.count(&folder.rows);
        tally
    }

    fn of_directory(directory: &DirectoryGroup) -> Self {
        let mut tally = Self::default();
        tally.count(&directory.rows);
        tally
    }

    /// What these rows hold, wherever they stand: for the strip of the
    /// agents, which counts the tabs it has no room for the way a folded
    /// group is counted here (`crate::agent_tabs`).
    pub fn of_rows<'a>(rows: impl IntoIterator<Item = &'a AgentRow>) -> Self {
        let mut tally = Self::default();
        for row in rows {
            tally.count(std::slice::from_ref(row));
        }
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
    /// A session that runs without a pane: it stands under the panes of
    /// its host.
    Session {
        session: SessionRow,
        /// What the line shows of the name, see [`session_tail`]; of a
        /// session on this machine the whole name.
        tail: String,
    },
    /// The answer that ends a session, under the line of that session. It
    /// is only in the list of a sidebar whose user has asked for it
    /// ([`Sidebar::lines`]); [`visible_lines`] alone never has it.
    End {
        session: SessionRow,
        /// Whether the answer has been given. It is given once: after that
        /// the line is not to be chosen again, and it stays until the
        /// session is gone or the user turns away.
        answered: bool,
    },
    /// An SSH profile nothing of which is open: it stands after the hosts.
    Profile {
        profile: ProfileRow,
        /// Its place among such profiles, counted from 0.
        place: usize,
    },
    /// The heading of a folder: it stands above the hosts.
    Folder {
        id: String,
        name: String,
        folded: bool,
        /// Everything in the folder, shown or not.
        tally: Tally,
    },
    /// A pane in a folder, under the heading of the folder.
    InFolder(AgentRow),
    /// The field for the name of a new folder, after the folders. It is
    /// only in the list of a sidebar whose user is naming one.
    NewFolder,
    /// Something that can be done with a pane or a folder, under its line.
    /// Only in the list while the user has asked what can be done.
    Choice { about: About, choice: Choice },
}

/// What the lines with choices are about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    Pane(PaneId),
    /// A folder, by its id.
    Folder(String),
}

/// What can be done with a pane or a folder from the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// Make a folder and put the pane into it.
    IntoNewFolder,
    /// Put the pane into the folder with this id.
    Into {
        folder: String,
        name: String,
    },
    /// Take the pane out of its folder.
    OutOfFolder,
    /// Name the folder anew.
    Rename,
    /// Move the folder one place up or down.
    Up,
    Down,
    /// Ask whether the folder is to be removed.
    Remove,
    /// The answer that removes the folder. Its panes stay open.
    ConfirmRemove,
}

impl Line {
    /// How far the line is indented: a host and a profile nothing of which
    /// is open not at all; a directory, a pane without one and a session
    /// without a pane a step; a pane in a directory and the answer under a
    /// session two.
    pub fn depth(&self) -> usize {
        match self {
            Line::Host { .. } | Line::Profile { .. } | Line::Folder { .. } | Line::NewFolder => 0,
            Line::Directory { .. } | Line::Pane(_) | Line::Session { .. } | Line::InFolder(_) => 1,
            Line::Agent(_) | Line::End { .. } | Line::Choice { .. } => 2,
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
            Line::Agent(agent) | Line::Pane(agent) | Line::InFolder(agent) => {
                Target::Pane(agent.pane)
            }
            Line::Session { session, .. } => Target::Session(session.clone()),
            Line::End { session, .. } => Target::End(session.clone()),
            Line::Profile { profile, .. } => Target::Profile(profile.id.clone()),
            Line::Folder { id, .. } => Target::Folder(id.clone()),
            Line::NewFolder => Target::NewFolder,
            Line::Choice { about, choice } => Target::Choice(about.clone(), choice.clone()),
        }
    }
}

/// What the cursor can be on, and what a click or Enter acts on. Groups,
/// panes, sessions and profiles are named, not counted, so that the cursor
/// stays with its line when the list changes around it.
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
    /// A session that runs without a pane. Choosing it opens it.
    Session(SessionRow),
    /// The answer under a session the user has asked to end. Choosing it
    /// ends the session.
    End(SessionRow),
    /// An SSH profile nothing of which is open, by its id: what it is
    /// called may change. Choosing it asks for a pane on its host.
    Profile(String),
    /// A folder, by its id. Choosing it folds or unfolds it.
    Folder(String),
    /// The field for the name of a new folder.
    NewFolder,
    /// Something that can be done with a pane or a folder.
    Choice(About, Choice),
}

/// The lines that are shown, top to bottom: every host, under it its
/// directories unless the host is folded, under each directory its agents
/// unless the directory is folded, and after the directories of a host its
/// sessions that run without a pane. After the hosts come the SSH profiles
/// nothing of which is open.
pub fn visible_lines(overview: &Overview, folded: &Folded) -> Vec<Line> {
    let mut lines = Vec::new();
    // The folders first, in their order, each with its panes unless it is
    // folded.
    for folder in &overview.folders {
        let folder_folded = folded.folder(&folder.id);
        lines.push(Line::Folder {
            id: folder.id.clone(),
            name: folder.name.clone(),
            folded: folder_folded,
            tally: Tally::of_folder(folder),
        });
        if !folder_folded {
            lines.extend(folder.rows.iter().cloned().map(Line::InFolder));
        }
    }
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
        // Under the panes, whatever their directories: a session without a
        // pane is in none of them as far as the sidebar knows.
        // A session on this machine has a short name of Mimir's making,
        // and shows it whole.
        lines.extend(host.without_pane.iter().map(|session| Line::Session {
            session: session.clone(),
            tail: if session.profile.is_empty() {
                session.session.clone()
            } else {
                session_tail(&session.session, &host.without_pane)
            },
        }));
    }
    // After the hosts, whatever is folded: such a profile is under none of
    // them. The owner gives the order.
    for (place, profile) in overview.profiles.iter().enumerate() {
        lines.push(Line::Profile {
            profile: profile.clone(),
            place,
        });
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
    /// The user wants the overview of the terminals and the agents.
    OverviewRequested,
    /// The user wants the page with the sessions of the agents.
    SessionsRequested,
    /// The user wants the page with the settings.
    SettingsRequested,
    /// The user wants the page about AI.
    AiRequested,
    /// The user wants the page with the hooks of Claude Code.
    HooksRequested,
    /// The user wants the page with the SSH profiles.
    SshRequested,
    /// The user wants the page with the log.
    AuditRequested,
    /// The user wants the page with the vault of secrets.
    VaultRequested,
    /// The user wants a pane for this session.
    SessionOpenRequested { profile: String, session: String },
    /// The user wants this session ended, and has said so twice.
    SessionEndRequested { profile: String, session: String },
    /// The user wants a pane on the host of this profile.
    ConnectRequested { profile: String },
    /// The user wants a new folder with this name, and this pane in it if
    /// one is named. The name is what the field left; the owner cleans it.
    FolderCreateRequested { name: String, pane: Option<PaneId> },
    /// The user wants this folder to have this name.
    FolderRenameRequested { folder: String, name: String },
    /// The user wants this folder one place up or down.
    FolderMoveRequested { folder: String, up: bool },
    /// The user wants this folder removed, and has said so twice. Its
    /// panes stay open.
    FolderRemoveRequested { folder: String },
    /// The user wants this pane in this folder, or out of its folder.
    PaneFolderRequested {
        pane: PaneId,
        folder: Option<String>,
    },
    /// The user dragged this folder to this place among the folders,
    /// counted from 0 in the order the others have without it.
    FolderPlaceRequested { folder: String, place: usize },
}

/// What the left button holds in the list: the row of a pane or the
/// heading of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dragged {
    Pane(PaneId),
    /// A folder, by its id.
    Folder(String),
}

impl Dragged {
    /// Whether this is the line that is held.
    fn holds(&self, line: &Line) -> bool {
        match (self, line) {
            (Dragged::Pane(pane), Line::Agent(row) | Line::Pane(row) | Line::InFolder(row)) => {
                row.pane == *pane
            }
            (Dragged::Folder(folder), Line::Folder { id, .. }) => folder == id,
            _ => false,
        }
    }
}

/// What letting go of a dragged row where the pointer is would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropTarget {
    /// The pane goes into the folder with this id.
    Into(String),
    /// The pane leaves its folder and stands under its host again.
    Out,
    /// The folder goes to this place among the folders, counted from 0 in
    /// the order the others have without it.
    Place(usize),
}

/// A line of the list as the last frame painted it.
#[derive(Debug, Clone, PartialEq)]
pub struct PaintedRow {
    pub line: Line,
    /// The folder the line belongs to: the folder of a heading, the folder
    /// a pane stands in, the folder choices are about. `None` outside the
    /// folders.
    pub folder: Option<String>,
    /// Where it was painted, in pixels of the window.
    pub bounds: Bounds<Pixels>,
}

/// A row the left button holds since it went down on it.
///
/// Where the pointer drops it is read from the lines the last frame
/// painted and where it painted them (the field `painted` of the sidebar). A drag
/// changes nothing in the layout of the list: its marks lie over the rows
/// and its ghost over the window. So every move, however many come before
/// the next frame, is read against the frame the user sees.
#[derive(Debug, Clone, PartialEq)]
struct RowDrag {
    dragged: Dragged,
    /// Where the button went down.
    pressed: Point<Pixels>,
    /// Where the pointer is now.
    pointer: Point<Pixels>,
    /// Whether the pointer has moved far enough for the row to follow it.
    /// Until then a release is a click.
    moved: bool,
    /// Whether the press was on the name of a folder: a click there opens
    /// the field for its name.
    on_name: bool,
    /// What letting go here would do.
    target: Option<DropTarget>,
}

/// How near the top or bottom edge of the list, in rows, a held row makes
/// the list scroll.
const EDGE_ROWS: f32 = 2.;

/// How often the list scrolls one step while a held row is at its edge.
const EDGE_SCROLL_INTERVAL: Duration = Duration::from_millis(50);

/// How far the pointer has to move with the button held before a row
/// follows it, in pixels: a click may wobble that much. As far as for the
/// header of a pane.
const DRAG_DISTANCE: f32 = 4.;

/// The names of the drop marks for tests and the frame.
const DROP_INTO: &str = "sidebar-drop-into";
const DROP_OUT: &str = "sidebar-drop-out";
const DROP_LINE: &str = "sidebar-drop-line";

/// How the place where a dragged row would go is marked on a row. Every
/// mark lies over the row and takes no room, so that nothing in the list
/// moves while a row is dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// The veil of a pane that is dragged onto another, over the row: the
    /// folder a pane goes into, the host it goes back to. The name, if any,
    /// is the mark's for tests.
    Veil(Option<&'static str>),
    /// A line along the top of the row: a folder goes in above it.
    Above(&'static str),
    /// A line along the bottom of the row: a folder or a pane goes in
    /// below it.
    Below(&'static str),
}

/// Where a line of the list stands as far as folders go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot<'a> {
    /// In the folder with this id: its heading, a pane in it, a choice
    /// about it or about a pane in it.
    Folder(&'a str),
    /// Outside the folders: a host and its lines, a profile.
    Outside,
    /// Neither: the field for the name of a new folder.
    Nothing,
}

/// Where line `index` stands as far as folders go.
fn spot_of(lines: &[Line], index: usize) -> Spot<'_> {
    match &lines[index] {
        Line::Folder { id, .. } => Spot::Folder(id),
        Line::InFolder(_) | Line::Choice { .. } => {
            // The heading above it, over the panes and choices between.
            for line in lines[..index].iter().rev() {
                match line {
                    Line::Folder { id, .. } => return Spot::Folder(id),
                    Line::InFolder(_) | Line::Choice { .. } => {}
                    _ => break,
                }
            }
            Spot::Outside
        }
        Line::NewFolder => Spot::Nothing,
        Line::Host { .. }
        | Line::Directory { .. }
        | Line::Agent(_)
        | Line::Pane(_)
        | Line::Session { .. }
        | Line::End { .. }
        | Line::Profile { .. } => Spot::Outside,
    }
}

/// Whether the pointer has left the place where the button went down by
/// more than a click allows.
fn has_left(pressed: Point<Pixels>, position: Point<Pixels>) -> bool {
    let across = f32::from(position.x - pressed.x);
    let down = f32::from(position.y - pressed.y);
    across.hypot(down) > DRAG_DISTANCE
}

/// The mark of a folder: an outline that holds something, in the
/// terminal's typeface. No state of an agent has that shape.
pub const FOLDER_MARK: &str = "\u{25ad}";

/// The field in which the user names a folder, while it is open.
struct FolderNaming {
    /// The folder that is renamed; `None` for a new one.
    folder: Option<String>,
    /// The pane that goes into the new folder, if one does.
    pane: Option<PaneId>,
    field: Entity<TextField>,
    _subscriptions: [Subscription; 2],
}

/// A page of the program that the foot of the sidebar leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    /// The overview of the terminals and the agents.
    Overview,
    /// The SSH profiles.
    Ssh,
    /// The vault of secrets.
    Vault,
    /// What AI clients may do, and which are connected.
    Ai,
    /// The hooks of Claude Code.
    Hooks,
    /// The log.
    Audit,
    /// The settings.
    Settings,
    /// The sessions of the agents: the ones that run now and the earlier
    /// ones. Its entry stands under the overview's, in a row of its own; it
    /// is the last here so that every page keeps its place in the lists.
    Sessions,
}

impl PageKind {
    /// Every page: in the order the foot shows them, and last the
    /// sessions, whose entry stands under the first.
    pub const ALL: [PageKind; 8] = [
        PageKind::Overview,
        PageKind::Ssh,
        PageKind::Vault,
        PageKind::Ai,
        PageKind::Hooks,
        PageKind::Audit,
        PageKind::Settings,
        PageKind::Sessions,
    ];

    /// The place of the page in [`PageKind::ALL`].
    const fn place(self) -> usize {
        self as usize
    }

    /// What the page is called in the names for tests.
    const fn tag(self) -> &'static str {
        match self {
            PageKind::Overview => "overview",
            PageKind::Ssh => "ssh",
            PageKind::Vault => "vault",
            PageKind::Ai => "ai",
            PageKind::Hooks => "hooks",
            PageKind::Audit => "audit",
            PageKind::Settings => "settings",
            PageKind::Sessions => "sessions",
        }
    }

    /// The name of its entry in the foot, for tests and for the frame.
    const fn selector(self) -> &'static str {
        match self {
            PageKind::Overview => "sidebar-overview",
            PageKind::Ssh => "sidebar-ssh",
            PageKind::Vault => "sidebar-vault",
            PageKind::Ai => "sidebar-ai",
            PageKind::Hooks => "sidebar-hooks",
            PageKind::Audit => "sidebar-audit",
            PageKind::Settings => "sidebar-settings",
            PageKind::Sessions => "sidebar-sessions",
        }
    }

    /// The translation key of what its entry says.
    const fn name_key(self) -> &'static str {
        match self {
            PageKind::Overview => "sidebar.overview",
            PageKind::Ssh => "sidebar.ssh",
            PageKind::Vault => "sidebar.vault",
            PageKind::Ai => "sidebar.ai",
            PageKind::Hooks => "sidebar.hooks",
            PageKind::Audit => "sidebar.audit",
            PageKind::Settings => "sidebar.settings",
            PageKind::Sessions => "sidebar.sessions",
        }
    }

    /// What a click on its entry asks of the owner.
    fn event(self) -> SidebarEvent {
        match self {
            PageKind::Overview => SidebarEvent::OverviewRequested,
            PageKind::Ssh => SidebarEvent::SshRequested,
            PageKind::Vault => SidebarEvent::VaultRequested,
            PageKind::Ai => SidebarEvent::AiRequested,
            PageKind::Hooks => SidebarEvent::HooksRequested,
            PageKind::Audit => SidebarEvent::AuditRequested,
            PageKind::Settings => SidebarEvent::SettingsRequested,
            PageKind::Sessions => SidebarEvent::SessionsRequested,
        }
    }

    /// The keys that open the page, as GPUI writes them. They are written
    /// down once, in the list of shortcuts, and found there by what they
    /// do.
    fn keys(self) -> Option<&'static str> {
        let does = match self {
            PageKind::Ssh => "keys.open_ssh",
            PageKind::Vault => "keys.open_vault",
            PageKind::Audit => "keys.open_audit",
            PageKind::Settings => "keys.open_settings",
            // No key opens the page about AI, nor the one with the hooks,
            // nor the overview. The sessions have a key; their entry shows
            // the number of sessions that run in its place, and takes no
            // part in whether the foot shows keys.
            PageKind::Overview | PageKind::Ai | PageKind::Hooks | PageKind::Sessions => {
                return None
            }
        };
        shortcuts::all()
            .iter()
            .find(|shortcut| shortcut.label == does)
            .map(|shortcut| shortcut.keys)
    }
}

/// What the foot says: what every page is called, the keys that open it as
/// a user reads them, and the word for the number of AI clients. The plan
/// of the foot is made from these, so that it holds in every language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootTexts {
    /// By the place of the page in [`PageKind::ALL`], like the keys.
    names: [String; 8],
    keys: [Option<String>; 8],
    connected: String,
}

impl FootTexts {
    /// In the language of the interface.
    pub fn shown() -> Self {
        Self::with(|key| t!(key).into_owned(), shortcuts::display)
    }

    /// In a given language, whatever the language of the interface is. For
    /// tests and tools.
    pub fn in_language(locale: &str) -> Self {
        Self::with(
            |key| t!(key, locale = locale).into_owned(),
            |keys| shortcuts::display_in(keys, locale),
        )
    }

    /// `text` looks up the text of a translation key, `written` writes keys
    /// for the user.
    fn with(text: impl Fn(&str) -> String, written: impl Fn(&str) -> String + Copy) -> Self {
        Self {
            names: PageKind::ALL.map(|page| text(page.name_key())),
            keys: PageKind::ALL.map(|page| page.keys().map(written)),
            connected: text("sidebar.ai_clients_connected"),
        }
    }

    /// What the entry of a page says.
    pub fn name(&self, page: PageKind) -> &str {
        &self.names[page.place()]
    }

    /// The keys that open a page, e.g. "Ctrl+Shift+S". `None` for a page
    /// no key opens.
    pub fn key(&self, page: PageKind) -> Option<&str> {
        self.keys[page.place()].as_deref()
    }

    /// The word that follows the number of AI clients: "connected".
    pub fn connected(&self) -> &str {
        &self.connected
    }
}

/// One cell of the terminal's type in pixels, as the plan of the foot
/// counts it: half a step of indentation. That is a little more than the
/// typeface takes, so that what is counted to fit does fit.
const CELL: f32 = INDENT / 2.;
/// A cell of the small type.
const CELL_SMALL: f32 = CELL * TEXT_SMALL / TEXT_SIZE;
/// How wide the bar is that marks the entry of the open page: wider than a
/// hairline, so that it is not taken for one.
const OPEN_BAR: f32 = 3.;
/// How high the cap of a key is in the foot, and how wide at least: a line
/// of text and its frame, as on the pages.
const CAP: f32 = TEXT_LINE + 2. * OUTLINE;

/// How the foot is laid out in a sidebar of some width, see [`foot_plan`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootPlan {
    /// How wide the left column is, in pixels, where two entries stand in
    /// a row. `None` where the entries stand one under the other.
    pub left: Option<f32>,
    /// Whether the log and the settings share the third row. Where they
    /// do not, each has a row of its own across the foot.
    pub last: bool,
    /// Whether the entries show the keys that open their pages.
    pub keys: bool,
    /// Whether the word for it follows the number of AI clients.
    pub word: bool,
}

/// Lays the foot out for a sidebar this wide, from what it has to say.
///
/// Two entries stand in a row where the words of both stay whole: SSH and
/// the vault, AI and the log, and the settings in a row of their own, which
/// the longest word needs in German anyway. The hairline between the
/// columns stands in the middle if both sides have room, and as far to the
/// left as the right side needs otherwise. Keys are shown only if every
/// entry that has some has room for them beside its word.
///
/// Widths are counted in cells of the terminal's type, not measured: the
/// foot is set in that type alone. Should another typeface stand in for it,
/// a word that then has no room ends with the sign of a cut.
pub fn foot_plan(width: f32, texts: &FootTexts, ai_clients: usize) -> FootPlan {
    // The hairline at the edge of the sidebar is not room of the foot.
    let room = width - GAP;
    let whole = |page: PageKind| whole_width(texts, page, ai_clients).ceil();
    let left_least = whole(PageKind::Ssh).max(whole(PageKind::Ai));
    let right_least = whole(PageKind::Vault).max(whole(PageKind::Hooks));
    // The most the left column can take with the words of the right one
    // still whole behind the hairline between them, which the right entry
    // draws inside its own width. In whole pixels, as it is painted.
    let left_most = (room - GAP - right_least).floor();
    let left =
        (left_least <= left_most).then(|| ((room - GAP) / 2.).floor().clamp(left_least, left_most));
    // The log and the settings share a row where both words stay whole
    // with the hairline where it stands in the rows above.
    let last = left.is_some_and(|left| {
        whole(PageKind::Audit) <= left && whole(PageKind::Settings) <= room - GAP - left
    });
    let cell = |page: PageKind| match (left, page) {
        // The overview and the sessions each have a row of their own
        // across the foot.
        (None, _) | (_, PageKind::Overview | PageKind::Sessions) => room,
        (Some(_), PageKind::Audit | PageKind::Settings) if !last => room,
        (Some(left), PageKind::Ssh | PageKind::Ai | PageKind::Audit) => left,
        (Some(left), PageKind::Vault | PageKind::Hooks | PageKind::Settings) => room - GAP - left,
    };
    let keys = PageKind::ALL.into_iter().all(|page| {
        texts
            .key(page)
            .is_none_or(|shortcut| whole(page) + PAD + keys_width(shortcut) <= cell(page))
    });
    let word = ai_clients > 0
        && whole(PageKind::Ai) + PAD_SMALL + cells(texts.connected()) * CELL_SMALL
            <= cell(PageKind::Ai);
    FootPlan {
        left,
        last,
        keys,
        word,
    }
}

/// How many cells a text takes.
fn cells(text: &str) -> f32 {
    text.chars().count() as f32
}

/// How wide an entry has to be to show its word whole: the word and the
/// room around it, and for AI the number of its clients behind the word.
fn whole_width(texts: &FootTexts, page: PageKind, ai_clients: usize) -> f32 {
    let word = cells(texts.name(page)) * CELL;
    let behind = match page {
        PageKind::Ai => PAD + count_width(ai_clients),
        PageKind::Overview
        | PageKind::Ssh
        | PageKind::Vault
        | PageKind::Hooks
        | PageKind::Audit
        | PageKind::Settings
        | PageKind::Sessions => 0.,
    };
    2. * PAD + word + behind
}

/// How wide the number of AI clients is. Room for one digit is kept while
/// nobody is connected: the foot must not change its form at the moment
/// the first client comes.
fn count_width(ai_clients: usize) -> f32 {
    cells(&ai_clients.max(1).to_string()) * CELL_SMALL
}

/// How wide the keys of a shortcut are in their caps, as [`key_hint`]
/// builds them.
fn keys_width(shortcut: &str) -> f32 {
    let caps = page::key_pieces(shortcut);
    let between = caps.len().saturating_sub(1) as f32 * PAD_SMALL;
    let caps: f32 = caps
        .iter()
        .map(|key| (cells(key) * CELL_SMALL + 2. * (PAD_SMALL + OUTLINE)).max(CAP))
        .sum();
    caps + between
}

/// The mark of a pane that is minimised: a stroke on the ground line.
pub(crate) const MINIMIZED_MARK: &str = "\u{2581}";
/// The name of the program, the same in every language.
pub(crate) const NAME: &str = "Mimir";
/// How large the mark is drawn in its row, in pixels.
const LOGO_SIZE: f32 = 16.;
/// From where a line with a mark starts to where its words start: the mark
/// is one cell wide.
const MARK_STEP: f32 = INDENT / 2. + PAD_SMALL;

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
/// the header of the pane beside it, in whole pixels as that one is, at a
/// text size of this scale.
fn brand_row(scale: f32, new_folder: Stateful<Div>) -> Div {
    div()
        .debug_selector(|| "sidebar-brand".into())
        .h(raster(ROW_HEIGHT, scale))
        .flex_none()
        .px(m(PAD))
        .flex()
        .items_center()
        .gap(m(PAD))
        .child(
            img(logo())
                .debug_selector(|| "sidebar-logo".into())
                .size(m(LOGO_SIZE))
                .flex_none(),
        )
        // Another instance than the user's own Mimir is marked where the
        // program is named: its name stands there, filled, and the logo
        // says of what it is one. Both do not fit beside the button.
        .child(match mimir_core::instance::current().name() {
            None => div().min_w_0().truncate().child(NAME),
            Some(name) => div()
                .debug_selector(|| "sidebar-instance".into())
                .min_w_0()
                .truncate()
                .px(m(PAD_SMALL))
                .bg(rgb(TEXT))
                .text_color(rgb(SURFACE))
                .child(name),
        })
        .child(div().flex_1())
        .child(new_folder)
}

pub struct Sidebar {
    /// How many AI clients are connected right now.
    ai_clients: usize,
    /// How many sessions of agents run in panes right now.
    running_sessions: usize,
    /// The page that is shown in the place of the panes, as the owner says.
    open_page: Option<PageKind>,
    overview: Overview,
    folded: Folded,
    /// The pane that has the keyboard in the workspace.
    active: Option<PaneId>,
    /// What the cursor was put on last. Where the cursor is follows from it
    /// in [`Sidebar::cursor`]: the thing may be gone or folded away.
    cursor: Option<Target>,
    /// The session the user has asked to end: the answer that ends it
    /// stands under its line. The question is open only while the cursor
    /// is on that session or on the answer.
    asked: Option<SessionRow>,
    /// Whether the answer to that question has been given, and the owner
    /// asked to end the session.
    answered: bool,
    /// Whether the sidebar had the keyboard in the last frame.
    had_keyboard: bool,
    /// What the lines with choices under a pane or a folder are about,
    /// while they are shown. Like the question about a session they are
    /// open while the cursor is on their line or on one of them.
    choices: Option<About>,
    /// The folder the user has asked to remove: the answer that removes it
    /// stands under its heading, under the same rules.
    removing: Option<String>,
    /// The field in which a folder is named, while it is open.
    naming: Option<FolderNaming>,
    /// How wide the user has made the sidebar, in pixels, if they have
    /// dragged its edge (or a client of the control interface has set
    /// it): that width holds at every text size. `None`: it has its width
    /// at first, which follows the text size ([`SIDEBAR_WIDTH`] at 14).
    dragged: Option<f32>,
    /// The text size as a factor of the default: what the width at first
    /// and the least width follow.
    scale: f32,
    /// How the hooks of an SSH host stand, by the name the host has in
    /// the list, as the core said last. A host that is not in it says
    /// nothing about its hooks.
    host_hooks: BTreeMap<String, crate::hooks_page::HooksTag>,
    /// What the hosts said of their sessions without a pane, as the owner
    /// handed it over last.
    session_about: Vec<SessionAbout>,
    /// The lines as the last frame painted them, child by child of the
    /// list. With the bounds the scroll handle kept of the same frame they
    /// say what is where on the screen: what a drag is read against.
    painted: Vec<Line>,
    /// A row the left button holds.
    row_drag: Option<RowDrag>,
    /// Scrolls the list while a held row is at its top or bottom edge;
    /// dropped, and so stopped, when the pointer leaves the edge or the
    /// drag ends.
    edge_scroll: Option<Task<()>>,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<SidebarEvent> for Sidebar {}

impl Sidebar {
    /// A sidebar with nothing in it.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            ai_clients: 0,
            running_sessions: 0,
            open_page: None,
            overview: Overview::default(),
            folded: Folded::default(),
            active: None,
            cursor: None,
            asked: None,
            answered: false,
            had_keyboard: false,
            choices: None,
            removing: None,
            naming: None,
            dragged: None,
            scale: 1.,
            host_hooks: BTreeMap::new(),
            session_about: Vec::new(),
            painted: Vec::new(),
            row_drag: None,
            edge_scroll: None,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// Tells the sidebar for every SSH host how its hooks stand, by the
    /// name the host has in the list. Its heading says "Hooks on", "Hooks
    /// on, no events" or "Hooks off", quietly; a host the owner names not
    /// says nothing.
    pub fn set_host_hooks(
        &mut self,
        hooks: BTreeMap<String, crate::hooks_page::HooksTag>,
        cx: &mut Context<Self>,
    ) {
        if self.host_hooks != hooks {
            self.host_hooks = hooks;
            cx.notify();
        }
    }

    /// What the heading of a host says about its hooks, or `None` for
    /// nothing.
    pub fn host_hooks(&self, host: &str) -> Option<crate::hooks_page::HooksTag> {
        self.host_hooks.get(host).copied()
    }

    /// Replaces everything that is shown. What is folded stays folded.
    /// Tells the sidebar what runs in the sessions without a pane and
    /// since when, as far as their hosts could say. The owner hands it over
    /// again whenever it changes, with the ages as they are then.
    pub fn set_session_about(&mut self, about: Vec<SessionAbout>, cx: &mut Context<Self>) {
        if self.session_about != about {
            self.session_about = about;
            cx.notify();
        }
    }

    /// What the sidebar was told of the sessions without a pane.
    pub fn session_about(&self) -> &[SessionAbout] {
        &self.session_about
    }

    /// What the line of a session without a pane says before the end of
    /// its name ([`session_line_text_with`]).
    pub fn session_text(&self, session: &SessionRow) -> String {
        let about = self
            .session_about
            .iter()
            .find(|about| about.profile == session.profile && about.session == session.session);
        session_line_text_with(
            about.and_then(|about| about.program.as_deref()),
            about.and_then(|about| about.age),
            about.is_some_and(|about| about.elsewhere),
            about.and_then(|about| about.directory.as_deref()),
        )
    }

    pub fn set_overview(&mut self, overview: Overview, cx: &mut Context<Self>) {
        // The owner hands the overview over every second; most of the time
        // nothing in it is new.
        if self.overview != overview {
            self.overview = overview;
            // A session that is gone takes the question about it along,
            // and a pane or a folder that is gone its choices.
            self.settle_question();
            self.settle_choices();
            // A folder that is gone takes the field with its name along.
            let renamed_gone = self.naming.as_ref().is_some_and(|naming| {
                naming.folder.as_ref().is_some_and(|folder| {
                    !self
                        .overview
                        .folders
                        .iter()
                        .any(|known| known.id == *folder)
                })
            });
            if renamed_gone {
                self.naming = None;
            }
            cx.notify();
        }
    }

    /// How wide the sidebar is, in pixels: as the user made it, or its
    /// width at first, which follows the text size; never so narrow that a
    /// mark that never gives way is cut ([`marks_width_of`]), also where a
    /// pane with such a mark comes or the text size grows after the edge
    /// was dragged. The other limits are its owner's to keep.
    pub fn width(&self) -> f32 {
        self.dragged
            .unwrap_or(SIDEBAR_WIDTH * self.scale)
            .max(marks_width_of(&self.lines()) * self.scale)
    }

    /// The least width the edge can be dragged to, in pixels: room for a
    /// mark and a few characters, and for the marks of every line that
    /// never give way ("Server", "isolated", what an AI may do unasked)
    /// whole, at this text size (`docs/SPEC.md`, "Sidebar", "Breite").
    pub fn least_width(&self) -> f32 {
        least_width_of(&self.lines()) * self.scale
    }

    /// What is kept of the width over a restart: the width the user made,
    /// or [`SIDEBAR_WIDTH`], which says that the sidebar has its width at
    /// first.
    pub fn kept_width(&self) -> f32 {
        self.dragged.unwrap_or(SIDEBAR_WIDTH)
    }

    /// Takes the width a restart kept ([`Sidebar::kept_width`]).
    pub fn restore_width(&mut self, width: f32, cx: &mut Context<Self>) {
        let dragged = (width != SIDEBAR_WIDTH).then_some(width);
        if self.dragged != dragged {
            self.dragged = dragged;
            cx.notify();
        }
    }

    /// The text size changed: the width at first and the least width
    /// follow it; a width the user made holds.
    pub fn set_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        if self.scale != scale {
            self.scale = scale;
            cx.notify();
        }
    }

    /// Tells the sidebar how many AI clients are connected right now. Its
    /// entry for the page about AI says so, so that it is seen while the
    /// page is closed.
    pub fn set_ai_clients(&mut self, clients: usize, cx: &mut Context<Self>) {
        if self.ai_clients != clients {
            self.ai_clients = clients;
            cx.notify();
        }
    }

    /// Tells the sidebar how many sessions of agents run in panes right
    /// now. Its entry for the page "Sessions" says so.
    pub fn set_running_sessions(&mut self, running: usize, cx: &mut Context<Self>) {
        if self.running_sessions != running {
            self.running_sessions = running;
            cx.notify();
        }
    }

    /// How many sessions the entry for the page "Sessions" counts.
    pub fn running_sessions(&self) -> usize {
        self.running_sessions
    }

    /// What the entry for the page about AI says, in one text: its word,
    /// and how many clients are connected. The foot shows the same as a
    /// word and a number; this is for whoever has to say it in a sentence.
    pub fn ai_label(&self) -> String {
        match self.ai_clients {
            0 => t!("sidebar.ai").into_owned(),
            clients => t!("sidebar.ai_connected", count = clients).into_owned(),
        }
    }

    /// Which page is shown in the place of the panes; `None` if the
    /// panes are. The foot marks the entry of that page. The sidebar does
    /// not conclude it from a click: the owner decides what a click opens.
    pub fn set_open_page(&mut self, page: Option<PageKind>, cx: &mut Context<Self>) {
        if self.open_page != page {
            self.open_page = page;
            cx.notify();
        }
    }

    /// The page the foot marks as open.
    pub fn open_page(&self) -> Option<PageKind> {
        self.open_page
    }

    /// Makes the sidebar this wide, as the user drags its edge. Its owner
    /// knows how much room there is. The width holds from now on, also at
    /// another text size.
    pub fn set_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if self.dragged != Some(width) {
            self.dragged = Some(width);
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
            // The cursor has left the session a question was about.
            self.drop_question();
            cx.notify();
        }
    }

    pub fn active(&self) -> Option<PaneId> {
        self.active
    }

    /// The lines the last frame painted, each with where it was painted
    /// and the folder it belongs to. Empty before the first frame.
    pub fn painted_rows(&self) -> Vec<PaintedRow> {
        (0..self.painted.len())
            .filter_map(|index| {
                let bounds = self.painted_bounds(index)?;
                let folder = match spot_of(&self.painted, index) {
                    Spot::Folder(id) => Some(id.to_owned()),
                    Spot::Outside | Spot::Nothing => None,
                };
                Some(PaintedRow {
                    line: self.painted[index].clone(),
                    folder,
                    bounds,
                })
            })
            .collect()
    }

    /// Where line `index` of the last frame was painted, in pixels of the
    /// window: where the list laid it out, moved by how far the list was
    /// scrolled in that frame.
    fn painted_bounds(&self, index: usize) -> Option<Bounds<Pixels>> {
        let laid_out = self.scroll.bounds_for_item(index)?;
        let offset = self.scroll.offset();
        Some(Bounds {
            origin: point(laid_out.origin.x + offset.x, laid_out.origin.y + offset.y),
            size: laid_out.size,
        })
    }

    /// What letting go of the dragged row where the pointer is would do;
    /// `None` while no row follows the pointer, and where letting go would
    /// change nothing.
    pub fn drop_target(&self) -> Option<DropTarget> {
        self.row_drag
            .as_ref()
            .filter(|drag| drag.moved)
            .and_then(|drag| drag.target.clone())
    }

    /// Whether the left button holds a row of the list, moved or not.
    pub fn is_dragging(&self) -> bool {
        self.row_drag.is_some()
    }

    /// Gives up a drag: the row stays where it was, and a release that
    /// follows is no click. Returns whether there was one.
    pub fn cancel_drag(&mut self, cx: &mut Context<Self>) -> bool {
        self.edge_scroll = None;
        if self.row_drag.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    /// The left button went down on a row that can be dragged. Nothing
    /// follows the pointer yet: until it has moved a few pixels, letting go
    /// is a click.
    fn hold_row(&mut self, dragged: Dragged, position: Point<Pixels>, on_name: bool) {
        self.row_drag = Some(RowDrag {
            dragged,
            pressed: position,
            pointer: position,
            moved: false,
            on_name,
            target: None,
        });
    }

    /// The pointer moved with the left button held.
    fn row_pointer_moved(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = &self.row_drag else {
            return;
        };
        if !drag.moved && !has_left(drag.pressed, position) {
            return;
        }
        // Read against the frame the user sees; the drag has changed
        // nothing in it, however many moves came since it was painted.
        let target = self.drop_at(&drag.dragged, position);
        if let Some(drag) = &mut self.row_drag {
            drag.moved = true;
            drag.pointer = position;
            drag.target = target;
        }
        // At the top or bottom edge of the list the list scrolls, also
        // while the pointer stands still; elsewhere it stands.
        if self.edge_step(position) == 0. {
            self.edge_scroll = None;
        } else if self.edge_scroll.is_none() {
            self.edge_scroll = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(EDGE_SCROLL_INTERVAL).await;
                let keep_going = this
                    .update(cx, |this, cx| this.edge_scroll_tick(cx))
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }));
        }
        // The ghost follows the pointer.
        cx.notify();
    }

    /// How far the list scrolls in one step for a held row with the
    /// pointer here, in pixels: below zero up, above zero down, zero away
    /// from the edges. Within `EDGE_ROWS` rows of an edge, and beyond it
    /// over the width of the list, faster the nearer the pointer is to the
    /// edge, at most one row a step. Only where the list can scroll that
    /// way.
    fn edge_step(&self, position: Point<Pixels>) -> f32 {
        let list = self.scroll.bounds();
        let row = self
            .painted_bounds(0)
            .map_or(0., |row| f32::from(row.size.height));
        if row <= 0. || position.x < list.left() || position.x >= list.right() {
            return 0.;
        }
        let zone = row * EDGE_ROWS;
        let from_top = f32::from(position.y - list.top());
        let from_bottom = f32::from(list.bottom() - position.y);
        let offset = f32::from(self.scroll.offset().y);
        let most = f32::from(self.scroll.max_offset().y);
        // The share of a row: a quarter at the inner border of the zone,
        // a whole row at the edge and beyond it.
        let speed = |into: f32| row * (0.25 + 0.75 * ((zone - into) / zone).clamp(0., 1.));
        if from_top < zone && from_top <= from_bottom {
            // Up, while something is above.
            if offset < 0. {
                return -speed(from_top);
            }
        } else if from_bottom < zone && -offset < most {
            return speed(from_bottom);
        }
        0.
    }

    /// One step of scrolling at an edge: the list moves, and what letting
    /// go would do is read anew under the pointer, which has not moved but
    /// has other rows under it now. Returns whether to go on.
    fn edge_scroll_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(drag) = self.row_drag.as_ref().filter(|drag| drag.moved) else {
            self.edge_scroll = None;
            return false;
        };
        let pointer = drag.pointer;
        let step = self.edge_step(pointer);
        if step == 0. {
            self.edge_scroll = None;
            return false;
        }
        let offset = self.scroll.offset();
        let most = f32::from(self.scroll.max_offset().y);
        let y = (f32::from(offset.y) - step).clamp(-most, 0.);
        self.scroll.set_offset(point(offset.x, px(y)));
        // The rows stand where the next frame paints them: as they were laid
        // out, moved by the new offset.
        let dragged = drag.dragged.clone();
        let target = self.drop_at(&dragged, pointer);
        if let Some(drag) = &mut self.row_drag {
            drag.target = target;
        }
        cx.notify();
        true
    }

    /// The left button was let go: a row that was dragged goes where the
    /// pointer is, a row that was not was clicked.
    fn release_row(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edge_scroll = None;
        let Some(drag) = self.row_drag.take() else {
            return;
        };
        if !drag.moved {
            // A pane was chosen when the button went down. A folder folds
            // or unfolds now, or has its name opened: on letting go, so
            // that a drag can start on its heading and on its name.
            if let Dragged::Folder(folder) = drag.dragged {
                if drag.on_name {
                    self.start_naming(Some(folder), None, window, cx);
                } else {
                    self.clicked(Target::Folder(folder), window, cx);
                }
            }
            cx.notify();
            return;
        }
        // Where it is let go counts, also if no move was reported there.
        let target = self.drop_at(&drag.dragged, position);
        match (drag.dragged, target) {
            (Dragged::Pane(pane), Some(DropTarget::Into(folder))) => {
                self.cursor = Some(Target::Pane(pane));
                cx.emit(SidebarEvent::PaneFolderRequested {
                    pane,
                    folder: Some(folder),
                });
            }
            (Dragged::Pane(pane), Some(DropTarget::Out)) => {
                self.cursor = Some(Target::Pane(pane));
                cx.emit(SidebarEvent::PaneFolderRequested { pane, folder: None });
            }
            (Dragged::Folder(folder), Some(DropTarget::Place(place))) => {
                self.cursor = Some(Target::Folder(folder.clone()));
                cx.emit(SidebarEvent::FolderPlaceRequested { folder, place });
            }
            _ => {}
        }
        cx.notify();
    }

    /// The button was let go where the window did not see it: nobody
    /// knows where, so nothing moves.
    fn release_missed(&mut self, cx: &mut Context<Self>) {
        self.edge_scroll = None;
        if self.row_drag.take().is_some() {
            cx.notify();
        }
    }

    /// What letting go of `dragged` at `position` would do, read against
    /// the lines of the last frame and where it painted them. Nothing
    /// outside the list, and nothing where nothing would change.
    fn drop_at(&self, dragged: &Dragged, position: Point<Pixels>) -> Option<DropTarget> {
        if !self.scroll.bounds().contains(&position) {
            return None;
        }
        match dragged {
            Dragged::Pane(pane) => {
                let row = (0..self.painted.len()).find(|index| {
                    self.painted_bounds(*index).is_some_and(|bounds| {
                        bounds.top() <= position.y && position.y < bounds.bottom()
                    })
                });
                // The room under the last line is outside the folders.
                let spot = row.map_or(Spot::Outside, |index| spot_of(&self.painted, index));
                let home = self.folder_of(*pane);
                match spot {
                    Spot::Folder(folder) if home != Some(folder) => {
                        Some(DropTarget::Into(folder.to_owned()))
                    }
                    Spot::Outside if home.is_some() => Some(DropTarget::Out),
                    Spot::Folder(_) | Spot::Outside | Spot::Nothing => None,
                }
            }
            Dragged::Folder(folder) => self.folder_place_at(folder, position.y),
        }
    }

    /// The place among the folders a folder dragged to the height `y` goes
    /// to: after every other folder whose middle is above the pointer.
    /// Only over the folders, and half a row under the last of them.
    fn folder_place_at(&self, folder: &str, y: Pixels) -> Option<DropTarget> {
        let blocks = self.folder_blocks();
        let now = blocks.iter().position(|(id, _)| id == folder)?;
        let others: Vec<&Bounds<Pixels>> = blocks
            .iter()
            .filter(|(id, _)| id != folder)
            .map(|(_, block)| block)
            .collect();
        let (first, last) = (blocks.first()?.1, blocks.last()?.1);
        // Half a row under the last folder still counts, so that "after
        // the last" is easy to hit.
        let half_row = self
            .painted_bounds(0)
            .map_or(px(0.), |row| row.size.height / 2.);
        if others.is_empty() || y < first.top() || y > last.bottom() + half_row {
            return None;
        }
        let place = others.iter().filter(|block| block.center().y < y).count();
        (place != now).then_some(DropTarget::Place(place))
    }

    /// Every folder of the last frame with the room its heading and its
    /// lines took, in their order.
    fn folder_blocks(&self) -> Vec<(String, Bounds<Pixels>)> {
        let mut blocks: Vec<(String, Bounds<Pixels>)> = Vec::new();
        for (index, line) in self.painted.iter().enumerate() {
            let (Spot::Folder(id), Some(bounds)) =
                (spot_of(&self.painted, index), self.painted_bounds(index))
            else {
                continue;
            };
            match blocks.last_mut() {
                Some((last, block))
                    if last.as_str() == id && !matches!(line, Line::Folder { .. }) =>
                {
                    *block = block.union(&bounds);
                }
                _ => blocks.push((id.to_owned(), bounds)),
            }
        }
        blocks
    }

    /// The folder a pane is in, as the owner said.
    fn folder_of(&self, pane: PaneId) -> Option<&str> {
        self.overview
            .folders
            .iter()
            .find(|folder| folder.rows.iter().any(|row| row.pane == pane))
            .map(|folder| folder.id.as_str())
    }

    /// The host a pane in a folder goes back to, as its row says.
    fn host_of(&self, pane: PaneId) -> Option<&str> {
        self.overview
            .folders
            .iter()
            .flat_map(|folder| &folder.rows)
            .find(|row| row.pane == pane)
            .and_then(|row| row.host.as_deref())
    }

    /// The marks of where the dragged row would go, by the line they lie
    /// on: the folder a pane goes into, all of it; the host a pane goes back
    /// to; a line where a folder goes in. None while no row follows the
    /// pointer or letting go would change nothing.
    fn drop_marks(&self, lines: &[Line]) -> BTreeMap<usize, Mark> {
        let mut marks = BTreeMap::new();
        let Some(drag) = self.row_drag.as_ref().filter(|drag| drag.moved) else {
            return marks;
        };
        let Some(target) = &drag.target else {
            return marks;
        };
        match (target, &drag.dragged) {
            (DropTarget::Into(folder), _) => {
                for (index, line) in lines.iter().enumerate() {
                    if spot_of(lines, index) == Spot::Folder(folder) {
                        let heading = matches!(line, Line::Folder { .. });
                        marks.insert(index, Mark::Veil(heading.then_some(DROP_INTO)));
                    }
                }
            }
            (DropTarget::Out, Dragged::Pane(pane)) => {
                let host = self.host_of(*pane);
                let heading = lines.iter().position(|line| {
                    matches!(line, Line::Host { host: name, .. } if Some(name.as_str()) == host)
                });
                match heading {
                    Some(index) => {
                        marks.insert(index, Mark::Veil(Some(DROP_OUT)));
                    }
                    // The host has no line while all its panes are in
                    // folders: it comes back after the hosts that have one.
                    None => {
                        let last = lines
                            .iter()
                            .rposition(|line| !matches!(line, Line::Profile { .. }));
                        if let Some(last) = last {
                            marks.insert(last, Mark::Below(DROP_OUT));
                        }
                    }
                }
            }
            (DropTarget::Place(place), Dragged::Folder(dragged)) => {
                let headings: Vec<usize> = lines
                    .iter()
                    .enumerate()
                    .filter(|(_, line)| matches!(line, Line::Folder { id, .. } if id != dragged))
                    .map(|(index, _)| index)
                    .collect();
                match headings.get(*place) {
                    Some(index) => {
                        marks.insert(*index, Mark::Above(DROP_LINE));
                    }
                    // After the last folder: under the last of its lines.
                    None => {
                        let last = (0..lines.len()).rev().find(|index| {
                            matches!(
                                spot_of(lines, *index),
                                Spot::Folder(id) if id != dragged.as_str()
                            )
                        });
                        if let Some(last) = last {
                            marks.insert(last, Mark::Below(DROP_LINE));
                        }
                    }
                }
            }
            // A pane has no place among the folders, a folder no folder.
            (DropTarget::Out, Dragged::Folder(_)) | (DropTarget::Place(_), Dragged::Pane(_)) => {}
        }
        marks
    }

    /// What the ghost of the dragged row says: the label of the pane, or
    /// the mark and the name of the folder.
    fn ghost_words(&self, dragged: &Dragged) -> Option<String> {
        match dragged {
            Dragged::Pane(pane) => self
                .overview
                .folders
                .iter()
                .flat_map(|folder| &folder.rows)
                .chain(
                    self.overview
                        .hosts
                        .iter()
                        .flat_map(|host| &host.directories)
                        .flat_map(|directory| &directory.rows),
                )
                .find(|row| row.pane == *pane)
                .map(|row| row.label.clone()),
            Dragged::Folder(id) => self
                .overview
                .folders
                .iter()
                .find(|folder| folder.id == *id)
                .map(|folder| format!("{FOLDER_MARK} {}", folder.name)),
        }
    }

    /// The dragged row as a quiet ghost beside the pointer, over
    /// everything else in the window. It takes no room in the list.
    fn ghost(&self, scale: f32) -> Option<impl IntoElement> {
        let drag = self.row_drag.as_ref().filter(|drag| drag.moved)?;
        let words = self.ghost_words(&drag.dragged)?;
        let at = point(
            drag.pointer.x + px(PAD * scale),
            drag.pointer.y + px(PAD_SMALL * scale),
        );
        Some(deferred(
            anchored().position(at).child(
                div()
                    .debug_selector(|| "sidebar-drag-ghost".into())
                    .h(m(ROW_HEIGHT))
                    .max_w(px(self.width()))
                    .px(m(PAD))
                    .flex()
                    .items_center()
                    .bg(rgb(SURFACE_RAISED))
                    .border_1()
                    .border_color(rgb(LINE))
                    .rounded(m(RADIUS))
                    .opacity(0.85)
                    .font_family(MONO_FONT)
                    .text_size(m(TEXT_SIZE))
                    .line_height(m(TEXT_LINE))
                    .text_color(rgb(TEXT_MUTED))
                    .child(div().min_w_0().truncate().child(words)),
            ),
        ))
    }

    /// Lies over the sidebar and listens to the pointer in the whole
    /// window while a row is held, so that a drag goes on wherever the
    /// pointer goes. It paints nothing. Its listeners are there in every
    /// frame, so that a press and its release within one frame are still
    /// a click.
    fn pointer_listener(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let moved = self.row_drag.as_ref().is_some_and(|drag| drag.moved);
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                if moved {
                    window.set_window_cursor_style(CursorStyle::ClosedHand);
                }
                window.on_mouse_event({
                    let view = view.clone();
                    move |event: &MouseMoveEvent, phase, _window, cx| {
                        // No hitbox test: a drag goes on outside the list
                        // and outside the window.
                        if phase != DispatchPhase::Bubble || view.read(cx).row_drag.is_none() {
                            return;
                        }
                        view.update(cx, |sidebar, cx| {
                            if event.pressed_button == Some(MouseButton::Left) {
                                sidebar.row_pointer_moved(event.position, cx);
                            } else {
                                sidebar.release_missed(cx);
                            }
                        });
                    }
                });
                window.on_mouse_event({
                    let view = view.clone();
                    move |event: &MouseUpEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble
                            || event.button != MouseButton::Left
                            || view.read(cx).row_drag.is_none()
                        {
                            return;
                        }
                        view.update(cx, |sidebar, cx| {
                            sidebar.release_row(event.position, window, cx)
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Escape gives up a drag. Taken before anything in the sidebar sees
    /// the key.
    fn cancel_on_escape(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" && self.cancel_drag(cx) {
            cx.stop_propagation();
        }
    }

    /// The lines of the list as they are shown now: those of the overview,
    /// and under a session the user has asked to end the answer that ends
    /// it.
    pub fn lines(&self) -> Vec<Line> {
        let mut lines = visible_lines(&self.overview, &self.folded);
        // The field for a new folder stands after the folders.
        if self
            .naming
            .as_ref()
            .is_some_and(|naming| naming.folder.is_none())
        {
            let after = lines
                .iter()
                .rposition(|line| matches!(line, Line::Folder { .. } | Line::InFolder(_)))
                .map_or(0, |last| last + 1);
            lines.insert(after, Line::NewFolder);
        }
        // What can be done with a pane or a folder, under its line; the
        // answer that removes a folder in their place.
        let under = match (&self.removing, &self.choices) {
            (Some(folder), _) => Some((
                Target::Folder(folder.clone()),
                vec![Line::Choice {
                    about: About::Folder(folder.clone()),
                    choice: Choice::ConfirmRemove,
                }],
            )),
            (None, Some(about)) => {
                let choices = self
                    .choices_for(about)
                    .into_iter()
                    .map(|choice| Line::Choice {
                        about: about.clone(),
                        choice,
                    })
                    .collect();
                Some((about_target(about), choices))
            }
            (None, None) => None,
        };
        if let Some((target, choices)) = under {
            if let Some(line) = lines.iter().position(|line| line.target() == target) {
                let rest = lines.split_off(line + 1);
                lines.extend(choices);
                lines.extend(rest);
            }
        }
        if let Some(asked) = &self.asked {
            let line = lines
                .iter()
                .position(|line| matches!(line, Line::Session { session, .. } if session == asked));
            if let Some(line) = line {
                let answer = Line::End {
                    session: asked.clone(),
                    answered: self.answered,
                };
                lines.insert(line + 1, answer);
            }
        }
        lines
    }

    /// What can be done with a pane or a folder, in the order the lines
    /// show it.
    fn choices_for(&self, about: &About) -> Vec<Choice> {
        let folders = &self.overview.folders;
        match about {
            About::Pane(pane) => {
                let home = folders
                    .iter()
                    .find(|folder| folder.rows.iter().any(|row| row.pane == *pane))
                    .map(|folder| folder.id.clone());
                let mut choices = vec![Choice::IntoNewFolder];
                choices.extend(
                    folders
                        .iter()
                        .filter(|folder| Some(&folder.id) != home.as_ref())
                        .map(|folder| Choice::Into {
                            folder: folder.id.clone(),
                            name: folder.name.clone(),
                        }),
                );
                if home.is_some() {
                    choices.push(Choice::OutOfFolder);
                }
                choices
            }
            About::Folder(id) => {
                let Some(place) = folders.iter().position(|folder| folder.id == *id) else {
                    return Vec::new();
                };
                let mut choices = vec![Choice::Rename];
                if place > 0 {
                    choices.push(Choice::Up);
                }
                if place + 1 < folders.len() {
                    choices.push(Choice::Down);
                }
                choices.push(Choice::Remove);
                choices
            }
        }
    }

    /// The folder that is being named right now, if a field is open:
    /// `Some(None)` for a new one.
    pub fn naming_folder(&self) -> Option<Option<&str>> {
        self.naming.as_ref().map(|naming| naming.folder.as_deref())
    }

    /// What the field for a folder's name holds right now, while it is
    /// open.
    pub fn folder_name_field(&self, cx: &App) -> Option<String> {
        self.naming
            .as_ref()
            .map(|naming| naming.field.read(cx).text().to_owned())
    }

    /// Opens the field for the name of a folder, gives it the keyboard and
    /// takes away the choices. `folder` is the folder that is renamed,
    /// `None` for a new one, into which `pane` goes if one is named.
    pub fn start_naming(
        &mut self,
        folder: Option<String>,
        pane: Option<PaneId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = match &folder {
            Some(id) => match self.overview.folders.iter().find(|known| known.id == *id) {
                Some(known) => known.name.clone(),
                // A listener as old as the last frame: the folder is gone.
                None => return,
            },
            None => String::new(),
        };
        self.choices = None;
        self.removing = None;
        self.drop_question();
        let field = cx.new(|cx| {
            let mut field = TextField::new(cx);
            field.set_text(old, cx);
            field.select_all(cx);
            field.set_placeholder(t!("sidebar.folder_placeholder").into_owned(), cx);
            field
        });
        let events = cx.subscribe_in(
            &field,
            window,
            |this, field, event: &TextFieldEvent, window, cx| {
                this.folder_field_event(field, event, window, cx)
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
        // The cursor waits where the name will stand.
        self.cursor = Some(match &folder {
            Some(id) => Target::Folder(id.clone()),
            None => Target::NewFolder,
        });
        self.naming = Some(FolderNaming {
            folder,
            pane,
            field,
            _subscriptions: [events, blurred],
        });
        let line = self
            .lines()
            .iter()
            .position(|line| Some(line.target()) == self.cursor);
        if let Some(line) = line {
            self.scroll.scroll_to_item(line);
        }
        cx.notify();
    }

    /// What the field for a folder's name says: an edit, Enter or Escape.
    fn folder_field_event(
        &mut self,
        field: &Entity<TextField>,
        event: &TextFieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.naming.as_ref();
        if !open.is_some_and(|naming| naming.field == *field) {
            return;
        }
        match event {
            // The field takes no character a name may not have, and no
            // more of them than a name may have: the rule of pane names.
            TextFieldEvent::Changed => {
                let typed = field.read(cx).text().to_owned();
                let accepted = crate::pane_names::accepted(&typed);
                if accepted != typed {
                    field.update(cx, |field, cx| field.set_text(accepted, cx));
                }
            }
            TextFieldEvent::Submitted => {
                let typed = field.read(cx).text().to_owned();
                let Some(naming) = self.naming.take() else {
                    return;
                };
                // An empty name makes no folder and changes no name.
                if let Ok(Some(name)) = crate::pane_names::normalized(&typed) {
                    match naming.folder {
                        Some(folder) => {
                            self.cursor = Some(Target::Folder(folder.clone()));
                            cx.emit(SidebarEvent::FolderRenameRequested { folder, name });
                        }
                        None => cx.emit(SidebarEvent::FolderCreateRequested {
                            name,
                            pane: naming.pane,
                        }),
                    }
                }
                self.focus_handle.focus(window, cx);
                cx.notify();
            }
            TextFieldEvent::Cancelled => {
                self.naming = None;
                self.focus_handle.focus(window, cx);
                cx.notify();
            }
        }
    }

    /// Shows what can be done with a pane or a folder, under its line, or
    /// takes it away if it is shown already.
    fn show_choices(&mut self, about: About, cx: &mut Context<Self>) {
        let target = about_target(&about);
        // A press comes from a listener as old as the last frame.
        if !self.stops().contains(&target) {
            return;
        }
        self.drop_question();
        self.removing = None;
        if self.choices.as_ref() == Some(&about) {
            self.choices = None;
        } else {
            self.choices = Some(about);
            self.cursor = Some(target);
            // The first choice comes into view with the line.
            let line = self
                .lines()
                .iter()
                .position(|line| matches!(line, Line::Choice { .. }));
            if let Some(line) = line {
                self.scroll.scroll_to_item(line);
            }
        }
        cx.notify();
    }

    /// Asks whether a folder is to be removed: the answer that removes it
    /// comes to stand under its heading. Nothing is removed here.
    fn ask_to_remove(&mut self, folder: String, cx: &mut Context<Self>) {
        let target = Target::Folder(folder.clone());
        if !self.stops().contains(&target) {
            return;
        }
        self.drop_question();
        self.choices = None;
        self.removing = Some(folder);
        self.cursor = Some(target);
        cx.notify();
    }

    /// Does what a line with a choice says.
    fn choose(
        &mut self,
        about: About,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choices = None;
        self.removing = None;
        match (about, choice) {
            (About::Pane(pane), Choice::IntoNewFolder) => {
                self.start_naming(None, Some(pane), window, cx);
                return;
            }
            (About::Pane(pane), Choice::Into { folder, .. }) => {
                self.cursor = Some(Target::Pane(pane));
                cx.emit(SidebarEvent::PaneFolderRequested {
                    pane,
                    folder: Some(folder),
                });
            }
            (About::Pane(pane), Choice::OutOfFolder) => {
                self.cursor = Some(Target::Pane(pane));
                cx.emit(SidebarEvent::PaneFolderRequested { pane, folder: None });
            }
            (About::Folder(folder), Choice::Rename) => {
                self.start_naming(Some(folder), None, window, cx);
                return;
            }
            (About::Folder(folder), choice @ (Choice::Up | Choice::Down)) => {
                self.cursor = Some(Target::Folder(folder.clone()));
                cx.emit(SidebarEvent::FolderMoveRequested {
                    folder,
                    up: choice == Choice::Up,
                });
            }
            (About::Folder(folder), Choice::Remove) => {
                self.ask_to_remove(folder, cx);
                return;
            }
            (About::Folder(folder), Choice::ConfirmRemove) => {
                cx.emit(SidebarEvent::FolderRemoveRequested { folder });
            }
            // No other pair is ever shown.
            _ => {}
        }
        cx.notify();
    }

    /// Takes the choices and the question about a folder away if the
    /// cursor has left them: they are open as long as the cursor is on
    /// their line or on one of them, and that is shown.
    fn settle_choices(&mut self) {
        if self.choices.is_none() && self.removing.is_none() {
            return;
        }
        let cursor = self.cursor();
        let on = |about: &About| match &cursor {
            Some(Target::Choice(other, _)) => other == about,
            Some(target) => *target == about_target(about),
            None => false,
        };
        if let Some(about) = &self.choices {
            if !on(about) {
                self.choices = None;
            }
        }
        if let Some(folder) = &self.removing {
            if !on(&About::Folder(folder.clone())) {
                self.removing = None;
            }
        }
    }

    /// How many sessions on a host run without a pane.
    fn sessions_on(&self, host: &str) -> usize {
        self.overview
            .hosts
            .iter()
            .find(|group| group.host == host)
            .map_or(0, |group| group.without_pane.len())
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
        for folder in &self.overview.folders {
            if folder.rows.iter().any(|row| row.pane == active) {
                return Some(if self.folded.folder(&folder.id) {
                    Target::Folder(folder.id.clone())
                } else {
                    Target::Pane(active)
                });
            }
        }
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
        self.cursor = Some(target);
        // First: an answer the cursor has left is no line any more, and the
        // lines below it move up.
        self.settle_question();
        self.settle_choices();
        let line = self
            .lines()
            .iter()
            .position(|line| Some(line.target()) == self.cursor);
        if let Some(line) = line {
            self.scroll.scroll_to_item(line);
        }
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
    /// to its pane, a group folds or unfolds, a session without a pane is
    /// opened, the answer under a session ends it, and a profile nothing of
    /// which is open is connected to.
    fn activate(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        // A click comes from a listener as old as the last frame; what it
        // was on may be gone, and a dark lamp does nothing. An answer is
        // only a stop while its question is open.
        if !self.stops().contains(&target) {
            return;
        }
        match &target {
            Target::Lamp => cx.emit(SidebarEvent::InboxRequested),
            Target::Pane(pane) => cx.emit(SidebarEvent::PaneChosen(*pane)),
            Target::Session(session) => {
                cx.emit(SidebarEvent::SessionOpenRequested {
                    profile: session.profile.clone(),
                    session: session.session.clone(),
                });
                // Whoever opens a session does not want it ended.
                self.drop_question();
                cx.notify();
            }
            Target::End(session) => {
                // The answer is given once. A key that is held down or the
                // second click of a double click says nothing more.
                if self.answered {
                    return;
                }
                cx.emit(SidebarEvent::SessionEndRequested {
                    profile: session.profile.clone(),
                    session: session.session.clone(),
                });
                // The answer stays where it is, and the cursor with it,
                // until the owner takes the session out of the list:
                // nothing moves at the moment something ends.
                self.answered = true;
                cx.notify();
            }
            // Nothing here remembers that it was asked: the line stays as
            // it is until the owner takes it away, and whether a second
            // wish opens a second pane is the owner's to decide.
            Target::Profile(profile) => cx.emit(SidebarEvent::ConnectRequested {
                profile: profile.clone(),
            }),
            Target::Host(_) | Target::Directory { .. } | Target::Folder(_) => {
                let folded = self.is_folded(&target);
                self.set_folded(&target, !folded, cx);
            }
            // The field has the keyboard while it is open.
            Target::NewFolder => {}
            Target::Choice(about, choice) => self.choose(about.clone(), choice.clone(), window, cx),
        }
    }

    fn is_folded(&self, target: &Target) -> bool {
        match target {
            Target::Host(host) => self.folded.host(host),
            Target::Directory { host, path } => self.folded.directory(host, path),
            Target::Folder(id) => self.folded.folder(id),
            Target::Lamp
            | Target::Pane(_)
            | Target::Session(_)
            | Target::End(_)
            | Target::Profile(_)
            | Target::NewFolder
            | Target::Choice(..) => false,
        }
    }

    /// Whether a group is folded away: a host, a directory of a host or a
    /// folder. Anything else is not.
    pub fn group_folded(&self, group: &Target) -> bool {
        self.is_folded(group)
    }

    /// Folds or unfolds a group for an AI client (`fold_group`), as the
    /// keys do, but the cursor stays where the user left it. What a
    /// folded group hides can no longer be answered: a question about a
    /// session that stood goes. Whether anything changed; a target that is
    /// no group changes nothing.
    pub fn fold_group(&mut self, group: &Target, folded: bool, cx: &mut Context<Self>) -> bool {
        if self.is_folded(group) == folded {
            return false;
        }
        match group {
            Target::Host(host) => self.folded.set_host(host, folded),
            Target::Directory { host, path } => self.folded.set_directory(host, path, folded),
            Target::Folder(id) => self.folded.set_folder(id, folded),
            Target::Lamp
            | Target::Pane(_)
            | Target::Session(_)
            | Target::End(_)
            | Target::Profile(_)
            | Target::NewFolder
            | Target::Choice(..) => return false,
        }
        if folded {
            self.drop_question();
        }
        self.settle_choices();
        cx.notify();
        true
    }

    /// Folds or unfolds a group. The lamp, the line of an agent, the line
    /// of a session and the line of a profile have nothing to fold.
    fn set_folded(&mut self, target: &Target, folded: bool, cx: &mut Context<Self>) {
        match target {
            Target::Host(host) => self.folded.set_host(host, folded),
            Target::Directory { host, path } => self.folded.set_directory(host, path, folded),
            Target::Folder(id) => self.folded.set_folder(id, folded),
            Target::Lamp
            | Target::Pane(_)
            | Target::Session(_)
            | Target::End(_)
            | Target::Profile(_)
            | Target::NewFolder
            | Target::Choice(..) => return,
        }
        // The cursor stays on the group, also if it was only there because
        // it had not been put anywhere yet.
        self.cursor = Some(target.clone());
        // On a group it is on no session.
        self.drop_question();
        self.settle_choices();
        cx.notify();
    }

    /// The left button went down on a line or on the lit lamp.
    fn clicked(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(target.clone());
        // A click elsewhere has left the question and the choices behind;
        // a click on a choice is on them.
        self.settle_choices();
        self.activate(target, window, cx);
        self.settle_question();
        cx.notify();
    }

    /// Asks whether a session is to be ended: the answer that ends it
    /// comes to stand under its line. Nothing ends here.
    fn ask_to_end(&mut self, session: SessionRow, cx: &mut Context<Self>) {
        let target = Target::Session(session.clone());
        // A press comes from a listener as old as the last frame; the
        // session may be gone or folded away.
        if !self.stops().contains(&target) {
            return;
        }
        // The cursor is on the session and never on the answer from the
        // start: Enter still opens the session, and ending it takes a step
        // on purpose.
        self.cursor = Some(target);
        self.choices = None;
        self.removing = None;
        self.asked = Some(session);
        // Asked anew, an answer that was given can be given again.
        self.answered = false;
        // The answer has to be read before it is given: it comes into view.
        let answer = self
            .lines()
            .iter()
            .position(|line| matches!(line, Line::End { .. }));
        if let Some(answer) = answer {
            self.scroll.scroll_to_item(answer);
        }
        cx.notify();
    }

    /// The right button went down on a session: that asks whether it is to
    /// be ended, and takes the question back if it was open.
    fn right_clicked(&mut self, session: SessionRow, cx: &mut Context<Self>) {
        if self.asked.as_ref() == Some(&session) {
            self.drop_question();
            cx.notify();
        } else {
            self.ask_to_end(session, cx);
        }
    }

    /// Takes the question back: its answer leaves the list. A cursor that
    /// was on the answer goes back to the session.
    fn drop_question(&mut self) {
        self.answered = false;
        let Some(asked) = self.asked.take() else {
            return;
        };
        if matches!(&self.cursor, Some(Target::End(session)) if *session == asked) {
            self.cursor = Some(Target::Session(asked));
        }
    }

    /// Takes the question back if the cursor has left it. A question is
    /// open as long as the cursor is on its session or on its answer, and
    /// they are shown.
    fn settle_question(&mut self) {
        let Some(asked) = &self.asked else {
            return;
        };
        let on_it = matches!(
            self.cursor(),
            Some(Target::Session(session) | Target::End(session)) if session == *asked
        );
        if !on_it {
            self.drop_question();
        }
    }

    fn move_up(&mut self, _: &MoveUp, _window: &mut Window, cx: &mut Context<Self>) {
        // While a folder is named, the keys are the field's.
        if self.naming.is_none() {
            self.move_cursor(false, cx);
        }
    }

    fn move_down(&mut self, _: &MoveDown, _window: &mut Window, cx: &mut Context<Self>) {
        if self.naming.is_none() {
            self.move_cursor(true, cx);
        }
    }

    fn activate_cursor(&mut self, _: &Activate, window: &mut Window, cx: &mut Context<Self>) {
        if self.naming.is_some() {
            return;
        }
        if let Some(cursor) = self.cursor() {
            self.activate(cursor, window, cx);
        }
    }

    fn show_choices_at_cursor(
        &mut self,
        _: &ShowChoices,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.naming.is_some() {
            return;
        }
        match self.cursor() {
            Some(Target::Pane(pane)) => self.show_choices(About::Pane(pane), cx),
            Some(Target::Folder(folder)) => self.show_choices(About::Folder(folder), cx),
            _ => {}
        }
    }

    fn rename_folder_at_cursor(
        &mut self,
        _: &RenameFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.naming.is_some() {
            return;
        }
        if let Some(Target::Folder(folder)) = self.cursor() {
            self.start_naming(Some(folder), None, window, cx);
        }
    }

    fn folder_up(&mut self, _: &FolderUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_folder_at_cursor(true, cx);
    }

    fn folder_down(&mut self, _: &FolderDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_folder_at_cursor(false, cx);
    }

    /// Alt+Up and Alt+Down on a folder: the way of the keyboard to what a
    /// drag of its heading does, one place at a time. At the top and at
    /// the bottom nothing is asked.
    fn move_folder_at_cursor(&mut self, up: bool, cx: &mut Context<Self>) {
        if self.naming.is_some() {
            return;
        }
        let Some(Target::Folder(folder)) = self.cursor() else {
            return;
        };
        let folders = &self.overview.folders;
        let Some(place) = folders.iter().position(|known| known.id == folder) else {
            return;
        };
        let can = if up {
            place > 0
        } else {
            place + 1 < folders.len()
        };
        if can {
            self.cursor = Some(Target::Folder(folder.clone()));
            cx.emit(SidebarEvent::FolderMoveRequested { folder, up });
            cx.notify();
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

    fn ask_cursor(&mut self, _: &AskToEnd, _window: &mut Window, cx: &mut Context<Self>) {
        // Only a session can be asked to end. On its answer the question
        // is open already, and a key that is held down changes nothing.
        if self.naming.is_some() {
            return;
        }
        match self.cursor() {
            Some(Target::Session(session)) => self.ask_to_end(session, cx),
            // Delete on a folder asks whether it is to be removed, in two
            // steps like ending a session.
            Some(Target::Folder(folder)) => self.ask_to_remove(folder, cx),
            _ => {}
        }
    }

    fn take_back(&mut self, _: &TakeBack, _window: &mut Window, cx: &mut Context<Self>) {
        self.drop_question();
        self.choices = None;
        self.removing = None;
        cx.notify();
    }

    /// The quiet way to a new folder, at the end of the first row: faint
    /// words that brighten under the pointer. A click opens the field for
    /// its name in the list.
    fn new_folder_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("sidebar-new-folder")
            .debug_selector(|| "sidebar-new-folder".into())
            .flex_none()
            .px(m(PAD_SMALL))
            .whitespace_nowrap()
            .text_size(m(TEXT_SMALL))
            .text_color(rgb(TEXT_FAINT))
            .cursor_pointer()
            .hover(|style| style.text_color(rgb(TEXT)))
            .child(t!("sidebar.new_folder").into_owned())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.start_naming(None, None, window, cx);
                }),
            )
    }

    /// The first row: a lit tile across the row while someone waits, a dark
    /// row that says so while nobody does. `width` is how wide the sidebar
    /// is, in measures of the default text size: the lamp says what is
    /// whole in it.
    fn lamp_row(waiting: usize, width: f32, on_cursor: bool, cx: &mut Context<Self>) -> Div {
        let lit = waiting > 0;
        let tile = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            // The text starts where the names of the hosts start.
            .px(m(LAMP_PAD))
            .rounded(m(RADIUS))
            .child(
                div()
                    .debug_selector(|| "sidebar-lamp-text".into())
                    .min_w_0()
                    // Should another typeface stand in for the terminal's,
                    // words that then have no room end with the sign of a
                    // cut.
                    .truncate()
                    .child(lamp_text_at(waiting, width)),
            );
        let tile = if lit {
            tile.bg(rgb(WAITING)).text_color(rgb(ON_LAMP))
        } else {
            tile.text_color(rgb(TEXT_FAINT))
        };
        div()
            .debug_selector(|| "sidebar-lamp".into())
            .h(m(ROW_HEIGHT))
            .flex_none()
            .flex()
            // The tile keeps a pixel away from the outline, so that the
            // outline of the cursor shows against the lit lamp.
            .p(m(OUTLINE))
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
                        this.clicked(Target::Lamp, window, cx);
                    }),
                )
            })
    }

    /// The foot of the sidebar: the way to the pages, laid out as
    /// [`foot_plan`] says for the width the sidebar has.
    ///
    /// The plan counts in measures of the default text size; at a larger
    /// size the sidebar is as much narrower in those measures.
    fn foot(&self, scale: f32, cx: &mut Context<Self>) -> Div {
        let texts = FootTexts::shown();
        let plan = foot_plan(self.width() / scale, &texts, self.ai_clients);
        let [overview, ssh, vault, ai, hooks, audit, settings, sessions] =
            PageKind::ALL.map(|page| self.page_entry(page, &texts, plan, cx));
        let foot = div()
            .debug_selector(|| "sidebar-foot".into())
            .flex_none()
            .flex()
            .flex_col();
        match plan.left {
            // One under the other, each as wide as the sidebar: six rows,
            // which is all the foot may take. The hooks and the log have no
            // row of their own there; the page about AI leads to both, and
            // a key opens the log.
            None => foot.children([overview, sessions, ssh, vault, ai, settings]),
            Some(left) => {
                // The way in comes first, across the foot, and under it
                // the sessions with the number of those that run: two
                // words too long to share a row at the usual width.
                let foot = foot
                    .child(overview)
                    .child(sessions)
                    .child(foot_row(left, ssh, vault))
                    .child(foot_row(left, ai, hooks));
                if plan.last {
                    foot.child(foot_row(left, audit, settings))
                } else {
                    foot.child(audit).child(settings)
                }
            }
        }
    }

    /// One entry of the foot: the way to a page. It is as high as a row
    /// and as wide as whoever places it lets it be.
    fn page_entry(
        &self,
        page: PageKind,
        texts: &FootTexts,
        plan: FootPlan,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selector = page.selector();
        let tag = page.tag();
        let open = self.open_page == Some(page);
        let event = page.event();
        // The word gives way last, and then it ends with the sign of a cut.
        let name = div()
            .debug_selector(move || format!("sidebar-foot-name-{tag}"))
            .min_w_0()
            .truncate()
            .child(texts.name(page).to_owned());
        // The id lets the entry repaint when the pointer comes or goes.
        let entry = div()
            .id(selector)
            .debug_selector(move || selector.into())
            .relative()
            .h(m(ROW_HEIGHT))
            .flex_none()
            .px(m(PAD))
            .flex()
            .items_center()
            .gap(m(PAD))
            .overflow_hidden()
            // The hairline over the entry is the entry's own, inside its
            // row: the foot is divided and no pixel higher for it.
            .border_t_1()
            .border_color(rgb(LINE))
            .text_color(rgb(TEXT_MUTED))
            // The pointer brings the brightness of the open page, never
            // its bar.
            .hover(|entry| entry.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .when(open, |entry| {
                entry
                    .bg(rgb(SURFACE_RAISED))
                    .text_color(rgb(TEXT))
                    .child(open_bar())
            })
            .child(name)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, window, cx| {
                    // The owner shows the page; the keyboard does not stop
                    // at the sidebar on the way.
                    window.prevent_default();
                    cx.emit(event.clone());
                }),
            );
        match page {
            // The number is never cut: beside it the word gives way.
            PageKind::Ai => {
                let word = plan.word.then(|| texts.connected().to_owned());
                entry
                    .justify_between()
                    .children(ai_count(self.ai_clients, word))
            }
            // The number of sessions that run, plain and bright like the
            // number of clients, and nothing while none runs.
            PageKind::Sessions => entry
                .justify_between()
                .children(sessions_count(self.running_sessions)),
            PageKind::Overview
            | PageKind::Ssh
            | PageKind::Vault
            | PageKind::Hooks
            | PageKind::Audit
            | PageKind::Settings => {
                let keys = texts.key(page).filter(|_| plan.keys);
                // The keys stand at the end of the entry, in the room the
                // word leaves. Should that room be less than was counted,
                // they are what is hidden, never the word.
                entry.children(keys.map(|keys| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .justify_end()
                        .child(key_hint(tag, keys))
                }))
            }
        }
    }

    /// One line of the list.
    fn line_row(
        &self,
        index: usize,
        line: &Line,
        on_cursor: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let left = PAD - OUTLINE + INDENT * line.depth() as f32;
        // An answer that is given is not to be chosen again: it does not
        // answer the pointer either.
        let given = matches!(line, Line::End { answered: true, .. });
        // A profile nothing of which is open is found by its place among
        // such profiles: the lines above it come and go with the panes.
        let profile_place = if let Line::Profile { place, .. } = line {
            Some(*place)
        } else {
            None
        };
        // A place one can go to answers the pointer as the pages under the
        // list do: its name brightens as well.
        let brightens = profile_place.is_some();
        // The id lets the line repaint when the pointer comes or goes.
        let row = div()
            .id(("sidebar-line", index))
            .debug_selector(move || match profile_place {
                Some(place) => format!("sidebar-profile-{place}"),
                None => format!("sidebar-line-{index}"),
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(m(PAD))
            .pr(m(PAD - OUTLINE))
            .overflow_hidden()
            .border_1()
            .border_color(outline(on_cursor))
            .when(!given, |row| {
                row.hover(move |style| {
                    let style = style.bg(rgb(SURFACE_RAISED));
                    if brightens {
                        style.text_color(rgb(TEXT))
                    } else {
                        style
                    }
                })
            });
        let row = match line {
            // What ends a program is never cut short: this line is as high
            // as its words need, and a row at least.
            Line::End { .. }
            | Line::Choice {
                choice: Choice::ConfirmRemove,
                ..
            } => row
                .min_h(m(ROW_HEIGHT))
                .py(m((ROW_HEIGHT - TEXT_LINE) / 2. - OUTLINE)),
            Line::Host { .. }
            | Line::Directory { .. }
            | Line::Agent(_)
            | Line::Pane(_)
            | Line::Session { .. }
            | Line::Profile { .. }
            | Line::Folder { .. }
            | Line::InFolder(_)
            | Line::NewFolder
            | Line::Choice { .. } => row.h(m(ROW_HEIGHT)),
        };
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
                // The name of a host keeps at least its first characters
                // beside the tag of its hooks; the tag says less before it
                // takes them.
                let kept = match line {
                    Line::Host { .. } => name.chars().count().min(HOST_NAME_KEPT),
                    _ => 0,
                };
                let name_cells = kept as f32 * CELL;
                let name = div()
                    .min_w(m(name_cells))
                    .flex_shrink(1.)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(name.clone());
                let name = match line {
                    // Directories differ at the end of their paths, so a
                    // path that does not fit is cut at its start.
                    Line::Directory { .. } => name.text_ellipsis_start(),
                    _ => name.text_ellipsis(),
                };
                // Only a host has sessions of its own.
                let sessions = if let Line::Host { host, .. } = line {
                    self.sessions_on(host)
                } else {
                    0
                };
                // Whether the hooks of an SSH host reach Mimir: a quiet tag
                // after its name. It stays whole; a long name is cut first,
                // down to its first characters. Where the tag would take
                // those, it says the same in fewer words.
                let hooks = match line {
                    Line::Host { host, .. } => self.host_hooks(host).map(|hooks| {
                        let locale = rust_i18n::locale();
                        let full = Tag {
                            text: host_hooks_text_in(hooks, false, &locale),
                            look: tags::TagLook::Quiet,
                        };
                        // The line less its insets and outline, the kept
                        // name, the gaps before the tag and the marks.
                        let room = width
                            - GAP
                            - left
                            - (PAD - OUTLINE)
                            - 2. * OUTLINE
                            - name_cells
                            - PAD
                            - tags::TAG_GAP
                            - marks_width(sessions, *folded, *tally);
                        let tag = if tags::tag_width(&full) <= room {
                            full
                        } else {
                            Tag {
                                text: host_hooks_text_in(hooks, true, &locale),
                                look: tags::TagLook::Quiet,
                            }
                        };
                        tags::chip(&tag, format!("sidebar-host-hooks-{index}")).ml(m(tags::TAG_GAP))
                    }),
                    _ => None,
                };
                let target = line.target();
                row.pl(m(left))
                    .text_color(rgb(TEXT_MUTED))
                    .child(name)
                    .children(hooks)
                    .children(group_marks(index, sessions, *folded, *tally))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.clicked(target.clone(), window, cx)
                        }),
                    )
            }
            Line::Agent(agent) | Line::Pane(agent) | Line::InFolder(agent) => {
                let pane = agent.pane;
                // The mark that the user lets simple AI commands run
                // unasked here stands right after the label and never gives
                // way, and "Server" and "isolated" after it never do either:
                // the label is cut first. The other tags, and in a folder the
                // host, take the room the label leaves: they give way before
                // it, whole or not at all.
                let (fixed, mut wanted): (Vec<Tag>, Vec<Tag>) =
                    agent.tags.iter().cloned().partition(|tag| {
                        tag.look == tags::TagLook::Unasked || tags::is_steadfast(tag)
                    });
                if let Some(host) = &agent.host {
                    wanted.push(Tag {
                        text: host.clone(),
                        look: tags::TagLook::Quiet,
                    });
                }
                let room = width
                    - GAP
                    - left
                    - PAD
                    - 2. * PAD_SMALL
                    - CELL
                    - CELL * agent.label.chars().count().min(LABEL_KEPT) as f32
                    - running_width(agent)
                    - fixed
                        .iter()
                        .map(|tag| tags::TAG_GAP + tags::tag_width(tag))
                        .sum::<f32>();
                let shown = tags::fitting(&wanted, room);
                let unasked = fixed
                    .iter()
                    .find(|tag| tag.look == tags::TagLook::Unasked)
                    .map(|tag| tags::chip(tag, format!("sidebar-simple-{}", pane.0)));
                let server = fixed
                    .iter()
                    .find(|tag| tags::is_server(tag))
                    .map(|tag| tags::chip(tag, format!("sidebar-server-{}", pane.0)));
                let isolated = fixed
                    .iter()
                    .find(|tag| tags::is_isolated(tag))
                    .map(|tag| tags::chip(tag, format!("sidebar-isolated-{}", pane.0)));
                let tag_row = (!shown.is_empty()).then(|| {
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
                // The digit stands at the very start of the line, in the
                // room the indentation leaves.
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
                // The tile has padding of its own; the marks still stand
                // two steps in.
                row.pl(m(left - PAD_SMALL))
                    .relative()
                    .when(self.active == Some(pane), |row| row.bg(rgb(SURFACE_RAISED)))
                    .children(digit)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(m(tags::TAG_GAP))
                            .child(state_tile(agent))
                            .children(unasked)
                            .children(server)
                            .children(isolated)
                            .children(tag_row),
                    )
                    .children(right_end(agent))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            // The owner gives the keyboard to the pane; it
                            // does not stop at the sidebar on the way.
                            window.prevent_default();
                            this.clicked(Target::Pane(pane), window, cx);
                            // And the row may follow the pointer into a
                            // folder or out of one.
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
            Line::Folder {
                id,
                name,
                folded,
                tally,
            } => {
                let renaming = self
                    .naming
                    .as_ref()
                    .filter(|naming| naming.folder.as_deref() == Some(id.as_str()));
                let folder = id.clone();
                let target = line.target();
                let label: AnyElement = match renaming {
                    Some(naming) => div()
                        .debug_selector(|| "sidebar-folder-field".into())
                        .flex_1()
                        .min_w_0()
                        .child(naming.field.clone())
                        .into_any_element(),
                    None => {
                        let folder = folder.clone();
                        // The name is a quiet way to rename: the pointer
                        // shows it, and a click opens the field.
                        div()
                            .id(("sidebar-folder-name", index))
                            .debug_selector(move || format!("sidebar-folder-name-{index}"))
                            .min_w_0()
                            .truncate()
                            .cursor_pointer()
                            .hover(|style| style.text_color(rgb(TEXT)))
                            .child(name.clone())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    // The field opens when the button is
                                    // let go without a move: a drag that
                                    // starts here moves the folder.
                                    this.hold_row(
                                        Dragged::Folder(folder.clone()),
                                        event.position,
                                        true,
                                    );
                                }),
                            )
                            .into_any_element()
                    }
                };
                // How many panes it holds; an empty one says so in words.
                let count = if tally.rows == 0 {
                    t!("sidebar.folder_empty").into_owned()
                } else {
                    tally.rows.to_string()
                };
                let count = (!*folded).then(|| {
                    div()
                        .debug_selector(move || format!("sidebar-folder-count-{index}"))
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(m(TEXT_SMALL))
                        .text_color(rgb(TEXT_FAINT))
                        .child(count)
                });
                let held = Dragged::Folder(folder.clone());
                let about = About::Folder(folder);
                let renamed_here = renaming.is_some();
                row.pl(m(left))
                    .text_color(rgb(TEXT_MUTED))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(m(PAD_SMALL))
                            .child(div().flex_none().w(m(INDENT / 2.)).child(FOLDER_MARK))
                            .child(label),
                    )
                    .children(count)
                    .children(folded_mark(*folded, *tally))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            // While its name is being edited the heading is
                            // the field's and does what it always did.
                            if renamed_here || event.click_count > 1 {
                                this.clicked(target.clone(), window, cx);
                                return;
                            }
                            // Folding waits for the button to be let go
                            // without a move: a drag moves the folder.
                            this.hold_row(held.clone(), event.position, false);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            this.show_choices(about.clone(), cx);
                        }),
                    )
            }
            Line::NewFolder => {
                let field = self.naming.as_ref().map(|naming| naming.field.clone());
                row.pl(m(left)).text_color(rgb(TEXT_MUTED)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(m(PAD_SMALL))
                        .child(div().flex_none().w(m(INDENT / 2.)).child(FOLDER_MARK))
                        .child(
                            div()
                                .debug_selector(|| "sidebar-folder-field".into())
                                .flex_1()
                                .min_w_0()
                                .children(field),
                        ),
                )
            }
            Line::Choice { about, choice } => {
                let chosen = line.target();
                let selector = match (about, choice) {
                    (_, Choice::Into { folder, .. }) => format!("sidebar-choice-into-{folder}"),
                    (_, other) => format!("sidebar-choice-{}", choice_tag(other)),
                };
                // The answer that removes a folder is read before it is
                // given: brighter, and never cut short.
                let confirm = *choice == Choice::ConfirmRemove;
                row.pl(m(left - INDENT + MARK_STEP))
                    .text_color(rgb(if confirm { TEXT } else { TEXT_MUTED }))
                    .child(
                        div()
                            .debug_selector(move || selector)
                            .flex_1()
                            .min_w_0()
                            .when(!confirm, |words| words.truncate())
                            .child(choice_words(choice)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            // A choice may give the keyboard to the field
                            // for a name: the press goes no further, so
                            // that nothing takes it back on its way.
                            window.prevent_default();
                            cx.stop_propagation();
                            // The second click of a double click is no
                            // second wish.
                            if event.click_count <= 1 {
                                this.clicked(chosen.clone(), window, cx);
                            }
                        }),
                    )
            }
            Line::Session { session, tail } => {
                let asked = self.asked.as_ref() == Some(session);
                let chosen = line.target();
                let session = session.clone();
                row.pl(m(left))
                    .text_color(rgb(TEXT_MUTED))
                    // The session a question is about is picked out, so
                    // that the answer under it is read with it.
                    .when(asked, |row| row.bg(rgb(SURFACE_RAISED)))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(m(PAD_SMALL))
                            // The mark is made of dots: in the brighter
                            // text it weighs as much as the words.
                            .child(
                                div()
                                    .flex_none()
                                    .w(m(INDENT / 2.))
                                    .text_color(rgb(TEXT))
                                    .child(WITHOUT_PANE_MARK),
                            )
                            // The words, and what runs there since when:
                            // where the room is short, they give way.
                            .child(
                                div()
                                    .debug_selector(move || {
                                        format!("sidebar-line-{index}-session-text")
                                    })
                                    .min_w_0()
                                    .truncate()
                                    .child(self.session_text(&session)),
                            ),
                    )
                    // The end of the name tells the sessions apart and is
                    // never cut short.
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(m(TEXT_SMALL))
                            .child(tail.clone()),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            // The owner opens a pane and gives it the
                            // keyboard; it does not stop at the sidebar on
                            // the way.
                            window.prevent_default();
                            // The second click of a double click is no
                            // second wish.
                            if event.click_count <= 1 {
                                this.clicked(chosen.clone(), window, cx);
                            }
                        }),
                    )
                    // The keyboard comes to the sidebar with this press:
                    // the question is open while it stays, and Escape
                    // takes it back.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            this.right_clicked(session.clone(), cx);
                        }),
                    )
            }
            Line::End { answered, .. } => {
                let answer = line.target();
                // The answer starts under the words of its session, behind
                // the mark. It is in the brighter text, because here
                // something is decided, and faint once it is.
                row.pl(m(left - INDENT + MARK_STEP))
                    .text_color(rgb(if *answered { TEXT_FAINT } else { TEXT }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(t!("sidebar.end_session").into_owned()),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            // The second click of a double click is no
                            // second wish.
                            if event.click_count <= 1 {
                                this.clicked(answer.clone(), window, cx);
                            }
                        }),
                    )
            }
            Line::Profile { profile, place } => {
                let place = *place;
                let chosen = line.target();
                // Each such line is a group of its own, so that its words
                // answer the pointer anywhere on it.
                let group: SharedString = format!("sidebar-profile-{place}").into();
                // The mark stands where the name of a host starts and is
                // as wide as a step: the name behind it is on the grid. It
                // is as bright as the name and brightens with it; its thin
                // strokes weigh less than letters as it is.
                let mark = div()
                    .debug_selector(move || format!("sidebar-profile-{place}-mark"))
                    .flex_none()
                    .w(m(INDENT))
                    .child(PROFILE_MARK);
                // The name tells such profiles apart. It gives way last,
                // and then it ends with the sign of a cut.
                let name = div()
                    .debug_selector(move || format!("sidebar-profile-{place}-name"))
                    .min_w_0()
                    .truncate()
                    .child(profile.label.clone());
                // What choosing the line does, in the room the name leaves:
                // these words are the same in every such line and are what
                // gives way. The room between them and the name is part of
                // them, so that it costs a short name nothing while they
                // are not shown.
                let words = div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .min_w_0()
                            .pl(m(PAD))
                            .truncate()
                            .text_size(m(TEXT_SMALL))
                            .text_color(rgb(TEXT_MUTED))
                            .child(t!("sidebar.connect").into_owned()),
                    );
                // They are there where the keyboard is, and wait for the
                // pointer elsewhere. Hidden, they keep their room, so that
                // nothing moves when they come. A test finds them only
                // where they are sure to be painted: an element that is
                // hidden has bounds as well.
                let words = if on_cursor {
                    words.debug_selector(move || format!("sidebar-profile-{place}-words"))
                } else {
                    words
                        .invisible()
                        .group_hover(group.clone(), |style| style.visible())
                };
                row.pl(m(left))
                    .gap(m(0.))
                    .group(group)
                    // Room above the first of them, so that they are not
                    // read as part of the host above.
                    .when(place == 0 && index > 0, |row| row.mt(m(PAD)))
                    // As bright as the name of a host: this name is read to
                    // be chosen. Brighter where the keyboard is, as under
                    // the pointer.
                    .text_color(rgb(if on_cursor { TEXT } else { TEXT_MUTED }))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .child(mark)
                            .child(name)
                            // A server says so right after its name; the
                            // tag stays whole, the name is cut first.
                            .children(profile.server.then(|| {
                                tags::chip(
                                    &tags::server_tag(),
                                    format!("sidebar-profile-{place}-server-chip"),
                                )
                                .debug_selector(move || format!("sidebar-profile-{place}-server"))
                                .flex_none()
                                .ml(m(tags::TAG_GAP))
                            })),
                    )
                    .child(words)
                    // Nothing answers the right button here: there is
                    // nothing on this line to end or to delete.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            // The owner opens a pane and gives it the
                            // keyboard; it does not stop at the sidebar on
                            // the way.
                            window.prevent_default();
                            // The second click of a double click is no
                            // second wish.
                            if event.click_count <= 1 {
                                this.clicked(chosen.clone(), window, cx);
                            }
                        }),
                    )
            }
        }
    }
}

/// How many characters of a label a row keeps before its tags have room.
const LABEL_KEPT: usize = 12;

/// How many characters of its name the line of a host keeps beside the
/// tag of its hooks (all of a shorter name): enough to tell the hosts
/// apart. The tag takes its short form before the name gets fewer.
pub const HOST_NAME_KEPT: usize = 6;

/// What the tag of the hooks of a host says, in `locale`: the words of the
/// page "Hooks", or in a narrow sidebar the same state in fewer words. The
/// state is in the words, so it reads without the colour.
pub fn host_hooks_text_in(tag: crate::hooks_page::HooksTag, short: bool, locale: &str) -> String {
    use crate::hooks_page::HooksTag;
    let key = match (tag, short) {
        (HooksTag::On, _) => "hooks.host_tag_on",
        (HooksTag::Off, _) => "hooks.host_tag_off",
        (HooksTag::NotKnown, _) => "hooks.host_tag_not_known",
        (HooksTag::OnWithoutEvents, false) => "hooks.host_tag_no_events",
        (HooksTag::OnWithoutEvents, true) => "sidebar.hooks_short_no_events",
    };
    t!(key, locale = locale).into_owned()
}

/// How wide the marks at the right end of the line of a group are
/// ([`group_marks`]), with the gap before them, at the default text size.
fn marks_width(without_pane: usize, folded: bool, tally: Tally) -> f32 {
    let sessions = without_pane_text(without_pane).map(|text| text.chars().count() as f32 * CELL);
    let folded = folded.then(|| {
        let count = tally.lamp().map_or(tally.rows, |(_, count)| count);
        count.to_string().chars().count() as f32 * CELL_SMALL + 2. * PAD_SMALL
    });
    match (sessions, folded) {
        (None, None) => 0.,
        (Some(one), None) | (None, Some(one)) => PAD + one,
        (Some(sessions), Some(folded)) => PAD + sessions + PAD + folded,
    }
}

/// How wide what runs is at the end of a row, at the default text size.
/// The least width of the sidebar at the default text size: room for a
/// mark and a few characters ([`SIDEBAR_MIN_WIDTH`]), and on every line of
/// a pane for its marks that never give way, whole, beside the mark of
/// its state and what runs at its end: the label gives way first, to
/// nothing. The same sums as the room of a line in [`Sidebar::line_row`],
/// with no room for the label.
pub fn least_width_of(lines: &[Line]) -> f32 {
    marks_width_of(lines).max(SIDEBAR_MIN_WIDTH)
}

/// The width at the default text size the lines need for their marks that
/// never give way, whole; 0 where no line has one.
pub fn marks_width_of(lines: &[Line]) -> f32 {
    lines
        .iter()
        .filter_map(|line| match line {
            Line::Agent(agent) | Line::Pane(agent) | Line::InFolder(agent) => {
                let fixed: f32 = agent
                    .tags
                    .iter()
                    .filter(|tag| tag.look == tags::TagLook::Unasked || tags::is_steadfast(tag))
                    .map(|tag| tags::TAG_GAP + tags::tag_width(tag))
                    .sum();
                (fixed > 0.).then(|| {
                    let left = PAD - OUTLINE + INDENT * line.depth() as f32;
                    GAP + left + PAD + 2. * PAD_SMALL + CELL + running_width(agent) + fixed
                })
            }
            _ => None,
        })
        .fold(0., f32::max)
        .ceil()
}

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

/// The name of a choice for tests.
fn choice_tag(choice: &Choice) -> &'static str {
    match choice {
        Choice::IntoNewFolder => "new-folder",
        Choice::Into { .. } => "into",
        Choice::OutOfFolder => "out",
        Choice::Rename => "rename",
        Choice::Up => "up",
        Choice::Down => "down",
        Choice::Remove => "remove",
        Choice::ConfirmRemove => "confirm-remove",
    }
}

/// The line the choices about a pane or a folder stand under.
fn about_target(about: &About) -> Target {
    match about {
        About::Pane(pane) => Target::Pane(*pane),
        About::Folder(folder) => Target::Folder(folder.clone()),
    }
}

/// What a line with a choice says.
fn choice_words(choice: &Choice) -> String {
    match choice {
        Choice::IntoNewFolder => t!("sidebar.into_new_folder").into_owned(),
        Choice::Into { name, .. } => t!("sidebar.into_folder", name = name).into_owned(),
        Choice::OutOfFolder => t!("sidebar.out_of_folder").into_owned(),
        Choice::Rename => t!("sidebar.rename_folder").into_owned(),
        Choice::Up => t!("sidebar.folder_up").into_owned(),
        Choice::Down => t!("sidebar.folder_down").into_owned(),
        Choice::Remove => t!("sidebar.remove_folder").into_owned(),
        Choice::ConfirmRemove => t!("sidebar.confirm_remove_folder").into_owned(),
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

/// A row of the foot with two entries: the first as wide as the left
/// column (in measures of the default text size, as the plan counts), the
/// second in the room that is left, behind a hairline of its own.
fn foot_row(left: f32, first: Stateful<Div>, second: Stateful<Div>) -> Div {
    div()
        .h(m(ROW_HEIGHT))
        .flex_none()
        .flex()
        .child(first.w(m(left)))
        .child(second.flex_1().min_w_0().border_l_1())
}

/// The mark of the page that is open: a bar down the left edge of its
/// entry, inside its hairlines, in the colour of text. It is a shape of
/// its own, so that the open page is told from the entry under the
/// pointer, which is as bright, and without telling shades apart. It takes
/// no room: the word stays where it is when a page opens.
fn open_bar() -> Div {
    div()
        .debug_selector(|| "sidebar-foot-open".into())
        .absolute()
        .left_0()
        .top_0()
        .h_full()
        .w(m(OPEN_BAR))
        .bg(rgb(TEXT))
}

/// How many sessions of agents run, for the end of the entry for the
/// sessions: nothing while none runs. Never cut short.
fn sessions_count(running: usize) -> Option<Div> {
    (running > 0).then(|| {
        div()
            .debug_selector(|| "sidebar-foot-sessions-count".into())
            .flex_none()
            .whitespace_nowrap()
            .text_color(rgb(TEXT))
            .child(running.to_string())
    })
}

/// How many AI clients are connected, for the end of the entry for AI:
/// nothing while there are none. The number is plain and bright, as the
/// numbers in the list are; a tile would be a lamp, and no lamp is lit for
/// a client. The word for the number follows where the plan found room for
/// it. Neither is ever cut short.
fn ai_count(clients: usize, word: Option<String>) -> Option<Div> {
    if clients == 0 {
        return None;
    }
    let number = div()
        .debug_selector(move || format!("sidebar-foot-count-{clients}"))
        .flex_none()
        .text_color(rgb(TEXT))
        .child(clients.to_string());
    let word = word.map(|word| {
        div()
            .debug_selector(|| "sidebar-foot-count-word".into())
            .flex_none()
            .text_color(rgb(TEXT_MUTED))
            .child(word)
    });
    Some(
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(m(PAD_SMALL))
            .whitespace_nowrap()
            .text_size(m(TEXT_SMALL))
            .child(number)
            .children(word),
    )
}

/// The keys that open a page, each in its cap as the pages show keys, but
/// small and faint: they stand beside a word and are read once.
fn key_hint(tag: &'static str, shortcut: &str) -> Div {
    let caps = page::key_pieces(shortcut).into_iter().map(|key| {
        div()
            .h(m(CAP))
            .min_w(m(CAP))
            .flex_none()
            .px(m(PAD_SMALL))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(rgb(LINE))
            .rounded(m(RADIUS))
            .whitespace_nowrap()
            .child(key)
    });
    div()
        .debug_selector(move || format!("sidebar-foot-keys-{tag}"))
        .flex_none()
        .flex()
        .items_center()
        .gap(m(PAD_SMALL))
        .text_size(m(TEXT_SMALL))
        .text_color(rgb(TEXT_FAINT))
        .children(caps)
}

/// The mark and the label of a pane. A state that lights a lamp makes the
/// two a lit tile; the other states only differ in their mark and in how
/// bright they are. The tab of an agent at the top of the window is built
/// around the same tile (`crate::agent_tabs`), so that one pane looks the
/// same in both places.
pub(crate) fn state_tile(agent: &AgentRow) -> Div {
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
        None => div().flex_none().w(m(INDENT / 2.)),
    };
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(m(PAD_SMALL))
        .px(m(PAD_SMALL))
        .rounded(m(RADIUS))
        .overflow_hidden()
        .text_color(rgb(colour))
        .when_some(lamp, |tile, lamp| tile.bg(rgb(lamp)))
        .child(mark)
        .child(div().min_w_0().truncate().child(agent.label.clone()))
}

/// What stands at the right end of the line of a pane: how many subagents
/// its agent runs and what it waits for, then the tool that runs (or the
/// mark of a pane that is put away).
fn right_end(agent: &AgentRow) -> Option<Div> {
    let note = manager_note(agent);
    let running = running(agent);
    if note.is_none() && running.is_none() {
        return None;
    }
    // The words of a manager may be cut short where the room is narrow;
    // the tool that runs and the mark never are.
    Some(
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(m(PAD))
            .children(note)
            .children(running),
    )
}

/// How many subagents the agent of a pane runs and what it waits for, in
/// words; nothing for a pane without an agent, or with nothing to say.
/// Where the room is narrow they end with the sign of a cut, as the label
/// does.
fn manager_note(agent: &AgentRow) -> Option<Div> {
    agent.state?;
    let words = agent.manager.words()?;
    let pane = agent.pane;
    Some(
        div()
            .debug_selector(move || format!("sidebar-manager-{pane}"))
            .min_w_0()
            .truncate()
            .text_size(m(TEXT_SMALL))
            .text_color(rgb(TEXT_MUTED))
            .child(words),
    )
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
    let pane = agent.pane;
    let duration = tool.running_for.map(|running_for| {
        div()
            .debug_selector(move || format!("sidebar-running-{pane}-duration"))
            .child(format_duration(running_for))
    });
    Some(
        div()
            .flex_none()
            .flex()
            .gap(m(PAD))
            .whitespace_nowrap()
            .text_size(m(TEXT_SMALL))
            .text_color(rgb(TEXT_MUTED))
            .child(
                div()
                    .debug_selector(move || format!("sidebar-running-{pane}-name"))
                    .child(tool.name.clone()),
            )
            .children(duration),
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
        .px(m(PAD_SMALL))
        .rounded(m(RADIUS))
        .text_size(m(TEXT_SMALL));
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

/// What stands at the right end of the line of a group. For a host that is
/// first the number of its sessions that run without a pane, whether the
/// host is folded or not, so that folding hides none of them; then what
/// [`folded_mark`] says.
fn group_marks(index: usize, without_pane: usize, folded: bool, tally: Tally) -> Option<Div> {
    let sessions = without_pane_text(without_pane).map(|text| {
        div()
            .debug_selector(move || format!("sidebar-line-{index}-without-pane-{without_pane}"))
            .flex_none()
            .whitespace_nowrap()
            // As bright as the mark in the lines of the sessions. It is no
            // lamp: nobody waits, and nothing has failed.
            .text_color(rgb(TEXT))
            .child(text)
    });
    match (sessions, folded_mark(folded, tally)) {
        (None, folded) => folded,
        (sessions, folded) => Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(m(PAD))
                .children(sessions)
                .children(folded),
        ),
    }
}

impl Focusable for Sidebar {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_keyboard = self.focus_handle.is_focused(window);
        if !has_keyboard {
            // A question is open only while the keys come here. Who has
            // gone elsewhere has not said yes, and the answer that ends a
            // session must not lie in wait for a stray click. The same
            // holds for the answer that removes a folder, and the choices.
            self.drop_question();
            self.choices = None;
            self.removing = None;
        }
        let waiting = waiting_count(&self.overview);
        let lines = self.lines();
        let width = self.width();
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

        // Whatever counts what fits counts in measures of the default text
        // size: at a larger one the sidebar is as much narrower in them.
        let scale = scale(window);
        // Where a dragged row would go, and the row itself, faint: over
        // the rows, so that nothing in the list moves while it is dragged.
        let marks = self.drop_marks(&lines);
        let held = self
            .row_drag
            .as_ref()
            .filter(|drag| drag.moved)
            .map(|drag| drag.dragged.clone());
        let mut rows = Vec::with_capacity(lines.len());
        for (index, line) in lines.iter().enumerate() {
            let on_cursor = cursor
                .as_ref()
                .is_some_and(|cursor| line.target() == *cursor);
            let lifted = held.as_ref().is_some_and(|held| held.holds(line));
            let row = self
                .line_row(index, line, on_cursor, width / scale, cx)
                .relative()
                .when(lifted, |row| row.opacity(LIFTED))
                .children(marks.get(&index).map(|mark| mark_element(*mark)));
            rows.push(row);
        }
        // What this frame paints, line by line: a drag is read against it
        // and against where the list lays these lines out.
        self.painted = lines;
        let ghost = self.ghost(scale);
        let pointer = self.pointer_listener(cx);
        let lamp = Self::lamp_row(waiting, width / scale, cursor == Some(Target::Lamp), cx);
        let foot = self.foot(scale, cx);

        div()
            .debug_selector(|| "sidebar".into())
            .w(px(width))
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
            .on_action(cx.listener(Self::ask_cursor))
            // Escape is taken only while there is a question to take back.
            // Otherwise it goes on to whoever else listens for it, such as
            // the workspace that gives up a drag.
            .when(
                self.asked.is_some() || self.choices.is_some() || self.removing.is_some(),
                |sidebar| sidebar.on_action(cx.listener(Self::take_back)),
            )
            .on_action(cx.listener(Self::show_choices_at_cursor))
            .on_action(cx.listener(Self::rename_folder_at_cursor))
            .on_action(cx.listener(Self::folder_up))
            .on_action(cx.listener(Self::folder_down))
            .capture_key_down(cx.listener(Self::cancel_on_escape))
            // Drawn in software, the ground of the sidebar was a third of the
            // work of every key press (docs/SPEC.md, "Eingabe ohne spürbare
            // Verzögerung"); there it is left to the cleared window, and the
            // hairline sets the sidebar apart.
            .when(
                cx.try_global::<crate::terminal::Drawing>()
                    .is_none_or(|drawing| drawing.fill_background),
                |sidebar| sidebar.bg(rgb(SURFACE)),
            )
            .border_r_1()
            .border_color(rgb(LINE))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT))
            .child(brand_row(scale, self.new_folder_button(cx)))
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
            // The hairline under the list is the foot's own: its first row
            // draws it.
            .child(foot)
            .child(pointer)
            .children(ghost)
    }
}

/// How visible the row is that is being dragged: it is still there, and
/// its ghost is the one that moves.
const LIFTED: f32 = 0.4;

/// A mark of where a dragged row would go, laid over a row: it takes no
/// room. The veil is the one laid over a pane where a dragged pane would
/// go; the line is as thick as two hairlines, in the colour of text.
fn mark_element(mark: Mark) -> Div {
    let line = || div().absolute().left_0().w_full().h(px(2.)).bg(rgb(TEXT));
    match mark {
        Mark::Veil(selector) => {
            let veil = div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(rgba(DROP_VEIL));
            match selector {
                Some(selector) => veil.debug_selector(move || selector.into()),
                None => veil,
            }
        }
        Mark::Above(selector) => line().top_0().debug_selector(move || selector.into()),
        Mark::Below(selector) => line().bottom_0().debug_selector(move || selector.into()),
    }
}
