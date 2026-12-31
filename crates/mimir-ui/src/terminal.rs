//! The terminal pane: paints a `mimir_term::Terminal` and owns selection,
//! scrolling and copying. The program in the pane never draws a selection
//! (docs/SPEC.md, section "Terminal und Copy/Paste").
//!
//! The mouse is Mimir's unless the program asked for it (mouse reporting,
//! xterm's modes 1000, 1002 and 1003), as tmux, vim and the menus of an
//! agent do. Then presses, releases and the wheel go to the program as
//! reports (`mimir_term::encode_mouse`), and movement as far as it asked:
//! no selection starts, no menu opens and the middle button pastes nothing.
//! With Shift held the mouse stays Mimir's for that gesture: Shift and a
//! drag selects, Shift and the right button opens the menu, Shift and the
//! middle button pastes. The pane header says while the program has the
//! mouse (`program_has_mouse`). A program on the alternate screen that did
//! not take the mouse gets the wheel as the arrow keys Up and Down, as long
//! as it leaves xterm's mode 1007 set: there is no scrollback there.
//!
//! An address on the web in what the pane shows can be chosen with Ctrl and
//! a click, also where the terminal broke it over rows. While Ctrl is held
//! and the pointer is on such an address, it is underlined on all its rows.
//! The pane opens nothing itself: it tells its owner
//! ([`TerminalViewEvent::LinkChosen`]). What an address is, and where the
//! addresses are in the grid, is `mimir_term::links`'s to say. Without Ctrl
//! nothing of this is looked for or painted.
//!
//! A program can link words to a target that does not stand there (OSC 8):
//! Claude Code shows "MR !222" and means the page of the merge request. Such
//! a link is chosen like an address, and the target is what is chosen.
//! Because the words do not say where it leads, a line at the foot of the
//! pane shows the target while the link is underlined, and says so when the
//! words name another address.
//!
//! A merge request or an issue named by its number (`!243`, `#17`) is a link
//! of the same kind, once the owner has told the pane the Git remote of its
//! directory ([`TerminalView::set_remote`]): with Ctrl it is underlined, the
//! line at the foot shows the address Mimir made from the remote, and Ctrl
//! and a click chooses that address. Which text is a reference is
//! `mimir_term::references`'s to say; the address is made from the remote
//! and the number alone ([`crate::agent_panel::reference_address`]), never
//! from other text on the screen. Without a remote a reference is text.
//! The pane asks its owner for the remote ([`TerminalViewEvent::RemoteWanted`])
//! when Ctrl goes down over it, when its menu opens and at a click with Ctrl
//! on a reference, and not again for [`REMOTE_FRESH`] after an answer,
//! unless Enter was pressed since.

use crate::agent_panel::{names_another_address, reference_address};
use crate::answer_rest::{Standing, ANSWER_REST};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme;
use mimir_proto::ssh::{KnownHostsCheck, OnlyChosenBlocked, OtherKeysAnswer, UnconfirmedWay};
use std::time::{Duration, Instant};

use std::path::PathBuf;

mod ime;
pub use ime::MAX_TYPED;

use gpui::{
    actions, div, fill, outline, point, prelude::*, px, relative, rgb, rgba, size, App,
    BorderStyle, Bounds, ClipboardEntry, ClipboardItem, ContentMask, Context, CursorStyle,
    DispatchPhase, ElementId, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable,
    FontStyle, FontWeight, Global, GlobalElementId, Hitbox, HitboxBehavior, ImageFormat,
    InspectorElementId, KeyBinding, KeyDownEvent, LayoutId, Modifiers, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent,
    SharedString, StrikethroughStyle, Style, Subscription, Task, TextAlign, TextRun,
    UnderlineStyle, Window,
};
use rust_i18n::t;

use mimir_term::{
    as_one_line, encode_key, encode_mouse, link_at, reference_at, search, search_rows,
    without_box_frame, GridPoint, KeyModifiers, Link, Mark, MouseAction,
    MouseButton as ReportedButton, MouseReporting, Reference, Run, SearchMatch, Selection,
    Terminal, MAX_COLUMNS, MAX_SCREEN_LINES,
};

mod copying;
mod link_stood;

pub use link_stood::LINK_REST;

actions!(
    terminal,
    [
        /// Copies the selection to the clipboard.
        Copy,
        /// Pastes the clipboard into the program.
        Paste,
        /// Scrolls one screen back into the scrollback.
        ScrollPageUp,
        /// Scrolls one screen towards the live screen.
        ScrollPageDown,
        /// Opens the search in the scrollback, or goes back into it.
        Search,
        /// Goes to the place found before the one the search stands on.
        SearchOlder,
        /// Goes to the place found after the one the search stands on.
        SearchNewer,
        /// Copies what the last command wrote.
        CopyLastOutput,
        /// Copies the selection without its line breaks.
        CopyAsOneLine,
        /// Opens the menu of the pane at the cursor, for the arrow keys.
        ShowMenu,
    ]
);

/// What a terminal pane asks of its owner. The pane itself never talks to
/// the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalViewEvent {
    /// Typed input for the program.
    Input(Vec<u8>),
    /// A copy left something out: what `blanked` cells hold, because the
    /// screen does not show it, or the frame of a box. The owner tells
    /// the user, who can have it all the same ("Copy raw" in the menu of
    /// the pane).
    CopyLeftOut { blanked: usize, frame: bool },
    /// Text the user wants to paste; the owner applies the paste rules.
    /// `confirmed` is the user's yes to a question from `ask_to_paste`.
    Paste { text: String, confirmed: bool },
    /// The clipboard holds a picture and no text, and the user pasted. The
    /// owner knows whether the pane is on a host, where a picture is put
    /// as a file.
    PasteImage { bytes: Vec<u8>, format: ImageFormat },
    /// Files of another program were dropped onto the pane.
    FilesDropped(Vec<PathBuf>),
    /// The output that was just copied is not whole: its start has left
    /// the scrollback. The owner tells the user.
    OutputIncomplete,
    /// The user chose an address on the web that the pane shows, with Ctrl
    /// and a click. It is the text in the cells the user clicked on, the
    /// rows joined, or the target the program linked those cells to
    /// (OSC 8), and it has passed the rule for such addresses
    /// (`mimir_term::links::is_web_link`). The pane opens nothing itself:
    /// its owner does, and only this event leads to it.
    LinkChosen(String),
    /// The pane would show references such as `!243` as links and needs
    /// the Git remote of its directory for that: the owner answers with
    /// [`TerminalView::set_remote`]. Asked only of an owner that said it
    /// tells the remote ([`TerminalView::watch_remote`]), and not while a
    /// question is on its way or the last answer is younger than
    /// [`REMOTE_FRESH`].
    RemoteWanted,
    /// The user chose "Name pane" in the context menu. The owner opens the
    /// field for the name.
    RenameRequested,
    /// The user answered the question from `ask_to_close` with "Close":
    /// the pane is to be closed and its program ended.
    CloseConfirmed,
    /// The user wants the pane to go while its session runs on: from the
    /// question from `ask_to_close` or from the context menu. Offered only
    /// where the owner said the pane can be detached.
    DetachRequested,
    /// The user chose the entry about simple AI commands in the context
    /// menu: the owner asks the core to switch them the other way round
    /// from what it told the pane ([`TerminalView::set_simple_commands_unasked`]).
    SimpleCommandsRequested,
    /// The user asked in the menu to switch auto mode of this pane.
    AutoModeRequested,
    /// The user asked in the menu to end auto mode of every pane.
    AutoAllOffRequested,
    /// The user asked in the menu to let AI clients talk to the program of
    /// this pane, or to end that.
    TalkingRequested,
    /// The user chose "Insert public key…" in the context menu: the owner
    /// offers the SSH keys of Mimir to write the command that puts one on
    /// the host into this pane, without Enter, or to copy it. The user's
    /// own act alone: no tool leads here.
    PublicKeyRequested,
    /// The user answered the question about the other keys of the SSH
    /// settings ([`TerminalView::ask_about_keys`]): `answer` is `None` for
    /// "Cancel"; `always` keeps it for the profile. The user's own act
    /// alone: no tool leads here.
    KeysAnswered {
        answer: Option<OtherKeysAnswer>,
        always: bool,
    },
    /// The user answered the question about where a profile without a seal
    /// that counts leads ([`TerminalView::ask_about_way`]): `connect` is
    /// `false` for "Cancel". The user's own act alone: no tool leads here.
    WayAnswered { connect: bool },
    /// The user chose "Record of the agents" in the context menu: the
    /// owner shows the page "Verlauf" for this pane (docs/SPEC.md,
    /// "Aufzeichnung der Agenten", "Im Fenster").
    RecordRequested,
    /// The pane has room for this many cells; the last two are the size of
    /// one cell in pixels.
    Resize {
        columns: u16,
        rows: u16,
        cell_width: u16,
        cell_height: u16,
    },
}

/// How panes are drawn in this program. Set once at the start; without it
/// everything is painted.
pub struct Drawing {
    /// Whether a pane paints its background. With software rendering every
    /// painted area costs time on each key press, and a window that was
    /// cleared is black already, which is the colour of the terminal's
    /// background. There the background is left out.
    pub fill_background: bool,
}

impl Global for Drawing {}

const KEY_CONTEXT: &str = "Terminal";
const SEARCH_CONTEXT: &str = "TerminalSearch";
/// How wide the search lies over the top right corner of a pane.
const SEARCH_WIDTH: f32 = 320.;
/// How long output has to be quiet before an open search counts again.
const SEARCH_QUIET: Duration = Duration::from_millis(250);

/// An open search in the scrollback.
struct OpenSearch {
    field: Entity<TextField>,
    /// What is searched for, as the field has it.
    query: String,
    /// Every place in screen and scrollback, the oldest first.
    places: Vec<SearchMatch>,
    /// The place the search stands on.
    current: Option<usize>,
    /// Counts the places again once new output has been quiet for a moment.
    recount: Option<Task<()>>,
    _events: Subscription,
}
// The colours are the theme's. Size and line height are those at the
// default text size; the pane sets them in rems, so that they follow the
// text size the user chose (see `theme`), and the grid takes its cells from
// what the text style resolves to.
const FONT_FAMILY: &str = theme::MONO_FONT;
const FONT_SIZE: f32 = theme::TEXT_SIZE;
const LINE_HEIGHT: f32 = theme::TEXT_LINE;
const BACKGROUND: u32 = theme::GROUND;
const FOREGROUND: u32 = theme::TEXT;
/// Colour of the cursor, with transparency so that the character under it
/// stays readable.
pub const CURSOR_COLOR: u32 = theme::CURSOR_VEIL;
/// Background of selected cells.
pub const SELECTION_BACKGROUND: u32 = theme::SELECTION;
/// The line under an address that a click would choose. As in the agent
/// panel a link is told by its line, not by a colour.
pub const LINK_UNDERLINE: u32 = theme::TEXT;
/// How thick that line is, and how far its upper edge lies above the lower
/// edge of its cells, in pixels: below the letters, above the next row.
const LINK_LINE: f32 = 1.;
const LINK_LINE_RISE: f32 = 2.;
/// Above and below the text in the line at the foot of the pane that shows
/// where a link leads, so that a row of it is a row of chrome.
const LINK_TARGET_INSET: f32 = (theme::ROW_HEIGHT - theme::TEXT_LINE) / 2.;
/// What stands for the end of a target that does not fit into that line. It
/// is a sign, not a word: the same in every language.
const ELLIPSIS: char = '\u{2026}';
const MENU_BACKGROUND: u32 = theme::SURFACE;
const MENU_BORDER: u32 = theme::LINE;
const MENU_HOVER: u32 = theme::SURFACE_RAISED;
const MENU_TEXT_DISABLED: u32 = theme::TEXT_FAINT;
/// The keys of the menu stand quieter than its words.
const MENU_KEYS: u32 = theme::TEXT_MUTED;
/// The least width of the menu: a menu of short words still reads as one.
const MENU_MIN_WIDTH: f32 = 200.;
/// The type of the menu, a step smaller than the terminal's.
const MENU_TEXT_SIZE: f32 = 13.;
/// Between the edge of the menu and the words of an entry.
const MENU_INSET: f32 = 12.;
const MENU_ENTRY_HEIGHT: f32 = theme::ROW_HEIGHT;
/// The keys the menu shows beside its entries, as they are bound: the
/// bindings use the same constants, so that what the menu says is what the
/// keys do.
pub const COPY_KEYS: &str = "ctrl-shift-c";
pub const PASTE_KEYS: &str = "ctrl-shift-v";
pub const RENAME_KEYS: &str = "ctrl-shift-r";
pub const SIMPLE_COMMANDS_KEYS: &str = "ctrl-shift-x";
/// The keys that switch auto mode of the active pane.
pub const AUTO_MODE_KEYS: &str = "ctrl-shift-t";
/// The keys that end auto mode of every pane.
pub const AUTO_ALL_OFF_KEYS: &str = "ctrl-shift-alt-t";
/// The keys that let AI clients talk to the program of the active pane,
/// which has to be in auto mode, or end that.
pub const TALKING_KEYS: &str = "ctrl-shift-alt-y";
pub const RECORD_KEYS: &str = "ctrl-shift-h";
const MENU_PADDING: f32 = theme::PAD_SMALL;
// The question before a paste waits for the user: the amber lamp.
const QUESTION_BACKGROUND: u32 = theme::WAITING_SURFACE;
const QUESTION_BORDER: u32 = theme::WAITING;
/// How much of a button shows that does not count yet.
const PALE: f32 = 0.5;
/// How often the view scrolls while a drag is held outside the pane.
const AUTOSCROLL_INTERVAL: Duration = Duration::from_millis(50);
/// How long the remote the owner told holds before the pane asks again:
/// the directory of the pane may have changed since. Asking costs a
/// command on the host, over the connection that stands.
pub const REMOTE_FRESH: Duration = Duration::from_secs(30);

/// The keys that open the menu of the pane, beside the menu key.
const MENU_KEYS_OPEN: &str = "ctrl-shift-f10";

/// Registers the key bindings of the terminal pane.
pub fn init(cx: &mut App) {
    text_field::init(cx);
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-f", Search, Some(KEY_CONTEXT)),
        // In the field of the search. Enter and Escape are the field's own.
        KeyBinding::new("up", SearchOlder, Some(SEARCH_CONTEXT)),
        KeyBinding::new("down", SearchNewer, Some(SEARCH_CONTEXT)),
        KeyBinding::new("shift-enter", SearchNewer, Some(SEARCH_CONTEXT)),
        KeyBinding::new(COPY_KEYS, Copy, Some(KEY_CONTEXT)),
        KeyBinding::new(PASTE_KEYS, Paste, Some(KEY_CONTEXT)),
        // The key a keyboard has for it, and one for those that have none.
        // Shift+F10 stays with the program in the pane.
        KeyBinding::new("menu", ShowMenu, Some(KEY_CONTEXT)),
        KeyBinding::new(MENU_KEYS_OPEN, ShowMenu, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-pageup", ScrollPageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-pagedown", ScrollPageDown, Some(KEY_CONTEXT)),
    ]);
}

/// What the line at the foot of a pane shows while Ctrl is held and the
/// pointer is on text that a program linked to a target of its own (OSC 8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkTarget {
    /// Where the link leads: the whole target, which is what a click opens.
    pub target: String,
    /// Whether the words of the link name another address on the web than
    /// the target. The line says so.
    pub words_differ: bool,
}

/// A target for a line `room` characters wide: whole if it fits. Otherwise
/// the end of what follows the host gives way to an ellipsis; the scheme and
/// the host are never cut, even where the line has less room than they need.
pub fn shortened_target(target: &str, room: usize) -> String {
    let length = target.chars().count();
    if length <= room {
        return target.to_owned();
    }
    let after_scheme = target.find("://").map_or(0, |at| at + "://".len());
    let host_end = target[after_scheme..]
        .find(['/', '?', '#'])
        .map_or(target.len(), |at| after_scheme + at);
    let keep = room
        .saturating_sub(1)
        .max(target[..host_end].chars().count());
    let mut shown: String = target.chars().take(keep).collect();
    if keep < length {
        shown.push(ELLIPSIS);
    }
    shown
}

/// What the line at the foot of a pane says about a link: only for a link
/// whose words a program linked to a target of their own (OSC 8).
fn target_of(link: Link) -> Option<LinkTarget> {
    let words = link.shown?;
    Some(LinkTarget {
        words_differ: names_another_address(&words, &link.address),
        target: link.address,
    })
}

/// Where the grid was painted in the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub bounds: Bounds<Pixels>,
    pub cell_width: Pixels,
    pub line_height: Pixels,
}

impl Geometry {
    /// The middle of a cell of the view, in window coordinates.
    pub fn cell_center(&self, row: usize, column: usize) -> Point<Pixels> {
        point(
            self.bounds.origin.x + self.cell_width * column + self.cell_width / 2.,
            self.bounds.origin.y + self.line_height * row + self.line_height / 2.,
        )
    }
}

/// An entry of the context menu.
struct MenuEntry {
    /// Name under which tests find the entry.
    selector: &'static str,
    label: String,
    /// The keys that do the same, as bound (`"ctrl-shift-v"`), for the
    /// entries that have some.
    keys: Option<&'static str>,
    /// A disabled entry is greyed out and does nothing.
    enabled: bool,
    action: fn(&mut TerminalView, &mut Context<TerminalView>),
}

/// An answer to the question before a pane is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseChoice {
    /// Close the pane and end its program.
    Close,
    /// Let the pane go while its session runs on.
    Detach,
    /// Keep the pane as it is.
    Cancel,
}

/// The question before a pane whose program may still run is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CloseQuestion {
    /// Whether "Detach" is one of the answers.
    detach: bool,
    /// Whether it is known that a program other than the waiting shell
    /// runs; `false` if nobody could tell.
    known: bool,
    /// The answer the keyboard stands on.
    choice: CloseChoice,
}

impl CloseQuestion {
    /// The answers in the order they stand, from left to right.
    fn choices(&self) -> Vec<CloseChoice> {
        let mut choices = vec![CloseChoice::Close];
        if self.detach {
            choices.push(CloseChoice::Detach);
        }
        choices.push(CloseChoice::Cancel);
        choices
    }

    /// Moves the keyboard by `step` answers; `wrap` goes round at the ends.
    fn step(&mut self, step: isize, wrap: bool) {
        let choices = self.choices();
        let count = choices.len() as isize;
        let at = choices
            .iter()
            .position(|choice| *choice == self.choice)
            .unwrap_or(choices.len() - 1) as isize;
        let next = if wrap {
            (at + step).rem_euclid(count)
        } else {
            (at + step).clamp(0, count - 1)
        };
        self.choice = choices[next as usize];
    }
}

/// An answer to the question about the other keys of the SSH settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeysChoice {
    /// Log in with the chosen key alone (recommended).
    OnlyChosen,
    /// Log in as OpenSSH is set up; other keys may get in.
    AsConfigured,
    /// Do not log in.
    Cancel,
}

/// The question a pane on a host asks where a login with a chosen key
/// would offer other keys of the user's SSH settings too
/// (`docs/SPEC.md`, "Nur der gewählte Schlüssel").
#[derive(Debug, Clone, PartialEq, Eq)]
struct KeysQuestion {
    /// The paths of the other keys, as the core named them.
    offered: Vec<String>,
    /// Why "only the chosen key" cannot be done here, if it cannot.
    blocked: Option<OnlyChosenBlocked>,
    /// The jump hosts it is about as well, in words; empty for none.
    at_hops: String,
    /// The answer the keyboard stands on.
    choice: KeysChoice,
    /// "Always for this profile".
    always: bool,
    /// Since when it is in view: no answer that goes on counts before it
    /// has stood ([`Standing`]).
    standing: Standing,
}

/// The question a pane on a host asks before anything connects where the
/// seal of its profile does not count (`docs/SPEC.md`, "Dein eigenes
/// Verbinden mit einem Profil ohne gültiges Siegel").
#[derive(Debug, Clone, PartialEq, Eq)]
struct WayQuestion {
    way: UnconfirmedWay,
    /// The keyboard stands on "Connect", not on "Cancel": the key before
    /// was the letter of "Connect".
    connect: bool,
    /// Since when it is in view: no yes counts before it has stood
    /// ([`Standing`]).
    standing: Standing,
}

impl KeysQuestion {
    /// The answers in the order they stand, from left to right.
    fn choices(&self) -> Vec<KeysChoice> {
        let mut choices = Vec::with_capacity(3);
        if self.blocked.is_none() {
            choices.push(KeysChoice::OnlyChosen);
        }
        choices.extend([KeysChoice::AsConfigured, KeysChoice::Cancel]);
        choices
    }

    /// Moves the keyboard by `step` answers, and stops at the ends.
    fn step(&mut self, step: isize) {
        let choices = self.choices();
        let count = choices.len() as isize;
        let at = choices
            .iter()
            .position(|choice| *choice == self.choice)
            .unwrap_or(choices.len() - 1) as isize;
        let next = (at + step).clamp(0, count - 1);
        self.choice = choices[next as usize];
    }
}

/// A left button held down after a press inside the pane.
struct Drag {
    /// The pressed cell.
    anchor: GridPoint,
    /// Where the pointer is now; it may be outside the pane and the window.
    position: Point<Pixels>,
}

/// One terminal pane.
pub struct TerminalView {
    terminal: Terminal,
    selection: Option<Selection>,
    focus_handle: FocusHandle,
    geometry: Option<Geometry>,
    drag: Option<Drag>,
    autoscroll: Option<Task<()>>,
    /// Wheel movement that did not add up to a whole row yet, in pixels.
    scroll_remainder: f32,
    /// Columns and rows the pane has room for, as last told to the owner.
    fitting: Option<(u16, u16)>,
    /// The size of a cell in whole pixels, as last told to the owner. It
    /// changes with the text size, also where the number of cells does not.
    cell_size: Option<(u16, u16)>,
    /// Pasted text that waits for the user's yes or no.
    held_back_paste: Option<String>,
    /// The question before the pane is closed, while it waits for an
    /// answer.
    close_question: Option<CloseQuestion>,
    /// The question about the other keys of the SSH settings, while it
    /// waits for an answer.
    keys_question: Option<KeysQuestion>,
    way_question: Option<WayQuestion>,
    /// Whether the pane is held in a session that outlives it, as its
    /// owner said: only then are "Detach" and the entry of the context
    /// menu offered.
    detachable: bool,
    /// Whether simple AI commands run unasked in this pane, as its owner
    /// said; only for the words of the context menu.
    simple_commands_unasked: bool,
    /// Where the context menu was opened, in window coordinates.
    menu: Option<Point<Pixels>>,
    /// The entry the keyboard stands on, in a menu that was opened with a key:
    /// by its name, for its place changes when an entry in front of it comes
    /// or goes while the menu is open. `None` in one the pointer opened: there
    /// a key closes the menu and does its own work, as ever.
    menu_choice: Option<&'static str>,
    /// The address on the web the context menu was opened over, as it
    /// stood then; the menu has an entry that copies it.
    menu_address: Option<String>,
    /// The reference the context menu was opened over where no remote was
    /// known yet: the entry that copies its address comes once the remote
    /// is there.
    menu_reference: Option<Reference>,
    /// The Git remote of the directory the pane works in, as the owner
    /// told it last (`set_remote`); `None` where there is none or it is
    /// not known. Only with it is a reference a link.
    remote: Option<String>,
    /// When the owner told the remote last.
    remote_told: Option<Instant>,
    /// Whether the owner tells the remote at all (`watch_remote`). Without
    /// it the pane never asks.
    remote_watched: bool,
    /// Whether a question for the remote is on its way.
    remote_asked: bool,
    /// Enter was pressed while that question was on its way: its answer is
    /// about the directory before it.
    remote_overtaken: bool,
    search: Option<OpenSearch>,
    /// Where the pointer is and which keys are held, while it is over the
    /// pane and the keys are those that choose an address
    /// (`chooses_links`). The address under it is underlined. `None`
    /// otherwise, which is nearly always: then no address is looked for.
    link_pointer: Option<(Point<Pixels>, Modifiers)>,
    /// The link under the resting pointer as it was found last, and when
    /// output changed it (`link_stood.rs`).
    rested: link_stood::Rested,
    /// Where the pane takes the pointer, as of the last frame: it tells
    /// whether the pointer is over the pane when only a key changes.
    hitbox: Option<Hitbox>,
    /// The button whose press went to the program, while it is held: its
    /// release goes there as well, also outside the pane, so that the
    /// program never waits for a release that does not come.
    reported_button: Option<ReportedButton>,
    /// The cell of the view, row and column, of the last report that named
    /// one: movement is reported once for every cell the pointer enters.
    reported_cell: Option<(usize, usize)>,
    /// An input method is composing text, of this length in UTF-16 units.
    /// The text itself is not kept: the pane shows a mark at the cursor and
    /// nothing of what is composed (`ime`).
    composing: Option<usize>,
}

impl EventEmitter<TerminalViewEvent> for TerminalView {}

impl TerminalView {
    pub fn new(terminal: Terminal, cx: &mut Context<Self>) -> Self {
        Self {
            terminal,
            selection: None,
            focus_handle: cx.focus_handle(),
            geometry: None,
            drag: None,
            autoscroll: None,
            scroll_remainder: 0.,
            fitting: None,
            cell_size: None,
            held_back_paste: None,
            close_question: None,
            keys_question: None,
            way_question: None,
            detachable: false,
            simple_commands_unasked: false,
            menu: None,
            menu_choice: None,
            menu_address: None,
            menu_reference: None,
            remote: None,
            remote_told: None,
            remote_watched: false,
            remote_asked: false,
            remote_overtaken: false,
            search: None,
            link_pointer: None,
            rested: link_stood::Rested::default(),
            hitbox: None,
            reported_button: None,
            reported_cell: None,
            composing: None,
        }
    }

    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    /// Keeps what the pane holds now from clients: its isolation was
    /// lifted ([`Terminal::close_to_clients`]).
    pub fn close_to_clients(&mut self) {
        self.terminal.close_to_clients();
    }

    /// Says that the owner tells the pane the Git remote of its directory
    /// when it asks ([`TerminalViewEvent::RemoteWanted`]).
    pub fn watch_remote(&mut self) {
        self.remote_watched = true;
    }

    /// The Git remote of the directory the pane works in, as an address on
    /// the web without a user or a password (`https://host/group/project`),
    /// or `None`. It is the owner's answer to `RemoteWanted`, and it holds
    /// for [`REMOTE_FRESH`], and no longer than to the next Enter.
    pub fn set_remote(&mut self, remote: Option<String>, cx: &mut Context<Self>) {
        self.remote_asked = false;
        let overtaken = std::mem::take(&mut self.remote_overtaken);
        self.remote_told = (!overtaken).then(Instant::now);
        if self.remote != remote {
            self.remote = remote;
            // A reference under the pointer may be a link from now on.
            self.look_at_link_anew();
            cx.notify();
        }
    }

    /// The remote the owner told last.
    pub fn remote(&self) -> Option<&str> {
        self.remote.as_deref()
    }

    /// Asks the owner for the remote, unless it does not tell it, a
    /// question is on its way, or the last answer is still fresh.
    pub fn want_remote(&mut self, cx: &mut Context<Self>) {
        let fresh = self
            .remote_told
            .is_some_and(|told| told.elapsed() < REMOTE_FRESH);
        if self.remote_watched && !self.remote_asked && !fresh {
            self.remote_asked = true;
            cx.emit(TerminalViewEvent::RemoteWanted);
        }
    }

    /// Where the grid was painted last; `None` before the first frame.
    pub fn geometry(&self) -> Option<Geometry> {
        self.geometry
    }

    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    /// The selected text as it is copied: see `Terminal::text_between`, and
    /// without the frame of an agent's box around it.
    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection?.range();
        Some(without_box_frame(&self.terminal.text_between(start, end)))
    }

    /// Columns and rows the pane has room for; `None` before the first frame.
    pub fn fitting_size(&self) -> Option<(u16, u16)> {
        self.fitting
    }

    /// Holds pasted text back and asks the user whether to paste it. Until
    /// the answer, no key and no other paste reaches the program.
    pub fn ask_to_paste(&mut self, text: String, cx: &mut Context<Self>) {
        self.held_back_paste = Some(text);
        cx.notify();
    }

    /// The pasted text that waits for an answer.
    pub fn held_back_paste(&self) -> Option<&str> {
        self.held_back_paste.as_deref()
    }

    /// Asks the user, in the pane, whether to close it although a program
    /// may still run in it. `detach` offers to let the pane go while its
    /// session runs on; `known` says that a program other than the waiting
    /// shell is known to run, rather than that nobody could tell. The
    /// keyboard starts on "Cancel", so that typing that was under way
    /// closes nothing. Until the answer no key reaches the program.
    pub fn ask_to_close(&mut self, detach: bool, known: bool, cx: &mut Context<Self>) {
        self.menu = None;
        self.close_question = Some(CloseQuestion {
            detach,
            known,
            choice: CloseChoice::Cancel,
        });
        cx.notify();
    }

    /// Asks the user, in the pane, how its login with a chosen key is to
    /// go where the user's SSH settings would offer other keys too. The
    /// keyboard starts on "Only the chosen key", or on "Cancel" where that
    /// cannot be done: never on the way that lets other keys in.
    pub fn ask_about_keys(
        &mut self,
        offered: Vec<String>,
        blocked: Option<OnlyChosenBlocked>,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let choice = if blocked.is_none() {
            KeysChoice::OnlyChosen
        } else {
            KeysChoice::Cancel
        };
        self.keys_question = Some(KeysQuestion {
            offered,
            blocked,
            at_hops: String::new(),
            choice,
            always: false,
            standing: Standing::default(),
        });
        cx.notify();
    }

    /// Names the jump hosts the question about other keys is about as well:
    /// the answer holds for them too.
    pub fn keys_asked_at(&mut self, hops: String, cx: &mut Context<Self>) {
        if let Some(question) = &mut self.keys_question {
            question.at_hops = hops;
            cx.notify();
        }
    }

    /// Asks the user, in the pane, whether to connect to where a profile
    /// whose seal does not count leads. The keyboard starts on "Cancel":
    /// typing that was under way never connects.
    pub fn ask_about_way(&mut self, way: UnconfirmedWay, cx: &mut Context<Self>) {
        self.menu = None;
        self.way_question = Some(WayQuestion {
            way,
            connect: false,
            standing: Standing::default(),
        });
        cx.notify();
    }

    /// Whether the keyboard stands on "Connect" in the question about the
    /// way; `None` while no such question is asked.
    pub fn way_question(&self) -> Option<bool> {
        self.way_question.as_ref().map(|question| question.connect)
    }

    /// A question before a login stands in view from now on, if the window
    /// is the active one. It comes by itself, over whatever was typed or
    /// clicked: a yes counts only once it has stood
    /// ([`crate::answer_rest`]). It is drawn anew then.
    fn mark_login_question_seen(&mut self, window: &Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            self.login_question_seen(cx);
        }
    }

    /// The same for a user who is at this window, whatever the desktop says
    /// of it. Whether a yes counts now.
    fn login_question_seen(&mut self, cx: &mut Context<Self>) -> bool {
        let standing = match (&mut self.way_question, &mut self.keys_question) {
            (Some(question), _) => &mut question.standing,
            (None, Some(question)) => &mut question.standing,
            (None, None) => return false,
        };
        let now = cx.background_executor().now();
        let first = standing.seen(now);
        let counts = standing.takes_yes(now);
        if first {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ANSWER_REST).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        counts
    }

    /// A key or a click was not taken because the question before the login
    /// had not stood: its rest begins anew, and it is drawn again once that
    /// is over (review of the patch, S11).
    fn login_question_disturbed(&mut self, cx: &mut Context<Self>) {
        let standing = match (&mut self.way_question, &mut self.keys_question) {
            (Some(question), _) => &mut question.standing,
            (None, Some(question)) => &mut question.standing,
            (None, None) => return,
        };
        if standing.disturbed(cx.background_executor().now()) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ANSWER_REST).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }

    /// Whether a yes to the question before the login counts now, for its
    /// buttons: pale until then.
    fn login_yes_counts(&self, cx: &Context<Self>) -> bool {
        let now = cx.background_executor().now();
        match (&self.way_question, &self.keys_question) {
            (Some(question), _) => question.standing.takes_yes(now),
            (None, Some(question)) => question.standing.takes_yes(now),
            (None, None) => false,
        }
    }

    /// Whether the pane asks something before its login.
    pub fn asks_before_login(&self) -> bool {
        self.keys_question.is_some() || self.way_question.is_some()
    }

    /// Carries out an answer to the question about the way. A yes counts
    /// only once the question has stood; "Cancel" always.
    fn answer_way(&mut self, connect: bool, cx: &mut Context<Self>) {
        if connect && !self.login_question_seen(cx) {
            self.login_question_disturbed(cx);
            return;
        }
        if self.way_question.take().is_some() {
            cx.emit(TerminalViewEvent::WayAnswered { connect });
            cx.notify();
        }
    }

    /// The answer the keyboard stands on in the question about other keys,
    /// the answers it offers and whether "always for this profile" is
    /// ticked; `None` while no such question is asked.
    pub fn keys_question(&self) -> Option<(KeysChoice, Vec<KeysChoice>, bool)> {
        self.keys_question
            .as_ref()
            .map(|question| (question.choice, question.choices(), question.always))
    }

    /// Carries out an answer to the question about other keys. One that
    /// goes on to the login counts only once the question has stood;
    /// "Cancel" always.
    fn answer_keys(&mut self, choice: KeysChoice, cx: &mut Context<Self>) {
        if choice != KeysChoice::Cancel && !self.login_question_seen(cx) {
            self.login_question_disturbed(cx);
            return;
        }
        let Some(question) = self.keys_question.take() else {
            return;
        };
        let answer = match choice {
            KeysChoice::OnlyChosen if question.blocked.is_none() => {
                Some(OtherKeysAnswer::OnlyChosen)
            }
            KeysChoice::AsConfigured => Some(OtherKeysAnswer::AsConfigured),
            KeysChoice::OnlyChosen | KeysChoice::Cancel => None,
        };
        cx.emit(TerminalViewEvent::KeysAnswered {
            answer,
            always: question.always && answer.is_some(),
        });
        cx.notify();
    }

    /// Ticks or clears "always for this profile".
    fn toggle_keys_always(&mut self, cx: &mut Context<Self>) {
        // What is ticked is kept with the profile: a click that came too
        // early ticks nothing.
        if !self.login_question_seen(cx) {
            self.login_question_disturbed(cx);
            return;
        }
        if let Some(question) = &mut self.keys_question {
            question.always = !question.always;
            cx.notify();
        }
    }

    /// The answer the keyboard stands on in the question before closing;
    /// `None` while no such question is asked.
    pub fn close_choice(&self) -> Option<CloseChoice> {
        self.close_question.map(|question| question.choice)
    }

    /// The answers the question before closing offers, from left to right;
    /// empty while no such question is asked.
    pub fn close_choices(&self) -> Vec<CloseChoice> {
        self.close_question
            .map(|question| question.choices())
            .unwrap_or_default()
    }

    /// Takes the question before closing away without an answer.
    pub fn drop_close_question(&mut self, cx: &mut Context<Self>) {
        if self.close_question.take().is_some() {
            cx.notify();
        }
    }

    /// Says whether the pane is held in a session that outlives it. Only
    /// then can it be detached; the owner keeps this up to date.
    pub fn set_detachable(&mut self, detachable: bool, cx: &mut Context<Self>) {
        if self.detachable != detachable {
            self.detachable = detachable;
            // A question that stands offers what can be done now.
            if let Some(question) = &mut self.close_question {
                question.detach = detachable;
                if !detachable && question.choice == CloseChoice::Detach {
                    question.choice = CloseChoice::Cancel;
                }
            }
            cx.notify();
        }
    }

    /// Whether the pane offers to be detached.
    pub fn detachable(&self) -> bool {
        self.detachable
    }

    /// Says whether simple AI commands run unasked in this pane, as the
    /// core said. The pane decides nothing by it: its context menu offers
    /// the other way.
    pub fn set_simple_commands_unasked(&mut self, unasked: bool, cx: &mut Context<Self>) {
        if self.simple_commands_unasked != unasked {
            self.simple_commands_unasked = unasked;
            cx.notify();
        }
    }

    /// Whether the pane was told that simple AI commands run unasked in it.
    pub fn simple_commands_unasked(&self) -> bool {
        self.simple_commands_unasked
    }

    /// The words of the entry of the context menu about simple AI
    /// commands: the way it would switch them.
    pub fn simple_commands_words(&self) -> String {
        if self.simple_commands_unasked {
            t!("menu.simple_commands_ask").into_owned()
        } else {
            t!("menu.simple_commands_unasked").into_owned()
        }
    }

    /// Carries out an answer to the question before closing.
    fn answer_close(&mut self, choice: CloseChoice, cx: &mut Context<Self>) {
        let Some(question) = self.close_question.take() else {
            return;
        };
        match choice {
            CloseChoice::Close => cx.emit(TerminalViewEvent::CloseConfirmed),
            CloseChoice::Detach if question.detach => cx.emit(TerminalViewEvent::DetachRequested),
            CloseChoice::Detach | CloseChoice::Cancel => {}
        }
        cx.notify();
    }

    /// Feeds program output into the grid. This grid is a copy for painting
    /// and selecting; what the program asks of the terminal is answered by
    /// the owner of the program.
    ///
    /// All of it at once, in the order it comes: the grid of the window
    /// is never behind what the window was told, so it shows what the
    /// grid of the core showed after the same output (docs/SPEC.md,
    /// "Derselbe Stand").
    pub fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.terminal.feed(bytes);
        // Output may have changed the link under the resting pointer.
        self.note_pointed_link(cx);
        if let Some(search) = &mut self.search {
            // Searching all of the scrollback for every piece of output
            // would be work without end during a flood.
            search.recount = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SEARCH_QUIET).await;
                let _ = this.update(cx, |this, cx| this.count_places(false, cx));
            }));
        }
        cx.notify();
    }

    /// What an open search looks for; `None` if no search is open.
    pub fn search_query(&self, cx: &App) -> Option<String> {
        let search = self.search.as_ref()?;
        Some(search.field.read(cx).text().to_owned())
    }

    /// Which place an open search stands on, counted from the oldest, and
    /// how many places there are: `(0, 0)` if the text is nowhere. `None`
    /// if no search is open or nothing is searched for yet.
    pub fn search_status(&self) -> Option<(usize, usize)> {
        let search = self.search.as_ref()?;
        if search.query.is_empty() {
            return None;
        }
        let place = search.current.map_or(0, |current| current + 1);
        Some((place, search.places.len()))
    }

    /// Opens the search, or gives the keyboard back to one that is open.
    fn open_search(&mut self, _: &Search, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            let field = cx.new(|cx| {
                let mut field = TextField::new(cx);
                field.set_placeholder(t!("search.placeholder").into_owned(), cx);
                field
            });
            let events = cx.subscribe_in(
                &field,
                window,
                |this, _, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Changed => this.count_places(true, cx),
                    TextFieldEvent::Submitted => this.step_search(false, cx),
                    TextFieldEvent::Cancelled => this.close_search(window, cx),
                },
            );
            self.search = Some(OpenSearch {
                field,
                query: String::new(),
                places: Vec::new(),
                current: None,
                recount: None,
                _events: events,
            });
        }
        self.menu = None;
        if let Some(search) = &self.search {
            search.field.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Finds the places again. After a change of the text the search stands
    /// on the newest place; after new output it stays where it was, as far
    /// as there still is such a place.
    fn count_places(&mut self, text_changed: bool, cx: &mut Context<Self>) {
        let Some(open) = &mut self.search else {
            return;
        };
        open.query = open.field.read(cx).text().to_owned();
        // Small letters find both cases; a capital asks for its own.
        let case_sensitive = open.query.chars().any(char::is_uppercase);
        open.places = search(&self.terminal, &open.query, case_sensitive);
        let newest = open.places.len().checked_sub(1);
        open.current = match open.current {
            Some(current) if !text_changed => Some(current).min(newest),
            _ => newest,
        };
        open.recount = None;
        if text_changed {
            self.reveal_place();
        }
        cx.notify();
    }

    /// Goes to the next place, older or newer; at either end it goes round.
    fn step_search(&mut self, newer: bool, cx: &mut Context<Self>) {
        // What the program wrote since counts too.
        self.count_places(false, cx);
        let Some(open) = &mut self.search else {
            return;
        };
        let count = open.places.len();
        if count == 0 {
            return;
        }
        let current = open.current.unwrap_or(count - 1);
        open.current = Some(if newer {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        });
        self.reveal_place();
        cx.notify();
    }

    fn search_older(&mut self, _: &SearchOlder, _window: &mut Window, cx: &mut Context<Self>) {
        self.step_search(false, cx);
    }

    fn search_newer(&mut self, _: &SearchNewer, _window: &mut Window, cx: &mut Context<Self>) {
        self.step_search(true, cx);
    }

    /// Scrolls so that the place the search stands on is shown, in the
    /// middle of the pane if it was not on it.
    fn reveal_place(&mut self) {
        let Some(place) = self
            .search
            .as_ref()
            .and_then(|open| open.places.get(open.current?))
        else {
            return;
        };
        let rows = self.terminal.screen_lines() as i32;
        let offset = self.terminal.display_offset() as i32;
        let line = place.start.line;
        if (-offset..rows - offset).contains(&line) {
            return;
        }
        let history = self.terminal.history_size() as i32;
        let wanted = (rows / 2 - line).clamp(0, history);
        self.terminal.scroll_display(wanted - offset);
    }

    /// Closes the search; the keyboard goes back to the program.
    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    /// The places of an open search in the rows that are shown: per row the
    /// columns from and to, end exclusive, and whether the search stands on
    /// that place. These are found anew for every picture, so that they are
    /// right while output moves the rows.
    fn places_in_view(&self) -> Vec<Vec<(usize, usize, bool)>> {
        let rows = self.terminal.screen_lines();
        let mut found = vec![Vec::new(); rows];
        let Some(open) = self.search.as_ref().filter(|open| !open.query.is_empty()) else {
            return found;
        };
        let columns = self.terminal.columns();
        let first = self.terminal.viewport_to_grid(0, 0).line;
        let last = first + rows as i32 - 1;
        let current = open.current.and_then(|current| open.places.get(current));
        let case_sensitive = open.query.chars().any(char::is_uppercase);
        for place in search_rows(&self.terminal, &open.query, case_sensitive, first, last) {
            let on_it = current == Some(&place);
            for line in place.start.line.max(first)..=place.end.line.min(last) {
                let from = if line == place.start.line {
                    place.start.column
                } else {
                    0
                };
                let to = if line == place.end.line {
                    place.end.column + 1
                } else {
                    columns
                };
                found[(line - first) as usize].push((from, to, on_it));
            }
        }
        found
    }

    /// The field of an open search and what it found, over the top right
    /// corner of the pane.
    fn search_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let open = self.search.as_ref()?;
        let found = match self.search_status() {
            None => String::new(),
            Some((_, 0)) => t!("search.none").into_owned(),
            Some((place, count)) => t!("search.count", place = place, count = count).into_owned(),
        };
        Some(
            div()
                .debug_selector(|| "terminal-search".into())
                .absolute()
                .top_0()
                .right_0()
                .w(theme::m(SEARCH_WIDTH))
                .max_w_full()
                .occlude()
                .key_context(SEARCH_CONTEXT)
                .on_action(cx.listener(Self::search_older))
                .on_action(cx.listener(Self::search_newer))
                .flex()
                .items_center()
                .bg(rgb(theme::SURFACE))
                .border_1()
                .border_color(rgb(theme::LINE))
                .child(div().flex_1().min_w_0().child(open.field.clone()))
                .child(
                    div()
                        .flex_none()
                        .px(theme::m(theme::PAD))
                        .whitespace_nowrap()
                        .text_size(theme::m(theme::TEXT_SMALL))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(found),
                )
                .child(crate::closing::control(
                    "terminal-search-close".to_owned(),
                    cx.listener(|this, _, window, cx| this.close_search(window, cx)),
                )),
        )
    }

    /// Gives the grid a new size. The owner calls this at the point in the
    /// output from which the program writes for that size.
    pub fn resize_grid(&mut self, columns: u16, rows: u16, cx: &mut Context<Self>) {
        self.terminal.resize(columns.into(), rows.into());
        self.selection = None;
        cx.notify();
    }

    /// Takes what the core says about the output at this place of it
    /// (`Event::Mark`): the same mark, applied the same way, at the same
    /// place among the output as in the grid of the core.
    pub fn mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
        self.terminal.mark(mark);
        self.note_pointed_link(cx);
        cx.notify();
    }

    /// Remembers where the grid was painted and tells the owner if the pane
    /// has room for another number of cells than before.
    fn painted(&mut self, geometry: Geometry, cx: &mut Context<Self>) {
        self.geometry = Some(geometry);
        let cells = |room: Pixels, cell: Pixels, most: usize| {
            ((room / cell).floor() as usize).clamp(1, most) as u16
        };
        let fitting = (
            cells(geometry.bounds.size.width, geometry.cell_width, MAX_COLUMNS).max(2),
            cells(
                geometry.bounds.size.height,
                geometry.line_height,
                MAX_SCREEN_LINES,
            ),
        );
        let cell_size = (
            f32::from(geometry.cell_width).round() as u16,
            f32::from(geometry.line_height).round() as u16,
        );
        if self.fitting != Some(fitting) || self.cell_size != Some(cell_size) {
            self.fitting = Some(fitting);
            self.cell_size = Some(cell_size);
            cx.emit(TerminalViewEvent::Resize {
                columns: fitting.0,
                rows: fitting.1,
                cell_width: cell_size.0,
                cell_height: cell_size.1,
            });
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys typed into the field of the search are not for the program.
        let in_search = self
            .search
            .as_ref()
            .is_some_and(|open| open.field.focus_handle(cx).is_focused(window));
        if in_search {
            return;
        }
        let keystroke = &event.keystroke;
        // Combinations with the super key belong to the desktop.
        if keystroke.modifiers.platform {
            return;
        }
        if self.menu_took_key(&keystroke.key, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.menu.take().is_some() {
            cx.notify();
            // Escape only closes the menu; any other key also does its work.
            if keystroke.key == "escape" {
                cx.stop_propagation();
                return;
            }
        }
        // Before the question has stood no key gets near a yes.
        let stood = self.asks_before_login() && self.login_question_seen(cx);
        // And a key that comes before then was typed for something else:
        // the question stands anew from it, so that whoever goes on typing
        // past the first rest does not answer with the Enter at the end.
        // Escape leaves at once and disturbs nothing.
        if self.asks_before_login() && !stood && keystroke.key != "escape" {
            self.login_question_disturbed(cx);
        }
        if let Some(question) = &mut self.way_question {
            // The question comes on its own, also over typing that is under
            // way, and Up or Tab and then Enter is what is typed most into
            // a shell. So only a letter of its own (with Shift) goes to
            // "Connect", and only the Enter right after it connects: every
            // other key leads back to "Cancel" (finding Q9 of the sixth
            // review).
            let modifiers = keystroke.modifiers;
            let to_connect = stood
                && modifiers.shift
                && !modifiers.control
                && !modifiers.alt
                && keystroke
                    .key
                    .eq_ignore_ascii_case(&t!("unconfirmed_way.connect_letter"));
            let answer = match keystroke.key.as_str() {
                "enter" => Some(question.connect),
                "escape" => Some(false),
                _ => {
                    question.connect = to_connect;
                    None
                }
            };
            if let Some(connect) = answer {
                self.answer_way(connect, cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(mut question) = self.keys_question.clone() {
            // Enter takes the answer the keyboard stands on; Space ticks
            // "always for this profile"; Escape cancels. Only the arrows to
            // the sides move it: Up, Down and Tab are typed into a shell
            // right before Enter, and the question comes on its own.
            let answer = match keystroke.key.as_str() {
                "escape" => Some(KeysChoice::Cancel),
                // What was typed for a shell before the question was seen.
                _ if !stood => None,
                "enter" => Some(question.choice),
                "space" => {
                    question.always = !question.always;
                    None
                }
                "left" => {
                    question.step(-1);
                    None
                }
                "right" => {
                    question.step(1);
                    None
                }
                _ => None,
            };
            match answer {
                Some(choice) => self.answer_keys(choice, cx),
                // Only what a key can change goes back.
                None => {
                    if let Some(asked) = &mut self.keys_question {
                        asked.choice = question.choice;
                        asked.always = question.always;
                    }
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(mut question) = self.close_question {
            // Enter takes the answer the keyboard stands on, which is
            // "Cancel" until the user moved: Enter alone never closes, nor
            // does Up and Enter, the command before typed once more.
            let shift = keystroke.modifiers.shift;
            let answer = match keystroke.key.as_str() {
                "enter" => Some(question.choice),
                "escape" => Some(CloseChoice::Cancel),
                "left" => {
                    question.step(-1, false);
                    None
                }
                "right" => {
                    question.step(1, false);
                    None
                }
                "tab" if shift => {
                    question.step(-1, true);
                    None
                }
                "tab" => {
                    question.step(1, true);
                    None
                }
                _ => None,
            };
            match answer {
                Some(choice) => self.answer_close(choice, cx),
                None => self.close_question = Some(question),
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.held_back_paste.is_some() {
            match keystroke.key.as_str() {
                "enter" => {
                    if let Some(text) = self.held_back_paste.take() {
                        cx.emit(TerminalViewEvent::Paste {
                            text,
                            confirmed: true,
                        });
                    }
                }
                "escape" => self.held_back_paste = None,
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let modifiers = KeyModifiers {
            shift: keystroke.modifiers.shift,
            control: keystroke.modifiers.control,
            alt: keystroke.modifiers.alt,
        };
        let bytes = encode_key(
            &keystroke.key,
            keystroke.key_char.as_deref(),
            modifiers,
            self.terminal.application_cursor(),
        );
        if let Some(bytes) = bytes {
            // A key that types ends what a dead key or a compose sequence
            // had begun: the window system says so by the key alone.
            self.clear_preedit(cx);
            // A key press changes nothing that is shown, unless the pane was
            // scrolled back. A picture drawn for the key alone would only
            // delay the one that shows the program's answer.
            if self.terminal.display_offset() != 0 {
                self.terminal.scroll_to_bottom();
                cx.notify();
            }
            // Enter sends a line off: what follows is that command's output.
            if bytes.contains(&b'\r') {
                self.line_sent_off();
            }
            cx.emit(TerminalViewEvent::Input(bytes));
            cx.stop_propagation();
        }
    }

    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(cx);
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let item = cx.read_from_clipboard();
        let text = item
            .as_ref()
            .and_then(|item| item.text())
            .filter(|text| !text.is_empty());
        // A picture and no text: a screenshot. Text comes first, because a
        // program that copies text may offer a picture of it as well.
        if text.is_none() {
            let image = item.as_ref().and_then(|item| {
                item.entries().iter().find_map(|entry| match entry {
                    ClipboardEntry::Image(image) => Some(image),
                    _ => None,
                })
            });
            if let Some(image) = image {
                cx.emit(TerminalViewEvent::PasteImage {
                    bytes: image.bytes.clone(),
                    format: image.format,
                });
                return;
            }
        }
        self.request_paste(text, cx);
    }

    /// A middle click pastes what is selected, in any program.
    fn paste_primary(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_primary().and_then(|item| item.text());
        self.request_paste(text, cx);
    }

    fn request_paste(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        if self.held_back_paste.is_some() {
            return;
        }
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            self.terminal.scroll_to_bottom();
            cx.emit(TerminalViewEvent::Paste {
                text,
                confirmed: false,
            });
            cx.notify();
        }
    }

    /// The question about a held back paste, laid over the pane.
    fn paste_question(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let text = self.held_back_paste.as_ref()?;
        let lines = text.lines().count();
        let question = if lines == 1 {
            t!("paste.question_one")
        } else {
            t!("paste.question_many", lines = lines)
        };
        Some(
            div()
                .debug_selector(|| "paste-question".into())
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .bg(rgb(QUESTION_BACKGROUND))
                .border_t_1()
                .border_color(rgb(QUESTION_BORDER))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(question.into_owned()),
                )
                .child(t!("paste.reason").into_owned())
                .child(
                    div()
                        .flex()
                        .gap_4()
                        .child(t!("paste.confirm").into_owned())
                        // The no has a button as well as its key; the yes
                        // stays with the keyboard.
                        .child(
                            div()
                                .debug_selector(|| "paste-answer-cancel".into())
                                .flex_none()
                                .px_2()
                                .border_1()
                                .border_color(rgb(QUESTION_BORDER))
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        this.held_back_paste = None;
                                        cx.notify();
                                    }),
                                )
                                .child(t!("paste.cancel").into_owned()),
                        ),
                ),
        )
    }

    /// The question before the pane is closed, laid over the foot of the
    /// pane like the question before a paste. The answer the keyboard
    /// stands on has a frame in the colour of text.
    fn close_question_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let question = self.close_question?;
        let said = if question.known {
            t!("close.question")
        } else {
            t!("close.question_unknown")
        };
        let mut answers = div().flex().flex_wrap().gap_2();
        for choice in question.choices() {
            let (selector, label) = match choice {
                CloseChoice::Close => ("close-answer-close", t!("close.close")),
                CloseChoice::Detach => ("close-answer-detach", t!("close.detach")),
                CloseChoice::Cancel => ("close-answer-cancel", t!("close.cancel")),
            };
            let chosen = choice == question.choice;
            answers = answers.child(
                div()
                    .debug_selector(move || selector.into())
                    .px_2()
                    .border_1()
                    .border_color(rgb(if chosen { FOREGROUND } else { QUESTION_BORDER }))
                    .when(chosen, |answer| answer.font_weight(FontWeight::BOLD))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.answer_close(choice, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(label.into_owned()),
            );
        }
        let mut bar = div()
            .debug_selector(|| "close-question".into())
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .occlude()
            .bg(rgb(QUESTION_BACKGROUND))
            .border_t_1()
            .border_color(rgb(QUESTION_BORDER))
            .child(div().font_weight(FontWeight::BOLD).child(said.into_owned()));
        if question.detach {
            bar = bar.child(t!("close.detach_reason").into_owned());
        }
        Some(bar.child(answers).child(t!("close.keys").into_owned()))
    }

    /// The question about the other keys of the SSH settings, laid over
    /// the pane like the question before closing: what the settings would
    /// offer (paths only), why the chosen key alone cannot be done if it
    /// cannot, the answers, and "always for this profile". The answer the
    /// keyboard stands on has a frame in the colour of text.
    fn keys_question_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let question = self.keys_question.as_ref()?;
        let counts = self.login_yes_counts(cx);
        let locale = rust_i18n::locale();
        let mut answers = div().flex().flex_wrap().gap_2();
        for choice in question.choices() {
            let (selector, label) = match choice {
                KeysChoice::OnlyChosen => ("keys-answer-only", t!("other_keys.only")),
                KeysChoice::AsConfigured => {
                    ("keys-answer-as-configured", t!("other_keys.as_configured"))
                }
                KeysChoice::Cancel => ("keys-answer-cancel", t!("other_keys.cancel")),
            };
            let chosen = choice == question.choice;
            answers = answers.child(
                div()
                    .debug_selector(move || selector.into())
                    // A long answer wraps in a narrow pane.
                    .max_w_full()
                    .px_2()
                    .border_1()
                    .border_color(rgb(if chosen { FOREGROUND } else { QUESTION_BORDER }))
                    .when(chosen, |answer| answer.font_weight(FontWeight::BOLD))
                    // Pale until it counts.
                    .when(!counts && choice != KeysChoice::Cancel, |answer| {
                        answer.opacity(PALE)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.answer_keys(choice, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(label.into_owned()),
            );
        }
        let always = div()
            .debug_selector(|| "keys-always".into())
            .flex()
            .gap_2()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.toggle_keys_always(cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex_none()
                    .child(if question.always { "[x]" } else { "[ ]" }),
            )
            // The words wrap in a narrow pane; nothing is cut.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(t!("other_keys.always").into_owned()),
            );
        let title = if question.offered.is_empty() {
            t!("other_keys.question_unread")
        } else {
            t!("other_keys.question")
        };
        // In a small pane the question scrolls rather than being cut.
        let mut bar = div()
            .id("keys-question")
            .debug_selector(|| "keys-question".into())
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .max_h(relative(1.))
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .occlude()
            .bg(rgb(QUESTION_BACKGROUND))
            .border_t_1()
            .border_color(rgb(QUESTION_BORDER))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(title.into_owned()),
            );
        for path in &question.offered {
            bar = bar.child(
                div()
                    .debug_selector(|| "keys-offered".into())
                    .pl_2()
                    .child(crate::ai_page::as_asked(path)),
            );
        }
        if !question.at_hops.is_empty() {
            let hops = t!("other_keys.at_hops", hops = question.at_hops.as_str());
            bar = bar.child(
                div()
                    .debug_selector(|| "keys-at-hops".into())
                    .child(hops.into_owned()),
            );
        }
        bar = bar.child(t!("other_keys.only_means").into_owned());
        if let Some(blocked) = question.blocked {
            bar = bar.child(
                div()
                    .debug_selector(|| "keys-blocked".into())
                    .child(crate::connect_failure::blocked_words(blocked, &locale)),
            );
        }
        bar = bar.child(t!("other_keys.as_configured_means").into_owned());
        Some(
            bar.child(answers)
                .child(always)
                .child(t!("other_keys.keys").into_owned()),
        )
    }

    /// The question about where a profile without a seal that counts leads,
    /// laid over the pane like the question about other keys: why it is
    /// asked, the host and every jump host, whether that is where the profile
    /// led the last time (with the old way if not), what is wrong with
    /// Mimir's own file of known hosts if something is, and the two answers.
    /// All of these hosts came from a file: data.
    fn way_question_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let question = self.way_question.as_ref()?;
        let way = &question.way;
        let counts = self.login_yes_counts(cx);
        let mut answers = div().flex().flex_wrap().gap_2();
        for (connect, selector, label) in [
            (true, "way-answer-connect", t!("unconfirmed_way.connect")),
            (false, "way-answer-cancel", t!("unconfirmed_way.cancel")),
        ] {
            let chosen = connect == question.connect;
            answers = answers.child(
                div()
                    .debug_selector(move || selector.into())
                    .max_w_full()
                    .px_2()
                    .border_1()
                    .border_color(rgb(if chosen { FOREGROUND } else { QUESTION_BORDER }))
                    .when(chosen, |answer| answer.font_weight(FontWeight::BOLD))
                    // Pale until it counts.
                    .when(connect && !counts, |answer| answer.opacity(PALE))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.answer_way(connect, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(label.into_owned()),
            );
        }
        let why = match way.why {
            mimir_proto::ProfileRestriction::VaultLocked => t!("unconfirmed_way.why_locked"),
            mimir_proto::ProfileRestriction::SealsUnreadable => {
                t!("unconfirmed_way.why_unreadable")
            }
            mimir_proto::ProfileRestriction::NotConfirmed => {
                t!("unconfirmed_way.why_not_confirmed")
            }
            mimir_proto::ProfileRestriction::ShellSettingsChanged => {
                t!("unconfirmed_way.why_shell_changed")
            }
            mimir_proto::ProfileRestriction::ShellSettingsNotSealed => {
                t!("unconfirmed_way.why_shell_not_sealed")
            }
        };
        // The whole way: the yes is one to every host on it.
        let several = way.jumps.len() > 1;
        let hosts = std::iter::once((
            "way-host".to_owned(),
            t!("unconfirmed_way.host").into_owned(),
            &way.host,
        ))
        .chain(way.jumps.iter().enumerate().map(|(index, jump)| {
            let number = index + 1;
            if several {
                (
                    format!("way-jump-{number}"),
                    t!("unconfirmed_way.jump_numbered", number = number).into_owned(),
                    jump,
                )
            } else {
                (
                    "way-jump".to_owned(),
                    t!("unconfirmed_way.jump").into_owned(),
                    jump,
                )
            }
        }));
        let known_hosts = match way.known_hosts {
            KnownHostsCheck::AsSealed => None,
            KnownHostsCheck::Differs => Some(t!("unconfirmed_way.known_hosts_differ")),
            KnownHostsCheck::NotSealed => Some(t!("unconfirmed_way.known_hosts_not_sealed")),
            KnownHostsCheck::NotChecked => Some(t!("unconfirmed_way.known_hosts_not_checked")),
        };
        // Where the profile counts the way is not in doubt, and the question
        // is about the file it sends there.
        let question_words = if way.shell_settings.is_some() {
            t!("unconfirmed_way.question_shell")
        } else {
            t!("unconfirmed_way.question")
        };
        let shell_settings = way.shell_settings.as_deref().map(|path| {
            div()
                .debug_selector(|| "way-shell-settings".into())
                .pl_2()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(t!("unconfirmed_way.shell_settings").into_owned())
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(crate::ai_page::as_asked(path)),
                )
        });
        let shell_diff = crate::shell_diff::shown(way);
        // The note of the last time, a second witness and no proof: the
        // change that happens once must not look like every other question.
        // The names of the hosts, and what the SSH settings and the login
        // make of them: each says for itself whether it is as it was.
        let differs = way.names_as_last_time() == Some(false);
        let last = match &way.last {
            None => t!("unconfirmed_way.last_not_known"),
            Some(_) if !differs => t!("unconfirmed_way.last_same"),
            Some(last) => {
                let host = crate::ai_page::as_asked(&last.host.to_string());
                if last.jumps.is_empty() {
                    t!("unconfirmed_way.last_differs", host = host)
                } else {
                    t!(
                        "unconfirmed_way.last_differs_jump",
                        host = host,
                        jump = crate::way::hops_asked(&last.jumps)
                    )
                }
            }
        };
        let last_known_hosts = way
            .last
            .as_ref()
            .and_then(|last| last.same_known_hosts)
            .map(|same| {
                if same {
                    t!("unconfirmed_way.last_known_hosts_same")
                } else {
                    t!("unconfirmed_way.last_known_hosts_differ")
                }
            });
        let last_settings = way.last.as_ref().map(|last| match last.same_settings {
            Some(true) => (
                "way-last-settings",
                t!("unconfirmed_way.last_settings_same"),
            ),
            // After an update of Mimir or of `ssh`: not known, and not the
            // user's settings.
            Some(false) if last.settings_made_otherwise => (
                "way-last-settings-updated",
                t!("unconfirmed_way.last_settings_updated"),
            ),
            Some(false) => (
                "way-last-settings-differ",
                t!("unconfirmed_way.last_settings_differ"),
            ),
            None => (
                "way-last-settings-not-known",
                t!("unconfirmed_way.last_settings_not_known"),
            ),
        });
        // In a small pane the question scrolls rather than being cut.
        let mut bar = div()
            .id("way-question")
            .debug_selector(|| "way-question".into())
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .max_h(relative(1.))
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .occlude()
            .bg(rgb(QUESTION_BACKGROUND))
            .border_t_1()
            .border_color(rgb(QUESTION_BORDER))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(question_words.into_owned()),
            );
        for (selector, label, hop) in hosts {
            bar = bar.child(
                div()
                    .debug_selector(move || selector)
                    .pl_2()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(label)
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(crate::ai_page::as_asked(&hop.to_string())),
                    ),
            );
        }
        let about_shell = shell_settings.is_some();
        bar = bar.children(shell_settings).children(shell_diff);
        if !about_shell {
            bar = bar.child(
                div()
                    .debug_selector(move || {
                        if differs {
                            "way-last-differs".into()
                        } else {
                            "way-last".into()
                        }
                    })
                    .when(differs, |line| line.font_weight(FontWeight::BOLD))
                    .child(last.into_owned()),
            );
        }
        if let (Some((selector, words)), Some(noted)) = (last_settings, &way.last) {
            bar = bar.child(
                div()
                    .debug_selector(move || selector.into())
                    .when(
                        noted.same_settings == Some(false) && !noted.settings_made_otherwise,
                        |line| line.font_weight(FontWeight::BOLD),
                    )
                    .child(words.into_owned()),
            );
        }
        bar = bar.child(why.into_owned());
        if let Some(known_hosts) = known_hosts {
            bar = bar.child(
                div()
                    .debug_selector(|| "way-known-hosts".into())
                    .child(known_hosts.into_owned()),
            );
        }
        if let Some(last_known_hosts) = last_known_hosts {
            bar = bar.child(
                div()
                    .debug_selector(|| "way-last-known-hosts".into())
                    .child(last_known_hosts.into_owned()),
            );
        }
        // How long the yes holds: one to the file outlives the run.
        let keys = if way.shell_settings.is_some() {
            t!("unconfirmed_way.keys_shell")
        } else {
            t!("unconfirmed_way.keys")
        };
        Some(bar.child(answers).child(keys.into_owned()))
    }

    fn scroll_page_up(&mut self, _: &ScrollPageUp, _window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.terminal.screen_lines() as i32;
        self.scroll_display(rows, cx);
    }

    fn scroll_page_down(
        &mut self,
        _: &ScrollPageDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.terminal.screen_lines() as i32;
        self.scroll_display(-rows, cx);
    }

    /// Scrolls the view; positive `rows` go back into the scrollback.
    pub fn scroll_display(&mut self, rows: i32, cx: &mut Context<Self>) {
        self.terminal.scroll_display(rows);
        self.extend_selection();
        cx.notify();
    }

    /// The cell under a position; positions outside snap to the nearest cell.
    fn cell_at(&self, position: Point<Pixels>) -> Option<GridPoint> {
        let (row, column) = self.view_cell(position)?;
        Some(self.terminal.viewport_to_grid(row, column))
    }

    /// The cell of the view under a position, row and column counted from
    /// 0 at the top left; positions outside snap to the nearest cell.
    fn view_cell(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let geometry = self.geometry?;
        let x = (position.x - geometry.bounds.origin.x).max(px(0.));
        let y = (position.y - geometry.bounds.origin.y).max(px(0.));
        let column = ((x / geometry.cell_width).floor() as usize).min(self.terminal.columns() - 1);
        let row =
            ((y / geometry.line_height).floor() as usize).min(self.terminal.screen_lines() - 1);
        Some((row, column))
    }

    /// Whether the program in the pane asked for the mouse. The pane header
    /// says so, because a click there does not select.
    pub fn program_has_mouse(&self) -> bool {
        self.terminal.mouse_modes().reporting != MouseReporting::Off
    }

    /// Whether a mouse event with these keys held goes to the program.
    ///
    /// Not with Shift: that keeps the mouse Mimir's (docs/SPEC.md, "Maus
    /// beim Agenten"). Not while a paste waits for an answer, because then
    /// nothing of the user's reaches the program. And not while the view is
    /// scrolled back: what is under the pointer then is the scrollback,
    /// which the program does not see, and a click it took for a cell of
    /// its screen could choose an entry of an agent's menu that the user
    /// never saw. There the mouse selects and the wheel scrolls, until the
    /// view is back on the live screen.
    fn reports_mouse(&self, modifiers: Modifiers) -> bool {
        !modifiers.shift
            && self.held_back_paste.is_none()
            && self.close_question.is_none()
            && !self.asks_before_login()
            && self.terminal.display_offset() == 0
            && self.program_has_mouse()
    }

    /// Sends the program the report of a mouse event at the cell under a
    /// position, if it asked for such events. Shift is never named in it:
    /// with Shift the mouse is Mimir's.
    fn report_mouse(
        &mut self,
        action: MouseAction,
        button: Option<ReportedButton>,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((row, column)) = self.view_cell(position) else {
            return false;
        };
        let keys = KeyModifiers {
            shift: false,
            control: modifiers.control,
            alt: modifiers.alt,
        };
        let modes = self.terminal.mouse_modes();
        let Some(bytes) = encode_mouse(action, button, keys, column, row, modes) else {
            return false;
        };
        self.reported_cell = Some((row, column));
        cx.emit(TerminalViewEvent::Input(bytes));
        true
    }

    /// The pointer moved while a button whose press went to the program is
    /// held, or the window saw it move with no button held after such a
    /// press.
    fn report_drag(
        &mut self,
        position: Point<Pixels>,
        pressed: Option<MouseButton>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let Some(button) = self.reported_button else {
            return;
        };
        if pressed.is_none() {
            // The release happened where the window did not see it. The
            // program is told now, or it would hold the button forever.
            self.reported_button = None;
            self.report_mouse(MouseAction::Release, Some(button), position, modifiers, cx);
            return;
        }
        if self.view_cell(position) != self.reported_cell {
            self.report_mouse(MouseAction::Motion, Some(button), position, modifiers, cx);
        }
    }

    /// The pointer moved over the pane with no button held: a program that
    /// asked for all movement (mode 1003) is told of every cell it enters.
    fn report_hover(
        &mut self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let wants_all = self.terminal.mouse_modes().reporting == MouseReporting::Motion;
        if !wants_all || self.drag.is_some() || !self.reports_mouse(modifiers) {
            return;
        }
        if self.view_cell(position) != self.reported_cell {
            self.report_mouse(MouseAction::Motion, None, position, modifiers, cx);
        }
    }

    /// A button went up somewhere in the window.
    fn released(
        &mut self,
        button: MouseButton,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let reported = self
            .reported_button
            .filter(|reported| reported_button(button) == Some(*reported));
        if let Some(reported) = reported {
            self.reported_button = None;
            self.report_mouse(
                MouseAction::Release,
                Some(reported),
                position,
                modifiers,
                cx,
            );
        } else if button == MouseButton::Left {
            self.mouse_up(cx);
        }
    }

    /// The end of the selection for a pointer position. Above the pane it is
    /// the first cell of the view, below it the last one, so that a drag over
    /// the edge takes whole rows.
    fn head_at(&self, position: Point<Pixels>) -> Option<GridPoint> {
        let geometry = self.geometry?;
        if position.y < geometry.bounds.top() {
            Some(self.terminal.viewport_to_grid(0, 0))
        } else if position.y >= geometry.bounds.bottom() {
            let row = self.terminal.screen_lines() - 1;
            let column = self.terminal.columns() - 1;
            Some(self.terminal.viewport_to_grid(row, column))
        } else {
            self.cell_at(position)
        }
    }

    /// Rows to scroll per tick for a pointer outside the pane: positive above
    /// it, negative below, faster the further away, at most one screen.
    fn autoscroll_rows(&self, position: Point<Pixels>) -> i32 {
        let Some(geometry) = self.geometry else {
            return 0;
        };
        let distance = if position.y < geometry.bounds.top() {
            geometry.bounds.top() - position.y
        } else if position.y >= geometry.bounds.bottom() {
            position.y - geometry.bounds.bottom()
        } else {
            return 0;
        };
        let rows = 1 + (distance / geometry.line_height).floor() as usize;
        let rows = rows.min(self.terminal.screen_lines()) as i32;
        if position.y < geometry.bounds.top() {
            rows
        } else {
            -rows
        }
    }

    fn mouse_down(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(anchor) = self.cell_at(position) else {
            return;
        };
        self.selection = None;
        self.drag = Some(Drag { anchor, position });
        cx.notify();
    }

    fn mouse_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        drag.position = position;
        self.extend_selection();

        if self.autoscroll_rows(position) == 0 {
            self.autoscroll = None;
        } else if self.autoscroll.is_none() {
            self.autoscroll = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(AUTOSCROLL_INTERVAL).await;
                let keep_going = this
                    .update(cx, |this, cx| this.autoscroll_tick(cx))
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }));
        }
        cx.notify();
    }

    /// Moves the end of the selection to the pointer. A selection only comes
    /// into being once the pointer has left the pressed cell.
    fn extend_selection(&mut self) {
        let Some(drag) = &self.drag else {
            return;
        };
        let Some(head) = self.head_at(drag.position) else {
            return;
        };
        match self.selection.as_mut() {
            Some(selection) => selection.set_head(head),
            None if head != drag.anchor => {
                let mut selection = Selection::new(drag.anchor);
                selection.set_head(head);
                self.selection = Some(selection);
            }
            None => {}
        }
    }

    /// One step of scrolling while the pointer is held outside the pane.
    /// Returns whether the timer should go on.
    fn autoscroll_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(drag) = &self.drag else {
            return false;
        };
        let rows = self.autoscroll_rows(drag.position);
        if rows == 0 {
            return false;
        }
        self.terminal.scroll_display(rows);
        self.extend_selection();
        cx.notify();
        true
    }

    /// Ends the drag. Selecting copies at once: to the clipboard and to the
    /// primary selection.
    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_none() {
            return;
        }
        self.autoscroll = None;
        if let Some(text) = self.selected_text_told(cx).filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(geometry) = self.geometry else {
            return;
        };
        let line_height = f32::from(geometry.line_height);
        let delta = event.delta.pixel_delta(geometry.line_height);
        self.scroll_remainder += f32::from(delta.y);
        let rows = (self.scroll_remainder / line_height).trunc();
        self.scroll_remainder -= rows * line_height;
        if rows == 0. {
            return;
        }
        let rows = rows as i32;
        // One report or one arrow key for every whole row, but not more
        // than a screen for one event: a fast flick on a touchpad must not
        // flood the program, which would still be moving long after.
        let count = rows.unsigned_abs().min(self.terminal.screen_lines() as u32);
        if self.reports_mouse(event.modifiers) {
            let button = if rows > 0 {
                ReportedButton::WheelUp
            } else {
                ReportedButton::WheelDown
            };
            let Some((row, column)) = self.view_cell(event.position) else {
                return;
            };
            let keys = KeyModifiers {
                shift: false,
                control: event.modifiers.control,
                alt: event.modifiers.alt,
            };
            let modes = self.terminal.mouse_modes();
            let report = encode_mouse(MouseAction::Press, Some(button), keys, column, row, modes);
            if let Some(report) = report {
                cx.emit(TerminalViewEvent::Input(report.repeat(count as usize)));
            }
        } else if self.wheel_sends_arrows(event.modifiers) {
            let key = if rows > 0 { "up" } else { "down" };
            let arrow = encode_key(
                key,
                None,
                KeyModifiers::default(),
                self.terminal.application_cursor(),
            );
            if let Some(arrow) = arrow {
                cx.emit(TerminalViewEvent::Input(arrow.repeat(count as usize)));
            }
        } else {
            self.scroll_display(rows, cx);
        }
    }

    /// Whether the wheel goes to the program as arrow keys: on the
    /// alternate screen, which has no scrollback, where the program left
    /// mode 1007 set and did not take the mouse (that is asked first).
    /// Shift keeps the wheel Mimir's here too.
    fn wheel_sends_arrows(&self, modifiers: Modifiers) -> bool {
        !modifiers.shift
            && self.held_back_paste.is_none()
            && self.close_question.is_none()
            && !self.asks_before_login()
            && self.terminal.alternate_screen()
            && self.terminal.alternate_scroll()
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text_told(cx).filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn copy_as_one_line_action(
        &mut self,
        _: &CopyAsOneLine,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy_as_one_line(cx);
    }

    /// Copies the selection as one line: for an address or a command that
    /// the program itself broke into lines.
    fn copy_as_one_line(&mut self, cx: &mut Context<Self>) {
        let line = self.selected_text_told(cx).map(|text| as_one_line(&text));
        if let Some(line) = line.filter(|line| !line.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(line));
        }
    }

    /// A line was sent off to the program with Enter, by the user or by a
    /// client: what follows is the output of that command.
    pub(crate) fn line_sent_off(&mut self) {
        self.terminal.mark_command_submitted();
        // It may lead to another directory: the remote holds until the next
        // occasion to ask.
        self.remote_told = None;
        self.remote_overtaken = self.remote_asked;
    }

    fn copy_last_output_action(
        &mut self,
        _: &CopyLastOutput,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy_last_output(cx);
    }

    /// Copies what the last command wrote, as far as it is still there.
    fn copy_last_output(&mut self, cx: &mut Context<Self>) {
        let Some(output) = self.terminal.last_command_output() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(output.text));
        self.tell_left_out(output.blanked, false, cx);
        if !output.complete {
            cx.emit(TerminalViewEvent::OutputIncomplete);
        }
    }

    /// Whether these keys, held during a click, choose the address under
    /// the pointer: Ctrl. Where a program took the mouse, a click with Ctrl
    /// is the program's like every other click; there Shift has to be held
    /// as well, as for selecting (docs/SPEC.md, "Maus beim Agenten"). Ctrl
    /// and Shift choose in every pane, so that nobody has to know which
    /// program has the mouse.
    fn chooses_links(&self, modifiers: Modifiers) -> bool {
        if !modifiers.control || modifiers.alt || modifiers.platform {
            return false;
        }
        modifiers.shift || self.terminal.mouse_modes().reporting == MouseReporting::Off
    }

    /// The cell under a position, if it is on one. Unlike `cell_at`, a
    /// position beside the grid is on no cell: an address is chosen on its
    /// own cells only.
    fn cell_under(&self, position: Point<Pixels>) -> Option<GridPoint> {
        let geometry = self.geometry?;
        let x = position.x - geometry.bounds.origin.x;
        let y = position.y - geometry.bounds.origin.y;
        if x < px(0.) || y < px(0.) {
            return None;
        }
        let column = (x / geometry.cell_width).floor() as usize;
        let row = (y / geometry.line_height).floor() as usize;
        (column < self.terminal.columns() && row < self.terminal.screen_lines())
            .then(|| self.terminal.viewport_to_grid(row, column))
    }

    /// The address on the web under a position, as the grid has it now:
    /// what is shown is what is chosen. A reference such as `!243` is a
    /// link to the address made from the remote, if one is known.
    fn link_under(&self, position: Point<Pixels>) -> Option<Link> {
        let point = self.cell_under(position)?;
        link_at(&self.terminal, point).or_else(|| self.reference_link(point))
    }

    /// The reference that covers a cell as a link: its cells, the address
    /// made from the remote and its number, and its words. Nothing is
    /// looked for while no remote is known.
    fn reference_link(&self, point: GridPoint) -> Option<Link> {
        let remote = self.remote.as_deref()?;
        let found = reference_at(&self.terminal, point)?;
        let address = reference_address(remote, found.reference)?;
        Some(Link {
            start: found.start,
            end: found.end,
            address,
            shown: Some(found.shown),
        })
    }

    /// The address the entry "Copy address" of the open menu copies: the
    /// one the menu was opened over, or that of the reference it was opened
    /// over, once the remote is known.
    fn menu_target(&self) -> Option<String> {
        self.menu_address.clone().or_else(|| {
            let remote = self.remote.as_deref()?;
            reference_address(remote, self.menu_reference?)
        })
    }

    /// The address that is underlined: the one under the pointer while the
    /// keys that choose an address are held. It is found anew for every
    /// picture, so that the line is right while output moves the rows.
    fn pointed_link(&self) -> Option<Link> {
        let (position, modifiers) = self.link_pointer?;
        // What the program asks of the mouse may have changed since.
        if !self.chooses_links(modifiers) {
            return None;
        }
        self.link_under(position)
    }

    /// Where the link under the pointer leads, while it is underlined and
    /// a program linked its words to a target of their own (OSC 8): what
    /// the line at the foot of the pane shows. `None` for an address that
    /// is written out, whose words are where it leads, and without Ctrl.
    pub fn link_target_shown(&self) -> Option<LinkTarget> {
        target_of(self.pointed_link()?)
    }

    /// The line at the foot of the pane that shows where a link leads whose
    /// words do not say it (`link_target_shown`). It lies over the last row
    /// of the grid and grows upwards where it needs a second line. It never
    /// covers the link it describes: where the link reaches into the rows
    /// the line would cover, it lies at the top edge of the pane instead.
    /// It takes no part in the mouse: the pointer stays on the grid under it.
    fn link_target_line(&self, scale: f32) -> Option<impl IntoElement> {
        let link = self.pointed_link()?;
        let link_end = link.end;
        let LinkTarget {
            target,
            words_differ,
        } = target_of(link)?;
        let geometry = self.geometry?;
        // The line is set in the grid's typeface: a character takes a cell.
        let text_width = geometry.bounds.size.width - px(2. * theme::PAD * scale);
        let room = (text_width / geometry.cell_width).floor().max(0.) as usize;
        let shown = shortened_target(&target, room);
        let differs_text = words_differ.then(|| t!("terminal.link_target_differs").into_owned());

        // How many rows of the grid the line covers: its lines of text, as
        // they wrap in that room, its insets and its hairline.
        let lines_of = |text: &str| text.chars().count().div_ceil(room.max(1)).max(1);
        let lines = lines_of(&shown) + differs_text.as_deref().map_or(0, lines_of);
        let height =
            f32::from(geometry.line_height) * lines as f32 + 2. * LINK_TARGET_INSET * scale + 1.;
        let covered = (height / f32::from(geometry.line_height)).ceil().max(1.) as i32;
        let screen_lines = self.terminal.screen_lines() as i32;
        let last_row_of_link = link_end.line + self.terminal.display_offset() as i32;
        let at_top = last_row_of_link >= screen_lines - covered;

        let differs = differs_text.map(|text| {
            div()
                .debug_selector(|| "terminal-link-target-differs".into())
                .text_color(rgb(theme::TEXT_MUTED))
                .child(text)
        });
        Some(
            div()
                .debug_selector(|| "terminal-link-target-line".into())
                .absolute()
                .left_0()
                .right_0()
                .when(at_top, |line| line.top_0().border_b_1())
                .when(!at_top, |line| line.bottom_0().border_t_1())
                .px(theme::m(theme::PAD))
                .py(theme::m(LINK_TARGET_INSET))
                .flex()
                .flex_col()
                .bg(rgb(theme::SURFACE))
                .border_color(rgb(theme::LINE))
                .children(differs)
                .child(
                    div()
                        .debug_selector(|| "terminal-link-target".into())
                        .text_color(rgb(theme::TEXT))
                        .child(shown),
                ),
        )
    }

    /// Takes note of the pointer and the keys for the line under an
    /// address. `pointer` is where the pointer is, if it is over the pane
    /// with no button held. Unless the keys are those that choose an
    /// address, nothing is looked for, and a new picture is drawn only if
    /// another address is underlined than before, or none.
    fn point_at_links(
        &mut self,
        pointer: Option<Point<Pixels>>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let pointer = pointer
            .filter(|_| self.chooses_links(modifiers) && self.drag.is_none() && self.menu.is_none())
            .map(|position| (position, modifiers));
        if pointer == self.link_pointer {
            return;
        }
        // The keys that choose a link came down over the pane: a reference
        // under the pointer needs the remote.
        if pointer.is_some() && self.link_pointer.is_none() {
            self.want_remote(cx);
        }
        let before = self.pointed_link();
        self.link_pointer = pointer;
        self.look_at_link_anew();
        if self.pointed_link() != before {
            cx.notify();
        }
    }

    /// Ctrl or Shift went down or up while the pane has the keyboard: the
    /// line under an address comes and goes with the key, also while the
    /// pointer rests.
    fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Typing capitals costs nothing: without Ctrl there is no address
        // to find, and nothing to take away unless a line is shown.
        if !event.modifiers.control && self.link_pointer.is_none() {
            return;
        }
        let position = window.mouse_position();
        let over = self
            .hitbox
            .as_ref()
            .is_some_and(|hitbox| hitbox.is_hovered_at(position, window));
        self.point_at_links(over.then_some(position), event.modifiers, cx);
    }

    /// Copies the address the menu was opened over: all of it, without the
    /// line breaks of the rows it is shown in, or the target the program
    /// linked the text to (OSC 8).
    fn copy_menu_address(&mut self, cx: &mut Context<Self>) {
        let address = self.menu_target();
        self.menu_address = None;
        self.menu_reference = None;
        if let Some(address) = address {
            cx.write_to_clipboard(ClipboardItem::new_string(address));
        }
    }

    /// A press of a mouse button inside the pane, with the keys held.
    fn pressed(
        &mut self,
        button: MouseButton,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        // With the menu open, a press beside it only closes it.
        if self.menu.take().is_some() && button != MouseButton::Right {
            cx.notify();
            return;
        }
        // Where the program took the mouse, a press without Shift is the
        // program's, also with Ctrl over an address (`chooses_links`).
        if self.reports_mouse(modifiers) {
            if let Some(reported) = reported_button(button) {
                let action = MouseAction::Press;
                if self.report_mouse(action, Some(reported), position, modifiers, cx) {
                    self.reported_button = Some(reported);
                }
            }
            cx.notify();
            return;
        }
        match button {
            MouseButton::Left => {
                // Ctrl and a click on an address chooses it, and is nothing
                // else then: not the start of a selection, and nothing for
                // the program. Beside an address it is a click like any.
                let chosen = self
                    .chooses_links(modifiers)
                    .then(|| self.link_under(position))
                    .flatten();
                match chosen {
                    Some(link) if self.link_stood(cx) => {
                        cx.emit(TerminalViewEvent::LinkChosen(link.address));
                    }
                    // Output has just changed the link under the pointer:
                    // the click opens nothing, and is nothing else.
                    Some(_) => cx.notify(),
                    None => {
                        // A reference that is no link yet: an occasion to
                        // ask for the remote, for a window without the
                        // keyboard never hears of Ctrl alone.
                        if self.chooses_links(modifiers)
                            && self
                                .cell_under(position)
                                .is_some_and(|point| reference_at(&self.terminal, point).is_some())
                        {
                            self.want_remote(cx);
                        }
                        self.mouse_down(position, cx);
                    }
                }
            }
            MouseButton::Middle => self.paste_primary(cx),
            MouseButton::Right => {
                // Over an address the menu offers to copy it whole. Over a
                // reference whose remote is not known yet, it offers that
                // once the remote is there.
                self.menu_address = self.link_under(position).map(|link| link.address);
                self.menu_reference = match (&self.menu_address, self.cell_under(position)) {
                    (None, Some(point)) => {
                        reference_at(&self.terminal, point).map(|found| found.reference)
                    }
                    _ => None,
                };
                self.menu = Some(position);
                self.menu_choice = None;
                self.link_pointer = None;
                self.want_remote(cx);
                cx.notify();
            }
            MouseButton::Navigate(_) => {}
        }
    }

    /// What the menu of the pane offers right now, in its order.
    fn menu_entries(&self) -> Vec<MenuEntry> {
        let has_selection = self.selected_text().is_some_and(|text| !text.is_empty());
        let mut entries = Vec::with_capacity(10);
        // Only where the menu was opened over an address: the first entry
        // is about what is under the pointer.
        if self.menu_target().is_some() {
            entries.push(MenuEntry {
                selector: "menu-copy-address",
                label: t!("menu.copy_address").into_owned(),
                keys: None,
                enabled: true,
                action: Self::copy_menu_address,
            });
        }
        // Only where a copy of the selection would leave something out.
        if self.copy_leaves_out() {
            entries.push(MenuEntry {
                selector: "menu-copy-raw",
                label: t!("menu.copy_raw").into_owned(),
                keys: None,
                enabled: true,
                action: Self::copy_raw,
            });
        }
        entries.extend([
            MenuEntry {
                selector: "menu-copy",
                label: t!("menu.copy").into_owned(),
                keys: Some(COPY_KEYS),
                enabled: has_selection,
                action: Self::copy_selection,
            },
            MenuEntry {
                selector: "menu-copy-one-line",
                label: t!("menu.copy_one_line").into_owned(),
                keys: None,
                enabled: has_selection,
                action: Self::copy_as_one_line,
            },
            MenuEntry {
                selector: "menu-paste",
                label: t!("menu.paste").into_owned(),
                keys: Some(PASTE_KEYS),
                enabled: true,
                action: Self::paste_clipboard,
            },
            MenuEntry {
                selector: "menu-copy-output",
                label: t!("menu.copy_output").into_owned(),
                keys: None,
                enabled: self.terminal.last_command_output().is_some(),
                action: Self::copy_last_output,
            },
            MenuEntry {
                selector: "menu-rename-pane",
                label: t!("menu.rename_pane").into_owned(),
                keys: Some(RENAME_KEYS),
                enabled: true,
                action: |_, cx| cx.emit(TerminalViewEvent::RenameRequested),
            },
            // The SSH keys of Mimir: their command into this pane, or
            // copied (`docs/SPEC.md`, "SSH-Schlüssel").
            MenuEntry {
                selector: "menu-public-key",
                label: t!("menu.public_key").into_owned(),
                keys: None,
                enabled: true,
                action: |_, cx| cx.emit(TerminalViewEvent::PublicKeyRequested),
            },
        ]);
        // What an AI may run here unasked: switched by the user alone.
        entries.push(MenuEntry {
            selector: "menu-simple-commands",
            label: self.simple_commands_words(),
            keys: Some(SIMPLE_COMMANDS_KEYS),
            enabled: true,
            action: |_, cx| cx.emit(TerminalViewEvent::SimpleCommandsRequested),
        });
        // Auto mode: on only after the bar that asks, off at once.
        entries.push(MenuEntry {
            selector: "menu-auto-mode",
            label: t!("menu.auto_mode").into_owned(),
            keys: Some(AUTO_MODE_KEYS),
            enabled: true,
            action: |_, cx| cx.emit(TerminalViewEvent::AutoModeRequested),
        });
        entries.push(MenuEntry {
            selector: "menu-auto-all-off",
            label: t!("menu.auto_all_off").into_owned(),
            keys: Some(AUTO_ALL_OFF_KEYS),
            enabled: true,
            action: |_, cx| cx.emit(TerminalViewEvent::AutoAllOffRequested),
        });
        // Talking to the program of the pane: a switch of its own, on only
        // in a pane in auto mode and after the bar that asks, off at once.
        entries.push(MenuEntry {
            selector: "menu-talking",
            label: t!("menu.talking").into_owned(),
            keys: Some(TALKING_KEYS),
            enabled: true,
            action: |_, cx| cx.emit(TerminalViewEvent::TalkingRequested),
        });
        // What the agents of this pane did: in every pane, as the action
        // in the agent panel; the page says when nothing is recorded.
        entries.push(MenuEntry {
            selector: "menu-record",
            label: t!("menu.record").into_owned(),
            keys: Some(RECORD_KEYS),
            enabled: true,
            action: |_, cx| cx.emit(TerminalViewEvent::RecordRequested),
        });
        // Only where the pane is held in a session that outlives it.
        if self.detachable {
            entries.push(MenuEntry {
                selector: "menu-detach-pane",
                label: t!("menu.detach_pane").into_owned(),
                keys: None,
                enabled: true,
                action: |_, cx| cx.emit(TerminalViewEvent::DetachRequested),
            });
        }
        entries
    }

    /// Opens the menu of the pane at the cursor, with the keyboard on its first
    /// entry that can be chosen: every entry is there without a pointer. Not
    /// while a question stands in the pane, which has the keys then.
    fn show_menu(&mut self, _: &ShowMenu, _window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.close_question.is_some()
            || self.held_back_paste.is_some()
            || self.asks_before_login();
        let Some(geometry) = self.geometry.filter(|_| !asked) else {
            return;
        };
        let cursor = self.terminal.cursor();
        let last = self.terminal.screen_lines().saturating_sub(1) as i32;
        let row = (cursor.line + self.terminal.display_offset() as i32).clamp(0, last);
        self.menu_address = None;
        self.menu_reference = None;
        self.menu = Some(point(
            geometry.bounds.left() + geometry.cell_width * cursor.column as f32,
            geometry.bounds.top() + geometry.line_height * (row + 1) as f32,
        ));
        let entries = self.menu_entries();
        let first = entries.iter().find(|entry| entry.enabled);
        self.menu_choice = first.map(|entry| entry.selector);
        cx.notify();
    }

    /// Whether a menu that was opened with a key took this one: the arrows go
    /// from entry to entry and Enter chooses. No key of it reaches the program;
    /// any other closes the menu, and nothing is typed by it either.
    fn menu_took_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(chosen) = self.menu_choice.filter(|_| self.menu.is_some()) else {
            return false;
        };
        let entries = self.menu_entries();
        let open: Vec<&'static str> = entries
            .iter()
            .filter(|entry| entry.enabled)
            .map(|entry| entry.selector)
            .collect();
        let place = open.iter().position(|name| *name == chosen).unwrap_or(0);
        let to = match key {
            "down" | "tab" => (place + 1) % open.len().max(1),
            "up" => (place + open.len().max(1) - 1) % open.len().max(1),
            "home" => 0,
            "end" => open.len().saturating_sub(1),
            _ => {
                self.menu = None;
                self.menu_choice = None;
                // One that went while the menu was open does nothing.
                let entry = entries.iter().find(|entry| entry.selector == chosen);
                if let Some(entry) = entry.filter(|entry| entry.enabled) {
                    if key == "enter" {
                        (entry.action)(self, cx);
                    }
                }
                return true;
            }
        };
        self.menu_choice = open.get(to).copied();
        true
    }

    /// The menu of a right click, opened at the pointer over everything
    /// else in the window. It is as wide as its longest entry with the keys
    /// beside it, in every language and at every text size, but never
    /// wider than the window; where it would leave the window it opens to
    /// the left of the pointer or above it, and is moved in as far as
    /// needed. `room` is the width of the window.
    fn context_menu(
        &self,
        scale: f32,
        room: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let position = self.menu?;
        let geometry = self.geometry?;
        let entries = self.menu_entries();
        // As wide as the longest entry: the menu is in the terminal's type,
        // where every character takes one advance, so the width is counted
        // and not left to the room of the pane it was opened in.
        let advance = f32::from(geometry.cell_width) * MENU_TEXT_SIZE / FONT_SIZE;
        let widest = entries
            .iter()
            .map(|entry| {
                let keys = entry.keys.map_or(0., |keys| {
                    2. * theme::PAD * scale
                        + crate::shortcuts::display(keys).chars().count() as f32 * advance
                });
                entry.label.chars().count() as f32 * advance + keys
            })
            .fold(0., f32::max);
        // The insets of an entry and the border of one pixel on each side.
        let wanted = (widest + 2. * MENU_INSET * scale + 2.).ceil();
        let width = px(wanted.max(MENU_MIN_WIDTH * scale)).min(room);
        let mut menu = div()
            .debug_selector(|| "context-menu".into())
            .w(width)
            .flex()
            .flex_col()
            .py(theme::m(MENU_PADDING))
            .occlude()
            .bg(rgb(MENU_BACKGROUND))
            .border_1()
            .border_color(rgb(MENU_BORDER))
            .text_size(theme::m(MENU_TEXT_SIZE))
            // A press outside the pane closes it, as one beside it in the
            // pane does (`pressed`); what was pressed there gets the press.
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                let in_pane = this
                    .geometry
                    .is_some_and(|geometry| geometry.bounds.contains(&event.position));
                if !in_pane && this.menu.take().is_some() {
                    cx.notify();
                }
            }));
        for entry in entries {
            let is_chosen = self.menu_choice == Some(entry.selector);
            let MenuEntry {
                selector,
                label,
                keys,
                enabled,
                action,
            } = entry;
            // The keys stand quietly at the right end: read once, then
            // used instead of the menu.
            let keys = keys.map(|keys| {
                div()
                    .debug_selector(move || format!("{selector}-keys"))
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(rgb(MENU_KEYS))
                    .child(crate::shortcuts::display(keys))
            });
            menu = menu.child(
                div()
                    .debug_selector(move || selector.into())
                    .min_h(theme::m(MENU_ENTRY_HEIGHT))
                    .px(theme::m(MENU_INSET))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(theme::m(2. * theme::PAD))
                    .text_color(rgb(if enabled {
                        FOREGROUND
                    } else {
                        MENU_TEXT_DISABLED
                    }))
                    .when(enabled, |entry| {
                        entry.hover(|style| style.bg(rgb(MENU_HOVER)))
                    })
                    // Where the keyboard stands: the ground and a bar.
                    .when(is_chosen, |entry| {
                        entry.relative().bg(rgb(MENU_HOVER)).child(
                            div()
                                .debug_selector(|| "menu-chosen".into())
                                .absolute()
                                .left_0()
                                .top_0()
                                .h_full()
                                .w(theme::m(2.))
                                .bg(rgb(FOREGROUND)),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            if enabled {
                                action(this, cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    // The words are whole; only in a window narrower than
                    // the entry do they wrap, never past its edge.
                    .child(
                        div()
                            .debug_selector(move || format!("{selector}-label"))
                            .flex_grow(1.)
                            .flex_shrink(1.)
                            .flex_basis(gpui::Length::Auto)
                            .min_w_0()
                            .child(label),
                    )
                    .children(keys),
            );
        }
        Some(gpui::deferred(gpui::anchored().position(position).child(menu)).with_priority(1))
    }

    /// What the element paints: the runs of every row of the view, the
    /// selected columns of every row, the cells of the address under the
    /// pointer while Ctrl is held, and the cursor cell if it is in view.
    fn frame(&self) -> Frame {
        let columns = self.terminal.columns();
        let range = self.selection.map(|selection| selection.range());
        let pointed = self.pointed_link();
        let mut underlined = Vec::new();
        let mut rows = Vec::with_capacity(self.terminal.screen_lines());
        let mut selected = Vec::with_capacity(self.terminal.screen_lines());
        for row in 0..self.terminal.screen_lines() {
            let line = self.terminal.viewport_to_grid(row, 0).line;
            rows.push(self.terminal.row_runs(line));
            let cells = pointed
                .as_ref()
                .and_then(|link| link.columns_in(line, columns));
            if let Some((from, to)) = cells {
                underlined.push((row, from, to));
            }
            selected.push(range.and_then(|(start, end)| {
                if line < start.line || line > end.line {
                    return None;
                }
                let from = if line == start.line { start.column } else { 0 };
                let to = if line == end.line {
                    end.column + 1
                } else {
                    columns
                };
                Some((from, to))
            }));
        }
        let cursor = self.terminal.cursor();
        let cursor_row = cursor.line + self.terminal.display_offset() as i32;
        let cursor = (self.terminal.cursor_visible()
            && (0..self.terminal.screen_lines() as i32).contains(&cursor_row))
        .then_some((cursor_row as usize, cursor.column));
        Frame {
            rows,
            selected,
            found: self.places_in_view(),
            link: underlined,
            cursor,
        }
    }
}

/// The button of a mouse report for a button of the window; the side
/// buttons for back and forward have none.
fn reported_button(button: MouseButton) -> Option<ReportedButton> {
    match button {
        MouseButton::Left => Some(ReportedButton::Left),
        MouseButton::Middle => Some(ReportedButton::Middle),
        MouseButton::Right => Some(ReportedButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = theme::scale(window);
        self.mark_login_question_seen(window, cx);
        div()
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy_last_output_action))
            .on_action(cx.listener(Self::show_menu))
            .on_action(cx.listener(Self::copy_as_one_line_action))
            .on_action(cx.listener(Self::scroll_page_up))
            .on_action(cx.listener(Self::scroll_page_down))
            .on_action(cx.listener(Self::open_search))
            .on_drop(cx.listener(|_, files: &ExternalPaths, _, cx| {
                cx.emit(TerminalViewEvent::FilesDropped(files.paths().to_vec()));
            }))
            .on_key_down(cx.listener(Self::key_down))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .font_family(FONT_FAMILY)
            .text_size(theme::m(FONT_SIZE))
            .line_height(theme::m(LINE_HEIGHT))
            .text_color(rgb(FOREGROUND))
            .relative()
            .child(TerminalElement { view: cx.entity() })
            .children(self.link_target_line(scale))
            .children(self.paste_question(cx))
            .children(self.close_question_bar(cx))
            .children(self.keys_question_bar(cx))
            .children(self.way_question_bar(cx))
            .children(self.context_menu(scale, window.viewport_size().width, cx))
            .children(self.search_bar(cx))
    }
}

struct Frame {
    rows: Vec<Vec<Run>>,
    /// Per row: the selected columns, end exclusive.
    selected: Vec<Option<(usize, usize)>>,
    /// Per row: what an open search found, see `places_in_view`.
    found: Vec<Vec<(usize, usize, bool)>>,
    /// The cells of the address a click would choose, for the line under
    /// it: the row of the view and its columns from and to, end exclusive.
    /// Empty unless Ctrl is held with the pointer on an address.
    link: Vec<(usize, usize, usize)>,
    /// Row and column of the cursor in the view.
    cursor: Option<(usize, usize)>,
}

struct TerminalElement {
    view: Entity<TerminalView>,
}

struct TerminalPrepaint {
    hitbox: Hitbox,
    geometry: Geometry,
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TerminalPrepaint;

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
        let mut style = Style::default();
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
        _cx: &mut App,
    ) -> Self::PrepaintState {
        // Font, size and line height come from the style of the ancestors.
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let font_id = window.text_system().resolve_font(&text_style.font());
        // The advance, not `em_width`: that one is the narrower glyph box.
        let cell_width = window
            .text_system()
            .advance(font_id, font_size, 'm')
            .map(|advance| advance.width)
            .unwrap_or(font_size * 0.6);
        TerminalPrepaint {
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
            geometry: Geometry {
                bounds,
                cell_width,
                line_height: window.line_height(),
            },
        }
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
        let geometry = prepaint.geometry;
        let hitbox = prepaint.hitbox.clone();
        let rise = theme::raster(LINK_LINE_RISE, theme::scale(window));
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());

        // Hands the geometry to the view without `cx.notify()`: this records
        // where the grid is, it does not change what is shown.
        let (frame, focused, preedit, input_cell, focus_handle) =
            self.view.update(cx, |view, cx| {
                view.painted(geometry, cx);
                view.hitbox = Some(hitbox.clone());
                let focused = view.focus_handle.is_focused(window);
                (
                    view.frame(),
                    focused,
                    view.preedit_for_frame(focused),
                    view.input_cell(),
                    view.focus_handle.clone(),
                )
            });
        // Text of an input method reaches the pane through this; it only
        // counts while the pane has the keyboard (`ime`).
        window.handle_input(
            &focus_handle,
            ime::PaneInput {
                view: self.view.clone(),
            },
            cx,
        );
        let link_shown = !frame.link.is_empty();
        let cell = |row: usize, from: usize, to: usize| {
            Bounds::new(
                point(
                    bounds.origin.x + geometry.cell_width * from,
                    bounds.origin.y + geometry.line_height * row,
                ),
                size(
                    geometry.cell_width * to.saturating_sub(from),
                    geometry.line_height,
                ),
            )
        };

        // Nothing clips to the element by itself.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // Back to front: pane, cell backgrounds, selection, cursor, text.
            // Where the cleared window has the colour of the background
            // already, painting it again only costs time.
            if cx
                .try_global::<Drawing>()
                .is_none_or(|drawing| drawing.fill_background)
            {
                window.paint_quad(fill(bounds, rgb(BACKGROUND)));
            }
            for (row, runs) in frame.rows.iter().enumerate() {
                for run in runs {
                    if let Some(background) = run.background {
                        let cells = cell(row, run.column, run.column + run.width);
                        window.paint_quad(fill(cells, rgb(background.to_hex())));
                    }
                }
            }
            for (row, found) in frame.found.iter().enumerate() {
                for (from, to, on_it) in found {
                    let cells = cell(row, *from, *to);
                    window.paint_quad(fill(cells, rgb(theme::MATCH)));
                    // The place the search stands on has a frame as well.
                    if *on_it {
                        window.paint_quad(outline(cells, rgb(theme::TEXT), BorderStyle::Solid));
                    }
                }
            }
            for (row, selected) in frame.selected.iter().enumerate() {
                if let Some((from, to)) = *selected {
                    window.paint_quad(fill(cell(row, from, to), rgb(SELECTION_BACKGROUND)));
                }
            }
            if let Some((row, column)) = frame.cursor {
                let cursor = cell(row, column, column + 1);
                if focused {
                    window.paint_quad(fill(cursor, rgba(CURSOR_COLOR)));
                } else {
                    // A pane that does not get the keys shows a hollow cursor.
                    window.paint_quad(outline(cursor, rgba(CURSOR_COLOR), BorderStyle::Solid));
                }
            }
            // The line under the address that a click would choose, on
            // every row the address covers.
            for (row, from, to) in &frame.link {
                let cells = cell(*row, *from, *to);
                let line = Bounds::new(
                    point(cells.origin.x, cells.bottom() - rise),
                    size(cells.size.width, px(LINK_LINE)),
                );
                window.paint_quad(fill(line, rgb(LINK_UNDERLINE)));
            }
            for (row, runs) in frame.rows.into_iter().enumerate() {
                for run in runs {
                    if run.text.trim_matches(' ').is_empty() && !run.underline && !run.strikethrough
                    {
                        continue;
                    }
                    let mut font = text_style.font();
                    if run.bold {
                        font.weight = FontWeight::BOLD;
                    }
                    if run.italic {
                        font.style = FontStyle::Italic;
                    }
                    let line = px(1.);
                    let text_run = TextRun {
                        len: run.text.len(),
                        font,
                        color: rgb(run.foreground.to_hex()).into(),
                        background_color: None,
                        underline: run.underline.then_some(UnderlineStyle {
                            thickness: line,
                            color: None,
                            wavy: false,
                        }),
                        strikethrough: run.strikethrough.then_some(StrikethroughStyle {
                            thickness: line,
                            color: None,
                        }),
                    };
                    // One glyph per cell holds for runs of ASCII; any other
                    // character is a run of its own and sits at its column.
                    let one_cell_each = run.text.len() == run.width;
                    let shaped = window.text_system().shape_line(
                        SharedString::from(run.text),
                        font_size,
                        &[text_run],
                        one_cell_each.then_some(geometry.cell_width),
                    );
                    let origin = point(
                        bounds.origin.x + geometry.cell_width * run.column,
                        bounds.origin.y + geometry.line_height * row,
                    );
                    let _ = shaped.paint(
                        origin,
                        geometry.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            }
            // Over everything of the grid: what an input method composes.
            if preedit {
                let (row, column) = input_cell;
                ime::paint_preedit(cell(row, column, column + 1), window);
            }
        });

        // The pointer says that the address under it can be chosen.
        if link_shown {
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
        }

        // Mouse listeners are window-wide and live for one frame.
        window.on_mouse_event({
            let view = self.view.clone();
            let hitbox = hitbox.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                    return;
                }
                view.update(cx, |view, cx| {
                    view.pressed(event.button, event.position, event.modifiers, cx)
                });
            }
        });
        window.on_mouse_event({
            let view = self.view.clone();
            let hitbox = hitbox.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                // No hitbox test: a drag goes on outside the pane. Pointer
                // capture does not help, the hitbox is new in every frame.
                if phase != DispatchPhase::Bubble {
                    return;
                }
                view.update(cx, |view, cx| {
                    if view.reported_button.is_some() {
                        // A press that went to the program: its movement
                        // goes there as well, also outside the pane.
                        view.report_drag(event.position, event.pressed_button, event.modifiers, cx);
                    } else if event.pressed_button == Some(MouseButton::Left) {
                        view.mouse_drag(event.position, cx);
                    } else {
                        // The release happened where the window did not see it.
                        view.mouse_up(cx);
                        if event.pressed_button.is_none() && hitbox.is_hovered(window) {
                            view.report_hover(event.position, event.modifiers, cx);
                        }
                    }
                    // The line under an address follows the pointer, but
                    // only with Ctrl: without it, and with no line to take
                    // away, the pointer is not even looked for.
                    if event.modifiers.control || view.link_pointer.is_some() {
                        let over = event.pressed_button.is_none() && hitbox.is_hovered(window);
                        view.point_at_links(over.then_some(event.position), event.modifiers, cx);
                    }
                });
            }
        });
        window.on_mouse_event({
            let view = self.view.clone();
            move |event: &MouseUpEvent, phase, _window, cx| {
                // Anywhere in the window: a release that belongs to a press
                // in the pane is the pane's, wherever the pointer went.
                if phase == DispatchPhase::Bubble {
                    view.update(cx, |view, cx| {
                        view.released(event.button, event.position, event.modifiers, cx)
                    });
                }
            }
        });
        window.on_mouse_event({
            let view = self.view.clone();
            move |event: &ScrollEvent, phase, window, cx| {
                // Not `is_hovered`: that is false after any key press.
                if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                    view.update(cx, |view, cx| view.scroll(event, cx));
                }
            }
        });
    }
}
