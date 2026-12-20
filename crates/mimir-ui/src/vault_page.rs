//! The page "Vault", shown in the place of the panes: whether Mimir has a
//! vault for the passwords and passphrases of SSH profiles, whether it is
//! open, and which secrets it keeps.
//!
//! # What the page is for
//!
//! The vault is a directory of sealed files under a key made from a master
//! password. This page is where the vault is set up, opened and locked,
//! where the user sees which secrets are kept and deletes one, and it is
//! the only place where the master password is typed. Four rules hold it
//! together.
//!
//! - **It says what is, and nothing that is not.** The first row of the
//!   page says in one sentence whether there is a vault and whether it is
//!   open. The page changes that sentence only when its owner says the
//!   state is another one ([`VaultPage::set_view`]): a click on "Open the
//!   vault" opens nothing here, and a click on "Delete" removes no row.
//!   Nobody is left believing that something is kept or protected that is
//!   not.
//! - **It shows what it is given and decides nothing.** The owner hands
//!   over a [`VaultView`]. What the user wants comes out as a
//!   [`VaultPageEvent`], and what the core refused comes back through
//!   [`VaultPage::refuse`].
//! - **A master password leaves the page in one way.** It is typed into a
//!   masked field, which shows a bullet for each character and never
//!   copies. It leaves inside a [`SecretText`] in an event, and the fields
//!   are empty from that moment on. They are emptied as well when the page
//!   is left and when the state of the vault changes. Nothing here prints,
//!   logs or hands out what is typed: [`VaultPage::typed`] says how many
//!   characters the fields hold, and that is all there is.
//! - **A secret is never shown.** The list names the profile a secret
//!   belongs to and which of its secrets it is. That much is not sealed in
//!   the vault either, which is why the list is there while the vault is
//!   locked.
//!
//! # The look
//!
//! The page is built like a pane, from what all pages share
//! ([`crate::page`]): a band with its name and its actions, the content
//! under the band from the first row on, and the sentences that explain in
//! a rail beside it.
//!
//! ```text
//! +--------------------------------------------------------------------------------------------+
//! | Vault                                                                  [Back to the panes] |
//! +------------------------------------------------------------------------+-------------------+
//! | The vault is locked.                                                   | How the vault is  |
//! |                                                                        | protected         |
//! | Master password  [************        ] [Open the vault]               | ...               |
//! |                  This is not the master password of the vault.         |                   |
//! |                                                                        | The master        |
//! | Kept secrets --------------------------------------------------------- | password          |
//! | Profile                 Secret                                         | ...               |
//! | Build server            Login      [Delete]                            |                   |
//! | Lab                     Login      [Delete]                            | Kept in           |
//! | Lab                     Jump host  Delete this secret? [Delete] [Keep] | /home/../vault    |
//! | a profile that is gone  Login      [Delete]                            | ...               |
//! | p-old                                                                  |                   |
//! |                                                                        | Deleting a secret |
//! |                                                                        | ...               |
//! +------------------------------------------------------------------------+-------------------+
//!   main part: it scrolls                                                    rail: it stays
//! ```
//!
//! Without a vault the main part holds the form that makes one:
//!
//! ```text
//! +--------------------------------------------------------------------------------------------+
//! | Vault                                                                  [Back to the panes] |
//! +------------------------------------------------------------------------+-------------------+
//! | There is no vault yet.                                                 | How the vault is  |
//! | A vault keeps passwords and passphrases of your SSH profiles           | protected         |
//! | on this machine, sealed under a master password that you               | ...               |
//! | choose here.                                                           |                   |
//! |                                                                        | The master        |
//! | Master password  [                    ]                                | password          |
//! |                  At least 12 characters.                               | ...               |
//! | The same again   [                    ]                                |                   |
//! |                                                                        | Kept in           |
//! |                  [Set up the vault]                                    | /home/../vault    |
//! |                                                                        | ...               |
//! +------------------------------------------------------------------------+-------------------+
//! ```
//!
//! - **The band** holds the name of the page and, last, the way back. While
//!   the vault is open it holds the action that locks it as well: in the
//!   band it is at hand however far the list is scrolled.
//! - **The state** is the first row of the main part, heavier than
//!   everything around it: it is the one loud thing on the page, because it
//!   is what the operator has to tell at a glance. It is told by its words
//!   and their weight. The marks of agents are not used for it: a tick on
//!   an open vault or a cross on a locked one would say "good" and "bad"
//!   about two states that are neither.
//! - **Without a vault** one sentence says what a vault is for, and under
//!   it stand the two fields for a new master password and the action that
//!   sets the vault up. The rule for a master password stands under its
//!   field from the start, before anybody fails it.
//! - **A locked vault** has one field and the action that opens it behind
//!   the field, and under them the list.
//! - **An open vault** has the list and nothing to type.
//! - **The list** is a table with the names of its columns above it. A row
//!   ends with the action that deletes its secret. A name is never cut
//!   short: it takes another line in its cell. Of a profile the owner knows
//!   nothing of any more the row says so in Mimir's own, dimmer words, and
//!   names the id the secret is kept under, so that two such rows can be
//!   told apart.
//! - **What is wrong** is said in a sentence at the field it is about, as
//!   bright as text that is read, with a bar at the edge of that row. A
//!   problem is told by its place and its words, not by a colour: red is
//!   the lamp of an agent that failed. What the core refused for a reason
//!   the page is not told stands right under the band, with the mark of
//!   what failed, and says no more than that it did not work.
//! - **While the owner has not answered** a request to set the vault up or
//!   to open it, what goes on stands where the action stood, with the mark
//!   of work that goes on. There is nothing to press a second time.
//! - **The notes** stand in the rail, or under the content in a window too
//!   narrow for both: how the vault is protected, that the master password
//!   is kept nowhere and cannot be recovered, where the vault is on disk,
//!   and that deleting needs no open vault. What follows from a forgotten
//!   master password is as bright as text that is read: it is the one note
//!   nobody should find out by trying.
//!
//! # Deleting
//!
//! Deleting asks in place, where the action of the row was, in room the
//! row keeps for the question, so that nothing moves. The keyboard goes to
//! the answer that changes nothing: Enter twice is no way to delete a
//! secret. The question is about a secret, not about a place in the list,
//! and it lives as long as the keyboard is on one of its answers.
//!
//! # The keyboard
//!
//! Every control is a *stop*. Building the page puts the stops into the
//! order in which they are read, and Tab walks exactly that order: the
//! band, then the fields and their action, then the actions of the rows.
//! Enter and Space press the action with the keyboard, which has its frame
//! in the colour of text; a field has its brighter border. In a field
//! Enter does what the action beside or under the fields does. In the
//! first field of a new vault it goes on to the second while that is still
//! empty.
//!
//! The keyboard is not left on the page itself. When it arrives there, it
//! goes into the field of the master password where one is shown, because
//! typing it is what the page is opened for; otherwise it goes to the way
//! back, never to an action that changes something. If the state of the
//! vault becomes known or changes while the keyboard is still where the
//! page put it, the page takes it on to where it would arrive now: whoever
//! opens the page before the core has answered still ends up in the field.
//! A keyboard the user has moved is left where it is.
//!
//! The up and down arrow keys, Page Up, Page Down, Home and End scroll the
//! main part, and the rail with it where the window is too low for the
//! notes. They do not scroll while a field has the keyboard. Escape leaves
//! the page from anywhere, also from an open question, and sends nothing
//! else.
//!
//! Like the other pages this one sets no background of its own behind its
//! content or its notes: a cleared window is black already, and with
//! software rendering every painted area costs time on each key press. The
//! band, the buttons and the fields are small.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

use gpui::{
    actions, div, point, prelude::*, px, rgb, AnyElement, App, Context, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, MouseDownEvent, ScrollHandle,
    Stateful, Subscription, Window,
};
use mimir_proto::{SecretSlot, SecretText, VaultStatus};
use rust_i18n::t;

use crate::ai_page::as_data;
use crate::page::{self, Tone};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    AgentState, INDENT, LINE, MONO_FONT, PAD, PAD_SMALL, ROW_HEIGHT, SURFACE_RAISED, TEXT,
    TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE,
};

actions!(
    vault_page,
    [
        /// Goes back to the panes.
        Close,
        /// Gives the keyboard to the next control.
        FocusNext,
        /// Gives the keyboard to the one before.
        FocusPrevious,
        /// Does what a click on the action with the keyboard does.
        Press,
        /// Scrolls the page up by a few lines.
        ScrollUp,
        /// Scrolls the page down by a few lines.
        ScrollDown,
        /// Scrolls the page up by what the window shows of it.
        PageUp,
        /// Scrolls the page down by what the window shows of it.
        PageDown,
        /// Scrolls to the top of the page.
        ScrollToTop,
        /// Scrolls to the end of the page.
        ScrollToBottom,
    ]
);

const KEY_CONTEXT: &str = "VaultPage";
/// An action: Enter and Space press it.
const CONTROL_CONTEXT: &str = "VaultControl";

/// The fewest characters a new master password may have. The core keeps to
/// the same number and is the one that refuses; the page says the rule
/// before anybody fails it.
pub const MIN_MASTER: usize = 12;

/// How thick the frame of an action is, as [`page::button_look`] sets it.
const OUTLINE: f32 = 1.;
/// Above and below one line of text, so that it is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
/// Above and below a row of the list, so that the frames of the actions of
/// two rows do not touch.
const ROW_GAP: f32 = PAD_SMALL / 2.;
/// One cell of the terminal's type: half a step of indentation.
const CELL: f32 = INDENT / 2.;
/// The first column of the form, with the names of the fields: 20 cells.
const LABEL_COLUMN: f32 = INDENT * 10.;
/// How wide a field gets at most: 48 cells. Fields do not stretch across a
/// wide window.
const FIELD_WIDTH: f32 = INDENT * 24.;
/// How wide a sentence gets at most where it stands in the main part: about
/// 70 characters.
const PROSE_WIDTH: f32 = INDENT * 32.;
/// The column with the profile a secret belongs to: 24 cells. A longer
/// name takes another line. No wider, so that a row with its question
/// still has room on one line in a narrow window, in German too, where
/// the question is the longer one.
const PROFILE_COLUMN: f32 = INDENT * 12.;
/// The column that says which secret of the profile it is: 16 cells.
const SECRET_COLUMN: f32 = INDENT * 8.;
/// The bar beside a field that has a problem.
const PROBLEM_BAR: f32 = 2.;
/// How far an arrow key scrolls.
const SCROLL_STEP: f32 = 3. * ROW_HEIGHT;

/// Registers the key bindings of the page and of its fields. They only
/// apply while the page has the keyboard, so Escape in a pane stays input
/// for its program.
pub fn init(cx: &mut App) {
    text_field::init(cx);
    cx.bind_keys([
        // In a field Escape and Enter are the field's own; the page takes
        // them from there (see `VaultPage::field_cancelled`).
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        // Not bound for the page as a whole: a master password may hold
        // spaces.
        KeyBinding::new("enter", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("space", Press, Some(CONTROL_CONTEXT)),
        // In a field Home and End are the field's own, and the others do
        // nothing there (see `VaultPage::reads`).
        KeyBinding::new("up", ScrollUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", ScrollDown, Some(KEY_CONTEXT)),
        KeyBinding::new("pageup", PageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("pagedown", PageDown, Some(KEY_CONTEXT)),
        KeyBinding::new("home", ScrollToTop, Some(KEY_CONTEXT)),
        KeyBinding::new("end", ScrollToBottom, Some(KEY_CONTEXT)),
    ]);
}

/// What the page shows, as its owner knows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VaultView {
    /// Whether the vault can be used. `None`: not known yet, the owner has
    /// asked and has no answer.
    pub status: Option<VaultStatus>,
    /// The secrets that are kept, in the order they are shown.
    pub kept: Vec<KeptRow>,
    /// The directory of the vault, if the program has one.
    pub directory: Option<PathBuf>,
}

/// A secret that is kept, as the owner knows it. Never the secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptRow {
    /// The id of the profile.
    pub profile: String,
    /// What the profile is called; `None` if the owner knows no such
    /// profile.
    pub name: Option<String>,
    pub slot: SecretSlot,
}

/// Why the last thing the user asked for did not happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultRefusal {
    /// This is not the master password.
    Wrong,
    /// The core refused for another reason; the page says that it did not
    /// work and nothing more specific.
    Failed,
}

/// What the page asks of its owner.
#[derive(Clone, PartialEq, Eq)]
pub enum VaultPageEvent {
    /// The user wants back to the panes.
    Closed,
    /// Make the vault with this master password.
    SetUpRequested(SecretText),
    /// Open the vault with this master password.
    UnlockRequested(SecretText),
    /// Lock the vault.
    LockRequested,
    /// Delete this secret. The user was asked and said yes.
    ForgetRequested { profile: String, slot: SecretSlot },
}

/// An event may carry a master password: printing it says that there is
/// one and shows nothing of it, whatever the type inside would print.
impl fmt::Debug for VaultPageEvent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => formatter.write_str("Closed"),
            Self::SetUpRequested(_) => formatter.write_str("SetUpRequested(\u{2026})"),
            Self::UnlockRequested(_) => formatter.write_str("UnlockRequested(\u{2026})"),
            Self::LockRequested => formatter.write_str("LockRequested"),
            Self::ForgetRequested { profile, slot } => formatter
                .debug_struct("ForgetRequested")
                .field("profile", profile)
                .field("slot", slot)
                .finish(),
        }
    }
}

/// A row of the list as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptLine {
    /// What stands for the profile: its name as given, or that the profile
    /// is gone.
    pub profile: String,
    /// The id of the profile, shown under those words where the owner
    /// knows no profile of that id.
    pub id: Option<String>,
    /// Which secret of the profile it is, in words.
    pub secret: String,
    /// Whether the owner knows the profile.
    pub known: bool,
    /// Whether the row asks if the secret is really to be deleted.
    pub asks_delete: bool,
}

/// The state of the vault in one sentence: whether there is one, and
/// whether it is open.
pub fn state_text(status: Option<VaultStatus>) -> String {
    match status {
        None => t!("vault.state_unknown").into_owned(),
        Some(VaultStatus::NotSetUp) => t!("vault.state_not_set_up").into_owned(),
        Some(VaultStatus::Locked) => t!("vault.state_locked").into_owned(),
        Some(VaultStatus::Unlocked) => t!("vault.state_open").into_owned(),
        Some(VaultStatus::Unavailable) => t!("vault.state_unavailable").into_owned(),
    }
}

/// Which secret of a profile, in words: that of its own login, or that of
/// its jump host.
pub fn slot_text(slot: SecretSlot) -> String {
    match slot {
        SecretSlot::Login => t!("vault.slot_login").into_owned(),
        SecretSlot::Jump => t!("vault.slot_jump").into_owned(),
    }
}

/// Where the keyboard can be, in the order of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    /// The action in the band that locks an open vault.
    Lock,
    /// The way back to the panes, the last thing in the band.
    Back,
    /// The field of the master password.
    Master,
    /// The field in which a new master password is typed again.
    Again,
    /// The action that sets the vault up.
    SetUp,
    /// The action that opens the vault.
    Unlock,
    /// The action of a row, by its place: it asks whether to delete.
    Delete(usize),
    /// The answer to the open question that deletes.
    Yes,
    /// The answer that changes nothing.
    No,
}

/// What the page asks before it has a secret deleted: this one? A secret
/// is named by its profile and by which one it is, never counted: the list
/// may change under the question.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Question {
    profile: String,
    slot: SecretSlot,
}

/// An open question, and where the keyboard was when it was asked.
struct Asked {
    question: Question,
    from: Option<Stop>,
}

/// What an action does. A click comes from a listener as old as the last
/// frame: what is done is worked out at the moment of the click.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    Close,
    Lock,
    SetUp,
    Unlock,
    AskDelete(Question),
    Answer { question: Question, yes: bool },
}

/// Why the page says that something is wrong. There is one reason at a
/// time, so the page never says two things at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    /// The user tried to send what the fields cannot be sent with. What
    /// that is, is worked out from the fields for as long as it holds.
    Tried,
    /// The owner said that the core refused.
    Refused(VaultRefusal),
}

/// What the page says is wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Problem {
    /// The new master password has too few characters.
    Short,
    /// The new master password was not typed the same twice.
    Differ,
    /// There is no master password to open the vault with.
    Empty,
    /// This is not the master password of the vault.
    Wrong,
    /// The core refused, and the page is not told why.
    Failed,
}

impl Problem {
    fn text(self) -> String {
        match self {
            Problem::Short => {
                let count = MIN_MASTER;
                t!("vault.problem_short", count = count).into_owned()
            }
            Problem::Differ => t!("vault.problem_differ").into_owned(),
            Problem::Empty => t!("vault.problem_empty").into_owned(),
            Problem::Wrong => t!("vault.wrong").into_owned(),
            Problem::Failed => t!("vault.failed").into_owned(),
        }
    }

    /// The field the problem is about. What the core refused without a
    /// reason is about none: the page does not know that what was typed is
    /// at fault.
    fn field(self) -> Option<Stop> {
        match self {
            Problem::Short | Problem::Empty | Problem::Wrong => Some(Stop::Master),
            Problem::Differ => Some(Stop::Again),
            Problem::Failed => None,
        }
    }
}

struct Button {
    stop: Stop,
    act: Act,
    /// Its name for tests.
    selector: String,
    label: String,
    /// Filled if it is the next step where it stands, framed otherwise.
    tone: Tone,
}

/// The page "Vault". See the module documentation.
pub struct VaultPage {
    view: VaultView,
    /// The field of the master password, and the one in which a new master
    /// password is typed again. The page owns them for as long as it
    /// lives; what they hold never outlives the state it was typed for.
    master: Entity<TextField>,
    again: Entity<TextField>,
    /// Why the page says that something is wrong, if it does.
    said: Option<Said>,
    /// A master password was sent and the owner has not answered: the
    /// request to set the vault up, or the one to open it. Which of the two
    /// follows from the state of the vault.
    sent: bool,
    asked: Option<Asked>,
    /// The focus handles of the stops that are no fields.
    handles: HashMap<Stop, FocusHandle>,
    /// The stops of the frame that is shown, in the order of reading.
    order: Vec<Stop>,
    /// In which block of the main part a stop is, for scrolling to it. A
    /// stop of the band has no place: it is in view wherever the main part
    /// is.
    place: HashMap<Stop, usize>,
    /// How many stops of `order` have a place already, or need none.
    placed: usize,
    /// The stop to bring into view with the next frame.
    reveal: Option<Stop>,
    /// The stop the page itself gave the keyboard to when it arrived, for
    /// as long as the keyboard is still there.
    arrived_at: Option<Stop>,
    /// How far the main part is scrolled. Held here and not by the element,
    /// so that the page is where the user left it when its owner shows it
    /// again.
    scroll: ScrollHandle,
    /// How far the rail is scrolled: not at all, unless the window is too
    /// low for its notes.
    rail_scroll: ScrollHandle,
    /// Whether the frame that is shown has the rail. In a window too narrow
    /// for it the notes are blocks of the main part.
    rail_shown: bool,
    focus_handle: FocusHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<VaultPageEvent> for VaultPage {}

impl VaultPage {
    pub fn new(view: VaultView, cx: &mut Context<Self>) -> Self {
        let (master, master_changes) = masked_field(cx);
        let (again, again_changes) = masked_field(cx);
        Self {
            view,
            master,
            again,
            said: None,
            sent: false,
            asked: None,
            handles: HashMap::new(),
            order: Vec::new(),
            place: HashMap::new(),
            placed: 0,
            reveal: None,
            arrived_at: None,
            scroll: ScrollHandle::new(),
            rail_scroll: ScrollHandle::new(),
            rail_shown: false,
            focus_handle: cx.focus_handle(),
            _subscriptions: [master_changes, again_changes],
        }
    }

    pub fn view(&self) -> &VaultView {
        &self.view
    }

    /// The owner's answer: the state as it is now. Clears what was typed
    /// if the status changed, and any refusal.
    pub fn set_view(&mut self, view: VaultView, cx: &mut Context<Self>) {
        let another_status = self.view.status != view.status;
        self.view = view;
        // Whatever was asked, this is the answer.
        self.sent = false;
        if another_status {
            // What was typed was typed for a vault in another state.
            self.clear_typed(cx);
            self.said = None;
            // Another state is read from its first row.
            self.scroll.set_offset(point(px(0.), px(0.)));
        } else if matches!(self.said, Some(Said::Refused(_))) {
            self.said = None;
        }
        // A question about a secret that is gone is gone with it.
        let gone = self
            .asked
            .as_ref()
            .is_some_and(|asked| !self.lists() || self.row_of(&asked.question).is_none());
        if gone {
            self.asked = None;
        }
        cx.notify();
    }

    /// The owner's answer to a request that was refused.
    pub fn refuse(&mut self, refusal: VaultRefusal, cx: &mut Context<Self>) {
        // The request is answered: its action is there again. The field
        // was emptied when the master password left the page, and the
        // keyboard was put into it then; what was typed since stays.
        self.sent = false;
        self.said = Some(Said::Refused(refusal));
        cx.notify();
    }

    /// The sentence in the first row of the page: whether there is a vault
    /// and whether it is open.
    pub fn state(&self) -> String {
        state_text(self.view.status)
    }

    /// The rows of the list as they are shown. None where the page shows
    /// no list: without a vault, and while its state is not known.
    pub fn lines(&self) -> Vec<KeptLine> {
        if !self.lists() {
            return Vec::new();
        }
        let asked = self
            .asked
            .as_ref()
            .and_then(|asked| self.row_of(&asked.question));
        self.view
            .kept
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let named = row.name.as_deref().filter(|name| !name.trim().is_empty());
                let (profile, id) = match (named, &row.name) {
                    // As given: it is the user's own word for the profile.
                    (Some(name), _) => (name.to_owned(), None),
                    // A profile without a name to show is still there: its
                    // id stands for it.
                    (None, Some(_)) => (as_data(&row.profile), None),
                    (None, None) => (
                        t!("vault.profile_gone").into_owned(),
                        Some(as_data(&row.profile)),
                    ),
                };
                KeptLine {
                    profile,
                    id,
                    secret: slot_text(row.slot),
                    known: row.name.is_some(),
                    asks_delete: asked == Some(index),
                }
            })
            .collect()
    }

    /// What the page says is wrong, if it says so: the sentence it shows.
    pub fn problem(&self, cx: &App) -> Option<String> {
        self.current_problem(cx).map(Problem::text)
    }

    /// How many characters the two fields hold: the master password, and
    /// the same again. This is all the page hands out of what is typed.
    pub fn typed(&self, cx: &App) -> [usize; 2] {
        [&self.master, &self.again].map(|field| field.read(cx).text().chars().count())
    }

    /// Whether the state of the vault has a list of what is kept.
    fn lists(&self) -> bool {
        matches!(
            self.view.status,
            Some(VaultStatus::Locked | VaultStatus::Unlocked)
        )
    }

    /// The place of the secret a question is about, if it is kept.
    fn row_of(&self, question: &Question) -> Option<usize> {
        self.view
            .kept
            .iter()
            .position(|row| row.profile == question.profile && row.slot == question.slot)
    }

    /// What keeps the fields from being sent as they are, if anything.
    fn typed_problem(&self, cx: &App) -> Option<Problem> {
        let master = self.master.read(cx).text();
        match self.view.status {
            Some(VaultStatus::NotSetUp) => {
                // Characters, as the core counts them.
                if master.chars().count() < MIN_MASTER {
                    Some(Problem::Short)
                } else if master != self.again.read(cx).text() {
                    Some(Problem::Differ)
                } else {
                    None
                }
            }
            // Any master password may be tried: the rule is for a new one.
            Some(VaultStatus::Locked) => master.is_empty().then_some(Problem::Empty),
            _ => None,
        }
    }

    /// What the page says is wrong right now.
    fn current_problem(&self, cx: &App) -> Option<Problem> {
        match self.said? {
            Said::Tried => self.typed_problem(cx),
            Said::Refused(VaultRefusal::Wrong) => Some(Problem::Wrong),
            Said::Refused(VaultRefusal::Failed) => Some(Problem::Failed),
        }
    }

    /// The field a problem is said at, if the page shows that field. A
    /// problem without such a field is said under the band.
    fn field_of(&self, problem: Problem) -> Option<Stop> {
        let field = problem.field()?;
        let shown = match self.view.status {
            Some(VaultStatus::NotSetUp) => true,
            Some(VaultStatus::Locked) => field == Stop::Master,
            _ => false,
        };
        shown.then_some(field)
    }

    /// A field tells that its text is another one.
    fn typed_changed(&mut self, cx: &mut Context<Self>) {
        // That it is not the master password was said of what the field
        // held then.
        if self.said == Some(Said::Refused(VaultRefusal::Wrong)) {
            self.said = None;
        }
        cx.notify();
    }

    /// Empties both fields, also the one that is not shown.
    fn clear_typed(&self, cx: &mut Context<Self>) {
        for field in [&self.master, &self.again] {
            // The fields do not tell of a text they were given.
            field.update(cx, |field, cx| field.set_text("", cx));
        }
    }

    /// The master password on its way to the owner. The fields are empty
    /// from here on.
    fn take_master(&self, cx: &mut Context<Self>) -> SecretText {
        let master = SecretText::new(self.master.read(cx).text().to_owned());
        self.clear_typed(cx);
        master
    }

    /// The action that sets the vault up: sends the master password once
    /// it is long enough and typed the same twice. Else nothing is sent,
    /// and the page says which of the two it is at the field it is about.
    fn set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The click may be older than the state, and a request that is not
        // answered is not sent again.
        if self.view.status != Some(VaultStatus::NotSetUp) || self.sent {
            return;
        }
        match self.typed_problem(cx) {
            Some(problem) => {
                self.said = Some(Said::Tried);
                let at = problem.field().unwrap_or(Stop::Master);
                if at == Stop::Again {
                    // It is typed again as a whole: typing replaces it.
                    self.again.update(cx, |field, cx| field.select_all(cx));
                }
                self.focus_stop(at, window, cx);
            }
            None => {
                let master = self.take_master(cx);
                self.said = None;
                self.sent = true;
                cx.emit(VaultPageEvent::SetUpRequested(master));
                // The action makes room for what goes on: the keyboard is
                // not left on it.
                self.focus_stop(Stop::Master, window, cx);
            }
        }
        cx.notify();
    }

    /// The action that opens the vault: sends what the field holds. An
    /// empty field is not sent.
    fn unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view.status != Some(VaultStatus::Locked) || self.sent {
            return;
        }
        if self.typed_problem(cx).is_some() {
            self.said = Some(Said::Tried);
        } else {
            let master = self.take_master(cx);
            self.said = None;
            self.sent = true;
            cx.emit(VaultPageEvent::UnlockRequested(master));
        }
        // Either way the next thing is typed: after a master password that
        // was wrong, the keyboard is where the next one goes.
        self.focus_stop(Stop::Master, window, cx);
    }

    /// The action in the band of an open vault.
    fn lock(&mut self, cx: &mut Context<Self>) {
        if self.view.status != Some(VaultStatus::Unlocked) {
            return;
        }
        self.asked = None;
        self.said = None;
        // The vault is open until the owner says otherwise.
        cx.emit(VaultPageEvent::LockRequested);
    }

    /// Leaves the page and sends nothing else. What was typed, an open
    /// question and what the page said was wrong do not stay behind on a
    /// page that is not shown.
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.clear_typed(cx);
        self.asked = None;
        self.said = None;
        // A request the owner never answered does not keep the action away
        // from whoever comes back.
        self.sent = false;
        // Where the keyboard goes from here is up to the owner.
        cx.emit(VaultPageEvent::Closed);
        cx.notify();
    }

    /// Asks in place. The keyboard goes to the answer that changes
    /// nothing.
    fn ask(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.focused_stop(window, cx);
        self.asked = Some(Asked { question, from });
        self.focus_stop(Stop::No, window, cx);
    }

    /// An answer to a question. It counts only for the question that is
    /// open now: the button may be older than that.
    fn answer(
        &mut self,
        question: Question,
        yes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(asked) = self.asked.take_if(|asked| asked.question == question) else {
            return;
        };
        if !yes {
            // Back to where the question was asked from.
            match asked.from {
                Some(stop) => self.focus_stop(stop, window, cx),
                None => self.focus_handle.focus(window, cx),
            }
            return;
        }
        let Some(row) = self.row_of(&asked.question) else {
            return;
        };
        let Question { profile, slot } = asked.question;
        self.said = None;
        cx.emit(VaultPageEvent::ForgetRequested { profile, slot });
        // The row is there until the owner takes it away.
        self.focus_stop(Stop::Delete(row), window, cx);
    }

    /// The field of a stop, if the stop is one.
    fn field(&self, stop: Stop) -> Option<&Entity<TextField>> {
        match stop {
            Stop::Master => Some(&self.master),
            Stop::Again => Some(&self.again),
            _ => None,
        }
    }

    /// The focus handle of a stop. The fields have their own.
    fn handle(&mut self, stop: Stop, cx: &mut Context<Self>) -> FocusHandle {
        if let Some(field) = self.field(stop) {
            return field.focus_handle(cx);
        }
        self.handles
            .entry(stop)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// The focus handle of a stop that is being built: the stop takes the
    /// next place in the order of Tab.
    fn stop_handle(&mut self, stop: Stop, cx: &mut Context<Self>) -> FocusHandle {
        self.order.push(stop);
        self.handle(stop, cx)
    }

    fn has_keyboard(&self, stop: Stop, window: &Window, cx: &App) -> bool {
        match self.field(stop) {
            Some(field) => field.focus_handle(cx).is_focused(window),
            None => self
                .handles
                .get(&stop)
                .is_some_and(|handle| handle.is_focused(window)),
        }
    }

    /// The stop of the shown frame that has the keyboard.
    fn focused_stop(&self, window: &Window, cx: &App) -> Option<Stop> {
        self.order
            .iter()
            .copied()
            .find(|stop| self.has_keyboard(*stop, window, cx))
    }

    /// Whether a field has the keyboard, shown or not.
    fn types(&self, window: &Window, cx: &App) -> bool {
        [&self.master, &self.again]
            .into_iter()
            .any(|field| field.focus_handle(cx).is_focused(window))
    }

    /// Whether the keyboard is on something of this page, shown or not.
    fn owns_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle.is_focused(window)
            || self.types(window, cx)
            || self
                .handles
                .values()
                .any(|handle| handle.is_focused(window))
    }

    /// Whether the keys that scroll are for the page: not while a field
    /// has the keyboard. Nothing moves the page under what is being typed.
    fn reads(&self, window: &Window, cx: &App) -> bool {
        !self.types(window, cx)
    }

    /// Gives the keyboard to a stop and brings it into view.
    fn focus_stop(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.handle(stop, cx);
        handle.focus(window, cx);
        self.reveal = Some(stop);
        cx.notify();
    }

    /// Where the keyboard goes when it comes to the page: into the field
    /// of the master password where one is shown, because typing it is
    /// what the page is opened for. Else to the way back and nowhere else:
    /// a stray Enter then leaves the page and changes nothing.
    fn home(&self) -> Option<Stop> {
        [Stop::Master, Stop::Back]
            .into_iter()
            .find(|stop| self.order.contains(stop))
    }

    /// Tab and Shift+Tab: to the next stop or the one before, round the
    /// ends.
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.order.len();
        let at = self
            .focused_stop(window, cx)
            .and_then(|stop| self.order.iter().position(|other| *other == stop));
        let stop = match at {
            Some(at) if forward => self.order[(at + 1) % count],
            Some(at) => self.order[(at + count - 1) % count],
            // On the page itself: as when the keyboard arrives.
            None => match self.home() {
                Some(home) => home,
                None => return,
            },
        };
        if let Some(field) = self.field(stop).cloned() {
            // As everywhere: what a field holds is selected when Tab comes
            // to it, so that typing replaces it.
            field.update(cx, |field, cx| field.select_all(cx));
        }
        self.focus_stop(stop, window, cx);
    }

    /// What the keys that scroll move: the main part, and with it the rail
    /// while there is one. A rail whose notes all fit has nothing to scroll
    /// and stays where it is; one in a window too low for them would keep
    /// its last sentences out of reach of the keyboard.
    fn scrolled(&self) -> impl Iterator<Item = &ScrollHandle> {
        std::iter::once(&self.scroll).chain(self.rail_shown.then_some(&self.rail_scroll))
    }

    /// Scrolls the page down by this much, or up if it is negative.
    fn scroll_by(&mut self, down: f32, cx: &mut Context<Self>) {
        for handle in self.scrolled() {
            let offset = handle.offset();
            // Further down the offset is more negative. The element keeps
            // it within what there is to scroll when it lays the frame out.
            handle.set_offset(point(offset.x, offset.y - px(down)));
        }
        cx.notify();
    }

    /// What Page Up and Page Down scroll by: what the window shows of the
    /// main part, less two rows that stay in view to read on from.
    fn page_step(&self) -> f32 {
        let room = f32::from(self.scroll.bounds().size.height);
        (room - 2. * ROW_HEIGHT).max(ROW_HEIGHT)
    }

    /// An action was used, by a click or by a key.
    fn pressed(&mut self, stop: Stop, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        // The keyboard is where the hand is, unless the owner takes it
        // from here anyway.
        if act != Act::Close {
            self.focus_stop(stop, window, cx);
        }
        match act {
            Act::Close => self.leave(cx),
            Act::Lock => self.lock(cx),
            Act::SetUp => self.set_up(window, cx),
            Act::Unlock => self.unlock(window, cx),
            Act::AskDelete(question) => {
                if self.lists() && self.row_of(&question).is_some() {
                    self.ask(question, window, cx);
                }
            }
            Act::Answer { question, yes } => self.answer(question, yes, window, cx),
        }
        cx.notify();
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        self.leave(cx);
    }

    /// Escape in a field. The field would tell its owner; the page takes
    /// the key on its way there and is left, as from anywhere else.
    fn field_cancelled(
        &mut self,
        _: &text_field::Cancel,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.leave(cx);
    }

    /// Enter in a field does what the action of the fields does, as in any
    /// form.
    fn field_submitted(
        &mut self,
        _: &text_field::Submit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        match self.view.status {
            Some(VaultStatus::NotSetUp) => {
                // From the first field on to the second while that is
                // still empty: nothing is wrong yet, and nothing is said
                // to be. A first field that is too short is told so.
                let goes_on = !self.sent
                    && self.master.focus_handle(cx).is_focused(window)
                    && self.again.read(cx).text().is_empty()
                    && self.master.read(cx).text().chars().count() >= MIN_MASTER;
                if goes_on {
                    self.focus_stop(Stop::Again, window, cx);
                } else {
                    self.set_up(window, cx);
                }
            }
            Some(VaultStatus::Locked) => self.unlock(window, cx),
            _ => {}
        }
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step(true, window, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step(false, window, cx);
    }

    fn scroll_up(&mut self, _: &ScrollUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(-SCROLL_STEP, cx);
        }
    }

    fn scroll_down(&mut self, _: &ScrollDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(SCROLL_STEP, cx);
        }
    }

    fn page_up(&mut self, _: &PageUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(-self.page_step(), cx);
        }
    }

    fn page_down(&mut self, _: &PageDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(self.page_step(), cx);
        }
    }

    fn scroll_to_top(&mut self, _: &ScrollToTop, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            for handle in self.scrolled() {
                handle.set_offset(point(px(0.), px(0.)));
            }
            cx.notify();
        }
    }

    fn scroll_to_bottom(
        &mut self,
        _: &ScrollToBottom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reads(window, cx) {
            for handle in self.scrolled() {
                handle.scroll_to_bottom();
            }
            cx.notify();
        }
    }

    /// A question whose answers lost the keyboard is taken back: the user
    /// has moved on.
    fn settle_question(&mut self, window: &Window) {
        if self.asked.is_none() {
            return;
        }
        let on_answer = [Stop::Yes, Stop::No].iter().any(|stop| {
            self.handles
                .get(stop)
                .is_some_and(|handle| handle.is_focused(window))
        });
        if !on_answer {
            self.asked = None;
        }
    }

    /// Runs when the frame is built and its stops are known: brings a stop
    /// into view, and sees to it that the keyboard is on a stop that is
    /// shown if it is on this page at all.
    fn settle_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(stop) = self.reveal.take() {
            self.bring_into_view(stop);
        }
        // The page moves the keyboard only while it has it.
        if !self.owns_keyboard(window, cx) {
            self.arrived_at = None;
            return;
        }
        let focused = self.focused_stop(window, cx);
        let home = self.home();
        // The keyboard is where the page itself put it, and the vault is in
        // a state with another place for it now: the state was not known
        // when the keyboard arrived, or it changed under a user who has not
        // moved since. The page takes the keyboard on, as if it arrived.
        let follows = focused.is_some() && focused == self.arrived_at && focused != home;
        if focused.is_some() && !follows {
            // On a stop that is shown. Once the user has moved the
            // keyboard, it is theirs to place.
            if focused != self.arrived_at {
                self.arrived_at = None;
            }
            return;
        }
        // On the page itself, on something that is gone, or to be taken on.
        let Some(home) = home else {
            return;
        };
        self.arrived_at = Some(home);
        self.bring_into_view(home);
        let handle = self.handle(home, cx);
        // Not now: the frame is half built with the keyboard where it was.
        // Moving it afterwards draws one more frame with it in its place.
        window.defer(cx, move |window, cx| handle.focus(window, cx));
    }

    /// Scrolls the main part as little as it takes to show the block a stop
    /// is in. The scroll handle does that while the frame is laid out.
    fn bring_into_view(&self, stop: Stop) {
        match self.place.get(&stop).copied() {
            // The first block says in which state the vault is, and the
            // first stop of the main part is in the block after it: with
            // either the main part is at its very top, so that the state is
            // read with what stands under it.
            Some(0 | 1) => self.scroll.set_offset(point(px(0.), px(0.))),
            Some(block) => self.scroll.scroll_to_item(block),
            // A stop of the band: it is in view already.
            None => {}
        }
    }

    /// Adds a block to the main part. The stops built since the last block
    /// are in this one.
    fn push(&mut self, blocks: &mut Vec<AnyElement>, block: impl IntoElement) {
        let index = blocks.len();
        for stop in &self.order[self.placed..] {
            self.place.insert(*stop, index);
        }
        self.placed = self.order.len();
        blocks.push(block.into_any_element());
    }

    /// An action. It takes the keyboard and its place in the order of Tab.
    fn button(&mut self, button: Button, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let Button {
            stop,
            act,
            selector,
            label,
            tone,
        } = button;
        let handle = self.stop_handle(stop, cx);
        let name = selector.clone();
        let clicked = act.clone();
        let action = div()
            .id(selector)
            .debug_selector(move || name)
            .track_focus(&handle)
            .key_context(CONTROL_CONTEXT)
            .on_action(cx.listener(move |this, _: &Press, window, cx| {
                this.pressed(stop, act.clone(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The page says where the keyboard goes, and what lies
                    // under the button does not hear of the click.
                    window.prevent_default();
                    cx.stop_propagation();
                    // The second click of a double click is no second wish.
                    if event.click_count <= 1 {
                        this.pressed(stop, clicked.clone(), window, cx);
                    }
                }),
            );
        page::button_look(action, tone, handle.is_focused(window))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(label)
    }

    /// The cell of a field: the field in the width it may take. Takes the
    /// field's place in the order of Tab.
    fn field_cell(&mut self, stop: Stop) -> Div {
        self.order.push(stop);
        let (field, selector) = match stop {
            Stop::Again => (self.again.clone(), "vault-master-again"),
            _ => (self.master.clone(), "vault-master"),
        };
        div()
            .debug_selector(move || selector.into())
            .flex_1()
            .min_w_0()
            .max_w(px(FIELD_WIDTH))
            .child(field)
    }

    /// The band: the name of the page, and at its right end what can be
    /// done with the vault as a whole, the way back last.
    fn band(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        // Only an open vault can be locked.
        let lock = if self.view.status == Some(VaultStatus::Unlocked) {
            Some(self.button(
                Button {
                    stop: Stop::Lock,
                    act: Act::Lock,
                    selector: "vault-lock".into(),
                    label: t!("vault.lock").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            ))
        } else {
            None
        };
        let back = self.button(
            Button {
                stop: Stop::Back,
                act: Act::Close,
                selector: "vault-back".into(),
                label: t!("vault.back").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        // The band does not scroll: its stops are in view wherever the main
        // part is, and no block of the main part is theirs.
        self.placed = self.order.len();
        let title = page::band_title(t!("vault.title").into_owned())
            .debug_selector(|| "vault-title".into());
        page::band()
            .debug_selector(|| "vault-band".into())
            .child(title)
            .children(lock)
            .child(back)
    }

    /// The first row of the main part: whether there is a vault, and
    /// whether it is open. It is the one loud thing on the page, told by
    /// its words and their weight.
    fn state_line(&self) -> Div {
        let line = div()
            .debug_selector(|| "vault-state".into())
            .py(px(ROW_INSET));
        match self.view.status {
            // No state yet: the mark of work that goes on, and no weight.
            None => line
                .flex()
                .gap(px(PAD_SMALL))
                .child(AgentState::Working.mark())
                .child(self.state()),
            Some(_) => line
                .text_color(rgb(TEXT))
                .font_weight(FontWeight::BOLD)
                .child(self.state()),
        }
    }

    /// The state alone, where there is nothing else to say under it.
    fn state_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let state = self.state_line();
        self.push(blocks, block().child(state));
    }

    /// The action of the fields, or what goes on in its place while the
    /// owner has not answered the request it sent.
    fn field_action(&mut self, stop: Stop, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (act, selector, label, going_on) = match stop {
            Stop::SetUp => (
                Act::SetUp,
                "vault-set-up",
                t!("vault.set_up").into_owned(),
                t!("vault.setting_up").into_owned(),
            ),
            _ => (
                Act::Unlock,
                "vault-unlock",
                t!("vault.unlock").into_owned(),
                t!("vault.unlocking").into_owned(),
            ),
        };
        if self.sent {
            return working(going_on).into_any_element();
        }
        self.button(
            Button {
                stop,
                act,
                selector: selector.into(),
                label,
                tone: Tone::Primary,
            },
            window,
            cx,
        )
        .into_any_element()
    }

    /// No vault yet: what a vault is for, the two fields for a new master
    /// password, and the action that sets the vault up.
    fn set_up_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let intro = said(t!("vault.intro").into_owned()).debug_selector(|| "vault-intro".into());
        let head = block()
            .flex()
            .flex_col()
            .gap(px(PAD_SMALL))
            .child(self.state_line())
            .child(intro);
        self.push(blocks, head);

        let at = problem.and_then(|problem| self.field_of(problem));
        // The rule is said before anybody fails it. A master password that
        // fails it is told so in the place of the rule, in brighter words.
        let count = MIN_MASTER;
        let under_master = match problem.filter(|_| at == Some(Stop::Master)) {
            Some(problem) => problem_line(problem.text()),
            None => div()
                .debug_selector(|| "vault-rule".into())
                .py(px(ROW_INSET))
                .child(t!("vault.master_rule", count = count).into_owned()),
        };
        let master = self.field_cell(Stop::Master);
        let row = field_row(
            t!("vault.master").into_owned(),
            master,
            None,
            Some(under_master),
            at == Some(Stop::Master),
        );
        self.push(blocks, row.mt(px(PAD)));

        let under_again = problem
            .filter(|_| at == Some(Stop::Again))
            .map(|problem| problem_line(problem.text()));
        let again = self.field_cell(Stop::Again);
        let row = field_row(
            t!("vault.master_again").into_owned(),
            again,
            None,
            under_again,
            at == Some(Stop::Again),
        );
        self.push(blocks, row.mt(px(PAD_SMALL)));

        let action = self.field_action(Stop::SetUp, window, cx);
        self.push(blocks, beside_labels(action).mt(px(PAD)));
    }

    /// A locked vault: the field of the master password with the action
    /// that opens the vault behind it.
    fn unlock_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.state_block(blocks);
        let at = problem.and_then(|problem| self.field_of(problem));
        let under = problem
            .filter(|_| at == Some(Stop::Master))
            .map(|problem| problem_line(problem.text()));
        let master = self.field_cell(Stop::Master);
        let action = self.field_action(Stop::Unlock, window, cx);
        let row = field_row(
            t!("vault.master").into_owned(),
            master,
            Some(action),
            under,
            at == Some(Stop::Master),
        );
        self.push(blocks, row.mt(px(PAD)));
    }

    /// The list of what is kept: its name on a rule, the names of the
    /// columns and a row for each secret, or the sentence that says that
    /// nothing is kept.
    fn kept_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let title = page::section(t!("vault.kept_title").into_owned());
        let head = block().debug_selector(|| "vault-kept".into()).child(title);
        self.push(blocks, head);

        let lines = self.lines();
        if lines.is_empty() {
            // An empty list says what would be in it.
            let empty =
                said(t!("vault.empty").into_owned()).debug_selector(|| "vault-empty".into());
            self.push(blocks, block().mt(px(PAD_SMALL)).child(empty));
            return;
        }
        self.push(blocks, column_heads());
        // A row is the same row while it offers to delete and while it
        // asks: it keeps room for the wider of the two.
        let room = actions_width();
        let questions: Vec<Question> = self
            .view
            .kept
            .iter()
            .map(|row| Question {
                profile: row.profile.clone(),
                slot: row.slot,
            })
            .collect();
        for (index, (line, question)) in lines.iter().zip(questions).enumerate() {
            let row = self.row(index, line, question, room, window, cx);
            self.push(blocks, row);
        }
    }

    /// One row of the list: the profile, which of its secrets it is, and
    /// the action that deletes it or the question whether to.
    fn row(
        &mut self,
        index: usize,
        line: &KeptLine,
        question: Question,
        room: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let actions = div()
            .min_w(px(room))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(PAD_SMALL));
        let actions = if line.asks_delete {
            actions.child(self.question(index, question, window, cx))
        } else {
            actions.child(self.button(
                Button {
                    stop: Stop::Delete(index),
                    act: Act::AskDelete(question),
                    selector: format!("vault-delete-{index}"),
                    label: t!("vault.delete").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            ))
        };

        // A name is the user's own and as bright as text that is read.
        // That a profile is gone are Mimir's words: they are dimmer, so
        // that no profile can pose as gone by its name.
        let name = div()
            .text_color(rgb(if line.known { TEXT } else { TEXT_MUTED }))
            .child(line.profile.clone());
        let id = line
            .id
            .clone()
            .map(|id| div().text_color(rgb(TEXT_FAINT)).child(id));
        // A cell takes another line rather than cut a name short.
        let profile = page::cell(PROFILE_COLUMN)
            .debug_selector(move || format!("vault-profile-{index}"))
            .py(px(ROW_INSET))
            .flex()
            .flex_col()
            .child(name)
            .children(id);
        let secret = page::cell(SECRET_COLUMN)
            .debug_selector(move || format!("vault-secret-{index}"))
            .py(px(ROW_INSET))
            .child(line.secret.clone());
        // Where the main part is too narrow for all of it, the action goes
        // to another line, the way a word does.
        block()
            .debug_selector(move || format!("vault-row-{index}"))
            .py(px(ROW_GAP))
            .flex()
            .flex_wrap()
            .items_start()
            .gap_x(px(PAD))
            .child(profile)
            .child(secret)
            .child(actions)
    }

    /// The question of a row, in the place of its action: what is asked,
    /// the answer that deletes and the answer that changes nothing. The
    /// answer that changes nothing is the one that stands out.
    fn question(
        &mut self,
        index: usize,
        question: Question,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let yes = self.button(
            Button {
                stop: Stop::Yes,
                act: Act::Answer {
                    question: question.clone(),
                    yes: true,
                },
                selector: format!("vault-delete-yes-{index}"),
                label: t!("vault.delete").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        let no = self.button(
            Button {
                stop: Stop::No,
                act: Act::Answer {
                    question,
                    yes: false,
                },
                selector: format!("vault-delete-no-{index}"),
                label: t!("vault.keep").into_owned(),
                tone: Tone::Primary,
            },
            window,
            cx,
        );
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(PAD_SMALL))
            .child(
                // Where a row is too narrow for all of it, the words give
                // way and the answers stay.
                div()
                    .min_w_0()
                    .truncate()
                    .pr(px(PAD_SMALL))
                    .text_color(rgb(TEXT))
                    .child(t!("vault.delete_question").into_owned()),
            )
            .child(yes)
            .child(no)
    }

    /// Why there is no vault in this run. There is nothing to type and no
    /// list.
    fn unavailable_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let reason = said(t!("vault.unavailable").into_owned())
            .debug_selector(|| "vault-unavailable".into());
        let none = block()
            .flex()
            .flex_col()
            .gap(px(PAD_SMALL))
            .child(self.state_line())
            .child(reason);
        self.push(blocks, none);
    }

    /// The notes of the page in the order they are read: how the vault is
    /// protected, what a forgotten master password means, where the vault
    /// is on disk, and that deleting needs no open vault. They stand in the
    /// rail, or under the content in a window too narrow for both.
    fn notes(&self) -> Vec<Div> {
        let protection = note_block()
            .debug_selector(|| "vault-note-protection".into())
            .child(page::note_title(
                t!("vault.note_protection_title").into_owned(),
            ))
            .child(page::note(t!("vault.note_protection").into_owned()));

        // Nobody should find this out by trying: it is as bright as text
        // that is read.
        let master = note_block()
            .debug_selector(|| "vault-note-master".into())
            .child(page::note_title(t!("vault.note_master_title").into_owned()))
            .child(page::note(t!("vault.note_master").into_owned()).text_color(rgb(TEXT)));

        // A run without a place for a vault says so, the way an empty list
        // says that it is empty.
        let (path, colour) = match &self.view.directory {
            Some(path) => (path.display().to_string(), TEXT),
            None => (t!("vault.directory_none").into_owned(), TEXT_FAINT),
        };
        // The path is literal: it stands in the terminal's typeface, on as
        // many lines as it takes, and is never cut short.
        let directory = note_block()
            .debug_selector(|| "vault-directory".into())
            .child(page::note_title(t!("vault.directory").into_owned()))
            .child(div().flex_none().text_color(rgb(colour)).child(path));
        // What the files are is said of files that are somewhere.
        let files = self.view.directory.as_ref().map(|_| {
            page::note(t!("vault.note_files").into_owned()).debug_selector(|| "vault-files".into())
        });
        let disk = note_block().child(directory).children(files);

        let delete = note_block()
            .debug_selector(|| "vault-note-delete".into())
            .child(page::note_title(t!("vault.note_delete_title").into_owned()))
            .child(page::note(t!("vault.note_delete").into_owned()));

        vec![protection, master, disk, delete]
    }

    /// The notes as the last blocks of the main part, behind a rule: where
    /// they stand in a window too narrow for the rail.
    fn note_blocks(&mut self, blocks: &mut Vec<AnyElement>, notes: Vec<Div>) {
        self.push(blocks, block().mt(px(2. * PAD)).child(page::rule()));
        for note in notes {
            let note = note.max_w(px(PROSE_WIDTH));
            self.push(blocks, block().mt(px(2. * PAD)).child(note));
        }
    }

    /// The notes in the rail beside the main part. The rail scrolls if the
    /// window is too low for them: no sentence is lost in a low window.
    fn rail(&self, notes: Vec<Div>) -> Stateful<Div> {
        // The rail keeps a small gap between its children; a note is set
        // apart from the one before it by as much again.
        let notes = notes
            .into_iter()
            .enumerate()
            .map(|(index, note)| note.when(index > 0, |note| note.mt(px(PAD))));
        page::rail()
            .id("vault-rail")
            .debug_selector(|| "vault-rail".into())
            .overflow_y_scroll()
            .track_scroll(&self.rail_scroll)
            .children(notes)
    }
}

/// A masked field, and the subscription that tells the page of every key
/// typed into it.
fn masked_field(cx: &mut Context<VaultPage>) -> (Entity<TextField>, Subscription) {
    let field = cx.new(|cx| {
        let mut field = TextField::new(cx);
        // One bullet for each character, never copied, never cut, never
        // handed to the input method.
        field.set_masked(true, cx);
        field
    });
    let changes = cx.subscribe(
        &field,
        |this: &mut VaultPage, _, event: &TextFieldEvent, cx| {
            // Enter and Escape are taken on their way to the field.
            if *event == TextFieldEvent::Changed {
                this.typed_changed(cx);
            }
        },
    );
    (field, changes)
}

/// How many cells of the terminal's type a text takes.
fn cells(text: &str) -> usize {
    text.chars().count()
}

/// How wide an action with these words is: the words, the room beside them
/// and the frame, as [`page::button_look`] sets them.
fn action_width(label: &str) -> f32 {
    cells(label) as f32 * CELL + 2. * (PAD + OUTLINE)
}

/// The room every row keeps for its action: enough for the question that
/// can stand there, in steps of [`INDENT`]. So a row is the same row while
/// it asks, and nothing below it moves.
fn actions_width() -> f32 {
    actions_width_in(&rust_i18n::locale())
}

/// The same for the words of a language.
fn actions_width_in(locale: &str) -> f32 {
    // The words with the room behind them, the two answers, and the gaps
    // between the three.
    let question = cells(&crate::text("vault.delete_question", locale)) as f32 * CELL
        + action_width(&crate::text("vault.delete", locale))
        + action_width(&crate::text("vault.keep", locale))
        + 3. * PAD_SMALL;
    INDENT * (question / INDENT).ceil()
}

/// How wide a row of the list is in a language: its two columns, the room
/// it keeps for its action, and the gaps between the three. A main part
/// that is narrower puts the action on a line of its own.
pub fn row_width(locale: &str) -> f32 {
    PROFILE_COLUMN + SECRET_COLUMN + actions_width_in(locale) + 2. * PAD
}

/// A part of the main part that lies directly in it: as wide as the main
/// part, with its content kept away from the edges, and never squeezed when
/// the content is taller than the window. The main part scrolls to such
/// parts.
fn block() -> Div {
    div().flex_none().w_full().px(px(PAD))
}

/// A sentence that stands in the main part: in the typeface of prose, and
/// no wider than can be read.
fn said(text: String) -> Div {
    page::note(text).max_w(px(PROSE_WIDTH))
}

/// A note: its name, and under it what belongs to it.
fn note_block() -> Div {
    div().flex_none().flex().flex_col().gap(px(PAD_SMALL))
}

/// The name of a field, in the first column of the form.
fn label_cell(label: String) -> Div {
    div()
        .w(px(LABEL_COLUMN))
        .flex_none()
        .py(px(ROW_INSET))
        .child(label)
}

/// A field with its name before it. `beside` stands behind the field,
/// `under` right under it. A row that says what is wrong with its field is
/// `marked`.
fn field_row(
    label: String,
    field: Div,
    beside: Option<AnyElement>,
    under: Option<Div>,
    marked: bool,
) -> Div {
    let value = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(PAD))
                .child(field)
                .children(beside),
        )
        .children(under);
    block()
        .relative()
        .flex()
        .items_start()
        .gap(px(PAD))
        .child(label_cell(label))
        .child(value)
        // A bar at the edge marks the field: a problem is told by its
        // place and its words, not by a colour. Red is the lamp of an
        // agent that failed.
        .when(marked, |block| {
            block.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(PROBLEM_BAR))
                    .bg(rgb(TEXT)),
            )
        })
}

/// A block with something in the second column of the form, where the
/// fields are, and nothing before it. What stands there keeps its own
/// width.
fn beside_labels(content: AnyElement) -> Div {
    block()
        .flex()
        .items_start()
        .gap(px(PAD))
        .child(div().w(px(LABEL_COLUMN)).flex_none())
        .child(div().flex_1().min_w_0().flex().child(content))
}

/// What is wrong with a field, right under it: as bright as text that is
/// read.
fn problem_line(text: String) -> Div {
    div()
        .debug_selector(|| "vault-problem".into())
        .py(px(ROW_INSET))
        .text_color(rgb(TEXT))
        .child(text)
}

/// What did not work and no field has to answer for. It stands right under
/// the band and does not scroll: whatever part of the page is in view, it
/// is read. The mark of what failed, and words as bright as text that is
/// read: no colour.
fn notice(text: String) -> Div {
    div()
        .debug_selector(|| "vault-problem".into())
        .flex_none()
        .px(px(PAD))
        .py(px(PAD_SMALL))
        .flex()
        .items_start()
        .gap(px(PAD))
        .border_b_1()
        .border_color(rgb(LINE))
        .text_color(rgb(TEXT))
        .child(div().flex_none().child(AgentState::Failed.mark()))
        .child(div().min_w_0().child(text))
}

/// What goes on where an action stood: a state, not an action. No frame,
/// and the mark of work that goes on, as the row of an agent has it.
fn working(text: String) -> Div {
    div()
        .debug_selector(|| "vault-working".into())
        .h(px(ROW_HEIGHT))
        .flex_none()
        .px(px(PAD + OUTLINE))
        .flex()
        .items_center()
        .gap(px(PAD_SMALL))
        .whitespace_nowrap()
        .text_color(rgb(TEXT))
        .child(AgentState::Working.mark())
        .child(text)
}

/// The names of the columns, above the list. They stand in cells like
/// those of a row, so that each stands above its column.
fn column_heads() -> Div {
    let head = |selector: &'static str, width: f32, name: String| {
        page::cell(width)
            .debug_selector(move || selector.into())
            .child(page::column_head(name))
    };
    block()
        .debug_selector(|| "vault-columns".into())
        .mt(px(PAD_SMALL))
        .flex()
        .gap_x(px(PAD))
        .child(head(
            "vault-head-profile",
            PROFILE_COLUMN,
            t!("vault.column_profile").into_owned(),
        ))
        .child(head(
            "vault-head-secret",
            SECRET_COLUMN,
            t!("vault.column_secret").into_owned(),
        ))
}

impl Focusable for VaultPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for VaultPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle_question(window);
        self.order.clear();
        self.place.clear();
        self.placed = 0;

        // The order of building is the order of reading, and so the order
        // of Tab: the band, then the main part.
        let band = self.band(window, cx);
        let problem = self.current_problem(cx);
        let mut blocks = Vec::new();
        match self.view.status {
            Some(VaultStatus::NotSetUp) => self.set_up_blocks(&mut blocks, problem, window, cx),
            Some(VaultStatus::Locked) => {
                self.unlock_blocks(&mut blocks, problem, window, cx);
                // What is kept can be read while the vault is locked.
                self.kept_blocks(&mut blocks, window, cx);
            }
            Some(VaultStatus::Unlocked) => {
                self.state_block(&mut blocks);
                self.kept_blocks(&mut blocks, window, cx);
            }
            Some(VaultStatus::Unavailable) => self.unavailable_block(&mut blocks),
            // Asked, and no answer yet: nothing is offered that may not be
            // there.
            None => self.state_block(&mut blocks),
        }
        let notes = self.notes();
        self.rail_shown = page::is_wide(window);
        let rail = if self.rail_shown {
            Some(self.rail(notes))
        } else {
            self.note_blocks(&mut blocks, notes);
            None
        };
        self.settle_keyboard(window, cx);
        // A problem that no field of this frame shows is said under the
        // band.
        let under_band = problem
            .filter(|problem| self.field_of(*problem).is_none())
            .map(|problem| notice(problem.text()));

        // Only the main part scrolls, and its blocks are its only children:
        // the scroll handle counts them the way `place` does. Neither it nor
        // the rail sets a background: see the module documentation.
        let main = div()
            .id("vault-main")
            .debug_selector(|| "vault-main".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .max_w(page::main_width())
            .py(px(PAD))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(blocks);
        let below = div().flex_1().min_h_0().flex().child(main).children(rail);

        div()
            .debug_selector(|| "vault-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::scroll_up))
            .on_action(cx.listener(Self::scroll_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::scroll_to_top))
            .on_action(cx.listener(Self::scroll_to_bottom))
            .capture_action(cx.listener(Self::field_cancelled))
            .capture_action(cx.listener(Self::field_submitted))
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                // A click beside the controls leaves the keyboard where it
                // is.
                if this.owns_keyboard(window, cx) {
                    window.prevent_default();
                }
            }))
            .font_family(MONO_FONT)
            .text_size(px(TEXT_SIZE))
            .line_height(px(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            // The band and what is said under it stay where they are.
            .child(band)
            .children(under_band)
            .child(below)
    }
}
