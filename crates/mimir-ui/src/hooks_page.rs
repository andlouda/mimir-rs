//! The page "Hooks": the hooks of Claude Code in Mimir's own settings file
//! and in the user's, shown whole, with Mimir's recommended set in one
//! step, and changed only when the user clicks.
//!
//! # What the page is for
//!
//! Hooks are the supported way to see what a session of Claude Code does,
//! and they run with the user's rights. So the safe way has to be the easy
//! one: the page says what is on and what is missing, sets up what Mimir
//! recommends with one click, and explains each rule beside it with a link
//! to the documentation. The rules of reading and writing are those of
//! [`mimir_core::claude_hooks`]: a file is read whole, a link or an invalid
//! file is shown and never written, and a write changes nothing but the
//! `hooks` member, keeps a backup and is one entry of the audit log. No
//! tool of the control interface reaches this page or the files.
//!
//! # The look
//!
//! Built like the other pages ([`crate::page`]): a band with the name and
//! the actions, the content from the first row on, and the notes in a rail
//! at the right (under the content in a narrow window).
//!
//! ```text
//! +----------------------------------------------------------------------+
//! | Hooks                               [Read again] [Back to the panes] |
//! +-------------------------------------------------+--------------------+
//! | Program   /opt/mimir/mimir-hook  ✓ ready        | What hooks are     |
//! | Mimir's own file ------------------------------ | ...  [Docs: Hooks] |
//! | File      ~/.local/share/mimir-rs/claude/...    |                    |
//! | State     ✓ valid                               | Hooks run with     |
//! | Start     claude --settings ...  [Copy]         | your rights        |
//! | Recommended hooks: 9 of 11 are on               | ...                |
//! | ✓ SessionStart  on                              |                    |
//! | – Stop          missing                         |                    |
//! | [Set up recommended hooks] [Remove ...]         |                    |
//! | Event  Matcher  Type  Command  Timeout  Other   |                    |
//! | Stop            command /x/y   5 s     [Edit] [Remove]               |
//! | [Add a hook]                                    |                    |
//! | Your file ------------------------------------- |                    |
//! | ...                                             |                    |
//! +-------------------------------------------------+--------------------+
//! ```
//!
//! - **State has a shape.** On is a tick, missing a dash, invalid a cross;
//!   the words say it as well. Colour comes second.
//! - **Edits are a draft.** Edit, remove and add change what the page
//!   shows; the file is written when the user saves, and the page says so
//!   until then. Setting up or removing the recommended hooks writes at
//!   once, and asks to save or discard a draft first.
//! - **What happened is said in words**, under the file it is about.
//!
//! The keyboard: the page takes it as a whole and Escape leaves it; the
//! fields of the form take what is typed, Enter applies and Escape closes
//! the form. The actions are for the pointer for now.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    actions, div, prelude::*, rgb, AnyElement, App, ClipboardItem, Context, Div, Entity,
    EventEmitter, FocusHandle, Focusable, KeyBinding, MouseButton, MouseDownEvent, ScrollHandle,
    Stateful, Subscription, Window,
};
use mimir_core::audit::AuditSink;
use mimir_core::claude_hooks::{
    self, Change, EditError, FileState, Finding, HandlerEdit, HookRow, Invalid, Loaded, NewKind,
    Problem, ProgramState, ReadOnly, Request, SaveError, Saved, Which, KNOWN_EVENTS,
};
use rust_i18n::t;
use serde_json::Value;

use crate::page::{self, Tone};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    m, AgentState, INDENT, MONO_FONT, PAD, PAD_SMALL, ROW_HEIGHT, SURFACE_RAISED, TEXT, TEXT_FAINT,
    TEXT_LINE, TEXT_MUTED, TEXT_SIZE,
};

actions!(
    hooks_page,
    [
        /// Leaves the page for the panes.
        Close,
    ]
);

const KEY_CONTEXT: &str = "HooksPage";

/// The pages of the documentation of Claude Code the page links to, by a
/// short name and their address.
pub const DOCS: [(&str, &str); 6] = [
    ("hooks", "https://code.claude.com/docs/en/hooks"),
    ("settings", "https://code.claude.com/docs/en/settings"),
    (
        "cli-reference",
        "https://code.claude.com/docs/en/cli-reference",
    ),
    ("sessions", "https://code.claude.com/docs/en/sessions"),
    ("env-vars", "https://code.claude.com/docs/en/env-vars"),
    (
        "cross-session-messaging",
        "https://code.claude.com/docs/en/cross-session-messaging",
    ),
];

/// The notes in the rail: the key of the title, the key of the text and
/// the pages of the documentation each one links to.
const NOTES: [(&str, &str, &[&str]); 9] = [
    (
        "hooks.note_what_title",
        "hooks.note_what",
        &["hooks", "sessions"],
    ),
    ("hooks.note_rights_title", "hooks.note_rights", &["hooks"]),
    ("hooks.note_fast_title", "hooks.note_fast", &["hooks"]),
    ("hooks.note_block_title", "hooks.note_block", &["hooks"]),
    (
        "hooks.note_sources_title",
        "hooks.note_sources",
        &["settings"],
    ),
    (
        "hooks.note_managed_title",
        "hooks.note_managed",
        &["settings"],
    ),
    ("hooks.note_backup_title", "hooks.note_backup", &[]),
    (
        "hooks.note_own_title",
        "hooks.note_own",
        &["cli-reference", "settings"],
    ),
    (
        "hooks.note_more_title",
        "hooks.note_more",
        &["env-vars", "cross-session-messaging"],
    ),
];

/// The marks of a state: a tick for on and valid, a dash for missing, a
/// cross for invalid and for an error, a dot for what is only unknown.
pub const ON_MARK: &str = AgentState::Done.mark();
pub const MISSING_MARK: &str = "\u{2013}";
pub const FAILED_MARK: &str = AgentState::Failed.mark();
pub const KEPT_MARK: &str = "\u{00b7}";

/// The first column of the rows that name a thing and give its value: 12
/// cells.
const NAME_COLUMN: f32 = INDENT * 6.;
/// Between two columns: two cells.
const COLUMN_GAP: f32 = INDENT;
/// Above and below the text of a row, so that a row with one line of text
/// is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
/// The columns of the table of hooks: the event (20 cells, the longest
/// name has 18), the matcher, the type ("command" has 7), the timeout and
/// the other fields. The command takes the room that is left.
const EVENT_COLUMN: f32 = INDENT * 10.;
const MATCHER_COLUMN: f32 = INDENT * 6.;
const TYPE_COLUMN: f32 = INDENT * 4.;
const TIMEOUT_COLUMN: f32 = INDENT * 3.;
const OTHER_COLUMN: f32 = INDENT * 8.;
/// How wide a field of the form gets at most: 40 cells.
const FIELD_WIDTH: f32 = INDENT * 20.;

/// Registers the key binding of the page and those of its fields. They
/// only apply while the page has the keyboard.
pub fn init(cx: &mut App) {
    text_field::init(cx);
    cx.bind_keys([KeyBinding::new("escape", Close, Some(KEY_CONTEXT))]);
}

/// What the page works with; its owner fills it in.
#[derive(Clone, Default)]
pub struct HooksSetup {
    /// Mimir's own settings file for Claude Code, if its place is known.
    pub mimir_file: Option<PathBuf>,
    /// The user's `~/.claude/settings.json`, if the home is known.
    pub user_file: Option<PathBuf>,
    /// Where Mimir's hook is: beside the program that runs.
    pub hook_program: Option<PathBuf>,
    /// The audit log. Without it nothing is written.
    pub audit: Option<Arc<dyn AuditSink>>,
}

/// What the page asks of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HooksPageEvent {
    /// The user wants back to the panes.
    Closed,
    /// The user wants a page of the documentation, in the program the
    /// system has for the web.
    LinkChosen(String),
}

/// What the page says after an action on a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The file was written; the old one is kept here, if there was one.
    Saved { backup: Option<PathBuf> },
    /// The file holds these hooks already.
    Unchanged,
    /// A draft has to be saved or discarded before the recommended hooks
    /// are set up or removed.
    SaveFirst,
    /// There is no audit log in this run, so nothing is written.
    NoAudit,
    /// The place of Mimir's hook is not known in this run.
    NoProgram,
    /// The change could not be made to the hooks.
    Edit(EditError),
    /// The file was not written.
    Save(SaveError),
}

/// One file as the page shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct FileView {
    pub which: Which,
    /// As it was read last.
    pub loaded: Loaded,
    /// The hooks as the user is changing them; what was read until then.
    pub draft: Value,
    /// What the last action on this file came to.
    pub outcome: Option<Outcome>,
}

impl FileView {
    fn read(which: Which, path: &Path) -> Self {
        let loaded = claude_hooks::load(path);
        Self {
            which,
            draft: loaded.hooks.clone(),
            loaded,
            outcome: None,
        }
    }

    /// Whether the draft differs from the file.
    pub fn dirty(&self) -> bool {
        self.draft != self.loaded.hooks
    }
}

/// The form that is open, if one is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// One handler is being changed.
    Edit {
        which: Which,
        event: String,
        group: usize,
        handler: usize,
        kind: Option<String>,
    },
    /// A new handler is being made.
    Add {
        which: Which,
        event: Option<&'static str>,
        kind: NewKind,
    },
}

impl Form {
    fn which(&self) -> Which {
        match self {
            Form::Edit { which, .. } | Form::Add { which, .. } => *which,
        }
    }
}

/// The fields of the form.
struct Fields {
    matcher: Entity<TextField>,
    target: Entity<TextField>,
    timeout: Entity<TextField>,
}

pub struct HooksPage {
    setup: HooksSetup,
    /// Mimir's file first, then the user's; only those whose place is
    /// known.
    files: Vec<FileView>,
    /// Whether Mimir's hook is there, as of the last reading.
    program: Option<ProgramState>,
    form: Option<Form>,
    /// Why the form could not be applied.
    form_error: Option<EditError>,
    fields: Fields,
    _field_events: Vec<Subscription>,
    scroll: ScrollHandle,
    rail_scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<HooksPageEvent> for HooksPage {}

/// The files of a setup, read now.
fn read_files(setup: &HooksSetup) -> Vec<FileView> {
    [
        (Which::Mimir, setup.mimir_file.as_ref()),
        (Which::User, setup.user_file.as_ref()),
    ]
    .into_iter()
    .filter_map(|(which, path)| path.map(|path| FileView::read(which, path)))
    .collect()
}

/// Milliseconds since the Unix epoch, for the audit log.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// What a file is called in the names for tests.
fn tag(which: Which) -> &'static str {
    match which {
        Which::Mimir => "mimir",
        Which::User => "user",
    }
}

impl HooksPage {
    pub fn new(setup: HooksSetup, cx: &mut Context<Self>) -> Self {
        let matcher = cx.new(TextField::new);
        let target = cx.new(TextField::new);
        let timeout = cx.new(TextField::new);
        let field_events = [&matcher, &target, &timeout]
            .into_iter()
            .map(|field| {
                cx.subscribe(
                    field,
                    |this: &mut Self, _, event: &TextFieldEvent, cx| match event {
                        TextFieldEvent::Submitted => this.apply_form(cx),
                        TextFieldEvent::Cancelled => this.cancel_form(cx),
                        TextFieldEvent::Changed => {}
                    },
                )
            })
            .collect();
        let files = read_files(&setup);
        let program = setup
            .hook_program
            .as_deref()
            .map(claude_hooks::program_state);
        Self {
            setup,
            files,
            program,
            form: None,
            form_error: None,
            fields: Fields {
                matcher,
                target,
                timeout,
            },
            _field_events: field_events,
            scroll: ScrollHandle::new(),
            rail_scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// Reads both files again. A draft is dropped: it was made against
    /// what was read before.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.files = read_files(&self.setup);
        self.program = self
            .setup
            .hook_program
            .as_deref()
            .map(claude_hooks::program_state);
        self.form = None;
        self.form_error = None;
        cx.notify();
    }

    /// Replaces what the page works with and reads the files again.
    pub fn set_setup(&mut self, setup: HooksSetup, cx: &mut Context<Self>) {
        self.setup = setup;
        self.reload(cx);
    }

    /// A file as the page shows it, if its place is known.
    pub fn file(&self, which: Which) -> Option<&FileView> {
        self.files.iter().find(|file| file.which == which)
    }

    fn file_mut(&mut self, which: Which) -> Option<&mut FileView> {
        self.files.iter_mut().find(|file| file.which == which)
    }

    /// The rows of the table of a file, from its draft.
    pub fn rows(&self, which: Which) -> Vec<HookRow> {
        self.file(which)
            .map(|file| claude_hooks::rows(&file.draft))
            .unwrap_or_default()
    }

    /// The command of Mimir's hook, if its place is known.
    pub fn hook_command(&self) -> Option<String> {
        self.setup
            .hook_program
            .as_deref()
            .map(claude_hooks::hook_command)
    }

    /// For every recommended event of a file whether Mimir's hook is on
    /// there; empty if the place of the hook is not known.
    pub fn status(&self, which: Which) -> Vec<(&'static str, bool)> {
        match (self.file(which), self.hook_command()) {
            (Some(file), Some(command)) => claude_hooks::status(&file.loaded.hooks, &command),
            _ => Vec::new(),
        }
    }

    /// The form that is open.
    pub fn form(&self) -> Option<&Form> {
        self.form.as_ref()
    }

    /// Why the form could not be applied.
    pub fn form_error(&self) -> Option<EditError> {
        self.form_error
    }

    /// The fields of the form: the matcher, the command or address, and
    /// the timeout.
    pub fn fields(&self) -> [Entity<TextField>; 3] {
        [
            self.fields.matcher.clone(),
            self.fields.target.clone(),
            self.fields.timeout.clone(),
        ]
    }

    fn tell(&mut self, which: Which, outcome: Outcome, cx: &mut Context<Self>) {
        if let Some(file) = self.file_mut(which) {
            file.outcome = Some(outcome);
        }
        cx.notify();
    }

    /// Sets up Mimir's recommended hooks in a file, and writes it.
    pub fn set_up_recommended(&mut self, which: Which, cx: &mut Context<Self>) {
        self.recommended(which, true, cx);
    }

    /// Removes Mimir's recommended hooks from a file, and writes it.
    pub fn remove_recommended(&mut self, which: Which, cx: &mut Context<Self>) {
        self.recommended(which, false, cx);
    }

    fn recommended(&mut self, which: Which, on: bool, cx: &mut Context<Self>) {
        let Some(command) = self.hook_command() else {
            self.tell(which, Outcome::NoProgram, cx);
            return;
        };
        let Some(file) = self.file(which) else {
            return;
        };
        if file.dirty() {
            self.tell(which, Outcome::SaveFirst, cx);
            return;
        }
        let (changed, change) = if on {
            (
                claude_hooks::add_recommended(&file.loaded.hooks, &command),
                Change::RecommendedOn,
            )
        } else {
            (
                Ok(claude_hooks::remove_recommended(
                    &file.loaded.hooks,
                    &command,
                )),
                Change::RecommendedOff,
            )
        };
        match changed {
            Ok(hooks) => self.write(which, &hooks, change, cx),
            Err(error) => self.tell(which, Outcome::Edit(error), cx),
        }
    }

    /// Writes the draft of a file.
    pub fn save(&mut self, which: Which, cx: &mut Context<Self>) {
        let Some(hooks) = self.file(which).map(|file| file.draft.clone()) else {
            return;
        };
        self.write(which, &hooks, Change::Written, cx);
    }

    /// Writes hooks into a file, as the user asked, and reads it again.
    fn write(&mut self, which: Which, hooks: &Value, change: Change, cx: &mut Context<Self>) {
        let Some(audit) = self.setup.audit.clone() else {
            self.tell(which, Outcome::NoAudit, cx);
            return;
        };
        let Some(file) = self.file(which) else {
            return;
        };
        let request = Request {
            which,
            change,
            time: now(),
        };
        let path = file.loaded.path.clone();
        let had_file = file.loaded.seen.bytes().is_some();
        let result = claude_hooks::save(&path, &file.loaded.seen, hooks, request, &*audit);
        let outcome = match result {
            Ok(Saved::Written) => Outcome::Saved {
                backup: had_file.then(|| claude_hooks::backup_path(&path)),
            },
            Ok(Saved::Unchanged) => Outcome::Unchanged,
            Err(error) => Outcome::Save(error),
        };
        let done = matches!(outcome, Outcome::Saved { .. } | Outcome::Unchanged);
        if done {
            if self.form.as_ref().is_some_and(|form| form.which() == which) {
                self.form = None;
                self.form_error = None;
            }
            if let Some(file) = self.file_mut(which) {
                // What is on the disk now is what the page shows.
                *file = FileView::read(which, &path);
            }
        }
        self.tell(which, outcome, cx);
    }

    /// Drops the draft of a file.
    pub fn discard(&mut self, which: Which, cx: &mut Context<Self>) {
        if let Some(file) = self.file_mut(which) {
            file.draft = file.loaded.hooks.clone();
            file.outcome = None;
        }
        if self.form.as_ref().is_some_and(|form| form.which() == which) {
            self.form = None;
            self.form_error = None;
        }
        cx.notify();
    }

    /// Opens the form for a row of the table of a file.
    pub fn start_edit(&mut self, which: Which, row: usize, cx: &mut Context<Self>) {
        let rows = self.rows(which);
        let Some(row) = rows.get(row) else {
            return;
        };
        let (Some(group), Some(handler)) = (row.group, row.handler) else {
            self.tell(which, Outcome::Edit(EditError::NotEditable), cx);
            return;
        };
        if claude_hooks::target_field(row.kind.as_deref()).is_none() {
            self.tell(which, Outcome::Edit(EditError::NotEditable), cx);
            return;
        }
        self.form = Some(Form::Edit {
            which,
            event: row.event.clone(),
            group,
            handler,
            kind: row.kind.clone(),
        });
        self.form_error = None;
        let matcher = row.matcher.clone().unwrap_or_default();
        let target = row.target.clone().unwrap_or_default();
        let timeout = row.timeout.clone().unwrap_or_default();
        self.fill_fields(&matcher, &target, &timeout, cx);
        cx.notify();
    }

    /// Opens the form for a new hook in a file.
    pub fn start_add(&mut self, which: Which, cx: &mut Context<Self>) {
        self.form = Some(Form::Add {
            which,
            event: None,
            kind: NewKind::Command,
        });
        self.form_error = None;
        self.fill_fields("", "", "", cx);
        cx.notify();
    }

    /// Chooses the event of the new hook.
    pub fn choose_event(&mut self, chosen: &'static str, cx: &mut Context<Self>) {
        if let Some(Form::Add { event, .. }) = &mut self.form {
            *event = Some(chosen);
            self.form_error = None;
            cx.notify();
        }
    }

    /// Chooses the type of the new hook.
    pub fn choose_kind(&mut self, chosen: NewKind, cx: &mut Context<Self>) {
        if let Some(Form::Add { kind, .. }) = &mut self.form {
            *kind = chosen;
            cx.notify();
        }
    }

    fn fill_fields(&mut self, matcher: &str, target: &str, timeout: &str, cx: &mut Context<Self>) {
        self.fields
            .matcher
            .update(cx, |field, cx| field.set_text(matcher, cx));
        self.fields
            .target
            .update(cx, |field, cx| field.set_text(target, cx));
        self.fields
            .timeout
            .update(cx, |field, cx| field.set_text(timeout, cx));
    }

    /// Puts what the form holds into the draft of its file. Nothing is
    /// written.
    pub fn apply_form(&mut self, cx: &mut Context<Self>) {
        let edit = HandlerEdit {
            matcher: self.fields.matcher.read(cx).text().to_owned(),
            target: self.fields.target.read(cx).text().to_owned(),
            timeout: self.fields.timeout.read(cx).text().to_owned(),
        };
        let Some(form) = self.form.clone() else {
            return;
        };
        let which = form.which();
        let Some(draft) = self.file(which).map(|file| file.draft.clone()) else {
            return;
        };
        let result = match &form {
            Form::Edit {
                event,
                group,
                handler,
                ..
            } => claude_hooks::edit_handler(&draft, event, *group, *handler, &edit),
            Form::Add {
                event: Some(event),
                kind,
                ..
            } => claude_hooks::add_handler(&draft, event, *kind, &edit),
            Form::Add { event: None, .. } => Err(EditError::EventEmpty),
        };
        match result {
            Ok(hooks) => {
                if let Some(file) = self.file_mut(which) {
                    file.draft = hooks;
                    file.outcome = None;
                }
                self.form = None;
                self.form_error = None;
                self.fill_fields("", "", "", cx);
            }
            Err(error) => self.form_error = Some(error),
        }
        cx.notify();
    }

    /// Closes the form; the draft stays as it was.
    pub fn cancel_form(&mut self, cx: &mut Context<Self>) {
        if self.form.take().is_some() {
            self.form_error = None;
            cx.notify();
        }
    }

    /// Takes a row of the table out of the draft of its file.
    pub fn remove_row(&mut self, which: Which, row: usize, cx: &mut Context<Self>) {
        let rows = self.rows(which);
        let Some(row) = rows.get(row) else {
            return;
        };
        let Some(draft) = self.file(which).map(|file| file.draft.clone()) else {
            return;
        };
        let result = match (row.group, row.handler) {
            (Some(group), Some(handler)) => {
                claude_hooks::remove_handler(&draft, &row.event, group, handler)
            }
            _ => Err(EditError::NotEditable),
        };
        match result {
            Ok(hooks) => {
                if let Some(file) = self.file_mut(which) {
                    file.draft = hooks;
                    file.outcome = None;
                }
                // The rows have moved: an open form would point elsewhere.
                if matches!(&self.form, Some(Form::Edit { which: at, .. }) if *at == which) {
                    self.form = None;
                    self.form_error = None;
                }
                cx.notify();
            }
            Err(error) => self.tell(which, Outcome::Edit(error), cx),
        }
    }

    /// Puts the command that starts Claude Code with Mimir's own file into
    /// the clipboard.
    pub fn copy_command(&mut self, cx: &mut Context<Self>) {
        if let Some(file) = &self.setup.mimir_file {
            let command = claude_hooks::settings_command(file);
            cx.write_to_clipboard(ClipboardItem::new_string(command));
        }
    }

    /// Asks the owner to open a page of the documentation.
    pub fn open_doc(&mut self, url: &str, cx: &mut Context<Self>) {
        cx.emit(HooksPageEvent::LinkChosen(url.to_owned()));
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(HooksPageEvent::Closed);
    }

    /// The row about Mimir's hook.
    fn program_row(&self) -> Div {
        let (value, mark, colour) = match (&self.setup.hook_program, self.program) {
            (Some(path), Some(ProgramState::Ready)) => (
                format!("{}  {}", path.display(), t!("hooks.program_ready")),
                ON_MARK,
                TEXT,
            ),
            (Some(path), Some(ProgramState::NotExecutable)) => (
                format!("{}  {}", path.display(), t!("hooks.program_not_executable")),
                FAILED_MARK,
                TEXT,
            ),
            (Some(path), _) => (
                format!("{}  {}", path.display(), t!("hooks.program_missing")),
                MISSING_MARK,
                TEXT,
            ),
            (None, _) => (
                t!("hooks.program_unknown").into_owned(),
                MISSING_MARK,
                TEXT_FAINT,
            ),
        };
        value_row(
            t!("hooks.program").into_owned(),
            marked(mark, value).text_color(rgb(colour)),
        )
        .mt(m(PAD))
        .debug_selector(|| "hooks-program".into())
    }

    /// Everything about one file, in the order it is read.
    fn file_blocks(&self, index: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(file) = self.files.get(index) else {
            return Vec::new();
        };
        let which = file.which;
        let tag = tag(which);
        let mut blocks: Vec<AnyElement> = Vec::new();
        let title = match which {
            Which::Mimir => t!("hooks.mimir_title").into_owned(),
            Which::User => t!("hooks.user_title").into_owned(),
        };
        blocks.push(
            page::section(title)
                .debug_selector(move || format!("hooks-{tag}-section"))
                .into_any_element(),
        );
        blocks.push(
            value_row(
                t!("hooks.path").into_owned(),
                div().child(file.loaded.path.display().to_string()),
            )
            .debug_selector(move || format!("hooks-{tag}-path"))
            .into_any_element(),
        );
        let (mark, state) = state_text(&file.loaded);
        blocks.push(
            value_row(t!("hooks.state").into_owned(), marked(mark, state))
                .debug_selector(move || format!("hooks-{tag}-state"))
                .into_any_element(),
        );
        if which == Which::Mimir {
            let command = claude_hooks::settings_command(&file.loaded.path);
            let copy = action(
                "hooks-mimir-copy".to_owned(),
                t!("hooks.copy").into_owned(),
                Tone::Plain,
                cx,
                |this, _, cx| this.copy_command(cx),
            );
            let value = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(m(PAD))
                .child(div().min_w_0().child(command))
                .child(copy);
            blocks.push(
                value_row(t!("hooks.use").into_owned(), value)
                    .debug_selector(|| "hooks-mimir-command".into())
                    .into_any_element(),
            );
        }
        blocks.extend(self.recommended_blocks(file, cx));
        blocks.extend(self.table_blocks(file, cx));
        blocks.extend(finding_blocks(file));
        blocks.extend(self.change_blocks(file, cx));
        blocks
    }

    /// The recommended hooks of a file: a line for each event with its
    /// mark, and the two actions.
    fn recommended_blocks(&self, file: &FileView, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let which = file.which;
        let tag = tag(which);
        let mut blocks: Vec<AnyElement> = Vec::new();
        let status = self.status(which);
        let on = status.iter().filter(|(_, on)| *on).count();
        let head = if status.is_empty() {
            t!("hooks.no_program").into_owned()
        } else {
            let all = status.len();
            t!("hooks.summary", on = on, all = all).into_owned()
        };
        blocks.push(
            div()
                .mt(m(PAD))
                .min_h(m(ROW_HEIGHT))
                .py(m(ROW_INSET))
                .flex()
                .gap(m(COLUMN_GAP))
                .child(page::cell(NAME_COLUMN).child(t!("hooks.recommended").into_owned()))
                .child(div().flex_1().min_w_0().text_color(rgb(TEXT)).child(head))
                .debug_selector(move || format!("hooks-{tag}-summary"))
                .into_any_element(),
        );
        for (event, is_on) in &status {
            let (mark, word, colour) = if *is_on {
                (ON_MARK, t!("hooks.on").into_owned(), TEXT)
            } else {
                (MISSING_MARK, t!("hooks.missing").into_owned(), TEXT_MUTED)
            };
            let event = *event;
            blocks.push(
                div()
                    .h(m(ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(m(COLUMN_GAP))
                    .text_color(rgb(colour))
                    .child(page::cell(NAME_COLUMN))
                    .child(div().w(m(INDENT)).flex_none().child(mark))
                    .child(page::cell(EVENT_COLUMN).child(event))
                    .child(word)
                    .debug_selector(move || format!("hooks-{tag}-on-{event}"))
                    .into_any_element(),
            );
        }
        if !file.loaded.writable() {
            blocks.push(
                prose_row(t!("hooks.not_written_here").into_owned())
                    .debug_selector(move || format!("hooks-{tag}-read-only"))
                    .into_any_element(),
            );
            return blocks;
        }
        if status.is_empty() {
            return blocks;
        }
        let missing = on < status.len();
        let set_up = action(
            format!("hooks-{tag}-set-up"),
            t!("hooks.set_up").into_owned(),
            if missing { Tone::Primary } else { Tone::Plain },
            cx,
            move |this, _, cx| this.set_up_recommended(which, cx),
        );
        let remove = action(
            format!("hooks-{tag}-remove"),
            t!("hooks.remove_recommended").into_owned(),
            Tone::Plain,
            cx,
            move |this, _, cx| this.remove_recommended(which, cx),
        );
        blocks.push(
            div()
                .mt(m(PAD_SMALL))
                .flex()
                .flex_wrap()
                .gap(m(PAD))
                .child(set_up)
                .child(remove)
                .into_any_element(),
        );
        blocks
    }

    /// The whole hooks part of a file as a table, with the form under the
    /// row it changes.
    fn table_blocks(&self, file: &FileView, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let which = file.which;
        let tag = tag(which);
        let mut blocks: Vec<AnyElement> = vec![div()
            .mt(m(PAD))
            .h(m(ROW_HEIGHT))
            .flex()
            .items_center()
            .text_color(rgb(TEXT))
            .child(t!("hooks.table").into_owned())
            .into_any_element()];
        let rows = claude_hooks::rows(&file.draft);
        if rows.is_empty() {
            blocks.push(
                prose_row(t!("hooks.none").into_owned())
                    .debug_selector(move || format!("hooks-{tag}-none"))
                    .into_any_element(),
            );
            return blocks;
        }
        let head = |width: f32, key: &str| {
            page::cell(width).child(page::column_head(t!(key).into_owned()))
        };
        blocks.push(
            div()
                .h(m(ROW_HEIGHT))
                .flex()
                .items_center()
                .gap(m(PAD))
                .child(head(EVENT_COLUMN, "hooks.column_event"))
                .child(head(MATCHER_COLUMN, "hooks.column_matcher"))
                .child(head(TYPE_COLUMN, "hooks.column_type"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(page::column_head(t!("hooks.column_target").into_owned())),
                )
                .child(head(TIMEOUT_COLUMN, "hooks.column_timeout"))
                .child(head(OTHER_COLUMN, "hooks.column_other"))
                .into_any_element(),
        );
        let writable = file.loaded.writable();
        let editing = match &self.form {
            Some(Form::Edit {
                which: at,
                event,
                group,
                handler,
                ..
            }) if *at == which => Some((event.clone(), *group, *handler)),
            _ => None,
        };
        for (index, row) in rows.iter().enumerate() {
            blocks.push(
                self.table_row(which, index, row, writable, cx)
                    .into_any_element(),
            );
            let is_edited = editing.as_ref().is_some_and(|(event, group, handler)| {
                row.event == *event && row.group == Some(*group) && row.handler == Some(*handler)
            });
            if is_edited {
                blocks.push(self.form_block(cx).into_any_element());
            }
        }
        blocks
    }

    /// One row of the table.
    fn table_row(
        &self,
        which: Which,
        index: usize,
        row: &HookRow,
        writable: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let tag = tag(which);
        let faint = |text: Option<String>| match text {
            Some(text) => div().text_color(rgb(TEXT)).child(text),
            None => div().text_color(rgb(TEXT_FAINT)).child(MISSING_MARK),
        };
        let timeout = row
            .timeout
            .as_ref()
            .map(|seconds| t!("hooks.seconds", seconds = seconds).into_owned());
        let mut line = div()
            .min_h(m(ROW_HEIGHT))
            .py(m(ROW_INSET))
            .flex()
            .items_start()
            .gap(m(PAD))
            .child(
                page::cell(EVENT_COLUMN)
                    .text_color(rgb(TEXT))
                    .child(row.event.clone()),
            )
            .child(page::cell(MATCHER_COLUMN).child(faint(row.matcher.clone())))
            .child(page::cell(TYPE_COLUMN).child(faint(row.kind.clone())))
            .child(div().flex_1().min_w_0().child(faint(row.target.clone())))
            .child(page::cell(TIMEOUT_COLUMN).child(faint(timeout)))
            .child(
                page::cell(OTHER_COLUMN)
                    .text_color(rgb(TEXT_MUTED))
                    .child(row.other.clone()),
            )
            .debug_selector(move || format!("hooks-{tag}-row-{index}"));
        if writable && row.is_handler() {
            let edit = action(
                format!("hooks-{tag}-edit-{index}"),
                t!("hooks.edit").into_owned(),
                Tone::Plain,
                cx,
                move |this, _, cx| this.start_edit(which, index, cx),
            );
            let remove = action(
                format!("hooks-{tag}-delete-{index}"),
                t!("hooks.delete").into_owned(),
                Tone::Plain,
                cx,
                move |this, _, cx| this.remove_row(which, index, cx),
            );
            line = line.child(
                div()
                    .flex_none()
                    .flex()
                    .gap(m(PAD_SMALL))
                    .child(edit)
                    .child(remove),
            );
        }
        line
    }

    /// The form: for a new hook the event and the type to choose, then the
    /// fields, what is wrong, and the actions.
    fn form_block(&self, cx: &mut Context<Self>) -> Div {
        let mut form = div()
            .debug_selector(|| "hooks-form".into())
            .my(m(PAD_SMALL))
            .ml(m(COLUMN_GAP))
            .pl(m(PAD))
            .border_l_1()
            .border_color(rgb(TEXT_FAINT))
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL));
        let target_key = match &self.form {
            Some(Form::Edit { event, kind, .. }) => {
                form = form.child(
                    div()
                        .text_color(rgb(TEXT))
                        .child(t!("hooks.form_edit_title", event = event).into_owned()),
                );
                match kind.as_deref() {
                    Some("http") => "hooks.form_target_url",
                    Some("prompt" | "agent") => "hooks.form_target_prompt",
                    _ => "hooks.form_target_command",
                }
            }
            Some(Form::Add { event, kind, .. }) => {
                form = form
                    .child(
                        div()
                            .text_color(rgb(TEXT))
                            .child(t!("hooks.form_add_title").into_owned()),
                    )
                    .child(page::column_head(t!("hooks.form_event").into_owned()));
                let mut events = div().flex().flex_wrap().gap(m(PAD_SMALL));
                for known in KNOWN_EVENTS {
                    let chosen = *event == Some(known);
                    events = events.child(action(
                        format!("hooks-form-event-{known}"),
                        known.to_owned(),
                        if chosen { Tone::Primary } else { Tone::Plain },
                        cx,
                        move |this, _, cx| this.choose_event(known, cx),
                    ));
                }
                form = form
                    .child(events)
                    .child(page::column_head(t!("hooks.form_type").into_owned()));
                let mut kinds = div().flex().gap(m(PAD_SMALL));
                for (choice, word) in [(NewKind::Command, "command"), (NewKind::Http, "http")] {
                    kinds = kinds.child(action(
                        format!("hooks-form-kind-{word}"),
                        word.to_owned(),
                        if *kind == choice {
                            Tone::Primary
                        } else {
                            Tone::Plain
                        },
                        cx,
                        move |this, _, cx| this.choose_kind(choice, cx),
                    ));
                }
                form = form.child(kinds);
                match kind {
                    NewKind::Command => "hooks.form_target_command",
                    NewKind::Http => "hooks.form_target_url",
                }
            }
            None => return form,
        };
        let field = |name: &'static str, label: String, entity: &Entity<TextField>| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(m(PAD))
                .child(page::cell(NAME_COLUMN * 2.).child(label))
                .child(
                    div()
                        .debug_selector(move || format!("hooks-field-{name}"))
                        .flex_1()
                        .min_w_0()
                        .max_w(m(FIELD_WIDTH))
                        .child(entity.clone()),
                )
        };
        form = form
            .child(field(
                "matcher",
                t!("hooks.form_matcher").into_owned(),
                &self.fields.matcher,
            ))
            .child(field(
                "target",
                t!(target_key).into_owned(),
                &self.fields.target,
            ))
            .child(field(
                "timeout",
                t!("hooks.form_timeout").into_owned(),
                &self.fields.timeout,
            ));
        if let Some(error) = self.form_error {
            form = form.child(
                marked(FAILED_MARK, edit_error_text(error))
                    .text_color(rgb(TEXT))
                    .debug_selector(|| "hooks-form-error".into()),
            );
        }
        let apply = action(
            "hooks-form-apply".to_owned(),
            t!("hooks.form_apply").into_owned(),
            Tone::Primary,
            cx,
            |this, _, cx| this.apply_form(cx),
        );
        let cancel = action(
            "hooks-form-cancel".to_owned(),
            t!("hooks.form_cancel").into_owned(),
            Tone::Plain,
            cx,
            |this, _, cx| this.cancel_form(cx),
        );
        form.child(div().flex().gap(m(PAD)).child(apply).child(cancel))
    }

    /// Adding a hook, the draft and what the last action came to.
    fn change_blocks(&self, file: &FileView, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let which = file.which;
        let tag = tag(which);
        let mut blocks: Vec<AnyElement> = Vec::new();
        if file.loaded.writable() {
            let adding = matches!(&self.form, Some(Form::Add { which: at, .. }) if *at == which);
            if adding {
                blocks.push(self.form_block(cx).into_any_element());
            } else {
                let add = action(
                    format!("hooks-{tag}-add"),
                    t!("hooks.add").into_owned(),
                    Tone::Plain,
                    cx,
                    move |this, _, cx| this.start_add(which, cx),
                );
                blocks.push(div().mt(m(PAD_SMALL)).flex().child(add).into_any_element());
            }
        }
        if file.dirty() {
            let save = action(
                format!("hooks-{tag}-save"),
                t!("hooks.save").into_owned(),
                Tone::Primary,
                cx,
                move |this, _, cx| this.save(which, cx),
            );
            let discard = action(
                format!("hooks-{tag}-discard"),
                t!("hooks.discard").into_owned(),
                Tone::Plain,
                cx,
                move |this, _, cx| this.discard(which, cx),
            );
            blocks.push(
                div()
                    .mt(m(PAD))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(m(PAD))
                    .child(
                        div()
                            .text_color(rgb(TEXT))
                            .child(t!("hooks.unsaved").into_owned()),
                    )
                    .child(save)
                    .child(discard)
                    .debug_selector(move || format!("hooks-{tag}-unsaved"))
                    .into_any_element(),
            );
        }
        if let Some(outcome) = &file.outcome {
            let mark = match outcome {
                Outcome::Saved { .. } | Outcome::Unchanged => ON_MARK,
                _ => FAILED_MARK,
            };
            blocks.push(
                marked(mark, outcome_text(outcome))
                    .mt(m(PAD_SMALL))
                    .text_color(rgb(TEXT))
                    .debug_selector(move || format!("hooks-{tag}-note"))
                    .into_any_element(),
            );
        }
        blocks
    }

    /// The notes, each with the pages of the documentation it rests on.
    fn notes(&self, cx: &mut Context<Self>) -> Div {
        let mut notes = div()
            .debug_selector(|| "hooks-notes".into())
            .flex_none()
            .flex()
            .flex_col()
            .gap(m(2. * PAD));
        for (number, (title, text, links)) in NOTES.into_iter().enumerate() {
            let mut note = div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(m(PAD_SMALL))
                .child(page::note_title(t!(title).into_owned()))
                .child(page::note(t!(text).into_owned()));
            if !links.is_empty() {
                let mut row = div().flex().flex_wrap().gap(m(PAD_SMALL));
                for slug in links {
                    let Some(url) = doc_url(slug) else {
                        continue;
                    };
                    let name = doc_name(slug);
                    let label = t!("hooks.doc_open", name = name).into_owned();
                    row = row.child(action(
                        format!("hooks-doc-{number}-{slug}"),
                        label,
                        Tone::Plain,
                        cx,
                        move |this, _, cx| this.open_doc(url, cx),
                    ));
                }
                note = note.child(row);
            }
            notes = notes.child(note.debug_selector(move || format!("hooks-note-{number}")));
        }
        notes
    }
}

/// A row with a name and its value. The value is what is read.
fn value_row(name: String, value: impl IntoElement) -> Div {
    div()
        .min_h(m(ROW_HEIGHT))
        .py(m(ROW_INSET))
        .flex()
        .items_start()
        .gap(m(COLUMN_GAP))
        .child(page::cell(NAME_COLUMN).child(name))
        .child(div().flex_1().min_w_0().text_color(rgb(TEXT)).child(value))
}

/// A sentence as a row of the main part.
fn prose_row(text: String) -> Div {
    div().min_h(m(ROW_HEIGHT)).py(m(ROW_INSET)).child(text)
}

/// A text behind its mark.
fn marked(mark: &'static str, text: String) -> Div {
    div()
        .flex()
        .items_start()
        .gap(m(PAD))
        .child(div().flex_none().child(mark))
        .child(div().min_w_0().child(text))
}

/// An action: a frame with words, which a press of the left button sets
/// off once.
fn action(
    selector: String,
    label: String,
    tone: Tone,
    cx: &mut Context<HooksPage>,
    act: impl Fn(&mut HooksPage, &mut Window, &mut Context<HooksPage>) + 'static,
) -> Stateful<Div> {
    let name = selector.clone();
    let button = div()
        .id(selector)
        .debug_selector(move || name)
        .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                // What lies under the action does not hear of the click,
                // and the second click of a double click is no second wish.
                window.prevent_default();
                cx.stop_propagation();
                if event.click_count <= 1 {
                    act(this, window, cx);
                }
            }),
        )
        .child(label);
    page::button_look(button, tone, false)
}

/// The findings about the hooks of a file, errors first.
fn finding_blocks(file: &FileView) -> Vec<AnyElement> {
    let tag = tag(file.which);
    let mut findings = claude_hooks::validate(&file.draft);
    findings.sort_by_key(|finding| !finding.problem.is_error());
    findings
        .iter()
        .enumerate()
        .map(|(index, finding)| {
            let (mark, colour) = if finding.problem.is_error() {
                (FAILED_MARK, TEXT)
            } else {
                (KEPT_MARK, TEXT_MUTED)
            };
            marked(mark, finding_text(finding))
                .text_color(rgb(colour))
                .debug_selector(move || format!("hooks-{tag}-finding-{index}"))
                .into_any_element()
        })
        .collect()
}

/// The address of a page of the documentation, by its short name.
pub fn doc_url(slug: &str) -> Option<&'static str> {
    DOCS.iter()
        .find(|(name, _)| *name == slug)
        .map(|(_, url)| *url)
}

/// What a page of the documentation is called on its action.
fn doc_name(slug: &str) -> String {
    let key = match slug {
        "hooks" => "hooks.doc_hooks",
        "settings" => "hooks.doc_settings",
        "cli-reference" => "hooks.doc_cli",
        "sessions" => "hooks.doc_sessions",
        "env-vars" => "hooks.doc_env",
        _ => "hooks.doc_cross",
    };
    t!(key).into_owned()
}

/// The state of a file in words, with its mark.
pub fn state_text(loaded: &Loaded) -> (&'static str, String) {
    let (mark, text) = match &loaded.state {
        FileState::Missing => (MISSING_MARK, t!("hooks.state_missing").into_owned()),
        FileState::Valid => (ON_MARK, t!("hooks.state_valid").into_owned()),
        FileState::Invalid(invalid) => (FAILED_MARK, invalid_text(invalid)),
    };
    match loaded.read_only {
        Some(ReadOnly::Link) => (MISSING_MARK, format!("{text}; {}", t!("hooks.state_link"))),
        Some(ReadOnly::Foreign) => (
            MISSING_MARK,
            format!("{text}; {}", t!("hooks.state_foreign")),
        ),
        None => (mark, text),
    }
}

/// Why a file is no settings file, in words.
fn invalid_text(invalid: &Invalid) -> String {
    match invalid {
        Invalid::TooLarge => t!("hooks.invalid_too_large").into_owned(),
        Invalid::NotJson { line, column } => {
            t!("hooks.invalid_not_json", line = line, column = column).into_owned()
        }
        Invalid::NotObject => t!("hooks.invalid_not_object").into_owned(),
        Invalid::NotRegularFile => t!("hooks.invalid_not_file").into_owned(),
        Invalid::Unreadable(reason) => t!("hooks.invalid_unreadable", reason = reason).into_owned(),
    }
}

/// What does not match, in words, with where it is.
pub fn finding_text(finding: &Finding) -> String {
    let problem = match &finding.problem {
        Problem::HooksNotObject => t!("hooks.problem_hooks_not_object").into_owned(),
        Problem::EventNotArray => t!("hooks.problem_event_not_array").into_owned(),
        Problem::GroupNotObject => t!("hooks.problem_group_not_object").into_owned(),
        Problem::MatcherNotString => t!("hooks.problem_matcher").into_owned(),
        Problem::HandlersMissing => t!("hooks.problem_handlers_missing").into_owned(),
        Problem::HandlersNotArray => t!("hooks.problem_handlers_not_array").into_owned(),
        Problem::HandlerNotObject => t!("hooks.problem_handler_not_object").into_owned(),
        Problem::TypeMissing => t!("hooks.problem_type").into_owned(),
        Problem::CommandMissing => t!("hooks.problem_command").into_owned(),
        Problem::UrlMissing => t!("hooks.problem_url").into_owned(),
        Problem::TimeoutInvalid => t!("hooks.problem_timeout").into_owned(),
        Problem::UnknownEvent => t!("hooks.problem_unknown_event").into_owned(),
        Problem::UnknownType(name) => t!("hooks.problem_unknown_type", name = name).into_owned(),
        Problem::UnknownField(name) => t!("hooks.problem_unknown_field", name = name).into_owned(),
    };
    let place = match (&finding.event, finding.group, finding.handler) {
        (None, _, _) => return problem,
        (Some(event), None, _) => event.clone(),
        (Some(event), Some(group), None) => {
            let group = group + 1;
            t!("hooks.place_group", event = event, group = group).into_owned()
        }
        (Some(event), Some(group), Some(handler)) => {
            let group = group + 1;
            let handler = handler + 1;
            t!(
                "hooks.place_handler",
                event = event,
                group = group,
                handler = handler
            )
            .into_owned()
        }
    };
    format!("{place}: {problem}")
}

/// Why a change could not be made, in words.
pub fn edit_error_text(error: EditError) -> String {
    match error {
        EditError::NotEditable => t!("hooks.edit_not_editable").into_owned(),
        EditError::NoSuchHook => t!("hooks.edit_no_such").into_owned(),
        EditError::TargetEmpty => t!("hooks.edit_target_empty").into_owned(),
        EditError::TimeoutInvalid => t!("hooks.edit_timeout").into_owned(),
        EditError::EventEmpty => t!("hooks.edit_event_empty").into_owned(),
    }
}

/// What the last action on a file came to, in words.
pub fn outcome_text(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Saved {
            backup: Some(backup),
        } => {
            let backup = backup.display().to_string();
            t!("hooks.saved", backup = backup).into_owned()
        }
        Outcome::Saved { backup: None } => t!("hooks.saved_new").into_owned(),
        Outcome::Unchanged => t!("hooks.unchanged").into_owned(),
        Outcome::SaveFirst => t!("hooks.save_first").into_owned(),
        Outcome::NoAudit => t!("hooks.no_audit").into_owned(),
        Outcome::NoProgram => t!("hooks.no_program").into_owned(),
        Outcome::Edit(error) => edit_error_text(*error),
        Outcome::Save(error) => match error {
            SaveError::Invalid(_) => t!("hooks.error_invalid").into_owned(),
            SaveError::ReadOnly(_) => t!("hooks.error_read_only").into_owned(),
            SaveError::FileInvalid(_) => t!("hooks.error_file_invalid").into_owned(),
            SaveError::Changed => t!("hooks.error_changed").into_owned(),
            SaveError::Ambiguous => t!("hooks.error_ambiguous").into_owned(),
            SaveError::Audit => t!("hooks.error_audit").into_owned(),
            SaveError::Io(reason) => t!("hooks.error_io", reason = reason).into_owned(),
        },
    }
}

impl Focusable for HooksPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for HooksPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = page::is_wide(window);
        let again = action(
            "hooks-again".to_owned(),
            t!("hooks.again").into_owned(),
            Tone::Plain,
            cx,
            |this, _, cx| this.reload(cx),
        );
        let back = action(
            "hooks-back".to_owned(),
            t!("hooks.back").into_owned(),
            Tone::Plain,
            cx,
            |_, _, cx| cx.emit(HooksPageEvent::Closed),
        );
        let band = page::band()
            .debug_selector(|| "hooks-band".into())
            .child(page::band_title(t!("hooks.title").into_owned()))
            .child(again)
            .child(back);
        let mut column = div()
            .max_w(page::main_width())
            .px(m(2. * PAD))
            .pb(m(2. * PAD))
            .flex()
            .flex_col()
            .child(self.program_row());
        for index in 0..self.files.len() {
            column = column.children(self.file_blocks(index, cx));
        }
        if self.files.is_empty() {
            column = column.child(prose_row(t!("hooks.no_files").into_owned()));
        }
        if !wide {
            column = column
                .child(page::rule().mt(m(2. * PAD)))
                .child(self.notes(cx).mt(m(PAD)));
        }
        // Only this part scrolls; the band stays.
        let main = div()
            .id("hooks-main")
            .debug_selector(|| "hooks-main".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(column);
        let rail = wide.then(|| {
            let notes = self.notes(cx).mt(m(PAD));
            page::rail()
                .id("hooks-rail")
                .debug_selector(|| "hooks-rail".into())
                .overflow_y_scroll()
                .track_scroll(&self.rail_scroll)
                .child(notes)
        });
        let body = div().flex_1().min_h_0().flex().child(main).children(rail);
        div()
            .id("hooks-page")
            .debug_selector(|| "hooks-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(band)
            .child(body)
    }
}
