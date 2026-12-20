//! The settings page: the keyboard shortcuts, what this installation is set
//! to, and what Mimir keeps on this machine.
//!
//! A page takes the room of the panes instead of lying over the window as a
//! dialog (docs/SPEC.md, "Seiten statt Dialoge"). This one shows what it is
//! given and changes nothing: the settings file is edited by hand for now.
//! Its owner fills in a [`SettingsInfo`]. When the user wants back to the
//! panes the page says so with [`SettingsPageEvent::Closed`], and the owner
//! decides what follows.
//!
//! # The look
//!
//! The page is built like a pane, from the kit in [`crate::page`]: a band
//! with its name and the way back, and under it the terminal's grid.
//!
//! ```text
//! +----------------------------------------------------------------------+
//! | Settings                                         [Back to the panes]  |
//! +---------------------------------------------------+------------------+
//! | Keyboard shortcuts ------------------------------- | Settings file    |
//! | In the window                                      | how the file is  |
//! | [Ctrl] [Shift] [D]    Open a pane to the right     | changed, and its |
//! | [Ctrl] [Shift] [E]    Open a pane below            | two entries      |
//! | In a pane                                          |                  |
//! | [Ctrl] [Shift] [C]    Copy the selection           | What Mimir does  |
//! | This installation -------------------------------- | not do           |
//! | Setting               Value                        | what is in none  |
//! | Window is drawn       in software (processor)      | of the places    |
//! | Settings file         /home/someone/.config/...    |                  |
//! | What Mimir keeps on this machine ----------------- |                  |
//! | What                          Where                |                  |
//! | The arrangement of the        /home/someone/...    |                  |
//! | window: which pane is where   /layout.json         |                  |
//! | Desktop notices ---------------------------------- |                  |
//! | When                  An agent waits or is done... |                  |
//! | Never in them         The directory of an agent... |                  |
//! +---------------------------------------------------+------------------+
//!   main part, scrolls                                   rail, stays
//! ```
//!
//! - **The band stays.** Only the main part scrolls; the name of the page
//!   and the way back are there wherever the page is read.
//! - **A shortcut is the keys to press.** Every key stands in its own cap,
//!   and what the keys do starts at one edge in every row. "This
//!   installation" has its values at the same edge.
//! - **A path is never cut short.** It is set in the terminal's typeface
//!   and in the colour of text, and takes another line where its cell ends.
//! - **What leaves the window is said.** The section about desktop notices
//!   says when one is shown, what it holds, where it goes and what it
//!   never holds. It is the program's own account of it (docs/SPEC.md,
//!   "Transparent"), and the same in every installation, so it is written
//!   here and not handed in.
//! - **Sentences that explain are notes.** In a wide window they stand in
//!   the rail beside the content, where scrolling does not take them away;
//!   in a narrow one they are the last blocks of the main part. The list of
//!   what Mimir keeps is content and is always in the main part.
//!
//! The page has no background of its own. A cleared window is black already,
//! and where Mimir draws in software every painted area costs time on each
//! key press. The page fills its band and the caps of the keys, and paints
//! hairlines: the rule of each section and the edge of the rail.
//!
//! # The keyboard
//!
//! The page itself has the keyboard, and Escape leaves it. Its one control,
//! the way back, is for the pointer.

use std::ops::Range;
use std::path::PathBuf;

use gpui::{
    actions, div, prelude::*, px, rgb, App, Context, Div, EventEmitter, FocusHandle, Focusable,
    HighlightStyle, KeyBinding, MouseButton, ScrollHandle, SharedString, Stateful, StyledText,
    Window,
};
use rust_i18n::t;

use crate::page::{self, Tone};
use crate::shortcuts::{self, Scope, Shortcut};
use crate::startup::{Persistence, Rendering};
use crate::theme::{
    INDENT, MONO_FONT, PAD, PAD_SMALL, PROSE_FONT, PROSE_LINE, PROSE_SIZE, ROW_HEIGHT,
    SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE,
};

actions!(
    settings_page,
    [
        /// Leaves the page for the panes.
        Close,
    ]
);

const KEY_CONTEXT: &str = "SettingsPage";
/// How wide the text of a page gets at most where the page is one column:
/// 80 cells of the terminal's type. This page has the measures of the kit;
/// the page "AI" is set on this one.
pub(crate) const COLUMN_WIDTH: f32 = INDENT * 40.;
/// The first column of the shortcuts and of "This installation": 24 cells,
/// so that both tables start their second column at one edge.
///
/// It holds the widest shortcut in its caps. A character of the terminal's
/// type is about 8.4 pixels wide, a cap adds 12 for its padding and its
/// frame, and caps stand 4 apart: "Umschalt" and "Bild auf" come to 163
/// pixels in German, "Shift" and "Page Down" to 146 in English. It also
/// holds the longest name of a setting, 23 characters in German or 194
/// pixels.
const FIRST_COLUMN: f32 = INDENT * 12.;
/// Between two columns: two cells, so that the second column starts on the
/// terminal's grid as well.
const COLUMN_GAP: f32 = INDENT;
/// The most the column of the paths gets wide: 44 cells, which is a path in
/// the home of a user on one line. In a narrower table the paths get half.
const WHERE_COLUMN: f32 = INDENT * 22.;
/// How wide the notes get where they follow the content: about 80
/// characters of prose in a line.
const NOTES_WIDTH: f32 = INDENT * 33.;
/// Above and below the text of a row, so that a row with one line of text
/// is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
/// Above and below the text of a place. What is kept there is a sentence of
/// several lines, and the room tells where the next one starts.
const PLACE_INSET: f32 = ROW_INSET + PAD_SMALL;
/// The two entries of the settings file as they are written there. This is
/// the syntax of the file, the same in every language.
const RENDERING_ENTRY: &str = r#""rendering": "auto" | "software" | "gpu""#;
const PERSISTENCE_ENTRY: &str = r#""persistence": "tmux" | "none""#;

/// Registers the key binding of the page. It only applies while the page
/// has the keyboard, so Escape in a pane stays input for its program.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Close, Some(KEY_CONTEXT))]);
}

/// What the page shows about this installation; the owner fills it in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingsInfo {
    /// The settings file, if its place is known.
    pub file: Option<PathBuf>,
    /// Who was asked to draw the window, by the settings file or by the
    /// start switch.
    pub rendering: Rendering,
    /// Whether the window is drawn by the processor right now.
    pub software: bool,
    /// What keeps the programs of the panes alive when Mimir is closed.
    pub persistence: Persistence,
    /// Every place on this machine where Mimir keeps something: files,
    /// directories and sockets. The page lists them so that nobody has to
    /// search the disk to know what Mimir stores.
    pub places: Vec<Place>,
}

/// A place where Mimir keeps something, and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub kind: PlaceKind,
    pub path: PathBuf,
}

/// What is kept at a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    /// The arrangement of the window.
    Layout,
    /// The SSH profiles, one entry each.
    Profiles,
    /// The socket of Mimir's own tmux server.
    TmuxSocket,
    /// The sockets of shared SSH connections.
    SshSockets,
    /// The socket AI clients connect to.
    ControlSocket,
    /// The log of what AI clients did.
    AuditLog,
    /// The sessions on SSH hosts that the next start opens again, one
    /// entry each.
    HostSessions,
    /// The names the user gave panes, one entry for each session that has
    /// one.
    PaneNames,
    /// The SSH profiles of the Go version of Mimir: read when the user
    /// asks for the import, never written.
    OldProfiles,
    /// The vault: the secrets of profiles, each sealed in a file.
    Vault,
}

/// The key of the text that says what is kept at a place.
pub fn place_key(kind: PlaceKind) -> &'static str {
    match kind {
        PlaceKind::Layout => "settings.place_layout",
        PlaceKind::Profiles => "settings.place_profiles",
        PlaceKind::TmuxSocket => "settings.place_tmux",
        PlaceKind::SshSockets => "settings.place_ssh",
        PlaceKind::ControlSocket => "settings.place_control",
        PlaceKind::AuditLog => "settings.place_audit",
        PlaceKind::HostSessions => "settings.place_host_sessions",
        PlaceKind::PaneNames => "settings.place_pane_names",
        PlaceKind::OldProfiles => "settings.place_old_profiles",
        PlaceKind::Vault => "settings.place_vault",
    }
}

/// What the page asks of its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPageEvent {
    /// The user wants back to the panes.
    Closed,
}

pub struct SettingsPage {
    info: SettingsInfo,
    /// Where the main part is scrolled to. Held here and not by the
    /// element, so that the page is where the user left it when its owner
    /// shows it again.
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<SettingsPageEvent> for SettingsPage {}

impl SettingsPage {
    pub fn new(info: SettingsInfo, cx: &mut Context<Self>) -> Self {
        Self {
            info,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn info(&self) -> &SettingsInfo {
        &self.info
    }

    /// Replaces what the page says about this installation.
    pub fn set_info(&mut self, info: SettingsInfo, cx: &mut Context<Self>) {
        if self.info != info {
            self.info = info;
            cx.notify();
        }
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(SettingsPageEvent::Closed);
    }

    /// The way back to the panes, the last thing in the band.
    fn back(cx: &mut Context<Self>) -> Stateful<Div> {
        // The id lets the button repaint when the pointer comes or goes.
        let back = div()
            .id("settings-back")
            .debug_selector(|| "settings-back".into())
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, window, cx| {
                    // Where the keyboard goes from here is up to the owner;
                    // it does not stop at the page on the way.
                    window.prevent_default();
                    cx.emit(SettingsPageEvent::Closed);
                }),
            )
            .child(t!("settings.back").into_owned());
        // The keyboard is on the page and never on the button: Escape is
        // its key. So its frame is always the quiet one.
        page::button_look(back, Tone::Plain, false)
    }

    /// The table of what the page says about this installation: the names
    /// of its columns, then a row for each setting.
    fn installation(&self) -> Vec<Div> {
        let drawn = if self.info.software {
            t!("settings.drawn_software").into_owned()
        } else {
            t!("settings.drawn_gpu").into_owned()
        };
        let rendering = match self.info.rendering {
            Rendering::Auto => t!("settings.rendering_auto").into_owned(),
            Rendering::Software => t!("settings.rendering_software").into_owned(),
            Rendering::Gpu => t!("settings.rendering_gpu").into_owned(),
        };
        let persistence = match self.info.persistence {
            Persistence::Tmux => t!("settings.persistence_tmux").into_owned(),
            Persistence::None => t!("settings.persistence_none").into_owned(),
        };
        // A file that is not there steps back, the way an empty list does.
        let (file, file_colour) = match &self.info.file {
            Some(path) => (path.display().to_string(), TEXT),
            None => (t!("settings.file_missing").into_owned(), TEXT_FAINT),
        };
        let setting = page::column_head(t!("settings.column_setting").into_owned());
        let value = page::column_head(t!("settings.column_value").into_owned());
        let names = names_row()
            .child(page::cell(FIRST_COLUMN).child(setting))
            .child(value);
        vec![
            names,
            value_row(t!("settings.drawn").into_owned(), drawn, TEXT),
            value_row(t!("settings.rendering").into_owned(), rendering, TEXT),
            value_row(t!("settings.persistence").into_owned(), persistence, TEXT),
            value_row(t!("settings.file").into_owned(), file, file_colour)
                .debug_selector(|| "settings-file".into()),
        ]
    }

    /// The section that lists every place where Mimir keeps something: what
    /// is kept, and where. Nothing if no place is known.
    fn places(&self) -> Vec<Div> {
        if self.info.places.is_empty() {
            return Vec::new();
        }
        let title = page::section(t!("settings.places").into_owned());
        let what_name = page::column_head(t!("settings.column_what").into_owned());
        let where_name = page::column_head(t!("settings.column_where").into_owned());
        let names = names_row()
            .child(what_cell().child(what_name))
            .child(where_cell().child(where_name));
        let mut children = vec![title, names];
        for (index, place) in self.info.places.iter().enumerate() {
            let what = t!(place_key(place.kind)).into_owned();
            let path = place.path.display().to_string();
            children.push(
                div()
                    .debug_selector(move || format!("settings-place-{index}"))
                    .py(px(PLACE_INSET))
                    .flex()
                    .items_start()
                    .gap(px(COLUMN_GAP))
                    .child(what_cell().child(what))
                    .child(where_cell().text_color(rgb(TEXT)).child(path)),
            );
        }
        children
    }

    /// The section about desktop notices: when one is shown, what it says,
    /// where it goes and what is never in it. Read only: it describes what
    /// [`crate::desktop_notice`] does.
    fn desktop_notices() -> Vec<Div> {
        let row = |name: &str, value: &str, selector: &'static str| {
            value_row(t!(name).into_owned(), t!(value).into_owned(), TEXT)
                .debug_selector(move || selector.into())
        };
        vec![
            page::section(t!("settings.notices").into_owned())
                .debug_selector(|| "settings-notices".into()),
            row(
                "settings.notices_when",
                "settings.notices_when_value",
                "settings-notices-when",
            ),
            row(
                "settings.notices_what",
                "settings.notices_what_value",
                "settings-notices-what",
            ),
            row(
                "settings.notices_where",
                "settings.notices_where_value",
                "settings-notices-where",
            ),
            row(
                "settings.notices_never",
                "settings.notices_never_value",
                "settings-notices-never",
            ),
        ]
    }

    /// The notes: the sentences that explain. How the settings file is
    /// changed, and, where places are listed, what is in none of them.
    fn notes(&self) -> Div {
        let file = titled_note(t!("settings.file").into_owned(), file_hint())
            .debug_selector(|| "settings-file-note".into());
        let places = (!self.info.places.is_empty()).then(|| {
            let title = t!("settings.places_note_title").into_owned();
            let text = page::note(t!("settings.places_note").into_owned());
            titled_note(title, text).debug_selector(|| "settings-places-note".into())
        });
        div()
            .debug_selector(|| "settings-notes".into())
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2. * PAD))
            .child(file)
            .children(places)
    }

    /// The rail of a wide window, with the notes in it.
    fn rail(&self) -> Div {
        page::rail()
            .debug_selector(|| "settings-rail".into())
            // The first note starts on the line of the first section's name.
            .child(self.notes().mt(px(PAD + ROW_INSET)))
    }
}

/// The row above a table or a group, for the names that are read once.
fn names_row() -> Div {
    div()
        .h(px(ROW_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(COLUMN_GAP))
}

/// A row with a name and its value. The value is what is read; where it
/// does not fit it takes another line, and it is never cut short.
fn value_row(name: String, value: String, value_colour: u32) -> Div {
    div()
        .min_h(px(ROW_HEIGHT))
        .py(px(ROW_INSET))
        .flex()
        .items_start()
        .gap(px(COLUMN_GAP))
        .child(page::cell(FIRST_COLUMN).child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(rgb(value_colour))
                .child(value),
        )
}

/// The cell that says what is kept at a place. It takes the room the
/// column of the paths leaves.
fn what_cell() -> Div {
    div().flex_1().min_w_0()
}

/// The cell of the path of a place: half of the table, up to
/// [`WHERE_COLUMN`]. It is as wide in every row, whatever stands in it, so
/// the paths start at one edge.
fn where_cell() -> Div {
    div().flex_1().min_w_0().max_w(px(WHERE_COLUMN))
}

/// A row with a shortcut as the keys to press, and what they do. The row
/// and its keys carry their place in [`shortcuts::all`].
fn shortcut_row(index: usize, shortcut: &Shortcut) -> Div {
    let label = shortcut.label;
    // The caps stand in the middle of the first line of the row, whatever
    // their height.
    let keys = page::cell(FIRST_COLUMN)
        .debug_selector(move || format!("settings-keys-{index}"))
        .min_h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .child(page::keys(&shortcuts::display(shortcut.keys)));
    div()
        .debug_selector(move || format!("settings-shortcut-{index}"))
        .flex()
        .items_start()
        .gap(px(COLUMN_GAP))
        .child(keys)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .py(px(ROW_INSET))
                .child(t!(label).into_owned()),
        )
}

/// The name of a group of shortcuts.
fn scope_name(scope: Scope) -> String {
    match scope {
        Scope::Window => t!("settings.scope_window").into_owned(),
        Scope::Pane => t!("settings.scope_pane").into_owned(),
        Scope::Sidebar => t!("settings.scope_sidebar").into_owned(),
        Scope::AgentPanel => t!("settings.scope_agent_panel").into_owned(),
    }
}

/// The shortcuts in their groups, each under its name.
fn shortcut_groups() -> Vec<Div> {
    let mut children = Vec::new();
    for scope in Scope::ALL {
        let rows: Vec<Div> = shortcuts::all()
            .iter()
            .enumerate()
            .filter(|(_, shortcut)| shortcut.scope == scope)
            .map(|(index, shortcut)| shortcut_row(index, shortcut))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let name = names_row().child(page::column_head(scope_name(scope)));
        // The first group stands under the rule of the section. The others
        // are set apart from the group above them by room.
        let name = if children.is_empty() {
            name
        } else {
            name.mt(px(PAD))
        };
        children.push(name);
        children.extend(rows);
    }
    children
}

/// The name of a section on a page that is one column, such as the page
/// "AI". Sections are set apart by room there, not by a line. This page
/// starts its sections with [`page::section`].
pub(crate) fn section_title(title: String) -> Div {
    div()
        .mt(px(2. * PAD))
        .h(px(ROW_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .font_family(PROSE_FONT)
        .text_size(px(PROSE_SIZE))
        .line_height(px(PROSE_LINE))
        .text_color(rgb(TEXT))
        .child(title)
}

/// A note with its name above it.
fn titled_note(title: String, text: Div) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(PAD_SMALL))
        .child(page::note_title(title))
        .child(text)
}

/// Where the given pieces stand in a text, in the order of the text. A
/// piece the text does not hold is left out.
fn ranges_of(text: &str, pieces: &[&str]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = pieces
        .iter()
        .filter_map(|&piece| {
            let start = text.find(piece)?;
            Some(start..start + piece.len())
        })
        .collect();
    ranges.sort_by_key(|range| range.start);
    ranges
}

/// The sentence about the settings file: how the file is changed, and what
/// can stand in it. It is set like [`page::note`]; its entries are literal,
/// so they are set in the terminal's typeface and as bright as text that is
/// read.
fn file_hint() -> Div {
    let rendering = RENDERING_ENTRY.to_owned();
    let persistence = PERSISTENCE_ENTRY.to_owned();
    let hint = t!(
        "settings.file_hint",
        rendering = rendering,
        persistence = persistence
    )
    .into_owned();
    let entries = ranges_of(&hint, &[RENDERING_ENTRY, PERSISTENCE_ENTRY]);
    let read = HighlightStyle {
        color: Some(rgb(TEXT).into()),
        ..HighlightStyle::default()
    };
    let literal = SharedString::from(MONO_FONT);
    // The highlights cut the text into runs at the entries; only a run that
    // lies inside an override gets the other typeface.
    let hint = StyledText::new(SharedString::from(hint))
        .with_highlights(entries.iter().cloned().map(|range| (range, read)))
        .with_font_family_overrides(entries.into_iter().map(|range| (range, literal.clone())));
    div()
        .flex_none()
        .font_family(PROSE_FONT)
        .text_size(px(PROSE_SIZE))
        .line_height(px(PROSE_LINE))
        .text_color(rgb(TEXT_MUTED))
        .child(hint)
}

impl Focusable for SettingsPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = page::is_wide(window);
        let band = page::band()
            .debug_selector(|| "settings-band".into())
            .child(page::band_title(t!("settings.title").into_owned()))
            .child(Self::back(cx));
        // The content, from the first row on: the rule of the first section
        // is the first thing under the band.
        let mut column = div()
            .max_w(page::main_width())
            .px(px(2. * PAD))
            .pb(px(2. * PAD))
            .flex()
            .flex_col()
            .child(page::section(t!("settings.shortcuts").into_owned()))
            .children(shortcut_groups())
            .child(page::section(t!("settings.installation").into_owned()))
            .children(self.installation())
            .children(self.places())
            .children(Self::desktop_notices());
        if !wide {
            // No room for the rail: the notes are the last blocks of the
            // main part, behind a rule.
            column = column
                .child(page::rule().mt(px(2. * PAD)))
                .child(self.notes().mt(px(PAD)).max_w(px(NOTES_WIDTH)));
        }
        // Only this part scrolls. It sets no background: see the module
        // documentation.
        let main = div()
            .id("settings-main")
            .debug_selector(|| "settings-main".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(column);
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(main)
            .children(wide.then(|| self.rail()));
        // The page has the keyboard as a whole, so a click anywhere on it
        // brings Escape to it.
        div()
            .id("settings-page")
            .debug_selector(|| "settings-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .font_family(MONO_FONT)
            .text_size(px(TEXT_SIZE))
            .line_height(px(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(band)
            .child(body)
    }
}
