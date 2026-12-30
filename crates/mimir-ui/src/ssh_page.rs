//! The page "SSH", shown in the place of the panes: the profiles of the
//! user, and the editor for one of them.
//!
//! The page shows what it is given and decides nothing about a profile. Its
//! owner hands it the profiles and tells it which of them connect; what the
//! user wants comes out as an [`SshPageEvent`]. A profile is checked by the
//! core: the page only makes sure that a port is a number, because without
//! one there is no profile to send. What the core finds wrong comes back
//! through [`SshPage::save_refused`] and is shown at the fields.
//!
//! # The look
//!
//! The page is a pane, built from the kit in [`crate::page`]: a band that
//! stays, below it the main part that scrolls, and beside that the notes.
//!
//! ```text
//! +------------------------------------------------------------------------+
//! | SSH                                  [New profile] [Back to the panes]  |  band
//! +----------------------------------------------------+-------------------+
//! | Name       Address          Login      Session       | Connect           |
//! | Build box  dev@10.0.0.5:22  Key file   Kept in tmux  | A profile         |
//! |            via ops@gate:22                           | remembers a host  |
//! | [Connect] [Edit] [Delete]                            | and how you log   |
//! | Test host  ada@10.0.0.9:22  SSH agent  Ends with     | in there. ...     |
//! |                                        the connection|                   |
//! | [Connect] [Edit] [Delete]                            | Kept in tmux      |
//! |                                                      | Programs keep ... |
//! +----------------------------------------------------+-------------------+
//!   main                                                   rail
//! ```
//!
//! In a window with room for it a row is one line, with its actions behind
//! the last column. The editor:
//!
//! ```text
//! +------------------------------------------------------------------------+
//! | Edit profile "Build box"  [Save profile] [Cancel] [Duplicate] [Back]    |
//! +----------------------------------------------------+-------------------+
//! | Where ---------------------------------------------- | Keep sessions in  |
//! | Name        [Build box____________]                  | tmux on the host  |
//! | Host        [10.0.0.5_____________]                  | Programs keep ... |
//! |             A host is needed                         |                   |
//! | Login ---------------------------------------------- | Let the host      |
//! | (o) OpenSSH as configured  ( ) Stored password ...   | write to my       |
//! |  | How OpenSSH logs in                               | clipboard         |
//! |  | ( ) SSH agent  (o) Key file  ( ) Password         |                   |
//! | Key file    [~/.ssh/id_ed25519____] [Choose...]      |                   |
//! | Session -------------------------------------------- | Programs on the   |
//! | [ o] Keep sessions in tmux on the host               | host can then ... |
//! +----------------------------------------------------+-------------------+
//! ```
//!
//! A labelled row of the editor is a [`page::form_row`]: where the window
//! is too narrow for the name and the value side by side, the value goes
//! under its name and takes the whole width; a field and its button stand
//! [`page::beside`] each other and the button goes to the next line where
//! both do not fit. Nothing of the form runs past the edge or is cut.
//!
//! - **The list is a table.** One row for a profile: its name, where it
//!   goes, how it logs in, and what becomes of the programs in a pane when
//!   the connection ends, which is what a user most needs to know before
//!   connecting. A profile whose programs end with the connection says so
//!   in brighter words. Then the actions of the row, each in its frame.
//! - **A column is as wide as its widest text**, in steps of the terminal's
//!   cell, the way a terminal sets a table: a list of short names is not
//!   spread across the window. Where the window is too narrow for a row,
//!   the row takes another line, first for its actions; the names of the
//!   columns break the same way. A text longer than its column takes
//!   another line in its cell. Nothing is cut short.
//! - **The editor is a form on the same grid.** Its groups start with
//!   their name on a rule. A field has its name in a first column and what
//!   is wrong with it right under it; choices and switches start at the
//!   left edge, where their marks are read down the page.
//! - **The band holds what is done with the page as a whole**: a new
//!   profile in the list, Save and Cancel in the editor (and Duplicate for
//!   a saved profile without unsaved changes), and last the way back to
//!   the panes. It does not scroll, so Save is always at hand. What
//!   a refused Save has to say and no field shows stands right under it.
//! - **Sentences that explain are notes.** In a wide window they stand in
//!   the rail; in a narrow one they are the last block of the main part.
//!   A note about a choice has the words of that choice as its name. Only
//!   what is needed to fill in a field stays at the field.
//!
//! # The keyboard
//!
//! Everything that can be used is a *stop*: a field, a choice, a switch, a
//! button, a row of the list. Building the page puts the stops into the
//! order in which they are read, the band first, and Tab walks exactly that
//! order, so the keyboard can only be on something that is shown. A choice
//! is one stop; the arrow keys move inside it. The stop with the keyboard
//! has its frame in the colour of text, a field its brighter border.
//!
//! Enter and Space press what the keyboard is on; on a row of the list that
//! is Connect. Up and Down go from row to row, and from the first row up to
//! the action for a new profile in the band. In a field Enter saves the
//! profile, and Escape does what Cancel does.
//!
//! The keyboard is never left on something that is gone, and not on the
//! page itself either: when it arrives there, it goes on to the stop it was
//! on last, or to the first row of the list. So the owner gives the
//! keyboard to the page as to any other, and Enter connects.
//!
//! # Port forwards
//!
//! Under the list stands every port forward that is open, whichever
//! profile it belongs to, each with "End": the user sees every port Mimir
//! listens on for a host (`docs/SPEC.md`, "Port-Weiterleitung"). The
//! editor of a saved profile has the forwards of that profile, a field for
//! the port here and one for the port on the host, and "Forward"; the
//! forward always leads to `localhost` of the host. The page asks for
//! nothing itself: [`SshPageEvent::ForwardRequested`] and
//! [`SshPageEvent::EndForwardRequested`] go to the owner, who hands the
//! list back ([`SshPage::set_forwards`]) and says whether it was opened
//! ([`SshPage::forward_answered`]).
//!
//! # Questions
//!
//! Deleting a profile or a key, forgetting a kept secret, discarding
//! changes, overriding the forwarding of the user's SSH settings and
//! recording prompts and answers ask in place, where the action was. A
//! question in the form wraps and is never cut. The keyboard goes to the answer that
//! changes nothing. A question lives as long as the keyboard is on one of
//! its answers: Escape, an answer or moving on takes it back.
//!
//! # Secrets
//!
//! A password or passphrase is in its field while the editor is open, and
//! in the [`SaveRequest`] that Save sends. The fields are emptied when the
//! editor closes, and nothing here prints one.
//!
//! Like the other pages this one sets no background behind its main part
//! and its notes: a cleared window is black already, and with software
//! rendering every painted area costs time on each key press. For the same
//! reason the line between the two is an element one pixel wide and not a
//! border of the rail, which would be painted as large as the rail.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use gpui::{
    actions, div, point, prelude::*, px, rgb, transparent_black, AnyElement, App, ClipboardItem,
    Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, MouseButton,
    MouseDownEvent, ScrollHandle, Stateful, Subscription, Window,
};
use mimir_proto::ssh::{
    HookMode, HostAgents, OtherKeysAnswer, SshAuth, SshField, SshFieldProblem, SshKey, SshKeyInfo,
    SshKeyKind, SshKeyStanding, SshLogin, SshProblem, SshProfile, SshPurpose, SshShell, SSH_PORT,
};
use mimir_proto::{
    ForwardProblem, PortForward, RecordLevel, SecretSlot, SecretText, FORWARD_BIND,
    FORWARD_DEFAULT_HOST, FORWARD_LOWEST_LOCAL_PORT,
};
use rust_i18n::t;

use crate::closing::{self, CloseMessage};
use crate::page::{self, Tone};
use crate::page_layout::{self, LaidOut, PageLayout};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    m, AgentState, GAP, INDENT, LINE, MONO_FONT, PAD, PAD_SMALL, PROSE_FONT, PROSE_LINE,
    PROSE_SIZE, RADIUS, ROW_HEIGHT, SURFACE_RAISED, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_MUTED,
    TEXT_SIZE, TEXT_SMALL,
};
use crate::vault_content::HoldsVaultContent;

mod hops;
mod problems;
mod rights;

use hops::{HopAct, HopDraft};
pub use problems::{forward_problem_text, problem_text};
use rights::OfferAct;
pub use rights::Offered;

actions!(
    ssh_page,
    [
        /// Takes back an open question, else leaves the editor or the page.
        Close,
        /// Gives the keyboard to the next field, choice, switch or action.
        FocusNext,
        /// Gives the keyboard to the one before.
        FocusPrevious,
        /// Does what a click on the thing with the keyboard does.
        Press,
        /// Goes to the option or the row before.
        Previous,
        /// Goes to the option or the row after.
        Next,
    ]
);

const KEY_CONTEXT: &str = "SshPage";
/// A button, a switch, a row: Enter and Space press it.
const CONTROL_CONTEXT: &str = "SshControl";
/// A choice is a control that the left and right arrows move in as well.
const CHOICE_CONTEXT: &str = "SshControl SshChoice";
const CHOICE_ONLY_CONTEXT: &str = "SshChoice";

/// How thick the outline of the stop with the keyboard is. Every stop keeps
/// room for it, so that nothing moves when the keyboard comes.
const OUTLINE: f32 = 1.;
/// Above and below one line of text, so that it is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
/// One cell of the terminal's type: half a step of indentation.
const CELL: f32 = INDENT / 2.;
/// The most steps of [`INDENT`] the column of the names takes: 22
/// characters and the gutter. A longer name takes another line.
const NAME_STEPS: usize = 12;
/// The same for the addresses: 34 characters and the gutter.
const ADDRESS_STEPS: usize = 18;
/// And for the columns that hold a few words of Mimir's own.
const WORDS_STEPS: usize = 16;
/// The first column of the editor, with the names of the fields: 20 cells.
const LABEL_COLUMN: f32 = INDENT * 10.;
/// How wide a field gets at most: 48 cells. Fields do not stretch across a
/// wide window.
const FIELD_WIDTH: f32 = INDENT * 24.;
/// The width a field asks for beside its button: 24 cells. Where the row
/// has less room for both, the button goes to the next line and the field
/// takes the row; it is never squeezed away.
const FIELD_MIN: f32 = INDENT * 12.;
/// How far the group of the logins of OpenSSH stands in from the ways of
/// the login it belongs to.
const GROUP_INDENT: f32 = INDENT;
/// The field of a port: five digits and room for the cursor.
const PORT_WIDTH: f32 = INDENT * 5.;
/// How wide a sentence of help gets at most: about 75 characters.
const PROSE_WIDTH: f32 = INDENT * 32.;
/// The mark of an option of a choice, a square frame.
const MARK_SIZE: f32 = 11.;
/// The track of a switch and the knob in it.
const SWITCH_WIDTH: f32 = 26.;
const SWITCH_HEIGHT: f32 = 12.;
const KNOB_WIDTH: f32 = 10.;
/// The bar beside a field that has a problem.
const PROBLEM_BAR: f32 = 2.;
/// The most digits a port has.
const PORT_DIGITS: usize = 5;

/// Registers the key bindings of the page and of its fields. They only
/// apply while the page has the keyboard.
pub fn init(cx: &mut App) {
    text_field::init(cx);
    cx.bind_keys([
        // In a field Escape and Enter are the field's own; the page takes
        // them from there (see `SshPage::field_cancelled`).
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        // Not bound for the page as a whole: a field types its spaces.
        KeyBinding::new("enter", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("space", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("up", Previous, Some(CONTROL_CONTEXT)),
        KeyBinding::new("down", Next, Some(CONTROL_CONTEXT)),
        KeyBinding::new("left", Previous, Some(CHOICE_ONLY_CONTEXT)),
        KeyBinding::new("right", Next, Some(CHOICE_ONLY_CONTEXT)),
    ]);
    cx.bind_keys(page_layout::keys(KEY_CONTEXT));
}

/// What the page asks of its owner.
// A whole profile is larger than an id, which clippy would have boxed. An
// event is made once per click and handed on once; a box would only stand
// between the owner and the profile.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshPageEvent {
    /// The user wants to leave the page.
    Closed,
    /// Open a pane with a connection to this profile.
    ConnectRequested { id: String },
    /// Save this profile. The editor stays open until the owner answers
    /// with [`SshPage::save_done`] or [`SshPage::save_refused`].
    SaveRequested(SaveRequest),
    /// Delete this profile. The user was asked and said yes.
    DeleteRequested { id: String },
    /// Forget the kept secret of a profile or of one of its jump hosts. The
    /// user was asked and said yes.
    ForgetSecretRequested { id: String, slot: SecretSlot },
    /// The user wants to choose a key: the page asks for the list of keys
    /// and gets it through [`SshPage::set_keys`].
    KeysRequested,
    /// The user wants the profiles of the old Mimir taken over. The owner
    /// does that, tells the user what came of it and hands over the new
    /// list.
    ImportRequested,
    /// The user wants to see the known hosts: the page "Known hosts", in
    /// the place of this one.
    KnownHostsRequested,
    /// The user wants Mimir's hooks set up on the host of this saved
    /// profile. The owner shows on the page "Hooks" exactly what would be
    /// written where; nothing is written before the user says yes there.
    HooksSetUpRequested { id: String },
    /// Open this port forward over the connection that stands. The owner
    /// answers with [`SshPage::forward_answered`].
    ForwardRequested(PortForward),
    /// End the forward of this profile on this port here.
    EndForwardRequested { profile: String, local_port: u16 },
    /// Make a key in the vault with this name (`docs/SPEC.md`,
    /// "SSH-Schlüssel"). The owner hands the new list back with
    /// [`SshPage::set_ssh_keys`].
    MakeVaultKeyRequested { name: String },
    /// Make a key on the hardware key with this name: `ssh-keygen` runs in
    /// a new pane, where it asks for touch and PIN.
    MakeHardwareKeyRequested { name: String },
    /// Delete this key. The user was asked and said yes; the page said
    /// that its line stays in `authorized_keys` on the hosts.
    DeleteKeyRequested { id: String },
    /// Write the command that puts this key on a host into the line of the
    /// pane the user worked in last, without Enter.
    KeyIntoPaneRequested { id: String },
    /// Test the login of this saved profile (`docs/SPEC.md`, "Verbindung
    /// testen"): the owner opens a pane in which only the login runs, and
    /// says what came of it.
    TestRequested { id: String },
}

/// The way of the login of a profile as the field "Anmeldung" offers it
/// (`docs/SPEC.md`, "SSH-Schlüssel", "Profil"). "OpenSSH as configured"
/// and "Stored password or passphrase" are one way for the core
/// (`SshLogin::Configured`); they differ in whether a secret is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoginWay {
    Configured,
    Stored,
    HardwareKey,
    VaultKey,
}

impl LoginWay {
    /// The way a saved profile has, with whether the vault keeps a secret
    /// of its own login.
    pub fn of(login: &SshLogin, kept: bool) -> Self {
        match login {
            SshLogin::HardwareKey { .. } => Self::HardwareKey,
            SshLogin::VaultKey { .. } => Self::VaultKey,
            SshLogin::Configured if kept => Self::Stored,
            SshLogin::Configured => Self::Configured,
        }
    }

    /// The kind of key the way takes, if it takes one.
    fn takes(self, kind: SshKeyKind) -> bool {
        match self {
            Self::HardwareKey => matches!(kind, SshKeyKind::HardwareKey { .. }),
            Self::VaultKey => kind == SshKeyKind::VaultKey,
            Self::Configured | Self::Stored => false,
        }
    }

    fn with_key(self) -> bool {
        matches!(self, Self::HardwareKey | Self::VaultKey)
    }
}

/// The words for a way of the login.
pub fn way_text(way: LoginWay) -> String {
    match way {
        LoginWay::Configured => t!("ssh_keys.way_configured"),
        LoginWay::Stored => t!("ssh_keys.way_stored"),
        LoginWay::HardwareKey => t!("ssh_keys.way_hardware_key"),
        LoginWay::VaultKey => t!("ssh_keys.way_vault_key"),
    }
    .into_owned()
}

/// The words for the kind of a key.
pub fn key_kind_text(kind: SshKeyKind) -> String {
    match kind {
        SshKeyKind::HardwareKey {
            verify_required: true,
        } => t!("ssh_keys.kind_hardware_pin").into_owned(),
        SshKeyKind::HardwareKey {
            verify_required: false,
        } => t!("ssh_keys.kind_hardware").into_owned(),
        SshKeyKind::VaultKey => t!("ssh_keys.kind_vault").into_owned(),
    }
}

/// What is said of a key whose entry is not simply the vault's key as it
/// was sealed: in the place of its command and its public key where the
/// core could not hold it against the vault, beside them where it shows
/// what the seal kept ([`SshKeyStanding::ShownAsSealed`]); `None` for a
/// checked one (`docs/SPEC.md`, "Der Eintrag wird am Tresor geprüft").
pub fn key_standing_text(standing: SshKeyStanding) -> Option<String> {
    match standing {
        SshKeyStanding::Checked => None,
        SshKeyStanding::NotCheckable => Some(t!("ssh_keys.not_checkable").into_owned()),
        SshKeyStanding::NotTheVaultKey => Some(t!("ssh_keys.not_the_vault_key").into_owned()),
        SshKeyStanding::ShownAsSealed => Some(t!("ssh_keys.sealed_text_shown").into_owned()),
        SshKeyStanding::HandleNotRead => Some(t!("ssh_keys.handle_not_read").into_owned()),
    }
}

/// A profile to save, and the secrets the user typed for it.
#[derive(Clone, PartialEq, Eq)]
pub struct SaveRequest {
    /// An empty id means a new profile.
    pub profile: SshProfile,
    /// The password or passphrase that was typed. `None` where nothing was
    /// typed: then what is kept stays as it is. It travels in the form
    /// that is wiped from memory when it is dropped.
    pub secret: Option<SecretText>,
    /// The same for the jump hosts: each with the place of its hop, and
    /// only those for which something was typed.
    pub jump_secrets: Vec<(SecretSlot, SecretText)>,
}

/// The secrets are never printed, only whether there is one.
impl fmt::Debug for SaveRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SaveRequest")
            .field("profile", &self.profile)
            .field("secret", &Hidden(self.secret.is_some()))
            .field("jump_secrets", &Hidden(!self.jump_secrets.is_empty()))
            .finish()
    }
}

/// Stands where a secret would be printed.
struct Hidden(bool);

impl fmt::Debug for Hidden {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(if self.0 { "Some(\u{2026})" } else { "None" })
    }
}

/// Says that a secret is kept for a profile: for its own login, or for one
/// of its jump hosts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptSecret {
    pub id: String,
    pub slot: SecretSlot,
}

/// Which of its two views the page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshView {
    List,
    Editor,
}

/// One row of the list, as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRow {
    pub id: String,
    /// The name of the profile, or where it goes if it has none.
    pub label: String,
    pub address: String,
    /// The jump hosts, in words.
    pub via: Option<String>,
    /// How the profile logs in, in words.
    pub login: String,
    /// What becomes of the programs in a pane when the connection ends, in
    /// words.
    pub session: String,
    /// Whether the profile asks for its sessions to be kept in tmux on the
    /// host. Where it does not, the row says what that means in brighter
    /// words.
    pub keeps_session: bool,
    pub connecting: bool,
    /// Whether the row asks if the profile is really to be deleted.
    pub asks_delete: bool,
    /// What the profile is for; `None` where nothing was chosen. A server
    /// says so in its row.
    pub purpose: Option<SshPurpose>,
}

/// `user@host:port` as a row shows it. Without a user there is no `@`. An
/// IPv6 address stands in brackets, so that the port can be told from it.
pub fn address(user: &str, host: &str, port: u16) -> String {
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    if user.is_empty() {
        format!("{host}:{port}")
    } else {
        format!("{user}@{host}:{port}")
    }
}

/// The port a field holds: digits only, from 1 to 65535.
pub fn parse_port(text: &str) -> Result<u16, SshProblem> {
    if text.is_empty() {
        return Err(SshProblem::Missing);
    }
    if !text.chars().all(|character| character.is_ascii_digit()) {
        return Err(SshProblem::Invalid);
    }
    match text.parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => Err(SshProblem::Invalid),
    }
}

/// A text field of the editor. The order is the order on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Input {
    Name,
    Host,
    Port,
    User,
    KeyPath,
    Passphrase,
    Password,
    JumpHost,
    JumpPort,
    JumpUser,
    JumpKeyPath,
    JumpPassphrase,
    JumpPassword,
    ShellSettings,
    /// The port here of a new forward.
    ForwardLocal,
    /// The port on the host of a new forward.
    ForwardRemote,
    /// The name of a new SSH key of Mimir's, in the list.
    KeyName,
}

impl Input {
    /// Every field, in the order of the page. A field's place here is its
    /// place in `SshPage::fields`.
    const ALL: [Input; 17] = [
        Input::Name,
        Input::Host,
        Input::Port,
        Input::User,
        Input::KeyPath,
        Input::Passphrase,
        Input::Password,
        Input::JumpHost,
        Input::JumpPort,
        Input::JumpUser,
        Input::JumpKeyPath,
        Input::JumpPassphrase,
        Input::JumpPassword,
        Input::ShellSettings,
        Input::ForwardLocal,
        Input::ForwardRemote,
        Input::KeyName,
    ];

    /// The name of the field for tests.
    fn selector(self) -> &'static str {
        match self {
            Input::Name => "name",
            Input::Host => "host",
            Input::Port => "port",
            Input::User => "user",
            Input::KeyPath => "key-path",
            Input::Passphrase => "passphrase",
            Input::Password => "password",
            Input::JumpHost => "jump-host",
            Input::JumpPort => "jump-port",
            Input::JumpUser => "jump-user",
            Input::JumpKeyPath => "jump-key-path",
            Input::JumpPassphrase => "jump-passphrase",
            Input::JumpPassword => "jump-password",
            Input::ShellSettings => "shell-settings",
            Input::ForwardLocal => "forward-local",
            Input::ForwardRemote => "forward-remote",
            Input::KeyName => "key-name",
        }
    }

    /// Whether the field holds a password or a passphrase.
    fn secret(self) -> bool {
        matches!(
            self,
            Input::Passphrase | Input::Password | Input::JumpPassphrase | Input::JumpPassword
        )
    }

    fn port(self) -> bool {
        matches!(
            self,
            Input::Port | Input::JumpPort | Input::ForwardLocal | Input::ForwardRemote
        )
    }

    /// The field of a profile that this one fills. A secret is no part of
    /// a profile.
    fn field(self) -> Option<SshField> {
        match self {
            Input::Name => Some(SshField::Name),
            Input::Host => Some(SshField::Host),
            Input::Port => Some(SshField::Port),
            Input::User => Some(SshField::User),
            Input::KeyPath => Some(SshField::KeyPath),
            Input::JumpHost => Some(SshField::JumpHost),
            Input::JumpPort => Some(SshField::JumpPort),
            Input::JumpUser => Some(SshField::JumpUser),
            Input::JumpKeyPath => Some(SshField::JumpKeyPath),
            Input::ShellSettings => Some(SshField::ShellSettings),
            // A secret is no part of a profile, and neither is a forward.
            Input::Passphrase
            | Input::Password
            | Input::JumpPassphrase
            | Input::JumpPassword
            | Input::ForwardLocal
            | Input::ForwardRemote
            | Input::KeyName => None,
        }
    }

    /// The field that fills a field of a profile; none for what the
    /// profile is for, which is a choice.
    fn of(field: SshField) -> Option<Input> {
        Some(match field {
            SshField::Name => Input::Name,
            SshField::Host => Input::Host,
            SshField::Port => Input::Port,
            SshField::User => Input::User,
            SshField::KeyPath => Input::KeyPath,
            SshField::JumpHost => Input::JumpHost,
            SshField::JumpPort => Input::JumpPort,
            SshField::JumpUser => Input::JumpUser,
            SshField::JumpKeyPath => Input::JumpKeyPath,
            SshField::ShellSettings => Input::ShellSettings,
            // A choice and a list, no fields: they show their problems
            // themselves.
            SshField::Purpose | SshField::LoginKey => return None,
            // The fields of the jump host that is open.
            SshField::Hop { part, .. } => return Input::of(SshField::of_hop(1, part)),
        })
    }

    /// The field with the path of the key, of the target or the jump host.
    fn key_path(jump: bool) -> Input {
        if jump {
            Input::JumpKeyPath
        } else {
            Input::KeyPath
        }
    }

    /// The field for the secret of a login, if that login has one.
    fn secret_of(jump: bool, auth: SshAuth) -> Option<Input> {
        match (auth, jump) {
            (SshAuth::Agent, _) => None,
            (SshAuth::Key, false) => Some(Input::Passphrase),
            (SshAuth::Key, true) => Some(Input::JumpPassphrase),
            (SshAuth::Password, false) => Some(Input::Password),
            (SshAuth::Password, true) => Some(Input::JumpPassword),
        }
    }
}

/// A switch of the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Switch {
    Jump,
    Tmux,
    AgentHost,
    ClipboardWrite,
    /// Report the hooks of Claude Code on this host to Mimir.
    Hooks,
    /// The hooks of this host also check ("Hooks prüfen (PreToolUse)").
    HooksCheck,
    /// The agents on this host work on their own ("Wenn Mimir fehlt"):
    /// off is personal agents, the default.
    Autonomous,
    /// The hook decides nothing but its bar list ("Was der prüfende Hook auf
    /// einem Host tut").
    OnlyBar,
    /// The set of approvals that comes with Mimir is on in the panes of this
    /// host ("Freigabe-Sets").
    ReviewSet,
    /// Record what the agents on this host do ("Aufzeichnung der Agenten"):
    /// on by default, at the level of what was done.
    Record,
    /// Record their prompts and answers as well; only with `Record`.
    RecordPrompts,
    /// "Weiterleitung aus meinen SSH-Einstellungen übergehen": only for a
    /// key in the vault, and set only after a warning.
    IgnoreForward,
    /// Keep the secrets of this profile in the system's keyring instead of
    /// the vault (`secret_source`).
    Keyring,
}

/// What the keyring is called in a profile, as the core names it.
const KEYRING: &str = "keyring";

impl Switch {
    fn selector(self) -> &'static str {
        match self {
            Switch::IgnoreForward => "ssh-switch-ignore-forward",
            Switch::Jump => "ssh-switch-jump",
            Switch::Tmux => "ssh-switch-tmux",
            Switch::AgentHost => "ssh-switch-agents",
            Switch::ClipboardWrite => "ssh-switch-clipboard",
            Switch::Hooks => "ssh-switch-hooks",
            Switch::HooksCheck => "ssh-switch-hooks-check",
            Switch::Autonomous => "ssh-switch-autonomous",
            Switch::OnlyBar => "ssh-switch-only-bar",
            Switch::ReviewSet => "ssh-switch-review-set",
            Switch::Record => "ssh-switch-record",
            Switch::RecordPrompts => "ssh-switch-record-prompts",
            Switch::Keyring => "ssh-switch-keyring",
        }
    }

    fn label(self) -> String {
        match self {
            Switch::Jump => t!("ssh.jump").into_owned(),
            Switch::Tmux => t!("ssh.tmux").into_owned(),
            Switch::AgentHost => t!("ssh.agent_host").into_owned(),
            Switch::ClipboardWrite => t!("ssh.clipboard_write").into_owned(),
            Switch::Hooks => t!("ssh.hooks").into_owned(),
            Switch::HooksCheck => t!("ssh.hooks_check").into_owned(),
            Switch::Autonomous => t!("ssh.autonomous").into_owned(),
            Switch::OnlyBar => t!("ssh.hooks_only_bar").into_owned(),
            Switch::ReviewSet => t!("ssh.review_set").into_owned(),
            Switch::Record => t!("ssh.record").into_owned(),
            Switch::RecordPrompts => t!("ssh.record_prompts").into_owned(),
            Switch::IgnoreForward => t!("ssh_keys.ignore_forward").into_owned(),
            Switch::Keyring => t!("ssh.keyring").into_owned(),
        }
    }
}

/// A choice of the editor: one of several. Never none, but for what a
/// profile is for, which a new profile leaves to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Choice {
    /// What the profile is for.
    Purpose,
    /// The way of the login of the target ("Anmeldung").
    Way,
    /// How to log in, on the target or on the jump host.
    Auth {
        jump: bool,
    },
    Shell,
    /// What a login with a chosen key does where the user's own SSH
    /// settings would offer other keys too.
    OtherKeys,
}

/// One option of a choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    Purpose(SshPurpose),
    Way(LoginWay),
    Auth { jump: bool, auth: SshAuth },
    Shell(SshShell),
    OtherKeys(Option<OtherKeysAnswer>),
}

/// An option as it is shown: what it picks, its name for tests, its text.
struct Shown {
    pick: Pick,
    selector: &'static str,
    label: String,
}

/// The options of a choice, in the order of the page.
fn options(choice: Choice) -> Vec<Shown> {
    match choice {
        // The usual case first.
        Choice::Purpose => vec![
            Shown {
                pick: Pick::Purpose(SshPurpose::AgentHost),
                selector: "ssh-purpose-agent-host",
                label: t!("ssh.purpose_agent_host").into_owned(),
            },
            Shown {
                pick: Pick::Purpose(SshPurpose::Server),
                selector: "ssh-purpose-server",
                label: t!("ssh.purpose_server").into_owned(),
            },
        ],
        // The way as it was, first; the keys of Mimir's last. Which of the
        // two keys is recommended is said in the notes and at the option
        // by the page (`SshPage::way_label`).
        Choice::Way => [
            (LoginWay::Configured, "ssh-way-configured"),
            (LoginWay::Stored, "ssh-way-stored"),
            (LoginWay::HardwareKey, "ssh-way-hardware-key"),
            (LoginWay::VaultKey, "ssh-way-vault-key"),
        ]
        .into_iter()
        .map(|(way, selector)| Shown {
            pick: Pick::Way(way),
            selector,
            label: way_text(way),
        })
        .collect(),
        Choice::Auth { jump } => {
            let selectors = if jump {
                [
                    "ssh-jump-auth-agent",
                    "ssh-jump-auth-key",
                    "ssh-jump-auth-password",
                ]
            } else {
                ["ssh-auth-agent", "ssh-auth-key", "ssh-auth-password"]
            };
            let option = |place: usize, auth: SshAuth, label: String| Shown {
                pick: Pick::Auth { jump, auth },
                selector: selectors[place],
                label,
            };
            vec![
                option(0, SshAuth::Agent, t!("ssh.auth_agent").into_owned()),
                option(1, SshAuth::Key, t!("ssh.auth_key").into_owned()),
                option(2, SshAuth::Password, t!("ssh.auth_password").into_owned()),
            ]
        }
        // Asking first: nothing is kept until the user says so.
        Choice::OtherKeys => [
            (None, "ssh-other-keys-ask", t!("other_keys.kept_ask")),
            (
                Some(OtherKeysAnswer::OnlyChosen),
                "ssh-other-keys-only",
                t!("other_keys.kept_only"),
            ),
            (
                Some(OtherKeysAnswer::AsConfigured),
                "ssh-other-keys-as-configured",
                t!("other_keys.kept_as_configured"),
            ),
        ]
        .into_iter()
        .map(|(answer, selector, label)| Shown {
            pick: Pick::OtherKeys(answer),
            selector,
            label: label.into_owned(),
        })
        .collect(),
        Choice::Shell => vec![
            Shown {
                pick: Pick::Shell(SshShell::Host),
                selector: "ssh-shell-host",
                label: t!("ssh.shell_host").into_owned(),
            },
            Shown {
                pick: Pick::Shell(SshShell::Clean),
                selector: "ssh-shell-clean",
                label: t!("ssh.shell_clean").into_owned(),
            },
            Shown {
                pick: Pick::Shell(SshShell::Own),
                selector: "ssh-shell-own",
                label: t!("ssh.shell_own").into_owned(),
            },
        ],
    }
}

/// Where the keyboard can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    /// The way back to the panes.
    Back,
    /// A row of the list, by its place. Enter connects.
    Row(usize),
    Edit(usize),
    Delete(usize),
    New,
    /// The action that takes over the profiles of the old Mimir.
    Import,
    /// The way to the page "Known hosts".
    KnownHosts,
    Input(Input),
    Choice(Choice),
    /// The action that asks for the keys on this machine.
    Choose {
        jump: bool,
    },
    /// One of the keys that were found.
    Key {
        jump: bool,
        index: usize,
    },
    /// The action that forgets a kept secret.
    Forget {
        jump: bool,
    },
    Switch(Switch),
    /// A jump host in the list of several, and the actions that move and
    /// remove it: by the place of its secret, which it keeps when it moves.
    Hop(u8),
    HopUp(u8),
    HopDown(u8),
    HopRemove(u8),
    /// The actions for a further jump host and for the values of a saved
    /// profile, and one of those profiles by its place.
    AddHop,
    HopProfiles,
    HopProfile(usize),
    /// The action that sets up Mimir's hooks on the host of the profile.
    SetUpHooks,
    /// One of the bar lists the checking hook can have, by its place.
    Bar(usize),
    /// The switch of one of the user's own sets of approvals, by its place.
    OwnSet(usize),
    /// The actions that test the login of the saved profile and that copy
    /// it into a new one.
    Test,
    Duplicate,
    /// The action that opens a port forward for the profile.
    AddForward,
    /// The action that ends a forward, by its place in the list of all.
    EndForward(usize),
    /// One of the keys of Mimir's a way with a key can take, by its place
    /// among those of the way's kind.
    LoginKey(usize),
    /// The two actions that make a key of Mimir's.
    MakeVaultKey,
    MakeHardwareKey,
    /// The actions of a key of Mimir's in the list, by its place there.
    KeyIntoPane(usize),
    KeyCommand(usize),
    KeyPublic(usize),
    KeyDelete(usize),
    Save,
    Cancel,
    /// The answer to the open question that does what was asked for.
    Yes,
    /// The answer that changes nothing.
    No,
}

/// What the page asks before it does something that cannot be taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Question {
    /// Delete the profile with this id?
    Delete(String),
    /// Forget the kept secret of the profile with this id?
    Forget { id: String, jump: bool },
    /// Leave the editor with changes that were not saved?
    Discard,
    /// Delete the key of Mimir's with this id? Its line stays on the hosts.
    DeleteKey(String),
    /// Go ahead with a key in the vault although the user's own SSH
    /// settings forward the agent? The warning is the question.
    IgnoreForward,
    /// Record prompts and answers on this host as well? The warning is the
    /// question; off goes without one.
    RecordPrompts,
}

/// An open question, and where the keyboard was when it was asked.
struct Asked {
    question: Question,
    from: Option<Stop>,
}

/// What a button, a switch or an option does. A click comes from a listener
/// as old as the last frame, and the list may have changed since: profiles
/// and questions are named here, never counted.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    Close,
    Connect(String),
    Edit(String),
    AskDelete(String),
    New,
    Import,
    KnownHosts,
    Pick(Pick),
    Toggle(Switch),
    /// Something with one of the jump hosts.
    Hop(HopAct),
    Choose {
        jump: bool,
    },
    TakeKey {
        jump: bool,
        path: String,
    },
    AskForget {
        jump: bool,
    },
    /// Set up the hooks on the host of the saved profile with this id.
    SetUpHooks(String),
    /// Test the login of the saved profile with this id.
    Test(String),
    /// Open the editor for a new profile that is a copy of the saved one
    /// in the editor.
    Duplicate,
    /// Open a forward for the profile of the editor, from its two fields.
    AddForward,
    /// End this forward.
    EndForward {
        profile: String,
        local_port: u16,
    },
    /// The way with a key takes the key of Mimir's with this id.
    TakeLoginKey(String),
    /// The profile names one of the user's own entries, or no longer.
    Offer(OfferAct),
    /// Make a key of Mimir's with the name in its field.
    MakeKey {
        hardware: bool,
    },
    /// The command that puts the key with this id on a host, into the
    /// pane, or onto the clipboard; or its public key onto the clipboard.
    KeyIntoPane(String),
    CopyKeyCommand(String),
    CopyPublicKey(String),
    AskDeleteKey(String),
    Save,
    Cancel,
    Answer {
        question: Question,
        yes: bool,
    },
}

impl Act {
    /// Whether the owner decides where the keyboard goes after this.
    fn hands_over(&self) -> bool {
        matches!(
            self,
            Act::Close | Act::Connect(_) | Act::SetUpHooks(_) | Act::Test(_)
        )
    }
}

struct Button {
    /// Where the keyboard stops for it. `None` for a button that only the
    /// pointer uses, because a key does the same elsewhere.
    stop: Option<Stop>,
    act: Act,
    /// Its name for tests.
    selector: String,
    label: String,
    /// How much it stands out: the next step where it stands is filled.
    tone: Tone,
}

/// What a view of the page is made of besides the blocks of its main part.
struct Parts {
    /// The band at the top. It does not scroll.
    band: Div,
    /// What is to be said about the page as a whole, right under the band.
    notice: Option<Div>,
    /// The notes: beside the main part, or the last of it.
    notes: Vec<Div>,
}

/// How wide the columns of the list are. A column is as wide as the widest
/// text in it, the way a terminal sets a table: one row reads like the
/// next, and a list of short names is not spread across the window.
#[derive(Debug, Clone, Copy)]
struct Columns {
    name: f32,
    address: f32,
    login: f32,
    session: f32,
    /// The room every row keeps for its actions.
    actions: f32,
}

impl Columns {
    /// The columns for these rows under these names.
    fn of(rows: &[ProfileRow], heads: &[String; 4]) -> Self {
        let [name, address, login, session] = heads;
        Self {
            name: column_width(
                rows.iter()
                    .map(|row| cells(&row.label).max(server_cells(row)))
                    .chain([cells(name)]),
                NAME_STEPS,
            ),
            address: column_width(
                rows.iter()
                    .flat_map(|row| [cells(&row.address), row.via.as_deref().map_or(0, cells)])
                    .chain([cells(address)]),
                ADDRESS_STEPS,
            ),
            login: column_width(
                rows.iter()
                    .map(|row| cells(&row.login))
                    .chain([cells(login)]),
                WORDS_STEPS,
            ),
            session: column_width(
                rows.iter()
                    .map(|row| cells(&row.session))
                    .chain([cells(session)]),
                WORDS_STEPS,
            ),
            actions: actions_width(),
        }
    }
}

/// How many cells of the terminal's type a text takes.
fn cells(text: &str) -> usize {
    text.chars().count()
}

/// How many cells the tag of a server, or of a profile without a kind,
/// takes in its row, under the name: its words and the room inside its
/// hairline. None for an agent host.
fn server_cells(row: &ProfileRow) -> usize {
    match row.purpose {
        Some(SshPurpose::Server) => cells(&t!("tag.server")) + 2,
        None => cells(&t!("tag.no_kind")) + 2,
        Some(SshPurpose::AgentHost) => 0,
    }
}

/// The width of a column whose texts take so many cells: the widest of
/// them and a gutter of two cells, in steps of [`INDENT`], and `most` steps
/// at the most.
fn column_width(texts: impl Iterator<Item = usize>, most: usize) -> f32 {
    let widest = texts.max().unwrap_or(0);
    // Two cells make a step, and the gutter is one step more.
    let steps = (widest.div_ceil(2) + 1).min(most);
    INDENT * steps as f32
}

/// How wide an action with these words is: the words, the room beside them
/// and the frame, as [`page::button_look`] sets them.
fn action_width(label: &str) -> f32 {
    cells(label) as f32 * CELL + 2. * (PAD + OUTLINE)
}

/// The room a row keeps for its actions: enough for the widest of what can
/// stand there, in steps of [`INDENT`]. So a row is the same row while it
/// connects and while it asks, and nothing below it moves.
fn actions_width() -> f32 {
    let edit = action_width(&t!("ssh.edit"));
    let delete = action_width(&t!("ssh.delete"));
    let rest = edit + delete + 2. * PAD_SMALL;
    let actions = action_width(&t!("ssh.connect")) + rest;
    // The mark of the state and the gap behind it stand before the word.
    let connecting = action_width(&t!("ssh.connecting")) + CELL + PAD_SMALL + rest;
    let question = cells(&t!("ssh.delete_question")) as f32 * CELL
        + delete
        + action_width(&t!("ssh.keep"))
        + 3. * PAD_SMALL;
    let widest = actions.max(connecting).max(question);
    INDENT * (widest / INDENT).ceil()
}

/// The parts of a profile that are no text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Draft {
    /// Empty for a new profile.
    id: String,
    auth: SshAuth,
    /// The connection goes through jump hosts.
    jump: bool,
    /// The jump hosts in the order of the way, never none, and which of
    /// them is open: what the fields hold is newer than its place here.
    hops: Vec<HopDraft>,
    hop: usize,
    /// How the login at the open jump host goes.
    jump_auth: SshAuth,
    tmux: bool,
    agent_host: bool,
    /// Not shown, as nothing in Mimir uses it yet; kept as the profile had
    /// it.
    layout_on_host: bool,
    clipboard_write: bool,
    shell: SshShell,
    /// Not shown; kept as the profile had it.
    secret_source: Option<String>,
    /// The switch for the hooks of the host and the "not for this host" of
    /// the offer; kept as the profile had them.
    hooks: bool,
    hooks_declined: bool,
    /// The hooks of the host also check; only with `hooks`.
    hooks_check: bool,
    /// What the profile is for; `None` until the user chooses.
    purpose: Option<SshPurpose>,
    /// How much of what the agents on the host do is recorded.
    hooks_record: mimir_proto::RecordLevel,
    /// What the agents on the host are, for the checking hook.
    agents: HostAgents,
    /// The way of the login ("Anmeldung").
    way: LoginWay,
    /// The key of Mimir's of a way with a key, by its id.
    login_key: Option<String>,
    /// "Weiterleitung aus meinen SSH-Einstellungen übergehen", for a key
    /// in the vault.
    ignore_forward_agent: bool,
    /// The answer kept about other keys of the user's settings; `None`:
    /// asked every time.
    other_keys: Option<OtherKeysAnswer>,
    /// The sets of approvals that are on in the panes of the host.
    approval_sets: Vec<String>,
    /// What the checking hook of the host does, and its bar list.
    hooks_mode: HookMode,
    bar_set: Option<String>,
}

impl Draft {
    /// The draft of a saved profile; `kept`: the vault keeps a secret of
    /// its own login, which makes its way "stored". `first_slot` is the
    /// place of the secret of a first jump host, for a profile without one.
    fn of(profile: &SshProfile, kept: bool, first_slot: u8) -> Self {
        let hops = hops::hops_of(profile, first_slot);
        Self {
            way: LoginWay::of(&profile.login, kept),
            login_key: profile.login.key().map(str::to_owned),
            ignore_forward_agent: matches!(
                profile.login,
                SshLogin::VaultKey {
                    ignore_forward_agent: true,
                    ..
                }
            ),
            other_keys: profile.other_keys,
            approval_sets: profile.approval_sets.clone(),
            hooks_mode: profile.hooks_mode,
            bar_set: profile.bar_set.clone(),
            id: profile.id.clone(),
            auth: profile.auth,
            jump: !profile.jumps.is_empty(),
            jump_auth: hops.first().map_or(SshAuth::Agent, |hop| hop.auth),
            hops,
            hop: 0,
            tmux: profile.tmux,
            agent_host: profile.agent_host,
            // Without tmux there is nothing on the host to remember it in.
            layout_on_host: profile.layout_on_host && profile.tmux,
            clipboard_write: profile.clipboard_write,
            shell: profile.shell,
            secret_source: profile.secret_source.clone(),
            hooks: profile.hooks,
            hooks_declined: profile.hooks_declined,
            hooks_check: profile.hooks_check,
            purpose: profile.purpose,
            hooks_record: profile.hooks_record,
            agents: profile.agents,
        }
    }

    /// Whether Mimir looks for agents on the host, as the kind decides it
    /// or, without one, the switch.
    fn looks_for_agents(&self) -> bool {
        match self.purpose {
            Some(SshPurpose::Server) => false,
            Some(SshPurpose::AgentHost) => true,
            None => self.agent_host,
        }
    }

    /// Whether the hooks of the host are reported: never for a server.
    fn reports_hooks(&self) -> bool {
        self.hooks && self.purpose != Some(SshPurpose::Server)
    }

    fn auth_of(&self, jump: bool) -> SshAuth {
        if jump {
            self.jump_auth
        } else {
            self.auth
        }
    }

    /// The way of the login as it is saved. A way with a key that has no
    /// key chosen yet goes with an empty one: the core names what is
    /// missing.
    fn login(&self) -> SshLogin {
        let key = self.login_key.clone().unwrap_or_default();
        match self.way {
            LoginWay::Configured | LoginWay::Stored => SshLogin::Configured,
            LoginWay::HardwareKey => SshLogin::HardwareKey { key },
            LoginWay::VaultKey => SshLogin::VaultKey {
                key,
                ignore_forward_agent: self.ignore_forward_agent,
            },
        }
    }

    /// Whether the target logs in in the way the user sets up here, with
    /// a key file, a password or the agent of the user: not with a key of
    /// Mimir's.
    fn own_way(&self) -> bool {
        !self.way.with_key()
    }

    /// Whether the target logs in with a chosen key: a key of Mimir's or
    /// the key file of the profile.
    fn chosen_key(&self) -> bool {
        self.way.with_key() || self.auth == SshAuth::Key
    }

    /// How the login goes at each jump host the connection goes through.
    fn hop_logins(&self) -> impl Iterator<Item = SshAuth> + '_ {
        let hops = self.hops.iter().enumerate().filter(move |_| self.jump);
        hops.map(move |(index, hop)| {
            if index == self.hop {
                self.jump_auth
            } else {
                hop.auth
            }
        })
    }

    /// Whether any login on the way is one with a chosen key: only then the
    /// question about other keys can come.
    fn asks_about_keys(&self) -> bool {
        self.chosen_key() || self.hop_logins().any(|auth| auth == SshAuth::Key)
    }

    /// Whether the profile keeps a password or a passphrase, or can as it
    /// is chosen: the stored way, a login of the target or of a jump
    /// host that has a field for one. Where it does not, where its secrets
    /// would be kept is no question.
    fn keeps_secret(&self) -> bool {
        let target =
            self.own_way() && (self.way == LoginWay::Stored || self.auth != SshAuth::Agent);
        target || self.hop_logins().any(|auth| auth != SshAuth::Agent)
    }
}

/// The editor while it is open.
struct Editor {
    draft: Draft,
    /// The profile as it was when the editor opened.
    opened: SshProfile,
    /// What Save would have sent when the editor opened. Changes are told
    /// by comparing with it.
    baseline: Result<SshProfile, Vec<SshFieldProblem>>,
    /// The ids of the profiles there were when the editor opened, to find
    /// a new profile in the list once it is saved.
    known: Vec<String>,
    /// What is shown at the fields.
    problems: Vec<SshFieldProblem>,
    /// The core refused the profile, and nothing was edited since.
    refused: bool,
    /// Save was sent and the owner has not answered.
    saving: bool,
    /// The keys on this machine are listed under the key of the target
    /// (`false`) or of the open jump host (`true`).
    choosing: Option<bool>,
    /// The saved profiles are listed whose host the open jump host can take.
    picking_hop: bool,
    /// The new profile is a copy of the saved profile with this name: the
    /// page says so, and that its kept secrets did not come along.
    copy_of: Option<String>,
    /// The user closed what the page says about that.
    copy_read: bool,
    /// The key this editor asked to have made, until it is in the list:
    /// then the profile takes it, as a click on it would.
    asked_key: Option<AskedKey>,
}

/// A key of Mimir's the editor asked for and has not seen yet.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AskedKey {
    name: String,
    hardware: bool,
    /// The ids of the keys there were when it was asked for: the new key
    /// is none of them.
    known: Vec<String>,
}

impl AskedKey {
    /// Whether this key of the list is the one that was asked for.
    fn is(&self, key: &SshKeyInfo) -> bool {
        let kind_fits = match key.kind {
            SshKeyKind::HardwareKey { .. } => self.hardware,
            SshKeyKind::VaultKey => !self.hardware,
        };
        kind_fits && key.name == self.name && !self.known.contains(&key.id)
    }
}

/// The row the keyboard goes to once a profile is saved.
enum Landing {
    Id(String),
    /// The profile whose id is none of these.
    New {
        known: Vec<String>,
    },
}

pub struct SshPage {
    profiles: Vec<SshProfile>,
    /// The port forwards that stand, as the owner listed them last.
    forwards: Vec<PortForward>,
    /// Why the last forward the editor asked for was not opened.
    forward_problem: Option<ForwardProblem>,
    kept: Vec<KeptSecret>,
    /// The ids of the profiles that are connecting.
    connecting: BTreeSet<String>,
    secrets_in_file: bool,
    /// Whether this run reaches the system's keyring, so that a profile
    /// may keep its secrets there.
    keyring: bool,
    /// The keys on this machine, once the owner has told them.
    keys: Option<Vec<SshKey>>,
    /// The SSH keys of Mimir, as the owner listed them last.
    ssh_keys: Vec<SshKeyInfo>,
    /// The user has a hardware key as a way into the vault: the page
    /// recommends the hardware key for a login.
    hardware_key_way: bool,
    /// There is a pane the command of a key can be written into.
    paste_target: bool,
    /// What the page did last with a key, said beside it: the key and the
    /// words.
    key_said: Option<(String, String)>,
    /// What a profile can name of the user's own entries.
    offered: Offered,
    editor: Option<Editor>,
    asked: Option<Asked>,
    landing: Option<Landing>,
    /// One field per [`Input`], in the order of [`Input::ALL`]. The page
    /// owns them for as long as it lives, so that they keep their content
    /// while it is hidden.
    fields: Vec<Entity<TextField>>,
    /// What was typed as the secret of a jump host that is not open now, by
    /// the place of its hop: the fields hold that of the open one. Goes
    /// with what the fields hold ([`Self::clear_secrets`]).
    hop_secrets: Vec<(u8, SecretText)>,
    /// The focus handles of the stops that are no fields.
    handles: HashMap<Stop, FocusHandle>,
    /// The stops of the frame that is shown, in the order of reading.
    order: Vec<Stop>,
    /// In which block of the page a stop is, for scrolling to it.
    place: HashMap<Stop, usize>,
    /// How many stops of `order` have a place already.
    placed: usize,
    /// The stop the keyboard was on last.
    last_stop: Option<Stop>,
    /// The stop the keyboard is to go to with the next frame, set where no
    /// window is at hand.
    wanted: Option<Stop>,
    /// The stop to bring into view with the next frame.
    reveal: Option<Stop>,
    /// Held here and not by the element, so that the page is where the user
    /// left it when its owner shows it again.
    scroll: ScrollHandle,
    /// How the page is laid out at the width it has.
    layout: PageLayout,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SshPageEvent> for SshPage {}

impl LaidOut for SshPage {
    fn page_layout(&mut self) -> &mut PageLayout {
        &mut self.layout
    }
}

impl HoldsVaultContent for SshPage {
    const NAME: &'static str = "ssh";

    /// Passwords and passphrases typed for a profile and not saved yet go,
    /// also on a page that is not shown. They did not come out of the
    /// vault, but they are typed to go into it, and a vault that locks
    /// itself means that nobody may be at the machine. The rest of the
    /// editor stays: nothing of it is secret.
    fn vault_locked(&mut self, cx: &mut Context<Self>) -> bool {
        let typed = self.holds_vault_content(cx);
        self.clear_secrets(cx);
        if typed {
            cx.notify();
        }
        typed
    }

    fn holds_vault_content(&self, cx: &App) -> bool {
        if !self.hop_secrets.is_empty() {
            return true;
        }
        Input::ALL
            .into_iter()
            .any(|input| input.secret() && !self.field(input).read(cx).text().is_empty())
    }
}

impl SshPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut fields = Vec::with_capacity(Input::ALL.len());
        let mut subscriptions = Vec::with_capacity(Input::ALL.len());
        for input in Input::ALL {
            let field = cx.new(|cx| {
                let mut field = TextField::new(cx);
                field.set_masked(input.secret(), cx);
                field
            });
            subscriptions.push(cx.subscribe(
                &field,
                move |this: &mut Self, _, event: &TextFieldEvent, cx| {
                    // Enter and Escape are taken on their way to the field.
                    if *event == TextFieldEvent::Changed {
                        this.field_changed(input, cx);
                    }
                },
            ));
            fields.push(field);
        }
        let scroll = ScrollHandle::new();
        let page = Self {
            profiles: Vec::new(),
            forwards: Vec::new(),
            forward_problem: None,
            kept: Vec::new(),
            connecting: BTreeSet::new(),
            secrets_in_file: false,
            keyring: false,
            keys: None,
            ssh_keys: Vec::new(),
            hardware_key_way: false,
            paste_target: false,
            key_said: None,
            offered: Offered::default(),
            editor: None,
            asked: None,
            landing: None,
            fields,
            hop_secrets: Vec::new(),
            handles: HashMap::new(),
            order: Vec::new(),
            place: HashMap::new(),
            placed: 0,
            last_stop: None,
            wanted: None,
            reveal: None,
            layout: PageLayout::new(&scroll),
            scroll,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        page.set_fixed_placeholders(cx);
        page
    }

    /// The profiles to list, and for which of them a secret is kept.
    pub fn set_profiles(
        &mut self,
        profiles: Vec<SshProfile>,
        kept: Vec<KeptSecret>,
        cx: &mut Context<Self>,
    ) {
        self.profiles = profiles;
        self.kept = kept;
        // A question about a profile that is gone is gone with it.
        let gone = match &self.asked {
            Some(Asked {
                question: Question::Delete(id),
                ..
            }) => self.row_of(id).is_none(),
            _ => false,
        };
        if gone {
            self.asked = None;
        }
        // The list that follows a save is the one chance to find the row
        // of the saved profile: a later list is about something else.
        self.land();
        self.landing = None;
        self.set_secret_placeholders(cx);
        cx.notify();
    }

    /// The port forwards that stand now, of every profile.
    pub fn set_forwards(&mut self, forwards: Vec<PortForward>, cx: &mut Context<Self>) {
        if self.forwards != forwards {
            self.forwards = forwards;
            cx.notify();
        }
    }

    /// The port forwards the page shows.
    pub fn forwards(&self) -> &[PortForward] {
        &self.forwards
    }

    /// The owner's answer to [`SshPageEvent::ForwardRequested`]: opened
    /// (`None`), and the fields are emptied, or why not, which the editor
    /// shows under them.
    pub fn forward_answered(&mut self, problem: Option<ForwardProblem>, cx: &mut Context<Self>) {
        self.forward_problem = problem;
        if problem.is_none() {
            for input in [Input::ForwardLocal, Input::ForwardRemote] {
                self.field(input)
                    .update(cx, |field, cx| field.set_text("", cx));
            }
        }
        cx.notify();
    }

    /// Puts these ports into the two fields of a new forward, as if typed.
    pub fn set_forward_ports(&mut self, local: &str, remote: &str, cx: &mut Context<Self>) {
        for (input, text) in [(Input::ForwardLocal, local), (Input::ForwardRemote, remote)] {
            let text = text.to_owned();
            self.field(input)
                .update(cx, |field, cx| field.set_text(text, cx));
        }
        cx.notify();
    }

    /// Asks for a forward from the two fields of the editor of a saved
    /// profile, to `localhost` of its host. A port that is none, or one
    /// below 1024 here, is said under the fields and not sent.
    fn request_forward(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self
            .editor
            .as_ref()
            .map(|editor| editor.draft.id.clone())
            .filter(|id| !id.is_empty())
        else {
            return;
        };
        let local = parse_port(&self.text(Input::ForwardLocal, cx))
            .ok()
            .filter(|port| *port >= FORWARD_LOWEST_LOCAL_PORT);
        let remote = parse_port(&self.text(Input::ForwardRemote, cx)).ok();
        let (local_port, remote_port) = match (local, remote) {
            (None, _) => {
                self.forward_problem = Some(ForwardProblem::LocalPort);
                cx.notify();
                return;
            }
            (_, None) => {
                self.forward_problem = Some(ForwardProblem::RemotePort);
                cx.notify();
                return;
            }
            (Some(local), Some(remote)) => (local, remote),
        };
        self.forward_problem = None;
        cx.emit(SshPageEvent::ForwardRequested(PortForward {
            profile: id,
            local_port,
            remote_host: FORWARD_DEFAULT_HOST.to_owned(),
            remote_port,
        }));
        cx.notify();
    }

    /// The private keys found on this machine, as the answer to
    /// [`SshPageEvent::KeysRequested`].
    pub fn set_keys(&mut self, keys: Vec<SshKey>, cx: &mut Context<Self>) {
        self.keys = Some(keys);
        cx.notify();
    }

    /// The SSH keys of Mimir, oldest first, as the core listed them. A
    /// question about a key that is gone goes with it.
    pub fn set_ssh_keys(&mut self, keys: Vec<SshKeyInfo>, cx: &mut Context<Self>) {
        let gone = |id: &String| !keys.iter().any(|key| key.id == *id);
        if matches!(&self.asked, Some(Asked { question: Question::DeleteKey(id), .. }) if gone(id))
        {
            self.asked = None;
        }
        if self.key_said.as_ref().is_some_and(|(id, _)| gone(id)) {
            self.key_said = None;
        }
        self.ssh_keys = keys;
        self.take_asked_key();
        cx.notify();
    }

    /// The key this editor asked to have made is in the list now: the
    /// profile takes it, as a click on it would, if its way still takes a
    /// key of that kind. Until it is there the editor keeps waiting for it.
    fn take_asked_key(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Some(asked) = &editor.asked_key else {
            return;
        };
        let Some(key) = self.ssh_keys.iter().find(|key| asked.is(key)) else {
            return;
        };
        if editor.draft.way.takes(key.kind) {
            editor.draft.login_key = Some(key.id.clone());
            editor.refused = false;
            editor
                .problems
                .retain(|problem| problem.field != SshField::LoginKey);
        }
        editor.asked_key = None;
    }

    /// The SSH keys of Mimir the page shows.
    pub fn ssh_keys(&self) -> &[SshKeyInfo] {
        &self.ssh_keys
    }

    /// Whether the user has a hardware key as a way into the vault: then
    /// the page recommends the hardware key for a login.
    pub fn set_hardware_key_recommended(&mut self, recommended: bool, cx: &mut Context<Self>) {
        if self.hardware_key_way != recommended {
            self.hardware_key_way = recommended;
            cx.notify();
        }
    }

    /// Whether there is a pane the command of a key can be written into:
    /// only then does the list offer "Into the pane".
    pub fn set_paste_target(&mut self, there: bool, cx: &mut Context<Self>) {
        if self.paste_target != there {
            self.paste_target = there;
            cx.notify();
        }
    }

    /// The words of a way of the login as the choice shows them: whoever
    /// has a hardware key as a way into the vault has one for logins too,
    /// so that way is the one recommended to them.
    pub fn way_label(&self, way: LoginWay) -> String {
        if way == LoginWay::HardwareKey && self.hardware_key_way {
            t!("ssh_keys.recommended", way = way_text(way)).into_owned()
        } else {
            way_text(way)
        }
    }

    /// The way of the login the editor has chosen; `None` while the list
    /// is shown.
    pub fn login_way(&self) -> Option<LoginWay> {
        self.editor.as_ref().map(|editor| editor.draft.way)
    }

    /// What the page said last about what it did with a key.
    pub fn key_said(&self) -> Option<&str> {
        self.key_said.as_ref().map(|(_, said)| said.as_str())
    }

    /// Puts a name into the field for the name of a new key, as if typed.
    pub fn set_key_name(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.to_owned();
        self.field(Input::KeyName)
            .update(cx, |field, cx| field.set_text(name, cx));
        cx.notify();
    }

    /// The core refused the profile that was sent with
    /// [`SshPageEvent::SaveRequested`]. The problems are shown at their
    /// fields, the editor stays open with what was typed, and the keyboard
    /// goes to the first field with a problem.
    pub fn save_refused(&mut self, problems: Vec<SshFieldProblem>, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.saving = false;
        editor.refused = true;
        editor.problems = problems;
        self.show_hop_with_problem(cx);
        // What the profile is for is the first question of the page.
        self.wanted = if self.purpose_problem().is_some() {
            Some(Stop::Choice(Choice::Purpose))
        } else {
            self.first_problem().map(Stop::Input)
        };
        cx.notify();
    }

    /// The core saved the profile: the page leaves the editor and shows the
    /// list, with the keyboard on the row of that profile.
    pub fn save_done(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.leave_editor(cx) else {
            return;
        };
        self.landing = Some(if editor.draft.id.is_empty() {
            Landing::New {
                known: editor.known,
            }
        } else {
            Landing::Id(editor.draft.id)
        });
        self.land();
    }

    /// A profile is connecting or not. While it is, its row says so and
    /// does not offer to connect again.
    pub fn set_connecting(&mut self, id: &str, connecting: bool, cx: &mut Context<Self>) {
        let changed = if connecting {
            self.connecting.insert(id.to_owned())
        } else {
            self.connecting.remove(id)
        };
        if changed {
            cx.notify();
        }
    }

    /// Whether secrets are kept in the encrypted file because this machine
    /// has no system keyring. The list says so in one of its notes.
    pub fn set_secrets_in_file(&mut self, in_file: bool, cx: &mut Context<Self>) {
        if self.secrets_in_file != in_file {
            self.secrets_in_file = in_file;
            cx.notify();
        }
    }

    /// Whether this run reaches the system's keyring. Only then does the
    /// editor offer it as the place of a profile's secrets; otherwise it
    /// says why not.
    pub fn set_keyring(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.keyring != available {
            self.keyring = available;
            cx.notify();
        }
    }

    /// Whether the editor holds changes that were not saved. The window
    /// asks before it leaves the page.
    pub fn has_unsaved_changes(&self, cx: &App) -> bool {
        let Some(editor) = &self.editor else {
            return false;
        };
        self.build(&editor.draft, cx) != editor.baseline
            || !self.hop_secrets.is_empty()
            || Input::ALL
                .into_iter()
                .any(|input| input.secret() && !self.field(input).read(cx).text().is_empty())
    }

    /// Opens the editor for a new profile.
    pub fn new_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_editor(SshProfile::default(), window, cx);
    }

    /// Opens the editor with a profile of another instance that could not
    /// be copied as it is, as a new profile, with what is wrong with it at
    /// its fields (decision of the owner of 24 December 2026: such a copy is
    /// adjusted by the user, never shortened or dropped without a word).
    /// Saving it is the user's own save. An editor with unsaved changes is
    /// left as it is.
    pub fn adjust_copy(
        &mut self,
        profile: SshProfile,
        problems: Vec<SshFieldProblem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.is_some() && self.has_unsaved_changes(cx) {
            return;
        }
        let copy = SshProfile {
            id: String::new(),
            ..profile
        };
        self.open_editor(copy, window, cx);
        self.save_refused(problems, cx);
    }

    /// Opens the editor for the profile with this id. Does nothing if there
    /// is none.
    pub fn edit_profile(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self.profiles.iter().find(|profile| profile.id == id);
        if let Some(profile) = profile.cloned() {
            self.open_editor(profile, window, cx);
        }
    }

    /// "Duplicate" (`docs/SPEC.md`, "Profil duplizieren"): the editor of a
    /// new profile with every field of the saved profile that is open, and
    /// the name with "(copy)" behind it. Nothing is saved before Save. The
    /// copy has no id, so no secret kept for the profile in the vault is
    /// its; a key of Mimir's it logs in with is named, not copied. Only
    /// without unsaved changes: the copy is of the profile as it is saved.
    fn duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if editor.draft.id.is_empty() || self.has_unsaved_changes(cx) {
            return;
        }
        let original = editor.opened.clone();
        let label = original.label();
        let copy = SshProfile {
            id: String::new(),
            name: t!("ssh.copy_name", name = label).into_owned(),
            ..original
        };
        self.open_editor(copy, window, cx);
        if let Some(editor) = &mut self.editor {
            editor.copy_of = Some(label);
        }
        cx.notify();
    }

    /// Which view is shown.
    pub fn view(&self) -> SshView {
        if self.editor.is_some() {
            SshView::Editor
        } else {
            SshView::List
        }
    }

    /// The saved profile the editor was opened with, as it was then; `None`
    /// without an editor and for a new profile.
    pub fn opened_profile(&self) -> Option<&SshProfile> {
        let editor = self.editor.as_ref()?;
        (!editor.opened.id.is_empty()).then_some(&editor.opened)
    }

    /// The rows of the list as they are shown, whether the list is in view
    /// or the editor.
    pub fn rows(&self) -> Vec<ProfileRow> {
        self.profiles
            .iter()
            .map(|profile| ProfileRow {
                id: profile.id.clone(),
                label: profile.label(),
                address: address(&profile.user, &profile.host, profile.port),
                // Without a user of its own a jump host is entered with the
                // user of the target.
                via: (!profile.jumps.is_empty()).then(|| {
                    let hops = profile.way_hops();
                    let hops = hops
                        .iter()
                        .map(|hop| address(&hop.user, &hop.host, hop.port));
                    t!("ssh.via", jump = crate::way::joined(hops)).into_owned()
                }),
                login: match (&profile.login, profile.auth) {
                    (SshLogin::HardwareKey { .. }, _) => way_text(LoginWay::HardwareKey),
                    (SshLogin::VaultKey { .. }, _) => way_text(LoginWay::VaultKey),
                    (SshLogin::Configured, SshAuth::Agent) => t!("ssh.login_agent").into_owned(),
                    (SshLogin::Configured, SshAuth::Key) => t!("ssh.auth_key").into_owned(),
                    (SshLogin::Configured, SshAuth::Password) => {
                        t!("ssh.auth_password").into_owned()
                    }
                },
                session: if profile.tmux {
                    t!("ssh.session_kept").into_owned()
                } else {
                    t!("ssh.session_ends").into_owned()
                },
                keeps_session: profile.tmux,
                connecting: self.connecting.contains(&profile.id),
                asks_delete: matches!(
                    &self.asked,
                    Some(Asked { question: Question::Delete(id), .. }) if *id == profile.id
                ),
                purpose: profile.purpose,
            })
            .collect()
    }

    /// The profile that Save would send now. `None` while the list is shown
    /// and while a port is no number.
    pub fn draft(&self, cx: &App) -> Option<SshProfile> {
        let editor = self.editor.as_ref()?;
        self.build(&editor.draft, cx).ok()
    }

    /// What a field of the editor holds.
    pub fn field_text(&self, field: SshField, cx: &App) -> String {
        Input::of(field).map_or_else(String::new, |input| self.text(input, cx))
    }

    /// The problems that are shown at fields.
    pub fn problems(&self) -> Vec<SshFieldProblem> {
        self.editor
            .as_ref()
            .map(|editor| editor.problems.clone())
            .unwrap_or_default()
    }

    fn field(&self, input: Input) -> &Entity<TextField> {
        &self.fields[input as usize]
    }

    fn text(&self, input: Input, cx: &App) -> String {
        self.field(input).read(cx).text().to_owned()
    }

    fn set_placeholder(&self, input: Input, text: String, cx: &mut Context<Self>) {
        self.field(input)
            .update(cx, |field, cx| field.set_placeholder(text, cx));
    }

    /// The placeholders that never change.
    fn set_fixed_placeholders(&self, cx: &mut Context<Self>) {
        let texts = [
            (Input::Name, t!("ssh.name_placeholder").into_owned()),
            (Input::Host, t!("ssh.host_placeholder").into_owned()),
            (Input::KeyPath, t!("ssh.key_placeholder").into_owned()),
            (Input::JumpHost, t!("ssh.host_placeholder").into_owned()),
            (
                Input::JumpUser,
                t!("ssh.jump_user_placeholder").into_owned(),
            ),
            (Input::JumpKeyPath, t!("ssh.key_placeholder").into_owned()),
            (
                Input::ShellSettings,
                t!("ssh.shell_placeholder").into_owned(),
            ),
            (Input::ForwardLocal, "3000".to_owned()),
            (Input::ForwardRemote, "3000".to_owned()),
            (Input::KeyName, t!("ssh_keys.name_placeholder").into_owned()),
        ];
        for (input, text) in texts {
            self.set_placeholder(input, text, cx);
        }
        self.set_secret_placeholders(cx);
    }

    /// The placeholders of the secrets say whether one is kept already.
    fn set_secret_placeholders(&self, cx: &mut Context<Self>) {
        for jump in [false, true] {
            let kept = self.keeps(jump);
            let (passphrase, password) = if jump {
                (Input::JumpPassphrase, Input::JumpPassword)
            } else {
                (Input::Passphrase, Input::Password)
            };
            let passphrase_text = if kept == Some(SshAuth::Key) {
                t!("ssh.passphrase_kept").into_owned()
            } else {
                t!("ssh.passphrase_placeholder").into_owned()
            };
            let password_text = if kept == Some(SshAuth::Password) {
                t!("ssh.password_kept").into_owned()
            } else {
                String::new()
            };
            self.set_placeholder(passphrase, passphrase_text, cx);
            self.set_placeholder(password, password_text, cx);
        }
    }

    /// The login whose secret is kept and would be used as things stand:
    /// that of the profile as it was saved, as long as the editor still has
    /// the same login chosen. A kept password is no passphrase.
    fn keeps(&self, jump: bool) -> Option<SshAuth> {
        let editor = self.editor.as_ref()?;
        let slot = self.slot_of(jump);
        let saved = match slot.jump() {
            Some(slot) => {
                let mut hops = editor.opened.jumps.iter();
                hops.find(|hop| hop.slot == slot)?.auth
            }
            None => editor.opened.auth,
        };
        let kept = !editor.draft.id.is_empty()
            && self
                .kept
                .iter()
                .any(|kept| kept.id == editor.draft.id && kept.slot == slot);
        (kept && saved != SshAuth::Agent && saved == editor.draft.auth_of(jump)).then_some(saved)
    }

    fn row_of(&self, id: &str) -> Option<usize> {
        self.profiles.iter().position(|profile| profile.id == id)
    }

    /// Whether a field is on the page as things are chosen.
    fn shows(&self, input: Input) -> bool {
        let Some(editor) = &self.editor else {
            return false;
        };
        let draft = &editor.draft;
        match input {
            Input::Name | Input::Host | Input::Port | Input::User => true,
            // With a key of Mimir's the target has no key file and no
            // secret of its own; the name of a new key stands there.
            Input::KeyPath | Input::Passphrase => draft.own_way() && draft.auth == SshAuth::Key,
            Input::Password => draft.own_way() && draft.auth == SshAuth::Password,
            Input::KeyName => draft.way.with_key(),
            Input::JumpHost | Input::JumpPort | Input::JumpUser => draft.jump,
            Input::JumpKeyPath | Input::JumpPassphrase => {
                draft.jump && draft.jump_auth == SshAuth::Key
            }
            Input::JumpPassword => draft.jump && draft.jump_auth == SshAuth::Password,
            Input::ShellSettings => draft.shell == SshShell::Own,
            // A forward is made for a profile that is saved.
            Input::ForwardLocal | Input::ForwardRemote => !draft.id.is_empty(),
        }
    }

    fn problem_of(&self, input: Input) -> Option<SshFieldProblem> {
        let field = self.field_of(input)?;
        let editor = self.editor.as_ref()?;
        editor
            .problems
            .iter()
            .find(|problem| problem.field == field)
            .copied()
    }

    /// What is wrong with the choice of what the profile is for.
    fn purpose_problem(&self) -> Option<SshFieldProblem> {
        self.editor
            .as_ref()?
            .problems
            .iter()
            .find(|problem| problem.field == SshField::Purpose)
            .copied()
    }

    /// The first field on the page that shows a problem.
    fn first_problem(&self) -> Option<Input> {
        Input::ALL
            .into_iter()
            .find(|input| self.shows(*input) && self.problem_of(*input).is_some())
    }

    /// The profile as the fields and the draft have it, trimmed of nothing:
    /// the core does that. The one thing checked here is that a port is a
    /// number, because a profile cannot be built without.
    fn build(&self, draft: &Draft, cx: &App) -> Result<SshProfile, Vec<SshFieldProblem>> {
        let mut problems = Vec::new();
        let mut port = |input: Input, field: SshField| match parse_port(&self.text(input, cx)) {
            Ok(port) => port,
            Err(problem) => {
                problems.push(SshFieldProblem { field, problem });
                SSH_PORT
            }
        };
        let target_port = port(Input::Port, SshField::Port);
        let jumps = self.build_hops(draft, &mut problems, cx);
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(SshProfile {
            id: draft.id.clone(),
            name: self.text(Input::Name, cx),
            host: self.text(Input::Host, cx),
            port: target_port,
            user: self.text(Input::User, cx),
            auth: draft.auth,
            key_path: self.text(Input::KeyPath, cx),
            jumps,
            tmux: draft.tmux,
            // What is shown is what is sent; the core holds the same rule.
            agent_host: draft.looks_for_agents(),
            layout_on_host: draft.layout_on_host && draft.tmux,
            shell: draft.shell,
            shell_settings: self.text(Input::ShellSettings, cx),
            clipboard_write: draft.clipboard_write,
            secret_source: draft.secret_source.clone(),
            hooks: draft.reports_hooks(),
            hooks_declined: draft.hooks_declined,
            // A server checks nothing: it has no hooks.
            hooks_check: draft.hooks_check && draft.purpose != Some(SshPurpose::Server),
            purpose: draft.purpose,
            hooks_record: draft.hooks_record,
            agents: draft.agents,
            login: draft.login(),
            // Kept only for a way with a chosen key; the core holds the
            // same rule.
            other_keys: draft.other_keys.filter(|_| draft.asks_about_keys()),
            approval_sets: draft.approval_sets.clone(),
            hooks_mode: draft.hooks_mode,
            bar_set: draft.bar_set.clone(),
        })
    }

    /// The secret that was typed for a login, if any.
    fn typed_secret(&self, jump: bool, auth: SshAuth, cx: &App) -> Option<SecretText> {
        // Straight from the field into the form that is wiped: no copy of
        // it as ordinary text on the way.
        let typed = self.field(Input::secret_of(jump, auth)?).read(cx).text();
        (!typed.is_empty()).then(|| SecretText::new(typed.to_owned()))
    }

    fn open_editor(&mut self, profile: SshProfile, window: &mut Window, cx: &mut Context<Self>) {
        let first_slot = self.first_slot(&profile);
        let first = hops::hops_of(&profile, first_slot).swap_remove(0);
        self.hop_secrets.clear();
        let texts = [
            (Input::Name, profile.name.clone()),
            (Input::Host, profile.host.clone()),
            (Input::Port, profile.port.to_string()),
            (Input::User, profile.user.clone()),
            (Input::KeyPath, profile.key_path.clone()),
            (Input::Passphrase, String::new()),
            (Input::Password, String::new()),
            (Input::JumpHost, first.host),
            (Input::JumpPort, first.port),
            (Input::JumpUser, first.user),
            (Input::JumpKeyPath, first.key_path),
            (Input::JumpPassphrase, String::new()),
            (Input::JumpPassword, String::new()),
            (Input::ShellSettings, profile.shell_settings.clone()),
            (Input::ForwardLocal, String::new()),
            (Input::ForwardRemote, String::new()),
            (Input::KeyName, String::new()),
        ];
        for (input, text) in texts {
            self.field(input)
                .update(cx, |field, cx| field.set_text(text, cx));
        }
        // A profile whose own login has a secret in the vault logs in the
        // way "stored password or passphrase".
        let kept = !profile.id.is_empty()
            && self
                .kept
                .iter()
                .any(|kept| kept.id == profile.id && kept.slot == SecretSlot::Login);
        let draft = Draft::of(&profile, kept, first_slot);
        self.key_said = None;
        let baseline = self.build(&draft, cx);
        self.editor = Some(Editor {
            draft,
            opened: profile,
            baseline,
            known: self
                .profiles
                .iter()
                .map(|profile| profile.id.clone())
                .collect(),
            problems: Vec::new(),
            refused: false,
            saving: false,
            choosing: None,
            picking_hop: false,
            copy_of: None,
            copy_read: false,
            asked_key: None,
        });
        self.asked = None;
        self.landing = None;
        self.wanted = None;
        self.forward_problem = None;
        self.set_secret_placeholders(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.focus_stop(Stop::Input(Input::Name), window, cx);
    }

    /// Empties every field for a password or a passphrase, shown or not,
    /// and what was typed for the jump hosts that are not open.
    fn clear_secrets(&mut self, cx: &mut Context<Self>) {
        self.hop_secrets.clear();
        for input in Input::ALL {
            if input.secret() {
                self.field(input)
                    .update(cx, |field, cx| field.set_text("", cx));
            }
        }
    }

    /// Closes the editor and shows the list. The secrets that were typed do
    /// not stay in their fields.
    fn leave_editor(&mut self, cx: &mut Context<Self>) -> Option<Editor> {
        let editor = self.editor.take()?;
        self.clear_secrets(cx);
        self.asked = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
        Some(editor)
    }

    /// Leaves the editor without saving; the keyboard goes to the row of
    /// the profile that was edited.
    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.leave_editor(cx) else {
            return;
        };
        let stop = self.row_of(&editor.draft.id).map_or(Stop::New, Stop::Row);
        self.focus_stop(stop, window, cx);
    }

    /// Finds the row of the profile that was saved and asks for the
    /// keyboard to go there.
    fn land(&mut self) {
        let row = match &self.landing {
            None => return,
            Some(Landing::Id(id)) => self.row_of(id),
            Some(Landing::New { known }) => self
                .profiles
                .iter()
                .position(|profile| !known.contains(&profile.id)),
        };
        if let Some(row) = row {
            self.wanted = Some(Stop::Row(row));
            self.landing = None;
        }
    }

    /// The user edited a field.
    fn field_changed(&mut self, input: Input, cx: &mut Context<Self>) {
        if input.port() {
            // A port has digits and nothing else; what is pasted with
            // blanks around it still arrives.
            let text = self.text(input, cx);
            let digits: String = text
                .chars()
                .filter(char::is_ascii_digit)
                .take(PORT_DIGITS)
                .collect();
            if digits != text {
                self.field(input)
                    .update(cx, |field, cx| field.set_text(digits, cx));
            }
        }
        let field = self.field_of(input);
        if let Some(editor) = &mut self.editor {
            // What was wrong with the field may be right now: the core
            // says so at the next Save.
            if let Some(field) = field {
                editor.problems.retain(|problem| problem.field != field);
            }
            editor.refused = false;
        }
        cx.notify();
    }

    /// The focus handle of a stop. Fields have their own.
    fn handle(&mut self, stop: Stop, cx: &mut Context<Self>) -> FocusHandle {
        match stop {
            Stop::Input(input) => self.field(input).focus_handle(cx),
            other => self
                .handles
                .entry(other)
                .or_insert_with(|| cx.focus_handle())
                .clone(),
        }
    }

    /// The focus handle of a stop that is being built: the stop takes the
    /// next place in the order of Tab.
    fn stop_handle(&mut self, stop: Stop, cx: &mut Context<Self>) -> FocusHandle {
        self.order.push(stop);
        self.handle(stop, cx)
    }

    fn has_keyboard(&self, stop: Stop, window: &Window, cx: &App) -> bool {
        match stop {
            Stop::Input(input) => self.field(input).focus_handle(cx).is_focused(window),
            other => self
                .handles
                .get(&other)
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

    /// Whether the keyboard is on something of this page, shown or not.
    fn owns_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle.is_focused(window)
            || self
                .handles
                .values()
                .any(|handle| handle.is_focused(window))
            || self
                .fields
                .iter()
                .any(|field| field.focus_handle(cx).is_focused(window))
    }

    /// Gives the keyboard to a stop and brings it into view.
    fn focus_stop(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.handle(stop, cx);
        handle.focus(window, cx);
        self.reveal = Some(stop);
        cx.notify();
    }

    /// Where the keyboard goes when it comes to the page: where it was
    /// last, else to the first field of the editor or the first row of the
    /// list.
    fn home(&self) -> Option<Stop> {
        let last = self.last_stop.filter(|stop| self.order.contains(stop));
        last.or_else(|| {
            [Stop::Input(Input::Name), Stop::Row(0), Stop::New]
                .into_iter()
                .find(|stop| self.order.contains(stop))
        })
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
            None => match self.home() {
                Some(home) => home,
                None => return,
            },
        };
        if let Stop::Input(input) = stop {
            // As everywhere: what a field holds is selected when Tab comes
            // to it, so that typing replaces it.
            self.field(input)
                .update(cx, |field, cx| field.select_all(cx));
        }
        self.focus_stop(stop, window, cx);
    }

    /// Up and Down in the list: to the row above or below. Above the first
    /// row is the action for a new profile, in the band; below the last
    /// row there is nothing.
    fn step_row(&mut self, row: usize, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let stop = if down {
            Stop::Row(row + 1)
        } else if row == 0 {
            Stop::New
        } else {
            Stop::Row(row - 1)
        };
        if self.order.contains(&stop) {
            self.focus_stop(stop, window, cx);
        }
    }

    /// The arrow keys in a choice: to the option before or after. The ends
    /// are ends.
    fn step_choice(&mut self, choice: Choice, forward: bool, cx: &mut Context<Self>) {
        let options = options(choice);
        if self.editor.is_none() || options.is_empty() {
            return;
        }
        // From nothing chosen, the first way in is the first option the
        // key points at.
        let to = match self.chosen(choice) {
            Some(at) if forward => (at + 1).min(options.len() - 1),
            Some(at) => at.saturating_sub(1),
            None if forward => 0,
            None => options.len() - 1,
        };
        self.pick(options[to].pick, cx);
    }

    /// Which option of a choice is chosen, by its place.
    fn chosen(&self, choice: Choice) -> Option<usize> {
        let draft = &self.editor.as_ref()?.draft;
        let chosen = match choice {
            Choice::Purpose => Pick::Purpose(draft.purpose?),
            Choice::Way => Pick::Way(draft.way),
            Choice::Auth { jump } => Pick::Auth {
                jump,
                auth: draft.auth_of(jump),
            },
            Choice::Shell => Pick::Shell(draft.shell),
            Choice::OtherKeys => Pick::OtherKeys(draft.other_keys),
        };
        options(choice)
            .iter()
            .position(|option| option.pick == chosen)
    }

    fn pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        match pick {
            Pick::Auth { jump, auth } => {
                if jump {
                    editor.draft.jump_auth = auth;
                } else {
                    editor.draft.auth = auth;
                }
                // The list of keys belongs to the field of the key.
                if editor.choosing == Some(jump) {
                    editor.choosing = None;
                }
            }
            Pick::Shell(shell) => editor.draft.shell = shell,
            Pick::OtherKeys(answer) => editor.draft.other_keys = answer,
            Pick::Way(way) => {
                let draft = &mut editor.draft;
                draft.way = way;
                // A stored secret is a password or a passphrase: the agent
                // has none.
                if way == LoginWay::Stored && draft.auth == SshAuth::Agent {
                    draft.auth = SshAuth::Password;
                }
                // A key of the other kind is no key of this way; the first
                // of this way's kind, where there is one, is.
                let fits = |id: &String| {
                    self.ssh_keys
                        .iter()
                        .any(|key| key.id == *id && way.takes(key.kind))
                };
                if way.with_key() && !draft.login_key.as_ref().is_some_and(fits) {
                    draft.login_key = self
                        .ssh_keys
                        .iter()
                        .find(|key| way.takes(key.kind))
                        .map(|key| key.id.clone());
                }
                if way != LoginWay::VaultKey {
                    draft.ignore_forward_agent = false;
                }
                editor
                    .problems
                    .retain(|problem| problem.field != SshField::LoginKey);
            }
            Pick::Purpose(purpose) => {
                editor.draft.purpose = Some(purpose);
                // Chosen: nothing is missing any more.
                editor
                    .problems
                    .retain(|problem| problem.field != SshField::Purpose);
            }
        }
        editor.refused = false;
        self.set_secret_placeholders(cx);
        cx.notify();
    }

    fn is_on(&self, switch: Switch) -> bool {
        let Some(editor) = &self.editor else {
            return false;
        };
        let draft = &editor.draft;
        match switch {
            Switch::Jump => draft.jump,
            Switch::Tmux => draft.tmux,
            Switch::AgentHost => draft.looks_for_agents(),
            Switch::ClipboardWrite => draft.clipboard_write,
            Switch::Hooks => draft.reports_hooks(),
            Switch::HooksCheck => draft.reports_hooks() && draft.hooks_check,
            Switch::Autonomous => draft.agents == HostAgents::Autonomous,
            Switch::OnlyBar => draft.hooks_mode == HookMode::OnlyBar,
            Switch::ReviewSet => {
                draft.purpose != Some(SshPurpose::Server)
                    && draft
                        .approval_sets
                        .iter()
                        .any(|set| set == mimir_core::sets::REVIEW)
            }
            // A server records nothing: it has no hooks.
            Switch::Record => {
                draft.hooks_record != RecordLevel::Off && draft.purpose != Some(SshPurpose::Server)
            }
            Switch::RecordPrompts => {
                draft.hooks_record == RecordLevel::Prompts
                    && draft.purpose != Some(SshPurpose::Server)
            }
            Switch::IgnoreForward => draft.way == LoginWay::VaultKey && draft.ignore_forward_agent,
            Switch::Keyring => draft.secret_source.as_deref() == Some(KEYRING),
        }
    }

    /// Whether a switch can be used. Where the user chose what the profile
    /// is for, the kind decides the search for agents, and a server reports
    /// no hooks.
    fn is_available(&self, switch: Switch) -> bool {
        let purpose = self.editor.as_ref().and_then(|editor| editor.draft.purpose);
        match switch {
            Switch::AgentHost => purpose.is_none(),
            Switch::Hooks => purpose != Some(SshPurpose::Server),
            Switch::Jump | Switch::Tmux | Switch::ClipboardWrite => true,
            // A server has no hooks, so nothing to record either.
            Switch::Record => purpose != Some(SshPurpose::Server),
            // Checking needs the hooks that report: it uses their way.
            Switch::HooksCheck => self.is_on(Switch::Hooks),
            // What the agents are matters for the checking hook alone.
            Switch::Autonomous | Switch::OnlyBar => self.is_on(Switch::HooksCheck),
            // No AI client reaches a server.
            Switch::ReviewSet => purpose != Some(SshPurpose::Server),
            // Prompts are recorded only where what was done is.
            Switch::RecordPrompts => self.is_on(Switch::Record),
            // Only a key in the vault has an agent that could be forwarded.
            Switch::IgnoreForward => self
                .editor
                .as_ref()
                .is_some_and(|editor| editor.draft.way == LoginWay::VaultKey),
            // Chosen only where this run reaches a keyring; a profile that
            // names one where it does not can still be switched back.
            Switch::Keyring => self.keyring || self.is_on(Switch::Keyring),
        }
    }

    fn toggle(&mut self, switch: Switch, cx: &mut Context<Self>) {
        // What cannot be used switches nothing, whatever reached it.
        if !self.is_available(switch) {
            return;
        }
        let Some(editor) = &mut self.editor else {
            return;
        };
        let draft = &mut editor.draft;
        match switch {
            Switch::Jump => {
                draft.jump = !draft.jump;
                editor.picking_hop = false;
                if !draft.jump && editor.choosing == Some(true) {
                    editor.choosing = None;
                }
            }
            Switch::Tmux => {
                draft.tmux = !draft.tmux;
                // What is shown as off is off.
                if !draft.tmux {
                    draft.layout_on_host = false;
                }
            }
            Switch::AgentHost => draft.agent_host = !draft.agent_host,
            Switch::ClipboardWrite => draft.clipboard_write = !draft.clipboard_write,
            Switch::Hooks => {
                draft.hooks = !draft.hooks;
                // What is shown as off is off.
                if !draft.hooks {
                    draft.hooks_check = false;
                }
            }
            Switch::HooksCheck => {
                if draft.hooks {
                    draft.hooks_check = !draft.hooks_check;
                }
            }
            Switch::OnlyBar => {
                draft.hooks_mode = match draft.hooks_mode {
                    HookMode::AskAtDangers => HookMode::OnlyBar,
                    HookMode::OnlyBar => HookMode::AskAtDangers,
                };
            }
            Switch::ReviewSet => {
                let review = mimir_core::sets::REVIEW;
                let before = draft.approval_sets.len();
                // Sets of the user's that the profile names stay.
                draft.approval_sets.retain(|set| set != review);
                // No more than a pane can have on: the core cuts a longer
                // list, and the one of Mimir sorts last.
                let most = mimir_core::sets::MAX_PANE_SETS;
                if draft.approval_sets.len() == before && before < most {
                    draft.approval_sets.push(review.to_owned());
                }
            }
            Switch::Autonomous => {
                draft.agents = match draft.agents {
                    HostAgents::Personal => HostAgents::Autonomous,
                    HostAgents::Autonomous => HostAgents::Personal,
                };
            }
            // What is shown as off is off: without the record, no prompts.
            Switch::Record => {
                draft.hooks_record = if draft.hooks_record == RecordLevel::Off {
                    RecordLevel::Actions
                } else {
                    RecordLevel::Off
                };
            }
            // Off at once; on only through the warning (`Act::Toggle` asks
            // it, `Question::RecordPrompts` sets it).
            Switch::RecordPrompts => {
                if draft.hooks_record == RecordLevel::Prompts {
                    draft.hooks_record = RecordLevel::Actions;
                }
            }
            // Off at once; on only through the warning (`Act::Toggle` asks
            // it, `Question::IgnoreForward` sets it).
            Switch::IgnoreForward => draft.ignore_forward_agent = false,
            // Off is the local vault, which a profile without a name has.
            Switch::Keyring => {
                draft.secret_source = match draft.secret_source.as_deref() {
                    Some(KEYRING) => None,
                    _ => Some(KEYRING.to_owned()),
                };
            }
        }
        editor.refused = false;
        cx.notify();
    }

    /// Opens the list of keys under a key field and asks the owner for the
    /// keys, or closes the list if it is open there.
    fn choose_key(&mut self, jump: bool, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if editor.choosing == Some(jump) {
            editor.choosing = None;
        } else {
            editor.choosing = Some(jump);
            // What was found last time may not be there any more.
            self.keys = None;
            cx.emit(SshPageEvent::KeysRequested);
        }
        cx.notify();
    }

    /// Takes the path of a key that was found into its field.
    fn take_key(&mut self, jump: bool, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = Input::key_path(jump);
        let filled = self.field_of(input);
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.choosing = None;
        editor.refused = false;
        editor
            .problems
            .retain(|problem| Some(problem.field) != filled);
        self.field(input)
            .update(cx, |field, cx| field.set_text(path, cx));
        self.focus_stop(Stop::Input(input), window, cx);
    }

    fn connect(&mut self, id: String, cx: &mut Context<Self>) {
        if self.row_of(&id).is_some() && !self.connecting.contains(&id) {
            cx.emit(SshPageEvent::ConnectRequested { id });
        }
    }

    /// Save: sends the profile as the fields have it. A port that is no
    /// number is shown at its field instead, and nothing is sent.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if editor.saving {
            return;
        }
        let draft = editor.draft.clone();
        let built = self.build(&draft, cx);
        // A key of Mimir's needs no secret of the profile: what was typed
        // for another way stays where it is.
        let secret = if draft.own_way() {
            self.typed_secret(false, draft.auth, cx)
        } else {
            None
        };
        let jump_secrets = self.typed_hop_secrets(&draft, cx);
        self.asked = None;
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.choosing = None;
        editor.refused = false;
        match built {
            Ok(profile) => {
                editor.problems.clear();
                editor.saving = true;
                cx.emit(SshPageEvent::SaveRequested(SaveRequest {
                    profile,
                    secret,
                    jump_secrets,
                }));
            }
            Err(problems) => {
                editor.problems = problems;
                self.show_hop_with_problem(cx);
                if let Some(input) = self.first_problem() {
                    self.focus_stop(Stop::Input(input), window, cx);
                }
            }
        }
        cx.notify();
    }

    /// Cancel: leaves the editor, but asks first if that loses something.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_unsaved_changes(cx) {
            self.ask(Question::Discard, window, cx);
        } else {
            self.close_editor(window, cx);
        }
    }

    /// Asks in place. The keyboard goes to the answer that changes nothing.
    fn ask(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.focused_stop(window, cx);
        self.asked = Some(Asked { question, from });
        self.focus_stop(Stop::No, window, cx);
    }

    /// Gives the keyboard back to where a question was asked from.
    fn back_to(&mut self, from: Option<Stop>, window: &mut Window, cx: &mut Context<Self>) {
        match from {
            Some(stop) => self.focus_stop(stop, window, cx),
            None => self.focus_handle.focus(window, cx),
        }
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
            self.back_to(asked.from, window, cx);
            return;
        }
        match asked.question {
            Question::Delete(id) => {
                if let Some(row) = self.row_of(&id) {
                    cx.emit(SshPageEvent::DeleteRequested { id });
                    // The row is there until the owner takes it away.
                    self.focus_stop(Stop::Row(row), window, cx);
                }
            }
            Question::Forget { id, jump } => {
                let auth = self
                    .editor
                    .as_ref()
                    .map(|editor| editor.draft.auth_of(jump));
                let slot = self.slot_of(jump);
                cx.emit(SshPageEvent::ForgetSecretRequested { id, slot });
                match auth.and_then(|auth| Input::secret_of(jump, auth)) {
                    Some(input) => self.focus_stop(Stop::Input(input), window, cx),
                    None => self.back_to(asked.from, window, cx),
                }
            }
            Question::Discard => self.close_editor(window, cx),
            Question::DeleteKey(id) => {
                cx.emit(SshPageEvent::DeleteKeyRequested { id });
                self.back_to(asked.from, window, cx);
            }
            Question::IgnoreForward => {
                if let Some(editor) = &mut self.editor {
                    if editor.draft.way == LoginWay::VaultKey {
                        editor.draft.ignore_forward_agent = true;
                        editor.refused = false;
                    }
                }
                self.focus_stop(Stop::Switch(Switch::IgnoreForward), window, cx);
            }
            Question::RecordPrompts => {
                let available = self.is_available(Switch::RecordPrompts);
                if let Some(editor) = &mut self.editor {
                    // Only on top of what was done: without the record
                    // there is nothing to add prompts to.
                    if available && editor.draft.hooks_record == RecordLevel::Actions {
                        editor.draft.hooks_record = RecordLevel::Prompts;
                        editor.refused = false;
                    }
                }
                self.focus_stop(Stop::Switch(Switch::RecordPrompts), window, cx);
            }
        }
    }

    /// The key of Mimir's with this id, as the owner listed it.
    fn ssh_key(&self, id: &str) -> Option<&SshKeyInfo> {
        self.ssh_keys.iter().find(|key| key.id == id)
    }

    /// Makes a key of the way's kind with the name in its field. A name
    /// that is empty is not sent: the line under the field says so.
    fn make_key(&mut self, hardware: bool, cx: &mut Context<Self>) {
        let name = self.text(Input::KeyName, cx).trim().to_owned();
        if name.is_empty() {
            self.key_said = Some((String::new(), t!("ssh_keys.name_missing").into_owned()));
            cx.notify();
            return;
        }
        self.field(Input::KeyName)
            .update(cx, |field, cx| field.set_text("", cx));
        self.key_said = Some((
            String::new(),
            if hardware {
                t!("ssh_keys.hardware_started").into_owned()
            } else {
                t!("ssh_keys.vault_making").into_owned()
            },
        ));
        let known = self.ssh_keys.iter().map(|key| key.id.clone()).collect();
        if let Some(editor) = &mut self.editor {
            editor.asked_key = Some(AskedKey {
                name: name.clone(),
                hardware,
                known,
            });
        }
        cx.emit(if hardware {
            SshPageEvent::MakeHardwareKeyRequested { name }
        } else {
            SshPageEvent::MakeVaultKeyRequested { name }
        });
        cx.notify();
    }

    /// Puts the command that installs a key, or its public key, onto the
    /// clipboard: one line, Mimir's own, from the checked public key. The
    /// way the window copies everything else.
    fn copy_key(&mut self, id: &str, command: bool, cx: &mut Context<Self>) {
        let Some(key) = self.ssh_key(id) else {
            return;
        };
        // Only of a key the core held against the vault: an entry that is
        // not the vault's key gives nothing to put on a host.
        let copied = if command {
            key.command()
                .map(|text| (text.to_owned(), t!("ssh_keys.command_copied").into_owned()))
        } else {
            key.checked_public_key()
                .map(|text| (text.to_owned(), t!("ssh_keys.public_copied").into_owned()))
        };
        let Some((text, said)) = copied else {
            if let Some(why) = key_standing_text(key.standing) {
                self.key_said = Some((id.to_owned(), why));
                cx.notify();
            }
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.key_said = Some((id.to_owned(), said));
        cx.notify();
    }

    /// Escape: takes back what is open, innermost first. In the list it
    /// leaves the page, in the editor it does what Cancel does.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(asked) = self.asked.take() {
            self.back_to(asked.from, window, cx);
            cx.notify();
            return;
        }
        // With the keyboard in the list of keys, Escape closes that list.
        let in_keys = match self.focused_stop(window, cx) {
            Some(Stop::Key { jump, .. } | Stop::Choose { jump }) => Some(jump),
            _ => None,
        };
        let open = self
            .editor
            .as_mut()
            .filter(|editor| editor.choosing.is_some() && editor.choosing == in_keys);
        if let Some(editor) = open {
            let jump = editor.choosing.take() == Some(true);
            self.focus_stop(Stop::Input(Input::key_path(jump)), window, cx);
            return;
        }
        if self.editor.is_some() {
            self.cancel(window, cx);
        } else {
            cx.emit(SshPageEvent::Closed);
        }
    }

    /// A button, a switch or an option was used, by a click or by a key.
    fn pressed(
        &mut self,
        stop: Option<Stop>,
        act: Act,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The keyboard is where the hand is, unless the owner takes it
        // from here anyway.
        if let Some(stop) = stop.filter(|_| !act.hands_over()) {
            self.focus_stop(stop, window, cx);
        }
        self.act(act, window, cx);
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Close => cx.emit(SshPageEvent::Closed),
            Act::Connect(id) => self.connect(id, cx),
            Act::Edit(id) => self.edit_profile(&id, window, cx),
            Act::AskDelete(id) => {
                if self.row_of(&id).is_some() {
                    self.ask(Question::Delete(id), window, cx);
                }
            }
            Act::New => self.new_profile(window, cx),
            Act::Import => cx.emit(SshPageEvent::ImportRequested),
            Act::KnownHosts => cx.emit(SshPageEvent::KnownHostsRequested),
            Act::Pick(pick) => self.pick(pick, cx),
            // Going ahead although the user's settings forward the agent
            // is set only after the warning, which is the question.
            Act::Toggle(Switch::IgnoreForward)
                if self.is_available(Switch::IgnoreForward)
                    && !self.is_on(Switch::IgnoreForward) =>
            {
                self.ask(Question::IgnoreForward, window, cx);
            }
            // Prompts and answers are recorded only after the warning,
            // which is the question; a key on the switch never does it.
            Act::Toggle(Switch::RecordPrompts)
                if self.is_available(Switch::RecordPrompts)
                    && !self.is_on(Switch::RecordPrompts) =>
            {
                self.ask(Question::RecordPrompts, window, cx);
            }
            Act::Toggle(switch) => self.toggle(switch, cx),
            Act::TakeLoginKey(id) => {
                let fits = self.editor.as_ref().is_some_and(|editor| {
                    self.ssh_key(&id)
                        .is_some_and(|key| editor.draft.way.takes(key.kind))
                });
                if let (true, Some(editor)) = (fits, &mut self.editor) {
                    editor.draft.login_key = Some(id);
                    editor.refused = false;
                    editor
                        .problems
                        .retain(|problem| problem.field != SshField::LoginKey);
                }
            }
            Act::Offer(offer) => self.take_offer(offer, cx),
            Act::MakeKey { hardware } => self.make_key(hardware, cx),
            Act::KeyIntoPane(id) => {
                if self.paste_target && self.ssh_key(&id).is_some() {
                    self.key_said = Some((id.clone(), t!("ssh_keys.typed").into_owned()));
                    cx.emit(SshPageEvent::KeyIntoPaneRequested { id });
                }
            }
            Act::CopyKeyCommand(id) => self.copy_key(&id, true, cx),
            Act::CopyPublicKey(id) => self.copy_key(&id, false, cx),
            Act::AskDeleteKey(id) => {
                if self.ssh_key(&id).is_some() {
                    self.ask(Question::DeleteKey(id), window, cx);
                }
            }
            Act::Hop(act) => self.act_on_hop(act, window, cx),
            Act::Choose { jump } => self.choose_key(jump, cx),
            Act::TakeKey { jump, path } => self.take_key(jump, path, window, cx),
            Act::AskForget { jump } => {
                let id = self.editor.as_ref().map(|editor| editor.draft.id.clone());
                if let Some(id) = id {
                    self.ask(Question::Forget { id, jump }, window, cx);
                }
            }
            Act::SetUpHooks(id) => cx.emit(SshPageEvent::HooksSetUpRequested { id }),
            Act::Test(id) => cx.emit(SshPageEvent::TestRequested { id }),
            Act::Duplicate => self.duplicate(window, cx),
            Act::AddForward => self.request_forward(cx),
            Act::EndForward {
                profile,
                local_port,
            } => cx.emit(SshPageEvent::EndForwardRequested {
                profile,
                local_port,
            }),
            Act::Save => self.save(window, cx),
            Act::Cancel => self.cancel(window, cx),
            Act::Answer { question, yes } => self.answer(question, yes, window, cx),
        }
        cx.notify();
    }

    fn close(&mut self, _: &Close, window: &mut Window, cx: &mut Context<Self>) {
        self.escape(window, cx);
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step(true, window, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step(false, window, cx);
    }

    /// Down on the action for a new profile: on to the first row.
    fn next(&mut self, _: &Next, window: &mut Window, cx: &mut Context<Self>) {
        if self.focused_stop(window, cx) != Some(Stop::New) {
            return;
        }
        let first = Stop::Row(0);
        if self.order.contains(&first) {
            self.focus_stop(first, window, cx);
        }
    }

    /// Escape in a field. The field would tell its owner; the page takes
    /// the key on its way there, because it has a window at hand here.
    fn field_cancelled(
        &mut self,
        _: &text_field::Cancel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.escape(window, cx);
    }

    /// Enter in a field saves, as in any form; in a field of a new port
    /// forward it asks for the forward instead.
    fn field_submitted(
        &mut self,
        _: &text_field::Submit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        match self.focused_stop(window, cx) {
            Some(Stop::Input(Input::ForwardLocal | Input::ForwardRemote)) => {
                self.request_forward(cx);
            }
            _ => self.save(window, cx),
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
        let focused = self.focused_stop(window, cx);
        // Not where a page is left from, and not an answer that will be
        // gone: the keyboard does not come back to those.
        let lasting = focused.filter(|stop| !matches!(stop, Stop::Back | Stop::Yes | Stop::No));
        if let Some(stop) = lasting {
            self.last_stop = Some(stop);
        }
        // The page moves the keyboard only while it has it.
        let owns = self.owns_keyboard(window, cx);
        let wanted = self
            .wanted
            .take()
            .filter(|stop| owns && self.order.contains(stop));
        let stop = match wanted {
            Some(stop) => {
                self.bring_into_view(stop);
                stop
            }
            // On the page itself, or on something that is gone.
            // The user went to a section: Tab leads on from there.
            None if self.layout.has_landing() && self.focus_handle.is_focused(window) => return,
            None if owns && focused.is_none() => match self.home() {
                Some(home) => home,
                None => return,
            },
            None => return,
        };
        let handle = self.handle(stop, cx);
        // Not now: the frame is half built with the keyboard where it was.
        // Moving it afterwards draws one more frame with it in its place.
        window.defer(cx, move |window, cx| handle.focus(window, cx));
    }

    /// Scrolls the main part as little as it takes to show the block a
    /// stop is in. The scroll handle does that while the frame is laid out.
    /// A stop in the band has no block: the band is always in view.
    fn bring_into_view(&self, stop: Stop) {
        match self.place.get(&stop).copied() {
            // The first block is the head of the list or of the first group
            // of the editor, and the first stop is in the block after it:
            // with either the main part is at its very top, so that the
            // head is read with what it stands over.
            Some(0 | 1) => self.scroll.set_offset(point(px(0.), px(0.))),
            Some(block) => self.scroll.scroll_to_item(block),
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

    /// A button. With a stop it takes the keyboard and its place in the
    /// order of Tab.
    fn button(&mut self, button: Button, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let Button {
            stop,
            act,
            selector,
            label,
            tone,
        } = button;
        let handle = stop.map(|stop| self.stop_handle(stop, cx));
        let focused = handle
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window));
        let name = selector.clone();
        // The words of the button carry a name of their own for tests: that
        // they stay inside the frame can only be seen on them.
        let words = format!("{selector}-words");
        let clicked = act.clone();
        let element = div()
            .id(selector)
            .debug_selector(move || name)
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
            )
            // In an element of their own that may get narrower than they
            // are: a button whose words may take another line
            // (`page::may_wrap`) breaks them then. As the button's own text
            // they kept their full width and ran out of the frame and out
            // of the page (seen at 640 pixels and text size 20).
            .child(
                div()
                    .min_w_0()
                    .debug_selector(move || words)
                    .child(label),
            );
        // The frame says that this can be pressed, and where the keyboard
        // is.
        let mut element = page::button_look(element, tone, focused)
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)));
        if let Some(handle) = handle {
            element = element
                .track_focus(&handle)
                .key_context(CONTROL_CONTEXT)
                .on_action(cx.listener(move |this, _: &Press, window, cx| {
                    this.pressed(stop, act.clone(), window, cx);
                }));
        }
        element
    }

    /// A question in place: what is asked, the answer that does it and the
    /// answer that changes nothing. Each answer has its name for tests and
    /// its text. The answer that changes nothing is the one that stands
    /// out.
    fn question(
        &mut self,
        question: Question,
        text: String,
        yes: (String, String),
        no: (String, String),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let yes = self.button(
            Button {
                stop: Some(Stop::Yes),
                act: Act::Answer {
                    question: question.clone(),
                    yes: true,
                },
                selector: yes.0,
                label: yes.1,
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        let no = self.button(
            Button {
                stop: Some(Stop::No),
                act: Act::Answer {
                    question,
                    yes: false,
                },
                selector: no.0,
                label: no.1,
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
                // Where the band has no room for it beside the name, the
                // question takes a row of the band of its own; where even
                // that is too narrow, the words give way and the answers
                // stay.
                div()
                    .min_w_0()
                    .truncate()
                    .pr(m(PAD_SMALL))
                    .text_color(rgb(TEXT))
                    .child(text),
            )
            .child(yes)
            .child(no)
    }

    /// A question in the form, where what is asked has to be read whole:
    /// the words take as many lines as they need over the whole width of
    /// the block, and the answers stand under them. Nothing is cut. Like
    /// each answer, the words come with their name for tests.
    fn question_block(
        &mut self,
        question: Question,
        (text_selector, text): (String, String),
        yes: (String, String),
        no: (String, String),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let yes = self.button(
            Button {
                stop: Some(Stop::Yes),
                act: Act::Answer {
                    question: question.clone(),
                    yes: true,
                },
                selector: yes.0,
                label: yes.1,
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        let no = self.button(
            Button {
                stop: Some(Stop::No),
                act: Act::Answer {
                    question,
                    yes: false,
                },
                selector: no.0,
                label: no.1,
                tone: Tone::Primary,
            },
            window,
            cx,
        );
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(
                div()
                    .debug_selector(move || text_selector)
                    .w_full()
                    .min_w_0()
                    .text_color(rgb(TEXT))
                    .child(text),
            )
            .child(page::beside().child(yes).child(no))
    }

    /// The band of the page: its name, then what is done with the page as
    /// a whole, and last the way back to the panes. The band does not
    /// scroll, so its stops have no block to bring into view.
    fn band(
        &mut self,
        title: String,
        actions: Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let back = self.button(
            Button {
                stop: Some(Stop::Back),
                act: Act::Close,
                selector: "ssh-back".into(),
                label: t!("ssh.back").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        self.placed = self.order.len();
        page::band()
            .debug_selector(|| "ssh-band".into())
            .child(page::band_title(title))
            .children(actions)
            .child(back)
    }

    /// The action that takes over the profiles of the old Mimir. It is
    /// done once, so it is never the next step.
    fn import_button(&mut self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        page::may_wrap(self.button(
            Button {
                stop: Some(Stop::Import),
                act: Act::Import,
                selector: "ssh-import".into(),
                label: t!("ssh.import").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        ))
    }

    /// The way to the page "Known hosts": which keys the connections to the
    /// hosts of the profiles trust, and where they stand.
    fn known_hosts_button(&mut self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        self.button(
            Button {
                stop: Some(Stop::KnownHosts),
                act: Act::KnownHosts,
                selector: "ssh-known-hosts".into(),
                label: t!("known_hosts.title").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        )
    }

    /// The action for a new profile. It is the next step only where there
    /// is no profile yet: in a list with profiles that is "Connect".
    fn new_button(&mut self, tone: Tone, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        self.button(
            Button {
                stop: Some(Stop::New),
                act: Act::New,
                selector: "ssh-new".into(),
                label: t!("ssh.new").into_owned(),
                tone,
            },
            window,
            cx,
        )
    }

    /// One row of the list: the cells of the profile, each as wide as its
    /// column, then what can be done with it. The row itself is the stop
    /// for Connect. Where the window is too narrow for all of it, the row
    /// takes another line, first for its actions.
    fn row(
        &mut self,
        index: usize,
        row: &ProfileRow,
        columns: Columns,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let stop = Stop::Row(index);
        let handle = self.stop_handle(stop, cx);
        let focused = handle.is_focused(window);
        let id = row.id.clone();

        let mut actions = div()
            .min_w(m(columns.actions))
            .flex_none()
            .flex()
            .items_center()
            .gap(m(PAD_SMALL));
        if row.asks_delete {
            actions = actions.child(self.question(
                Question::Delete(id.clone()),
                t!("ssh.delete_question").into_owned(),
                (
                    format!("ssh-delete-yes-{index}"),
                    t!("ssh.delete").into_owned(),
                ),
                (
                    format!("ssh-delete-no-{index}"),
                    t!("ssh.keep").into_owned(),
                ),
                window,
                cx,
            ));
        } else {
            actions = if row.connecting {
                // A state, not an action: no frame, and the mark of work
                // that goes on, as the row of an agent has it.
                actions.child(
                    div()
                        .debug_selector(move || format!("ssh-connecting-{index}"))
                        .h(m(ROW_HEIGHT))
                        .flex_none()
                        .px(m(PAD + OUTLINE))
                        .flex()
                        .items_center()
                        .gap(m(PAD_SMALL))
                        .whitespace_nowrap()
                        .text_color(rgb(TEXT))
                        .child(AgentState::Working.mark())
                        .child(t!("ssh.connecting").into_owned()),
                )
            } else {
                // Enter on the row does the same, so the keyboard does not
                // stop here a second time.
                actions.child(self.button(
                    Button {
                        stop: None,
                        act: Act::Connect(id.clone()),
                        selector: format!("ssh-connect-{index}"),
                        label: t!("ssh.connect").into_owned(),
                        tone: Tone::Primary,
                    },
                    window,
                    cx,
                ))
            };
            let edit = self.button(
                Button {
                    stop: Some(Stop::Edit(index)),
                    act: Act::Edit(id.clone()),
                    selector: format!("ssh-edit-{index}"),
                    label: t!("ssh.edit").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            );
            let delete = self.button(
                Button {
                    stop: Some(Stop::Delete(index)),
                    act: Act::AskDelete(id.clone()),
                    selector: format!("ssh-delete-{index}"),
                    label: t!("ssh.delete").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            );
            actions = actions.child(edit).child(delete);
        }

        // A server says so under its name, with the tag its panes carry. A
        // profile from before the kinds says that it has none, so that the
        // state is seen in its row and not only in the notes. An agent
        // host, the usual case, carries no mark.
        let mark = match row.purpose {
            Some(SshPurpose::Server) => Some((crate::tags::server_tag(), "server")),
            None => Some((crate::tags::no_kind_tag(), "no-kind")),
            Some(SshPurpose::AgentHost) => None,
        };
        let server = mark.map(|(tag, what)| {
            div()
                .debug_selector(move || format!("ssh-{what}-{index}"))
                .flex()
                .child(crate::tags::chip(&tag, format!("ssh-{what}-tag-{index}")))
        });
        let name = list_cell(columns.name)
            .debug_selector(move || format!("ssh-name-{index}"))
            .text_color(rgb(TEXT))
            .flex()
            .flex_col()
            .child(div().child(row.label.clone()))
            .children(server);
        // Where it goes, and under that the host it goes through.
        let address = list_cell(columns.address)
            .debug_selector(move || format!("ssh-address-{index}"))
            .flex()
            .flex_col()
            .child(div().child(row.address.clone()))
            .children(row.via.clone().map(|via| div().child(via)));
        let login = list_cell(columns.login)
            .debug_selector(move || format!("ssh-login-{index}"))
            .child(row.login.clone());
        // Programs that end with the connection are what a user has to
        // know of before connecting: brighter words, no colour.
        let session = list_cell(columns.session)
            .debug_selector(move || format!("ssh-session-{index}"))
            .text_color(rgb(if row.keeps_session { TEXT_MUTED } else { TEXT }))
            .child(row.session.clone());

        let by_key = id.clone();
        let by_click = id;
        div()
            .id(("ssh-row", index))
            .debug_selector(move || format!("ssh-row-{index}"))
            .track_focus(&handle)
            .key_context(CONTROL_CONTEXT)
            .on_action(cx.listener(move |this, _: &Press, window, cx| {
                this.pressed(Some(stop), Act::Connect(by_key.clone()), window, cx);
            }))
            .on_action(cx.listener(move |this, _: &Previous, window, cx| {
                this.step_row(index, false, window, cx);
            }))
            .on_action(cx.listener(move |this, _: &Next, window, cx| {
                this.step_row(index, true, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    this.focus_stop(stop, window, cx);
                    if event.click_count == 2 {
                        this.act(Act::Connect(by_click.clone()), window, cx);
                    }
                }),
            )
            // Room above and below, so that the frames of two rows do not
            // touch.
            .py(m(PAD_SMALL - OUTLINE))
            .px(m(PAD - OUTLINE))
            .flex()
            .flex_wrap()
            .items_start()
            .border_1()
            .border_color(page::outline(focused))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)))
            .child(name)
            .child(address)
            .child(login)
            .child(session)
            .child(actions)
    }

    /// The list: the names of the columns, a row for each profile, and the
    /// notes that say what the words in the rows mean.
    fn list(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Parts {
        let rows = self.rows();
        // With profiles in the list the action for a new one is in the
        // band. An empty list offers it where the list would stand, and
        // only there.
        let mut actions = Vec::new();
        if !rows.is_empty() {
            actions.push(self.new_button(Tone::Plain, window, cx).into_any_element());
        }
        let band = self.band(t!("ssh.title").into_owned(), actions, window, cx);

        let mut notes = Vec::new();
        if rows.is_empty() {
            // An empty list says what would be in it, and offers the one
            // thing to do.
            let new = self.new_button(Tone::Primary, window, cx);
            // Whoever comes from the old Mimir has profiles already.
            let import = self.import_button(window, cx);
            let known = self.known_hosts_button(window, cx);
            let actions = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(m(PAD))
                .child(new)
                .child(import)
                .child(known);
            let invitation = block()
                .debug_selector(|| "ssh-empty".into())
                .flex()
                .flex_col()
                .items_start()
                .gap(m(PAD))
                .child(prose(t!("ssh.empty").into_owned()))
                .child(actions)
                .child(prose(t!("ssh.import_note").into_owned()));
            self.push(blocks, invitation);
        } else {
            let heads = [
                t!("ssh.name").into_owned(),
                t!("ssh.address").into_owned(),
                t!("ssh.section_login").into_owned(),
                t!("ssh.section_session").into_owned(),
            ];
            let columns = Columns::of(&rows, &heads);
            self.push(blocks, list_head(heads, columns));
            for (index, row) in rows.iter().enumerate() {
                let row = self.row(index, row, columns, window, cx);
                // A row reaches to the edges of the main part, so that the
                // outline and the pointer's mark stand clear of its text.
                self.push(blocks, bare_block().child(row));
            }
            // Under the rows, the thing that is done once: taking over the
            // profiles of the old Mimir, with what it does and does not.
            let import = self.import_button(window, cx);
            let offer = block()
                .mt(m(2. * PAD))
                .flex()
                .flex_col()
                .items_start()
                .gap(m(PAD_SMALL))
                .child(import)
                .child(prose(t!("ssh.import_note").into_owned()));
            self.push(blocks, offer);
            let known = self.known_hosts_button(window, cx);
            self.push(blocks, block().mt(m(PAD)).flex().child(known));
            // Every port Mimir listens on for a host, whichever profile.
            self.forward_list_blocks(blocks, window, cx);
            // This note also says what a profile is. An empty list says
            // that in its invitation and has no row to connect to.
            notes.push(note(
                t!("ssh.connect").into_owned(),
                t!("ssh.note_connect").into_owned(),
            ));
        }

        // Profiles from before the kinds are invited, once and quietly, to
        // say what they are for.
        if rows.iter().any(|row| row.purpose.is_none()) {
            let invitation = note(
                t!("ssh.choose_kind").into_owned(),
                t!("ssh.choose_kind_help").into_owned(),
            );
            notes.push(invitation.debug_selector(|| "ssh-choose-kind".into()));
        }
        // The two things the column of the sessions can say, each under
        // its own words.
        notes.push(session_note(t!("ssh.session_kept").into_owned()));
        notes.push(note(
            t!("ssh.session_ends").into_owned(),
            t!("ssh.note_session_ends").into_owned(),
        ));
        // What a pane of any profile runs in: there is no choice yet.
        let runtime = note(
            t!("ssh.runtime_plain").into_owned(),
            t!("ssh.note_runtime_plain").into_owned(),
        );
        notes.push(runtime.debug_selector(|| "ssh-runtime".into()));
        if self.secrets_in_file {
            let secrets = note(
                t!("ssh.note_secrets").into_owned(),
                t!("ssh.secrets_in_file").into_owned(),
            );
            notes.push(secrets.debug_selector(|| "ssh-secrets-in-file".into()));
        }
        Parts {
            band,
            notice: None,
            notes,
        }
    }

    /// The cell of a field: the field in the width it may take. Takes the
    /// field's place in the order of Tab.
    fn input(&mut self, input: Input) -> Div {
        self.order.push(Stop::Input(input));
        let selector = input.selector();
        let cell = div()
            .debug_selector(move || format!("ssh-field-{selector}"))
            .min_w_0();
        let cell = if input.port() {
            cell.w(m(PORT_WIDTH)).flex_none()
        } else {
            // It asks for room of its own beside a button and grows into
            // the rest of the row, up to the width a field gets.
            cell.flex_grow(1.)
                .flex_shrink(1.)
                .flex_basis(m(FIELD_MIN))
                .max_w(m(FIELD_WIDTH))
        };
        cell.child(self.field(input).clone())
    }

    /// A field with its name before it and, if there is one, its problem
    /// right under it: a row of the form ([`page::form_row`]). `beside`
    /// stands behind the field, and goes under it where both do not fit.
    fn field_block(
        &self,
        input: Input,
        label: String,
        field: Div,
        beside: Option<AnyElement>,
    ) -> Div {
        let problem = self.problem_of(input);
        let selector = input.selector();
        let line = problem.map(|problem| {
            div()
                .debug_selector(move || format!("ssh-problem-{selector}"))
                .py(m(ROW_INSET))
                .text_color(rgb(TEXT))
                .child(problem_text(problem))
        });
        let value = div()
            .flex()
            .flex_col()
            .child(page::beside().child(field).children(beside))
            .children(line);
        block()
            .mt(m(PAD_SMALL))
            .relative()
            .child(page::form_row(label_cell(label), value))
            // A bar at the edge marks the field: a problem is told by its
            // place and its words, not by a colour. Red is the lamp of an
            // agent that failed.
            .when(problem.is_some(), |block| {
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

    fn plain_field(&mut self, blocks: &mut Vec<AnyElement>, input: Input, label: String) {
        let field = self.input(input);
        let row = self.field_block(input, label, field, None);
        self.push(blocks, row);
    }

    /// A choice: its options with the chosen one marked. The keyboard
    /// stops at the choice as a whole.
    fn choice(&mut self, choice: Choice, window: &Window, cx: &mut Context<Self>) -> Div {
        let stop = Stop::Choice(choice);
        let handle = self.stop_handle(stop, cx);
        let focused = handle.is_focused(window);
        let chosen = self.chosen(choice);
        let group = div()
            .track_focus(&handle)
            .key_context(CHOICE_CONTEXT)
            .on_action(cx.listener(move |this, _: &Previous, _, cx| {
                this.step_choice(choice, false, cx);
            }))
            .on_action(cx.listener(move |this, _: &Next, _, cx| {
                this.step_choice(choice, true, cx);
            }))
            .flex();
        let mut group = match choice {
            // The logins are three short names: they stand in one row, the
            // way the arrow keys go through them, and take another line
            // where the window is narrow.
            // So are the two kinds of a profile; what they mean is a note.
            // And the four ways of a login.
            Choice::Auth { .. } | Choice::Purpose | Choice::Way => {
                group.flex_wrap().items_center().gap(m(PAD))
            }
            // The shells are sentences: one under the other. So are the
            // answers about other keys.
            Choice::Shell | Choice::OtherKeys => group.flex_col().items_start(),
        };
        for (place, option) in options(choice).into_iter().enumerate() {
            let on = chosen == Some(place);
            // With nothing chosen yet the frame of the keyboard stands on
            // the first option, so that it is seen where the keyboard is.
            let framed = on || (chosen.is_none() && place == 0);
            let Shown {
                pick,
                selector,
                label,
            } = option;
            let label = match pick {
                Pick::Way(way) => self.way_label(way),
                _ => label,
            };
            group = group.child(
                div()
                    .id(selector)
                    .debug_selector(move || selector.into())
                    .max_w_full()
                    .min_h(m(ROW_HEIGHT))
                    .py(m(ROW_INSET - OUTLINE))
                    .px(m(PAD - OUTLINE))
                    .flex()
                    .items_center()
                    .gap(m(PAD))
                    .border_1()
                    .border_color(page::outline(focused && framed))
                    .rounded(m(RADIUS))
                    .text_color(rgb(if on { TEXT } else { TEXT_MUTED }))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(TEXT)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.pressed(Some(stop), Act::Pick(pick), window, cx);
                        }),
                    )
                    .child(choice_mark(on))
                    .child(div().min_w_0().child(label)),
            );
        }
        group
    }

    /// A switch with what it switches, and under it a hint where one is
    /// needed to use it.
    fn switch(
        &mut self,
        switch: Switch,
        hint: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let available = self.is_available(switch);
        let on = self.is_on(switch);
        let selector = switch.selector();
        let row = div()
            .id(selector)
            .debug_selector(move || selector.into())
            .max_w_full()
            .min_h(m(ROW_HEIGHT))
            .py(m(ROW_INSET - OUTLINE))
            .px(m(PAD - OUTLINE))
            .flex()
            .items_center()
            .gap(m(PAD))
            .border_1()
            .rounded(m(RADIUS))
            .child(switch_mark(on, available))
            .child(div().min_w_0().child(switch.label()));
        let row = if available {
            let stop = Stop::Switch(switch);
            let handle = self.stop_handle(stop, cx);
            row.track_focus(&handle)
                .key_context(CONTROL_CONTEXT)
                .border_color(page::outline(handle.is_focused(window)))
                .text_color(rgb(if on { TEXT } else { TEXT_MUTED }))
                .cursor_pointer()
                .hover(|style| style.text_color(rgb(TEXT)))
                .on_action(cx.listener(move |this, _: &Press, window, cx| {
                    this.pressed(Some(stop), Act::Toggle(switch), window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.pressed(Some(stop), Act::Toggle(switch), window, cx);
                    }),
                )
        } else {
            // Shown, off, and no stop: there is nothing to switch.
            row.border_color(transparent_black())
                .text_color(rgb(TEXT_FAINT))
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .child(row)
            // The sentence starts where the words of the switch start.
            .children(hint.map(|text| prose(text).pl(m(PAD + SWITCH_WIDTH + PAD))))
    }

    /// The keys that were found on this machine, under the field they are
    /// for. A click takes the path.
    fn key_list(&mut self, jump: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(keys) = self.keys.clone() else {
            return prose(t!("ssh.keys_loading").into_owned());
        };
        if keys.is_empty() {
            return prose(t!("ssh.keys_none").into_owned()).debug_selector(|| "ssh-no-keys".into());
        }
        let prefix = if jump { "ssh-jump-key" } else { "ssh-key" };
        let mut list = div().flex().flex_col().items_start();
        for (index, key) in keys.iter().enumerate() {
            let stop = Stop::Key { jump, index };
            let handle = self.stop_handle(stop, cx);
            let act = Act::TakeKey {
                jump,
                path: key.path.clone(),
            };
            let clicked = act.clone();
            let selector = format!("{prefix}-{index}");
            let name = selector.clone();
            list = list.child(
                div()
                    .id(selector)
                    .debug_selector(move || name)
                    .track_focus(&handle)
                    .key_context(CONTROL_CONTEXT)
                    .on_action(cx.listener(move |this, _: &Press, window, cx| {
                        this.pressed(Some(stop), act.clone(), window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.pressed(Some(stop), clicked.clone(), window, cx);
                        }),
                    )
                    .max_w_full()
                    .h(m(ROW_HEIGHT))
                    .px(m(PAD - OUTLINE))
                    .flex()
                    .items_center()
                    .gap(m(2. * PAD))
                    .border_1()
                    .border_color(page::outline(handle.is_focused(window)))
                    .rounded(m(RADIUS))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(SURFACE_RAISED)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(TEXT))
                            .child(file_name(&key.path)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(m(TEXT_SMALL))
                            .child(key.kind.clone()),
                    ),
            );
        }
        list
    }

    /// What a login with a chosen key does where the user's own SSH
    /// settings would offer other keys too: asked in the pane every time,
    /// or the answer kept for this profile (`docs/SPEC.md`, "Nur der
    /// gewählte Schlüssel"). Shown and changed here; nothing is kept
    /// unless the user chose it.
    fn other_keys_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let choice = self.choice(Choice::OtherKeys, window, cx);
        let help = prose(t!("other_keys.kept_help").into_owned())
            .mt(m(PAD_SMALL))
            .debug_selector(|| "ssh-other-keys-help".into());
        let value = div().flex().flex_col().child(choice).child(help);
        let row = block().mt(m(PAD_SMALL)).child(page::form_row(
            label_cell(t!("other_keys.kept_label").into_owned()),
            value,
        ));
        self.push(blocks, row);
    }

    /// The choice of a login and what belongs to the chosen one, for the
    /// target or for the open jump host.
    fn login(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        jump: bool,
        draft: &Draft,
        choosing: Option<bool>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // The target first says which way its login goes ("Anmeldung"):
        // the way the user set up, or a key of Mimir's. The jump host keeps
        // the ways it had.
        if !jump {
            let way = self.choice(Choice::Way, window, cx);
            self.push(blocks, bare_block().mt(m(PAD_SMALL)).child(way));
            let help = match draft.way {
                LoginWay::Configured if self.keeps(false).is_some() => {
                    t!("ssh_keys.way_configured_kept")
                }
                LoginWay::Configured => t!("ssh_keys.way_configured_help"),
                LoginWay::Stored => t!("ssh_keys.way_stored_help"),
                LoginWay::HardwareKey => t!("ssh_keys.way_hardware_key_help"),
                LoginWay::VaultKey => t!("ssh_keys.way_vault_key_help"),
            };
            let help = prose(help.into_owned()).debug_selector(|| "ssh-way-help".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(help));
            if draft.way.with_key() {
                self.login_key_blocks(blocks, draft, window, cx);
                return;
            }
        }
        // A choice starts at the left edge, where its marks are read down
        // the page; what belongs to a field stands in the column of the
        // fields. The logins of OpenSSH under a way of the target are a
        // group of that way: they stand in, behind a hairline, under a
        // small name, so that they are not read as a fifth way.
        let choice = self.choice(Choice::Auth { jump }, window, cx);
        let help = (draft.auth_of(jump) == SshAuth::Agent).then(|| {
            // This login has no field. What it needs instead stands right
            // under the choice.
            let selector = if jump {
                "ssh-jump-auth-help"
            } else {
                "ssh-auth-help"
            };
            prose(t!("ssh.auth_agent_help").into_owned())
                .px(m(PAD))
                .mt(m(PAD_SMALL))
                .debug_selector(move || selector.into())
        });
        if jump {
            self.push(blocks, bare_block().mt(m(PAD_SMALL)).child(choice));
            if let Some(help) = help {
                self.push(blocks, bare_block().child(help));
            }
        } else {
            // Not as wide as the main part: it is stretched to the room
            // its indent leaves.
            let group = div()
                .flex_none()
                .debug_selector(|| "ssh-auth-group".into())
                .mt(m(PAD_SMALL))
                .ml(m(GROUP_INDENT))
                .border_l_1()
                .border_color(rgb(LINE))
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(m(PAD))
                        .debug_selector(|| "ssh-auth-group-name".into())
                        .child(page::column_head(t!("ssh.auth_group").into_owned())),
                )
                .child(choice)
                .children(help);
            self.push(blocks, group);
        }

        match draft.auth_of(jump) {
            SshAuth::Agent => {}
            SshAuth::Key => {
                let path = Input::key_path(jump);
                let field = self.input(path);
                let choose = self.button(
                    Button {
                        stop: Some(Stop::Choose { jump }),
                        act: Act::Choose { jump },
                        selector: if jump {
                            "ssh-jump-choose-key".into()
                        } else {
                            "ssh-choose-key".into()
                        },
                        label: t!("ssh.choose_key").into_owned(),
                        tone: Tone::Plain,
                    },
                    window,
                    cx,
                );
                let row = self.field_block(
                    path,
                    t!("ssh.auth_key").into_owned(),
                    field,
                    Some(choose.into_any_element()),
                );
                self.push(blocks, row);
                if choosing == Some(jump) {
                    let keys = self.key_list(jump, window, cx);
                    self.push(blocks, beside_labels(keys).mt(m(PAD_SMALL)));
                }
                let passphrase = if jump {
                    Input::JumpPassphrase
                } else {
                    Input::Passphrase
                };
                self.plain_field(blocks, passphrase, t!("ssh.passphrase").into_owned());
                self.forget(blocks, jump, draft, window, cx);
            }
            SshAuth::Password => {
                let password = if jump {
                    Input::JumpPassword
                } else {
                    Input::Password
                };
                self.plain_field(blocks, password, t!("ssh.auth_password").into_owned());
                self.forget(blocks, jump, draft, window, cx);
            }
        }
    }

    /// What a way with a key of Mimir's has instead of the fields of a
    /// login (`docs/SPEC.md`, "SSH-Schlüssel"): the keys of its kind to
    /// choose from, with what can be done with the chosen one (its command
    /// into the pane, copied, its public key copied, deleted), a field and
    /// an action for a new key of that kind, and for a key in the vault the
    /// switch that goes ahead although the user's SSH settings forward the
    /// agent, set only after its warning.
    fn login_key_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        draft: &Draft,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let hardware = draft.way == LoginWay::HardwareKey;
        let keys: Vec<SshKeyInfo> = self
            .ssh_keys
            .iter()
            .filter(|key| draft.way.takes(key.kind))
            .cloned()
            .collect();
        // One row of the form named "Key": the keys of this kind, each a
        // choice, with the actions of the chosen one under it; or the line
        // that says there is none yet. What is wrong stands under them.
        let mut list = div()
            .debug_selector(|| "ssh-login-keys".into())
            .flex()
            .flex_col()
            .items_start()
            .gap(m(PAD_SMALL));
        if keys.is_empty() {
            let none = prose(t!("ssh_keys.none_of_kind").into_owned())
                .py(m(ROW_INSET))
                .text_color(rgb(TEXT_FAINT))
                .debug_selector(|| "ssh-login-keys-none".into());
            list = list.child(none);
        }
        for (index, key) in keys.iter().enumerate() {
            let chosen = draft.login_key.as_deref() == Some(key.id.as_str());
            list = list.child(self.login_key_row(index, key, chosen, window, cx));
            if chosen {
                let actions = self.key_actions(index, key, window, cx);
                list = list.child(actions.w_full());
            }
        }
        if let Some(problem) = self.editor.as_ref().and_then(|editor| {
            editor
                .problems
                .iter()
                .find(|problem| problem.field == SshField::LoginKey)
                .copied()
        }) {
            let line = div()
                .debug_selector(|| "ssh-problem-login-key".into())
                .py(m(ROW_INSET))
                .text_color(rgb(TEXT))
                .child(problem_text(problem));
            list = list.child(line);
        }
        let name = label_cell(t!("ssh_keys.key").into_owned())
            .debug_selector(|| "ssh-login-keys-name".into());
        self.push(
            blocks,
            block().mt(m(PAD_SMALL)).child(page::form_row(name, list)),
        );
        // A new key of this way's kind.
        let field = self.input(Input::KeyName);
        let make = self.button(
            Button {
                stop: Some(if hardware {
                    Stop::MakeHardwareKey
                } else {
                    Stop::MakeVaultKey
                }),
                act: Act::MakeKey { hardware },
                selector: if hardware {
                    "ssh-make-hardware-key".into()
                } else {
                    "ssh-make-vault-key".into()
                },
                label: if hardware {
                    t!("ssh_keys.make_hardware").into_owned()
                } else {
                    t!("ssh_keys.make_vault").into_owned()
                },
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        let row = self.field_block(
            Input::KeyName,
            t!("ssh_keys.new_key").into_owned(),
            field,
            Some(make.into_any_element()),
        );
        self.push(blocks, row);
        if let Some((_, said)) = self.key_said.clone().filter(|(id, _)| id.is_empty()) {
            let line = prose(said).debug_selector(|| "ssh-key-said".into());
            self.push(blocks, beside_labels(line));
        }
        if !hardware {
            let asking = self
                .asked
                .as_ref()
                .is_some_and(|asked| asked.question == Question::IgnoreForward);
            let hint = t!("ssh_keys.ignore_forward_help").into_owned();
            self.switch_block(blocks, Switch::IgnoreForward, Some(hint), window, cx);
            if asking {
                let question = self.question_block(
                    Question::IgnoreForward,
                    (
                        "ssh-ignore-forward-question".into(),
                        t!("ssh_keys.ignore_forward_warning").into_owned(),
                    ),
                    (
                        "ssh-ignore-forward-yes".into(),
                        t!("ssh_keys.ignore_forward_yes").into_owned(),
                    ),
                    (
                        "ssh-ignore-forward-no".into(),
                        t!("ssh_keys.ignore_forward_no").into_owned(),
                    ),
                    window,
                    cx,
                );
                self.push(blocks, under_switch(question));
            }
        }
    }

    /// One key a way can take: its mark, its name, its kind and its
    /// fingerprint. A click takes it.
    fn login_key_row(
        &mut self,
        index: usize,
        key: &SshKeyInfo,
        chosen: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let stop = Stop::LoginKey(index);
        let handle = self.stop_handle(stop, cx);
        let act = Act::TakeLoginKey(key.id.clone());
        let clicked = act.clone();
        let selector = format!("ssh-login-key-{index}");
        let name = selector.clone();
        div()
            .id(selector)
            .debug_selector(move || name)
            .track_focus(&handle)
            .key_context(CONTROL_CONTEXT)
            .on_action(cx.listener(move |this, _: &Press, window, cx| {
                this.pressed(Some(stop), act.clone(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.pressed(Some(stop), clicked.clone(), window, cx);
                }),
            )
            .max_w_full()
            .min_h(m(ROW_HEIGHT))
            .px(m(PAD - OUTLINE))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD))
            .border_1()
            .border_color(page::outline(handle.is_focused(window)))
            .rounded(m(RADIUS))
            .cursor_pointer()
            .text_color(rgb(if chosen { TEXT } else { TEXT_MUTED }))
            .hover(|style| style.text_color(rgb(TEXT)))
            .child(choice_mark(chosen))
            .child(div().min_w_0().child(key.name.clone()))
            // Each part takes another line of its own where the row is
            // narrow, and breaks only where it is wider than the row.
            .child(
                div()
                    .min_w_0()
                    .max_w_full()
                    .text_size(m(TEXT_SMALL))
                    .child(key_kind_text(key.kind)),
            )
            .child(
                div()
                    .debug_selector(move || format!("ssh-login-key-fingerprint-{index}"))
                    .min_w_0()
                    .max_w_full()
                    .text_size(m(TEXT_SMALL))
                    .child(key.fingerprint.clone()),
            )
    }

    /// What can be done with a key: its command into the pane (only where
    /// there is a pane), the command and the public key onto the
    /// clipboard, and delete, which asks first and says that the line
    /// stays on the hosts.
    fn key_actions(
        &mut self,
        index: usize,
        key: &SshKeyInfo,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let question = Question::DeleteKey(key.id.clone());
        let asking = self
            .asked
            .as_ref()
            .is_some_and(|asked| asked.question == question);
        if asking {
            // It names the key and says what deleting does; it is read
            // whole, never cut. The keyboard is on Keep.
            let name = key.name.clone();
            return self.question_block(
                question,
                (
                    format!("ssh-key-delete-question-{index}"),
                    t!("ssh_keys.delete_question", name = name).into_owned(),
                ),
                (
                    format!("ssh-key-delete-yes-{index}"),
                    t!("ssh.delete").into_owned(),
                ),
                (
                    format!("ssh-key-delete-no-{index}"),
                    t!("ssh.keep").into_owned(),
                ),
                window,
                cx,
            );
        }
        // The command and the public key only of a key the core held
        // against the vault; of any other one, why there is none.
        let checked = key.command().is_some();
        let mut row = page::beside();
        if self.paste_target && checked {
            row = row.child(self.button(
                Button {
                    stop: Some(Stop::KeyIntoPane(index)),
                    act: Act::KeyIntoPane(key.id.clone()),
                    selector: format!("ssh-key-into-pane-{index}"),
                    label: t!("ssh_keys.into_pane").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            ));
        }
        if checked {
            let command = self.button(
                Button {
                    stop: Some(Stop::KeyCommand(index)),
                    act: Act::CopyKeyCommand(key.id.clone()),
                    selector: format!("ssh-key-command-{index}"),
                    label: t!("ssh_keys.copy_command").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            );
            let public = self.button(
                Button {
                    stop: Some(Stop::KeyPublic(index)),
                    act: Act::CopyPublicKey(key.id.clone()),
                    selector: format!("ssh-key-public-{index}"),
                    label: t!("ssh_keys.copy_public").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            );
            row = row.child(command).child(public);
        }
        let standing = key_standing_text(key.standing).map(|words| {
            div()
                .debug_selector(|| "ssh-key-standing".into())
                .min_w_0()
                .text_color(rgb(TEXT))
                .child(words)
        });
        let delete = self.button(
            Button {
                stop: Some(Stop::KeyDelete(index)),
                act: Act::AskDeleteKey(key.id.clone()),
                selector: format!("ssh-key-delete-{index}"),
                label: t!("ssh.delete").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        let said = self
            .key_said
            .as_ref()
            .filter(|(id, _)| *id == key.id)
            .map(|(_, said)| {
                div()
                    .debug_selector(|| "ssh-key-said".into())
                    .min_w_0()
                    .text_color(rgb(TEXT))
                    .child(said.clone())
            });
        row.children(standing).child(delete).children(said)
    }

    /// Under the field of a secret that is kept: the action that forgets
    /// it, or the question whether to.
    fn forget(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        jump: bool,
        draft: &Draft,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kept) = self.keeps(jump) else {
            return;
        };
        let prefix = if jump {
            "ssh-jump-forget"
        } else {
            "ssh-forget"
        };
        // Said before the save: another host, user or port is another
        // login, and what is kept was the old one's.
        if self.forgets_on_save(jump, cx) {
            let selector = format!("{prefix}s-on-save");
            let said = div()
                .debug_selector(move || selector.clone())
                .child(page::note(t!("ssh.forgotten_on_save").into_owned()));
            self.push(blocks, beside_labels(said).mt(m(PAD_SMALL)));
        }
        let question = Question::Forget {
            id: draft.id.clone(),
            jump,
        };
        let asking = self
            .asked
            .as_ref()
            .is_some_and(|asked| asked.question == question);
        let row = if asking {
            self.question(
                question,
                t!("ssh.forget_question").into_owned(),
                (format!("{prefix}-yes"), t!("ssh.forget").into_owned()),
                (format!("{prefix}-no"), t!("ssh.keep").into_owned()),
                window,
                cx,
            )
        } else {
            let label = if kept == SshAuth::Key {
                t!("ssh.forget_passphrase").into_owned()
            } else {
                t!("ssh.forget_password").into_owned()
            };
            div().flex().child(self.button(
                Button {
                    stop: Some(Stop::Forget { jump }),
                    act: Act::AskForget { jump },
                    selector: prefix.into(),
                    label,
                    tone: Tone::Plain,
                },
                window,
                cx,
            ))
        };
        self.push(blocks, beside_labels(row).mt(m(PAD_SMALL)));
    }

    /// The first question of the form: what the profile is for, two short
    /// names in a row, with what is wrong with the answer right under it.
    /// What the kinds mean, and that a profile from before them behaves as
    /// before, are notes: so the form stands the same in every width.
    fn purpose_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.section(blocks, t!("ssh.section_purpose").into_owned());
        let choice = self.choice(Choice::Purpose, window, cx);
        self.push(blocks, bare_block().mt(m(PAD_SMALL)).child(choice));
        if let Some(problem) = self.purpose_problem() {
            let line = div()
                .debug_selector(|| "ssh-problem-purpose".into())
                .py(m(ROW_INSET))
                .text_color(rgb(TEXT))
                .child(problem_text(problem));
            self.push(blocks, block().child(line));
        }
    }

    fn switch_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        switch: Switch,
        hint: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // A switch starts at the left edge, as a choice does.
        let switch = self.switch(switch, hint, window, cx);
        self.push(blocks, bare_block().mt(m(PAD_SMALL)).child(switch));
    }

    /// Where the secrets of the profile are kept: the switch for the
    /// system's keyring where this run reaches one (or the profile names
    /// it already), else one line that says why there is no choice. Only
    /// where the profile keeps a secret: a profile that logs in without
    /// one (the agent, a key of Mimir's) has nothing to keep anywhere.
    fn keyring_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        draft: &Draft,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let names_it = draft.secret_source.as_deref() == Some(KEYRING);
        if !names_it && !draft.keeps_secret() {
            return;
        }
        if self.keyring || names_it {
            let hint = if self.keyring {
                t!("ssh.keyring_help").into_owned()
            } else {
                t!("ssh.keyring_named_but_missing").into_owned()
            };
            self.switch_block(blocks, Switch::Keyring, Some(hint), window, cx);
            return;
        }
        let why = prose(t!("ssh.keyring_missing").into_owned())
            .text_color(rgb(TEXT_MUTED))
            .debug_selector(|| "ssh-keyring-missing".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(why));
    }

    /// Under the login of a saved profile: "Test connection" with what it
    /// does (`docs/SPEC.md`, "Verbindung testen"). It takes the profile as
    /// it is saved, so it stands only while nothing is changed; otherwise a
    /// line says to save first. A new profile has no test. "Duplicate"
    /// acts on the whole profile and stands in the band
    /// ([`Self::save_actions`]).
    fn check_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        draft: &Draft,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if draft.id.is_empty() {
            return;
        }
        if self.has_unsaved_changes(cx) {
            let hint = prose(t!("ssh.check_save_first").into_owned())
                .text_color(rgb(TEXT_FAINT))
                .debug_selector(|| "ssh-check-save-first".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(hint));
            return;
        }
        let test = self.button(
            Button {
                stop: Some(Stop::Test),
                act: Act::Test(draft.id.clone()),
                selector: "ssh-test".into(),
                label: t!("ssh.test").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        let row = page::beside().child(test).child(
            prose(t!("ssh.test_help").into_owned())
                .min_w_0()
                .text_color(rgb(TEXT_MUTED))
                .debug_selector(|| "ssh-test-help".into()),
        );
        self.push(
            blocks,
            block()
                .mt(m(PAD_SMALL))
                .debug_selector(|| "ssh-check".into())
                .child(row),
        );
    }

    /// Under the band of a copy that is not saved yet: whose copy it is,
    /// and that the kept passwords and passphrases did not come along.
    fn copy_notice(&self, cx: &Context<Self>) -> Option<Div> {
        let words = self.copy_words()?;
        let close = closing::control(
            "ssh-copy-notice-close".to_owned(),
            cx.listener(|this, _, _, cx| {
                this.close_said(cx);
            }),
        );
        Some(
            div()
                .debug_selector(|| "ssh-copy-notice".into())
                .flex_none()
                .px(m(PAD))
                .py(m(PAD_SMALL))
                .border_b_1()
                .border_color(rgb(LINE))
                .text_color(rgb(TEXT))
                .child(closing::row(words, close)),
        )
    }

    fn copy_words(&self) -> Option<String> {
        let editor = self.editor.as_ref().filter(|editor| !editor.copy_read)?;
        let name = editor.copy_of.as_ref()?;
        Some(t!("ssh.copy_notice", name = name).into_owned())
    }

    /// The user closes what is said under the band: the refusal, else whose
    /// copy this is. The form stays as it is. `false` if nothing is said.
    fn close_said(&mut self, cx: &mut Context<Self>) -> bool {
        let refusal = self.said_of_refusal();
        let refused = !refusal.is_empty();
        let words = if refused {
            refusal.join(" ")
        } else if let Some(words) = self.copy_words() {
            words
        } else {
            return false;
        };
        if let Some(editor) = &mut self.editor {
            if refused {
                editor.refused = false;
            } else {
                editor.copy_read = true;
            }
        }
        closing::keep(words, cx);
        cx.notify();
        true
    }

    /// The key: closes the message of the page, or leaves the key to the
    /// window.
    fn close_message(&mut self, _: &CloseMessage, _: &mut Window, cx: &mut Context<Self>) {
        if !self.close_said(cx) {
            cx.propagate();
        }
    }

    /// The switch for the hooks of the host, with what it does in one
    /// sentence, and for a saved profile the way to set them up on the
    /// host now: the page "Hooks" shows first what would be written.
    fn hooks_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        draft: &Draft,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.section(blocks, t!("ssh.section_hooks").into_owned());
        if draft.purpose == Some(SshPurpose::Server) {
            // A server reports no hooks: the switch stands off, and the
            // sentence says why. Nothing to set up.
            self.switch_block(blocks, Switch::Hooks, None, window, cx);
            let fixed = prose(t!("ssh.hooks_fixed_server").into_owned())
                .text_color(rgb(TEXT_MUTED))
                .debug_selector(|| "ssh-hooks-fixed".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(fixed));
            return;
        }
        let help = t!(
            "ssh.hooks_help",
            directory = mimir_core::remote_hooks::remote_directory()
        )
        .into_owned();
        self.switch_block(blocks, Switch::Hooks, Some(help), window, cx);
        if draft.id.is_empty() {
            let hint = prose(t!("ssh.hooks_save_first").into_owned())
                .text_color(rgb(TEXT_FAINT))
                .debug_selector(|| "ssh-hooks-save-first".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(hint));
            self.check_switch_block(blocks, draft, window, cx);
            return;
        }
        let set_up = self.button(
            Button {
                stop: Some(Stop::SetUpHooks),
                act: Act::SetUpHooks(draft.id.clone()),
                selector: "ssh-hooks-set-up".into(),
                label: t!("ssh.hooks_set_up").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        // The sentence beside the action goes under it, whole, where the
        // row has no room for both.
        let row = page::beside().child(set_up).child(
            prose(t!("ssh.hooks_set_up_help").into_owned())
                .min_w_0()
                .text_color(rgb(TEXT_MUTED))
                .debug_selector(|| "ssh-hooks-set-up-help".into()),
        );
        self.push(blocks, block().mt(m(PAD_SMALL)).child(row));
        self.check_switch_block(blocks, draft, window, cx);
    }

    /// The switch "check as well", after the way to set the hooks up (so
    /// that the keyboard reaches that first), with what it does and that
    /// it is a guard rail, not a wall. It can be used only while the hooks
    /// report: checking goes their way.
    fn check_switch_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        draft: &Draft,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let help = if draft.hooks {
            t!("ssh.hooks_check_help").into_owned()
        } else {
            t!("ssh.hooks_check_needs_hooks").into_owned()
        };
        self.switch_block(blocks, Switch::HooksCheck, Some(help), window, cx);
        // What the agents are decides what the hook answers while Mimir
        // cannot be reached ("Wenn Mimir fehlt").
        let help = t!(
            "ssh.autonomous_help",
            directory = mimir_core::remote_hooks::remote_directory()
        )
        .into_owned();
        self.switch_block(blocks, Switch::Autonomous, Some(help), window, cx);
        // Beside what the agents are, because that decides what a bar does
        // where nobody is there to answer. Shown once the hooks check.
        if self.is_on(Switch::HooksCheck) {
            let help = t!("ssh.hooks_only_bar_help").into_owned();
            self.switch_block(blocks, Switch::OnlyBar, Some(help), window, cx);
            if self.is_on(Switch::OnlyBar) {
                self.bar_choice_blocks(blocks, draft, window, cx);
            }
        }
        // The record of the agents ("Aufzeichnung der Agenten"): what was
        // done by default; prompts and answers only after the question
        // with the warning, as the page Hooks asks it.
        let help = t!("ssh.record_help").into_owned();
        self.switch_block(blocks, Switch::Record, Some(help), window, cx);
        let help = if draft.hooks_record == RecordLevel::Off {
            t!("ssh.record_prompts_needs_record").into_owned()
        } else {
            t!("ssh.record_prompts_warning").into_owned()
        };
        self.switch_block(blocks, Switch::RecordPrompts, Some(help), window, cx);
        let asking = self
            .asked
            .as_ref()
            .is_some_and(|asked| asked.question == Question::RecordPrompts);
        if asking {
            let question = self.question_block(
                Question::RecordPrompts,
                (
                    "ssh-record-prompts-question".into(),
                    t!("ssh.record_prompts_question").into_owned(),
                ),
                (
                    "ssh-record-prompts-yes".into(),
                    t!("ssh.record_prompts_yes").into_owned(),
                ),
                (
                    "ssh-record-prompts-no".into(),
                    t!("ssh.record_prompts_no").into_owned(),
                ),
                window,
                cx,
            );
            self.push(blocks, under_switch(question));
        }
    }

    /// One port forward: where it listens here, where it leads, and in the
    /// list of all the profile it belongs to; then "End". `index` is its
    /// place among all forwards, which names it for tests.
    fn forward_row(
        &mut self,
        index: usize,
        forward: &PortForward,
        with_profile: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // Numbers, a host and the user's name of the profile: data, no
        // words of the page.
        let mut words = format!(
            "{FORWARD_BIND}:{} \u{2192} {}:{}",
            forward.local_port, forward.remote_host, forward.remote_port
        );
        if with_profile {
            let label = self
                .profiles
                .iter()
                .find(|profile| profile.id == forward.profile)
                .map(SshProfile::label)
                .unwrap_or_default();
            if !label.is_empty() {
                words.push_str(" \u{b7} ");
                words.push_str(&label);
            }
        }
        let end = self.button(
            Button {
                stop: Some(Stop::EndForward(index)),
                act: Act::EndForward {
                    profile: forward.profile.clone(),
                    local_port: forward.local_port,
                },
                selector: format!("ssh-forward-end-{index}"),
                label: t!("ssh.forward_end").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        block()
            .mt(m(PAD_SMALL))
            .debug_selector(move || format!("ssh-forward-{index}"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD))
            .child(div().min_w_0().text_color(rgb(TEXT)).child(words))
            .child(end)
    }

    /// Every port forward that stands, under the list of profiles, or a
    /// line that says there is none.
    fn forward_list_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.section(blocks, t!("ssh.section_forwards").into_owned());
        if self.forwards.is_empty() {
            let none = prose(t!("ssh.forwards_none").into_owned())
                .text_color(rgb(TEXT_FAINT))
                .debug_selector(|| "ssh-forwards-none".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(none));
            return;
        }
        let forwards = self.forwards.clone();
        for (index, forward) in forwards.iter().enumerate() {
            let row = self.forward_row(index, forward, true, window, cx);
            self.push(blocks, row);
        }
    }

    /// The forwards of the profile in the editor, the two fields for a new
    /// one and "Forward"; for a profile that is not saved yet only a line
    /// that says it has to be.
    fn forward_editor_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        draft: &Draft,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.section(blocks, t!("ssh.section_forwards").into_owned());
        if draft.id.is_empty() {
            let hint = prose(t!("ssh.forward_save_first").into_owned())
                .text_color(rgb(TEXT_FAINT))
                .debug_selector(|| "ssh-forward-save-first".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(hint));
            return;
        }
        let forwards = self.forwards.clone();
        for (index, forward) in forwards.iter().enumerate() {
            if forward.profile == draft.id {
                let row = self.forward_row(index, forward, false, window, cx);
                self.push(blocks, row);
            }
        }
        self.plain_field(
            blocks,
            Input::ForwardLocal,
            t!("ssh.forward_local").into_owned(),
        );
        self.plain_field(
            blocks,
            Input::ForwardRemote,
            t!("ssh.forward_remote").into_owned(),
        );
        let add = self.button(
            Button {
                stop: Some(Stop::AddForward),
                act: Act::AddForward,
                selector: "ssh-forward-add".into(),
                label: t!("ssh.forward_add").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        let row = page::beside().child(add).child(
            prose(t!("ssh.forward_help").into_owned())
                .min_w_0()
                .text_color(rgb(TEXT_MUTED)),
        );
        self.push(blocks, beside_labels(row).mt(m(PAD_SMALL)));
        if let Some(problem) = self.forward_problem {
            // Told by its place and its words, as the problem of a field.
            let line = div()
                .debug_selector(|| "ssh-forward-problem".into())
                .py(m(ROW_INSET))
                .text_color(rgb(TEXT))
                .child(forward_problem_text(problem));
            self.push(blocks, beside_labels(line));
        }
    }

    /// The start of a group of the editor: its name under a bright rule.
    fn section(&mut self, blocks: &mut Vec<AnyElement>, title: String) {
        self.layout.section(title.clone(), blocks.len());
        let section = page::section(title);
        // The first group stands right under the band, as the names of the
        // columns do in the list: with the room of the main part's edge it
        // has what its rule needs to stand clear of the line above.
        let section = if blocks.is_empty() {
            section.mt(m(crate::page_parts::FIRST_SECTION_GAP - PAD))
        } else {
            section
        };
        self.push(blocks, block().child(section));
    }

    /// Save and Cancel for the band, or in their place the question whether
    /// to discard.
    fn save_actions(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let saving = self.editor.as_ref().is_some_and(|editor| editor.saving);
        let asking = self
            .asked
            .as_ref()
            .is_some_and(|asked| asked.question == Question::Discard);
        if asking {
            let question = self.question(
                Question::Discard,
                t!("ssh.discard_question").into_owned(),
                ("ssh-discard".into(), t!("ssh.discard").into_owned()),
                (
                    "ssh-keep-editing".into(),
                    t!("ssh.keep_editing").into_owned(),
                ),
                window,
                cx,
            );
            return vec![question.into_any_element()];
        }
        // While the owner has not answered, Save says so and sends nothing
        // a second time. It stays a stop, so that the keyboard has a place
        // to be in the meantime.
        let save = if saving {
            Button {
                stop: Some(Stop::Save),
                act: Act::Save,
                selector: "ssh-saving".into(),
                label: t!("ssh.saving").into_owned(),
                tone: Tone::Plain,
            }
        } else {
            Button {
                stop: Some(Stop::Save),
                act: Act::Save,
                selector: "ssh-save".into(),
                label: t!("ssh.save").into_owned(),
                tone: Tone::Primary,
            }
        };
        let save = self.button(save, window, cx);
        let cancel = self.button(
            Button {
                stop: Some(Stop::Cancel),
                act: Act::Cancel,
                selector: "ssh-cancel".into(),
                label: t!("ssh.cancel").into_owned(),
                tone: Tone::Plain,
            },
            window,
            cx,
        );
        let mut actions = vec![save.into_any_element(), cancel.into_any_element()];
        // "Duplicate" (`docs/SPEC.md`, "Profil duplizieren") acts on the
        // whole profile as it is saved: only for a saved profile without
        // unsaved changes, and not while Save is on its way.
        let duplicable = self
            .editor
            .as_ref()
            .is_some_and(|editor| !editor.draft.id.is_empty());
        if duplicable && !saving && !self.has_unsaved_changes(cx) {
            let duplicate = self.button(
                Button {
                    stop: Some(Stop::Duplicate),
                    act: Act::Duplicate,
                    selector: "ssh-duplicate".into(),
                    label: t!("ssh.duplicate").into_owned(),
                    tone: Tone::Plain,
                },
                window,
                cx,
            );
            actions.push(duplicate.into_any_element());
        }
        actions
    }

    /// What a refused Save has to say and no field on the page shows. It
    /// stands right under the band, where Save is, and does not scroll:
    /// whatever part of the form is in view, it is read.
    fn refusal(&self, cx: &Context<Self>) -> Option<Div> {
        let notes = self.said_of_refusal();
        if notes.is_empty() {
            return None;
        }
        let close = closing::control(
            "ssh-not-saved-close".to_owned(),
            cx.listener(|this, _, _, cx| {
                this.close_said(cx);
            }),
        );
        Some(
            div()
                .debug_selector(|| "ssh-not-saved".into())
                .flex_none()
                .px(m(PAD))
                .py(m(PAD_SMALL))
                .flex()
                .items_start()
                .gap(m(PAD))
                .border_b_1()
                .border_color(rgb(LINE))
                .text_color(rgb(TEXT))
                // The mark of what failed, and words as bright as text
                // that is read: no colour.
                .child(div().flex_none().child(AgentState::Failed.mark()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .children(notes.into_iter().map(|note| div().child(note))),
                )
                .child(close),
        )
    }

    fn said_of_refusal(&self) -> Vec<String> {
        self.editor
            .as_ref()
            .map(|editor| self.refusal_notes(editor))
            .unwrap_or_default()
    }

    /// What the page says under the band about a refusal that no field on
    /// the page shows: that the profile was not saved, and every problem of
    /// a field that is not there. Empty if the fields say it all.
    fn refusal_notes(&self, editor: &Editor) -> Vec<String> {
        if !editor.refused {
            return Vec::new();
        }
        let hidden: Vec<String> = editor
            .problems
            .iter()
            // What the profile is for has its problem at its choice.
            .filter(|problem| {
                Input::of(problem.field).is_some() && self.input_showing(problem.field).is_none()
            })
            .map(|problem| Self::hidden_problem_text(*problem))
            .collect();
        if hidden.is_empty() && !editor.problems.is_empty() {
            return Vec::new();
        }
        let mut notes = vec![t!("ssh.not_saved").into_owned()];
        notes.extend(hidden);
        notes
    }

    /// The editor: in the band what is edited, Save and Cancel; in the main
    /// part the fields of one profile in their groups; and the notes about
    /// what the choices mean. `None` while the list is shown.
    fn edit(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Parts> {
        let editor = self.editor.as_ref()?;
        let draft = editor.draft.clone();
        let choosing = editor.choosing;
        let title = if draft.id.is_empty() {
            match &editor.copy_of {
                Some(name) => t!("ssh.copy_title", name = name).into_owned(),
                None => t!("ssh.new").into_owned(),
            }
        } else {
            // The profile as it is saved: the name in the band does not
            // change while its field is typed in.
            let name = editor.opened.label();
            t!("ssh.edit_named", name = name).into_owned()
        };

        let actions = self.save_actions(window, cx);
        let band = self.band(title, actions, window, cx);
        let notice = self.refusal(cx).or_else(|| self.copy_notice(cx));

        self.purpose_blocks(blocks, window, cx);

        self.section(blocks, t!("ssh.section_where").into_owned());
        self.plain_field(blocks, Input::Name, t!("ssh.name").into_owned());
        self.plain_field(blocks, Input::Host, t!("ssh.host").into_owned());
        self.plain_field(blocks, Input::Port, t!("ssh.port").into_owned());
        self.plain_field(blocks, Input::User, t!("ssh.user").into_owned());

        self.section(blocks, t!("ssh.section_login").into_owned());
        self.login(blocks, false, &draft, choosing, window, cx);
        if draft.asks_about_keys() {
            self.other_keys_block(blocks, window, cx);
        }
        self.keyring_block(blocks, &draft, window, cx);
        self.check_blocks(blocks, &draft, window, cx);

        self.section(blocks, t!("ssh.section_jump").into_owned());
        self.switch_block(blocks, Switch::Jump, None, window, cx);
        if draft.jump {
            self.hop_blocks(blocks, &draft, choosing, window, cx);
        }

        self.section(blocks, t!("ssh.section_session").into_owned());
        self.switch_block(blocks, Switch::Tmux, None, window, cx);
        self.switch_block(blocks, Switch::AgentHost, None, window, cx);
        // Where the kind decides the search for agents, the sentence says
        // so under the switch.
        let fixed = match draft.purpose {
            Some(SshPurpose::Server) => Some(t!("ssh.agents_fixed_server").into_owned()),
            Some(SshPurpose::AgentHost) => Some(t!("ssh.agents_fixed_agent_host").into_owned()),
            None => None,
        };
        if let Some(fixed) = fixed {
            let fixed = prose(fixed)
                .text_color(rgb(TEXT_MUTED))
                .pl(m(PAD + SWITCH_WIDTH + PAD))
                .debug_selector(|| "ssh-agents-fixed".into());
            self.push(blocks, bare_block().child(fixed));
        }
        self.switch_block(blocks, Switch::ClipboardWrite, None, window, cx);
        if self.is_available(Switch::ReviewSet) {
            let help = t!("ssh.review_set_help").into_owned();
            self.switch_block(blocks, Switch::ReviewSet, Some(help), window, cx);
            self.own_set_blocks(blocks, &draft, window, cx);
        }

        self.hooks_blocks(blocks, &draft, window, cx);

        self.forward_editor_blocks(blocks, &draft, window, cx);

        self.section(blocks, t!("ssh.section_shell").into_owned());
        let shell = self.choice(Choice::Shell, window, cx);
        self.push(blocks, bare_block().mt(m(PAD_SMALL)).child(shell));
        if draft.shell == SshShell::Own {
            self.plain_field(
                blocks,
                Input::ShellSettings,
                t!("ssh.shell_settings").into_owned(),
            );
        }

        // What a choice means stands in the notes, under the words of that
        // choice, in the order of the page.
        let mut notes = Vec::new();
        // A profile from before the kinds is told quietly that it behaves
        // as before, first, beside the choice it is about.
        if draft.purpose.is_none() && !draft.id.is_empty() {
            let invitation = note(
                t!("ssh.choose_kind").into_owned(),
                t!("ssh.purpose_not_chosen").into_owned(),
            );
            notes.push(invitation.debug_selector(|| "ssh-purpose-not-chosen".into()));
        }
        notes.extend([
            note(
                t!("ssh.section_purpose").into_owned(),
                t!("ssh.purpose_help").into_owned(),
            ),
            session_note(Switch::Tmux.label()),
            note(
                Switch::ClipboardWrite.label(),
                t!("ssh.clipboard_help").into_owned(),
            ),
            note(
                t!("ssh.shell_own").into_owned(),
                t!("ssh.shell_own_help").into_owned(),
            ),
        ]);
        Some(Parts {
            band,
            notice,
            notes,
        })
    }

    /// Puts the notes where the window has room for them: into the rail
    /// beside the main part, or under the content as the last block of the
    /// main part. Gives back what stands beside the main part.
    fn place_notes(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        notes: Vec<Div>,
        window: &Window,
    ) -> Vec<AnyElement> {
        if !self.layout.step(window).notes_beside() {
            let below = block()
                .debug_selector(|| "ssh-notes".into())
                .mt(m(3. * PAD))
                .flex()
                .flex_col()
                .gap(m(PAD))
                .child(page::rule())
                .children(notes.into_iter().map(|note| note.max_w(m(PROSE_WIDTH))));
            self.push(blocks, below);
            return Vec::new();
        }
        // The kit draws the hairline of the rail as its border, and a
        // border is painted as a rectangle as large as its element: the
        // whole rail, on every key press. Here the line is an element of
        // its own, one pixel wide, and the border of the rail does not
        // show.
        let line = div().w(px(GAP)).flex_none().h_full().bg(rgb(LINE));
        let rail = page::rail("ssh-rail")
            .debug_selector(|| "ssh-notes".into())
            .border_color(transparent_black())
            .children(notes);
        vec![line.into_any_element(), rail.into_any_element()]
    }
}

/// A block of the main part: as wide as the main part, and never squeezed
/// when the content is taller than the window. The main part scrolls to
/// such blocks.
fn bare_block() -> Div {
    div().flex_none().w_full()
}

/// A block whose content keeps away from the edges of the main part.
fn block() -> Div {
    bare_block().px(m(PAD))
}

/// A cell of the list: as wide as its column and a row high. Its text
/// takes as many lines as it needs, and the gutter to the next column is
/// part of the cell.
fn list_cell(width: f32) -> Div {
    page::cell(width).py(m(ROW_INSET)).pr(m(INDENT))
}

/// The names of the columns above the list. They are set as a row is set,
/// so that every name stands over its column, also where a narrow window
/// breaks the rows into lines.
fn list_head(heads: [String; 4], columns: Columns) -> Div {
    let [name, address, login, session] = heads;
    let head = |selector: &'static str, width: f32, text: String| {
        page::cell(width)
            .debug_selector(move || selector.into())
            .child(page::column_head(text))
    };
    bare_block()
        .px(m(PAD))
        .flex()
        .flex_wrap()
        .child(head("ssh-head-name", columns.name, name))
        .child(head("ssh-head-address", columns.address, address))
        .child(head("ssh-head-login", columns.login, login))
        .child(head("ssh-head-session", columns.session, session))
}

/// A note: its name, and under it the sentences that explain.
fn note(title: String, text: String) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(m(PAD_SMALL))
        .child(page::note_title(title))
        .child(page::note(text))
}

/// The note about sessions that are kept in tmux, under the words the page
/// has for them where the note stands: those of the list, or those of the
/// switch in the editor.
fn session_note(title: String) -> Div {
    let sentences = [
        t!("ssh.tmux_help").into_owned(),
        t!("ssh.note_session").into_owned(),
        t!("ssh.note_without_tmux").into_owned(),
    ];
    note(title, sentences.join(" "))
}

/// The name of a field, in the first column of the editor.
fn label_cell(label: String) -> Div {
    div()
        .w(m(LABEL_COLUMN))
        .flex_none()
        .py(m(ROW_INSET))
        .child(label)
}

/// A block with something in the second column of the editor, where the
/// fields are, and nothing before it: a row of the form without a name.
/// Where the window is too narrow for the column of the names and the
/// value beside it, the content takes the whole width, as the value of a
/// named row does.
fn beside_labels(content: impl IntoElement) -> Div {
    block().child(page::form_row(
        div().w(m(LABEL_COLUMN)),
        div().flex().flex_col().child(content),
    ))
}

/// A block under a switch whose content starts where the words of the
/// switch start, as its hint does.
fn under_switch(content: impl IntoElement) -> Div {
    bare_block()
        .mt(m(PAD_SMALL))
        .pl(m(PAD + SWITCH_WIDTH + PAD))
        .pr(m(PAD))
        .child(content)
}

/// A sentence in the main part that is needed where it stands, in the
/// typeface of prose.
fn prose(text: String) -> Div {
    div()
        .max_w(m(PROSE_WIDTH))
        .font_family(PROSE_FONT)
        .text_size(m(PROSE_SIZE))
        .line_height(m(PROSE_LINE))
        .child(text)
}

/// The mark of an option: a frame, filled in the middle if it is the
/// chosen one.
fn choice_mark(on: bool) -> Div {
    div()
        .size(m(MARK_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(rgb(if on { TEXT } else { TEXT_MUTED }))
        .rounded(m(RADIUS))
        .when(on, |mark| {
            mark.child(div().size(m(MARK_SIZE - 6.)).bg(rgb(TEXT)))
        })
}

/// The mark of a switch: a track with a knob, on the left and hollow while
/// it is off, on the right and filled while it is on. The state is told by
/// place and shape, not by a colour.
fn switch_mark(on: bool, available: bool) -> Div {
    let colour = match (available, on) {
        (false, _) => LINE,
        (true, false) => TEXT_MUTED,
        (true, true) => TEXT,
    };
    let knob = div()
        .w(m(KNOB_WIDTH))
        .h(m(SWITCH_HEIGHT - 4.))
        .flex_none()
        .border_1()
        .border_color(rgb(colour))
        .when(on, |knob| knob.bg(rgb(colour)));
    let track = div()
        .w(m(SWITCH_WIDTH))
        .h(m(SWITCH_HEIGHT))
        .flex_none()
        .p(px(1.))
        .flex()
        .items_center()
        .border_1()
        .border_color(rgb(colour))
        .rounded(m(RADIUS));
    if on {
        track.justify_end().child(knob)
    } else {
        track.justify_start().child(knob)
    }
}

/// The last part of a path.
fn file_name(path: &str) -> String {
    path.rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or(path)
        .to_owned()
}

impl Focusable for SshPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SshPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle_question(window);
        self.order.clear();
        self.place.clear();
        self.placed = 0;
        self.layout.begin();

        let mut blocks = Vec::new();
        let parts = match self.edit(&mut blocks, window, cx) {
            Some(parts) => parts,
            None => self.list(&mut blocks, window, cx),
        };
        let Parts {
            band,
            notice,
            notes,
        } = parts;
        let beside = self.place_notes(&mut blocks, notes, window);
        self.settle_keyboard(window, cx);

        // The main part scrolls, and its blocks are its only children: the
        // scroll handle counts them the way `place` does. It takes the room
        // there is, up to the width a row can be read across, and sets no
        // background: see the module documentation.
        let step = self.layout.step(window);
        let bar = self
            .layout
            .has_sections()
            .then(|| page_layout::section_bar("ssh-section-bar", &self.layout, cx));
        let main = page_layout::main_part("ssh-main", &self.scroll, page::MAIN_MAX_WIDTH)
            .p(m(PAD))
            .children(blocks);
        // Below the band: the main part and, in a wide window, the rail.
        let body = page_layout::body(main, beside);
        page_layout::with_keys(div(), cx)
            .id("ssh-page")
            .debug_selector(|| "ssh-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::close_message))
            .on_action(cx.listener(Self::next))
            .capture_action(cx.listener(Self::field_cancelled))
            .capture_action(cx.listener(Self::field_submitted))
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                // A click beside the fields and buttons leaves the keyboard
                // where it is.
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
            .children(notice)
            .children(bar)
            .child(body)
            .child(self.layout.measure(step, cx))
    }
}
