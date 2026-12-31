//! The page "Vault", shown in the place of the panes: whether Mimir has a
//! vault for the passwords and passphrases of SSH profiles, whether it is
//! open, which ways lead into it, and which secrets it keeps.
//!
//! # What the page is for
//!
//! The vault is a directory of sealed files. This page is where the vault
//! is set up, opened and locked, where the user sees which secrets are kept
//! and deletes one, and where the ways into the vault are shown and
//! managed: a hardware key is added, a way is removed, the master password
//! is changed, the vault is deleted. It is the only place where the master
//! password or the PIN of a hardware key is typed. Five rules hold it
//! together.
//!
//! - **It says what is, and nothing that is not.** The first row of the
//!   page says in one sentence whether there is a vault and whether it is
//!   open. The page changes that sentence only when its owner says the
//!   state is another one ([`VaultPage::set_view`]): a click on "Open the
//!   vault" opens nothing here, a click on "Delete" removes no row, and no
//!   way is added to the list before the owner lists it. Nobody is left
//!   believing that something is kept or protected that is not.
//! - **It shows what it is given and decides nothing.** The owner hands
//!   over a [`VaultView`]. What the user wants comes out as a
//!   [`VaultPageEvent`], and what the core refused comes back through
//!   [`VaultPage::refuse`]. The page judges nothing that is typed beyond
//!   what saves a round trip: a field that is empty, two new master
//!   passwords that differ, a name that is not the name shown.
//! - **What is typed leaves the page in one way.** A master password and a
//!   PIN are typed into masked fields, which show a bullet for each
//!   character and never copy. They leave inside a [`SecretText`] in an
//!   event, and every field is empty from that moment on. The fields are
//!   emptied as well when a form is left, when the page is left and when
//!   the state of the vault changes. Nothing here prints, logs or hands
//!   out what is typed: [`VaultPage::typed_all`] says how many characters
//!   the fields hold, and that is all there is. The page keeps no PIN and
//!   no password to try again.
//! - **A secret is never shown, and neither is what a way is made of.**
//!   The list of secrets names the profile a secret belongs to and which
//!   of its secrets it is. The list of ways names what a way is and what
//!   the user called it, never its id. That much is not sealed in the
//!   vault either, which is why both lists are there while the vault is
//!   locked.
//! - **One thing at a time.** The page has one place where something is
//!   typed, right under the sentence that says the state: the *slot*. A
//!   locked vault has the field of its master password there. Whatever
//!   else is asked for (see "The forms") opens there in its place, and
//!   while it is open nothing else on the page opens another.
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
//! | Vault                                                 [Lock the vault] [Back to the panes] |
//! +------------------------------------------------------------------------+-------------------+
//! | The vault is open.                                                     | How the vault is  |
//! |                                                                        | protected         |
//! | Ways in -------------------------------------------------------------- | ...               |
//! | Kind                Name                                               |                   |
//! | Master password                             [Change] [Remove]          | The master        |
//! | Hardware key        Desk key                [Remove]                   | password          |
//! | Hardware key        Spare in the safe       [Remove]                   | ...               |
//! | [Add a hardware key]                                                   |                   |
//! |                                                                        | Ways into the     |
//! | Kept secrets --------------------------------------------------------- | vault             |
//! | Profile                 Secret                                         | ...               |
//! | Build server            Login      [Delete]                            |                   |
//! | Lab                     Jump host  Delete this secret? [Delete] [Keep] | Hardware keys     |
//! |                                                                        | ...               |
//! | Delete the vault ----------------------------------------------------- |                   |
//! | Deleting the vault deletes every secret in it and every way into it.   | Kept in           |
//! | [Delete the vault]                                                     | /home/../vault    |
//! | If you have no way into the vault any more, Mimir cannot delete it.    | ...               |
//! | You can remove its directory by hand:                                  |                   |
//! | /home/someone/.local/share/mimir-rs-vault                              | Deleting a secret |
//! +------------------------------------------------------------------------+-------------------+
//!   main part: it scrolls                                                    rail: it stays
//! ```
//!
//! A locked vault has the field of its master password in the slot, and a
//! hardware key that is a way in offers to open the vault in its row:
//!
//! ```text
//! | The vault is locked.                                                   |
//! |                                                                        |
//! | Master password           [************            ] [Open the vault]  |
//! |                                                                        |
//! | Ways in -------------------------------------------------------------- |
//! | Kind                Name                                               |
//! | Master password                             [Change]                   |
//! | Hardware key        Desk key                [Open with this key]       |
//! ```
//!
//! - **The band** holds the name of the page and, last, the way back. While
//!   the vault is open it holds the action that locks it as well: in the
//!   band it is at hand however far the lists are scrolled.
//! - **The state** is the first row of the main part, heavier than
//!   everything around it. It is told by its words and their weight. The
//!   marks of agents are not used for it: a tick on an open vault or a
//!   cross on a locked one would say "good" and "bad" about two states
//!   that are neither. What was done last (a key added, a way removed)
//!   stands under it with the mark of what is done, until something else
//!   is asked for.
//! - **The ways in** are a table: what a way is, what the user called it,
//!   and at the end of the row what can be done with it as the vault
//!   stands. Who can get in is read before what is inside. A vault whose
//!   ways the owner has not named shows no such table and offers nothing
//!   that depends on one. Under them stands at most one recommendation,
//!   which can be passed over: a hardware key where there is none, a
//!   second one beside the first, and with two of them to remove the
//!   master password (the module `advice`).
//! - **The kept secrets** are a table as before. A name is never cut
//!   short: it takes another line in its cell. Under them stand Mimir's
//!   SSH keys, read only, with what the user called them and their kind:
//!   the vault keeps their secret part too, and a page that said "nothing
//!   is kept" while it does would not be true. One sentence says that an
//!   export leaves that part in the vault and that a key is deleted on the
//!   page "SSH".
//! - **What deletes the vault stands last**, under everything that is used
//!   more often, with one sentence that says what it does. Distance is
//!   part of the safeguard. Who has no way in any more cannot delete the
//!   vault in Mimir: the section names the directory and says that it can
//!   be removed by hand.
//! - **Mimir's memory not protected** (`docs/SPEC.md`, "Tresor ohne Schutz
//!   des Speichers") is said right under the state: which part of the
//!   protection did not hold and what an open vault holds there. Until the
//!   user chooses "open anyway for this run", with what follows written out
//!   beside it, nothing on the page opens or sets up the vault.
//! - **What is wrong** is said in a sentence at the field it is about, as
//!   bright as text that is read, with a bar at the edge of that row. A
//!   problem is told by its place and its words, not by a colour: red is
//!   the lamp of an agent that failed. What no field of the frame has to
//!   answer for stands right under the band, with the mark of what failed.
//! - **While the owner has not answered** a request, what goes on stands
//!   where the action stood, with the mark of work that goes on. There is
//!   nothing to press a second time.
//! - **The notes** stand in the rail, or under the content in a window too
//!   narrow for both.
//!
//! # The forms
//!
//! These open a form in the slot: opening the vault with a hardware key,
//! adding a hardware key, removing a way, changing the master password,
//! deleting the vault, exporting it and importing into it, answering for a
//! new key, the takeover, and, asked for from the page "AI" alone, making
//! the seals anew ([`VaultPage::open_seals_anew`]). A form
//! has its name on a rule, the names
//! of its fields in one column and everything that is typed or read in the
//! next, and at its end the action that sends it and the action that
//! leaves it.
//!
//! ```text
//! | The vault is open.                                                     |
//! |                                                                        |
//! | Add a hardware key --------------------------------------------------- |
//! | Tries left                4            <- twice the size, and heavy    |
//! |                           A wrong PIN takes one of them, and a key     |
//! |                           without tries locks for good. Mimir sends    |
//! |                           this PIN only with your yes for this very    |
//! |                           attempt.                                     |
//! | Name of the key           [Desk key                ]                   |
//! |                           What you call this key, to tell it from      |
//! |                           others.                                      |
//! |                           Mimir asks for a way in once more: an open   |
//! |                           vault at a machine nobody watches must not   |
//! |                           be enough to change who can open it, or to   |
//! |                           delete it.                                   |
//! | Master password           [************            ]                   |
//! |                           The key will ask to be touched twice: once   |
//! |                           to make it known to the vault, and once to   |
//! |                           ask it for its part of the key.              |
//! | PIN of the new key        [******                  ]                   |
//! |                           [○ Yes, send this PIN (tries left: 4)]       |
//! |                           [Add this key] [Cancel]                      |
//! |                                                                        |
//! | Ways in -------------------------------------------------------------- |
//! ```
//!
//! - **A way in is asked for once more** before a key is added, a way is
//!   removed or the vault is deleted, also while the vault is open: the
//!   master password if the vault has one, else a hardware key that is a
//!   way in, with its PIN. One sentence says why. Changing the master
//!   password asks for the old one, which is that proof.
//! - **Removing asks whether this way is meant**, and names it. Enter in
//!   the field of the proof removes nothing: it goes to the answer that
//!   keeps. A way whose removal would leave too few (a vault keeps a
//!   master password, or at least two other ways, as the core holds it)
//!   has no action that removes: an action that can never succeed is not
//!   offered. Should the core still refuse, the page says what would be
//!   left and what a vault needs.
//! - **Deleting the vault is never one click and never Enter alone.** The
//!   form says first how many secrets are lost and that they do not come
//!   back. It asks for the proof and for the name of the vault, typed out
//!   as the page shows it. Only while both are there is the action that
//!   deletes on the page at all, and Enter in a field never presses it.
//!   The answer that keeps is the one that stands out.
//! - **An export is sealed or it is not written** (`docs/SPEC.md`, "Export
//!   und Import"). The form says what goes (the passwords and passphrases
//!   of profiles, counted as the core exports them, in one sentence for
//!   one and another for several) and what does not (the ways in, and the
//!   secret parts of SSH keys), asks for the path of a new file, a
//!   passphrase of its own twice, and a way in once more. A vault that
//!   keeps no secret of a profile offers no export: the section says that
//!   it would hold nothing. The path is no secret and stays in its field
//!   after a "no"; everything masked is emptied when the request leaves.
//! - **An import names what it adds** the way the list names a secret:
//!   the profile and which of its secrets. A profile this machine does not
//!   have is said in words, with the start of its id. Choosing "replace"
//!   says that the value here is then gone for good.
//! - **A form fits its window.** Its rows are [`page::form_row`]s: in a
//!   narrow window or at a large text the value goes under its name, and a
//!   button beside a field goes under the field ([`page::beside`]). No
//!   field is squeezed to nothing and no button is cut.
//! - **An import changes nothing before it is chosen.** First the file is
//!   read with its passphrase, and the form shows what it holds by name:
//!   what is added, how many are the same, and every conflict with its own
//!   choice, which stands on "keep" until the user chooses "replace" for
//!   that name. The passphrase is typed once more for the import itself,
//!   and Enter never imports: the action has to be chosen.
//!
//! # At the key
//!
//! A hardware key locks for good when its tries run out, so every form
//! that needs a PIN shows what the key says before it shows a field for
//! one. The page asks its owner what the key says
//! ([`VaultPageEvent::KeyStatusRequested`]) when such a form opens and
//! after every answer of the key, and until the owner has answered there is
//! no field.
//!
//! - **The tries that are left** are a number in the form. While Mimir
//!   sends a PIN freely it is as large as everything else. With few left
//!   it is twice the size and heavy, the one loud thing of the form, and
//!   an extra yes is asked for: a choice of its own that is never made
//!   beforehand and is gone with the request it was for.
//! - **Where Mimir sends no PIN** (only the reserve is left on the key, or
//!   too many wrong PINs went to it in this run) there is no field at all.
//!   The page says why, for the reserve how the count comes back, and that
//!   another way in still opens the vault.
//! - **While the core waits for the touch** the page says "touch the key
//!   now" where the action stood. The field is empty from the moment the
//!   request left.
//! - **What the key said to an attempt** stands at the key in its own
//!   words, with the tries that are left, until the next attempt leaves.
//!   Nothing is sent again by itself.
//! - **A run that cannot talk to hardware keys** has no action for them,
//!   and one line under the ways says so.
//!
//! # Deleting a secret
//!
//! Deleting a secret asks in place, where the action of the row was, in
//! room the row keeps for the question, so that nothing moves. The keyboard
//! goes to the answer that changes nothing: Enter twice is no way to delete
//! a secret. The question is about a secret, not about a place in the list,
//! and it lives as long as the keyboard is on one of its answers.
//!
//! # The keyboard
//!
//! Every control is a *stop*. Building the page puts the stops into the
//! order in which they are read, and Tab walks exactly that order: the
//! band, then the slot with its fields and actions, then the actions of
//! the ways, those of the secrets, and last the one that deletes the
//! vault. Enter and Space press the action with the keyboard, which has its
//! frame in the colour of text; a field has its brighter border. In a field
//! Enter goes on to the next field of its form while that is still empty,
//! and in the last one it does what the action of the form does, except in
//! the forms that remove or delete.
//!
//! The keyboard is not left on the page itself. When it arrives there, it
//! goes into the first field that is shown, because typing is what the page
//! is opened for; otherwise it goes to the way back or to the action that
//! leaves the open form, never to an action that changes something. If the
//! state of the vault becomes known or changes while the keyboard is still
//! where the page put it, the page takes it on to where it would arrive
//! now: whoever opens a form before the key has answered still ends up in
//! its first field. A keyboard the user has moved is left where it is.
//!
//! The up and down arrow keys, Page Up, Page Down, Home and End scroll the
//! main part, and the rail with it where the window is too low for the
//! notes. They do not scroll while a field has the keyboard. Escape leaves
//! an open form and sends nothing; without one it leaves the page from
//! anywhere, also from an open question.
//!
//! Like the other pages this one sets no background of its own behind its
//! content or its notes: a cleared window is black already, and with
//! software rendering every painted area costs time on each key press. The
//! band, the buttons and the fields are small.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::path::PathBuf;

use gpui::{
    actions, div, point, prelude::*, px, rgb, AnyElement, App, Context, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, MouseDownEvent, ScrollHandle,
    Stateful, Subscription, Window,
};
use mimir_proto::ssh::SshKeyKind;
use mimir_proto::{
    ErrorCode, KeyHeld, KeyRefusal, KeySends, KeyStatus, SecretSlot, SecretText, VaultAutoLock,
    VaultAutoLockWhy, VaultGivenUp, VaultHealth, VaultLayout, VaultLocking, VaultMemory,
    VaultProof, VaultStatus, VaultWay, VaultWayKind,
};
use rust_i18n::t;

use crate::ai_page::as_data;
use crate::closing::{self, CloseMessage};
use crate::page::{self, Tone};
use crate::page_layout::{self, LaidOut, PageLayout};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    self, m, AgentState, INDENT, LINE, MONO_FONT, PAD, PAD_SMALL, PROSE_LINE, RADIUS, ROW_HEIGHT,
    SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED, TEXT_SIZE, WAITING,
};
use crate::vault_content::HoldsVaultContent;

mod advice;
mod by_key;
mod keep_only;
mod noticed;
mod ways;

actions!(
    vault_page,
    [
        /// Goes back to the panes, or leaves the form that is open.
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
/// Above and below a row of a list, so that the frames of the actions of
/// two rows do not touch.
const ROW_GAP: f32 = PAD_SMALL / 2.;
/// One cell of the terminal's type: half a step of indentation.
const CELL: f32 = INDENT / 2.;
/// The first column of a form, with the names of the fields: 26 cells, so
/// that the longest name of a field stands on one line in either language.
pub const LABEL_COLUMN: f32 = INDENT * 13.;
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
/// The column that says what a way into the vault is: 20 cells.
const WAY_COLUMN: f32 = INDENT * 10.;
/// The column with what the user called a way: 24 cells. A longer name
/// takes another line.
const WAY_NAME_COLUMN: f32 = INDENT * 12.;
/// The column that says what kind an SSH key is: 24 cells. A longer kind
/// ("hardware key, PIN on every use") takes another line.
const KEY_KIND_COLUMN: f32 = INDENT * 12.;
/// How much of the id of a profile names one this machine does not know:
/// enough to tell two apart, short enough to be read.
const SHORT_ID: usize = 8;
/// The least a field gets beside what stands with it: 20 cells. Where a
/// row has less room for the field and its button, the button goes to the
/// next line and the field takes the line.
const FIELD_MIN: f32 = INDENT * 10.;
/// The bar beside a row that has a problem.
const PROBLEM_BAR: f32 = 2.;
/// The tries that are left on a key while few are left: twice the size of
/// everything else on the page, and the only thing on it that is. A count
/// that decides whether a key locks for good is read before anything
/// around it.
const TRIES_SIZE: f32 = 2. * TEXT_SIZE;
const TRIES_LINE: f32 = 2. * TEXT_LINE;
/// A step of a request that asks the key more than once: a short bar for
/// each touch, wide enough to be counted at a glance.
const TOUCH_STEP_WIDTH: f32 = 18.;
const TOUCH_STEP_HEIGHT: f32 = 4.;
const TOUCH_STEP_GAP: f32 = 3.;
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
    cx.bind_keys(page_layout::keys(KEY_CONTEXT));
}

/// What the page shows, as its owner knows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VaultView {
    /// Whether the vault can be used. `None`: not known yet, the owner has
    /// asked and has no answer.
    pub status: Option<VaultStatus>,
    /// The secrets that are kept, in the order they are shown.
    pub kept: Vec<KeptRow>,
    /// Mimir's SSH keys, in the order they are shown. Their secret part
    /// (the seed of a key in the vault, the handle of one on a hardware
    /// key) is kept in this vault too, so the page names them among what
    /// it keeps; they are managed on the page "SSH".
    pub ssh_keys: Vec<KeptKey>,
    /// What the profiles that log in with one of these keys are called,
    /// sorted and each once: they cannot log in any more once the vault is
    /// deleted, and the question before it names them.
    pub key_users: Vec<String>,
    /// The profiles of this machine, by id, with what they are called: how
    /// a secret in an export file is named before it is imported.
    pub profiles: Vec<KnownProfile>,
    /// The directory of the vault, if the program has one.
    pub directory: Option<PathBuf>,
    /// The name of the vault: what has to be typed out to delete it.
    pub name: String,
    /// The ways into the vault, in the order they are shown. Empty while
    /// the core has not named them: the page then shows no ways and offers
    /// nothing that depends on them.
    pub ways: Vec<VaultWay>,
    /// What the hardware key that is plugged in says about itself. `None`:
    /// not asked, or no answer yet.
    pub key: Option<KeyStatus>,
    /// How many entries that give a right wait on the page "AI" to be
    /// confirmed. A vault that was just set up seals none of them by
    /// itself, and until then they give nothing.
    pub to_confirm: usize,
    /// The profiles whose own shell settings the vault keeps as the user
    /// last said yes to them, for the question that shows what changed. The
    /// name is empty where the owner knows no such profile.
    pub shell_settings: Vec<KnownProfile>,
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
    /// The jump host the secret is for, where the profile has several and
    /// the word for the place would not say which.
    pub hop: Option<String>,
}

/// One of Mimir's SSH keys, as the owner knows it: what the user called
/// it and what kind of key it is. Never a part of the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptKey {
    pub name: String,
    pub kind: SshKeyKind,
}

/// A profile of this machine: its id, and what it is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownProfile {
    pub id: String,
    pub name: String,
}

/// A row of the list of SSH keys as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyLine {
    /// What the user called the key, made fit to be shown.
    pub name: String,
    /// What kind of key it is, in words.
    pub kind: String,
}

/// Why the last thing the user asked for did not happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultRefusal {
    /// This is not the master password.
    Wrong,
    /// The core refused for another reason; the page says that it did not
    /// work and nothing more specific.
    Failed,
    /// The way in that was given once more is none: nothing was changed.
    WrongProof,
    /// The vault has another name than the one typed out: nothing was
    /// deleted.
    WrongName,
    /// The way stays: too few ways into the vault would be left.
    TooFewWays,
    /// The key that was to be added is a way in already: nothing was added.
    /// Which one it is comes with [`VaultPage::refused_with`].
    KeyAlreadyAWay,
    /// The master password stays: the keys that would be left are not known
    /// to be different devices.
    KeysNotApart,
    /// What was proved before does not count any more: nothing was added,
    /// and no key was asked.
    ProofOver,
    /// The key cannot be added under this name, or the vault holds as many
    /// ways as it can.
    NameRefused,
    /// The key answered, but it is no key of this vault.
    NotThisKey,
    /// Another request is at the key.
    Busy,
    /// Mimir did not send the PIN to the key. `tries`: what is left on the
    /// key, where that was read.
    KeyHeld { why: KeyHeld, tries: Option<u32> },
    /// The key refused. `tries`: what is left on it afterwards, where that
    /// could be read.
    KeyRefused { why: KeyRefusal, tries: Option<u32> },
    /// No export is written at that path: it is not absolute, something is
    /// there already, or the directory is open to anybody or the vault's.
    NoPlace,
    /// This is not the passphrase of the export, or the file was changed.
    WrongPassphrase,
    /// The file is no export of a vault, or it is damaged.
    NotAnExport,
    /// A new key of the vault needs every hardware key that stays to have
    /// answered first: nothing was changed.
    KeysNeeded,
    /// The vault keeps its master password, so the master password is the
    /// way in that has to be given: nothing was changed.
    MasterNeeded,
    /// The list of secrets and the secrets on disk do not agree: no new
    /// key is made over that, and nothing was changed.
    Inconsistent,
    /// Too many wrong master passwords in a row: the master password was
    /// not tried. How long until the next try is in [`VaultLocking`].
    TryLater,
    /// The directory of the vault is a link, no directory, another
    /// user's, or was open to others with something in it: nothing was
    /// read or written there.
    PlaceRefused,
    /// The file system of the vault makes no hard links, which a new key
    /// needs: nothing was changed.
    NoHardLinks,
}

/// What an export file holds against the open vault, by the names of its
/// secrets, as the owner was told. Never a value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportHolds {
    /// Names the vault does not have: they are added.
    pub new: Vec<String>,
    /// Names the vault has with the same value: nothing changes.
    pub same: Vec<String>,
    /// Names the vault has with another value: kept unless the user
    /// chooses to replace them, one by one.
    pub conflicts: Vec<String>,
}

impl VaultRefusal {
    /// Whether the key may stand another way after this than before: tries
    /// are gone or back, or it wants to be plugged in again. The page asks
    /// the key before it shows a field for a PIN again.
    fn is_of_the_key(self) -> bool {
        matches!(
            self,
            Self::KeyHeld { .. }
                | Self::KeyRefused { .. }
                | Self::NotThisKey
                | Self::KeyAlreadyAWay
        )
    }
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
    /// The user's word that the missing vault is gone
    /// ([`VaultStatus::Missing`]): the markers that witness it go, and
    /// from now on there is no vault. Only the page sends this, never a
    /// tool of the control interface.
    GoneConfirmed,
    /// Delete this secret. The user was asked and said yes.
    ForgetRequested { profile: String, slot: SecretSlot },
    /// Ask the hardware key that is plugged in how it stands. Asking costs
    /// no try. The answer comes back in [`VaultView::key`].
    KeyStatusRequested,
    /// Open the vault with this hardware key, which is a way in.
    /// `confirmed`: the user said yes to this very attempt although few
    /// tries are left.
    UnlockWithKeyRequested {
        way: String,
        pin: SecretText,
        confirmed: bool,
    },
    /// Prove this hardware key, which is a way in, before it is unplugged
    /// for a new one. The answer comes back in [`VaultPage::proof_kept`].
    ProveForNewKeyRequested {
        way: String,
        pin: SecretText,
        confirmed: bool,
    },
    /// The user cancels, or left the form: what was proved is forgotten.
    ProofForgotten,
    /// Set a master password with this hardware key as the proof: another
    /// one, or the one the vault has none of.
    SetMasterByKeyRequested {
        way: String,
        pin: SecretText,
        confirmed: bool,
        new: SecretText,
    },
    /// Make the hardware key that is plugged in a way into the vault, under
    /// this name.
    AddKeyRequested {
        proof: VaultProof,
        name: String,
        pin: SecretText,
        confirmed: bool,
    },
    /// Remove this way into the vault. The user was asked and said yes.
    RemoveWayRequested { proof: VaultProof, way: String },
    /// Remove exactly these ways in one step, each of them named to the
    /// user, and set this master password with it if there is one.
    KeepOnlyRequested {
        proof: VaultProof,
        drop: Vec<String>,
        new: Option<SecretText>,
    },
    /// Give the vault another master password.
    ChangePasswordRequested { old: SecretText, new: SecretText },
    /// Delete the vault. `name` is its name as the user typed it out.
    DeleteVaultRequested { proof: VaultProof, name: String },
    /// Write every secret of the open vault into a new file at `file`,
    /// sealed under `passphrase`. There is no export in clear.
    ExportRequested {
        proof: VaultProof,
        file: String,
        passphrase: SecretText,
    },
    /// Open the export file at `file` with its passphrase and say what it
    /// holds against the vault. Changes nothing.
    ImportReadRequested {
        file: String,
        passphrase: SecretText,
    },
    /// Import the export file at `file`: add what is new, and replace the
    /// conflicts in `replace`, which the user chose one by one, and no
    /// other.
    ImportRequested {
        file: String,
        passphrase: SecretText,
        replace: Vec<String>,
    },
    /// Ask the hardware key of this way, with this PIN, for its answer to
    /// a new salt, for a new key of the vault. The answer comes back in
    /// [`VaultPage::answered`].
    NewKeyAnswerRequested {
        way: String,
        pin: SecretText,
        confirmed: bool,
    },
    /// Take the vault of an older format over into the format of today,
    /// with this way in once more. The user chose it; the page never asks
    /// for it by itself. The answer comes back in [`VaultPage::answered`].
    TakeOverRequested { proof: VaultProof },
    /// The user wants to the page "AI", where the entries that give a right
    /// wait to be confirmed ([`VaultView::to_confirm`]).
    RightsRequested,
    /// Lock the vault after this time without use from now on. The page
    /// marks the choice once the owner says it is kept
    /// ([`VaultPage::set_locking`]).
    AutoLockChosen(VaultAutoLock),
    /// The user's choice to open the vault in this run although the
    /// protection of Mimir's memory did not hold (`docs/SPEC.md`, "Tresor
    /// ohne Schutz des Speichers"). The page shows the choice once the
    /// owner says it holds ([`VaultPage::set_locking`]). Only the page
    /// sends this, never a tool of the control interface.
    OpenUnprotectedRequested,
    /// Make the key and the index of the seals over rights entries anew,
    /// with this way in once more (`docs/SPEC.md`, "Siegel neu anlegen").
    /// Opened from the page "AI" ([`VaultPage::open_seals_anew`]); the
    /// answer comes back in [`VaultPage::seals_made_anew`].
    SealsAnewRequested { proof: VaultProof },
    /// Make the key of the orphaned record of the agents anew, with this
    /// way in once more (`docs/SPEC.md`, "Schlüssel der Aufzeichnung neu
    /// anlegen"). A request of its own: it does nothing to the seals.
    RecordKeyAnewRequested { proof: VaultProof },
}

/// Stands for something typed where an event is printed.
struct Hidden;

impl fmt::Debug for Hidden {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("\u{2026}")
    }
}

/// A proof as it is printed: by which way it is made, and nothing of what
/// was typed for it, whatever the types inside would print.
struct ProofShown<'a>(&'a VaultProof);

impl fmt::Debug for ProofShown<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            VaultProof::Master { .. } => formatter.write_str("Master(\u{2026})"),
            VaultProof::Before {} => formatter.write_str("Before"),
            VaultProof::Key { way, confirmed, .. } => formatter
                .debug_struct("Key")
                .field("way", way)
                .field("pin", &Hidden)
                .field("confirmed", confirmed)
                .finish(),
        }
    }
}

/// An event may carry a master password or a PIN: printing it says that
/// there is one and shows nothing of it, whatever the type inside would
/// print.
impl fmt::Debug for VaultPageEvent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RightsRequested => formatter.write_str("RightsRequested"),
            Self::Closed => formatter.write_str("Closed"),
            Self::SetUpRequested(_) => formatter.write_str("SetUpRequested(\u{2026})"),
            Self::UnlockRequested(_) => formatter.write_str("UnlockRequested(\u{2026})"),
            Self::LockRequested => formatter.write_str("LockRequested"),
            Self::GoneConfirmed => formatter.write_str("GoneConfirmed"),
            Self::ForgetRequested { profile, slot } => formatter
                .debug_struct("ForgetRequested")
                .field("profile", profile)
                .field("slot", slot)
                .finish(),
            Self::KeyStatusRequested => formatter.write_str("KeyStatusRequested"),
            Self::UnlockWithKeyRequested { way, confirmed, .. } => formatter
                .debug_struct("UnlockWithKeyRequested")
                .field("way", way)
                .field("pin", &Hidden)
                .field("confirmed", confirmed)
                .finish(),
            Self::ProveForNewKeyRequested { way, confirmed, .. } => formatter
                .debug_struct("ProveForNewKeyRequested")
                .field("way", way)
                .field("pin", &Hidden)
                .field("confirmed", confirmed)
                .finish(),
            Self::ProofForgotten => formatter.write_str("ProofForgotten"),
            Self::SetMasterByKeyRequested { way, confirmed, .. } => formatter
                .debug_struct("SetMasterByKeyRequested")
                .field("way", way)
                .field("pin", &Hidden)
                .field("confirmed", confirmed)
                .field("new", &Hidden)
                .finish(),
            Self::AddKeyRequested {
                proof,
                name,
                confirmed,
                ..
            } => formatter
                .debug_struct("AddKeyRequested")
                .field("proof", &ProofShown(proof))
                .field("name", name)
                .field("pin", &Hidden)
                .field("confirmed", confirmed)
                .finish(),
            Self::KeepOnlyRequested { proof, drop, new } => formatter
                .debug_struct("KeepOnlyRequested")
                .field("proof", &ProofShown(proof))
                .field("drop", drop)
                .field("new", &new.as_ref().map(|_| Hidden))
                .finish(),
            Self::RemoveWayRequested { proof, way } => formatter
                .debug_struct("RemoveWayRequested")
                .field("proof", &ProofShown(proof))
                .field("way", way)
                .finish(),
            Self::ChangePasswordRequested { .. } => formatter
                .debug_struct("ChangePasswordRequested")
                .field("old", &Hidden)
                .field("new", &Hidden)
                .finish(),
            Self::DeleteVaultRequested { proof, name } => formatter
                .debug_struct("DeleteVaultRequested")
                .field("proof", &ProofShown(proof))
                .field("name", name)
                .finish(),
            Self::ExportRequested { proof, file, .. } => formatter
                .debug_struct("ExportRequested")
                .field("proof", &ProofShown(proof))
                .field("file", file)
                .field("passphrase", &Hidden)
                .finish(),
            Self::ImportReadRequested { file, .. } => formatter
                .debug_struct("ImportReadRequested")
                .field("file", file)
                .field("passphrase", &Hidden)
                .finish(),
            Self::ImportRequested { file, replace, .. } => formatter
                .debug_struct("ImportRequested")
                .field("file", file)
                .field("passphrase", &Hidden)
                .field("replace", replace)
                .finish(),
            Self::NewKeyAnswerRequested { way, confirmed, .. } => formatter
                .debug_struct("NewKeyAnswerRequested")
                .field("way", way)
                .field("pin", &Hidden)
                .field("confirmed", confirmed)
                .finish(),
            Self::TakeOverRequested { proof } => formatter
                .debug_struct("TakeOverRequested")
                .field("proof", &ProofShown(proof))
                .finish(),
            Self::AutoLockChosen(choice) => formatter
                .debug_tuple("AutoLockChosen")
                .field(choice)
                .finish(),
            Self::OpenUnprotectedRequested => formatter.write_str("OpenUnprotectedRequested"),
            Self::SealsAnewRequested { proof } => formatter
                .debug_struct("SealsAnewRequested")
                .field("proof", &ProofShown(proof))
                .finish(),
            Self::RecordKeyAnewRequested { proof } => formatter
                .debug_struct("RecordKeyAnewRequested")
                .field("proof", &ProofShown(proof))
                .finish(),
        }
    }
}

/// What the core's "no" to one request of the page means on the page. The
/// same code means another thing for another request: "this secret is
/// wrong" is about the master password where that was typed for itself,
/// and about the proof where a way in was asked for once more.
///
/// It is worked out before the request leaves, so that whoever waits for
/// the answer does not have to keep the event with what was typed in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusals {
    wrong_secret: VaultRefusal,
    invalid: VaultRefusal,
}

impl Refusals {
    /// What the page is told when the core answered with this code.
    pub fn of(self, code: ErrorCode) -> VaultRefusal {
        match code {
            ErrorCode::WrongSecret => self.wrong_secret,
            ErrorCode::Invalid => self.invalid,
            ErrorCode::TooFewWays => VaultRefusal::TooFewWays,
            ErrorCode::KeyAlreadyAWay => VaultRefusal::KeyAlreadyAWay,
            ErrorCode::KeysNotApart => VaultRefusal::KeysNotApart,
            ErrorCode::ProofOver => VaultRefusal::ProofOver,
            ErrorCode::Busy => VaultRefusal::Busy,
            ErrorCode::KeysNeeded => VaultRefusal::KeysNeeded,
            ErrorCode::MasterNeeded => VaultRefusal::MasterNeeded,
            ErrorCode::Inconsistent => VaultRefusal::Inconsistent,
            ErrorCode::TryLater => VaultRefusal::TryLater,
            ErrorCode::VaultPlaceRefused => VaultRefusal::PlaceRefused,
            ErrorCode::NoHardLinks => VaultRefusal::NoHardLinks,
            // Whatever else the core says: it did not work, and the page
            // says no more than that.
            _ => VaultRefusal::Failed,
        }
    }
}

impl VaultPageEvent {
    /// What a refusal of the request for this event means.
    pub fn refusals(&self) -> Refusals {
        use VaultRefusal::{
            Failed, NameRefused, NoPlace, NotAnExport, NotThisKey, Wrong, WrongName,
            WrongPassphrase, WrongProof,
        };
        let (wrong_secret, invalid) = match self {
            // A way in was asked for once more; the core takes no path that
            // is no place for an export.
            Self::ExportRequested { .. } => (WrongProof, NoPlace),
            // The passphrase is that of the file, and the file may be none.
            Self::ImportReadRequested { .. } | Self::ImportRequested { .. } => {
                (WrongPassphrase, NotAnExport)
            }
            // A key was to open the vault, or to answer for a new key: it
            // is the key that is wrong.
            Self::UnlockWithKeyRequested { .. } | Self::NewKeyAnswerRequested { .. } => {
                (NotThisKey, Failed)
            }
            Self::TakeOverRequested { .. }
            | Self::ProveForNewKeyRequested { .. }
            | Self::SetMasterByKeyRequested { .. }
            | Self::KeepOnlyRequested { .. }
            | Self::SealsAnewRequested { .. }
            | Self::RecordKeyAnewRequested { .. } => (WrongProof, Failed),
            // A way in was asked for once more: the proof is wrong.
            Self::AddKeyRequested { .. } => (WrongProof, NameRefused),
            Self::RemoveWayRequested { .. } => (WrongProof, Failed),
            Self::DeleteVaultRequested { .. } => (WrongProof, WrongName),
            // The master password was typed for itself.
            _ => (Wrong, Failed),
        };
        Refusals {
            wrong_secret,
            invalid,
        }
    }
}

/// A row of the list of secrets as it is shown.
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

/// A row of the list of ways as it is shown: what the way is, in words,
/// and what the user called it. Never its id and nothing it is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WayLine {
    pub kind: String,
    /// Empty for the master password.
    pub name: String,
}

/// How many characters each field of the page holds, shown or not. This is
/// all the page hands out of what is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Typed {
    /// The master password as it is: to open the vault, to set it up, as
    /// the old one where it is changed, and as the proof.
    pub master: usize,
    /// A new master password typed again.
    pub again: usize,
    /// The new master password where it is changed, or the passphrase of
    /// an export.
    pub new: usize,
    /// The name of a new key, the name of the vault typed out, or the path
    /// of an export.
    pub name: usize,
    /// The PIN of the key that opens the vault or is added.
    pub pin: usize,
    /// The PIN of the key that is the proof.
    pub proof_pin: usize,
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
        Some(VaultStatus::Missing) => t!("vault.state_missing").into_owned(),
    }
}

/// Which secret of a profile, in words: that of its own login, or that of
/// a jump host.
pub fn slot_text(slot: SecretSlot) -> String {
    match slot {
        SecretSlot::Login => t!("vault.slot_login").into_owned(),
        SecretSlot::Jump => t!("vault.slot_jump").into_owned(),
        SecretSlot::Hop(place) => t!("vault.slot_jump_place", place = place).into_owned(),
    }
}

/// What a way into the vault is, in words.
pub fn way_kind_text(kind: VaultWayKind) -> String {
    match kind {
        VaultWayKind::MasterPassword => t!("vault.master").into_owned(),
        VaultWayKind::HardwareKey => t!("vault.way_key").into_owned(),
    }
}

/// The tries that are left on a key, in a sentence: the number, or that it
/// could not be read.
pub fn tries_text(tries: Option<u32>) -> String {
    match tries {
        Some(count) => t!("vault.tries_left", count = count).into_owned(),
        None => t!("vault.tries_unknown").into_owned(),
    }
}

/// Why Mimir did not send a PIN to the key, each reason in its own words.
pub fn held_text(why: KeyHeld) -> String {
    match why {
        KeyHeld::TriesUnknown => t!("vault.held_tries_unknown").into_owned(),
        KeyHeld::Reserve => t!("vault.held_reserve").into_owned(),
        KeyHeld::RunLimit => t!("vault.held_run_limit").into_owned(),
        KeyHeld::NotAPin => t!("vault.held_not_a_pin").into_owned(),
        KeyHeld::Unconfirmed => t!("vault.held_unconfirmed").into_owned(),
    }
}

/// Why the key refused, each reason in its own words.
pub fn refused_text(why: KeyRefusal) -> String {
    match why {
        KeyRefusal::NoKey => t!("vault.refused_no_key").into_owned(),
        KeyRefusal::WrongPin => t!("vault.refused_wrong_pin").into_owned(),
        KeyRefusal::NeedsReplug => t!("vault.refused_needs_replug").into_owned(),
        KeyRefusal::Locked => t!("vault.refused_locked").into_owned(),
        KeyRefusal::NotTouched => t!("vault.refused_not_touched").into_owned(),
        KeyRefusal::NotSupported => t!("vault.refused_not_supported").into_owned(),
        KeyRefusal::Other => t!("vault.refused_other").into_owned(),
    }
}

/// A choice of the time without use after which the vault locks itself, in
/// words.
pub fn auto_lock_text(choice: VaultAutoLock) -> String {
    match choice {
        VaultAutoLock::After5Minutes => t!("vault.auto_lock_5").into_owned(),
        VaultAutoLock::After15Minutes => t!("vault.auto_lock_15").into_owned(),
        VaultAutoLock::After30Minutes => t!("vault.auto_lock_30").into_owned(),
        VaultAutoLock::After60Minutes => t!("vault.auto_lock_60").into_owned(),
        VaultAutoLock::OnlyScreenLockAndSuspend => t!("vault.auto_lock_screen").into_owned(),
    }
}

/// A wait in words: whole seconds up to two minutes, then whole minutes,
/// rounded up, so that the page never says less than is left.
pub fn wait_words(seconds: u64) -> String {
    if seconds < 120 {
        t!("vault.wait_seconds", seconds = seconds).into_owned()
    } else {
        let minutes = seconds.div_ceil(60);
        t!("vault.wait_minutes", minutes = minutes).into_owned()
    }
}

/// What an export of a vault that keeps this many secrets of profiles
/// takes along, in words: that it would hold nothing, the one secret, or
/// all of them. Each says that the secret parts of SSH keys stay.
pub fn export_text(count: usize) -> String {
    match count {
        0 => t!("vault.export_nothing").into_owned(),
        1 => t!("vault.export_what_one").into_owned(),
        _ => t!("vault.export_what", count = count).into_owned(),
    }
}

/// What is lost with the vault, counted, and that it does not come back:
/// the passwords and passphrases of profiles (`secrets`), and the secret
/// parts of Mimir's SSH keys it keeps: the seeds of keys in the vault and
/// the handles of keys on a hardware key, as many as `keys` holds of each.
pub fn loses_text(secrets: usize, keys: &[KeptKey]) -> String {
    let in_vault = keys
        .iter()
        .filter(|key| key.kind == SshKeyKind::VaultKey)
        .count();
    let handles = keys.len() - in_vault;
    let mut parts = Vec::new();
    match secrets {
        0 => {}
        1 => parts.push(t!("vault.loses_secrets_one").into_owned()),
        count => parts.push(t!("vault.loses_secrets_many", count = count).into_owned()),
    }
    match in_vault {
        0 => {}
        1 => parts.push(t!("vault.loses_vault_keys_one").into_owned()),
        count => parts.push(t!("vault.loses_vault_keys_many", count = count).into_owned()),
    }
    match handles {
        0 => {}
        1 => parts.push(t!("vault.loses_handles_one").into_owned()),
        count => parts.push(t!("vault.loses_handles_many", count = count).into_owned()),
    }
    if parts.is_empty() {
        return t!("vault.delete_loses_none").into_owned();
    }
    t!("vault.delete_loses", what = parts.join(", ")).into_owned()
}

/// What deleting the vault does to logins with Mimir's SSH keys: the
/// profiles named in `users` log in with one of them and cannot any more,
/// and the keys cannot be made again. `None` where the vault keeps no key.
pub fn keys_lost_text(keys: &[KeptKey], users: &[String]) -> Option<String> {
    if keys.is_empty() {
        return None;
    }
    let who = if users.is_empty() {
        t!("vault.delete_keys_no_users").into_owned()
    } else {
        let names: Vec<String> = users.iter().map(|user| as_data(user)).collect();
        t!("vault.delete_keys_users", profiles = names.join(", ")).into_owned()
    };
    Some(format!("{who} {}", t!("vault.delete_keys_gone")))
}

/// Where the keyboard can be, in the order of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    /// The action in the band that locks an open vault.
    Lock,
    /// The action of a missing vault that says it is gone.
    Gone,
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
    /// In a form: the field for the name of a new key.
    Name,
    /// The field of the master password that is to be changed.
    Old,
    /// The field of the master password that takes its place, and the one
    /// in which that is typed again.
    New,
    NewAgain,
    /// The field of the master password as the proof.
    Proof,
    /// The master password as the proof, where the form leaves a choice.
    ProofMaster,
    /// A hardware key that can be the proof, by its place among the keys.
    ProofKey(usize),
    /// The field for the PIN of the key that is the proof.
    ProofPin,
    /// The action that asks the key once more how it stands.
    Look,
    /// The field for the PIN of the key that opens the vault or is added.
    Pin,
    /// The extra yes for an attempt while few tries are left.
    Confirm,
    /// The field in which the name of the vault is typed out.
    DeleteName,
    /// The action that sends the open form.
    Submit,
    /// The action that leaves the open form and changes nothing.
    Cancel,
    /// The action of the master password's row that changes it.
    Change,
    /// The action of a key's row that opens the vault with it, by the
    /// place of the row.
    WayOpen(usize),
    /// The action of a row that removes its way.
    WayRemove(usize),
    /// The action under the ways that adds a hardware key.
    AddKey,
    /// The action under them that keeps only the ways that are here.
    KeepOnly,
    /// The action of a secret's row, by its place: it asks whether to
    /// delete.
    Delete(usize),
    /// The answer to the open question that deletes.
    Yes,
    /// The answer that changes nothing.
    No,
    /// The action at the end of the page that asks to delete the vault.
    DeleteVault,
    /// In the forms of an export and an import: the field for the path of
    /// the file.
    File,
    /// The field for the passphrase of the export, and the one in which a
    /// new one is typed again.
    Passphrase,
    PassphraseAgain,
    /// The action that opens the form of an export.
    Export,
    /// The action that opens the form of an import.
    Import,
    /// The choice to replace a conflict of an import, by its place among
    /// the conflicts.
    Conflict(usize),
    /// The action that asks a hardware key for its answer for a new key
    /// of the vault, by the place of the key among those still to answer.
    KeyAnswer(usize),
    /// The action that opens the form of the takeover.
    TakeOver,
    /// A choice of the time without use, by its place among the choices.
    AutoLock(usize),
    /// The action that opens the vault in this run although Mimir's memory
    /// is not protected.
    OpenAnyway,
    /// The way to the entries that wait to be confirmed on the page "AI".
    ToConfirm,
    /// The action that opens the form which makes the key of an orphaned
    /// record anew.
    RecordKeyAnew,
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

/// What can be open in the slot. A way is named by the id the core gave
/// it, never by its place: the list may change under the form.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Form {
    /// Open the vault with this hardware key.
    KeyUnlock { way: String },
    /// Make the key that is plugged in a way into the vault. With another
    /// key as the proof this is the first of two steps: that key proves
    /// itself.
    AddKey,
    /// The second step: the key that was plugged in instead becomes a way
    /// in, on the proof of before.
    SwapKey,
    /// Remove this way.
    RemoveWay { way: String },
    /// Remove every way that does not prove itself now, and maybe set a new
    /// master password with it.
    KeepOnly,
    /// Give the vault another master password, or the one it has none of.
    ChangePassword,
    /// Delete the vault.
    DeleteVault,
    /// Write the vault into a sealed file.
    Export,
    /// Read a sealed file, then import it.
    Import,
    /// Ask this hardware key for its answer for a new key of the vault.
    NewKeyAnswer { way: String },
    /// Take the vault of an older format over into the format of today.
    TakeOver,
    /// Make the key and the index of the seals anew, while they do not
    /// read. Opened only from the page "AI".
    SealsAnew,
    /// Make the key of the orphaned record anew. Opened from the action
    /// the page shows while the record is orphaned.
    RecordKeyAnew,
}

/// The open form, and the action it was opened from: where the keyboard
/// goes back to when the form is left.
struct Opened {
    form: Form,
    from: Stop,
}

/// By which way a way in is given once more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProofBy {
    /// The master password, where the vault has one.
    Master,
    /// A hardware key that is a way in: where it has none, and where the
    /// user chose it.
    Key,
}

/// What an action does. A click comes from a listener as old as the last
/// frame: what is done is worked out at the moment of the click.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    Close,
    Lock,
    /// Says that the missing vault is gone.
    Gone,
    SetUp,
    Unlock,
    AskDelete(Question),
    Answer {
        question: Question,
        yes: bool,
    },
    /// Opens this form in the slot.
    Open(Form),
    /// Sends the open form.
    Submit,
    /// Leaves the open form.
    Cancel,
    /// Asks the key once more how it stands.
    Look,
    /// Gives the extra yes for this attempt, or takes it back.
    Confirm,
    /// Chooses the master password as the proof.
    ProveByMaster,
    /// Chooses the key with this id as the proof.
    ProveWith(String),
    /// Chooses to replace the conflict of this name with what the file
    /// holds, or takes that back.
    Replace(String),
    /// Chooses the time without use after which the vault locks itself.
    AutoLock(VaultAutoLock),
    /// Opens the vault in this run without the protection of the memory.
    OpenAnyway,
    /// Leaves for the page "AI".
    ToConfirm,
    /// Opens the form that makes anew what of Mimir's own in the vault is
    /// gone, for the key of an orphaned record.
    RecordKeyAnew,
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
    /// There is no old master password to change.
    OldEmpty,
    /// The way in that is asked for once more was not typed.
    ProofEmpty,
    /// There is no PIN for the key.
    PinEmpty,
    /// The new key has no name.
    NameEmpty,
    /// What was typed is not the name of the vault as the page shows it.
    NameDiffers,
    /// Few tries are left, and the yes for this attempt is missing.
    NoYes,
    /// The core did not accept the proof.
    WrongProof,
    /// The core says the vault has another name.
    WrongName,
    /// The core keeps the way: too few would be left.
    TooFewWays,
    /// The key is a way in already.
    KeyAlready,
    /// The keys that would be left may be one device.
    KeysNotApart,
    /// The proof from before is over.
    ProofOver,
    /// The core did not take the name of the key.
    NameRefused,
    /// The key is no key of this vault.
    NotThisKey,
    /// Another request is at the key.
    Busy,
    /// Mimir did not send the PIN.
    Held(KeyHeld, Option<u32>),
    /// The key refused.
    Refused(KeyRefusal, Option<u32>),
    /// There is no path for the file.
    FileEmpty,
    /// The passphrase of a new export has too few characters.
    PassphraseShort,
    /// It was not typed the same twice.
    PassphraseDiffer,
    /// There is no passphrase to open the file with.
    PassphraseEmpty,
    /// The core writes no export at that path.
    NoPlace,
    /// This is not the passphrase of the file.
    WrongPassphrase,
    /// The file is no export, or it is damaged.
    NotAnExport,
    /// A hardware key that stays has not answered for the new key.
    KeysNeeded,
    /// The master password is the way in this needs.
    MasterNeeded,
    /// The list of secrets and the secrets on disk do not agree.
    Inconsistent,
    /// Too many wrong master passwords: the next try waits.
    TryLater,
    /// The core does not use the directory of the vault.
    PlaceRefused,
    /// The file system of the vault makes no hard links.
    NoHardLinks,
}

/// Where a problem is said. A problem whose place the frame does not show
/// is said under the band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Under the field of this stop.
    Field(Stop),
    /// At the key, under what it says about itself.
    Key,
    /// Under the extra yes.
    Yes,
    /// Above the answers of the form.
    Answers,
}

/// What was done last, said until something else is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Done {
    Added,
    Removed,
    Changed,
    /// The vault that had no master password has one.
    MasterSet,
    /// Only the ways that were here are left: so many.
    KeptOnly(usize),
    Deleted,
    /// So many secrets went into the export file.
    Exported(u32),
    Imported {
        added: u32,
        replaced: u32,
        kept: u32,
        same: u32,
    },
    /// A hardware key answered for the new key of the vault.
    Answered,
    /// The vault is taken over into the format of today.
    TakenOver,
    /// The key and the index of the seals are made anew.
    SealsAnew,
    RecordKeyAnew,
}

impl Done {
    fn text(self) -> String {
        match self {
            Done::Answered => t!("vault.done_answered").into_owned(),
            Done::SealsAnew => t!("vault.done_seals_anew").into_owned(),
            Done::RecordKeyAnew => t!("vault.done_record_key_anew").into_owned(),
            Done::TakenOver => t!("vault.done_taken_over").into_owned(),
            Done::Added => t!("vault.done_added").into_owned(),
            Done::Removed => t!("vault.done_removed").into_owned(),
            Done::Changed => t!("vault.done_changed").into_owned(),
            Done::MasterSet => t!("vault.done_master_set").into_owned(),
            Done::KeptOnly(count) => t!("vault.done_keep_only", count = count).into_owned(),
            Done::Deleted => t!("vault.done_deleted").into_owned(),
            Done::Exported(count) => t!("vault.done_exported", count = count).into_owned(),
            Done::Imported {
                added,
                replaced,
                kept,
                same,
            } => t!(
                "vault.done_imported",
                added = added,
                replaced = replaced,
                kept = kept,
                same = same
            )
            .into_owned(),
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

/// Something that is chosen, not pressed: a key among keys, or the extra
/// yes. It has a mark that says whether it is chosen.
struct Choice {
    stop: Stop,
    act: Act,
    /// Its name for tests.
    selector: String,
    on: bool,
    words: String,
}

/// How a form ends.
struct Ends {
    /// The action that sends the form. `None` where it cannot be sent as
    /// things stand.
    send: Option<Button>,
    /// What stands in its place while the owner has not answered.
    going_on: Div,
    /// The action that leaves the form and changes nothing.
    leave: Button,
    /// What stands right above the two.
    above: Option<Div>,
    /// Whether that is something wrong, which marks the row.
    marked: bool,
}

/// The page "Vault". See the module documentation.
pub struct VaultPage {
    view: VaultView,
    /// The fields. The page owns them for as long as it lives; what they
    /// hold never outlives the form or the state it was typed for. One
    /// form is shown at a time, so a field serves every form that asks for
    /// what it holds.
    ///
    /// The master password as it is: to set the vault up, to open it, as
    /// the old one where it is changed, and as the proof.
    master: Entity<TextField>,
    /// A new master password typed again.
    again: Entity<TextField>,
    /// The new master password where the old one is changed.
    new_master: Entity<TextField>,
    /// The name of a new key, and the name of the vault typed out. The one
    /// field that is not masked.
    name: Entity<TextField>,
    /// The PIN of the key that opens the vault or is added.
    pin: Entity<TextField>,
    /// The PIN of the key that is the proof.
    proof_pin: Entity<TextField>,
    /// The form that is open in the slot, if one is.
    form: Option<Opened>,
    /// The user's extra yes for the attempt that is being typed, while few
    /// tries are left. Never set by the page itself, and gone with the
    /// request, with the form, and with what the key said when it was
    /// given.
    yes: bool,
    /// The key the user chose as the proof, by its id. Without a choice
    /// the first key is the proof.
    proves_with: Option<String>,
    /// What the user chose to prove with in the open form, where it leaves a
    /// choice.
    proof_choice: Option<ProofBy>,
    /// What the export file of the open import holds, once the owner has
    /// said so; with it the path it was read from. The import itself goes
    /// to that path and no other.
    holds: Option<(String, ImportHolds)>,
    /// The path an import asked the owner to read, while the answer has
    /// not come: what the answer is about, whatever the field holds now.
    reading_from: Option<String>,
    /// The conflicts of the import the user chose to replace, by name.
    /// Never chosen by the page.
    replace: BTreeSet<String>,
    /// The page asked what the key says and the owner has not answered.
    awaiting_key: bool,
    /// The page asked for the key by itself since the vault came to the
    /// state it is in. It asks once: a view without an answer is no reason
    /// to ask again.
    key_asked: bool,
    /// What was done last, if the page still says so.
    done: Option<Done>,
    /// Why the page says that something is wrong, if it does.
    said: Option<Said>,
    /// Whether the frame that is being built has said the problem at its
    /// place.
    problem_placed: bool,
    /// Whether the last frame said a problem under the band, where the user
    /// can close it.
    problem_under_band: bool,
    /// Something typed was sent and the owner has not answered. What was
    /// sent follows from the open form, or else from the state of the
    /// vault.
    sent: bool,
    /// How often the core said that a PIN went to the key since the
    /// request that is on its way left: each time the key waits to be
    /// touched. It says which touch the page asks for, and nothing else.
    touches: u8,
    /// What the way is called that the key which was to be added is
    /// already, as the core said with its refusal; data, fit to be shown.
    already: Option<String>,
    asked: Option<Asked>,
    /// How the vault stands as a whole, as the owner last said: its
    /// format, what its index found, and which hardware keys have answered
    /// for a new key. `None` until the owner has said so.
    health: Option<VaultHealth>,
    /// How the vault locks itself and how the master password may be
    /// tried, as the owner last said. `None` until it has said so. The
    /// page keeps no clock of its own: the owner reads it again when the
    /// page is shown and after every answer of the core.
    locking: Option<VaultLocking>,
    /// Whether the vault may be opened in this run at all, as far as it is
    /// known: from the start where that shut it, else from the owner with
    /// [`VaultPage::set_locking`]. While it is `None` the page shows no field
    /// for a secret ([`VaultPage::memory_shut`]).
    memory: Option<VaultMemory>,
    /// The page "AI" asked for the form that makes the seals anew
    /// ([`VaultPage::open_seals_anew`]) and it is not open yet: it opens as
    /// soon as the owner says the vault is open and a way in can be given.
    seals_anew_wanted: bool,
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
    /// How the page is laid out at the width it has.
    layout: PageLayout,
    /// How far the rail is scrolled: not at all, unless the window is too
    /// low for its notes.
    rail_scroll: ScrollHandle,
    /// Whether the frame that is shown has the rail. In a window too narrow
    /// for it the notes are blocks of the main part.
    rail_shown: bool,
    focus_handle: FocusHandle,
    _subscriptions: [Subscription; 6],
}

impl EventEmitter<VaultPageEvent> for VaultPage {}

impl LaidOut for VaultPage {
    fn page_layout(&mut self) -> &mut PageLayout {
        &mut self.layout
    }
}

impl HoldsVaultContent for VaultPage {
    const NAME: &'static str = "vault";

    /// Everything typed goes at once, and what an import had read of an
    /// export file. The form and the words of the page follow with the new
    /// state, which the owner reads next ([`VaultPage::set_view`]); that
    /// state says itself that the vault is locked.
    fn vault_locked(&mut self, cx: &mut Context<Self>) -> bool {
        self.clear_typed(cx);
        self.yes = false;
        self.forget_the_import();
        cx.notify();
        false
    }

    fn holds_vault_content(&self, cx: &App) -> bool {
        self.holds.is_some()
            || self
                .fields()
                .iter()
                .any(|field| !field.read(cx).text().is_empty())
    }
}

impl VaultPage {
    /// `memory`: whether the vault may be opened in this run, where that is
    /// known already ([`VaultMemory::SHUT_BY_START`]); else `None`, and the
    /// page asks for no secret before its owner has said so.
    pub fn new(view: VaultView, memory: Option<VaultMemory>, cx: &mut Context<Self>) -> Self {
        let (master, master_changes) = typed_field(true, cx);
        let (again, again_changes) = typed_field(true, cx);
        let (new_master, new_changes) = typed_field(true, cx);
        // A name is no secret: it is read while it is typed.
        let (name, name_changes) = typed_field(false, cx);
        let (pin, pin_changes) = typed_field(true, cx);
        let (proof_pin, proof_pin_changes) = typed_field(true, cx);
        let scroll = ScrollHandle::new();
        Self {
            view,
            master,
            again,
            new_master,
            name,
            pin,
            proof_pin,
            form: None,
            yes: false,
            proves_with: None,
            proof_choice: None,
            holds: None,
            reading_from: None,
            replace: BTreeSet::new(),
            awaiting_key: false,
            key_asked: false,
            done: None,
            said: None,
            problem_placed: false,
            problem_under_band: false,
            sent: false,
            touches: 0,
            already: None,
            asked: None,
            health: None,
            locking: None,
            memory,
            seals_anew_wanted: false,
            handles: HashMap::new(),
            order: Vec::new(),
            place: HashMap::new(),
            placed: 0,
            reveal: None,
            arrived_at: None,
            layout: PageLayout::new(&scroll),
            scroll,
            rail_scroll: ScrollHandle::new(),
            rail_shown: false,
            focus_handle: cx.focus_handle(),
            _subscriptions: [
                master_changes,
                again_changes,
                new_changes,
                name_changes,
                pin_changes,
                proof_pin_changes,
            ],
        }
    }

    pub fn view(&self) -> &VaultView {
        &self.view
    }

    /// The owner's list of Mimir's SSH keys, anew: a key was made or
    /// deleted. Only the list changes. This answers nothing the page asked
    /// for, so an open form and a request on its way stay as they are.
    /// What the profiles that log in with one of Mimir's keys are called:
    /// the question before deleting the vault names them.
    pub fn set_key_users(&mut self, users: Vec<String>, cx: &mut Context<Self>) {
        if self.view.key_users != users {
            self.view.key_users = users;
            cx.notify();
        }
    }

    pub fn set_ssh_keys(&mut self, keys: Vec<KeptKey>, cx: &mut Context<Self>) {
        if self.view.ssh_keys != keys {
            self.view.ssh_keys = keys;
            cx.notify();
        }
    }

    /// The rows of the list of SSH keys as they are shown. None where the
    /// page shows no list: without a vault, and while its state is not
    /// known.
    pub fn key_lines(&self) -> Vec<KeyLine> {
        if !self.lists() {
            return Vec::new();
        }
        self.view
            .ssh_keys
            .iter()
            .map(|key| KeyLine {
                // What the core hands out is data: made fit to be shown.
                name: as_data(&key.name),
                kind: crate::ssh_page::key_kind_text(key.kind),
            })
            .collect()
    }

    /// Whether removing this way would leave the vault with enough ways in:
    /// a master password, or at least two others. The core keeps to the
    /// same rule and refuses otherwise; an action that can never succeed
    /// is not offered.
    fn may_remove(&self, id: &str) -> bool {
        let left: Vec<&VaultWay> = self.view.ways.iter().filter(|way| way.id != id).collect();
        left.len() < self.view.ways.len()
            && (left
                .iter()
                .any(|way| way.kind == VaultWayKind::MasterPassword)
                || left.len() >= 2)
    }

    /// The owner's answer: the state as it is now. Clears what was typed
    /// and leaves an open form if the status changed, and takes back any
    /// refusal.
    ///
    /// A request with something typed in it that was not refused is done
    /// when this arrives: its form is gone, and the page says what was
    /// done. What the key says about itself, which the page asked for, is
    /// no such answer.
    pub fn set_view(&mut self, view: VaultView, cx: &mut Context<Self>) {
        let another_status = self.view.status != view.status;
        // The page asked what the key says, and this is what it says.
        let key_spoke = self.awaiting_key && view.key.is_some();
        if key_spoke {
            self.awaiting_key = false;
        }
        if self.view.key != view.key {
            self.forget_what_was_for_the_key();
        }
        let had_master = self.has_master();
        self.view = view;
        if key_spoke && !another_status {
            // The key spoke, the vault did not: a request that is on its
            // way is not answered by this, and what was said about the
            // last attempt stays to be read.
            self.forget_what_is_gone(cx);
            cx.notify();
            return;
        }
        // A vault that is being deleted is locked first, and the owner
        // reads the state at every lock: that is not the answer yet.
        if self.sent
            && self.view.status == Some(VaultStatus::Locked)
            && matches!(&self.form, Some(opened) if opened.form == Form::DeleteVault)
        {
            cx.notify();
            return;
        }
        // Whatever was asked, this is the answer.
        let answered = std::mem::take(&mut self.sent);
        if another_status {
            // What was typed was typed for a vault in another state, and
            // so was the form.
            let form = self.form.take().map(|opened| opened.form);
            self.clear_typed(cx);
            self.forget_the_import();
            self.said = None;
            self.yes = false;
            self.key_asked = false;
            // The vault is gone because the page asked for that.
            let deleted = answered
                && form == Some(Form::DeleteVault)
                && self.view.status == Some(VaultStatus::NotSetUp);
            self.done = deleted.then_some(Done::Deleted);
            // Another state is read from its first row.
            self.scroll.set_offset(point(px(0.), px(0.)));
        } else if answered {
            // The request was not refused: it is done, and its form with
            // it.
            if let Some(opened) = self.form.take() {
                self.clear_typed(cx);
                self.yes = false;
                self.done = match opened.form {
                    Form::AddKey | Form::SwapKey => Some(Done::Added),
                    Form::RemoveWay { .. } => Some(Done::Removed),
                    Form::KeepOnly => Some(Done::KeptOnly(self.view.ways.len())),
                    Form::ChangePassword if !had_master => Some(Done::MasterSet),
                    Form::ChangePassword => Some(Done::Changed),
                    Form::SealsAnew => Some(Done::SealsAnew),
                    Form::RecordKeyAnew => Some(Done::RecordKeyAnew),
                    // These two end in another state of the vault.
                    Form::KeyUnlock { .. } | Form::DeleteVault => None,
                    // Their owner says what came of them in words of its
                    // own (`exported`, `imported`, `answered`).
                    Form::Export | Form::Import | Form::NewKeyAnswer { .. } | Form::TakeOver => {
                        None
                    }
                };
            }
        } else if matches!(self.said, Some(Said::Refused(_))) {
            self.said = None;
        }
        self.forget_what_is_gone(cx);
        self.ask_the_key_on_arrival(cx);
        self.open_what_was_wanted(cx);
        cx.notify();
    }

    /// The page "AI" asks for the form that makes the seals anew
    /// (`docs/SPEC.md`, "Siegel neu anlegen"): the way in is given once
    /// more here, as for every heavy step of the vault. The form opens at
    /// once if the vault is open and a way in can be given, else as soon as
    /// the owner says so; a vault that is not open has no place for it, and
    /// the wish is gone then. Nothing is sent before the user sends the
    /// form.
    pub fn open_seals_anew(&mut self, cx: &mut Context<Self>) {
        self.seals_anew_wanted = true;
        self.open_what_was_wanted(cx);
        cx.notify();
    }

    /// The form the page "AI" asked for, once it has a place.
    fn open_what_was_wanted(&mut self, cx: &mut Context<Self>) {
        if !self.seals_anew_wanted {
            return;
        }
        match self.view.status {
            // Not known yet: the wish waits for the owner's word.
            None => {}
            Some(VaultStatus::Unlocked) => {
                if self.place_form(Form::SealsAnew, Stop::Back, cx) {
                    self.seals_anew_wanted = false;
                }
            }
            Some(_) => self.seals_anew_wanted = false,
        }
    }

    /// The owner's answer to [`VaultPageEvent::SealsAnewRequested`]: the
    /// seals are made anew. The form is done, and the page says that every
    /// entry that grants rights now waits on the page "AI".
    pub fn seals_made_anew(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.shown_form(), Some(Form::SealsAnew)) {
            return;
        }
        self.finish_form(cx);
        self.done = Some(Done::SealsAnew);
        cx.notify();
    }

    /// The owner's answer to a request that was refused.
    pub fn refuse(&mut self, refusal: VaultRefusal, cx: &mut Context<Self>) {
        // The request is answered: its action is there again. The fields
        // were emptied when the request left; what was typed since stays.
        self.sent = false;
        self.said = Some(Said::Refused(refusal));
        self.done = None;
        self.prove_again(refusal, cx);
        // After a word of the key the page asks it how it stands before it
        // shows a field for a PIN again: tries may be gone. That question
        // costs no try, and nothing else is sent by itself.
        let at_the_key = self.shown_form().is_some_and(|form| self.uses_key(form));
        if at_the_key && refusal.is_of_the_key() {
            self.ask_the_key(cx);
        }
        cx.notify();
    }

    /// The owner's word on how the vault stands as a whole: its format,
    /// what its index found, which hardware keys have answered for a new
    /// key. This answers nothing the page asked for: an open form and a
    /// request on its way stay as they are, unless the form has no place
    /// any more.
    pub fn set_health(&mut self, health: VaultHealth, cx: &mut Context<Self>) {
        if self.health.as_ref() != Some(&health) {
            self.health = Some(health);
            self.forget_what_is_gone(cx);
            cx.notify();
        }
    }

    /// How the vault stands as a whole, as the owner last said.
    pub fn health(&self) -> Option<&VaultHealth> {
        self.health.as_ref()
    }

    /// The owner's word on how the vault locks itself and how the master
    /// password may be tried now (`docs/SPEC.md`, "Selbstsperre des
    /// Tresors"). This answers nothing the page asked for: an open form
    /// and a request on its way stay as they are.
    pub fn set_locking(&mut self, locking: VaultLocking, cx: &mut Context<Self>) {
        if self.locking != Some(locking) {
            self.locking = Some(locking);
            // What the start shut stays shut, whatever is said later.
            let by_start = self.memory.is_some_and(|memory| memory.shut_by_start);
            self.memory = Some(VaultMemory {
                shut_by_start: by_start || locking.memory.shut_by_start,
                ..locking.memory
            });
            // Whether the vault may be opened in this run is part of it: a
            // form that would open it has no place while it may not.
            self.forget_what_is_gone(cx);
            // And one that waited for this word has its place now.
            self.open_what_was_wanted(cx);
            cx.notify();
        }
    }

    /// How Mimir's memory is protected in this run, where it is not, as
    /// the owner last said (`docs/SPEC.md`, "Tresor ohne Schutz des
    /// Speichers"). `None` while it is, or while the owner has not said.
    pub fn memory_unprotected(&self) -> Option<VaultMemory> {
        self.memory
            .filter(|memory| !memory.is_protected() || memory.shut_by_start)
    }

    /// Whether nobody has said yet if the vault may be opened in this run.
    pub fn memory_unknown(&self) -> bool {
        self.memory.is_none()
    }

    /// Whether the vault may not be opened in this run, as far as the page
    /// knows: the start shut it, the memory is not protected and the user has
    /// not chosen to open it anyway, or nobody has said yet how it stands
    /// (finding M6 of the review of 25 December 2026: the field was there
    /// until the answer came, and for good where none did). Nothing on the
    /// page then opens or sets it up, by a field or a key; the core refuses
    /// the same.
    pub fn memory_shut(&self) -> bool {
        self.memory.is_none_or(|memory| !memory.may_open())
    }

    /// What the page says of Mimir's memory where it is not protected,
    /// sentence by sentence in the order they are read: which part of the
    /// protection did not hold, what an open vault holds in that memory,
    /// and either what follows from opening it anyway or that the user
    /// chose so for this run. Empty while the memory is protected.
    pub fn memory_says(&self) -> Vec<String> {
        let Some(memory) = self.memory_unprotected() else {
            return Vec::new();
        };
        // Shut by the start: that is all there is to say, and there is
        // nothing to choose. Where to read more stands in the sentence.
        if memory.shut_by_start {
            return vec![
                t!("vault.start_shut").into_owned(),
                t!("vault.start_shut_nothing_typed").into_owned(),
                t!("vault.start_shut_what_to_do").into_owned(),
            ];
        }
        let mut sentences = Vec::new();
        if !memory.not_dumpable {
            sentences.push(t!("vault.memory_dumpable").into_owned());
        }
        if !memory.no_core_file {
            sentences.push(t!("vault.memory_core_file").into_owned());
        }
        sentences.push(t!("vault.memory_holds").into_owned());
        if memory.open_anyway {
            sentences.push(t!("vault.memory_chosen").into_owned());
        } else {
            sentences.push(t!("vault.memory_shut").into_owned());
            sentences.push(t!("vault.memory_consequence").into_owned());
            sentences.push(t!("vault.memory_this_run").into_owned());
        }
        sentences.push(t!("vault.memory_helper").into_owned());
        sentences
    }

    /// What the page says of the hardware keys whose PIN is not known to
    /// be part of what opens the vault, by their names (`docs/SPEC.md`,
    /// "Nach der Prüfung des Tresors", V-M2): what that means, and what
    /// helps. `None` where every key binds its PIN, where there is no key,
    /// and while the owner has not said how the vault stands.
    pub fn pin_says(&self) -> Option<String> {
        let keys = &self.health.as_ref()?.keys_without_pin;
        if keys.is_empty() {
            return None;
        }
        let names = Self::key_names(keys);
        Some(t!("vault.keys_without_pin", names = names).into_owned())
    }

    /// What the page says of the hardware keys whose way in the head of the
    /// vault says something else about the PIN than the vault keeps under
    /// its key: the file was changed by somebody else. `None` where none
    /// does, and while the vault is locked (only its key reads what it
    /// keeps).
    pub fn pin_changed_says(&self) -> Option<String> {
        let keys = &self.health.as_ref()?.keys_pin_changed;
        if keys.is_empty() {
            return None;
        }
        let names = Self::key_names(keys);
        Some(t!("vault.keys_pin_changed", names = names).into_owned())
    }

    /// What the page says of the hardware keys whose PIN is bound only as
    /// far as the key says of itself: nobody tried the key without the PIN
    /// when it was added. `None` where there is none.
    pub fn pin_claimed_says(&self) -> Option<String> {
        let keys = &self.health.as_ref()?.keys_pin_claimed;
        if keys.is_empty() {
            return None;
        }
        let names = Self::key_names(keys);
        Some(t!("vault.keys_pin_claimed", names = names).into_owned())
    }

    /// What the forms that make a new key of the vault say before they are
    /// sent, while a secret of Mimir's own is missing or does not open:
    /// what becomes final by sending (third review of 25 December 2026,
    /// VH3-M4). `None` while nothing is given up.
    pub fn gives_up_says(&self) -> Option<String> {
        let kinds = &self.health.as_ref()?.new_key_gives_up;
        if kinds.is_empty() {
            return None;
        }
        let what = kinds
            .iter()
            .map(|kind| match kind {
                VaultGivenUp::Seals => t!("vault.gives_up_seals"),
                VaultGivenUp::EarlierRecord => t!("vault.gives_up_record"),
                VaultGivenUp::IsolationMarks => t!("vault.gives_up_marks"),
                VaultGivenUp::WayRecord => t!("vault.gives_up_ways"),
                VaultGivenUp::Restrictions => t!("vault.gives_up_restrictions"),
                VaultGivenUp::LogEnds => t!("vault.gives_up_log_ends"),
            })
            .collect::<Vec<_>>()
            .join(" ");
        Some(t!("vault.new_key_gives_up", what = what).into_owned())
    }

    /// What the page says while the marks of isolation in the vault are
    /// missing or do not read: no client reads the record of any pane, and
    /// the way out is named (third review, VH3-M3). `None` otherwise.
    pub fn marks_unreadable_says(&self) -> Option<String> {
        self.health
            .as_ref()?
            .new_key_gives_up
            .contains(&VaultGivenUp::IsolationMarks)
            .then(|| t!("vault.marks_unreadable").into_owned())
    }

    /// What the page says of the sealed files of isolation that were set
    /// aside when the key of the record was made anew: how many, that they
    /// are kept and read by nothing, and what holds for clients since.
    /// `None` where there are none.
    pub fn set_aside_says(&self) -> Option<String> {
        let count = self.health.as_ref()?.record_set_aside;
        (count > 0).then(|| t!("vault.record_set_aside", count = count).into_owned())
    }

    /// Whether the record of the agents waits for the user to make its key
    /// anew, as the owner last said how the vault stands.
    pub fn record_orphaned(&self) -> bool {
        self.health
            .as_ref()
            .is_some_and(|health| health.record_orphaned)
    }

    /// What the page says where the ways in the head of the vault are
    /// others than the vault keeps under its key. `None` where they are the
    /// same, where the vault keeps no list, and while it is locked.
    pub fn ways_changed_says(&self) -> Option<String> {
        let health = self.health.as_ref()?;
        if !health.ways_changed {
            return None;
        }
        let said = t!("vault.ways_changed").into_owned();
        if health.ways_differing.is_empty() {
            return Some(said);
        }
        // The way of the master password has no name of its own.
        let names = health
            .ways_differing
            .iter()
            .map(|way| match way.kind {
                VaultWayKind::MasterPassword => way_kind_text(way.kind),
                VaultWayKind::HardwareKey => as_data(&way.name),
            })
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!(
            "{said} {}",
            t!("vault.ways_differing", names = names)
        ))
    }

    /// What the form that adds a key says while the ways read "changed":
    /// adding one makes the list as it stands the one the vault vouches
    /// for, so the list is shown and sending the form is the user's
    /// confirmation of it, which is written into the log (third review of
    /// 25 December 2026, VH3-M1). `None` while nothing differs.
    pub fn ways_confirm_says(&self) -> Option<String> {
        self.health
            .as_ref()
            .is_some_and(|health| health.ways_changed)
            .then(|| t!("vault.ways_confirm", ways = self.left_without()).into_owned())
    }

    /// What the page says where a change of the ways broke off, or where
    /// what the vault keeps of its ways is gone: neither is "changed from
    /// outside". `None` otherwise.
    pub fn ways_stand_says(&self) -> Option<String> {
        let health = self.health.as_ref()?;
        if health.ways_unvouched {
            Some(t!("vault.ways_unvouched").into_owned())
        } else if health.ways_interrupted {
            Some(t!("vault.ways_interrupted").into_owned())
        } else {
            None
        }
    }

    /// What the page says of the swap of this machine where memory that is
    /// swapped out can reach a disk in clear, or where that cannot be told
    /// (`docs/SPEC.md`, "Nach der Prüfung des Tresors", V-M1): Mimir does
    /// not lock its memory, so the key of an open vault can end up there.
    /// `None` where there is no swap, where all of it is encrypted or in
    /// memory, and while the owner has not said.
    pub fn swap_says(&self) -> Option<String> {
        match self.locking?.memory.swap {
            mimir_proto::VaultSwap::OnDisk => Some(t!("vault.swap_on_disk").into_owned()),
            mimir_proto::VaultSwap::Unknown => Some(t!("vault.swap_unknown").into_owned()),
            mimir_proto::VaultSwap::None | mimir_proto::VaultSwap::Kept => None,
        }
    }

    /// What the page says where the key of the vault is not in locked
    /// memory in this run, with the reason. `None` where it is, and while
    /// the owner has not said.
    pub fn key_memory_says(&self) -> Option<String> {
        match self.locking?.memory.key_memory {
            mimir_proto::VaultKeyMemory::Locked => None,
            mimir_proto::VaultKeyMemory::NotLockedLimit => {
                Some(t!("vault.key_memory_limit").into_owned())
            }
            mimir_proto::VaultKeyMemory::NotLocked => {
                Some(t!("vault.key_memory_not_locked").into_owned())
            }
        }
    }

    /// How the vault locks itself, as the owner last said.
    pub fn locking(&self) -> Option<VaultLocking> {
        self.locking
    }

    /// How long the open vault has until it locks itself, in a sentence;
    /// `None` while it is not open or the owner has not said.
    pub fn locks_in_says(&self) -> Option<String> {
        if self.view.status != Some(VaultStatus::Unlocked) {
            return None;
        }
        let locking = self.locking?;
        Some(match locking.locks_in_seconds {
            Some(seconds) => {
                let wait = wait_words(seconds);
                t!("vault.locks_in", wait = wait).into_owned()
            }
            None => t!("vault.locks_never_by_time").into_owned(),
        })
    }

    /// The time without use that holds in the place of the one chosen, and
    /// why, in a sentence; `None` where the choice holds as it is or the
    /// owner has not said (finding M7 of the third review).
    pub fn held_instead_says(&self) -> Option<String> {
        let locking = self.locking?;
        let held = locking.held_instead?;
        let words = auto_lock_text(held.auto_lock);
        Some(match held.why {
            // Mimir listens, and nobody has told it of a lock yet.
            VaultAutoLockWhy::ScreenLockNotHeard if noticed::listens(&locking) => {
                t!("vault.auto_lock_held_no_lock_yet", held = words).into_owned()
            }
            VaultAutoLockWhy::NotSealed => {
                t!("vault.auto_lock_held_not_sealed", held = words).into_owned()
            }
            VaultAutoLockWhy::ScreenLockNotHeard => {
                t!("vault.auto_lock_held_no_screen_lock", held = words).into_owned()
            }
            VaultAutoLockWhy::ShorterNotSealed => {
                t!("vault.auto_lock_held_shorter_not_sealed", held = words).into_owned()
            }
            VaultAutoLockWhy::SealedChoiceChanged => {
                t!("vault.auto_lock_held_sealed_choice_changed", held = words).into_owned()
            }
        })
    }

    /// What this run notices beside the time without use, as the core says it
    /// ([`noticed::sentences`]). `None` until the owner has said how the
    /// vault locks itself.
    pub fn noticed_says(&self) -> Option<String> {
        Some(noticed::sentences(&self.locking?).join(" "))
    }

    /// What the page says of the way of the master password after wrong
    /// ones, under its field while the vault is locked: how long until the
    /// next try, and that a hardware key still opens. `None` where no
    /// wrong one stands.
    pub fn master_wait_says(&self) -> Option<String> {
        if self.view.status != Some(VaultStatus::Locked) {
            return None;
        }
        let locking = self.locking.filter(|locking| locking.failed_attempts > 0)?;
        let count = locking.failed_attempts;
        let failed = if count == 1 {
            t!("vault.master_failed_one").into_owned()
        } else {
            t!("vault.master_failed", count = count).into_owned()
        };
        let mut sentences = vec![failed];
        if locking.password_wait_seconds > 0 {
            let wait = wait_words(locking.password_wait_seconds);
            if locking.password_closed {
                sentences.push(t!("vault.master_closed", wait = wait).into_owned());
            } else {
                sentences.push(t!("vault.master_wait", wait = wait).into_owned());
            }
        }
        if self.a_key_still_opens() {
            sentences.push(t!("vault.master_wait_key").into_owned());
        }
        Some(sentences.join(" "))
    }

    /// What the page says to a master password that was not tried: how
    /// long until the next try, as far as the owner has said, and that a
    /// hardware key still opens.
    fn try_later_text(&self) -> String {
        let seconds = self
            .locking
            .map_or(0, |locking| locking.password_wait_seconds);
        let mut sentences = vec![if seconds > 0 {
            let wait = wait_words(seconds);
            t!("vault.try_later", wait = wait).into_owned()
        } else {
            t!("vault.try_later_soon").into_owned()
        }];
        if self.a_key_still_opens() {
            sentences.push(t!("vault.master_wait_key").into_owned());
        }
        sentences.join(" ")
    }

    /// The owner's answer to [`VaultPageEvent::NewKeyAnswerRequested`] or
    /// [`VaultPageEvent::TakeOverRequested`]: it was done, and this is how
    /// the vault stands now. The form is done.
    pub fn answered(&mut self, health: VaultHealth, cx: &mut Context<Self>) {
        let done = match self.shown_form() {
            Some(Form::NewKeyAnswer { .. }) => Some(Done::Answered),
            Some(Form::TakeOver) => Some(Done::TakenOver),
            _ => None,
        };
        self.health = Some(health);
        if let (Some(done), true) = (done, self.sent) {
            self.finish_form(cx);
            self.done = Some(done);
        }
        self.forget_what_is_gone(cx);
        cx.notify();
    }

    /// The hardware keys that still have to answer before the request of
    /// this form can make a new key of the vault, in the order of the list.
    /// None where the form makes no new key, where the vault has said that
    /// it needs none (an older format changes in place), and while the
    /// owner has not said how the vault stands: the core then says so if
    /// one is missing.
    fn keys_to_answer(&self, form: &Form) -> Vec<VaultWay> {
        let Some(health) = &self.health else {
            return Vec::new();
        };
        let (needs, leaving) = match form {
            // A vault that has no master password gets one as a way more:
            // its key stays.
            Form::ChangePassword => {
                let new_key = health.layout == VaultLayout::Current && self.has_master();
                (new_key, None)
            }
            Form::RemoveWay { way } => (health.layout == VaultLayout::Current, Some(way.as_str())),
            Form::TakeOver => (true, None),
            _ => (false, None),
        };
        if !needs {
            return Vec::new();
        }
        health
            .keys_to_ask
            .iter()
            .filter(|way| Some(way.id.as_str()) != leaving)
            .cloned()
            .collect()
    }

    /// The names of these keys as the page shows them, one after another.
    fn key_names(keys: &[VaultWay]) -> String {
        keys.iter()
            .map(|way| as_data(&way.name))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Whether a key of the vault has still to answer for a new key.
    fn waits_for(&self, way: &str) -> bool {
        self.health
            .as_ref()
            .is_some_and(|health| health.keys_to_ask.iter().any(|key| key.id == way))
    }

    /// The owner's answer to [`VaultPageEvent::ExportRequested`]: the
    /// export is written, with this many secrets. The form is done.
    pub fn exported(&mut self, secrets: u32, cx: &mut Context<Self>) {
        if !matches!(self.shown_form(), Some(Form::Export)) {
            return;
        }
        self.finish_form(cx);
        self.done = Some(Done::Exported(secrets));
        cx.notify();
    }

    /// The owner's answer to [`VaultPageEvent::ImportReadRequested`]: what
    /// the file holds. The form shows it, and the user chooses per
    /// conflict; nothing is replaced that was not chosen. The passphrase
    /// is typed once more for the import itself: the page keeps none.
    pub fn show_import(&mut self, holds: ImportHolds, cx: &mut Context<Self>) {
        if !matches!(self.shown_form(), Some(Form::Import)) || !self.sent {
            return;
        }
        let Some(file) = self.reading_from.take() else {
            return;
        };
        self.sent = false;
        self.said = None;
        // The path stays with what was read from it, and the field that
        // held it is empty from here on, as every field is.
        self.clear_typed(cx);
        self.replace.clear();
        self.holds = Some((file, holds));
        cx.notify();
    }

    /// The owner's answer to [`VaultPageEvent::ImportRequested`]: what the
    /// import did. The form is done.
    pub fn imported(
        &mut self,
        added: u32,
        replaced: u32,
        kept: u32,
        same: u32,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.shown_form(), Some(Form::Import)) {
            return;
        }
        self.finish_form(cx);
        self.done = Some(Done::Imported {
            added,
            replaced,
            kept,
            same,
        });
        cx.notify();
    }

    /// The names of the conflicts the user chose to replace, in the order
    /// of the list. Empty unless an import shows what its file holds.
    pub fn chosen_to_replace(&self) -> Vec<String> {
        let Some((_, holds)) = &self.holds else {
            return Vec::new();
        };
        holds
            .conflicts
            .iter()
            .filter(|name| self.replace.contains(*name))
            .cloned()
            .collect()
    }

    /// What the page says an export takes along, where it says so: in the
    /// form of an export, and in the section of export and import of an
    /// open vault that keeps nothing an export could take.
    pub fn export_says(&self) -> Option<String> {
        let count = self.view.kept.len();
        let in_form = matches!(self.shown_form(), Some(Form::Export));
        let in_section = self.view.status == Some(VaultStatus::Unlocked)
            && !self.view.ways.is_empty()
            && !matches!(self.shown_form(), Some(Form::Import))
            && count == 0;
        (in_form || in_section).then(|| export_text(count))
    }

    /// What an import shows of the file it read, as the page names it: the
    /// secrets that are added, then those with another value than here,
    /// each in the order of the list. Empty unless an import shows what
    /// its file holds.
    pub fn import_names(&self) -> (Vec<String>, Vec<String>) {
        let Some((_, holds)) = &self.holds else {
            return (Vec::new(), Vec::new());
        };
        let named = |names: &[String]| -> Vec<String> {
            names.iter().map(|name| self.import_label(name)).collect()
        };
        (named(&holds.new), named(&holds.conflicts))
    }

    /// A form whose request is done: it is closed, and what was typed and
    /// chosen for it is gone.
    fn finish_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.sent = false;
        self.said = None;
        self.yes = false;
        self.forget_the_import();
        self.clear_typed(cx);
    }

    /// The sentence in the first row of the page: whether there is a vault
    /// and whether it is open.
    pub fn state(&self) -> String {
        state_text(self.view.status)
    }

    /// The rows of the list of secrets as they are shown. None where the
    /// page shows no list: without a vault, and while its state is not
    /// known.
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
                    secret: match &row.hop {
                        Some(host) => t!("vault.slot_hop", host = as_data(host)).into_owned(),
                        None => slot_text(row.slot),
                    },
                    known: row.name.is_some(),
                    asks_delete: asked == Some(index),
                }
            })
            .collect()
    }

    /// The rows of the list of ways as they are shown. None where the page
    /// shows no list: without a vault, and while its state is not known.
    pub fn way_lines(&self) -> Vec<WayLine> {
        if !self.lists() {
            return Vec::new();
        }
        self.view
            .ways
            .iter()
            .map(|way| WayLine {
                kind: way_kind_text(way.kind),
                // What the core hands out is data: made fit to be shown,
                // so that no name hides a part of itself.
                name: as_data(&way.name),
            })
            .collect()
    }

    /// What the page says is wrong, if it says so: the sentence it shows.
    pub fn problem(&self, cx: &App) -> Option<String> {
        self.current_problem(cx)
            .map(|problem| self.problem_text(problem))
    }

    /// The core says that a PIN goes to the hardware key now: the key
    /// blinks and waits to be touched. The page counts these words for the
    /// request it sent, so that it can say which touch this is. A word
    /// that belongs to no request of the page counts for none.
    pub fn key_waits(&mut self, cx: &mut Context<Self>) {
        if !self.sent {
            return;
        }
        self.touches = self.touches.saturating_add(1);
        cx.notify();
    }

    /// What the page says about touching the key while a request of an
    /// open form is at it; `None` while none is, and for a request that
    /// no key is asked for.
    pub fn touch_says(&self) -> Option<TouchLine> {
        let needed = self.touches_needed().filter(|_| self.sent)?;
        let (touch, of) = self.touch_of(needed);
        Some(TouchLine::of(touch, of))
    }

    /// How often the key is touched for the request of the open form:
    /// once for a proof and once to open the vault, three times to become a
    /// way in (the credential, its answer with the PIN, and once more
    /// without the PIN: the test whether the key needs it; decision of the
    /// main session of 25 December 2026, the page counts what the key
    /// really does). `None` for a form that asks no key.
    fn touches_needed(&self) -> Option<u8> {
        let proof = u8::from(self.proof_by() == Some(ProofBy::Key));
        match self.shown_form()? {
            Form::KeyUnlock { .. } | Form::NewKeyAnswer { .. } => Some(1),
            // The first step: the proving key alone.
            Form::AddKey if proof == 1 => Some(1),
            // And before that once for each hardware key that is a way in
            // already: is it this one?
            Form::AddKey | Form::SwapKey => Some(self.asked_first().saturating_add(3)),
            Form::ChangePassword | Form::KeepOnly => (proof == 1).then_some(1),
            Form::RemoveWay { .. }
            | Form::DeleteVault
            | Form::Export
            | Form::TakeOver
            | Form::SealsAnew
            | Form::RecordKeyAnew => (proof == 1).then_some(1),
            Form::Import => None,
        }
    }

    /// Which touch of how many the page names. A word too many is no touch
    /// more, but for a key that becomes a way in: one that refuses the
    /// protection of its PIN is asked for its credential once more without
    /// it, and that is a fourth touch the key really waits for (second
    /// review of 25 December 2026, VH2-L5). The page never says "3 of 3"
    /// while the key blinks a fourth time.
    fn touch_of(&self, needed: u8) -> (u8, u8) {
        let new_key = match self.shown_form() {
            Some(Form::SwapKey) => true,
            Some(Form::AddKey) => self.proof_by() != Some(ProofBy::Key),
            _ => false,
        };
        let one_more = new_key && self.touches == needed.saturating_add(1);
        if one_more {
            (self.touches, self.touches)
        } else {
            (self.touches.min(needed), needed)
        }
    }

    /// What stands where the action of a form stood while its request is
    /// at the key.
    fn touch_going_on(&self) -> Div {
        let needed = self.touches_needed().unwrap_or(1);
        let (touch, of) = self.touch_of(needed);
        touch_row(touch, of)
    }

    /// What the page says was done last, if it still says so.
    pub fn done(&self) -> Option<String> {
        self.done.map(Done::text)
    }

    /// What the page says about the hardware key that is plugged in, where
    /// a form shows it: sentence by sentence, in the order they are read.
    /// The tries that are left stand above them as a number.
    pub fn key_says(&self) -> Vec<String> {
        match self.view.key {
            None => vec![t!("vault.key_asking").into_owned()],
            Some(KeyStatus::Unavailable) => vec![keys_unavailable()],
            Some(KeyStatus::NoKey) => vec![t!("vault.key_none").into_owned()],
            Some(KeyStatus::NotSupported) => vec![t!("vault.key_unsupported").into_owned()],
            Some(KeyStatus::Ready { sends, .. }) => match sends {
                KeySends::Freely => Vec::new(),
                KeySends::AfterYes => vec![t!("vault.few_tries").into_owned()],
                KeySends::NotReserve => {
                    let mut said = vec![
                        t!("vault.reserve").into_owned(),
                        t!("vault.reserve_back").into_owned(),
                    ];
                    said.extend(self.other_ways_say(true));
                    said
                }
                // No hardware key is sent a PIN any more.
                KeySends::NotThisRun => {
                    let mut said = vec![t!("vault.run_limit").into_owned()];
                    said.extend(self.other_ways_say(false));
                    said.extend(self.only_keys_say());
                    said
                }
            },
        }
    }

    /// Whether the user gave the extra yes for the attempt that is being
    /// typed.
    pub fn says_yes(&self) -> bool {
        self.yes
    }

    /// How many characters the two fields hold: the master password, and
    /// the same again.
    pub fn typed(&self, cx: &App) -> [usize; 2] {
        let typed = self.typed_all(cx);
        [typed.master, typed.again]
    }

    /// How many characters each field holds, shown or not. This is all the
    /// page hands out of what is typed.
    pub fn typed_all(&self, cx: &App) -> Typed {
        let count = |field: &Entity<TextField>| field.read(cx).text().chars().count();
        Typed {
            master: count(&self.master),
            again: count(&self.again),
            new: count(&self.new_master),
            name: count(&self.name),
            pin: count(&self.pin),
            proof_pin: count(&self.proof_pin),
        }
    }

    /// Whether the state of the vault has the lists of what leads into it
    /// and of what is kept.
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

    /// The way with this id, if the vault has it.
    fn way(&self, id: &str) -> Option<&VaultWay> {
        self.view.ways.iter().find(|way| way.id == id)
    }

    /// The hardware keys that are ways in, in the order of the list.
    fn key_ways(&self) -> impl Iterator<Item = &VaultWay> {
        self.view
            .ways
            .iter()
            .filter(|way| way.kind == VaultWayKind::HardwareKey)
    }

    /// Whether a hardware key can open the vault as things stand: one is a
    /// way in, this run can talk to it, and Mimir still sends it a PIN.
    /// Where the plugged-in key is at its reserve, it takes a second one.
    fn a_key_still_opens(&self) -> bool {
        let sends = match self.view.key {
            Some(KeyStatus::Ready { sends, .. }) => Some(sends),
            _ => None,
        };
        let needed = match sends {
            Some(KeySends::NotThisRun) => return false,
            Some(KeySends::NotReserve) => 2,
            _ => 1,
        };
        self.keys_usable() && self.key_ways().count() >= needed
    }

    /// What else opens the vault where a hardware key does not: only what
    /// is a way in, sentence by sentence. `another_key`: whether a second
    /// hardware key would be sent a PIN.
    fn other_ways_say(&self, another_key: bool) -> Vec<String> {
        let mut sentences = Vec::new();
        if self.has_master() {
            sentences.push(t!("vault.other_way").into_owned());
        }
        if another_key && self.key_ways().count() >= 2 {
            sentences.push(t!("vault.other_way_key").into_owned());
        }
        sentences
    }

    /// Where this run sends no hardware key a PIN any more and nothing but
    /// hardware keys leads into the vault: that it stays shut until Mimir is
    /// started again.
    fn only_keys_say(&self) -> Option<String> {
        let only_keys = !self.has_master() && self.key_ways().next().is_some();
        only_keys.then(|| t!("vault.run_limit_only_keys").into_owned())
    }

    /// Whether the vault has the format of before, in which a changed way
    /// makes no new key of the vault.
    fn is_old_format(&self) -> bool {
        self.health
            .as_ref()
            .is_some_and(|health| health.layout == VaultLayout::Old)
    }

    /// What gives the vault a new key, and what that asks of the hardware
    /// keys: in the format of before only the takeover does.
    pub fn new_key_says(&self) -> String {
        if self.is_old_format() {
            t!("vault.new_key_explained_old").into_owned()
        } else {
            t!("vault.new_key_explained").into_owned()
        }
    }

    fn has_master(&self) -> bool {
        self.view
            .ways
            .iter()
            .any(|way| way.kind == VaultWayKind::MasterPassword)
    }

    /// By which way a way in is given once more in the open form, or in one
    /// that leaves no choice ([`VaultPage::proof_by_for`]).
    fn proof_by(&self) -> Option<ProofBy> {
        match self.shown_form() {
            Some(form) => self.proof_by_for(form),
            None => self.usual_proof(),
        }
    }

    /// Without a choice of the user's: the master password if the vault has
    /// one, else a hardware key.
    fn usual_proof(&self) -> Option<ProofBy> {
        if self.has_master() {
            Some(ProofBy::Master)
        } else if self.key_ways().next().is_some() {
            Some(ProofBy::Key)
        } else {
            None
        }
    }

    /// The key that is the proof: the one the user chose, if it is still a
    /// way in, else the first (of those that stay, where others go).
    fn proving_key(&self) -> Option<&VaultWay> {
        let chosen = self.proves_with.as_deref();
        self.key_ways()
            .find(|way| Some(way.id.as_str()) == chosen)
            .or_else(|| self.first_that_answered())
            .or_else(|| self.key_ways().next())
    }

    /// Whether this run can talk to hardware keys, as far as the owner has
    /// said. Until it has said so, nothing is offered that may not be
    /// there.
    fn keys_usable(&self) -> bool {
        matches!(self.view.key, Some(status) if status != KeyStatus::Unavailable)
    }

    /// Whether a way in can be given once more as things stand.
    fn can_prove(&self) -> bool {
        match self.proof_by() {
            Some(ProofBy::Master) => true,
            Some(ProofBy::Key) => self.keys_usable(),
            None => false,
        }
    }

    /// Whether the key takes a PIN from Mimir right now, with or without
    /// an extra yes.
    fn key_takes_pin(&self) -> bool {
        matches!(
            self.view.key,
            Some(KeyStatus::Ready {
                sends: KeySends::Freely | KeySends::AfterYes,
                ..
            })
        )
    }

    /// The form that is open, if one is.
    fn shown_form(&self) -> Option<&Form> {
        self.form.as_ref().map(|opened| &opened.form)
    }

    /// Whether a form sends a PIN to a key.
    fn uses_key(&self, form: &Form) -> bool {
        match form {
            Form::KeyUnlock { .. } | Form::AddKey | Form::SwapKey | Form::NewKeyAnswer { .. } => {
                true
            }
            Form::RemoveWay { .. }
            | Form::KeepOnly
            | Form::ChangePassword
            | Form::DeleteVault
            | Form::Export
            | Form::TakeOver
            | Form::SealsAnew
            | Form::RecordKeyAnew => self.proof_by_for(form) == Some(ProofBy::Key),
            Form::Import => false,
        }
    }

    /// Whether a form needs the extra yes before it is sent: few tries are
    /// left on the key it sends a PIN to.
    fn needs_yes(&self, form: &Form) -> bool {
        let few = matches!(
            self.view.key,
            Some(KeyStatus::Ready {
                sends: KeySends::AfterYes,
                ..
            })
        );
        few && self.uses_key(form)
    }

    /// Whether a form can be sent at all as things stand: nothing is sent
    /// to a key that takes no PIN.
    fn sendable(&self, form: &Form) -> bool {
        // An export of a vault that keeps no secret of a profile would
        // hold nothing.
        let holds_something = !matches!(form, Form::Export) || !self.view.kept.is_empty();
        // A new key of the vault is wrapped for every hardware key that
        // stays: until each has answered, the core would refuse.
        let keys_answered = self.keys_to_answer(form).is_empty();
        holds_something && keys_answered && (!self.uses_key(form) || self.key_takes_pin())
    }

    /// Whether the state of the vault has a place for a form: the vault is
    /// in the state the form is for, and the way it is about is there.
    fn has_place_for(&self, form: &Form) -> bool {
        // While the vault may not be opened in this run (an unprotected
        // memory without the user's choice, or a start that shut it), no
        // form has a place: every one of them takes a master password, a
        // PIN or a passphrase, and the core takes none of them then
        // (finding NT-M5 of the review of 25 December 2026). The page
        // says why instead.
        if self.memory_shut() {
            return false;
        }
        let open = self.view.status == Some(VaultStatus::Unlocked);
        match form {
            // Not while Mimir's memory is not protected and the user has
            // not chosen to open the vault anyway.
            Form::KeyUnlock { way } => {
                self.view.status == Some(VaultStatus::Locked)
                    && !self.memory_shut()
                    && self
                        .way(way)
                        .is_some_and(|way| way.kind == VaultWayKind::HardwareKey)
            }
            // Only an open vault, with a way in to prove it by. Whether the
            // seals read is the core's to say: the page "AI" asks for it.
            Form::SealsAnew => open && !self.view.ways.is_empty(),
            // Only while the owner says that the record is orphaned.
            Form::RecordKeyAnew => open && !self.view.ways.is_empty() && self.record_orphaned(),
            Form::AddKey => open && !self.view.ways.is_empty(),
            // Only on the proof of a key that is a way in.
            Form::SwapKey => open && self.key_ways().next().is_some(),
            // Only a way whose removal leaves enough ways in: the core
            // would refuse any other, always.
            Form::RemoveWay { way } => open && self.way(way).is_some() && self.may_remove(way),
            // A new key of the vault reads every secret into the memory.
            // Without a master password a key sets one, in an open vault.
            Form::ChangePassword => {
                let by_key = open && self.key_ways().next().is_some();
                self.lists() && (self.has_master() || by_key) && !self.memory_shut()
            }
            Form::KeepOnly => self.can_keep_only(open),
            Form::DeleteVault => self.lists() && !self.view.ways.is_empty(),
            // Only out of an open vault, with a way in to prove it by.
            Form::Export => open && !self.view.ways.is_empty(),
            // Only into an open vault, and like everything that manages
            // it only where the core has named its ways.
            Form::Import => open && !self.view.ways.is_empty(),
            // A key that is a way in and has not answered for a new key
            // yet. The vault may be locked: a new master password can be
            // given to a locked vault.
            Form::NewKeyAnswer { way } => {
                self.lists()
                    && self
                        .way(way)
                        .is_some_and(|way| way.kind == VaultWayKind::HardwareKey)
                    && self.waits_for(way)
            }
            // Only an open vault of an older format, and only where its
            // ways are named.
            Form::TakeOver => {
                open && !self.view.ways.is_empty()
                    && self
                        .health
                        .as_ref()
                        .is_some_and(|health| health.layout == VaultLayout::Old)
            }
        }
    }

    /// Whether the action that opens a form is there: the form has a
    /// place, could be finished as things stand, and nothing else is open
    /// or on its way.
    fn can_open(&self, form: &Form) -> bool {
        if self.form.is_some() || self.sent || !self.has_place_for(form) {
            return false;
        }
        match form {
            Form::KeyUnlock { .. } | Form::NewKeyAnswer { .. } => self.keys_usable(),
            Form::AddKey => self.keys_usable() && self.can_prove(),
            Form::RemoveWay { .. }
            | Form::KeepOnly
            | Form::DeleteVault
            | Form::TakeOver
            | Form::SealsAnew
            | Form::RecordKeyAnew => self.can_prove(),
            // An export that would hold nothing is not offered: the
            // section says why instead.
            Form::Export => self.can_prove() && !self.view.kept.is_empty(),
            Form::ChangePassword => self.has_master() || self.keys_usable(),
            // No action opens it: the first step leads here.
            Form::SwapKey => false,
            Form::Import => true,
        }
    }

    /// Whether the way in that is asked for once more was not typed.
    fn proof_missing(&self, cx: &App) -> bool {
        match self.proof_by() {
            Some(ProofBy::Master) => self.master.read(cx).text().is_empty(),
            Some(ProofBy::Key) => self.proof_pin.read(cx).text().is_empty(),
            None => true,
        }
    }

    /// Whether the form that deletes the vault holds what it asks for: a
    /// way in, and the name of the vault as the page shows it. Only then
    /// is the action that deletes on the page.
    fn delete_armed(&self, cx: &App) -> bool {
        !self.proof_missing(cx)
            && !self.view.name.is_empty()
            && self.name.read(cx).text() == self.view.name
    }

    /// What keeps the fields from being sent as they are, if anything.
    fn typed_problem(&self, cx: &App) -> Option<Problem> {
        if let Some(form) = self.shown_form() {
            return self.form_problem(form, cx);
        }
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

    /// What keeps a form from being sent as it is, if anything: the first
    /// thing that is missing, in the order the form is read. Nothing about
    /// a PIN but that there is one: what a PIN can be is the core's to say.
    fn form_problem(&self, form: &Form, cx: &App) -> Option<Problem> {
        let pin_missing = self.pin.read(cx).text().is_empty();
        let problem = match form {
            Form::KeyUnlock { .. } | Form::NewKeyAnswer { .. } => {
                pin_missing.then_some(Problem::PinEmpty)
            }
            Form::TakeOver | Form::SealsAnew | Form::RecordKeyAnew => {
                self.proof_missing(cx).then_some(Problem::ProofEmpty)
            }
            // The first of two steps: only the proving key.
            Form::AddKey if self.proof_by_for(form) == Some(ProofBy::Key) => {
                self.proof_missing(cx).then_some(Problem::ProofEmpty)
            }
            Form::AddKey | Form::SwapKey => {
                let proof_missing = matches!(form, Form::AddKey) && self.proof_missing(cx);
                if self.name.read(cx).text().trim().is_empty() {
                    Some(Problem::NameEmpty)
                } else if proof_missing {
                    Some(Problem::ProofEmpty)
                } else {
                    pin_missing.then_some(Problem::PinEmpty)
                }
            }
            Form::RemoveWay { .. } => self.proof_missing(cx).then_some(Problem::ProofEmpty),
            // A new master password is the user's choice, and then it is one
            // like any other.
            Form::KeepOnly => {
                let new = self.new_master.read(cx).text();
                let again = self.again.read(cx).text();
                if self.proof_missing(cx) {
                    Some(Problem::ProofEmpty)
                } else if !new.is_empty() && new.chars().count() < MIN_MASTER {
                    Some(Problem::Short)
                } else if new != again {
                    Some(Problem::Differ)
                } else {
                    None
                }
            }
            Form::ChangePassword => {
                let new = self.new_master.read(cx).text();
                let by_key = self.proof_by_for(form) == Some(ProofBy::Key);
                if by_key && self.proof_missing(cx) {
                    Some(Problem::ProofEmpty)
                } else if !by_key && self.master.read(cx).text().is_empty() {
                    Some(Problem::OldEmpty)
                } else if new.chars().count() < MIN_MASTER {
                    Some(Problem::Short)
                } else if new != self.again.read(cx).text() {
                    Some(Problem::Differ)
                } else {
                    None
                }
            }
            Form::DeleteVault => {
                if self.proof_missing(cx) {
                    Some(Problem::ProofEmpty)
                } else if self.name.read(cx).text() != self.view.name {
                    Some(Problem::NameDiffers)
                } else {
                    None
                }
            }
            // In the order of the form: the file, its passphrase twice,
            // then the way in once more.
            Form::Export => {
                let passphrase = self.new_master.read(cx).text();
                if self.name.read(cx).text().trim().is_empty() {
                    Some(Problem::FileEmpty)
                } else if passphrase.chars().count() < MIN_MASTER {
                    Some(Problem::PassphraseShort)
                } else if passphrase != self.again.read(cx).text() {
                    Some(Problem::PassphraseDiffer)
                } else if self.proof_missing(cx) {
                    Some(Problem::ProofEmpty)
                } else {
                    None
                }
            }
            // Before the file is read: its path and its passphrase. After:
            // the passphrase once more.
            Form::Import => {
                let no_file = self.holds.is_none() && self.name.read(cx).text().trim().is_empty();
                if no_file {
                    Some(Problem::FileEmpty)
                } else if self.new_master.read(cx).text().is_empty() {
                    Some(Problem::PassphraseEmpty)
                } else {
                    None
                }
            }
        };
        // The yes comes last: it is for an attempt that is ready otherwise.
        problem.or_else(|| (self.needs_yes(form) && !self.yes).then_some(Problem::NoYes))
    }

    /// The user closes what is said under the band. What did not work did
    /// not. `false` if nothing is said there: what is wrong with a field is
    /// said at the field for as long as it is so.
    fn close_problem(&mut self, cx: &mut Context<Self>) -> bool {
        let problem = self.current_problem(cx).filter(|_| self.problem_under_band);
        let Some(problem) = problem else {
            return false;
        };
        closing::keep(self.problem_text(problem), cx);
        self.said = None;
        cx.notify();
        true
    }

    /// The key: closes the message of the page, or leaves the key to the
    /// window.
    fn close_message(&mut self, _: &CloseMessage, _: &mut Window, cx: &mut Context<Self>) {
        if !self.close_problem(cx) {
            cx.propagate();
        }
    }

    /// What the page says is wrong right now.
    fn current_problem(&self, cx: &App) -> Option<Problem> {
        match self.said? {
            Said::Tried => self.typed_problem(cx),
            Said::Refused(refusal) => Some(match refusal {
                VaultRefusal::Wrong => Problem::Wrong,
                VaultRefusal::Failed => Problem::Failed,
                VaultRefusal::WrongProof => Problem::WrongProof,
                VaultRefusal::WrongName => Problem::WrongName,
                VaultRefusal::TooFewWays => Problem::TooFewWays,
                VaultRefusal::KeyAlreadyAWay => Problem::KeyAlready,
                VaultRefusal::KeysNotApart => Problem::KeysNotApart,
                VaultRefusal::ProofOver => Problem::ProofOver,
                VaultRefusal::NameRefused => Problem::NameRefused,
                VaultRefusal::NotThisKey => Problem::NotThisKey,
                VaultRefusal::Busy => Problem::Busy,
                VaultRefusal::KeyHeld { why, tries } => Problem::Held(why, tries),
                VaultRefusal::KeyRefused { why, tries } => Problem::Refused(why, tries),
                VaultRefusal::NoPlace => Problem::NoPlace,
                VaultRefusal::WrongPassphrase => Problem::WrongPassphrase,
                VaultRefusal::NotAnExport => Problem::NotAnExport,
                VaultRefusal::KeysNeeded => Problem::KeysNeeded,
                VaultRefusal::MasterNeeded => Problem::MasterNeeded,
                VaultRefusal::Inconsistent => Problem::Inconsistent,
                VaultRefusal::TryLater => Problem::TryLater,
                VaultRefusal::PlaceRefused => Problem::PlaceRefused,
                VaultRefusal::NoHardLinks => Problem::NoHardLinks,
            }),
        }
    }

    /// A problem in words.
    fn problem_text(&self, problem: Problem) -> String {
        let by_key = self.proof_by() == Some(ProofBy::Key);
        match problem {
            Problem::Short => {
                let count = MIN_MASTER;
                t!("vault.problem_short", count = count).into_owned()
            }
            Problem::Differ => t!("vault.problem_differ").into_owned(),
            Problem::Empty => t!("vault.problem_empty").into_owned(),
            Problem::Wrong => t!("vault.wrong").into_owned(),
            Problem::Failed => t!("vault.failed").into_owned(),
            Problem::OldEmpty => t!("vault.problem_old_empty").into_owned(),
            Problem::ProofEmpty if by_key => t!("vault.problem_pin_empty").into_owned(),
            Problem::ProofEmpty => t!("vault.problem_empty").into_owned(),
            Problem::PinEmpty => t!("vault.problem_pin_empty").into_owned(),
            Problem::NameEmpty => t!("vault.problem_name_empty").into_owned(),
            Problem::NameDiffers => t!("vault.problem_name_differs").into_owned(),
            Problem::NoYes => t!("vault.problem_no_yes").into_owned(),
            Problem::WrongProof if by_key => t!("vault.wrong_proof_key").into_owned(),
            Problem::WrongProof => t!("vault.wrong_proof_master").into_owned(),
            Problem::WrongName => t!("vault.wrong_name").into_owned(),
            Problem::TooFewWays => {
                let left = self.left_without();
                t!("vault.too_few_ways", left = left).into_owned()
            }
            Problem::KeyAlready => self.key_already_text(),
            Problem::KeysNotApart => t!("vault.keys_not_apart_refused").into_owned(),
            Problem::ProofOver => t!("vault.proof_over").into_owned(),
            Problem::NameRefused => t!("vault.name_refused").into_owned(),
            Problem::NotThisKey => t!("vault.not_this_key").into_owned(),
            Problem::Busy => t!("vault.busy").into_owned(),
            // Nothing was sent, so nothing is said to be unknown: the
            // count is added where it was read.
            Problem::Held(why, tries) => {
                let mut sentences = vec![held_text(why)];
                if tries.is_some() {
                    sentences.push(tries_text(tries));
                }
                if why == KeyHeld::RunLimit {
                    sentences.extend(self.only_keys_say());
                }
                sentences.join(" ")
            }
            Problem::Refused(why, tries) => {
                let mut sentences = vec![refused_text(why)];
                // Where a PIN went to the key and the count cannot be
                // read, that is said: a try may be gone.
                let may_have_cost = matches!(
                    why,
                    KeyRefusal::WrongPin
                        | KeyRefusal::NeedsReplug
                        | KeyRefusal::NotTouched
                        | KeyRefusal::Other
                );
                if tries.is_some() || may_have_cost {
                    sentences.push(tries_text(tries));
                }
                if why == KeyRefusal::Locked {
                    sentences.extend(self.other_ways_say(true));
                }
                sentences.join(" ")
            }
            Problem::FileEmpty => t!("vault.problem_file_empty").into_owned(),
            Problem::PassphraseShort => {
                let count = MIN_MASTER;
                t!("vault.problem_passphrase_short", count = count).into_owned()
            }
            Problem::PassphraseDiffer => t!("vault.problem_passphrase_differ").into_owned(),
            Problem::PassphraseEmpty => t!("vault.problem_passphrase_empty").into_owned(),
            Problem::NoPlace => t!("vault.export_no_place").into_owned(),
            Problem::WrongPassphrase => t!("vault.import_wrong_passphrase").into_owned(),
            Problem::NotAnExport => t!("vault.import_not_an_export").into_owned(),
            Problem::KeysNeeded => t!("vault.keys_needed").into_owned(),
            Problem::MasterNeeded => t!("vault.master_needed").into_owned(),
            Problem::Inconsistent => t!("vault.inconsistent").into_owned(),
            Problem::TryLater => self.try_later_text(),
            Problem::PlaceRefused => t!("vault.place_refused").into_owned(),
            Problem::NoHardLinks => t!("vault.no_hard_links").into_owned(),
        }
    }

    /// The ways that would be left without the one the open form removes,
    /// in words: what the core weighed when it kept the way.
    fn left_without(&self) -> String {
        let removed = match self.shown_form() {
            Some(Form::RemoveWay { way }) => Some(way.as_str()),
            _ => None,
        };
        let left: Vec<String> = self
            .view
            .ways
            .iter()
            .filter(|way| Some(way.id.as_str()) != removed)
            .map(|way| match way.kind {
                VaultWayKind::MasterPassword => t!("vault.left_master").into_owned(),
                VaultWayKind::HardwareKey => {
                    let name = as_data(&way.name);
                    t!("vault.left_key", name = name).into_owned()
                }
            })
            .collect();
        if left.is_empty() {
            t!("vault.left_nothing").into_owned()
        } else {
            left.join(", ")
        }
    }

    /// Where a problem is said, if it has a place of its own. Whether the
    /// frame shows that place is found out while the frame is built.
    fn place_of(&self, problem: Problem) -> Option<Place> {
        let changing = matches!(self.shown_form(), Some(Form::ChangePassword));
        let keeping = matches!(self.shown_form(), Some(Form::KeepOnly));
        let proof = match self.proof_by() {
            Some(ProofBy::Key) => Stop::ProofPin,
            _ => Stop::Proof,
        };
        let place = match problem {
            Problem::Short if changing || keeping => Place::Field(Stop::New),
            Problem::Differ if changing || keeping => Place::Field(Stop::NewAgain),
            Problem::Wrong if changing => Place::Field(Stop::Old),
            // A master password that was not tried: at the field it was
            // typed in, the old one where it is changed, the proof in a
            // form that asks for one.
            Problem::TryLater if changing => Place::Field(Stop::Old),
            Problem::TryLater if self.form.is_some() => Place::Field(proof),
            Problem::Short | Problem::Empty | Problem::Wrong | Problem::TryLater => {
                Place::Field(Stop::Master)
            }
            Problem::Differ => Place::Field(Stop::Again),
            Problem::OldEmpty => Place::Field(Stop::Old),
            Problem::ProofEmpty | Problem::WrongProof => Place::Field(proof),
            Problem::PinEmpty => Place::Field(Stop::Pin),
            Problem::NameEmpty | Problem::NameRefused => Place::Field(Stop::Name),
            Problem::NameDiffers | Problem::WrongName => Place::Field(Stop::DeleteName),
            Problem::NoYes => Place::Yes,
            Problem::TooFewWays
            | Problem::KeysNotApart
            | Problem::KeysNeeded
            | Problem::MasterNeeded
            | Problem::Inconsistent => Place::Answers,
            Problem::NotThisKey
            | Problem::ProofOver
            | Problem::KeyAlready
            | Problem::Busy
            | Problem::Held(..)
            | Problem::Refused(..) => Place::Key,
            // After the file was read its path is no field any more: what
            // is said of it stands under the band.
            Problem::FileEmpty | Problem::NoPlace | Problem::NotAnExport => {
                Place::Field(Stop::File)
            }
            Problem::PassphraseShort | Problem::PassphraseEmpty | Problem::WrongPassphrase => {
                Place::Field(Stop::Passphrase)
            }
            Problem::PassphraseDiffer => Place::Field(Stop::PassphraseAgain),
            // What the core refused without a reason is about no field:
            // the page does not know that what was typed is at fault. Nor
            // is the place of the vault on disk.
            Problem::Failed | Problem::PlaceRefused | Problem::NoHardLinks => return None,
        };
        Some(place)
    }

    /// The sentence that says what is wrong, if this is the place it is
    /// said at. The frame that is being built has then said it.
    fn said_at(&mut self, place: Place, problem: Option<Problem>) -> Option<Div> {
        let problem = problem.filter(|problem| self.place_of(*problem) == Some(place))?;
        self.problem_placed = true;
        Some(problem_line(self.problem_text(problem)))
    }

    /// A field tells that its text is another one.
    fn typed_changed(&mut self, cx: &mut Context<Self>) {
        // What was said of what a field held then is not said of what it
        // holds now. What the key said to an attempt stays until the next
        // one leaves: it is read while the next PIN is typed.
        if matches!(
            self.said,
            Some(Said::Refused(
                VaultRefusal::Wrong
                    | VaultRefusal::WrongProof
                    | VaultRefusal::WrongName
                    | VaultRefusal::NameRefused
                    | VaultRefusal::NoPlace
                    | VaultRefusal::WrongPassphrase
                    | VaultRefusal::NotAnExport
            ))
        ) {
            self.said = None;
        }
        cx.notify();
    }

    /// Every field of the page, shown or not.
    fn fields(&self) -> [&Entity<TextField>; 6] {
        [
            &self.master,
            &self.again,
            &self.new_master,
            &self.name,
            &self.pin,
            &self.proof_pin,
        ]
    }

    /// Empties every field, also those that are not shown. A field wipes
    /// what it gives up.
    fn clear_typed(&self, cx: &mut Context<Self>) {
        for field in self.fields() {
            // The fields do not tell of a text they were given.
            field.update(cx, |field, cx| field.set_text("", cx));
        }
    }

    /// What an import read of an export file, the path it was read from,
    /// and what the user chose for it.
    fn forget_the_import(&mut self) {
        self.holds = None;
        self.reading_from = None;
        self.replace.clear();
    }

    /// Empties every masked field, also those that are not shown: all but
    /// the one for a name or a path, which is no secret.
    fn clear_secrets(&self, cx: &mut Context<Self>) {
        for field in self.fields() {
            if field != &self.name {
                field.update(cx, |field, cx| field.set_text("", cx));
            }
        }
    }

    /// The master password on its way to the owner. The fields are empty
    /// from here on.
    fn take_master(&self, cx: &mut Context<Self>) -> SecretText {
        let master = secret_in(&self.master, cx);
        self.clear_typed(cx);
        master
    }

    /// The way in that was typed once more, as it goes to the owner.
    fn proof(&self, confirmed: bool, cx: &App) -> Option<VaultProof> {
        match self.proof_by()? {
            ProofBy::Master => Some(VaultProof::Master {
                master: secret_in(&self.master, cx),
            }),
            ProofBy::Key => Some(VaultProof::Key {
                way: self.proving_key()?.id.clone(),
                pin: secret_in(&self.proof_pin, cx),
                confirmed,
            }),
        }
    }

    /// Asks the owner what the key says. Until it has answered, the page
    /// knows nothing of the key: what it said before may not hold any
    /// more.
    fn ask_the_key(&mut self, cx: &mut Context<Self>) {
        self.view.key = None;
        self.awaiting_key = true;
        self.forget_what_was_for_the_key();
        cx.emit(VaultPageEvent::KeyStatusRequested);
    }

    /// The key says something else than it did, or is asked anew: what
    /// was chosen and tried with its old word before the eyes is gone. A
    /// yes was for the number that stood there, and what the page said was
    /// missing in a form at the key was missing in fields that form may
    /// not show any more. What the core or the key answered to a request
    /// stays to be read.
    fn forget_what_was_for_the_key(&mut self) {
        self.yes = false;
        let at_the_key = self.shown_form().is_some_and(|form| self.uses_key(form));
        if at_the_key && self.said == Some(Said::Tried) {
            self.said = None;
        }
    }

    /// Asks for the key by itself, once, when the vault has come to a
    /// state in which a key could do something and nothing is known of the
    /// key: whether this run can talk to keys decides what is offered.
    fn ask_the_key_on_arrival(&mut self, cx: &mut Context<Self>) {
        let could_do_something = match self.view.status {
            // A key could be added.
            Some(VaultStatus::Unlocked) => !self.view.ways.is_empty(),
            // A key that is a way in could open the vault.
            Some(VaultStatus::Locked) => self.key_ways().next().is_some(),
            _ => false,
        };
        // Not while a question to the key is on its way already.
        let unknown = self.view.key.is_none() && !self.awaiting_key;
        if could_do_something && unknown && !self.key_asked {
            self.key_asked = true;
            self.ask_the_key(cx);
        }
    }

    /// What is about something that is gone is gone with it: a question
    /// about a secret, and a form about a way or for another state.
    fn forget_what_is_gone(&mut self, cx: &mut Context<Self>) {
        let gone = self
            .asked
            .as_ref()
            .is_some_and(|asked| !self.lists() || self.row_of(&asked.question).is_none());
        if gone {
            self.asked = None;
        }
        let stale = self
            .shown_form()
            .is_some_and(|form| !self.has_place_for(form));
        if stale {
            self.form = None;
            self.clear_typed(cx);
            self.yes = false;
            self.said = None;
        }
    }

    /// The action that sets the vault up: sends the master password once
    /// it is long enough and typed the same twice. Else nothing is sent,
    /// and the page says which of the two it is at the field it is about.
    fn set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The click may be older than the state, and a request that is not
        // answered is not sent again. A vault set up is open: not while
        // the memory is not protected and nobody chose so.
        if self.view.status != Some(VaultStatus::NotSetUp) || self.sent || self.memory_shut() {
            return;
        }
        match self.typed_problem(cx) {
            Some(problem) => {
                self.said = Some(Said::Tried);
                let at = match self.place_of(problem) {
                    Some(Place::Field(stop)) => stop,
                    _ => Stop::Master,
                };
                if at == Stop::Again {
                    // It is typed again as a whole: typing replaces it.
                    self.again.update(cx, |field, cx| field.select_all(cx));
                }
                self.focus_stop(at, window, cx);
            }
            None => {
                let master = self.take_master(cx);
                self.said = None;
                self.done = None;
                self.sent = true;
                self.touches = 0;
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
        // Not while a form has the slot: the field is not shown then. Nor
        // while the vault may not be opened in this run.
        if self.view.status != Some(VaultStatus::Locked)
            || self.sent
            || self.form.is_some()
            || self.memory_shut()
        {
            return;
        }
        if self.typed_problem(cx).is_some() {
            self.said = Some(Said::Tried);
        } else {
            let master = self.take_master(cx);
            self.said = None;
            self.done = None;
            self.sent = true;
            self.touches = 0;
            cx.emit(VaultPageEvent::UnlockRequested(master));
        }
        // Either way the next thing is typed: after a master password that
        // was wrong, the keyboard is where the next one goes.
        self.focus_stop(Stop::Master, window, cx);
    }

    /// The user's word that the missing vault is gone: only while it is
    /// missing. The page shows how the vault stands once the owner read it
    /// anew (then "not set up", with the set-up).
    fn confirm_gone(&mut self, cx: &mut Context<Self>) {
        if self.view.status != Some(VaultStatus::Missing) {
            return;
        }
        self.asked = None;
        self.said = None;
        cx.emit(VaultPageEvent::GoneConfirmed);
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
    /// form, an open question and what the page said do not stay behind on
    /// a page that is not shown.
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.clear_typed(cx);
        if let Some(opened) = self.form.take() {
            self.forget_the_proof(&opened.form, cx);
        }
        self.yes = false;
        self.asked = None;
        self.said = None;
        self.done = None;
        // A request the owner never answered does not keep the action away
        // from whoever comes back.
        self.sent = false;
        self.awaiting_key = false;
        self.key_asked = false;
        self.seals_anew_wanted = false;
        // Where the keyboard goes from here is up to the owner.
        cx.emit(VaultPageEvent::Closed);
        cx.notify();
    }

    /// Escape: leaves the open form and sends nothing, or without a form
    /// the page.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() {
            self.cancel_form(window, cx);
        } else {
            self.leave(cx);
        }
    }

    /// Opens a form in the slot. What was typed elsewhere was typed for
    /// something else: it is gone, and so is what the page said.
    fn open_form(&mut self, form: Form, from: Stop, window: &mut Window, cx: &mut Context<Self>) {
        if self.place_form(form, from, cx) {
            self.focus_handle.focus(window, cx);
        }
    }

    /// Opens a form in the slot, if it can be opened as things stand:
    /// whether it was. The keyboard arrives in it as it arrives on the
    /// page, in its first field once that is shown.
    fn place_form(&mut self, form: Form, from: Stop, cx: &mut Context<Self>) -> bool {
        // The click may be older than the state.
        if !self.can_open(&form) {
            return false;
        }
        self.clear_typed(cx);
        self.asked = None;
        self.said = None;
        self.yes = false;
        // What an earlier import read and chose is not this one's.
        self.forget_the_import();
        self.proof_choice = None;
        let uses_key = self.uses_key(&form);
        self.form = Some(Opened { form, from });
        if uses_key {
            // Before there is a field for a PIN, the key says how it
            // stands.
            self.ask_the_key(cx);
        }
        // The form stands at the top of the main part, and the keyboard
        // arrives in it as it arrives on the page: in its first field once
        // that is shown.
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.arrived_at = None;
        cx.notify();
        true
    }

    /// Leaves the open form and sends nothing. What was typed in it is
    /// gone. The keyboard goes back to where the form was opened from.
    fn cancel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(opened) = self.form.take() else {
            return;
        };
        self.forget_the_proof(&opened.form, cx);
        self.clear_typed(cx);
        self.yes = false;
        self.said = None;
        // A request the owner has not answered does not keep the actions
        // away. Its answer is shown when it comes.
        self.sent = false;
        self.focus_stop(opened.from, window, cx);
    }

    /// The action of a form: sends what the form holds, once everything it
    /// asks for is there. Else nothing is sent, and the page says what is
    /// missing at the place it is missing.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.shown_form().cloned() else {
            return;
        };
        // A request that is not answered is not sent again, the click may
        // be older than the state, and nothing is sent to a key that takes
        // no PIN.
        if self.sent || !self.has_place_for(&form) || !self.sendable(&form) {
            return;
        }
        // Nor is what the core would refuse: the form says what is missing
        // in the place of its action.
        if form == Form::KeepOnly && !self.keep_plan(cx).can_be_done() {
            return;
        }
        if let Some(problem) = self.form_problem(&form, cx) {
            self.said = Some(Said::Tried);
            match self.place_of(problem) {
                Some(Place::Field(stop)) => {
                    if matches!(stop, Stop::NewAgain | Stop::PassphraseAgain) {
                        // It is typed again as a whole: typing replaces it.
                        self.again.update(cx, |field, cx| field.select_all(cx));
                    }
                    self.focus_stop(stop, window, cx);
                }
                Some(Place::Yes) => self.focus_stop(Stop::Confirm, window, cx),
                _ => {}
            }
            cx.notify();
            return;
        }
        // The yes counts only where it was asked for, and it was given for
        // this attempt.
        let confirmed = self.needs_yes(&form) && self.yes;
        // A path is no secret: after a "no" it is there to be corrected.
        let keeps_path = matches!(form, Form::Export | Form::Import);
        let event = match form {
            Form::KeyUnlock { way } => VaultPageEvent::UnlockWithKeyRequested {
                way,
                pin: secret_in(&self.pin, cx),
                confirmed,
            },
            Form::NewKeyAnswer { way } => VaultPageEvent::NewKeyAnswerRequested {
                way,
                pin: secret_in(&self.pin, cx),
                confirmed,
            },
            Form::TakeOver => {
                let Some(proof) = self.proof(confirmed, cx) else {
                    return;
                };
                VaultPageEvent::TakeOverRequested { proof }
            }
            Form::SealsAnew => {
                let Some(proof) = self.proof(confirmed, cx) else {
                    return;
                };
                VaultPageEvent::SealsAnewRequested { proof }
            }
            Form::RecordKeyAnew => {
                let Some(proof) = self.proof(confirmed, cx) else {
                    return;
                };
                VaultPageEvent::RecordKeyAnewRequested { proof }
            }
            Form::AddKey | Form::SwapKey => {
                let proof = if matches!(form, Form::SwapKey) {
                    Some(VaultProof::Before {})
                } else {
                    self.proof(confirmed, cx)
                };
                let proof = match proof {
                    None => return,
                    // The first step: the proving key alone.
                    Some(VaultProof::Key {
                        way,
                        pin,
                        confirmed,
                    }) => {
                        let prove = VaultPageEvent::ProveForNewKeyRequested {
                            way,
                            pin,
                            confirmed,
                        };
                        self.send_off(prove, false, window, cx);
                        return;
                    }
                    Some(proof) => proof,
                };
                VaultPageEvent::AddKeyRequested {
                    proof,
                    // As typed: whether it is a name is the core's to say.
                    name: self.name.read(cx).text().to_owned(),
                    pin: secret_in(&self.pin, cx),
                    confirmed,
                }
            }
            Form::RemoveWay { way } => {
                let Some(proof) = self.proof(confirmed, cx) else {
                    return;
                };
                VaultPageEvent::RemoveWayRequested { proof, way }
            }
            Form::KeepOnly => {
                let Some(proof) = self.proof(confirmed, cx) else {
                    return;
                };
                let typed = !self.new_master.read(cx).text().is_empty();
                VaultPageEvent::KeepOnlyRequested {
                    proof,
                    // The very ways the warning named.
                    drop: self.keep_plan(cx).drop,
                    new: typed.then(|| secret_in(&self.new_master, cx)),
                }
            }
            Form::ChangePassword => match self.proof(confirmed, cx) {
                Some(VaultProof::Key {
                    way,
                    pin,
                    confirmed,
                }) => VaultPageEvent::SetMasterByKeyRequested {
                    way,
                    pin,
                    confirmed,
                    new: secret_in(&self.new_master, cx),
                },
                _ => VaultPageEvent::ChangePasswordRequested {
                    old: secret_in(&self.master, cx),
                    new: secret_in(&self.new_master, cx),
                },
            },
            Form::DeleteVault => {
                let Some(proof) = self.proof(confirmed, cx) else {
                    return;
                };
                VaultPageEvent::DeleteVaultRequested {
                    proof,
                    name: self.name.read(cx).text().to_owned(),
                }
            }
            Form::Export => {
                let Some(proof) = self.proof(confirmed, cx) else {
                    return;
                };
                VaultPageEvent::ExportRequested {
                    proof,
                    // As typed: whether it is a place for an export is
                    // the core's to say.
                    file: self.name.read(cx).text().trim().to_owned(),
                    passphrase: secret_in(&self.new_master, cx),
                }
            }
            Form::Import => match &self.holds {
                // First the file is read and what it holds is shown.
                None => {
                    let file = self.name.read(cx).text().trim().to_owned();
                    self.reading_from = Some(file.clone());
                    VaultPageEvent::ImportReadRequested {
                        file,
                        passphrase: secret_in(&self.new_master, cx),
                    }
                }
                // Then it is imported from where it was read, with the
                // conflicts the user chose and no other.
                Some((file, _)) => VaultPageEvent::ImportRequested {
                    file: file.clone(),
                    passphrase: secret_in(&self.new_master, cx),
                    replace: self.chosen_to_replace(),
                },
            },
        };
        self.send_off(event, keeps_path, window, cx);
    }

    /// Hands the request of a form to the owner; from here on the page waits
    /// for the answer.
    fn send_off(
        &mut self,
        event: VaultPageEvent,
        keeps_path: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Every field is empty from here on, and the page keeps nothing to
        // try again with, but the path of a file. The yes was for this
        // attempt.
        if keeps_path {
            self.clear_secrets(cx);
        } else {
            self.clear_typed(cx);
        }
        self.yes = false;
        self.said = None;
        self.done = None;
        self.sent = true;
        // The key has not been handed anything for this request yet.
        self.touches = 0;
        cx.emit(event);
        // The action makes room for what goes on: the keyboard is not left
        // on it.
        if let Some(stop) = self.home() {
            self.focus_stop(stop, window, cx);
        }
        cx.notify();
    }

    /// Enter in a field of a form: on to the next field while that is
    /// still empty, where nothing is wrong yet and nothing is said to be.
    /// In the last field it does what the action of the form does, except
    /// where that removes or deletes: there it goes to the answer that
    /// keeps, and what removes or deletes has to be chosen.
    fn form_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // No second attempt while the first is on its way.
        if self.sent {
            return;
        }
        let fields: Vec<Stop> = self
            .order
            .iter()
            .copied()
            .filter(|stop| self.field(*stop).is_some())
            .collect();
        let at = self
            .focused_stop(window, cx)
            .and_then(|stop| fields.iter().position(|other| *other == stop));
        let next = at
            .and_then(|at| fields.get(at + 1).copied())
            .filter(|stop| {
                self.field(*stop)
                    .is_some_and(|field| field.read(cx).text().is_empty())
            });
        if let Some(next) = next {
            self.focus_stop(next, window, cx);
            return;
        }
        // An import that would change the vault is chosen with its action,
        // never with Enter.
        let importing = matches!(self.shown_form(), Some(Form::Import)) && self.holds.is_some();
        let careful = importing
            || matches!(
                self.shown_form(),
                Some(
                    Form::RemoveWay { .. }
                        | Form::KeepOnly
                        | Form::DeleteVault
                        | Form::TakeOver
                        | Form::SealsAnew
                        | Form::RecordKeyAnew
                )
            );
        if careful {
            self.focus_stop(Stop::Cancel, window, cx);
        } else {
            self.submit(window, cx);
        }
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
        // What the page said of a form stays with the form.
        if self.form.is_none() {
            self.said = None;
        }
        cx.emit(VaultPageEvent::ForgetRequested { profile, slot });
        // The row is there until the owner takes it away.
        self.focus_stop(Stop::Delete(row), window, cx);
    }

    /// The field of a stop, if the stop is one.
    fn field(&self, stop: Stop) -> Option<&Entity<TextField>> {
        match stop {
            Stop::Master | Stop::Old | Stop::Proof => Some(&self.master),
            Stop::Again | Stop::NewAgain | Stop::PassphraseAgain => Some(&self.again),
            Stop::New | Stop::Passphrase => Some(&self.new_master),
            // A path is no secret: it is read while it is typed.
            Stop::Name | Stop::DeleteName | Stop::File => Some(&self.name),
            Stop::Pin => Some(&self.pin),
            Stop::ProofPin => Some(&self.proof_pin),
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
        self.fields()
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

    /// Where the keyboard goes when it comes to the page: into the first
    /// field that is shown, because typing is what the page is opened for.
    /// Else to the action that leaves the open form, or to the way back,
    /// and nowhere else: a stray Enter then leaves and changes nothing.
    fn home(&self) -> Option<Stop> {
        let wanted: &[Stop] = if self.form.is_some() {
            &[
                Stop::Name,
                Stop::Old,
                Stop::File,
                Stop::Passphrase,
                Stop::Proof,
                Stop::ProofPin,
                Stop::Pin,
                Stop::DeleteName,
                Stop::Cancel,
                Stop::Back,
            ]
        } else {
            &[Stop::Master, Stop::Back]
        };
        wanted
            .iter()
            .copied()
            .find(|stop| self.order.contains(stop))
    }

    /// Tab and Shift+Tab: to the next stop or the one before, round the
    /// ends.
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.order.len();
        let at = self
            .focused_stop(window, cx)
            .and_then(|stop| self.order.iter().position(|other| *other == stop));
        let place = |stop: &Stop| self.place.get(stop).copied();
        let landing = self
            .layout
            .take_landing()
            .and_then(|block| page_layout::landing_stop(&self.order, place, block, forward));
        let stop = match at {
            // After a jump to a section Tab goes on from there.
            _ if landing.is_some() => match landing {
                Some(stop) => stop,
                None => return,
            },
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
    fn page_step(&self, window: &Window) -> f32 {
        let room = f32::from(self.scroll.bounds().size.height);
        let row = ROW_HEIGHT * theme::scale(window);
        (room - 2. * row).max(row)
    }

    /// An action was used, by a click or by a key.
    fn pressed(&mut self, stop: Stop, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        // The keyboard is where the hand is, unless the owner takes it
        // from here anyway.
        if act != Act::Close {
            self.focus_stop(stop, window, cx);
        }
        // What was done before is not said beside what is asked for now.
        self.done = None;
        match act {
            Act::Close => self.leave(cx),
            Act::Lock => self.lock(cx),
            Act::Gone => self.confirm_gone(cx),
            Act::SetUp => self.set_up(window, cx),
            Act::Unlock => self.unlock(window, cx),
            Act::AskDelete(question) => {
                if self.lists() && self.row_of(&question).is_some() {
                    self.ask(question, window, cx);
                }
            }
            Act::Answer { question, yes } => self.answer(question, yes, window, cx),
            Act::Open(form) => self.open_form(form, stop, window, cx),
            Act::Submit => self.submit(window, cx),
            Act::Cancel => self.cancel_form(window, cx),
            Act::Look => self.ask_the_key(cx),
            // A choice of the user's, made and taken back by the user.
            Act::Confirm => self.yes = !self.yes,
            Act::ProveByMaster => self.choose_proof(ProofBy::Master, cx),
            Act::ProveWith(id) => {
                self.proves_with = Some(id);
                self.choose_proof(ProofBy::Key, cx);
            }
            // Only a conflict of what the file holds can be chosen, and
            // only while nothing is on its way.
            Act::Replace(name) => {
                let conflict = self
                    .holds
                    .as_ref()
                    .is_some_and(|(_, holds)| holds.conflicts.contains(&name));
                if conflict && !self.sent && !self.replace.remove(&name) {
                    self.replace.insert(name);
                }
            }
            // The choice is marked once the owner says it is kept; one that
            // stands already is not asked for again.
            Act::AutoLock(choice) => {
                // The choice that stands is not asked for again, unless
                // something of the store keeps it from holding (no seal,
                // another entry without one, the sealed entry gone or
                // changed; finding N9 of the fourth review): choosing it
                // again in the window makes it the user's word, alone.
                // Only a screen lock that is not heard is no matter of the
                // store, and choosing again changes nothing of it.
                let stands = self.locking.is_some_and(|locking| {
                    locking.auto_lock == choice
                        && locking
                            .held_instead
                            .is_none_or(|held| held.why == VaultAutoLockWhy::ScreenLockNotHeard)
                });
                if self.lists() && !stands {
                    cx.emit(VaultPageEvent::AutoLockChosen(choice));
                }
            }
            // The choice is the user's, for this run; the page shows it
            // once the owner says it holds. Only while there is one to make.
            Act::ToConfirm => cx.emit(VaultPageEvent::RightsRequested),
            // The form with the proof and what it does; nothing is sent
            // before the user sends that form.
            Act::RecordKeyAnew => {
                self.place_form(Form::RecordKeyAnew, Stop::RecordKeyAnew, cx);
            }
            Act::OpenAnyway => {
                let to_choose = self
                    .memory
                    .is_some_and(|memory| !memory.shut_by_start && !memory.may_open());
                if to_choose {
                    self.said = None;
                    cx.emit(VaultPageEvent::OpenUnprotectedRequested);
                }
            }
        }
        cx.notify();
    }

    fn close(&mut self, _: &Close, window: &mut Window, cx: &mut Context<Self>) {
        self.escape(window, cx);
    }

    /// Escape in a field. The field would tell its owner; the page takes
    /// the key on its way there, as from anywhere else.
    fn field_cancelled(
        &mut self,
        _: &text_field::Cancel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.escape(window, cx);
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
        if self.form.is_some() {
            self.form_enter(window, cx);
            return;
        }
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
            self.scroll_by(-SCROLL_STEP * theme::scale(window), cx);
        }
    }

    fn scroll_down(&mut self, _: &ScrollDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(SCROLL_STEP * theme::scale(window), cx);
        }
    }

    fn page_up(&mut self, _: &PageUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(-self.page_step(window), cx);
        }
    }

    fn page_down(&mut self, _: &PageDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.reads(window, cx) {
            self.scroll_by(self.page_step(window), cx);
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
        // The user went to a section: Tab leads on from there.
        if self.layout.has_landing() && self.focus_handle.is_focused(window) {
            self.arrived_at = None;
            return;
        }
        let focused = self.focused_stop(window, cx);
        let home = self.home();
        // The keyboard is where the page itself put it, and the page has
        // another place for it now: the state was not known when the
        // keyboard arrived, the key had not answered when a form opened,
        // or either changed under a user who has not moved since. The page
        // takes the keyboard on, as if it arrived.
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

    /// What every control is made of: its name for tests, its place in the
    /// order of Tab, and what a click or a key on it does. How it looks is
    /// up to whoever asks for it.
    fn control(
        &mut self,
        stop: Stop,
        act: Act,
        selector: String,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, FocusHandle) {
        let handle = self.stop_handle(stop, cx);
        let name = selector.clone();
        let clicked = act.clone();
        let control = div()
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
                    // under the control does not hear of the click.
                    window.prevent_default();
                    cx.stop_propagation();
                    // The second click of a double click is no second wish.
                    if event.click_count <= 1 {
                        this.pressed(stop, clicked.clone(), window, cx);
                    }
                }),
            );
        (control, handle)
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
        let (action, handle) = self.control(stop, act, selector, cx);
        page::button_look(action, tone, handle.is_focused(window))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(label)
    }

    /// Something that is chosen: a frame like that of an action, and before
    /// its words the mark that says whether it is chosen, the tick of what
    /// is done or the ring of what is open. Its words are the user's where
    /// it names a key, so it takes more lines rather than cut them short.
    fn option(&mut self, choice: Choice, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let Choice {
            stop,
            act,
            selector,
            on,
            words,
        } = choice;
        let (option, handle) = self.control(stop, act, selector, cx);
        let mark = if on {
            AgentState::Done.mark()
        } else {
            AgentState::Working.mark()
        };
        option
            .max_w_full()
            .min_h(m(ROW_HEIGHT))
            .px(m(PAD))
            .flex()
            .items_start()
            .gap(m(PAD_SMALL))
            .border_1()
            .border_color(page::frame(handle.is_focused(window)))
            .rounded(m(RADIUS))
            .text_color(rgb(if on { TEXT } else { TEXT_MUTED }))
            .cursor_pointer()
            .hover(|style| style.text_color(rgb(TEXT)))
            .child(div().flex_none().py(m(ROW_INSET - OUTLINE)).child(mark))
            .child(div().min_w_0().py(m(ROW_INSET - OUTLINE)).child(words))
    }

    /// The cell of a field: the field in the width it may take. Takes the
    /// field's place in the order of Tab.
    fn field_cell(&mut self, stop: Stop) -> Div {
        self.order.push(stop);
        let selector = match stop {
            Stop::Again => "vault-master-again",
            Stop::Name => "vault-key-name",
            Stop::Old => "vault-old",
            Stop::New => "vault-new",
            Stop::NewAgain => "vault-new-again",
            Stop::Proof => "vault-proof-master",
            Stop::ProofPin => "vault-proof-pin",
            Stop::Pin => "vault-pin",
            Stop::DeleteName => "vault-delete-name-field",
            Stop::File => "vault-file",
            Stop::Passphrase => "vault-passphrase",
            Stop::PassphraseAgain => "vault-passphrase-again",
            _ => "vault-master",
        };
        let field = self.field(stop).unwrap_or(&self.master).clone();
        // It grows to its measure, and keeps at least `FIELD_MIN` beside
        // what stands with it: with less room that goes to the next line.
        // Alone on a line narrower than that, it takes the line.
        div()
            .debug_selector(move || selector.into())
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(m(FIELD_MIN))
            .min_w_0()
            .max_w(m(FIELD_WIDTH))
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
            .py(m(ROW_INSET));
        match self.view.status {
            // No state yet: the mark of work that goes on, and no weight.
            None => line
                .flex()
                .gap(m(PAD_SMALL))
                .child(AgentState::Working.mark())
                .child(self.state()),
            Some(_) => line
                .text_color(rgb(TEXT))
                .font_weight(FontWeight::BOLD)
                .child(self.state()),
        }
    }

    /// What was done last, under the state: the mark of what is done, and
    /// words as bright as text that is read.
    fn done_line(&self) -> Option<Div> {
        let done = self.done?;
        let line = div()
            .debug_selector(|| "vault-done".into())
            .py(m(ROW_INSET))
            .flex()
            .items_start()
            .gap(m(PAD_SMALL))
            .text_color(rgb(TEXT))
            .child(div().flex_none().child(AgentState::Done.mark()))
            .child(div().min_w_0().child(done.text()));
        Some(line)
    }

    /// The state, and under it what was done last, where there is nothing
    /// else to say in their block.
    fn state_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let state = self.state_line();
        let done = self.done_line();
        self.push(blocks, block().child(state).children(done));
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
            .gap(m(PAD_SMALL))
            .child(self.state_line())
            .children(self.done_line())
            .child(intro);
        self.push(blocks, head);

        // The rule is said before anybody fails it. A master password that
        // fails it is told so in the place of the rule, in brighter words.
        let wrong = self.said_at(Place::Field(Stop::Master), problem);
        let marked = wrong.is_some();
        let under_master = wrong.unwrap_or_else(rule_line);
        let master = self.field_cell(Stop::Master);
        let row = field_row(
            t!("vault.master").into_owned(),
            master,
            None,
            Some(under_master),
            marked,
        );
        self.push(blocks, row.mt(m(PAD)));

        let wrong = self.said_at(Place::Field(Stop::Again), problem);
        let marked = wrong.is_some();
        let again = self.field_cell(Stop::Again);
        let row = field_row(
            t!("vault.master_again").into_owned(),
            again,
            None,
            wrong,
            marked,
        );
        self.push(blocks, row.mt(m(PAD_SMALL)));

        let action = self.field_action(Stop::SetUp, window, cx);
        self.push(blocks, beside_labels(action).mt(m(PAD)));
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
        let wrong = self.said_at(Place::Field(Stop::Master), problem);
        let marked = wrong.is_some();
        let master = self.field_cell(Stop::Master);
        let action = self.field_action(Stop::Unlock, window, cx);
        let row = field_row(
            t!("vault.master").into_owned(),
            master,
            Some(action),
            wrong,
            marked,
        );
        self.push(blocks, row.mt(m(PAD)));
        // After wrong master passwords: how long until the next try, and
        // that a hardware key still opens. Not beside the refusal that says
        // the same at the field.
        let refused_now = problem == Some(Problem::TryLater);
        if let Some(wait) = self.master_wait_says().filter(|_| !refused_now) {
            let line = said(wait).debug_selector(|| "vault-master-wait".into());
            self.push(
                blocks,
                form_row(None, value_column().child(line), false).mt(m(PAD_SMALL)),
            );
        }
    }

    /// When the vault locks itself (`docs/SPEC.md`, "Selbstsperre des
    /// Tresors"): what it means, how long the open vault has left, the
    /// choice of the time without use, and what Mimir notices of a screen
    /// lock and a suspend. While the vault is locked the choice can be made
    /// as well: it holds for the next time it is open.
    fn auto_lock_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // Like everything that depends on the core's word: nothing until
        // the owner has said how the vault locks itself.
        if !self.lists() || self.locking.is_none() {
            return;
        }
        let title = t!("vault.auto_lock_title").into_owned();
        self.layout.section(title.clone(), blocks.len());
        let title = page::section(title);
        let head = block()
            .debug_selector(|| "vault-auto-lock-section".into())
            .child(title);
        self.push(blocks, head);
        let about = said(t!("vault.auto_lock_about").into_owned())
            .debug_selector(|| "vault-auto-lock-about".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(about));
        if let Some(left) = self.locks_in_says() {
            let line = div()
                .debug_selector(|| "vault-locks-in".into())
                .py(m(ROW_INSET))
                .text_color(rgb(TEXT))
                .child(left);
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
        // What holds instead of the choice, and why, before the choices.
        if let Some(held) = self.held_instead_says() {
            let line = said(held).debug_selector(|| "vault-auto-lock-held".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }

        let current = self.locking.map(|locking| locking.auto_lock);
        let mut choices = Vec::new();
        for (index, choice) in VaultAutoLock::ALL.into_iter().enumerate() {
            choices.push(self.option(
                Choice {
                    stop: Stop::AutoLock(index),
                    act: Act::AutoLock(choice),
                    selector: format!("vault-auto-lock-{}", choice.word()),
                    on: current == Some(choice),
                    words: auto_lock_text(choice),
                },
                window,
                cx,
            ));
        }
        let row = block()
            .debug_selector(|| "vault-auto-lock-choices".into())
            .mt(m(PAD_SMALL))
            .flex()
            .flex_wrap()
            .gap(m(PAD_SMALL))
            .children(choices);
        self.push(blocks, row);

        // What is noticed in this run, plainly.
        if let Some(noticed) = self.noticed_says() {
            let line = said(noticed).debug_selector(|| "vault-auto-lock-noticed".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
    }

    /// The form that is open in the slot, if one is.
    fn form_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.shown_form().cloned() else {
            return;
        };
        match &form {
            Form::KeyUnlock { way } => self.key_unlock_blocks(blocks, way, problem, window, cx),
            Form::AddKey | Form::SwapKey => self.add_key_blocks(blocks, problem, window, cx),
            Form::RemoveWay { way } => self.remove_blocks(blocks, way, problem, window, cx),
            Form::KeepOnly => self.keep_only_blocks(blocks, problem, window, cx),
            Form::ChangePassword => self.change_blocks(blocks, problem, window, cx),
            Form::DeleteVault => self.delete_vault_blocks(blocks, problem, window, cx),
            Form::Export => self.export_blocks(blocks, problem, window, cx),
            Form::Import => self.import_blocks(blocks, problem, window, cx),
            Form::NewKeyAnswer { way } => {
                self.new_key_answer_blocks(blocks, way, problem, window, cx)
            }
            Form::TakeOver => self.take_over_form_blocks(blocks, problem, window, cx),
            Form::SealsAnew => self.seals_anew_form_blocks(blocks, problem, window, cx),
            Form::RecordKeyAnew => self.record_key_anew_form_blocks(blocks, problem, window, cx),
        }
    }

    /// The start of a form: its name on a rule.
    fn form_head(&mut self, blocks: &mut Vec<AnyElement>, selector: &'static str, title: String) {
        self.layout.section(title.clone(), blocks.len());
        let head = block()
            .debug_selector(move || selector.into())
            .child(page::section(title));
        self.push(blocks, head);
    }

    /// A field of a form with its name before it. What is wrong with it
    /// stands right under it, in the place of its hint if it has one.
    fn typed_row(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        stop: Stop,
        label: String,
        hint: Option<Div>,
        problem: Option<Problem>,
        gap: f32,
    ) {
        let wrong = self.said_at(Place::Field(stop), problem);
        let marked = wrong.is_some();
        let field = self.field_cell(stop);
        let row = field_row(label, field, None, wrong.or(hint), marked);
        self.push(blocks, row.mt(m(gap)));
    }

    /// The way a form is about, named as the list names it: what it is,
    /// and what the user called it.
    fn way_block(&mut self, blocks: &mut Vec<AnyElement>, id: &str) {
        let Some(way) = self.way(id) else {
            return;
        };
        let kind = way_kind_text(way.kind);
        let name = as_data(&way.name);
        // The name is the user's own word: as bright as text that is read.
        let name = (!name.is_empty()).then(|| div().min_w_0().text_color(rgb(TEXT)).child(name));
        let line = div()
            .debug_selector(|| "vault-form-way".into())
            .py(m(ROW_INSET))
            .flex()
            .flex_wrap()
            .gap_x(m(PAD))
            .child(div().flex_none().child(kind))
            .children(name);
        let row = form_row(
            Some(t!("vault.label_way").into_owned()),
            value_column().child(line),
            false,
        );
        self.push(blocks, row.mt(m(PAD)));
    }

    /// What the key that is plugged in says about itself, before any field
    /// for a PIN: the tries that are left as a number, what follows from
    /// them in sentences, the action that asks the key again where that
    /// can change something, and what was said to the last attempt.
    fn key_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let status = self.view.key;
        if let Some(KeyStatus::Ready { tries, sends }) = status {
            // Few are left, or so few that nothing is sent: the number is
            // the one loud thing of the form.
            let large = matches!(sends, KeySends::AfterYes | KeySends::NotReserve);
            self.push(blocks, tries_row(tries, large).mt(m(PAD)));
        }

        let sentences = self.key_says();
        if !sentences.is_empty() {
            let selector = match status {
                None => "vault-key-asking",
                Some(KeyStatus::Unavailable) => "vault-key-unavailable",
                Some(KeyStatus::NoKey) => "vault-key-none",
                Some(KeyStatus::NotSupported) => "vault-key-unsupported",
                // A key that takes a PIN freely has nothing said about it.
                Some(KeyStatus::Ready { sends, .. }) => match sends {
                    KeySends::Freely | KeySends::AfterYes => "vault-few-tries",
                    KeySends::NotReserve => "vault-reserve",
                    KeySends::NotThisRun => "vault-run-limit",
                },
            };
            // A state has its mark: work that goes on while the key is
            // asked, and what failed where there is no key to talk to.
            let mark = match status {
                None => Some(AgentState::Working.mark()),
                Some(KeyStatus::NoKey | KeyStatus::NotSupported) => Some(AgentState::Failed.mark()),
                _ => None,
            };
            // It stands on the first line of the sentence it belongs to.
            let mark = mark.map(|mark| {
                div()
                    .flex_none()
                    .line_height(m(PROSE_LINE))
                    .text_color(rgb(TEXT))
                    .child(mark)
            });
            let words = div()
                .debug_selector(move || selector.into())
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(m(PAD_SMALL))
                .children(sentences.into_iter().map(said));
            let line = div()
                .flex()
                .items_start()
                .gap(m(PAD_SMALL))
                .children(mark)
                .child(words);
            let gap = if matches!(status, Some(KeyStatus::Ready { .. })) {
                PAD_SMALL
            } else {
                PAD
            };
            let row = form_row(None, value_column().child(line), false);
            self.push(blocks, row.mt(m(gap)));
        }

        // Looking again helps where a key can be plugged in or its count
        // can come back. It does not help within a run that sends no more.
        let looks = matches!(
            status,
            Some(
                KeyStatus::NoKey
                    | KeyStatus::NotSupported
                    | KeyStatus::Ready {
                        sends: KeySends::NotReserve,
                        ..
                    }
            )
        );
        if looks {
            let look = self.button(
                Button {
                    stop: Stop::Look,
                    act: Act::Look,
                    selector: "vault-key-look".into(),
                    label: t!("vault.key_look").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            );
            let row = form_row(None, value_column().child(div().flex().child(look)), false);
            self.push(blocks, row.mt(m(PAD_SMALL)));
        }

        if let Some(wrong) = self.said_at(Place::Key, problem) {
            let row = form_row(None, value_column().child(wrong), true);
            self.push(blocks, row.mt(m(PAD_SMALL)));
        }
    }

    /// The extra yes for this attempt, where few tries are left: a choice
    /// of its own, with the number in its words.
    fn yes_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(KeyStatus::Ready {
            tries,
            sends: KeySends::AfterYes,
        }) = self.view.key
        else {
            return;
        };
        let yes = self.option(
            Choice {
                stop: Stop::Confirm,
                act: Act::Confirm,
                selector: "vault-yes".into(),
                on: self.yes,
                words: t!("vault.yes", count = tries).into_owned(),
            },
            window,
            cx,
        );
        let wrong = self.said_at(Place::Yes, problem);
        let marked = wrong.is_some();
        let value = value_column()
            .child(div().flex().child(yes))
            .children(wrong);
        self.push(blocks, form_row(None, value, marked).mt(m(PAD_SMALL)));
    }

    /// The way in that is asked for once more, with the sentence that says
    /// why: the field of the master password, or the keys to choose the
    /// proving one from and the field for its PIN.
    ///
    /// `at_the_key`: whether what the key says and the extra yes stand
    /// here. Not where the form has them in places of its own.
    fn proof_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        at_the_key: bool,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let why = form_sentence("vault-why-proof", t!("vault.why_proof").into_owned());
        self.push(blocks, why.mt(m(PAD)));
        self.proof_choice_row(blocks, window, cx);
        match self.proof_by() {
            Some(ProofBy::Master) => self.typed_row(
                blocks,
                Stop::Proof,
                t!("vault.master").into_owned(),
                None,
                problem,
                PAD_SMALL,
            ),
            Some(ProofBy::Key) => {
                self.proof_by_key_rows(blocks, at_the_key, problem, window, cx);
            }
            None => {}
        }
    }

    /// The end of a form: the action that sends it, or what goes on in its
    /// place while the owner has not answered, and the action that leaves
    /// it.
    fn form_ends(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        ends: Ends,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Ends {
            send,
            going_on,
            leave,
            above,
            marked,
        } = ends;
        let mut row = div().flex().flex_wrap().items_center().gap(m(PAD_SMALL));
        if self.sent {
            row = row.child(going_on);
        } else if let Some(send) = send {
            row = row.child(self.button(send, window, cx));
        }
        let row = row.child(self.button(leave, window, cx));
        let value = value_column().children(above).child(row);
        self.push(blocks, form_row(None, value, marked).mt(m(PAD)));
    }

    /// The action that leaves a form which neither removes nor deletes.
    fn cancel_button() -> Button {
        Button {
            stop: Stop::Cancel,
            act: Act::Cancel,
            selector: "vault-cancel".into(),
            label: t!("vault.cancel").into_owned(),
            tone: Tone::Plain,
        }
    }

    /// Opening the vault with a hardware key: which key, what it says, its
    /// PIN.
    fn key_unlock_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        way: &str,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(
            blocks,
            "vault-form-key-unlock",
            t!("vault.form_key_unlock").into_owned(),
        );
        self.way_block(blocks, way);
        self.key_blocks(blocks, problem, window, cx);
        let ready = self.key_takes_pin();
        if ready {
            self.typed_row(
                blocks,
                Stop::Pin,
                t!("vault.pin").into_owned(),
                Some(pin_kept_nowhere("vault-pin-kept-nowhere")),
                problem,
                PAD_SMALL,
            );
            self.yes_block(blocks, problem, window, cx);
        }
        let send = ready.then(|| Button {
            stop: Stop::Submit,
            act: Act::Submit,
            selector: "vault-open-with-key".into(),
            label: t!("vault.unlock").into_owned(),
            tone: Tone::Primary,
        });
        let ends = Ends {
            send,
            going_on: self.touch_going_on(),
            leave: Self::cancel_button(),
            above: None,
            marked: false,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// Adding a hardware key: what the key says, its name, the way in once
    /// more, that the key asks twice, and its PIN. Nothing is typed for a
    /// key that takes no PIN.
    fn add_key_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // On the proof of another key: that was the step before.
        let swapped = matches!(self.shown_form(), Some(Form::SwapKey));
        if !swapped && self.proof_by() == Some(ProofBy::Key) {
            self.prove_first_blocks(blocks, problem, window, cx);
            return;
        }
        let selector = if swapped {
            "vault-form-swap-key"
        } else {
            "vault-form-add-key"
        };
        self.form_head(blocks, selector, t!("vault.add_key").into_owned());
        if swapped {
            self.swap_now_block(blocks);
        }
        self.key_blocks(blocks, problem, window, cx);
        let ready = self.key_takes_pin();
        if ready {
            let hint = div()
                .py(m(ROW_INSET))
                .child(t!("vault.key_name_hint").into_owned());
            self.typed_row(
                blocks,
                Stop::Name,
                t!("vault.key_name").into_owned(),
                Some(hint),
                problem,
                PAD,
            );
            if !swapped {
                self.proof_blocks(blocks, false, problem, window, cx);
            }
            // While the ways read "changed": the list as it stands, which
            // sending this form confirms.
            if let Some(confirm) = self.ways_confirm_says() {
                let line = form_sentence("vault-ways-confirm", confirm);
                self.push(blocks, line.mt(m(PAD)));
            }
            // Said before the first touch: the key is asked first whether it
            // is one of those that are ways in.
            self.asked_first_block(blocks);
            // Then there will be two, and why.
            let touches = form_sentence("vault-two-touches", t!("vault.two_touches").into_owned());
            self.push(blocks, touches.mt(m(PAD)));
            // And a third time, without the PIN: the test whether the key
            // needs it at all (review of 25 December 2026, VH-M1).
            let third = form_sentence("vault-third-touch", t!("vault.third_touch").into_owned());
            self.push(blocks, third.mt(m(PAD_SMALL)));
            self.typed_row(
                blocks,
                Stop::Pin,
                t!("vault.pin_new").into_owned(),
                Some(pin_kept_nowhere("vault-pin-kept-nowhere")),
                problem,
                PAD_SMALL,
            );
            self.yes_block(blocks, problem, window, cx);
        }
        let send = ready.then(|| Button {
            stop: Stop::Submit,
            act: Act::Submit,
            selector: "vault-add-this-key".into(),
            label: t!("vault.add_this_key").into_owned(),
            tone: Tone::Primary,
        });
        let ends = Ends {
            send,
            going_on: self.touch_going_on(),
            leave: Self::cancel_button(),
            above: None,
            marked: false,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// Removing a way: which one, the way in once more, and the question
    /// whether this way is meant. The answer that keeps is the one that
    /// stands out.
    fn remove_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        way: &str,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(
            blocks,
            "vault-form-remove",
            t!("vault.form_remove").into_owned(),
        );
        self.way_block(blocks, way);
        let master = self
            .way(way)
            .is_some_and(|way| way.kind == VaultWayKind::MasterPassword);
        // What it means is read before anything is typed for it, and so is
        // that it cannot go yet.
        let mut apart = true;
        if master {
            self.key_lost_block(blocks);
            apart = self.not_apart_block(blocks);
        }
        self.proof_blocks(blocks, true, problem, window, cx);

        let question = if master {
            t!("vault.remove_question_master").into_owned()
        } else {
            t!("vault.remove_question_key").into_owned()
        };
        let question = div()
            .debug_selector(|| "vault-remove-question".into())
            .py(m(ROW_INSET))
            .text_color(rgb(TEXT))
            .child(question);
        let row = form_row(None, value_column().child(question), false);
        self.push(blocks, row.mt(m(PAD)));
        self.old_copies_block(blocks);

        let form = Form::RemoveWay {
            way: way.to_owned(),
        };
        // Nobody asks the keys for their answers in vain, either.
        let answered = apart && self.waiting_block(blocks, &form);
        let by_key = self.proof_by() == Some(ProofBy::Key);
        let send = (answered && (!by_key || self.key_takes_pin())).then(|| Button {
            stop: Stop::Submit,
            act: Act::Submit,
            selector: "vault-remove-yes".into(),
            label: t!("vault.remove_yes").into_owned(),
            tone: Tone::Plain,
        });
        let going_on = if by_key {
            self.touch_going_on()
        } else {
            going_on("vault-working", t!("vault.removing").into_owned())
        };
        let above = self.said_at(Place::Answers, problem);
        let marked = above.is_some();
        let ends = Ends {
            send,
            going_on,
            leave: Button {
                stop: Stop::Cancel,
                act: Act::Cancel,
                selector: "vault-remove-no".into(),
                label: t!("vault.keep").into_owned(),
                tone: Tone::Primary,
            },
            above,
            marked,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// Changing the master password: the old one once, the new one twice,
    /// with the rule for a new one under its field.
    fn change_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // A vault without a master password gets one, by a key.
        let first = !self.has_master();
        let by_key = self.proof_by() == Some(ProofBy::Key);
        let title = if first {
            t!("vault.set_master").into_owned()
        } else {
            t!("vault.form_change").into_owned()
        };
        self.form_head(blocks, "vault-form-change", title.clone());
        self.proof_choice_row(blocks, window, cx);
        if by_key {
            self.proof_by_key_rows(blocks, true, problem, window, cx);
        } else {
            self.typed_row(
                blocks,
                Stop::Old,
                t!("vault.old").into_owned(),
                None,
                problem,
                PAD,
            );
        }
        self.typed_row(
            blocks,
            Stop::New,
            t!("vault.new").into_owned(),
            Some(rule_line()),
            problem,
            PAD_SMALL,
        );
        self.typed_row(
            blocks,
            Stop::NewAgain,
            t!("vault.master_again").into_owned(),
            None,
            problem,
            PAD_SMALL,
        );
        if first {
            // One way more makes the list as it stands the one the vault
            // vouches for, as a key that is added does.
            if let Some(confirm) = self.ways_confirm_says() {
                let line = form_sentence("vault-ways-confirm", confirm);
                self.push(blocks, line.mt(m(PAD)));
            }
        } else {
            self.old_copies_block(blocks);
        }
        // A new key of the vault needs every hardware key once more: until
        // each has answered there is no action that would be refused.
        let answered = self.waiting_block(blocks, &Form::ChangePassword);
        let above = self.said_at(Place::Answers, problem);
        let marked = above.is_some();
        let sends = answered && (!by_key || self.key_takes_pin());
        let ends = Ends {
            send: sends.then(|| Button {
                stop: Stop::Submit,
                act: Act::Submit,
                selector: "vault-change".into(),
                label: title,
                tone: Tone::Primary,
            }),
            going_on: if by_key {
                self.touch_going_on()
            } else {
                going_on("vault-working", t!("vault.changing").into_owned())
            },
            leave: Self::cancel_button(),
            above,
            marked,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// What a new master password or a way in less does not do (finding
    /// M5 of the second review): a copy of the vault from before still
    /// opens with the old way in. Said where either is asked for.
    ///
    /// And what it renews by itself and what it cannot (finding V-M3 of the
    /// audit of the vault, 25 December 2026): the key of the record is made
    /// anew; stored passwords and Mimir's SSH keys in the vault are as they
    /// were, and the keys are named, with what the user has to do on the
    /// hosts if the old way in was in other hands.
    fn old_copies_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let sentence = form_sentence("vault-old-copies", t!("vault.old_copies").into_owned());
        self.push(blocks, sentence.mt(m(PAD)));
        // In the format of before a changed way makes no new key.
        if !self.is_old_format() {
            let renews = form_sentence(
                "vault-new-key-renews",
                t!("vault.new_key_renews").into_owned(),
            );
            self.push(blocks, renews.mt(m(PAD_SMALL)));
        }
        if let Some(keys) = self.old_ssh_keys_says() {
            let named = form_sentence("vault-new-key-ssh-keys", keys);
            self.push(blocks, named.mt(m(PAD_SMALL)));
        }
        // What sending this form makes final, where files of Mimir's own
        // are missing from the vault.
        if let Some(given_up) = self.gives_up_says() {
            let line = form_sentence("vault-new-key-gives-up", given_up);
            self.push(blocks, line.mt(m(PAD_SMALL)));
        }
    }

    /// Mimir's SSH keys whose seed is in the vault, by their names, with
    /// what a new key of the vault does not do for them: they go on logging
    /// in, also for whoever read their seeds under the old way in. `None`
    /// where the vault keeps no such key.
    pub fn old_ssh_keys_says(&self) -> Option<String> {
        let names: Vec<String> = self
            .view
            .ssh_keys
            .iter()
            .filter(|key| key.kind == SshKeyKind::VaultKey)
            .map(|key| as_data(&key.name))
            .collect();
        if names.is_empty() {
            return None;
        }
        let names = names.join(", ");
        Some(t!("vault.new_key_ssh_keys", names = names).into_owned())
    }

    /// Where the request of a form makes a new key of the vault and some
    /// hardware keys have not answered for it yet: what that means, and
    /// which keys still have to, with the action for each in the section
    /// "A new key for the vault" once the form is left. `true` if none
    /// has to any more.
    fn waiting_block(&mut self, blocks: &mut Vec<AnyElement>, form: &Form) -> bool {
        let waiting = self.keys_to_answer(form);
        if waiting.is_empty() {
            return true;
        }
        let names = Self::key_names(&waiting);
        let words = div()
            .debug_selector(|| "vault-keys-waiting".into())
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(said(self.new_key_says()))
            .child(
                said(t!("vault.new_key_waiting", names = names).into_owned()).text_color(rgb(TEXT)),
            );
        let row = form_row(None, value_column().child(words), true);
        self.push(blocks, row.mt(m(PAD)));
        false
    }

    /// Asking a hardware key for its answer for a new key of the vault:
    /// which key, what it says, its PIN.
    fn new_key_answer_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        way: &str,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(
            blocks,
            "vault-form-new-key-answer",
            t!("vault.new_key_title").into_owned(),
        );
        let why = form_sentence("vault-new-key-explained", self.new_key_says());
        self.push(blocks, why.mt(m(PAD)));
        self.way_block(blocks, way);
        self.key_blocks(blocks, problem, window, cx);
        let ready = self.key_takes_pin();
        if ready {
            self.typed_row(
                blocks,
                Stop::Pin,
                t!("vault.pin").into_owned(),
                Some(pin_kept_nowhere("vault-pin-kept-nowhere")),
                problem,
                PAD_SMALL,
            );
            self.yes_block(blocks, problem, window, cx);
        }
        let name = self
            .way(way)
            .map(|way| as_data(&way.name))
            .unwrap_or_default();
        let send = ready.then(|| Button {
            stop: Stop::Submit,
            act: Act::Submit,
            selector: "vault-new-key-answer".into(),
            label: t!("vault.new_key_ask", name = name).into_owned(),
            tone: Tone::Primary,
        });
        let ends = Ends {
            send,
            going_on: self.touch_going_on(),
            leave: Self::cancel_button(),
            above: None,
            marked: false,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// The takeover, in the slot: what it does, the way in once more, the
    /// keys that still have to answer, and the action that does it. The
    /// answer that keeps is the one that stands out.
    fn take_over_form_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(
            blocks,
            "vault-form-take-over",
            t!("vault.takeover_title").into_owned(),
        );
        let does = form_sentence(
            "vault-takeover-does",
            t!("vault.takeover_does").into_owned(),
        );
        self.push(blocks, does.mt(m(PAD)));
        self.proof_blocks(blocks, true, problem, window, cx);
        let answered = self.waiting_block(blocks, &Form::TakeOver);
        let by_key = self.proof_by() == Some(ProofBy::Key);
        let send = (answered && (!by_key || self.key_takes_pin())).then(|| Button {
            stop: Stop::Submit,
            act: Act::Submit,
            selector: "vault-take-over-yes".into(),
            label: t!("vault.takeover_yes").into_owned(),
            tone: Tone::Plain,
        });
        let going_on = if by_key {
            self.touch_going_on()
        } else {
            going_on("vault-working", t!("vault.taking_over").into_owned())
        };
        let above = self.said_at(Place::Answers, problem);
        let marked = above.is_some();
        let ends = Ends {
            send,
            going_on,
            leave: Button {
                stop: Stop::Cancel,
                act: Act::Cancel,
                selector: "vault-take-over-no".into(),
                label: t!("vault.takeover_no").into_owned(),
                tone: Tone::Primary,
            },
            above,
            marked,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// Making the seals anew (`docs/SPEC.md`, "Siegel neu anlegen"): what
    /// it does and what holds afterwards, the way in once more, and only
    /// then the action that makes them. Enter in the field sends nothing:
    /// the answer that keeps is the one that stands out.
    fn seals_anew_form_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(
            blocks,
            "vault-form-seals-anew",
            t!("vault.seals_anew_title").into_owned(),
        );
        let does = form_sentence(
            "vault-seals-anew-does",
            t!("vault.seals_anew_does").into_owned(),
        );
        self.push(blocks, does.mt(m(PAD)));
        let after = form_sentence(
            "vault-seals-anew-after",
            t!("vault.seals_anew_after").into_owned(),
        );
        self.push(blocks, after.mt(m(PAD_SMALL)));
        self.proof_blocks(blocks, true, problem, window, cx);
        let by_key = self.proof_by() == Some(ProofBy::Key);
        let send = (!by_key || self.key_takes_pin()).then(|| Button {
            stop: Stop::Submit,
            act: Act::Submit,
            selector: "vault-seals-anew-yes".into(),
            label: t!("vault.seals_anew_yes").into_owned(),
            tone: Tone::Plain,
        });
        let going_on = if by_key {
            self.touch_going_on()
        } else {
            going_on("vault-working", t!("vault.seals_anew_working").into_owned())
        };
        let above = self.said_at(Place::Answers, problem);
        let marked = above.is_some();
        let ends = Ends {
            send,
            going_on,
            leave: Button {
                stop: Stop::Cancel,
                act: Act::Cancel,
                selector: "vault-seals-anew-no".into(),
                label: t!("vault.seals_anew_no").into_owned(),
                tone: Tone::Primary,
            },
            above,
            marked,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// The form that makes the key of the orphaned record anew: what it
    /// does and what is lost by it, said before anything is sent, a way in
    /// once more, and nothing about the seals (a form of its own since the
    /// second review of 25 December 2026, VH2-M4).
    fn record_key_anew_form_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(
            blocks,
            "vault-form-record-key-anew",
            t!("vault.record_anew_title").into_owned(),
        );
        let does = form_sentence(
            "vault-record-anew-does",
            t!("vault.record_anew_does").into_owned(),
        );
        self.push(blocks, does.mt(m(PAD)));
        self.proof_blocks(blocks, true, problem, window, cx);
        let by_key = self.proof_by() == Some(ProofBy::Key);
        let send = (!by_key || self.key_takes_pin()).then(|| Button {
            stop: Stop::Submit,
            act: Act::Submit,
            selector: "vault-record-anew-yes".into(),
            label: t!("vault.record_anew").into_owned(),
            tone: Tone::Plain,
        });
        let going_on = if by_key {
            self.touch_going_on()
        } else {
            going_on(
                "vault-working",
                t!("vault.record_anew_working").into_owned(),
            )
        };
        let above = self.said_at(Place::Answers, problem);
        let marked = above.is_some();
        let ends = Ends {
            send,
            going_on,
            leave: Button {
                stop: Stop::Cancel,
                act: Act::Cancel,
                selector: "vault-record-anew-no".into(),
                label: t!("vault.seals_anew_no").into_owned(),
                tone: Tone::Primary,
            },
            above,
            marked,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// Mimir's memory is not protected in this run (`docs/SPEC.md`,
    /// "Tresor ohne Schutz des Speichers"): which part of the protection
    /// did not hold and what that means for an open vault, stated plainly
    /// right under the state, and, while the user has not chosen, the
    /// action that opens the vault in this run anyway with what follows
    /// from it written out beside it. Nothing where the memory is
    /// protected; until the owner has said how it stands, that it is asked.
    fn memory_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.memory_unknown() {
            let asks = said(t!("vault.memory_asking").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "vault-memory-asking".into());
            self.push(blocks, block().mt(m(PAD)).child(asks));
            return;
        }
        let Some(memory) = self.memory_unprotected() else {
            return;
        };
        let title = if memory.shut_by_start {
            t!("vault.start_shut_title")
        } else {
            t!("vault.memory_title")
        };
        let title = title.into_owned();
        // The section is there only while the memory is not protected or
        // the start shut the vault: it is to be looked at, and its head and
        // the bar of the sections say so (`crate::page_parts`).
        let stands = crate::page_parts::head_standing(crate::page_parts::Status::Risky);
        self.layout
            .section_marked(title.clone(), blocks.len(), Some(stands.0));
        let title = crate::page_parts::section_head(title, Some(stands));
        let head = block()
            .debug_selector(|| "vault-memory".into())
            .mt(m(PAD))
            .child(title);
        self.push(blocks, head);
        for (index, sentence) in self.memory_says().into_iter().enumerate() {
            // As bright as text that is read: the vault does not open, and
            // this is why.
            let line = said(sentence)
                .text_color(rgb(TEXT))
                .debug_selector(move || format!("vault-memory-{index}"));
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
        // "Open anyway" is for a memory that is not protected. A start
        // that shut the vault leaves nothing to choose.
        if !memory.open_anyway && !memory.shut_by_start && !self.sent {
            let open = self.button(
                Button {
                    stop: Stop::OpenAnyway,
                    act: Act::OpenAnyway,
                    selector: "vault-open-anyway".into(),
                    label: t!("vault.memory_open_anyway").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            );
            self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(open));
        }
    }

    /// The hardware keys whose PIN is not bound into what opens the vault
    /// ([`VaultPage::pin_says`]): one sentence right above the ways, as
    /// bright as text that is read.
    fn pin_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        if let Some(sentence) = self.pin_says() {
            let line = said(sentence)
                .text_color(rgb(TEXT))
                .debug_selector(|| "vault-keys-without-pin".into());
            self.push(blocks, block().mt(m(PAD)).child(line));
        }
        if let Some(changed) = self.ways_changed_says() {
            let line = said(changed)
                .text_color(rgb(TEXT))
                .debug_selector(|| "vault-ways-changed".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
        if let Some(stand) = self.ways_stand_says() {
            let line = said(stand)
                .text_color(rgb(TEXT))
                .debug_selector(|| "vault-ways-stand".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
        if let Some(claimed) = self.pin_claimed_says() {
            let line = said(claimed).debug_selector(|| "vault-keys-pin-claimed".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
        if let Some(changed) = self.pin_changed_says() {
            let line = said(changed)
                .text_color(rgb(TEXT))
                .debug_selector(|| "vault-keys-pin-changed".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
    }

    /// The record of the agents is orphaned (`VaultHealth::record_orphaned`):
    /// what that means, and the action that makes its key anew. Only while
    /// the vault is open and no form is; the form says what is lost.
    fn record_orphaned_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_some() {
            return;
        }
        if let Some(aside) = self.set_aside_says() {
            let line = said(aside).debug_selector(|| "vault-record-set-aside".into());
            self.push(blocks, block().mt(m(PAD)).child(line));
        }
        if let Some(marks) = self.marks_unreadable_says() {
            let line = said(marks)
                .text_color(rgb(TEXT))
                .debug_selector(|| "vault-marks-unreadable".into());
            self.push(blocks, block().mt(m(PAD)).child(line));
        }
        if !self.record_orphaned() {
            return;
        }
        let line = said(t!("vault.record_orphaned").into_owned())
            .text_color(rgb(TEXT))
            .debug_selector(|| "vault-record-orphaned".into());
        self.push(blocks, block().mt(m(PAD)).child(line));
        let anew = self.button(
            Button {
                stop: Stop::RecordKeyAnew,
                act: Act::RecordKeyAnew,
                selector: "vault-record-key-anew".into(),
                label: t!("vault.record_anew").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(anew));
    }

    /// The swap of this machine, where the key of an open vault can reach a
    /// disk through it ([`VaultPage::swap_says`]): one sentence with what
    /// to do about it, while there is a vault to open or an open one.
    /// Nothing else on the page depends on it.
    fn swap_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        if let Some(sentence) = self.swap_says() {
            let line = said(sentence)
                .text_color(rgb(TEXT))
                .debug_selector(|| "vault-swap".into());
            self.push(blocks, block().mt(m(PAD)).child(line));
        }
        // Beside it: whether the key itself is kept out of the swap.
        if let Some(sentence) = self.key_memory_says() {
            let line = said(sentence)
                .text_color(rgb(TEXT))
                .debug_selector(|| "vault-key-memory".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
    }

    /// How many entries that give a right wait to be confirmed, and the way
    /// to them: setting a vault up seals nothing by itself, and the list is
    /// on another page. Nothing where none waits.
    fn waiting_rights_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let waiting = self.view.to_confirm;
        if waiting == 0 {
            return;
        }
        let line = said(t!("vault.to_confirm", count = waiting).into_owned())
            .text_color(rgb(TEXT))
            .debug_selector(|| "vault-to-confirm".into());
        self.push(blocks, block().mt(m(PAD)).child(line));
        let way = self.button(
            Button {
                stop: Stop::ToConfirm,
                act: Act::ToConfirm,
                selector: "vault-open-ai".into(),
                label: t!("vault.to_confirm_open").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(way));
    }

    /// What the index of the vault found, each secret named by its name in
    /// the vault: gone from the disk, an old copy put back, a file the
    /// vault did not write, and what was deleted while it was locked.
    /// Nothing where nothing was found.
    fn health_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        let Some(health) = self.health.clone() else {
            return;
        };
        let lists = [
            (
                "vault-problem-missing",
                "vault.problem_missing",
                &health.missing,
            ),
            (
                "vault-problem-rolled-back",
                "vault.problem_rolled_back",
                &health.rolled_back,
            ),
            (
                "vault-problem-foreign",
                "vault.problem_foreign",
                &health.foreign,
            ),
            (
                "vault-problem-deleted-locked",
                "vault.problem_deleted_locked",
                &health.deleted_while_locked,
            ),
        ];
        if lists.iter().all(|(_, _, names)| names.is_empty()) {
            return;
        }
        let title = t!("vault.health_title").into_owned();
        // The section is there only where something was found: it is to be
        // looked at, and its head and the bar of the sections say so.
        let stands = crate::page_parts::head_standing(crate::page_parts::Status::Risky);
        self.layout
            .section_marked(title.clone(), blocks.len(), Some(stands.0));
        let title = crate::page_parts::section_head(title, Some(stands));
        let head = block()
            .debug_selector(|| "vault-health".into())
            .child(title);
        self.push(blocks, head);
        for (selector, key, names) in lists {
            if names.is_empty() {
                continue;
            }
            // Names in the vault are data: made fit to be shown.
            let names: Vec<String> = names.iter().map(|name| as_data(name)).collect();
            // Each key written out, so that the check of the texts of the
            // page finds it.
            let names = names.join(", ");
            let text = match key {
                "vault.problem_missing" => t!("vault.problem_missing", names = names),
                "vault.problem_rolled_back" => t!("vault.problem_rolled_back", names = names),
                "vault.problem_foreign" => t!("vault.problem_foreign", names = names),
                _ => t!("vault.problem_deleted_locked", names = names),
            };
            let line = said(text.into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(move || selector.into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
    }

    /// The hardware keys and the new key of the vault: which have
    /// answered, and an action for each that has not. Only where a vault
    /// of today's format has hardware keys, or an older one is to be
    /// taken over, and while no form is open.
    fn new_key_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(health) = self.health.clone() else {
            return;
        };
        let keys: Vec<VaultWay> = self.key_ways().cloned().collect();
        if keys.is_empty() || self.form.is_some() || health.layout == VaultLayout::NotSetUp {
            return;
        }
        let title = t!("vault.new_key_title").into_owned();
        self.layout.section(title.clone(), blocks.len());
        let title = page::section(title);
        let head = block()
            .debug_selector(|| "vault-new-key".into())
            .child(title);
        self.push(blocks, head);
        let about = said(self.new_key_says()).debug_selector(|| "vault-new-key-about".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(about));
        let mut waiting = 0;
        for way in keys {
            let name = as_data(&way.name);
            if health.keys_answered.contains(&way.id) {
                let line = div()
                    .debug_selector(move || format!("vault-new-key-answered-{}", way.id))
                    .py(m(ROW_INSET))
                    .flex()
                    .gap(m(PAD_SMALL))
                    .text_color(rgb(TEXT))
                    .child(div().flex_none().child(AgentState::Done.mark()))
                    .child(t!("vault.new_key_answered", name = name).into_owned());
                self.push(blocks, block().child(line));
                continue;
            }
            let form = Form::NewKeyAnswer {
                way: way.id.clone(),
            };
            if self.can_open(&form) {
                let index = waiting;
                let ask = self.button(
                    Button {
                        stop: Stop::KeyAnswer(index),
                        act: Act::Open(form),
                        selector: format!("vault-new-key-ask-{index}"),
                        label: t!("vault.new_key_ask", name = name).into_owned(),
                        tone: Tone::Plain,
                    },
                    window,
                    cx,
                );
                self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(ask));
            }
            waiting += 1;
        }
    }

    /// A vault of an older format: what is missing, what the takeover
    /// does, what it needs, that Mimir never does it by itself, and the
    /// action that opens its form while the vault is open.
    fn take_over_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_old_format() || matches!(self.shown_form(), Some(Form::TakeOver)) {
            return;
        }
        let title = t!("vault.takeover_title").into_owned();
        self.layout.section(title.clone(), blocks.len());
        let title = page::section(title);
        let head = block()
            .debug_selector(|| "vault-takeover".into())
            .child(title);
        self.push(blocks, head);
        for (selector, key) in [
            ("vault-takeover-missing", "vault.takeover_missing"),
            ("vault-takeover-does", "vault.takeover_does"),
            ("vault-takeover-needs", "vault.takeover_needs"),
            ("vault-takeover-never-alone", "vault.takeover_never_alone"),
        ] {
            let text = match key {
                "vault.takeover_missing" => t!("vault.takeover_missing"),
                "vault.takeover_does" => t!("vault.takeover_does"),
                "vault.takeover_needs" => t!("vault.takeover_needs"),
                _ => t!("vault.takeover_never_alone"),
            };
            let line = said(text.into_owned()).debug_selector(move || selector.into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
        if self.view.status != Some(VaultStatus::Unlocked) {
            let line = said(t!("vault.takeover_open_first").into_owned())
                .debug_selector(|| "vault-takeover-open-first".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        } else if self.can_open(&Form::TakeOver) {
            let open = self.button(
                Button {
                    stop: Stop::TakeOver,
                    act: Act::Open(Form::TakeOver),
                    selector: "vault-take-over".into(),
                    label: t!("vault.takeover_yes").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            );
            self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(open));
        }
    }

    /// Deleting the vault: what is lost, the way in once more, the name of
    /// the vault typed out, and only then the action that deletes. The
    /// answer that keeps is the one that stands out.
    fn delete_vault_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(
            blocks,
            "vault-form-delete",
            t!("vault.delete_vault").into_owned(),
        );
        // What is lost, before anything is typed: as bright as text that
        // is read.
        let loses = said(loses_text(self.view.kept.len(), &self.view.ssh_keys))
            .text_color(rgb(TEXT))
            .debug_selector(|| "vault-delete-loses".into());
        let row = form_row(None, value_column().child(loses), false);
        self.push(blocks, row.mt(m(PAD)));
        // Mimir's SSH keys that go with it, each by name and kind, and who
        // can no longer log in: a key in the vault is gone for good, and a
        // key on a hardware key cannot be used without its handle.
        if let Some(lost) = keys_lost_text(&self.view.ssh_keys, &self.view.key_users) {
            let mut column = value_column().gap(m(PAD_SMALL));
            for (place, key) in self.view.ssh_keys.iter().enumerate() {
                column = column.child(
                    div()
                        .debug_selector(move || format!("vault-delete-key-{place}"))
                        .flex()
                        .flex_wrap()
                        .gap(m(PAD_SMALL))
                        .child(
                            div()
                                .text_color(rgb(TEXT))
                                .font_family(MONO_FONT)
                                .child(as_data(&key.name)),
                        )
                        .child(said(crate::ssh_page::key_kind_text(key.kind))),
                );
            }
            column = column.child(
                said(lost)
                    .text_color(rgb(TEXT))
                    .debug_selector(|| "vault-delete-keys-lost".into()),
            );
            self.push(blocks, form_row(None, column, false).mt(m(PAD_SMALL)));
        }

        self.proof_blocks(blocks, true, problem, window, cx);

        // The name as it has to be typed: literal, in the terminal's
        // typeface, and made fit to be shown like everything the core
        // hands out. A name that cannot be shown as it is cannot be typed
        // out either; such a vault is removed by hand.
        let name = div()
            .debug_selector(|| "vault-delete-name".into())
            .py(m(ROW_INSET))
            .text_color(rgb(TEXT))
            .child(as_data(&self.view.name));
        let ask = value_column()
            .child(said(t!("vault.delete_name_ask").into_owned()))
            .child(name);
        self.push(blocks, form_row(None, ask, false).mt(m(PAD)));
        self.typed_row(
            blocks,
            Stop::DeleteName,
            t!("vault.delete_name").into_owned(),
            None,
            problem,
            PAD_SMALL,
        );

        // The action that deletes is there only while the way in and the
        // name are. Until then its place says what is missing.
        let armed = self.delete_armed(cx) && self.sendable(&Form::DeleteVault);
        let send = armed.then(|| Button {
            stop: Stop::Submit,
            act: Act::Submit,
            selector: "vault-delete-vault-yes".into(),
            label: t!("vault.delete_vault_yes").into_owned(),
            tone: Tone::Plain,
        });
        let not_yet = (!armed && !self.sent).then(|| {
            div()
                .debug_selector(|| "vault-delete-not-yet".into())
                .py(m(ROW_INSET))
                .text_color(rgb(TEXT_FAINT))
                .child(t!("vault.delete_not_yet").into_owned())
        });
        let going_on = if self.proof_by() == Some(ProofBy::Key) {
            self.touch_going_on()
        } else {
            going_on("vault-working", t!("vault.deleting").into_owned())
        };
        let ends = Ends {
            send,
            going_on,
            leave: Button {
                stop: Stop::Cancel,
                act: Act::Cancel,
                selector: "vault-delete-vault-no".into(),
                label: t!("vault.delete_vault_no").into_owned(),
                tone: Tone::Primary,
            },
            above: not_yet,
            marked: false,
        };
        self.form_ends(blocks, ends, window, cx);

        let by_hand = self.by_hand();
        let row = form_row(None, value_column().child(by_hand), false);
        self.push(blocks, row.mt(m(PAD)));
    }

    /// Exporting the vault: what goes and what does not, the path of the
    /// new file, its passphrase twice, and the way in once more. There is
    /// no export in clear.
    fn export_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(blocks, "vault-form-export", t!("vault.export").into_owned());
        // The secrets of profiles are what goes, counted by the rule the
        // core exports by: the list of kept secrets is made by it.
        let count = self.view.kept.len();
        if count == 0 {
            // Nothing would go: no file, no passphrase, no proof. The form
            // says so, and leaving it is all there is to do.
            let nothing = form_sentence("vault-export-nothing", export_text(0));
            self.push(blocks, nothing.mt(m(PAD)));
            let ends = Ends {
                send: None,
                going_on: going_on("vault-working", t!("vault.exporting").into_owned()),
                leave: Self::cancel_button(),
                above: None,
                marked: false,
            };
            self.form_ends(blocks, ends, window, cx);
            return;
        }
        let what = form_sentence("vault-export-what", export_text(count));
        self.push(blocks, what.mt(m(PAD)));
        // The ways in stay behind, and why: said before anything is typed.
        let ways = form_sentence("vault-export-ways", t!("vault.export_ways").into_owned());
        self.push(blocks, ways.mt(m(PAD_SMALL)));
        let hint = div()
            .debug_selector(|| "vault-file-hint".into())
            .py(m(ROW_INSET))
            .child(t!("vault.export_file_hint").into_owned());
        self.typed_row(
            blocks,
            Stop::File,
            t!("vault.file").into_owned(),
            Some(hint),
            problem,
            PAD,
        );
        let count = MIN_MASTER;
        let rule = div()
            .debug_selector(|| "vault-passphrase-rule".into())
            .py(m(ROW_INSET))
            .child(t!("vault.passphrase_rule", count = count).into_owned());
        self.typed_row(
            blocks,
            Stop::Passphrase,
            t!("vault.passphrase").into_owned(),
            Some(rule),
            problem,
            PAD_SMALL,
        );
        self.typed_row(
            blocks,
            Stop::PassphraseAgain,
            t!("vault.master_again").into_owned(),
            None,
            problem,
            PAD_SMALL,
        );
        self.proof_blocks(blocks, true, problem, window, cx);
        let by_key = self.proof_by() == Some(ProofBy::Key);
        let send = (!by_key || self.key_takes_pin()).then(|| Button {
            stop: Stop::Submit,
            act: Act::Submit,
            selector: "vault-export-yes".into(),
            label: t!("vault.export_yes").into_owned(),
            tone: Tone::Primary,
        });
        let going_on = if by_key {
            self.touch_going_on()
        } else {
            going_on("vault-working", t!("vault.exporting").into_owned())
        };
        let ends = Ends {
            send,
            going_on,
            leave: Self::cancel_button(),
            above: None,
            marked: false,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// Importing an export: first its path and passphrase, and what it
    /// holds once it is read; then a choice for every conflict (keep, or
    /// replace with what the file holds), the passphrase once more, and
    /// only then the action that imports.
    fn import_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        problem: Option<Problem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.form_head(blocks, "vault-form-import", t!("vault.import").into_owned());
        let Some((file, holds)) = self.holds.clone() else {
            let how = form_sentence("vault-import-how", t!("vault.import_how").into_owned());
            self.push(blocks, how.mt(m(PAD)));
            self.typed_row(
                blocks,
                Stop::File,
                t!("vault.file").into_owned(),
                None,
                problem,
                PAD,
            );
            self.typed_row(
                blocks,
                Stop::Passphrase,
                t!("vault.passphrase").into_owned(),
                None,
                problem,
                PAD_SMALL,
            );
            let ends = Ends {
                send: Some(Button {
                    stop: Stop::Submit,
                    act: Act::Submit,
                    selector: "vault-import-read".into(),
                    label: t!("vault.import_read").into_owned(),
                    tone: Tone::Primary,
                }),
                going_on: going_on("vault-working", t!("vault.import_reading").into_owned()),
                leave: Self::cancel_button(),
                above: None,
                marked: false,
            };
            self.form_ends(blocks, ends, window, cx);
            return;
        };

        // The file that was read, as it was typed: literal, never cut.
        let path = div()
            .debug_selector(|| "vault-import-file".into())
            .py(m(ROW_INSET))
            .text_color(rgb(TEXT))
            .child(as_data(&file));
        let row = form_row(
            Some(t!("vault.file").into_owned()),
            value_column().child(path),
            false,
        );
        self.push(blocks, row.mt(m(PAD)));

        let total = holds.new.len() + holds.same.len() + holds.conflicts.len();
        let sum = form_sentence(
            "vault-import-sum",
            t!(
                "vault.import_sum",
                total = total,
                new = holds.new.len(),
                same = holds.same.len(),
                conflicts = holds.conflicts.len()
            )
            .into_owned(),
        );
        self.push(blocks, sum.mt(m(PAD_SMALL)));

        // What is added, by name.
        if !holds.new.is_empty() {
            let names = holds.new.iter().map(|name| {
                div()
                    .py(m(ROW_INSET))
                    .text_color(rgb(TEXT))
                    .child(self.import_label(name))
            });
            let list = value_column()
                .debug_selector(|| "vault-import-new".into())
                .children(names.collect::<Vec<_>>());
            let row = form_row(Some(t!("vault.import_new").into_owned()), list, false);
            self.push(blocks, row.mt(m(PAD)));
        }

        // Every conflict with its choice: keep is what stands until the
        // user chooses otherwise, for this name alone.
        for (index, name) in holds.conflicts.iter().enumerate() {
            let label = self.import_label(name);
            let on = self.replace.contains(name);
            let choice = self.option(
                Choice {
                    stop: Stop::Conflict(index),
                    act: Act::Replace(name.clone()),
                    selector: format!("vault-conflict-{index}"),
                    on,
                    words: t!("vault.import_replace").into_owned(),
                },
                window,
                cx,
            );
            let state = if on {
                t!("vault.import_replaced").into_owned()
            } else {
                t!("vault.import_kept").into_owned()
            };
            let value = value_column()
                .child(div().py(m(ROW_INSET)).text_color(rgb(TEXT)).child(label))
                .child(
                    div()
                        .debug_selector(move || format!("vault-conflict-{index}-state"))
                        .py(m(ROW_INSET))
                        .child(state),
                )
                .child(div().flex().child(choice));
            let head = (index == 0).then(|| t!("vault.import_conflicts").into_owned());
            let row = form_row(head, value, false);
            self.push(blocks, row.mt(m(PAD_SMALL)));
        }

        let again = form_sentence("vault-import-again", t!("vault.import_again").into_owned());
        self.push(blocks, again.mt(m(PAD)));
        self.typed_row(
            blocks,
            Stop::Passphrase,
            t!("vault.passphrase").into_owned(),
            None,
            problem,
            PAD_SMALL,
        );
        let ends = Ends {
            send: Some(Button {
                stop: Stop::Submit,
                act: Act::Submit,
                selector: "vault-import-yes".into(),
                label: t!("vault.import_yes").into_owned(),
                tone: Tone::Plain,
            }),
            going_on: going_on("vault-working", t!("vault.importing").into_owned()),
            leave: Self::cancel_button(),
            above: None,
            marked: false,
        };
        self.form_ends(blocks, ends, window, cx);
    }

    /// A secret of an export, as the list of secrets would name it: the
    /// profile and which of its secrets. A profile this machine knows is
    /// named as it is called here; one it does not know is said in words,
    /// with the start of its id. Only a name that is no secret of a profile
    /// at all is shown as it is, as data.
    fn import_label(&self, name: &str) -> String {
        let mut parts = name.split('/');
        let (Some("ssh"), Some(profile), Some(slot), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return as_data(name);
        };
        let place = slot.strip_prefix("jump").map(str::parse::<u8>);
        let slot = match (slot, place) {
            ("login", _) => SecretSlot::Login,
            ("jump", _) => SecretSlot::Jump,
            (_, Some(Ok(place))) => SecretSlot::Hop(place),
            _ => return as_data(name),
        };
        let called = self
            .view
            .profiles
            .iter()
            .find(|known| known.id == profile)
            .map(|known| known.name.as_str())
            .or_else(|| {
                let row = self.view.kept.iter().find(|row| row.profile == profile)?;
                row.name.as_deref()
            })
            .filter(|called| !called.trim().is_empty());
        let who = match called {
            Some(called) => as_data(called),
            None => {
                let id: String = profile.chars().take(SHORT_ID).collect();
                let id = format!("{}\u{2026}", as_data(&id));
                t!("vault.import_profile_elsewhere", id = id).into_owned()
            }
        };
        format!("{who} \u{b7} {}", slot_text(slot))
    }

    /// Export and import, under the secrets: what they are in a sentence,
    /// and the actions that open their forms. While one of them is open
    /// the section is that form, in the slot.
    fn transfer_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // Like what deletes: nothing where the core has named no way in.
        let in_the_slot = matches!(self.shown_form(), Some(Form::Export | Form::Import));
        if !self.lists() || self.view.ways.is_empty() || in_the_slot {
            return;
        }
        let title = t!("vault.transfer_title").into_owned();
        self.layout.section(title.clone(), blocks.len());
        let title = page::section(title);
        let head = block()
            .debug_selector(|| "vault-transfer-section".into())
            .child(title);
        self.push(blocks, head);
        let about = if self.view.status == Some(VaultStatus::Unlocked) {
            t!("vault.transfer_about").into_owned()
        } else {
            t!("vault.transfer_locked").into_owned()
        };
        let about = said(about).debug_selector(|| "vault-transfer-about".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(about));
        // Why there is no export: it would hold nothing.
        let open = self.view.status == Some(VaultStatus::Unlocked);
        if open && self.view.kept.is_empty() {
            let nothing = said(export_text(0)).debug_selector(|| "vault-export-nothing".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(nothing));
        }

        let mut actions = Vec::new();
        if self.can_open(&Form::Export) {
            actions.push(self.button(
                Button {
                    stop: Stop::Export,
                    act: Act::Open(Form::Export),
                    selector: "vault-export".into(),
                    label: t!("vault.export").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            ));
        }
        if self.can_open(&Form::Import) {
            actions.push(self.button(
                Button {
                    stop: Stop::Import,
                    act: Act::Open(Form::Import),
                    selector: "vault-import".into(),
                    label: t!("vault.import").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            ));
        }
        if !actions.is_empty() {
            let row = block()
                .mt(m(PAD_SMALL))
                .flex()
                .flex_wrap()
                .gap(m(PAD_SMALL))
                .children(actions);
            self.push(blocks, row);
        }
    }

    /// What is left to whoever has no way in any more: Mimir cannot delete
    /// the vault then, and says where it is. The path is literal: it
    /// stands in the terminal's typeface, on as many lines as it takes,
    /// and is never cut short.
    fn by_hand(&self) -> Div {
        let (path, colour) = match &self.view.directory {
            Some(path) => (path.display().to_string(), TEXT),
            None => (t!("vault.directory_none").into_owned(), TEXT_FAINT),
        };
        div()
            .debug_selector(|| "vault-delete-by-hand".into())
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(said(t!("vault.delete_by_hand").into_owned()))
            .child(div().text_color(rgb(colour)).child(path))
    }

    /// The ways into the vault: the name of the list on a rule, the names
    /// of the columns, a row for each way, and under them the action that
    /// adds a hardware key. Nothing where the core has named no way.
    fn ways_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.view.ways.is_empty() {
            return;
        }
        let title = t!("vault.ways_title").into_owned();
        self.layout.section(title.clone(), blocks.len());
        let title = page::section(title);
        let head = block().debug_selector(|| "vault-ways".into()).child(title);
        self.push(blocks, head);
        self.push(blocks, way_heads());

        let ways = self.view.ways.clone();
        let lines = self.way_lines();
        for (index, (way, line)) in ways.iter().zip(&lines).enumerate() {
            let row = self.way_row(index, way, line, window, cx);
            self.push(blocks, row);
            self.way_says_block(blocks, index, way);
        }

        if self.can_open(&Form::AddKey) {
            let add = self.button(
                Button {
                    stop: Stop::AddKey,
                    act: Act::Open(Form::AddKey),
                    selector: "vault-add-key".into(),
                    label: t!("vault.add_key").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            );
            self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(add));
        }
        // Why there is no action for a hardware key, in one line.
        if self.view.key == Some(KeyStatus::Unavailable) {
            let line = said(keys_unavailable()).debug_selector(|| "vault-keys-unavailable".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(line));
        }
        self.set_master_block(blocks, window, cx);
        self.keep_only_block(blocks, window, cx);
        self.advice_blocks(blocks);
    }

    /// One row of the list of ways: what the way is, what the user called
    /// it, and what can be done with it as the vault stands. While a form
    /// is open or a request is on its way that is nothing.
    fn way_row(
        &mut self,
        index: usize,
        way: &VaultWay,
        line: &WayLine,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let own = match way.kind {
            VaultWayKind::MasterPassword => (
                Form::ChangePassword,
                Stop::Change,
                "vault-change-password".to_owned(),
                t!("vault.way_change").into_owned(),
            ),
            VaultWayKind::HardwareKey => (
                Form::KeyUnlock {
                    way: way.id.clone(),
                },
                Stop::WayOpen(index),
                format!("vault-way-open-{index}"),
                t!("vault.way_open").into_owned(),
            ),
        };
        let remove = (
            Form::RemoveWay {
                way: way.id.clone(),
            },
            Stop::WayRemove(index),
            format!("vault-way-remove-{index}"),
            t!("vault.way_remove").into_owned(),
        );
        let mut actions = div().flex().flex_wrap().items_center().gap(m(PAD_SMALL));
        for (form, stop, selector, label) in [own, remove] {
            if self.can_open(&form) {
                let action = self.button(
                    Button {
                        stop,
                        act: Act::Open(form),
                        selector,
                        label,
                        tone: Tone::Plain,
                    },
                    window,
                    cx,
                );
                actions = actions.child(action);
            }
        }

        let kind = page::cell(WAY_COLUMN)
            .debug_selector(move || format!("vault-way-kind-{index}"))
            .py(m(ROW_INSET))
            .child(line.kind.clone());
        // A name is the user's own and as bright as text that is read. A
        // cell takes another line rather than cut a name short.
        let name = page::cell(WAY_NAME_COLUMN)
            .debug_selector(move || format!("vault-way-name-{index}"))
            .py(m(ROW_INSET))
            .text_color(rgb(TEXT))
            .children((!line.name.is_empty()).then(|| line.name.clone()));
        // Where the main part is too narrow for all of it, the actions go
        // to another line, the way a word does.
        block()
            .debug_selector(move || format!("vault-way-{index}"))
            .py(m(ROW_GAP))
            .flex()
            .flex_wrap()
            .items_start()
            .gap_x(m(PAD))
            .child(kind)
            .child(name)
            .child(actions)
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
        let title = t!("vault.kept_title").into_owned();
        self.layout.section(title.clone(), blocks.len());
        let title = page::section(title);
        let head = block().debug_selector(|| "vault-kept".into()).child(title);
        self.push(blocks, head);

        let lines = self.lines();
        let keys = self.key_lines();
        if lines.is_empty() {
            // An empty list says what would be in it. Where the vault keeps
            // the secret parts of SSH keys, it does not say that nothing is
            // kept: only that no secret of a profile is.
            let (key, selector) = if keys.is_empty() {
                (t!("vault.empty").into_owned(), "vault-empty")
            } else {
                (
                    t!("vault.empty_profiles").into_owned(),
                    "vault-empty-profiles",
                )
            };
            let empty = said(key).debug_selector(move || selector.into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(empty));
            self.key_blocks_kept(blocks, &keys);
            self.shell_settings_kept(blocks);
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
        self.key_blocks_kept(blocks, &keys);
        self.shell_settings_kept(blocks);
    }

    /// The texts of own shell settings among what the vault keeps, by the
    /// profiles they belong to, in one sentence that says what they are for:
    /// no secret, and nothing the user has to do. Nothing where none is
    /// kept.
    fn shell_settings_kept(&mut self, blocks: &mut Vec<AnyElement>) {
        let names: Vec<String> = self
            .view
            .shell_settings
            .iter()
            .map(|profile| {
                // A name is the user's own: made fit to be shown. That the
                // profile is gone is said with its id.
                if profile.name.is_empty() {
                    t!("vault.shell_settings_gone", id = as_data(&profile.id)).into_owned()
                } else {
                    as_data(&profile.name)
                }
            })
            .collect();
        if names.is_empty() {
            return;
        }
        let line = said(t!("vault.shell_settings_kept", names = names.join(", ")).into_owned())
            .debug_selector(|| "vault-shell-settings".into());
        self.push(blocks, block().mt(m(PAD)).child(line));
    }

    /// Mimir's SSH keys among what the vault keeps: the names of the
    /// columns, a row for each key with what the user called it and what
    /// kind it is, and one sentence on where their secret part is and
    /// where a key is deleted. Read only: nothing here changes a key.
    /// Nothing where Mimir has no SSH key.
    fn key_blocks_kept(&mut self, blocks: &mut Vec<AnyElement>, keys: &[KeyLine]) {
        if keys.is_empty() {
            return;
        }
        self.push(blocks, key_heads());
        for (index, line) in keys.iter().enumerate() {
            // A name is the user's own and as bright as text that is read.
            // A cell takes another line rather than cut a name short.
            let name = page::cell(PROFILE_COLUMN)
                .debug_selector(move || format!("vault-key-name-{index}"))
                .py(m(ROW_INSET))
                .text_color(rgb(TEXT))
                .child(line.name.clone());
            let kind = page::cell(KEY_KIND_COLUMN)
                .debug_selector(move || format!("vault-key-kind-{index}"))
                .py(m(ROW_INSET))
                .child(line.kind.clone());
            let row = block()
                .debug_selector(move || format!("vault-key-{index}"))
                .py(m(ROW_GAP))
                .flex()
                .flex_wrap()
                .items_start()
                .gap_x(m(PAD))
                .child(name)
                .child(kind);
            self.push(blocks, row);
        }
        let about =
            said(t!("vault.keys_kept").into_owned()).debug_selector(|| "vault-keys-kept".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(about));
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
            .min_w(m(room))
            .flex_none()
            .flex()
            .items_center()
            .gap(m(PAD_SMALL));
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
            .py(m(ROW_INSET))
            .flex()
            .flex_col()
            .child(name)
            .children(id);
        let secret = page::cell(SECRET_COLUMN)
            .debug_selector(move || format!("vault-secret-{index}"))
            .py(m(ROW_INSET))
            .child(line.secret.clone());
        // Where the main part is too narrow for all of it, the action goes
        // to another line, the way a word does.
        block()
            .debug_selector(move || format!("vault-row-{index}"))
            .py(m(ROW_GAP))
            .flex()
            .flex_wrap()
            .items_start()
            .gap_x(m(PAD))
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
            .gap(m(PAD_SMALL))
            .child(
                // Where a row is too narrow for all of it, the words give
                // way and the answers stay.
                div()
                    .min_w_0()
                    .truncate()
                    .pr(m(PAD_SMALL))
                    .text_color(rgb(TEXT))
                    .child(t!("vault.delete_question").into_owned()),
            )
            .child(yes)
            .child(no)
    }

    /// What deletes the vault, last on the page: one sentence that says
    /// what it does, the action that asks for it, and what is left to
    /// whoever has no way in any more. While the form that deletes is open
    /// the section is that form, in the slot.
    fn delete_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let in_the_slot = matches!(self.shown_form(), Some(Form::DeleteVault));
        if self.view.ways.is_empty() || in_the_slot {
            return;
        }
        let title = t!("vault.delete_vault").into_owned();
        self.layout.section(title.clone(), blocks.len());
        let title = page::section(title);
        let head = block()
            .debug_selector(|| "vault-delete-section".into())
            .child(title);
        self.push(blocks, head);

        let about = said(t!("vault.delete_vault_about").into_owned())
            .debug_selector(|| "vault-delete-about".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(about));

        if self.can_open(&Form::DeleteVault) {
            let open = self.button(
                Button {
                    stop: Stop::DeleteVault,
                    act: Act::Open(Form::DeleteVault),
                    selector: "vault-delete-vault".into(),
                    label: t!("vault.delete_vault").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            );
            self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(open));
        }

        let by_hand = self.by_hand().max_w(m(PROSE_WIDTH));
        self.push(blocks, block().mt(m(PAD)).child(by_hand));
    }

    /// A vault existed here and is not found (`docs/SPEC.md`, "Zweiter
    /// Zeuge: die Tresor-Marke"): the state, the question in one clear
    /// sentence, what the answer does, and the one action that gives it.
    /// Nothing to type, no list, and no set-up: a new vault only after the
    /// user said that this one is gone.
    fn missing_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let question = said(t!("vault.missing").into_owned())
            .text_color(rgb(TEXT))
            .debug_selector(|| "vault-missing".into());
        let about = said(t!("vault.missing_about").into_owned())
            .debug_selector(|| "vault-missing-about".into());
        let head = block()
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(self.state_line())
            .children(self.done_line())
            .child(question)
            .child(about);
        self.push(blocks, head);
        let gone = self.button(
            Button {
                stop: Stop::Gone,
                act: Act::Gone,
                selector: "vault-gone".into(),
                label: t!("vault.gone").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        self.push(blocks, block().mt(m(PAD)).flex().child(gone));
    }

    /// Why there is no vault in this run. There is nothing to type and no
    /// list.
    fn unavailable_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let reason = said(t!("vault.unavailable").into_owned())
            .debug_selector(|| "vault-unavailable".into());
        let none = block()
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(self.state_line())
            .child(reason);
        self.push(blocks, none);
    }

    /// The notes of the page in the order they are read: how the vault is
    /// protected, what a forgotten master password means, what a way in
    /// is, what a hardware key is and how Mimir keeps it from locking,
    /// where the vault is on disk, and that deleting a secret needs no
    /// open vault. They stand in the rail, or under the content in a window
    /// too narrow for both.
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

        let ways = note_block()
            .debug_selector(|| "vault-note-ways".into())
            .child(page::note_title(t!("vault.note_ways_title").into_owned()))
            .child(page::note(t!("vault.note_ways").into_owned()));

        // The one place that says what else a hardware key is called.
        let keys = note_block()
            .debug_selector(|| "vault-note-keys".into())
            .child(page::note_title(t!("vault.note_keys_title").into_owned()))
            .child(page::note(t!("vault.note_keys").into_owned()));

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

        let transfer = note_block()
            .debug_selector(|| "vault-note-transfer".into())
            .child(page::note_title(
                t!("vault.note_transfer_title").into_owned(),
            ))
            .child(page::note(t!("vault.note_transfer").into_owned()));

        // What deletes stays the last word, as on the page.
        vec![protection, master, ways, keys, disk, transfer, delete]
    }

    /// The notes as the last blocks of the main part, behind a rule: where
    /// they stand in a window too narrow for the rail.
    fn note_blocks(&mut self, blocks: &mut Vec<AnyElement>, notes: Vec<Div>) {
        self.push(blocks, block().mt(m(2. * PAD)).child(page::rule()));
        for note in notes {
            let note = note.max_w(m(PROSE_WIDTH));
            self.push(blocks, block().mt(m(2. * PAD)).child(note));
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
            .map(|(index, note)| note.when(index > 0, |note| note.mt(m(PAD))));
        page::rail("vault-rail")
            .debug_selector(|| "vault-rail".into())
            .track_scroll(&self.rail_scroll)
            .children(notes)
    }
}

/// A field, and the subscription that tells the page of every key typed
/// into it. A masked field shows one bullet for each character, never
/// copies, never cuts, and hands nothing to the input method.
fn typed_field(masked: bool, cx: &mut Context<VaultPage>) -> (Entity<TextField>, Subscription) {
    let field = cx.new(|cx| {
        let mut field = TextField::new(cx);
        field.set_masked(masked, cx);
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

/// What a field holds, on its way to the owner: in a form that shows
/// nothing of itself when printed and is wiped when it is dropped.
fn secret_in(field: &Entity<TextField>, cx: &App) -> SecretText {
    SecretText::new(field.read(cx).text().to_owned())
}

/// How many cells of the terminal's type a text takes.
fn cells(text: &str) -> usize {
    text.chars().count()
}

/// How wide an action with these words is: the words, the room beside them
/// and the frame, as [`page::button_look`] sets them.
pub fn action_width(label: &str) -> f32 {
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

/// How wide a row of the list of ways is at most in a language: its two
/// columns, the widest actions a row can have, and the gaps between them.
/// A main part that is narrower puts the actions on a line of their own.
pub fn way_row_width(locale: &str) -> f32 {
    let width = |key: &str| action_width(&crate::text(key, locale));
    // A key that opens the vault, or the master password that can be
    // changed and removed.
    let open = width("vault.way_open");
    let change = width("vault.way_change") + PAD_SMALL + width("vault.way_remove");
    WAY_COLUMN + WAY_NAME_COLUMN + open.max(change) + 2. * PAD
}

/// A part of the main part that lies directly in it: as wide as the main
/// part, with its content kept away from the edges, and never squeezed when
/// the content is taller than the window. The main part scrolls to such
/// parts.
fn block() -> Div {
    // Two paddings from the edge, as the text of every other page stands.
    div().flex_none().w_full().px(m(2. * PAD))
}

/// Why this run cannot talk to hardware keys, in a sentence: this build is
/// without them (`crate::build_features`), or the run was started without
/// one.
fn keys_unavailable() -> String {
    let key = crate::build_features::keys_unavailable_key(crate::build_features::HARDWARE_KEY);
    t!(key).into_owned()
}

/// A sentence that stands in the main part: in the typeface of prose, and
/// no wider than can be read.
fn said(text: String) -> Div {
    page::note(text).max_w(m(PROSE_WIDTH))
}

/// A note: its name, and under it what belongs to it.
fn note_block() -> Div {
    div().flex_none().flex().flex_col().gap(m(PAD_SMALL))
}

/// The name of a field, in the first column of a form. A row without a
/// name keeps the column, and no height: where the value goes under the
/// name in a narrow window, no empty line stands above it.
fn label_cell(label: Option<String>) -> Div {
    let named = label.is_some();
    div()
        .w(m(LABEL_COLUMN))
        .max_w_full()
        .flex_none()
        .when(named, |cell| cell.py(m(ROW_INSET)))
        .children(label)
}

/// The second column of a form: what stands in it is one under the other
/// and no wider than the column.
fn value_column() -> Div {
    div().flex_1().min_w_0().flex().flex_col()
}

/// A row of a form: the name of what it holds in the first column, and in
/// the second what is typed or read. Built on [`page::form_row`]: where the
/// value would be squeezed beside the name, it goes under it and takes the
/// whole width, so nothing of a form runs past the edge in a narrow
/// window or at a large text. A row that says what is wrong is `marked`.
fn form_row(label: Option<String>, value: Div, marked: bool) -> Div {
    block()
        .relative()
        .child(page::form_row(label_cell(label), value))
        // A bar at the edge marks the row: a problem is told by its place
        // and its words, not by a colour. Red is the lamp of an agent that
        // failed.
        .when(marked, |block| {
            block.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(m(PROBLEM_BAR))
                    .bg(rgb(TEXT)),
            )
        })
}

/// A field with its name before it. `beside` stands behind the field,
/// `under` right under it. Where the row is too narrow for the field and
/// what stands beside it, that goes to the next line whole
/// ([`page::beside`]); the field is never squeezed to nothing and no
/// button is cut. A row that says what is wrong with its field is
/// `marked`.
fn field_row(
    label: String,
    field: Div,
    beside: Option<AnyElement>,
    under: Option<Div>,
    marked: bool,
) -> Div {
    let value = value_column()
        .child(page::beside().child(field).children(beside))
        .children(under);
    form_row(Some(label), value, marked)
}

/// A sentence of a form, in the column of the fields: everything of a form
/// that is read or typed starts at one edge.
fn form_sentence(selector: &'static str, text: String) -> Div {
    let sentence = said(text).debug_selector(move || selector.into());
    form_row(None, value_column().child(sentence), false)
}

/// The tries that are left on the key, as a row of the form: a number
/// beside its name. While few are left it is `large` and heavy, and that
/// is all that marks it: the one loud thing of a form needs no bar beside
/// it, and a bar stays the sign of something wrong.
fn tries_row(tries: u32, large: bool) -> Div {
    let number = div()
        .debug_selector(|| "vault-tries".into())
        .flex_none()
        .text_color(rgb(TEXT))
        .child(tries.to_string());
    let number = if large {
        number
            .text_size(m(TRIES_SIZE))
            .line_height(m(TRIES_LINE))
            .font_weight(FontWeight::BOLD)
    } else {
        number.py(m(ROW_INSET))
    };
    // The name stands at the middle of the number, however large that is.
    block()
        .flex()
        .items_center()
        .gap(m(PAD))
        .child(label_cell(Some(t!("vault.tries").into_owned())))
        .child(value_column().child(div().flex().child(number)))
}

/// The rule for a new master password, under its field from the start.
fn rule_line() -> Div {
    let count = MIN_MASTER;
    div()
        .debug_selector(|| "vault-rule".into())
        .py(m(ROW_INSET))
        .child(t!("vault.master_rule", count = count).into_owned())
}

/// A block with something in the second column of the form, where the
/// fields are, and nothing before it. What stands there keeps its own
/// width; in a row too narrow for the column and it, it starts at the
/// edge of the form instead.
fn beside_labels(content: AnyElement) -> Div {
    form_row(
        None,
        value_column().child(div().flex().child(content)),
        false,
    )
}

/// What is wrong with a field, right under it: as bright as text that is
/// read.
fn problem_line(text: String) -> Div {
    div()
        .debug_selector(|| "vault-problem".into())
        .py(m(ROW_INSET))
        .text_color(rgb(TEXT))
        .child(text)
}

/// What did not work and no field has to answer for. It stands right under
/// the band and does not scroll: whatever part of the page is in view, it
/// is read. The mark of what failed, and words as bright as text that is
/// read: no colour.
fn notice(text: String, close: Stateful<Div>) -> Div {
    div()
        .debug_selector(|| "vault-problem".into())
        .flex_none()
        .px(m(PAD))
        .py(m(PAD_SMALL))
        .flex()
        .items_start()
        .gap(m(PAD))
        .border_b_1()
        .border_color(rgb(LINE))
        .text_color(rgb(TEXT))
        .child(div().flex_none().child(AgentState::Failed.mark()))
        .child(closing::row(text, close).flex_1().min_w_0())
}

/// What goes on where an action stood: a state, not an action. No frame,
/// and the mark of work that goes on, as the row of an agent has it.
fn working(text: String) -> Div {
    div()
        .debug_selector(|| "vault-working".into())
        .h(m(ROW_HEIGHT))
        .flex_none()
        .px(m(PAD + OUTLINE))
        .flex()
        .items_center()
        .gap(m(PAD_SMALL))
        .whitespace_nowrap()
        .text_color(rgb(TEXT))
        .child(AgentState::Working.mark())
        .child(text)
}

/// The same where the action of a form stood. Its words can be a whole
/// sentence ("touch the key now, and once more when it asks again"), so
/// they take another line where the form is narrow.
fn going_on(selector: &'static str, text: String) -> Div {
    div()
        .debug_selector(move || selector.into())
        .min_h(m(ROW_HEIGHT))
        .min_w_0()
        .px(m(PAD + OUTLINE))
        .flex()
        .items_center()
        .gap(m(PAD_SMALL))
        .text_color(rgb(TEXT))
        .child(div().flex_none().child(AgentState::Working.mark()))
        .child(div().min_w_0().child(text))
}

/// What the page says about touching the key while a request is at it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TouchLine {
    /// Which touch of how many, where a request needs more than one and
    /// the key waits for one of them.
    pub count: Option<String>,
    /// What to do.
    pub says: String,
}

impl TouchLine {
    /// The line for touch `touch` of `of`; `touch` is 0 until the core
    /// has said that a PIN went to the key.
    fn of(touch: u8, of: u8) -> Self {
        let count = (of > 1 && touch > 0).then(|| {
            t!(
                "vault.touch_count",
                touch = touch.to_string(),
                of = of.to_string()
            )
            .into_owned()
        });
        let says = match touch {
            0 => t!("vault.touch_soon"),
            1 => t!("vault.touch"),
            _ => t!("vault.touch_again"),
        };
        Self {
            count,
            says: says.into_owned(),
        }
    }
}

/// What stands where the action of a form stood while its request is at
/// the hardware key: which touch the key waits for, and what to do.
///
/// The key blinks at the moment the page changes this row, and the eye is
/// on the key then. So the row changes in more than its words: a request
/// with several touches has a step for each, the one the key waits for
/// in the colour of what waits for the user, and its count stands heavy
/// before the sentence. Until the key waits for anything, the row is as
/// quiet as any other that says "working".
fn touch_row(touch: u8, of: u8) -> Div {
    let line = TouchLine::of(touch, of);
    let waits = touch > 0;
    let state = if waits {
        AgentState::Waiting
    } else {
        AgentState::Working
    };
    let steps = (of > 1).then(|| {
        let step = |number: u8| {
            let colour = if number < touch {
                // Done: as bright as text, and no longer asking.
                TEXT_MUTED
            } else if number == touch {
                WAITING
            } else {
                LINE
            };
            div()
                .flex_none()
                .w(m(TOUCH_STEP_WIDTH))
                .h(m(TOUCH_STEP_HEIGHT))
                .rounded(m(TOUCH_STEP_HEIGHT / 2.))
                .bg(rgb(colour))
        };
        div()
            .debug_selector(|| "vault-touch-steps".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(m(TOUCH_STEP_GAP))
            .children((1..=of).map(step))
    });
    let count = line.count.map(|count| {
        div()
            .debug_selector(|| "vault-touch-count".into())
            .flex_none()
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(WAITING))
            .child(count)
    });
    div()
        .debug_selector(|| "vault-touch".into())
        .min_h(m(ROW_HEIGHT))
        .min_w_0()
        .px(m(PAD + OUTLINE))
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(m(PAD_SMALL))
        .text_color(rgb(TEXT))
        .child(
            div()
                .flex_none()
                .text_color(rgb(state.text()))
                .child(state.mark()),
        )
        .children(steps)
        .children(count)
        .child(div().min_w_0().child(line.says))
}

/// Under a field for the PIN of a key: what becomes of what is typed
/// there. It says what Mimir does and no more.
fn pin_kept_nowhere(selector: &'static str) -> Div {
    // A sentence of the form like its others: in the typeface of prose,
    // and no wider than can be read.
    said(t!("vault.pin_kept_nowhere").into_owned())
        .debug_selector(move || selector.into())
        .py(m(ROW_INSET))
}

/// The names of the columns, above the list. They stand in cells like
/// those of a row, so that each stands above its column.
fn column_heads() -> Div {
    let head = |selector: &'static str, width: f32, name: String| {
        page::cell(width)
            .debug_selector(move || selector.into())
            .child(page::column_head(name))
    };
    let names = names_line()
        .child(head(
            "vault-head-profile",
            PROFILE_COLUMN,
            t!("vault.column_profile").into_owned(),
        ))
        .child(head(
            "vault-head-secret",
            SECRET_COLUMN,
            t!("vault.column_secret").into_owned(),
        ));
    block()
        .debug_selector(|| "vault-columns".into())
        .mt(m(PAD_SMALL))
        .child(names)
}

/// The line of the names of a table's columns, on a hairline as on every
/// page ([`crate::page_parts::ledger`]): what follows are its rows. The
/// line is as wide as the text of the page, inside the room at its edges.
fn names_line() -> Div {
    crate::page_parts::ledger(div()).flex().gap_x(m(PAD))
}

/// The same above the list of SSH keys: it is the name of that group as
/// well, so its first column says what the rows are.
fn key_heads() -> Div {
    let head = |selector: &'static str, width: f32, name: String| {
        page::cell(width)
            .debug_selector(move || selector.into())
            .child(page::column_head(name))
    };
    let names = names_line()
        .child(head(
            "vault-head-key",
            PROFILE_COLUMN,
            t!("vault.column_key").into_owned(),
        ))
        .child(head(
            "vault-head-key-kind",
            KEY_KIND_COLUMN,
            t!("vault.column_kind").into_owned(),
        ));
    block()
        .debug_selector(|| "vault-keys-columns".into())
        .mt(m(PAD))
        .child(names)
}

/// The same above the list of ways.
fn way_heads() -> Div {
    let head = |selector: &'static str, width: f32, name: String| {
        page::cell(width)
            .debug_selector(move || selector.into())
            .child(page::column_head(name))
    };
    let names = names_line()
        .child(head(
            "vault-head-kind",
            WAY_COLUMN,
            t!("vault.column_kind").into_owned(),
        ))
        .child(head(
            "vault-head-name",
            WAY_NAME_COLUMN,
            t!("vault.column_name").into_owned(),
        ));
    block()
        .debug_selector(|| "vault-ways-columns".into())
        .mt(m(PAD_SMALL))
        .child(names)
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
        self.problem_placed = false;

        self.layout.begin();
        // The order of building is the order of reading, and so the order
        // of Tab: the band, then the main part.
        let band = self.band(window, cx);
        let problem = self.current_problem(cx);
        let mut blocks = Vec::new();
        match self.view.status {
            // While the memory is not protected and nobody chose to open
            // the vault anyway there is nothing to type: the page says why
            // under the state, and offers the choice.
            Some(VaultStatus::NotSetUp) if self.memory_shut() => {
                self.state_block(&mut blocks);
                self.memory_blocks(&mut blocks, window, cx);
            }
            Some(VaultStatus::NotSetUp) => {
                self.set_up_blocks(&mut blocks, problem, window, cx);
                self.memory_blocks(&mut blocks, window, cx);
            }
            Some(VaultStatus::Locked) => {
                // The slot: the field of the master password, or the form
                // that is open in its place.
                if self.form.is_some() {
                    self.state_block(&mut blocks);
                    self.form_blocks(&mut blocks, problem, window, cx);
                } else if self.memory_shut() {
                    self.state_block(&mut blocks);
                } else {
                    self.unlock_blocks(&mut blocks, problem, window, cx);
                }
                self.memory_blocks(&mut blocks, window, cx);
                self.swap_blocks(&mut blocks);
                // An older format says what it lacks; the keys can answer
                // for a new key also while the vault is locked.
                self.take_over_blocks(&mut blocks, window, cx);
                self.new_key_blocks(&mut blocks, window, cx);
                // Who can get in and what is kept can be read while the
                // vault is locked.
                self.pin_blocks(&mut blocks);
                self.ways_blocks(&mut blocks, window, cx);
                self.kept_blocks(&mut blocks, window, cx);
                self.auto_lock_blocks(&mut blocks, window, cx);
                self.transfer_blocks(&mut blocks, window, cx);
                self.delete_blocks(&mut blocks, window, cx);
            }
            Some(VaultStatus::Unlocked) => {
                self.state_block(&mut blocks);
                self.form_blocks(&mut blocks, problem, window, cx);
                if self.form.is_none() {
                    self.waiting_rights_blocks(&mut blocks, window, cx);
                }
                // Opened without the protection of the memory: said for as
                // long as it is open.
                self.memory_blocks(&mut blocks, window, cx);
                self.swap_blocks(&mut blocks);
                // What the index found is read before anything else is
                // done with the vault.
                self.health_blocks(&mut blocks);
                self.record_orphaned_blocks(&mut blocks, window, cx);
                self.take_over_blocks(&mut blocks, window, cx);
                self.new_key_blocks(&mut blocks, window, cx);
                self.pin_blocks(&mut blocks);
                self.ways_blocks(&mut blocks, window, cx);
                self.kept_blocks(&mut blocks, window, cx);
                self.auto_lock_blocks(&mut blocks, window, cx);
                // Export and import before what deletes: what is used more
                // often stands further from the end.
                self.transfer_blocks(&mut blocks, window, cx);
                self.delete_blocks(&mut blocks, window, cx);
            }
            Some(VaultStatus::Unavailable) => self.unavailable_block(&mut blocks),
            // A vault existed and is not found: the user is asked, and no
            // set-up is offered over it (finding H5).
            Some(VaultStatus::Missing) => self.missing_blocks(&mut blocks, window, cx),
            // Asked, and no answer yet: nothing is offered that may not be
            // there.
            None => self.state_block(&mut blocks),
        }
        let notes = self.notes();
        let step = self.layout.step(window);
        self.rail_shown = step.notes_beside();
        let rail = if self.rail_shown {
            Some(self.rail(notes))
        } else {
            self.note_blocks(&mut blocks, notes);
            None
        };
        self.settle_keyboard(window, cx);
        // A problem that no place of this frame has said is said under the
        // band.
        let under_band = problem.filter(|_| !self.problem_placed).map(|problem| {
            let close = closing::control(
                "vault-problem-close".to_owned(),
                cx.listener(|this, _, _, cx| {
                    this.close_problem(cx);
                }),
            );
            notice(self.problem_text(problem), close)
        });
        self.problem_under_band = under_band.is_some();

        // Only the main part scrolls, and its blocks are its only children:
        // the scroll handle counts them the way `place` does. Neither it nor
        // the rail sets a background: see the module documentation.
        let bar = self
            .layout
            .has_sections()
            .then(|| page_layout::section_bar("vault-section-bar", &self.layout, cx));
        let main = page_layout::main_part("vault-main", &self.scroll, page::MAIN_MAX_WIDTH)
            .py(m(PAD))
            .children(blocks);
        let below = page_layout::body(main, rail.map(IntoElement::into_any_element));

        page_layout::with_keys(div(), cx)
            .debug_selector(|| "vault-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::close_message))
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
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            // The band and what is said under it stay where they are.
            .child(band)
            .children(under_band)
            .children(bar)
            .child(below)
            .child(self.layout.measure(step, cx))
    }
}
