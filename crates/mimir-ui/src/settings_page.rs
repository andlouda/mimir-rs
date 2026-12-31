//! The settings page: the keyboard shortcuts, what this installation is set
//! to, and what Mimir keeps on this machine.
//!
//! A page takes the room of the panes instead of lying over the window as a
//! dialog (docs/SPEC.md, "Seiten statt Dialoge"). This one shows what it is
//! given, and sets one thing: the text size (docs/SPEC.md, "Schriftgröße").
//! Everything else in the settings file is edited by hand for now. Its
//! owner fills in a [`SettingsInfo`] and says which text size is shown
//! and where it is kept ([`SettingsPage::set_text_size`]). When the user
//! wants back to the panes the page says so with
//! [`SettingsPageEvent::Closed`], and when they choose a text size with
//! [`SettingsPageEvent::TextSizeChosen`]; the owner decides what follows.
//!
//! # The look
//!
//! The page is built like a pane and from the parts every page shares: the
//! band of [`crate::page`] with its name and the way back, and under it a
//! ruled sheet of sections from [`crate::page_parts`].
//!
//! ```text
//! +----------------------------------------------------------------------+
//! | Settings      Text size [12] [14] [16] [18] [20]  [Back to the panes]  |
//! +----------------------------------+------------------+----------------+
//! | ================================ | | ▮ Preset       | Text size      |
//! | Preset                 ▮ chosen  |   ▮ What panes   | what a choice  |
//! | Production: everything asks      |     run in       | changes, where |
//! |                                  |     Keyboard     | it is kept     |
//! | What holds now                   |     shortcuts    |                |
//! | -------------------------------- |     This         | Where the      |
//! |   AI access       ▮ on, 1 client |     installation | settings are   |
//! | -------------------------------- |   ▲ What this    |                |
//! |   Developer mode  ▯ off          |     run was      | What Mimir     |
//! | -------------------------------- |     started with | does not do    |
//! +----------------------------------+------------------+----------------+
//!   main part, scrolls                 sections           rail, stays
//! ```
//!
//! What of this stands beside the main part follows from the width of the
//! page ([`crate::page_layout`]): on a narrower one the notes follow the
//! content, and a bar under the band names the section in the place of the
//! list.
//!
//! - **The band stays.** Only the main part scrolls; the name of the page
//!   and the way back are there wherever the page is read.
//! - **The text size is what the page does.** Its five steps stand in the
//!   band, where a page has what can be done with it, one button each. The
//!   chosen step is filled and has a bar under its number: it is told by
//!   that shape, not by the shade alone.
//! - **A section starts under a bright rule** with its name, and where the
//!   page holds the fact, with how it stands: in its head and in the list
//!   of the sections, which shows the states of the whole page at once.
//!   Under the head stands what the section is for, in one sentence.
//! - **A table is a ledger.** The names of its columns or of its group
//!   stand on a hairline, and every row ends with one, so that a name and
//!   its value stay one row where the value takes lines or stands under
//!   its name.
//! - **A shortcut is the keys to press.** Every key stands in its own cap,
//!   and what the keys do starts at one edge in every row. "This
//!   installation" has its values at the same edge.
//! - **A path is never cut short.** It is set in the terminal's typeface
//!   and in the colour of text, and takes another line where its cell ends.
//! - **What was installed is compared.** Where the owner says where the
//!   manifest of the installation is, the page has every installed file and
//!   the running program compared with it, away from the interface, each
//!   time it is opened. Until that is done it says so.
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
//! lines one pixel high: the rule of each section, the hairlines of its
//! tables and the edge of the rail.
//!
//! # Where the code is
//!
//! This file holds what the page is given and keeps, its keys and its
//! frame. The band is in `band.rs`, the sections in `sections.rs`
//! (presets, runtime, shortcuts, closed messages and limits in files of
//! their own), the notes in `notes.rs`.
//!
//! # The keyboard
//!
//! The page itself has the keyboard, and Escape leaves it. Tab takes the
//! keyboard to the text size and back to the page; there the arrow keys
//! choose the next smaller or larger step, and the frame of the chosen
//! step is in the colour of text. The way back is for the pointer.
//! Ctrl+Page Down and Ctrl+Page Up go to the next section and the one
//! before, F1 shows every explanation whole ([`crate::page_layout`]).

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
    actions, div, prelude::*, rgb, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    HighlightStyle, KeyBinding, MouseButton, ScrollHandle, SharedString, Stateful, StyledText,
    Task, Window,
};
use mimir_core::installed::{
    self, FileState, Installed, ManifestProblem, RunningProgram, WhereToLook,
};
use rust_i18n::t;

use crate::ai_page::{utc_day, utc_time};
use crate::page::{self, Tone};
use crate::page_layout::{
    self, LaidOut, PageLayout, WidthStep, CONTENT_WIDTH, LINE_GAP, READING_WIDTH,
};
use crate::page_parts::{self, Status, FIRST_SECTION_GAP};
use crate::shortcuts::{self, Scope, Shortcut};
use crate::startup::{Persistence, Rendering};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    m, TextSize, CONTROL_GAP, INDENT, MONO_FONT, PAD, PAD_SMALL, PROSE_FONT, PROSE_LINE,
    PROSE_SIZE, ROW_HEIGHT, SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE,
};

mod band;
mod closed;
mod limits;
mod notes;
mod presets;
mod runtime;
mod sections;
mod shortcut_rows;
mod window_bar;

pub use presets::PresetRequest;
pub use window_bar::Shown as WindowBarShown;

actions!(
    settings_page,
    [
        /// Leaves the page for the panes.
        Close,
        /// Takes the keyboard from the page to the text size, or back.
        FocusNext,
        /// Presses the button the keyboard is on.
        Press,
        /// The same the other way round; with one control it is the same.
        FocusPrevious,
        /// Chooses the next smaller text size.
        Smaller,
        /// Chooses the next larger text size.
        Larger,
        /// Compares what holds with the preset before.
        PreviousPreset,
        /// Compares what holds with the next preset.
        NextPreset,
        /// Applies the preset that is compared: what gets stricter. What it
        /// opens asks in a bar of its own, which takes no key.
        ApplyPreset,
    ]
);

const KEY_CONTEXT: &str = "SettingsPage";
/// The context of the buttons of the text size while they have the
/// keyboard: only there do the arrow keys choose a size.
const SIZE_CONTEXT: &str = "SettingsTextSize";
/// The key context of the button that copies the profiles.
const COPY_CONTEXT: &str = "SettingsCopyProfiles";
/// The key context of the presets to compare with: only there do the arrow
/// keys go from one to the next.
const PRESETS_CONTEXT: &str = "SettingsPresets";
/// How high the bar under the chosen text size is, and how far it stands
/// from the lower edge of its button.
const CHOSEN_BAR: f32 = 2.;
/// The first column of the shortcuts and of "This installation": 24 cells,
/// so that both tables start their second column at one edge.
///
/// It holds the widest shortcut in its caps. A character of the terminal's
/// type is about 8.4 pixels wide, a cap adds 12 for its padding and its
/// frame, and caps stand 4 apart: "Umschalt" and "Bild auf" come to 163
/// pixels in German, "Shift" and "Page Down" to 146 in English. It also
/// holds the longest name of a setting, 23 characters in German or 194
/// pixels.
const FIRST_COLUMN: f32 = page_parts::LABEL_COLUMN;
/// How much room what a shortcut does has beside its keys at least.
const SHORTCUT_WORDS_MIN: f32 = INDENT * 9.;
/// Between two columns: two cells, so that the second column starts on the
/// terminal's grid as well.
const COLUMN_GAP: f32 = page_parts::COLUMN_GAP;
/// How wide the column of the paths is: 34 cells. What is kept there has
/// the larger part of the row, because it is a sentence.
const WHERE_COLUMN: f32 = INDENT * 17.;
/// Above and below the text of a row, so that a row with one line of text
/// is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
/// The most a page with this text gets wide, its edges included.
const MEASURE: f32 = CONTENT_WIDTH + 4. * PAD;
/// The name of the button that shows the descriptions of the places whole.
const PLACES_MORE: &str = "settings-places-more";
/// The two entries of the settings file as they are written there. This is
/// the syntax of the file, the same in every language.
const RENDERING_ENTRY: &str = r#""rendering": "auto" | "software" | "gpu""#;
const PERSISTENCE_ENTRY: &str = r#""persistence": "tmux" | "none""#;

/// Registers the key binding of the page. It only applies while the page
/// has the keyboard, so Escape in a pane stays input for its program.
pub fn init(cx: &mut App) {
    text_field::init(cx);
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Press, Some(COPY_CONTEXT)),
        KeyBinding::new("space", Press, Some(COPY_CONTEXT)),
        KeyBinding::new("left", Smaller, Some(SIZE_CONTEXT)),
        KeyBinding::new("right", Larger, Some(SIZE_CONTEXT)),
        KeyBinding::new("left", PreviousPreset, Some(PRESETS_CONTEXT)),
        KeyBinding::new("up", PreviousPreset, Some(PRESETS_CONTEXT)),
        KeyBinding::new("right", NextPreset, Some(PRESETS_CONTEXT)),
        KeyBinding::new("down", NextPreset, Some(PRESETS_CONTEXT)),
        KeyBinding::new("enter", ApplyPreset, Some(PRESETS_CONTEXT)),
    ]);
    cx.bind_keys(page_layout::keys(KEY_CONTEXT));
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
    /// The name of the instance this run is; `None` for the user's own
    /// Mimir ([`mimir_core::instance`]).
    pub instance: Option<String>,
    /// Where the entries of the user's own Mimir are, in an instance with a
    /// name: the page then offers to copy the SSH profiles from there.
    pub production: Option<PathBuf>,
    /// Where the installation of this user is written down, and what of
    /// this program to compare it with. The page looks there itself.
    pub installation: Option<WhereToLook>,
    /// The programs Mimir starts outside every box, its own among them, that
    /// lie where the user can put another one (`mimir_core::helpers`).
    pub replaceable: Vec<PathBuf>,
    /// Those of them that a program in a box can replace too
    /// (`mimir_core::who_writes::link_the_user_can_move`).
    pub loose: Vec<PathBuf>,
    /// What this run was started with: the program and its owner, the
    /// arguments, the variables that decide what is loaded and where
    /// things are kept, and the features of the build
    /// (`docs/SPEC.md`, "Womit dieser Lauf gestartet wurde").
    pub started_with: crate::started_with::StartedWith,
}

/// What Mimir holds in the system's keyring, as the core said it
/// (`docs/SPEC.md`, "Der System-Schlüsselbund als zweite Quelle"). The
/// keyring is no file and no socket of Mimir's, so it is no [`Place`]; the
/// page lists it with the places all the same: it is somewhere Mimir keeps
/// things.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyringHeld {
    /// This run has no way to a keyring.
    Absent,
    /// No keyring answers right now.
    Unreachable,
    /// Somebody answers whom Mimir does not use: one line that says who and
    /// why (`crate::keyring_words::owner_text`).
    Refused(String),
    /// A keyring answers.
    Entries {
        /// Which program it is, in one line, if that is known.
        by: Option<String>,
        /// The entries under Mimir's mark, each as one line that says what
        /// it is. Never a value.
        entries: Vec<String>,
    },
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
    /// The geometry of the window on this device (`geometry.json`), or the
    /// `layout.json` of before in a run whose takeover failed.
    Layout,
    /// The SSH profiles, one entry each.
    Profiles,
    /// The socket of Mimir's own tmux server.
    TmuxSocket,
    /// The sockets of shared SSH connections.
    SshSockets,
    /// The socket AI clients connect to.
    ControlSocket,
    /// The socket the hooks of agents in the panes send to.
    HookSocket,
    /// The socket `ssh` asks through Mimir as its password helper.
    AskpassSocket,
    /// The log of what AI clients did.
    AuditLog,
    /// The sessions on SSH hosts that the next start opens again, one
    /// entry each.
    HostSessions,
    /// The names the user gave panes, one entry for each session that has
    /// one.
    PaneNames,
    /// The folders of the sidebar, one entry each.
    Folders,
    /// Which session's pane is in which folder, one entry each.
    PaneFolders,
    /// The highest number this device has given a pane, so that the next
    /// run gives none twice: one entry.
    PaneNumbers,
    /// The SSH profiles of the Go version of Mimir: read when the user
    /// asks for the import, never written.
    OldProfiles,
    /// The known hosts of the Go version of Mimir: read when the user asks
    /// for the import, never written.
    OldKnownHosts,
    /// Mimir's own file of known hosts: what the user took over from the
    /// old Mimir. `ssh` reads it beside the user's files and never writes
    /// it.
    KnownHosts,
    /// Mimir's SSH keys: one entry each with name, kind, public line and
    /// fingerprint; never anything secret (`docs/SPEC.md`, "SSH-Schlüssel").
    SshKeys,
    /// The short-lived files of a login with one of Mimir's SSH keys: the
    /// handle of a hardware key, a public key, the socket of Mimir's agent;
    /// there only while a login runs.
    SshKeyLogins,
    /// What `ci/install-local.sh` keeps about the installation: the manifest
    /// and the version before. Mimir only reads the manifest.
    Installation,
    /// The vault: the secrets of profiles, each sealed in a file.
    Vault,
    /// Mimir's own settings file for Claude Code, with the hooks the user
    /// set up on the page "Hooks", and its backup.
    ClaudeSettings,
    /// The record of what the agents did ("Aufzeichnung der Agenten"):
    /// sealed with the vault where there is one, unencrypted without one;
    /// for the user alone, on this device only.
    Record,
    /// The list of open sessions, one entry each.
    OpenSessions,
    /// The settings, one entry each.
    Settings,
    /// A file of before that Mimir took over into entries and no longer
    /// reads: listed while it is there.
    TakenOver,
    /// The file with the id of this device, beside the entries.
    Device,
    /// The marker that a vault existed here, beside the entries (a second
    /// one lies beside the record, in its place): no secret, the second
    /// witness of `mimir_core::vault_marker`.
    VaultMarker,
    /// The note that a vault ended here, beside the entries (a second one
    /// lies beside the record, in its place): no secret.
    VaultEnded,
    /// The note that the seals over rights entries were made for the vault of
    /// this device; a second one lies beside the record.
    SealsMade,
    /// The approval rules of AI access, one entry each.
    ApprovalRules,
    /// The user's own dangerous patterns of the checking hook, one entry
    /// each.
    DangerPatterns,
    /// Whether the developer mode of AI access is on, as one entry.
    DeveloperMode,
    /// The switches "simple commands without a question" of panes, one
    /// entry for each session that has it on.
    PaneSwitches,
    /// The highest levels of panes, one entry for each session whose pane
    /// has one of its own.
    PaneLevels,
    /// The sets of approvals the user made, one entry each.
    ApprovalSets,
    /// The settings presets the user saved, one entry each.
    OwnPresets,
    /// Which settings preset was chosen last, as one entry.
    ActivePreset,
    /// Which levels the switch "AI may work" has to take on this machine
    /// again, as one entry: there only while something is owed.
    OpenSwitchOwed,
    /// Which sets of approvals the user chose for panes, one entry for each
    /// session.
    PaneSets,
    /// The user's bar lists of the checking hook, one entry each.
    BarLists,
    /// That the checking hook of this machine decides nothing but a bar
    /// list, as one entry.
    LocalHookMode,
    /// The clients of the control interface the user made, one entry each,
    /// with a digest of the key and never the key.
    AiClients,
    /// The files with the keys of those clients, one each, for the agents to
    /// read.
    AiClientKeys,
    /// What the user restricted in sessions while the vault could not keep
    /// it, and since one ended, as one entry.
    LimitsBeside,
    /// Which rights entries wait for a confirmation since a vault ended.
    AwaitsConfirmation,
    /// Which rights entries the user wrote or confirmed, without a vault.
    KnownEntries,
    /// The marker of what was taken over once without a vault, with the
    /// list of it.
    RightsTakenOver,
    /// What the user took away from AI access and what is not carried out
    /// yet, one entry each.
    /// The marks of the runs whose end was not clean yet, one file each.
    RunMarks,
    /// The reports of Mimir's own errors, one file for each run that had one.
    CrashReports,
    /// The level of the record of the agents for this machine, as one
    /// entry.
    RecordLevel,
    /// The log of the hooks of Claude Code: which event for which pane.
    HookLog,
    /// The log of the logins with Mimir as the password helper of `ssh`.
    LoginLog,
    /// The core's own log: the vault, the seals, the record of the agents.
    CoreLog,
    /// How many lines of it could not be written, while there are any.
    CoreUnwritten,
    /// The sockets the hooks on SSH hosts send to, forwarded over the
    /// connection: one per connected profile whose hooks are set up.
    HostHookSockets,
    /// A file of before (`layout.json`, `settings.json`) that was not taken
    /// over, because it is damaged or of another version, and that this
    /// run does not use: left as it is, listed while it is there.
    NotTakenOver,
    /// The empty file whose lock says which of two Mimir keeps the window
    /// (`mimir_core::run_lock`).
    RunLock,
    /// Where each SSH profile led the last time a pane was opened on it,
    /// for the question about a way no seal vouches for
    /// (`mimir_core::last_ways`).
    LastWays,
    /// Which pane ran isolated, in which session, on which machine, since
    /// when and until when: one entry for each time, and nothing out of
    /// the pane (`mimir_core::isolated_panes`).
    IsolatedPanes,
    /// How Mimir's hooks last stood on each SSH host, one entry for each
    /// profile: a digest for each agent, nothing of the file itself
    /// (`mimir_core`, `ssh/standing.rs`).
    HostHooksSeen,
    /// What the limits of the record left out, as numbers: a file beside the
    /// directory of the record (`mimir_core::record::kept_notes`).
    RecordLimits,
}

/// What of the disk a place stands for. The settings page shows the path;
/// a test of the list asks every file and socket Mimir made which place
/// holds it ([`Place::holds`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// One file or socket, and the files Mimir puts beside it while it
    /// writes it or keeps its backup there: the same name with a dot and
    /// more behind it.
    File,
    /// A directory and the files directly in it; not what is in a
    /// directory inside it.
    Inside,
    /// A directory and everything below it.
    Below,
    /// The files of one directory whose names fit the last part of the
    /// path, in which one `*` stands for any text.
    Pattern,
}

impl PlaceKind {
    /// Every kind of place, in the order of the enum.
    pub const ALL: [PlaceKind; 61] = [
        PlaceKind::Layout,
        PlaceKind::Profiles,
        PlaceKind::TmuxSocket,
        PlaceKind::SshSockets,
        PlaceKind::ControlSocket,
        PlaceKind::HookSocket,
        PlaceKind::AskpassSocket,
        PlaceKind::AuditLog,
        PlaceKind::HostSessions,
        PlaceKind::PaneNames,
        PlaceKind::Folders,
        PlaceKind::PaneFolders,
        PlaceKind::PaneNumbers,
        PlaceKind::OldProfiles,
        PlaceKind::OldKnownHosts,
        PlaceKind::KnownHosts,
        PlaceKind::Vault,
        PlaceKind::ClaudeSettings,
        PlaceKind::Record,
        PlaceKind::OpenSessions,
        PlaceKind::Settings,
        PlaceKind::TakenOver,
        PlaceKind::Device,
        PlaceKind::VaultMarker,
        PlaceKind::VaultEnded,
        PlaceKind::SealsMade,
        PlaceKind::ApprovalRules,
        PlaceKind::DangerPatterns,
        PlaceKind::DeveloperMode,
        PlaceKind::PaneSwitches,
        PlaceKind::PaneLevels,
        PlaceKind::ApprovalSets,
        PlaceKind::OwnPresets,
        PlaceKind::ActivePreset,
        PlaceKind::OpenSwitchOwed,
        PlaceKind::PaneSets,
        PlaceKind::BarLists,
        PlaceKind::LocalHookMode,
        PlaceKind::AiClients,
        PlaceKind::AiClientKeys,
        PlaceKind::LimitsBeside,
        PlaceKind::AwaitsConfirmation,
        PlaceKind::KnownEntries,
        PlaceKind::RightsTakenOver,
        PlaceKind::RunMarks,
        PlaceKind::CrashReports,
        PlaceKind::RecordLevel,
        PlaceKind::HookLog,
        PlaceKind::LoginLog,
        PlaceKind::CoreLog,
        PlaceKind::CoreUnwritten,
        PlaceKind::HostHookSockets,
        PlaceKind::NotTakenOver,
        PlaceKind::SshKeys,
        PlaceKind::SshKeyLogins,
        PlaceKind::Installation,
        PlaceKind::RunLock,
        PlaceKind::LastWays,
        PlaceKind::IsolatedPanes,
        PlaceKind::HostHooksSeen,
        PlaceKind::RecordLimits,
    ];

    /// What of the disk a place of this kind stands for.
    pub fn reach(self) -> Reach {
        match self {
            PlaceKind::Layout
            | PlaceKind::TmuxSocket
            | PlaceKind::ControlSocket
            | PlaceKind::HookSocket
            | PlaceKind::AskpassSocket
            | PlaceKind::OldProfiles
            | PlaceKind::OldKnownHosts
            | PlaceKind::KnownHosts
            | PlaceKind::ClaudeSettings
            | PlaceKind::Device
            | PlaceKind::RunLock
            | PlaceKind::RightsTakenOver
            | PlaceKind::LastWays
            | PlaceKind::VaultMarker
            | PlaceKind::VaultEnded
            | PlaceKind::SealsMade
            | PlaceKind::TakenOver
            | PlaceKind::NotTakenOver
            | PlaceKind::CoreUnwritten
            | PlaceKind::RecordLimits => Reach::File,
            PlaceKind::Profiles
            | PlaceKind::OpenSessions
            | PlaceKind::Settings
            | PlaceKind::SshSockets
            | PlaceKind::AuditLog
            | PlaceKind::HostSessions
            | PlaceKind::PaneNames
            | PlaceKind::Folders
            | PlaceKind::PaneFolders
            | PlaceKind::PaneNumbers
            | PlaceKind::ApprovalRules
            | PlaceKind::DangerPatterns
            | PlaceKind::DeveloperMode
            | PlaceKind::PaneSwitches
            | PlaceKind::PaneLevels
            | PlaceKind::ApprovalSets
            | PlaceKind::OwnPresets
            | PlaceKind::ActivePreset
            | PlaceKind::OpenSwitchOwed
            | PlaceKind::PaneSets
            | PlaceKind::BarLists
            | PlaceKind::LocalHookMode
            | PlaceKind::AiClients
            | PlaceKind::AiClientKeys
            | PlaceKind::LimitsBeside
            | PlaceKind::AwaitsConfirmation
            | PlaceKind::KnownEntries
            | PlaceKind::RunMarks
            | PlaceKind::CrashReports
            | PlaceKind::RecordLevel
            | PlaceKind::HookLog
            | PlaceKind::LoginLog
            | PlaceKind::CoreLog
            | PlaceKind::SshKeys
            | PlaceKind::IsolatedPanes
            | PlaceKind::HostHooksSeen => Reach::Inside,
            PlaceKind::Vault
            | PlaceKind::Record
            | PlaceKind::SshKeyLogins
            | PlaceKind::Installation => Reach::Below,
            PlaceKind::HostHookSockets => Reach::Pattern,
        }
    }
}

impl Place {
    /// Whether this place holds the file or socket at `path`, by the reach
    /// of its kind. Paths are compared as they are, without following a
    /// link.
    pub fn holds(&self, path: &Path) -> bool {
        match self.kind.reach() {
            Reach::File => is_file_or_beside(&self.path, path),
            Reach::Inside => path.parent() == Some(self.path.as_path()),
            Reach::Below => path != self.path.as_path() && path.starts_with(&self.path),
            Reach::Pattern => {
                let (Some(directory), Some(pattern), Some(name)) = (
                    self.path.parent(),
                    self.path.file_name().and_then(|name| name.to_str()),
                    path.file_name().and_then(|name| name.to_str()),
                ) else {
                    return false;
                };
                let Some((start, end)) = pattern.split_once('*') else {
                    return false;
                };
                path.parent() == Some(directory)
                    && name.len() > start.len() + end.len()
                    && name.starts_with(start)
                    && name.ends_with(end)
            }
        }
    }
}

/// Whether `path` is the file `file`, or one Mimir puts beside it while it
/// writes it or as its backup: the same name with a dot and more behind it.
pub fn is_file_or_beside(file: &Path, path: &Path) -> bool {
    if path == file {
        return true;
    }
    let (Some(name), Some(other)) = (
        file.file_name().and_then(|name| name.to_str()),
        path.file_name().and_then(|name| name.to_str()),
    ) else {
        return false;
    };
    path.parent() == file.parent()
        && other.len() > name.len() + 1
        && other.starts_with(name)
        && other[name.len()..].starts_with('.')
}

/// The key of the text that says what is kept at a place.
pub fn place_key(kind: PlaceKind) -> &'static str {
    match kind {
        PlaceKind::Layout => "settings.place_layout",
        PlaceKind::Profiles => "settings.place_profiles",
        PlaceKind::TmuxSocket => "settings.place_tmux",
        PlaceKind::SshSockets => "settings.place_ssh",
        PlaceKind::ControlSocket => "settings.place_control",
        PlaceKind::HookSocket => "settings.place_hook",
        PlaceKind::AskpassSocket => "settings.place_askpass",
        PlaceKind::AuditLog => "settings.place_audit",
        PlaceKind::HostSessions => "settings.place_host_sessions",
        PlaceKind::PaneNames => "settings.place_pane_names",
        PlaceKind::Folders => "settings.place_folders",
        PlaceKind::PaneFolders => "settings.place_pane_folders",
        PlaceKind::PaneNumbers => "settings.place_pane_numbers",
        PlaceKind::OldProfiles => "settings.place_old_profiles",
        PlaceKind::OldKnownHosts => "settings.place_old_known_hosts",
        PlaceKind::KnownHosts => "settings.place_known_hosts",
        PlaceKind::SshKeys => "settings.place_ssh_keys",
        PlaceKind::SshKeyLogins => "settings.place_ssh_key_logins",
        PlaceKind::Vault => "settings.place_vault",
        PlaceKind::ClaudeSettings => "settings.place_claude",
        PlaceKind::Record => "settings.place_record",
        PlaceKind::RecordLimits => "settings.place_record_limits",
        PlaceKind::OpenSessions => "settings.place_open_sessions",
        PlaceKind::Settings => "settings.place_settings",
        PlaceKind::TakenOver => "settings.place_taken_over",
        PlaceKind::Device => "settings.place_device",
        PlaceKind::RunLock => "settings.place_run_lock",
        PlaceKind::LastWays => "settings.place_last_ways",
        PlaceKind::HostHooksSeen => "settings.place_host_hooks_seen",
        PlaceKind::IsolatedPanes => "settings.place_isolated_panes",
        PlaceKind::VaultMarker => "settings.place_vault_marker",
        PlaceKind::VaultEnded => "settings.place_vault_ended",
        PlaceKind::SealsMade => "settings.place_seals_made",
        PlaceKind::ApprovalRules => "settings.place_approval_rules",
        PlaceKind::DangerPatterns => "settings.place_danger_patterns",
        PlaceKind::DeveloperMode => "settings.place_developer_mode",
        PlaceKind::PaneSwitches => "settings.place_pane_switches",
        PlaceKind::PaneLevels => "settings.place_pane_levels",
        PlaceKind::ApprovalSets => "settings.place_approval_sets",
        PlaceKind::OwnPresets => "settings.place_own_presets",
        PlaceKind::ActivePreset => "settings.place_active_preset",
        PlaceKind::OpenSwitchOwed => "settings.place_open_switch_owed",
        PlaceKind::PaneSets => "settings.place_pane_sets",
        PlaceKind::BarLists => "settings.place_bar_lists",
        PlaceKind::LocalHookMode => "settings.place_local_hook_mode",
        PlaceKind::AiClients => "settings.place_ai_clients",
        PlaceKind::AiClientKeys => "settings.place_ai_client_keys",
        PlaceKind::LimitsBeside => "settings.place_limits_beside",
        PlaceKind::AwaitsConfirmation => "settings.place_awaits_confirmation",
        PlaceKind::KnownEntries => "settings.place_known_entries",
        PlaceKind::RightsTakenOver => "settings.place_rights_taken_over",
        PlaceKind::RunMarks => "settings.place_run_marks",
        PlaceKind::CrashReports => "settings.place_crash_reports",
        PlaceKind::RecordLevel => "settings.place_record_level",
        PlaceKind::HookLog => "settings.place_hook_log",
        PlaceKind::LoginLog => "settings.place_login_log",
        PlaceKind::CoreLog => "settings.place_core_log",
        PlaceKind::CoreUnwritten => "settings.place_core_unwritten",
        PlaceKind::HostHookSockets => "settings.place_host_hook_sockets",
        PlaceKind::NotTakenOver => "settings.place_not_taken_over",
        PlaceKind::Installation => "settings.place_installation",
    }
}

/// The key of the text that says why the manifest of the installation is
/// not used: the core gives a code and never a sentence.
pub fn manifest_problem_key(problem: ManifestProblem) -> String {
    format!("settings.manifest_{}", problem.word())
}

/// The key of the text that says what became of an installed file. It
/// starts with a sign, so that it is told by shape and not by words alone.
pub fn file_state_key(state: FileState) -> &'static str {
    match state {
        FileState::Fits => "settings.installed_file_fits",
        FileState::Changed => "settings.installed_file_changed",
        FileState::OtherRights => "settings.installed_file_other_rights",
        FileState::Missing => "settings.installed_file_missing",
        FileState::Unreadable => "settings.installed_file_unreadable",
    }
}

/// The key of the text that says how the running program relates to the
/// installed one.
pub fn running_key(running: RunningProgram) -> &'static str {
    match running {
        RunningProgram::Installed => "settings.installed_is_running",
        RunningProgram::OtherContent => "settings.installed_other_content",
        RunningProgram::Elsewhere => "settings.installed_elsewhere",
        RunningProgram::Unknown => "settings.installed_unknown",
    }
}

/// Where the text size that is shown is kept.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TextSizeKept {
    /// In the settings file: the next start has it too.
    #[default]
    InFile,
    /// As the setting `text_size`, an entry of its own: the next start has
    /// it too.
    InEntry,
    /// Only until Mimir ends: the place of the settings file is not known.
    NoFile,
    /// Only until Mimir ends: the settings file was invalid at the start,
    /// and Mimir does not overwrite it, so that nothing in it is lost.
    FileInvalid,
    /// Only until Mimir ends: the settings file could not be written, for
    /// this reason.
    NotWritten(String),
}

/// What the page asks of its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPageEvent {
    /// The user wants back to the panes.
    Closed,
    /// The user chose this text size. The owner applies it and keeps it.
    TextSizeChosen(TextSize),
    /// The user wants the SSH profiles of their own Mimir in this instance.
    CopyProfilesRequested,
    /// The user chose what new panes on this machine run in. The owner tells
    /// the core and keeps it.
    PaneRuntimeChosen(mimir_proto::PaneRuntime),
    /// The user wants one pane without a box, whatever is set.
    PaneWithoutBoxRequested,
    /// The user chose who draws the bar of the window. The owner asks the
    /// window system and keeps it.
    WindowBarChosen(crate::window_bar::WindowBar),
}

pub struct SettingsPage {
    info: SettingsInfo,
    /// What panes run in, as the owner said; `None` until then.
    runtimes: Option<runtime::Shown>,
    /// The keyboard on the three buttons there.
    runtime_focus: [FocusHandle; 3],
    /// Who draws the bar of the window, as the owner said; `None` until
    /// then, and the section is not there.
    window_bar: Option<window_bar::Shown>,
    /// The keyboard on the three choices there.
    window_bar_focus: [FocusHandle; 3],
    /// The text size the window is drawn at, as the owner said or the user
    /// chose last.
    text_size: TextSize,
    /// Where it is kept, as the owner said.
    text_size_kept: TextSizeKept,
    /// The keyboard on the buttons of the text size.
    size_focus: FocusHandle,
    /// The keyboard on the button that copies the profiles.
    copy_focus: FocusHandle,
    /// What was found of the installation; `None` while it is compared.
    installed: Option<Installed>,
    /// What Mimir holds in the system's keyring; `None` until the owner
    /// said it, and then nothing is shown of it.
    keyring: Option<KeyringHeld>,
    /// The settings presets and what holds, as the owner said; `None` until
    /// then, and nothing is shown of them.
    presets: Option<presets::Shown>,
    /// The keyboard on the presets to compare with.
    presets_focus: FocusHandle,
    /// What came of the last thing the user did there, as the owner said.
    presets_said: Vec<String>,
    /// The name and the note a preset of the user's is saved under.
    preset_name: Entity<TextField>,
    preset_note: Entity<TextField>,
    /// The comparison, while it runs. It ends with the page.
    _looking: Option<Task<()>>,
    /// Where the main part is scrolled to. Held here and not by the
    /// element, so that the page is where the user left it when its owner
    /// shows it again.
    scroll: ScrollHandle,
    /// How the page is laid out at the width it has, and its sections.
    layout: PageLayout,
    /// Whether the whole list of what Mimir is built from is shown in the
    /// place of the content (`crate::built_from`).
    built_from_open: bool,
    /// Where that list is scrolled to: its own place, so that the page is
    /// where it was when the list is closed.
    built_from_scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<SettingsPageEvent> for SettingsPage {}

impl LaidOut for SettingsPage {
    fn page_layout(&mut self) -> &mut PageLayout {
        &mut self.layout
    }
}

impl SettingsPage {
    pub fn new(info: SettingsInfo, cx: &mut Context<Self>) -> Self {
        let scroll = ScrollHandle::new();
        let preset_name = cx.new(TextField::new);
        let preset_note = cx.new(TextField::new);
        for field in [&preset_name, &preset_note] {
            cx.subscribe(field, |page: &mut Self, _, event: &TextFieldEvent, cx| {
                if *event == TextFieldEvent::Submitted {
                    page.save_preset(cx);
                }
            })
            .detach();
        }
        let mut page = Self {
            info,
            runtimes: None,
            runtime_focus: std::array::from_fn(|_| cx.focus_handle()),
            window_bar: None,
            window_bar_focus: std::array::from_fn(|_| cx.focus_handle()),
            text_size: TextSize::DEFAULT,
            text_size_kept: TextSizeKept::InFile,
            size_focus: cx.focus_handle(),
            copy_focus: cx.focus_handle(),
            installed: None,
            keyring: None,
            presets: None,
            presets_focus: cx.focus_handle(),
            presets_said: Vec::new(),
            preset_name,
            preset_note,
            _looking: None,
            layout: PageLayout::new(&scroll),
            scroll,
            built_from_open: false,
            built_from_scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        };
        page.look_at_the_installation(cx);
        crate::closing::observe(cx, |_, cx| cx.notify());
        page
    }

    /// Says what Mimir holds in the system's keyring; the page lists it
    /// below the places.
    pub fn set_keyring_held(&mut self, held: KeyringHeld, cx: &mut Context<Self>) {
        if self.keyring.as_ref() != Some(&held) {
            self.keyring = Some(held);
            cx.notify();
        }
    }

    /// What the page was told Mimir holds in the system's keyring.
    pub fn keyring_held(&self) -> Option<&KeyringHeld> {
        self.keyring.as_ref()
    }

    /// What the page says of the installation; `None` while it is compared,
    /// and where the owner did not say where to look.
    pub fn installed(&self) -> Option<&Installed> {
        self.installed.as_ref()
    }

    /// Has the installed files compared with their manifest, away from the
    /// interface: that reads all of them.
    fn look_at_the_installation(&mut self, cx: &mut Context<Self>) {
        self.installed = None;
        self._looking = self.info.installation.clone().map(|place| {
            cx.spawn(async move |page, cx| {
                let found = cx
                    .background_spawn(async move { installed::look(&place) })
                    .await;
                let _ = page.update(cx, |page, cx| {
                    page.installed = Some(found);
                    cx.notify();
                });
            })
        });
    }

    /// The text size the page shows as chosen.
    pub fn text_size(&self) -> TextSize {
        self.text_size
    }

    /// Where the page says the text size is kept.
    pub fn text_size_kept(&self) -> &TextSizeKept {
        &self.text_size_kept
    }

    /// Says which text size the window is drawn at and where it is kept.
    pub fn set_text_size(&mut self, size: TextSize, kept: TextSizeKept, cx: &mut Context<Self>) {
        if self.text_size != size || self.text_size_kept != kept {
            self.text_size = size;
            self.text_size_kept = kept;
            cx.notify();
        }
    }

    /// The user chose a text size: the page shows it at once, and the owner
    /// applies it. Choosing the size that is shown asks for nothing.
    fn choose_text_size(&mut self, size: TextSize, cx: &mut Context<Self>) {
        if size == self.text_size {
            return;
        }
        self.text_size = size;
        cx.emit(SettingsPageEvent::TextSizeChosen(size));
        cx.notify();
    }

    /// The next smaller or larger step; nothing beyond the ends.
    fn step_text_size(&mut self, larger: bool, cx: &mut Context<Self>) {
        let steps = TextSize::STEPS;
        let Some(at) = steps.iter().position(|step| *step == self.text_size) else {
            return;
        };
        let next = if larger {
            steps.get(at + 1)
        } else {
            at.checked_sub(1).and_then(|before| steps.get(before))
        };
        if let Some(next) = next {
            self.choose_text_size(*next, cx);
        }
    }

    fn smaller(&mut self, _: &Smaller, _window: &mut Window, cx: &mut Context<Self>) {
        self.step_text_size(false, cx);
    }

    fn larger(&mut self, _: &Larger, _window: &mut Window, cx: &mut Context<Self>) {
        self.step_text_size(true, cx);
    }

    /// Tab: from the page to the text size, then to the presets, then to the
    /// button that copies the profiles where there is one, then to what
    /// panes run in and to who draws the bar of the window where the page
    /// says them, and back to the page.
    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.move_focus(1, window, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.move_focus(-1, window, cx);
    }

    fn move_focus(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let fields = [&self.preset_name, &self.preset_note].map(|field| field.focus_handle(cx));
        let mut stops = vec![&self.focus_handle, &self.size_focus];
        if self.presets.is_some() {
            stops.push(&self.presets_focus);
            stops.extend(&fields);
        }
        if self.info.production.is_some() {
            stops.push(&self.copy_focus);
        }
        if self.runtimes.is_some() {
            stops.extend(&self.runtime_focus);
        }
        // Last: every stop of before keeps its place in the round.
        if self.window_bar.is_some() {
            stops.extend(&self.window_bar_focus);
        }
        let at = stops
            .iter()
            .rposition(|stop| stop.is_focused(window))
            .unwrap_or(0);
        let count = stops.len() as isize;
        let next = (at as isize + step).rem_euclid(count) as usize;
        stops[next].focus(window, cx);
        cx.notify();
    }

    /// Enter or space on the button that copies the profiles.
    fn press(&mut self, _: &Press, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(SettingsPageEvent::CopyProfilesRequested);
    }

    pub fn info(&self) -> &SettingsInfo {
        &self.info
    }

    /// Replaces what the page says about this installation.
    pub fn set_info(&mut self, info: SettingsInfo, cx: &mut Context<Self>) {
        if self.info != info {
            let elsewhere = self.info.installation != info.installation;
            self.info = info;
            if elsewhere {
                self.look_at_the_installation(cx);
            }
            cx.notify();
        }
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        // Escape leaves what was opened last: the whole list first, the
        // page after it.
        if self.built_from_open {
            self.show_built_from(false, cx);
            return;
        }
        cx.emit(SettingsPageEvent::Closed);
    }

    /// Whether the whole list of what Mimir is built from is shown.
    pub fn built_from_shown(&self) -> bool {
        self.built_from_open
    }

    /// Shows the whole list of what Mimir is built from in the place of
    /// the content, or the content again. It changes nothing but what the
    /// page shows.
    pub fn show_built_from(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.built_from_open != open {
            self.built_from_open = open;
            cx.notify();
        }
    }
}

/// The row of the names of a table's columns, on its hairline
/// ([`page_parts::names`]), with the room between the columns of this page.
fn names_row() -> Div {
    page_parts::names().gap(m(COLUMN_GAP))
}

/// A row with a name and its value, as every page has it
/// ([`page_parts::row`]): the value is what is read; where it does not fit
/// it takes another line, and it is never cut short. Where the row is too
/// narrow for both, the value goes under the name. The hairline under the
/// row keeps the two together.
fn value_row(name: impl IntoElement, value: String, value_colour: u32) -> Div {
    entry_row(name, div().text_color(rgb(value_colour)).child(value))
}

/// The same for a value that is more than its text.
fn entry_row(name: impl IntoElement, value: Div) -> Div {
    page_parts::row(name, value)
}

impl Focusable for SettingsPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.layout.step(window);
        let band = page::band()
            .debug_selector(|| "settings-band".into())
            .child(page::band_title(t!("settings.title").into_owned()))
            .child(self.text_size_choice(window, cx))
            .child(Self::back(cx));
        // The whole list of what Mimir is built from takes the place of
        // everything else while it is open, and is built only then.
        let listing = self.built_from_open;
        let blocks = if listing {
            self.layout.begin();
            let whole = crate::built_from::whole(self.built_from_button(cx));
            vec![page_layout::block().children(whole)]
        } else {
            self.section_blocks(step, window, cx)
        };
        let scroll = if listing {
            &self.built_from_scroll
        } else {
            &self.scroll
        };
        // Only this part scrolls, and a section is a block of it: the
        // scroll handle finds the sections by their number.
        let main = page_layout::main_part("settings-main", scroll, MEASURE)
            .px(m(2. * PAD))
            .pb(m(2. * PAD))
            .children(blocks);
        // The sections and the notes are about the content, not about the
        // list.
        let mut beside = Vec::new();
        if !listing && step.sections_beside() {
            let list = page_layout::section_list("settings-sections", &self.layout, cx);
            beside.push(list.into_any_element());
        }
        if !listing && step.notes_beside() {
            beside.push(self.rail().into_any_element());
        }
        let bar = (!listing && !step.sections_beside())
            .then(|| page_layout::section_bar("settings-section-bar", &self.layout, cx));
        let root = page_layout::with_keys(div(), cx);
        // The page has the keyboard as a whole, so a click anywhere on it
        // brings Escape to it.
        root.id("settings-page")
            .debug_selector(|| "settings-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::close_message))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(band)
            .children(bar)
            .child(page_layout::body(main, beside))
            .child(self.layout.measure(step, cx))
    }
}
