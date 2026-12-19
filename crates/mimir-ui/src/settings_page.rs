//! The settings page: the keyboard shortcuts, and what this installation is
//! set to.
//!
//! A page takes the room of the panes instead of lying over the window as a
//! dialog (docs/SPEC.md, "Seiten statt Dialoge"). This one shows what it is
//! given and changes nothing: the settings file is edited by hand for now.
//! Its owner fills in a [`SettingsInfo`]. When the user wants back to the
//! panes the page says so with [`SettingsPageEvent::Closed`], and the owner
//! decides what follows.
//!
//! The page has no background of its own. A cleared window is black already,
//! and where Mimir draws in software every painted area costs time on each
//! key press. The page paints text and the hairlines between the groups of
//! shortcuts, nothing else.

use std::ops::Range;
use std::path::PathBuf;

use gpui::{
    actions, div, prelude::*, px, rgb, App, Context, Div, EventEmitter, FocusHandle, Focusable,
    HighlightStyle, KeyBinding, MouseButton, ScrollHandle, SharedString, StyledText, Window,
};
use rust_i18n::t;

use crate::shortcuts::{self, Scope, Shortcut};
use crate::startup::{Persistence, Rendering};
use crate::theme::{
    GAP, INDENT, LINE, MONO_FONT, PAD, PAD_SMALL, PROSE_FONT, PROSE_HEADING, PROSE_LINE,
    PROSE_SIZE, ROW_HEIGHT, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE, TEXT_SMALL,
};

actions!(
    settings_page,
    [
        /// Leaves the page for the panes.
        Close,
    ]
);

const KEY_CONTEXT: &str = "SettingsPage";
/// How wide the text of the page gets at most: 80 cells of the terminal's
/// type.
pub(crate) const COLUMN_WIDTH: f32 = INDENT * 40.;
/// The first column of a list: 26 cells, room for the longest keys and for
/// the longest name.
const FIRST_COLUMN: f32 = INDENT * 13.;
/// Above and below the text of a row, so that a row with one line of text
/// is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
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
    /// Held here and not by the element, so that the page is where the user
    /// left it when its owner shows it again.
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

    /// The head row: the name of the page, and at its right end the way
    /// back to the panes.
    fn head(cx: &mut Context<Self>) -> Div {
        let title = div()
            .font_family(PROSE_FONT)
            .text_size(px(PROSE_HEADING))
            .line_height(px(ROW_HEIGHT))
            .text_color(rgb(TEXT))
            .child(t!("settings.title").into_owned());
        // The id lets the button repaint when the pointer comes or goes.
        let back = div()
            .id("settings-back")
            .debug_selector(|| "settings-back".into())
            .h(px(ROW_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .cursor_pointer()
            .hover(|style| style.text_color(rgb(TEXT)))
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
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(PAD))
            .child(title)
            .child(back)
    }

    /// What the page says about this installation, as rows of a name and
    /// its value.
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
        vec![
            value_row(t!("settings.drawn").into_owned(), drawn, TEXT),
            value_row(t!("settings.rendering").into_owned(), rendering, TEXT),
            value_row(t!("settings.persistence").into_owned(), persistence, TEXT),
            value_row(t!("settings.file").into_owned(), file, file_colour)
                .debug_selector(|| "settings-file".into()),
        ]
    }
}

impl SettingsPage {
    /// The section that lists every place where Mimir keeps something:
    /// the path, and under it what is kept there. Nothing if no place is
    /// known.
    fn places(&self) -> Vec<Div> {
        if self.info.places.is_empty() {
            return Vec::new();
        }
        let mut children = vec![section_title(t!("settings.places").into_owned())];
        for (index, place) in self.info.places.iter().enumerate() {
            let what = t!(place_key(place.kind)).into_owned();
            children.push(
                div()
                    .min_h(px(ROW_HEIGHT))
                    .py(px(ROW_INSET))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_color(rgb(TEXT))
                            .child(place.path.display().to_string()),
                    )
                    .child(div().text_color(rgb(TEXT_MUTED)).child(what))
                    .debug_selector(move || format!("settings-place-{index}")),
            );
        }
        children.push(
            div()
                .py(px(ROW_INSET))
                .font_family(PROSE_FONT)
                .text_size(px(PROSE_SIZE))
                .line_height(px(PROSE_LINE))
                .child(t!("settings.places_note").into_owned())
                .debug_selector(|| "settings-places-note".into()),
        );
        children
    }
}

/// One row of a list: what stands in the first column, and beside it what
/// belongs to it. Text that does not fit takes another line; nothing is cut
/// short.
pub(crate) fn row(first: String, first_colour: u32, second: String, second_colour: u32) -> Div {
    div()
        .min_h(px(ROW_HEIGHT))
        .py(px(ROW_INSET))
        .flex()
        .items_start()
        .gap(px(PAD))
        .child(
            div()
                .w(px(FIRST_COLUMN))
                .flex_none()
                .text_color(rgb(first_colour))
                .child(first),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(rgb(second_colour))
                .child(second),
        )
}

/// A row with a name and its value. The value is what is read.
pub(crate) fn value_row(name: String, value: String, value_colour: u32) -> Div {
    row(name, TEXT_MUTED, value, value_colour)
}

/// A row with the keys of a shortcut and what they do. The keys are what is
/// read. The row carries its place in [`shortcuts::all`].
fn shortcut_row(index: usize, shortcut: &Shortcut) -> Div {
    let label = shortcut.label;
    row(
        shortcuts::display(shortcut.keys),
        TEXT,
        t!(label).into_owned(),
        TEXT_MUTED,
    )
    .debug_selector(move || format!("settings-shortcut-{index}"))
}

/// The name of a group of shortcuts.
fn scope_name(scope: Scope) -> String {
    match scope {
        Scope::Window => t!("settings.scope_window").into_owned(),
        Scope::Pane => t!("settings.scope_pane").into_owned(),
        Scope::Sidebar => t!("settings.scope_sidebar").into_owned(),
    }
}

/// The shortcuts in their groups, each under its name, with a hairline
/// between the groups.
fn shortcut_groups() -> Vec<Div> {
    let mut children = Vec::new();
    for scope in [Scope::Window, Scope::Pane, Scope::Sidebar] {
        let rows: Vec<Div> = shortcuts::all()
            .iter()
            .enumerate()
            .filter(|(_, shortcut)| shortcut.scope == scope)
            .map(|(index, shortcut)| shortcut_row(index, shortcut))
            .collect();
        if rows.is_empty() {
            continue;
        }
        if !children.is_empty() {
            children.push(hairline());
        }
        children.push(group_name(scope_name(scope)));
        children.extend(rows);
    }
    children
}

/// The name of a section. Sections are set apart by room, not by a line.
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

/// The name of a group inside a section: small, above its rows.
fn group_name(name: String) -> Div {
    div()
        .h(px(ROW_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .text_size(px(TEXT_SMALL))
        .child(name)
}

/// The line between two groups.
pub(crate) fn hairline() -> Div {
    div()
        // Room above and below, so that the line belongs to neither group.
        .my(px(PAD_SMALL))
        .h(px(GAP))
        .flex_none()
        .bg(rgb(LINE))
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

/// The sentence under the path of the settings file: how the file is
/// changed, and what can stand in it. The entries are literal, so they are
/// set in the terminal's typeface and as bright as text that is read.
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
        .mt(px(PAD))
        .font_family(PROSE_FONT)
        .text_size(px(PROSE_SIZE))
        .line_height(px(PROSE_LINE))
        .child(hint)
}

impl Focusable for SettingsPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let column = div()
            // The measure is that of the text; the padding comes on top.
            .max_w(px(COLUMN_WIDTH + 4. * PAD))
            .p(px(2. * PAD))
            .flex()
            .flex_col()
            .child(Self::head(cx))
            .child(section_title(t!("settings.shortcuts").into_owned()))
            .children(shortcut_groups())
            .child(section_title(t!("settings.installation").into_owned()))
            .children(self.installation())
            .child(file_hint())
            .children(self.places());
        // The page scrolls as one. It sets no background: see the module
        // documentation.
        div()
            .id("settings-page")
            .debug_selector(|| "settings-page".into())
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .font_family(MONO_FONT)
            .text_size(px(TEXT_SIZE))
            .line_height(px(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(column)
    }
}
