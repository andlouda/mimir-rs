//! Mimir as the password helper of `ssh` (`docs/SPEC.md`, "Gespeichertes
//! Passwort oder Passphrase"): a profile with a password or a passphrase in
//! the vault logs in with the system's `ssh`, and `ssh` gets the secret from
//! Mimir instead of from the user.
//!
//! # The way of a secret
//!
//! 1. The core starts the `ssh` that makes the shared connection of a host
//!    with `SSH_ASKPASS` set to the program `mimir`, `SSH_ASKPASS_REQUIRE`
//!    set to `force`, and the path of this socket and a one-time token in
//!    its environment ([`Ticket::environment`]); nowhere else, never on a
//!    command line. The token is good for this one step and is gone when it
//!    ends ([`Ticket`] is dropped).
//! 2. `ssh` starts `mimir` with its question as the one argument. `mimir`
//!    sees the token in its environment and is the helper and nothing else
//!    ([`helper_if_asked`]): it sends token and question to the socket
//!    ([`ask_core`]).
//! 3. The core answers only a process of this user that descends from the
//!    `ssh` the token was given to, and only a question it recognises as the
//!    one `ssh` itself asks for the password or the passphrase of this
//!    profile and its host ([`recognise`]). On a way with jump hosts every
//!    hop has an `ssh` of its own, one started by the other: a secret goes
//!    only to the `ssh` of the hop it is kept for, told by its place in that
//!    line of processes ([`Hop::away`]), so that no words of a question can
//!    fetch the secret of another hop. Each secret is given once per
//!    token. A locked vault is said to the window (`Event::LoginWantsVault`)
//!    and waited for; nothing else is tried. Every secret given or withheld
//!    is in the audit log first ([`LOG_DIRECTORY`]), with the profile and the
//!    pane, never with the secret or the question. A lock of the vault,
//!    whoever locks it, ends every login under way: its token is good for
//!    nothing after it (`crate::secrets::Vault::tell_on_lock`).
//! 4. Whatever the core does not answer, the helper asks in the pane, as
//!    `ssh` would have: the question of a host key, a PIN, a question it
//!    does not know, the second question after a wrong secret. It never
//!    answers such a question itself.
//!
//! The secret is only ever in memory that is wiped when it is let go:
//! between the vault and the socket here, and between the socket and the
//! standard output of the helper. The helper allows no core dump and no
//! reading of its memory by other processes of the user.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use mimir_proto::control::RefusalCode;
use mimir_proto::ssh::MAX_JUMP_SLOT;
use mimir_proto::{Event, PaneId, SecretSlot};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::OwnedReadHalf;
use tokio::net::UnixListener;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;
use zeroize::Zeroizing;

use crate::access_server::remove_socket;
use crate::audit::change::{BegunAside, Intent, UsersChange};
use crate::audit::{AuditEntry, AuditLog, AuditOutcome, AuditSink, LOGIN, LOGIN_CLIENT};
use crate::handed_key::{KeyPlace, Watches};
use crate::harden::Hardened;
use crate::hook_server::{now_ms, HookError, ACCEPT_PAUSE};
use crate::keyring::Asking;
use crate::lineage::{self, ProcessId};
use crate::secrets::{SecretError, SecretId, SecretSource, Vault, VaultState};

/// The variable with the path of the socket, in the environment of `ssh`.
pub const SOCKET_VARIABLE: &str = "MIMIR_ASKPASS_SOCKET";
/// The variable with the one-time token, in the environment of `ssh`. With
/// it in its environment the program `mimir` is the helper.
pub const TOKEN_VARIABLE: &str = "MIMIR_ASKPASS_TOKEN";
/// The directory below the audit directory with the log of the logins.
pub const LOG_DIRECTORY: &str = "logins";
/// How long a login waits for the user to open a locked vault.
pub const UNLOCK_PATIENCE: Duration = Duration::from_secs(120);
/// The most bytes of a secret `ssh` takes whole from its helper: it reads
/// 1023 and cuts at the first line break.
pub const MAX_SECRET_BYTES: usize = 1023;
/// How many hexadecimal digits a token has: 256 bits.
pub const TOKEN_LENGTH: usize = 64;
/// The longest path of a key `ssh` writes whole into its question
/// (`%.100s`).
const MAX_KEY_IN_QUESTION: usize = 100;
/// The longest line of a helper: a token and a question of `ssh` as JSON.
const MAX_LINE: usize = 16 << 10;
/// Helpers served at once. A further one is closed at once: its question
/// goes to the pane.
const MAX_CONNECTIONS: usize = 8;
/// How long a helper may take for its line.
const READ_PATIENCE: Duration = Duration::from_secs(2);
/// How long a helper may take to take its answer.
const WRITE_PATIENCE: Duration = Duration::from_secs(2);
/// How often a login that waits for the vault looks whether it is open.
const VAULT_LOOK: Duration = Duration::from_millis(100);
/// How long the helper waits for the core: longer than any login waits for
/// the vault.
const HELPER_PATIENCE: Duration = Duration::from_secs(150);
/// What the core answers: the secret follows, or the question goes to the
/// pane.
const GIVE: u8 = b'S';
const PANE: &[u8] = b"P\n";

/// The name of that socket in the runtime directory of its instance.
pub const SOCKET_NAME: &str = "askpass.sock";

/// Where the socket of the running Mimir is:
/// `$XDG_RUNTIME_DIR/mimir-rs/askpass.sock`, beside the control socket.
/// `None` without an absolute `XDG_RUNTIME_DIR`.
pub fn socket_path(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    Some(
        crate::instance::current()
            .runtime(variable)?
            .join(SOCKET_NAME),
    )
}

/// The name under which the vault keeps a secret of a profile:
/// `ssh/<profile>/login`, `ssh/<profile>/jump`, or `ssh/<profile>/jump2` and
/// so on for the further places of jump hosts. `None` if this cannot be the
/// id of a profile (32 characters of 0-9 and a-f), or for a place there is
/// not.
pub fn secret_id(profile: &str, slot: SecretSlot) -> Option<SecretId> {
    let slot = match slot {
        SecretSlot::Login => "login".to_owned(),
        SecretSlot::Jump => "jump".to_owned(),
        SecretSlot::Hop(slot @ 2..=MAX_JUMP_SLOT) => format!("jump{slot}"),
        SecretSlot::Hop(_) => return None,
    };
    crate::audit::is_profile_id(profile)
        .then(|| SecretId::new(&format!("ssh/{profile}/{slot}")))
        .flatten()
}

/// The way back from [`secret_id`]: the profile and the slot of a name the
/// core itself gives a secret of a profile, and `None` for any other name
/// (a key of Mimir's under `ssh-key/…`, a name of another form, a profile
/// id that is none).
pub fn profile_secret(id: &SecretId) -> Option<(String, SecretSlot)> {
    let mut parts = id.as_str().split('/');
    let (Some("ssh"), Some(profile), Some(slot), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let slot = match slot {
        "login" => SecretSlot::Login,
        "jump" => SecretSlot::Jump,
        further => SecretSlot::Hop(further.strip_prefix("jump")?.parse().ok()?),
    };
    // Only under a name the core itself would have given.
    (secret_id(profile, slot).as_ref() == Some(id)).then(|| (profile.to_owned(), slot))
}

// Which question gets the secret.

/// One `ssh` of a login that may get a secret: the one to the host of the
/// profile, or the one to one of its jump hosts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hop {
    /// Which secret of the profile is this hop's.
    pub slot: SecretSlot,
    /// The user `ssh` logs in as, exactly.
    pub user: String,
    /// The names `ssh` may write for the host in its question, in any case
    /// of letters.
    pub hosts: Vec<String>,
    /// What `ssh` asks for.
    pub asks: Asks,
    /// How many `ssh` stand between the one of the login and this one: 0
    /// for the login itself, which goes to the host of the profile, 1 for
    /// the one it starts, which goes to the last jump host before it, and
    /// so on back to the first. Each is the direct child of the one before,
    /// as `ssh` starts its `ProxyCommand` with `exec`.
    pub away: usize,
}

/// What the secret of a hop is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asks {
    /// The password of the user on the host.
    Password,
    /// The passphrase of this key file, by its path as `ssh` writes it.
    Passphrase { key: String },
}

/// Which hop a question is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recognised {
    /// The question `ssh` asks for the secret of this hop.
    Hop(usize),
    /// None of them: the question is the user's.
    Nothing,
    /// More than one: nobody can tell which `ssh` asks.
    Several,
}

/// Which hop asks this question, compared with what `ssh` itself writes,
/// to the byte:
///
/// - a password: `<user>@<host>'s password: `, or, over
///   keyboard-interactive, `(<user>@<host>) Password: ` (since OpenSSH 8.4
///   `ssh` puts user and host before every question of a server, so a
///   server cannot send one that reads as the question of `ssh`);
/// - a passphrase: `Enter passphrase for key '<path>': `, for a path of at
///   most 100 bytes without `%` or `$`, which `ssh` writes as it is.
///
/// The host is compared without regard to the case of its letters, the user
/// exactly. Anything else is no question for a secret.
pub fn recognise(asked: &str, hops: &[Hop]) -> Recognised {
    let mut fitting = hops
        .iter()
        .enumerate()
        .filter(|(_, hop)| fits(asked, hop))
        .map(|(index, _)| index);
    match (fitting.next(), fitting.next()) {
        (None, _) => Recognised::Nothing,
        (Some(index), None) => Recognised::Hop(index),
        (Some(_), Some(_)) => Recognised::Several,
    }
}

fn fits(asked: &str, hop: &Hop) -> bool {
    match &hop.asks {
        Asks::Password => password_fits(asked, hop),
        Asks::Passphrase { key } => {
            passphrase_question(key).is_some_and(|question| question == asked)
        }
    }
}

fn password_fits(asked: &str, hop: &Hop) -> bool {
    let named = match asked.strip_suffix("'s password: ") {
        Some(named) => named,
        None => match asked
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(") Password: "))
        {
            Some(named) => named,
            None => return false,
        },
    };
    if hop.user.is_empty() {
        return false;
    }
    let Some(host) = named
        .strip_prefix(hop.user.as_str())
        .and_then(|rest| rest.strip_prefix('@'))
    else {
        return false;
    };
    let plain = !host.is_empty()
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:%-".contains(&byte));
    plain
        && hop
            .hosts
            .iter()
            .any(|known| !known.is_empty() && known.eq_ignore_ascii_case(host))
}

/// The question `ssh` asks for the passphrase of this key, if it writes the
/// path as it is.
fn passphrase_question(key: &str) -> Option<String> {
    let as_it_is = !key.is_empty()
        && key.len() <= MAX_KEY_IN_QUESTION
        && !key.contains(['%', '$'])
        && !key.chars().any(char::is_control);
    as_it_is.then(|| format!("Enter passphrase for key '{key}': "))
}

// The logins that wait for a secret.

/// The logins under way, by their token.
#[derive(Default)]
struct Logins(Mutex<HashMap<String, Arc<Login>>>);

impl Logins {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Login>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn find(&self, token: &str) -> Option<Arc<Login>> {
        self.lock().get(token).cloned()
    }

    /// Ends every login under way: its token is good for nothing from now
    /// on, and whoever waits in it for the vault gives up. What `ssh` asks
    /// after this goes to the pane.
    fn end_all(&self) {
        let ended: Vec<Arc<Login>> = self.lock().drain().map(|(_, login)| login).collect();
        for login in ended {
            login.over.store(true, Ordering::SeqCst);
        }
    }
}

/// A lock of the vault ends every login under way (`docs/SPEC.md`,
/// "Selbstsperre des Tresors"): a login that was given a token while the
/// vault was open gets no secret after it was locked, not even the second
/// one of a jump host.
impl crate::secrets::HeldCopy for Logins {
    fn end(&self) {
        self.end_all();
    }
}

/// One login: one `ssh` that makes a connection, with its jump hosts.
struct Login {
    profile: String,
    pane: PaneId,
    hops: Vec<Hop>,
    /// Asked once a secret is out of the vault, before it leaves: whether
    /// the profile still carries its valid seal and says what the login
    /// was started with ([`Vouching`]).
    vouch: Vouching,
    /// Where the secrets of the profile are, if the profile names another
    /// source than the vault (the system's keyring); `None` for the vault
    /// of the server. Everything else of a login is the same for both: the
    /// hops that may get a secret, the one try, the vouching, the log.
    elsewhere: Option<Arc<dyn SecretSource>>,
    /// The `ssh` the token was given to. Only what descends from it is
    /// answered.
    ssh: OnceLock<ProcessId>,
    /// Which hops had their one try.
    tried: Mutex<Vec<bool>>,
    /// The step of `ssh` is over: whoever still waits gives up.
    over: AtomicBool,
}

impl Login {
    /// Takes the one try of this hop: false if it was taken before.
    fn take_try(&self, hop: usize) -> bool {
        let mut tried = self.tried.lock().unwrap_or_else(PoisonError::into_inner);
        match tried.get_mut(hop) {
            Some(taken) if !*taken => {
                *taken = true;
                true
            }
            _ => false,
        }
    }
}

/// Whether the profile of a login vouches for a secret to be handed out
/// now: its entry, read at this moment, carries its valid seal and says
/// what the login was started with (`docs/SPEC.md`, "Dein eigenes
/// Verbinden mit einem Profil ohne gültiges Siegel"). Asked once the
/// secret is out of the vault, so the vault is open and the seals can be
/// checked. It may read the disk.
pub type Vouching = Arc<dyn Fn() -> bool + Send + Sync>;

/// The token of one login, for the environment of its `ssh`. The login is
/// over when this is dropped: the token is good for nothing after.
pub struct Ticket {
    token: String,
    login: Arc<Login>,
    logins: Arc<Logins>,
    socket: PathBuf,
    program: PathBuf,
}

impl Ticket {
    /// The token: 64 hexadecimal digits.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Names the `ssh` the token is given to, once it runs. Only a process
    /// that descends from it is answered; before it is named, none.
    ///
    /// Named by its number and its start: once it has ended, whatever gets
    /// its number is not it. One that cannot be read is not named, and the
    /// questions go to the pane.
    pub fn bind(&self, ssh: u32) {
        if let Some(ssh) = ProcessId::of(ssh) {
            let _ = self.login.ssh.set(ssh);
        }
    }

    /// What goes into the environment of `ssh`: the program `mimir` as its
    /// helper for every question, the socket, the token. Nothing of the
    /// secret.
    pub fn environment(&self) -> Vec<(&'static str, OsString)> {
        vec![
            ("SSH_ASKPASS", self.program.clone().into_os_string()),
            ("SSH_ASKPASS_REQUIRE", OsString::from("force")),
            (SOCKET_VARIABLE, self.socket.clone().into_os_string()),
            (TOKEN_VARIABLE, OsString::from(&self.token)),
        ]
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.login.over.store(true, Ordering::SeqCst);
        self.logins.lock().remove(&self.token);
    }
}

impl std::fmt::Debug for Ticket {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Ticket(..)")
    }
}

/// A new token from the random source of the system.
pub(crate) fn new_token() -> Option<String> {
    let first = crate::store::Store::new_id().ok()?;
    let second = crate::store::Store::new_id().ok()?;
    let token = first + &second;
    (token.len() == TOKEN_LENGTH).then_some(token)
}

fn is_token(text: &str) -> bool {
    text.len() == TOKEN_LENGTH
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

// The socket.

/// The socket of the helper, bound and not yet served, with the log of the
/// logins. Dropping it removes the socket.
pub struct AskpassListener {
    path: PathBuf,
    /// Device and inode of the socket made here. Only that one is removed.
    socket: (u64, u64),
    listener: Option<std::os::unix::net::UnixListener>,
    log: Arc<AuditLog>,
    program: PathBuf,
    patience: Duration,
}

impl std::fmt::Debug for AskpassListener {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AskpassListener")
            .field("path", &self.path)
            .field("program", &self.program)
            .finish_non_exhaustive()
    }
}

impl AskpassListener {
    /// Binds `path` for the helper `program` (the absolute path of the
    /// program `mimir`) and opens the log of the logins in
    /// [`LOG_DIRECTORY`] below `audit_directory`.
    ///
    /// Only the user who runs the program can connect: the directory of the
    /// socket must be this user's and closed to everyone else, and the
    /// socket is made for its owner alone. What is at `path` already is
    /// never removed or replaced.
    pub fn bind(path: &Path, audit_directory: &Path, program: &Path) -> Result<Self, HookError> {
        if !path.is_absolute() {
            return Err(HookError::PathNotAbsolute(path.to_owned()));
        }
        if !program.is_absolute() {
            return Err(HookError::PathNotAbsolute(program.to_owned()));
        }
        let io = |source| HookError::Io {
            path: path.to_owned(),
            source,
        };
        let me = rustix::process::getuid().as_raw();
        let directory = path
            .parent()
            .ok_or_else(|| HookError::PathNotAbsolute(path.to_owned()))?;
        let around = std::fs::metadata(directory).map_err(io)?;
        if !around.is_dir() || around.uid() != me || around.mode() & 0o077 != 0 {
            return Err(HookError::DirectoryNotPrivate(directory.to_owned()));
        }
        if path.symlink_metadata().is_ok() {
            return Err(HookError::PathExists(path.to_owned()));
        }
        // The log first: without it no secret is given.
        let log = Arc::new(AuditLog::open(&audit_directory.join(LOG_DIRECTORY))?);
        let listener = std::os::unix::net::UnixListener::bind(path).map_err(io)?;
        let made = match std::fs::symlink_metadata(path) {
            Ok(made) if made.file_type().is_socket() && made.uid() == me => made,
            Ok(_) => return Err(HookError::PathExists(path.to_owned())),
            Err(source) => return Err(io(source)),
        };
        let socket = (made.dev(), made.ino());
        let closed = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .and_then(|()| listener.set_nonblocking(true));
        if let Err(source) = closed {
            remove_socket(path, socket);
            return Err(io(source));
        }
        Ok(Self {
            path: path.to_owned(),
            socket,
            listener: Some(listener),
            log,
            program: program.to_owned(),
            patience: UNLOCK_PATIENCE,
        })
    }

    /// Where the socket is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// How long a login waits for a locked vault to be opened; tests wait
    /// less than [`UNLOCK_PATIENCE`].
    pub fn with_patience(mut self, patience: Duration) -> Self {
        self.patience = patience;
        self
    }
}

impl Drop for AskpassListener {
    fn drop(&mut self) {
        remove_socket(&self.path, self.socket);
    }
}

/// The socket served, and the logins it answers. Dropping it ends the
/// serving and removes the socket.
pub struct AskpassServer {
    logins: Arc<Logins>,
    /// The logins whose `ssh` hands over the host key it is sent
    /// ([`crate::handed_key`]).
    watches: Arc<Watches>,
    socket: PathBuf,
    program: PathBuf,
    task: JoinHandle<()>,
    /// The log of the logins, which the SSH keys of Mimir write to as well
    /// (`crate::key_login`).
    log: Arc<AuditLog>,
    /// How long a login waits for a locked vault.
    patience: Duration,
}

impl std::fmt::Debug for AskpassServer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AskpassServer")
            .field("socket", &self.socket)
            .finish_non_exhaustive()
    }
}

impl Drop for AskpassServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl AskpassServer {
    /// Keeps in the log of the logins that a stored secret of `profile`
    /// was not given to the login in `pane` because the host key of a hop
    /// is not really checked there (`docs/SPEC.md`; finding M6). No ticket
    /// is issued for such a hop, so the helper never hears of it; this is
    /// its entry. False if it could not be written.
    pub async fn withheld_for_host_key(&self, profile: &str, pane: PaneId) -> bool {
        record_entry(
            &self.log,
            WITHHELD_FOR_HOST_KEY,
            Some((profile.to_owned(), pane)),
            RefusalCode::Barred,
            None,
        )
        .await
    }

    /// A token for one login of `profile` in `pane`, with the hops that may
    /// get a secret and what vouches for the profile when one is handed out;
    /// `None` without the random source of the system.
    pub fn issue(
        &self,
        profile: &str,
        pane: PaneId,
        hops: Vec<Hop>,
        vouch: Vouching,
    ) -> Option<Ticket> {
        self.issue_from(profile, pane, hops, vouch, None)
    }

    /// The same for a profile whose secrets are in `elsewhere`, the source
    /// it names, instead of the vault (`docs/SPEC.md`, "Der
    /// System-Schlüsselbund als zweite Quelle"). `None` is the vault.
    /// Nothing else differs: which hops may get a secret is decided before
    /// (by the same check of the host keys), and the secret leaves only if
    /// `vouch` holds and the log has it.
    pub fn issue_from(
        &self,
        profile: &str,
        pane: PaneId,
        hops: Vec<Hop>,
        vouch: Vouching,
        elsewhere: Option<Arc<dyn SecretSource>>,
    ) -> Option<Ticket> {
        let token = new_token()?;
        let login = Arc::new(Login {
            profile: profile.to_owned(),
            pane,
            vouch,
            elsewhere,
            tried: Mutex::new(vec![false; hops.len()]),
            hops,
            ssh: OnceLock::new(),
            over: AtomicBool::new(false),
        });
        self.logins.lock().insert(token.clone(), Arc::clone(&login));
        Some(Ticket {
            token,
            login,
            logins: Arc::clone(&self.logins),
            socket: self.socket.clone(),
            program: self.program.clone(),
        })
    }

    /// Where the `ssh` of a login hands over the host key it is sent
    /// ([`crate::handed_key`]).
    pub(crate) fn key_place(&self) -> KeyPlace {
        KeyPlace::new(Arc::clone(&self.watches), &self.socket, &self.program)
    }

    /// The log of the logins ([`LOG_DIRECTORY`]).
    pub(crate) fn log(&self) -> Arc<AuditLog> {
        Arc::clone(&self.log)
    }

    /// How long a login waits for a locked vault to be opened.
    pub(crate) fn patience(&self) -> Duration {
        self.patience
    }

    /// Ends every login under way, as a lock of the vault does: their
    /// tokens are good for nothing from now on.
    pub fn end_logins(&self) {
        self.logins.end_all();
    }
}

/// What the connections share.
struct Shared {
    logins: Arc<Logins>,
    watches: Arc<Watches>,
    vault: Option<Arc<Vault>>,
    events: mpsc::Sender<Event>,
    log: Arc<AuditLog>,
    patience: Duration,
}

/// Serves the socket on the current runtime, with the secrets of `vault`;
/// the window hears through `events` when a login waits for the vault.
pub fn start(
    listener: AskpassListener,
    vault: Option<Arc<Vault>>,
    events: mpsc::Sender<Event>,
) -> AskpassServer {
    let logins = Arc::new(Logins::default());
    let watches = Arc::new(Watches::default());
    // Every lock of the vault, whoever locks it, ends the logins under way.
    if let Some(vault) = &vault {
        let weak: std::sync::Weak<Logins> = Arc::downgrade(&logins);
        let told: std::sync::Weak<dyn crate::secrets::HeldCopy> = weak;
        vault.tell_on_lock(told);
    }
    let shared = Arc::new(Shared {
        logins: Arc::clone(&logins),
        watches: Arc::clone(&watches),
        vault,
        events,
        log: Arc::clone(&listener.log),
        patience: listener.patience,
    });
    let (socket, program) = (listener.path.clone(), listener.program.clone());
    let (log, patience) = (Arc::clone(&listener.log), listener.patience);
    let task = tokio::spawn(serve(listener, shared));
    AskpassServer {
        logins,
        watches,
        socket,
        program,
        task,
        log,
        patience,
    }
}

async fn serve(mut bound: AskpassListener, shared: Arc<Shared>) {
    // `bound` stays here: the socket is removed when this ends.
    let Some(listener) = bound
        .listener
        .take()
        .and_then(|listener| UnixListener::from_std(listener).ok())
    else {
        return;
    };
    let me = rustix::process::getuid().as_raw();
    let free = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            Some(_) = connections.join_next() => {}
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    tokio::time::sleep(ACCEPT_PAUSE).await;
                    continue;
                };
                // Only this user, and only a process the system names: who
                // it descends from is asked by its number and its start,
                // read now, before the number can be another's.
                let peer = stream.peer_cred().ok().filter(|peer| peer.uid() == me);
                // By the word of the system alone: the `ssh` this serves runs
                // outside every box, and whoever connects from inside one is
                // the outer process of that box, which descends from no login.
                let Some(sender) = peer.and_then(|peer| lineage::of_peer(&peer)) else {
                    continue;
                };
                if let Ok(slot) = Arc::clone(&free).try_acquire_owned() {
                    connections.spawn(connection(stream, sender, Arc::clone(&shared), slot));
                }
            }
        }
    }
}

/// The line of a helper.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AskLine<'a> {
    token: std::borrow::Cow<'a, str>,
    prompt: std::borrow::Cow<'a, str>,
}

/// One helper, from its line to its answer.
async fn connection(
    stream: tokio::net::UnixStream,
    sender: ProcessId,
    shared: Arc<Shared>,
    _slot: OwnedSemaphorePermit,
) {
    let (mut reader, mut writer) = stream.into_split();
    let line = timeout(READ_PATIENCE, read_line(&mut reader))
        .await
        .ok()
        .flatten();
    let answer = match line {
        Some(line) => match serde_json::from_slice::<AskLine<'_>>(&line) {
            Ok(asked) => decide(&asked.token, &asked.prompt, sender, &shared, &mut reader).await,
            // No question: a host key, or nothing. The answer only says
            // that it was read.
            Err(_) => {
                crate::handed_key::take(&line, sender, &shared.watches).await;
                None
            }
        },
        None => None,
    };
    let (bytes, logged) = match answer {
        Some(Given { secret, logged }) => {
            let mut bytes = Zeroizing::new(Vec::with_capacity(secret.len() + 2));
            bytes.push(GIVE);
            bytes.extend_from_slice(&secret);
            bytes.push(b'\n');
            (bytes, Some(logged))
        }
        None => (Zeroizing::new(PANE.to_vec()), None),
    };
    let written = timeout(WRITE_PATIENCE, writer.write_all(&bytes)).await;
    let _ = timeout(WRITE_PATIENCE, writer.shutdown()).await;
    // The log said that the secret was given.
    if let Some(logged) = logged {
        match written {
            Ok(Ok(())) => logged.succeeded(),
            Ok(Err(_)) => logged.failed().await,
            // Part of it may have arrived.
            Err(_) => logged.not_known().await,
        }
    }
}

/// Reads up to the first line break, at most [`MAX_LINE`] bytes.
async fn read_line(reader: &mut OwnedReadHalf) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    let mut buffer = [0_u8; 1024];
    loop {
        let read = reader.read(&mut buffer).await.ok()?;
        if read == 0 {
            return None;
        }
        let part = &buffer[..read];
        let end = part.iter().position(|byte| *byte == b'\n');
        let part = &part[..end.unwrap_or(part.len())];
        if line.len() + part.len() > MAX_LINE {
            return None;
        }
        line.extend_from_slice(part);
        if end.is_some() {
            return Some(line);
        }
    }
}

/// Which `ssh` of a login asks, as [`Hop::away`] counts them, from the
/// ancestry of the helper: `ssh` starts its helper itself, so the parent of
/// the helper is the one that asks. `None` for a process that does not
/// descend from the `ssh` of the login. (The `ssh` of the login asking by
/// itself, without a helper, counts as what it is.)
///
/// Between the helper and the `ssh` of the login stands exactly one process
/// for each `ssh` of the way, and each of them is that `ssh`
/// (`same_program`, in the program [`lineage::each_runs_as`]): `ssh` starts
/// its `ProxyCommand` with `exec`, in the shell Mimir names for the login
/// (`SHELL=/bin/sh`, `crate::ssh`). A shell that stayed between two of them
/// would shift the place of every `ssh` behind it, and the helper of one
/// jump host would stand at the place of another (review of the patch for
/// chains, S3). Then nobody gets anything: `None`.
fn asking_ssh(
    helper: &[ProcessId],
    login: ProcessId,
    same_program: impl FnOnce(&[ProcessId], ProcessId) -> bool,
) -> Option<usize> {
    let steps = helper.iter().position(|process| *process == login)?;
    let between = helper.get(1..steps).unwrap_or_default();
    same_program(between, login).then(|| steps.saturating_sub(1))
}

/// A secret that the log says was given, and the word the log is owed if it
/// does not arrive.
struct Given {
    secret: Zeroizing<Vec<u8>>,
    logged: BegunAside,
}

/// The secret for this question, or `None`: then it goes to the pane.
async fn decide(
    token: &str,
    asked: &str,
    sender: ProcessId,
    shared: &Shared,
    reader: &mut OwnedReadHalf,
) -> Option<Given> {
    let login = if is_token(token) {
        shared.logins.find(token)
    } else {
        None
    };
    let Some(login) = login else {
        record_withheld(&shared.log, None, RefusalCode::Protocol, None).await;
        return None;
    };
    // Who answers as the keyring, for a profile that names it: it stands in
    // the entry of what came of the login (finding KR-M1).
    let asking = Asking::new();
    let withhold = |code| {
        let log = Arc::clone(&shared.log);
        let login = Arc::clone(&login);
        let keyring = asking.answered_by();
        async move {
            record_withheld(&log, Some(&*login), code, keyring).await;
            None::<Given>
        }
    };
    // Only the ssh the token was given to and what it started: a process
    // that read the token elsewhere is not one of them.
    let away = match login.ssh.get().copied() {
        Some(ssh) => tokio::task::spawn_blocking(move || {
            let ancestry = lineage::ancestry(sender, lineage::seen_in_proc)?;
            asking_ssh(&ancestry, ssh, lineage::each_runs_as)
        })
        .await
        .unwrap_or(None),
        None => None,
    };
    let Some(away) = away else {
        return withhold(RefusalCode::Protocol).await;
    };
    let hop = match recognise(asked, &login.hops) {
        // The user's question: no secret is near it, and nothing to log.
        Recognised::Nothing => return None,
        Recognised::Several => return withhold(RefusalCode::Invalid).await,
        Recognised::Hop(hop) => hop,
    };
    // The words fit the hop; the `ssh` that asks has to be the one that
    // goes there as well. Any other gets nothing, and it costs the hop no
    // try: two hops of one user at one address differ in nothing else.
    if login.hops[hop].away != away {
        return withhold(RefusalCode::Invalid).await;
    }
    if !login.take_try(hop) {
        return withhold(RefusalCode::Barred).await;
    }
    let Some(id) = secret_id(&login.profile, login.hops[hop].slot) else {
        return withhold(RefusalCode::Invalid).await;
    };
    let secret = match fetch(shared, &login, id, &asking, reader).await {
        Ok(secret) => secret,
        Err(code) => return withhold(code).await,
    };
    let whole = !secret.is_empty()
        && secret.len() <= MAX_SECRET_BYTES
        && !secret.iter().any(|byte| matches!(byte, b'\n' | b'\r' | 0));
    if !whole {
        return withhold(RefusalCode::Invalid).await;
    }
    // A login that ended while its secret was fetched gets nothing, and is
    // not written down as given (finding VK-M2): its `ssh` is gone or going.
    if login.over.load(Ordering::SeqCst) {
        return withhold(RefusalCode::NotConfirmed).await;
    }
    // The profile vouches for it as it stands now, or the secret stays.
    let vouch = Arc::clone(&login.vouch);
    if !tokio::task::spawn_blocking(move || vouch())
        .await
        .unwrap_or(false)
    {
        return withhold(RefusalCode::NotConfirmed).await;
    }
    // In the log before it leaves, or it does not leave.
    let intent = Intent::new(UsersChange::LoginSecretGiven)
        .of_pane(Some(login.pane.0))
        .of_profile(Some(login.profile.clone()))
        .answered_by(asking.answered_by());
    let logged = BegunAside::begin(intent, &shared.log).await?;
    Some(Given { secret, logged })
}

/// The secret out of the vault. A locked vault is said to the window and
/// waited for, until it is open, the login is over, the helper has gone or
/// the patience is at its end.
async fn fetch(
    shared: &Shared,
    login: &Login,
    id: SecretId,
    asking: &Arc<Asking>,
    reader: &mut OwnedReadHalf,
) -> Result<Zeroizing<Vec<u8>>, RefusalCode> {
    if let Some(source) = login.elsewhere.clone() {
        return fetch_elsewhere(shared, login, source, id, asking, reader).await;
    }
    let Some(vault) = shared.vault.clone() else {
        return Err(RefusalCode::Busy);
    };
    match read_secret(&vault, &id).await {
        Err(SecretError::Locked) => {}
        other => return other.map_err(|_| RefusalCode::Busy),
    }
    let pane = login.pane;
    let _ = shared
        .events
        .send(Event::LoginWantsVault { pane, waits: true })
        .await;
    let waited = wait_for_vault(shared, login, &vault, &id, reader).await;
    let _ = shared
        .events
        .send(Event::LoginWantsVault { pane, waits: false })
        .await;
    waited
}

/// The secret out of the source a profile names instead of the vault (the
/// system's keyring), read away from the runtime. The source has its own
/// bounds and may ask the user itself (the keyring's own question to open
/// it); a keyring that stays locked, or a question nobody answers in time,
/// is a secret not given, and `ssh` asks in the pane.
///
/// A login that is over gets nothing, as one that waits for the vault
/// gets nothing ([`wait_for_vault`]): while the source is read, the end of
/// the login (its pane was closed, its `ssh` ended, the vault was locked)
/// and the leaving of the helper are watched, and either ends the wait at
/// once with nothing given. The question to the source is called off then
/// ([`Asking::call_off`], finding KR-M4): a question the keyring has on the
/// screen for a login that is no more goes away. What the source hands out
/// after that is dropped unseen and wiped.
///
/// The vault is not waited for here: a profile gets a login from another
/// source only while its seal counts (`LoginPlan` in the core reads it
/// through `Profiles::get`, which names the vault for a profile whose seal
/// cannot be checked), a lock of the vault ends the login, and whoever
/// calls this asks what vouches for the profile before the secret leaves.
///
/// The window is told while the source is asked (`Event::LoginAsksKeyring`,
/// finding VK-L6): the keyring may put its own question on the screen, and
/// the user should know from Mimir which pane it is for before answering
/// it.
async fn fetch_elsewhere(
    shared: &Shared,
    login: &Login,
    source: Arc<dyn SecretSource>,
    id: SecretId,
    asking: &Arc<Asking>,
    reader: &mut OwnedReadHalf,
) -> Result<Zeroizing<Vec<u8>>, RefusalCode> {
    // Over before anything was asked: the source is not read at all.
    if login.over.load(Ordering::SeqCst) {
        return Err(RefusalCode::NotConfirmed);
    }
    let pane = login.pane;
    let _ = shared
        .events
        .send(Event::LoginAsksKeyring { pane, asks: true })
        .await;
    // Called off however this ends, also when the server of the socket
    // stops in the middle of it.
    let _until_here = CalledOff(Arc::clone(asking));
    let mut reading = tokio::task::spawn_blocking({
        let asking = Arc::clone(asking);
        move || {
            source
                .get_for(&id, &asking)
                .map(|secret| secret.map(|secret| Zeroizing::new(secret.expose().to_vec())))
        }
    });
    let read = read_while_wanted(login, &mut reading, reader).await;
    let no_longer = Event::LoginAsksKeyring { pane, asks: false };
    let Some(read) = read else {
        // The helper is answered now. The window hears "no longer asked"
        // once the source has really returned: until then the question of
        // the keyring may still be on the screen, and it is Mimir's.
        asking.call_off();
        let events = shared.events.clone();
        tokio::spawn(async move {
            let _ = reading.await;
            let _ = events.send(no_longer).await;
        });
        return Err(RefusalCode::NotConfirmed);
    };
    let _ = shared.events.send(no_longer).await;
    match read {
        Ok(Ok(Some(secret))) => Ok(secret),
        Ok(Err(SecretError::KeyringLocked | SecretError::KeyringSlow)) => {
            Err(RefusalCode::NotConfirmed)
        }
        _ => Err(RefusalCode::Busy),
    }
}

/// Calls a question to a source off when it is dropped. After an answer
/// that changes nothing.
struct CalledOff(Arc<Asking>);

impl Drop for CalledOff {
    fn drop(&mut self) {
        self.0.call_off();
    }
}

/// What came of reading another source, or `None` as soon as nobody wants
/// it any more: the login is over, or its helper has gone.
async fn read_while_wanted<T>(
    login: &Login,
    reading: &mut tokio::task::JoinHandle<T>,
    reader: &mut OwnedReadHalf,
) -> Option<Result<T, tokio::task::JoinError>> {
    let mut byte = [0_u8; 1];
    loop {
        tokio::select! {
            read = &mut *reading => return Some(read),
            // The helper sends nothing after its line: anything, or its
            // end, means it has gone.
            _ = reader.read(&mut byte) => return None,
            () = tokio::time::sleep(VAULT_LOOK) => {}
        }
        if login.over.load(Ordering::SeqCst) {
            return None;
        }
    }
}

async fn wait_for_vault(
    shared: &Shared,
    login: &Login,
    vault: &Arc<Vault>,
    id: &SecretId,
    reader: &mut OwnedReadHalf,
) -> Result<Zeroizing<Vec<u8>>, RefusalCode> {
    let until = Instant::now() + shared.patience;
    let mut byte = [0_u8; 1];
    loop {
        tokio::select! {
            // The helper sends nothing after its line: anything, or its
            // end, means it has gone.
            _ = reader.read(&mut byte) => return Err(RefusalCode::NotConfirmed),
            () = tokio::time::sleep(VAULT_LOOK) => {}
        }
        if login.over.load(Ordering::SeqCst) {
            return Err(RefusalCode::NotConfirmed);
        }
        if vault.state() == VaultState::Unlocked {
            match read_secret(vault, id).await {
                Err(SecretError::Locked) => {}
                other => return other.map_err(|_| RefusalCode::Busy),
            }
        }
        if Instant::now() >= until {
            return Err(RefusalCode::NotConfirmed);
        }
    }
}

/// One secret, read away from the runtime. A secret that is not there is
/// no secret.
async fn read_secret(vault: &Arc<Vault>, id: &SecretId) -> Result<Zeroizing<Vec<u8>>, SecretError> {
    let (vault, id) = (Arc::clone(vault), id.clone());
    // A login is no use of the vault, whoever opened it (finding M8 of the
    // third review): a client that opens panes on a host with a stored
    // password would otherwise keep the vault from locking itself.
    let read = tokio::task::spawn_blocking(move || {
        vault
            .get_quietly(&id)
            .map(|secret| secret.map(|secret| Zeroizing::new(secret.expose().to_vec())))
    })
    .await
    .map_err(|_| SecretError::Damaged)?;
    read?.ok_or(SecretError::Damaged)
}

/// The word in the log of the logins for a stored secret withheld because
/// the host key of a hop is not really checked.
pub const WITHHELD_FOR_HOST_KEY: &str = "login_secret_withheld_host_key";

/// Writes the entry of a secret withheld into the log of the logins, away
/// from the runtime. One that cannot be written is counted: the secret stays
/// where it is either way. `keyring` is the program that answered as the
/// system's keyring, for a login that asked it.
async fn record_withheld(
    log: &Arc<AuditLog>,
    login: Option<&Login>,
    refusal: RefusalCode,
    keyring: Option<String>,
) {
    let whose = login.map(|login| (login.profile.clone(), login.pane));
    record_entry(log, "login_secret_withheld", whose, refusal, keyring).await;
}

/// Writes one entry about a secret withheld, away from the runtime. False if
/// it could not be written; then it is counted.
async fn record_entry(
    log: &Arc<AuditLog>,
    tool: &'static str,
    whose: Option<(String, PaneId)>,
    refusal: RefusalCode,
    keyring: Option<String>,
) -> bool {
    let entry = AuditEntry {
        time: now_ms(),
        role: LOGIN,
        client: LOGIN_CLIENT.to_owned(),
        tool,
        level: None,
        pane: whose.as_ref().map(|(_, pane)| pane.0),
        profile: whose.map(|(profile, _)| profile),
        key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome: AuditOutcome::Refused(refusal),
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };
    let log = Arc::clone(log);
    let written = tokio::task::spawn_blocking(move || {
        let written = match keyring {
            Some(program) => log.record_with_keyring(&entry, &program),
            None => log.record(&entry),
        };
        if written.is_err() {
            log.missing();
        }
        written.is_ok()
    });
    written.await.unwrap_or(false)
}

// The helper.

/// What the core answered a helper.
pub enum Reply {
    /// The secret, for `ssh`.
    Secret(Zeroizing<Vec<u8>>),
    /// Nothing: the question is asked in the pane.
    Pane,
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Secret(_) => formatter.write_str("Secret(..)"),
            Self::Pane => formatter.write_str("Pane"),
        }
    }
}

crate::secrets::never_implements!(Reply: Clone, std::fmt::Display, serde::Serialize);

/// Asks the core at `socket` for the answer to the question of `ssh`, with
/// the token of the login, and waits at most `patience`. Anything but a
/// whole answer of the core is [`Reply::Pane`].
pub fn ask_core(socket: &Path, token: &str, asked: &str, patience: Duration) -> Reply {
    let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket) else {
        return Reply::Pane;
    };
    let _ = stream.set_read_timeout(Some(patience));
    let _ = stream.set_write_timeout(Some(WRITE_PATIENCE));
    let line = AskLine {
        token: token.into(),
        prompt: asked.into(),
    };
    let Ok(mut line) = serde_json::to_vec(&line) else {
        return Reply::Pane;
    };
    line.push(b'\n');
    if stream.write_all(&line).is_err() {
        return Reply::Pane;
    }
    let mut answer = Zeroizing::new(Vec::with_capacity(MAX_SECRET_BYTES + 2));
    let mut buffer = Zeroizing::new([0_u8; 256]);
    loop {
        match stream.read(&mut buffer[..]) {
            Ok(0) => break,
            Ok(read) => {
                if answer.len() + read > MAX_SECRET_BYTES + 2 {
                    return Reply::Pane;
                }
                answer.extend_from_slice(&buffer[..read]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Reply::Pane,
        }
    }
    match answer.split_first() {
        Some((&GIVE, rest)) => match rest.split_last() {
            Some((&b'\n', secret))
                if !secret.is_empty()
                    && !secret.iter().any(|byte| matches!(byte, b'\n' | b'\r' | 0)) =>
            {
                Reply::Secret(Zeroizing::new(secret.to_vec()))
            }
            _ => Reply::Pane,
        },
        _ => Reply::Pane,
    }
}

/// The code the helper ends with when it gives nothing.
pub const NOTHING_GIVEN: u8 = 1;

/// If `ssh` started this process as its helper (the token is in its
/// environment), does what the helper does and gives the code to end with;
/// the process does nothing else. `None` for any other start. `hardened`
/// is what [`crate::harden::harden`] did at the start of the program.
pub fn helper_if_asked(hardened: Hardened) -> Option<u8> {
    let token = std::env::var_os(TOKEN_VARIABLE)?;
    Some(helper(
        hardened,
        &token,
        std::env::var_os(SOCKET_VARIABLE),
        std::env::args_os().nth(1).unwrap_or_default(),
        std::env::var_os("SSH_ASKPASS_PROMPT"),
    ))
}

/// The helper with what it was started with. A helper whose memory other
/// processes of the user could read, or that could leave a core dump,
/// holds no secret (finding L6 of the second review): it asks neither the
/// core nor the user, shows nothing, and ends with [`NOTHING_GIVEN`]; the
/// login then fails instead of going on unprotected.
pub fn helper(
    hardened: Hardened,
    token: &OsStr,
    socket: Option<OsString>,
    asked: OsString,
    hint: Option<OsString>,
) -> u8 {
    if !hardened.is_whole() || !harden_helper() {
        return NOTHING_GIVEN;
    }
    help(token, socket, asked, hint)
}

/// Nothing of a secret in a core dump, and no other process of the user
/// reads this one's memory: on top of what the program did at its start,
/// the hard limit for core files goes to 0 as well, since the helper starts
/// nothing. Whether both held.
fn harden_helper() -> bool {
    let not_dumpable =
        rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)
            .is_ok();
    let no_core_file = rustix::process::setrlimit(
        rustix::process::Resource::Core,
        rustix::process::Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )
    .is_ok();
    not_dumpable && no_core_file && crate::harden::is_not_dumpable()
}

/// The helper, hardened: the core first, then the user in the pane. 0
/// with an answer on the standard output, 1 without one.
fn help(token: &OsStr, socket: Option<OsString>, asked: OsString, hint: Option<OsString>) -> u8 {
    let asked = asked.as_bytes();
    match hint.as_deref().and_then(OsStr::to_str) {
        // A notice: shown, nothing to answer.
        Some("none") => {
            show_on_terminal(asked);
            return 0;
        }
        // A yes or a no, by the code.
        Some("confirm") => {
            return match ask_on_terminal(asked, true) {
                Some(answer) if answer.eq_ignore_ascii_case(b"yes") => 0,
                _ => 1,
            };
        }
        _ => {}
    }
    if let (Some(socket), Some(token), Ok(text)) =
        (socket, token.to_str(), std::str::from_utf8(asked))
    {
        if let Reply::Secret(secret) = ask_core(Path::new(&socket), token, text, HELPER_PATIENCE) {
            return u8::from(!give(&secret));
        }
    }
    // A question with a yes or no in it is answered with what the user
    // types shown, as `ssh` does; anything else without.
    let shown = contains(asked, b"(yes/no");
    match ask_on_terminal(asked, shown) {
        Some(answer) => u8::from(!give(&answer)),
        None => 1,
    }
}

/// Writes the answer and a line break to the standard output, in one write
/// and without a buffer that keeps a copy.
fn give(answer: &[u8]) -> bool {
    let Ok(output) = std::io::stdout().as_fd().try_clone_to_owned() else {
        return false;
    };
    let mut output = File::from(output);
    let mut line = Zeroizing::new(Vec::with_capacity(answer.len() + 1));
    line.extend_from_slice(answer);
    line.push(b'\n');
    output.write_all(&line).is_ok()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Shows a notice of `ssh` in the terminal.
fn show_on_terminal(notice: &[u8]) {
    if let Ok(mut terminal) = OpenOptions::new().read(true).write(true).open("/dev/tty") {
        let _ = terminal.write_all(b"\r");
        let _ = terminal.write_all(notice);
        let _ = terminal.write_all(b"\n");
    }
}

/// Asks the question of `ssh` in the terminal of `ssh` (the pane), as
/// `ssh` would: the question as it is, then a line from the user, shown or
/// not. `None` without a terminal, without a way to hide what is typed, or
/// at its end.
fn ask_on_terminal(asked: &[u8], shown: bool) -> Option<Zeroizing<Vec<u8>>> {
    use rustix::termios::{tcgetattr, tcsetattr, LocalModes, OptionalActions};

    let mut terminal = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .ok()?;
    let before = tcgetattr(&terminal).ok();
    if !shown {
        // What is typed is not shown, or it is not asked.
        let mut hidden = before.clone()?;
        hidden
            .local_modes
            .remove(LocalModes::ECHO | LocalModes::ECHOE | LocalModes::ECHOK | LocalModes::ECHONL);
        tcsetattr(&terminal, OptionalActions::Flush, &hidden).ok()?;
    }
    let _ = terminal.write_all(b"\r");
    let _ = terminal.write_all(asked);
    let answer = read_answer(&mut terminal);
    if !shown {
        if let Some(before) = &before {
            let _ = tcsetattr(&terminal, OptionalActions::Flush, before);
        }
        let _ = terminal.write_all(b"\n");
    }
    answer
}

/// One line from the terminal, without its end, at most
/// [`MAX_SECRET_BYTES`] bytes of it kept. `None` at the end of the
/// terminal before anything came, or when it cannot be read.
fn read_answer(terminal: &mut File) -> Option<Zeroizing<Vec<u8>>> {
    let mut answer = Zeroizing::new(Vec::with_capacity(64));
    let mut byte = Zeroizing::new([0_u8; 1]);
    let mut anything = false;
    loop {
        match terminal.read(&mut byte[..]) {
            Ok(0) if anything => return Some(answer),
            Ok(0) => return None,
            Ok(_) => {
                anything = true;
                if matches!(byte[0], b'\n' | b'\r') {
                    return Some(answer);
                }
                if answer.len() < MAX_SECRET_BYTES {
                    answer.push(byte[0]);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
#[path = "askpass_place_tests.rs"]
mod place_tests;
