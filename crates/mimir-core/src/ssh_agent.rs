//! Mimir's own SSH agent for a key in the vault (`docs/SPEC.md`,
//! "SSH-Schlüssel: auf dem Hardware-Schlüssel und im Tresor").
//!
//! One agent for one login: a socket (0600) in a fresh private directory
//! (0700) below the runtime directory, given only to the `ssh` Mimir
//! starts, through `-o IdentityAgent=`. It speaks the agent protocol of
//! OpenSSH (draft-miller-ssh-agent) and answers exactly two requests:
//!
//! - `REQUEST_IDENTITIES`: exactly the one key of this login;
//! - `SIGN_REQUEST`: for exactly that key, with flags 0, and only data
//!   that is the public key authentication of an SSH login with that key
//!   (`SSH_MSG_USERAUTH_REQUEST`, service `ssh-connection`, method
//!   `publickey`). The agent is no signing service for anything else.
//!
//! Everything else (adding, removing, locking, extensions, anything
//! unknown) gets `SSH_AGENT_FAILURE`. At most [`MAX_SIGNATURES`] signatures
//! per login. Only a process of this user that passes the check of the
//! login (it is the `ssh` of the login itself, [`SshProcess`]) gets an
//! answer at all; any other connection is closed without one. Not even a
//! child of that `ssh`: a `ProxyJump` or `ProxyCommand` of the user's own
//! settings starts the `ssh` to the jump host as such a child, with this
//! agent in its `SSH_AUTH_SOCK`, and the jump host would get signatures
//! with the target's key (finding H3 of the review of 22 December 2026).
//!
//! The key is in memory only here, and wiped when the agent is dropped;
//! the socket, the public key file and their directory go with it. A lock
//! of the vault the key came from wipes it as well, while the login is
//! still under way ([`AgentForLogin::tie_to`]); from then on every request
//! gets `SSH_AGENT_FAILURE`.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use ed25519_dalek::{Signer, SigningKey};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;
use zeroize::Zeroizing;

use crate::hook_server::ACCEPT_PAUSE;
use crate::lineage::ProcessId;
use crate::secrets::{HeldCopy, SecretSource, Vault};
use crate::ssh_keys::{
    put_string, read_string, seed_secret_id, KeyEntry, KeyError, KeyKind, KeyType, PrivateDir,
    PublicKey, RuntimeDir, ED25519, SEED_LENGTH,
};

/// The most signatures one login gets.
pub const MAX_SIGNATURES: usize = 8;
/// The longest message the agent reads; a longer one ends the connection.
pub const MAX_MESSAGE: usize = 256 * 1024;
/// The socket in the directory of the agent.
pub const SOCKET_FILE: &str = "agent.sock";
/// The public key in the directory of the agent, for `ssh -i`.
pub const PUBLIC_FILE: &str = "id_ed25519.pub";
/// Connections served at once; a further one is closed.
const MAX_CONNECTIONS: usize = 4;
/// How long a client may take for one message.
const READ_PATIENCE: Duration = Duration::from_secs(30);
/// How long a client may take to take an answer.
const WRITE_PATIENCE: Duration = Duration::from_secs(5);
/// The longest session identifier in the data of a signature: the output
/// of the largest hash of a key exchange.
const MAX_SESSION_ID: usize = 64;

// Message numbers of the agent protocol.
const AGENT_FAILURE: u8 = 5;
const REQUEST_IDENTITIES: u8 = 11;
const IDENTITIES_ANSWER: u8 = 12;
const SIGN_REQUEST: u8 = 13;
const SIGN_RESPONSE: u8 = 14;
/// `SSH_MSG_USERAUTH_REQUEST` of the SSH protocol.
const USERAUTH_REQUEST: u8 = 50;

/// Whether a process (by its number) may talk to the agent. Asked once
/// per connection, away from the runtime.
pub type PeerCheck = Arc<dyn Fn(u32) -> bool + Send + Sync>;

/// The `ssh` of a login, once it runs. Its [`SshProcess::check`] lets
/// through that process alone, by the number the system gives for the
/// peer of the socket: nothing that descends from it (unlike the password
/// helper, which `ssh` starts as a child), and before
/// [`SshProcess::bind`], nothing. The `ssh` is started in place of the
/// shell that starts it (`exec`), so its number is the one bound; `exec`
/// keeps the moment the process started, which is bound with it: another
/// process that gets the number once `ssh` has ended is not let through.
#[derive(Debug, Clone, Default)]
pub struct SshProcess(Arc<OnceLock<ProcessId>>);

impl SshProcess {
    pub fn new() -> Self {
        Self::default()
    }

    /// Names the `ssh` the socket was given to. Only the first call counts.
    /// One that cannot be read (it has ended) is not named: nothing passes.
    pub fn bind(&self, ssh: u32) {
        if let Some(ssh) = ProcessId::of(ssh) {
            let _ = self.0.set(ssh);
        }
    }

    pub fn check(&self) -> PeerCheck {
        let ssh = Arc::clone(&self.0);
        Arc::new(move |peer: u32| {
            ssh.get()
                .is_some_and(|ssh| ssh.number == peer && ssh.still_runs())
        })
    }
}

// The key.

/// A key of the vault, ready to sign. Its secret is wiped when it is
/// dropped; printing it shows the fingerprint only.
pub struct VaultSigningKey {
    signing: SigningKey,
    public: PublicKey,
}

impl fmt::Debug for VaultSigningKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VaultSigningKey")
            .field("fingerprint", &self.public.fingerprint())
            .finish_non_exhaustive()
    }
}

crate::secrets::never_implements!(VaultSigningKey: Clone, fmt::Display, serde::Serialize);

impl VaultSigningKey {
    /// The key of the entry `id`, with its seed out of `vault`. The seed
    /// must make exactly the public key of the entry.
    pub fn load(id: &str, entry: &KeyEntry, vault: &dyn SecretSource) -> Result<Self, KeyError> {
        if entry.kind != KeyKind::VaultKey {
            return Err(KeyError::NoSuchKey);
        }
        let public = entry.public()?;
        let secret_id = seed_secret_id(id).ok_or(KeyError::NoSuchKey)?;
        let secret = vault.get(&secret_id)?.ok_or(KeyError::NoSuchKey)?;
        let seed: Zeroizing<[u8; SEED_LENGTH]> = Zeroizing::new(
            <[u8; SEED_LENGTH]>::try_from(secret.expose()).map_err(|_| KeyError::Damaged)?,
        );
        drop(secret);
        let mut key = Self::from_seed(&seed, public.comment().unwrap_or("mimir"))?;
        if key.public.blob() != public.blob() {
            return Err(KeyError::Damaged);
        }
        key.public = public;
        Ok(key)
    }

    /// The key of these 32 bytes, with this comment.
    pub fn from_seed(seed: &[u8; SEED_LENGTH], comment: &str) -> Result<Self, KeyError> {
        let signing = SigningKey::from_bytes(seed);
        let public = PublicKey::ed25519(&signing.verifying_key().to_bytes(), comment)?;
        Ok(Self { signing, public })
    }

    pub fn public(&self) -> &PublicKey {
        &self.public
    }
}

// The agent of one login.

/// What the connections share.
struct Shared {
    /// The key, until the agent ends or the vault it came from is locked
    /// ([`AgentForLogin::tie_to`]): then it is wiped, and every request
    /// gets `SSH_AGENT_FAILURE`.
    key: Mutex<Option<VaultSigningKey>>,
    check: PeerCheck,
    signed: Arc<AtomicUsize>,
}

impl Shared {
    fn key(&self) -> MutexGuard<'_, Option<VaultSigningKey>> {
        self.key.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A lock of the vault wipes the key of a login that is still under way.
impl HeldCopy for Shared {
    fn end(&self) {
        // The key that was there is dropped here, and its secret wiped.
        *self.key() = None;
    }
}

/// The agent of one login: served on the current runtime from
/// [`AgentForLogin::start`] until it is stopped or dropped. Then the
/// socket, the public key file and their directory are gone and the key is
/// wiped.
pub struct AgentForLogin {
    socket: PathBuf,
    public_file: PathBuf,
    signed: Arc<AtomicUsize>,
    /// The key and what the connections share, for a lock of the vault to
    /// wipe ([`AgentForLogin::tie_to`]).
    shared: Arc<Shared>,
    task: JoinHandle<()>,
    /// Last, so that it goes after the task is told to end.
    directory: PrivateDir,
}

impl fmt::Debug for AgentForLogin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentForLogin")
            .field("socket", &self.socket)
            .finish_non_exhaustive()
    }
}

impl AgentForLogin {
    /// Makes a fresh private directory below `runtime`, writes the public
    /// key there (0600), binds the socket (0600) and serves it. Must be
    /// called on a tokio runtime.
    pub fn start(
        runtime: &RuntimeDir,
        key: VaultSigningKey,
        check: PeerCheck,
    ) -> Result<Self, KeyError> {
        let directory = runtime.fresh()?;
        let public_line = format!("{}\n", key.public().line());
        let public_file = directory.write_private(PUBLIC_FILE, public_line.as_bytes())?;
        let socket = directory.path().join(SOCKET_FILE);
        let listener = UnixListener::bind(&socket)?;
        std::fs::set_permissions(
            &socket,
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o600),
        )?;
        let signed = Arc::new(AtomicUsize::new(0));
        let shared = Arc::new(Shared {
            key: Mutex::new(Some(key)),
            check,
            signed: Arc::clone(&signed),
        });
        let task = tokio::spawn(serve(listener, Arc::clone(&shared)));
        Ok(Self {
            socket,
            public_file,
            signed,
            shared,
            task,
            directory,
        })
    }

    /// Ties the key to the vault it came from: a lock of that vault wipes
    /// it, and from then on the agent signs nothing and names no key. Is
    /// the vault locked already, the key is wiped at once.
    pub fn tie_to(&self, vault: &Vault) {
        let shared: Weak<Shared> = Arc::downgrade(&self.shared);
        let copy: Weak<dyn HeldCopy> = shared;
        vault.hold(copy);
    }

    /// Whether the agent still holds its key.
    pub fn holds_key(&self) -> bool {
        self.shared.key().is_some()
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    pub fn public_key_file(&self) -> &Path {
        &self.public_file
    }

    /// The directory of socket and public key.
    pub fn directory(&self) -> &Path {
        self.directory.path()
    }

    /// How many signatures were given.
    pub fn signatures(&self) -> usize {
        self.signed.load(Ordering::SeqCst).min(MAX_SIGNATURES)
    }

    /// What `ssh` gets for this login: this agent and this key only, and
    /// no forwarding of any agent.
    pub fn ssh_arguments(&self) -> Vec<OsString> {
        let mut agent = OsString::from("IdentityAgent=");
        agent.push(self.socket.as_os_str());
        let mut arguments: Vec<OsString> = vec![
            "-o".into(),
            agent,
            "-o".into(),
            "IdentitiesOnly=yes".into(),
            "-i".into(),
            self.public_file.clone().into_os_string(),
            "-o".into(),
            "ForwardAgent=no".into(),
        ];
        crate::ssh_keys::only_this_key(&mut arguments);
        arguments
    }

    /// Ends the agent now: once the master is up or `ssh` has ended.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for AgentForLogin {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(listener: UnixListener, shared: Arc<Shared>) {
    let me = rustix::process::getuid().as_raw();
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            Some(_) = connections.join_next() => {}
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    tokio::time::sleep(ACCEPT_PAUSE).await;
                    continue;
                };
                if connections.len() >= MAX_CONNECTIONS {
                    continue;
                }
                // Only this user, and only a process the system names, by its
                // word alone: the `ssh` this serves runs outside every box.
                let peer = stream
                    .peer_cred()
                    .ok()
                    .filter(|peer| peer.uid() == me)
                    .and_then(|peer| peer.pid())
                    .and_then(|pid| u32::try_from(pid).ok())
                    .filter(|pid| *pid > 0);
                let Some(peer) = peer else {
                    continue;
                };
                connections.spawn(connection(stream, peer, Arc::clone(&shared)));
            }
        }
    }
}

/// One client: checked once, then message by message until it goes.
async fn connection(mut stream: UnixStream, peer: u32, shared: Arc<Shared>) {
    let check = Arc::clone(&shared.check);
    let allowed = tokio::task::spawn_blocking(move || (*check)(peer))
        .await
        .unwrap_or(false);
    if !allowed {
        return;
    }
    loop {
        let Ok(Some(message)) = timeout(READ_PATIENCE, read_message(&mut stream)).await else {
            return;
        };
        let answer = answer(&message, &shared);
        let mut framed = Vec::with_capacity(4 + answer.len());
        put_string(&mut framed, &answer);
        if !matches!(
            timeout(WRITE_PATIENCE, stream.write_all(&framed)).await,
            Ok(Ok(()))
        ) {
            return;
        }
    }
}

/// One message: its length (4 bytes, big endian) and that many bytes.
/// `None` at the end of the connection or for a length of 0 or over
/// [`MAX_MESSAGE`].
async fn read_message(stream: &mut UnixStream) -> Option<Vec<u8>> {
    let mut length = [0_u8; 4];
    stream.read_exact(&mut length).await.ok()?;
    let length = usize::try_from(u32::from_be_bytes(length)).ok()?;
    if length == 0 || length > MAX_MESSAGE {
        return None;
    }
    let mut message = vec![0_u8; length];
    stream.read_exact(&mut message).await.ok()?;
    Some(message)
}

/// The answer to one message, without its length.
fn answer(message: &[u8], shared: &Shared) -> Vec<u8> {
    let Some((&kind, rest)) = message.split_first() else {
        return vec![AGENT_FAILURE];
    };
    let held = shared.key();
    let Some(key) = held.as_ref() else {
        return vec![AGENT_FAILURE];
    };
    let answered = match kind {
        REQUEST_IDENTITIES if rest.is_empty() => Some(identities(key)),
        SIGN_REQUEST => sign(rest, key, &shared.signed),
        _ => None,
    };
    answered.unwrap_or_else(|| vec![AGENT_FAILURE])
}

fn identities(key: &VaultSigningKey) -> Vec<u8> {
    let mut answer = vec![IDENTITIES_ANSWER];
    answer.extend_from_slice(&1_u32.to_be_bytes());
    put_string(&mut answer, key.public().blob());
    put_string(&mut answer, key.public().comment().unwrap_or("").as_bytes());
    answer
}

/// A signature for a sign request of this key with flags 0 over the data
/// of a public key login with it, while the login has signatures left.
fn sign(request: &[u8], key: &VaultSigningKey, signed: &AtomicUsize) -> Option<Vec<u8>> {
    let mut rest = request;
    let blob = read_string(&mut rest)?;
    let data = read_string(&mut rest)?;
    let (flags, rest) = rest.split_first_chunk::<4>()?;
    if !rest.is_empty() || u32::from_be_bytes(*flags) != 0 {
        return None;
    }
    let public = key.public();
    if blob != public.blob() || !is_login_data(data, public) {
        return None;
    }
    // A signature is counted before it is made; the ninth is never made.
    signed
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |given| {
            (given < MAX_SIGNATURES).then_some(given + 1)
        })
        .ok()?;
    let signature = key.signing.sign(data).to_bytes();
    let mut blob = Vec::with_capacity(4 + ED25519.len() + 4 + signature.len());
    put_string(&mut blob, ED25519.as_bytes());
    put_string(&mut blob, &signature);
    let mut answer = vec![SIGN_RESPONSE];
    put_string(&mut answer, &blob);
    Some(answer)
}

/// Whether `data` is what a client signs to log in with this key (RFC
/// 4252, section 7): the session identifier, `SSH_MSG_USERAUTH_REQUEST`,
/// a user, the service `ssh-connection`, the method `publickey`, TRUE,
/// the algorithm `ssh-ed25519` and exactly this key, nothing after; or the
/// same with the method `publickey-hostbound-v00@openssh.com` and the host
/// key of the server after the key, nothing after that.
pub fn is_login_data(data: &[u8], public: &PublicKey) -> bool {
    if public.key_type() != KeyType::Ed25519 {
        return false;
    }
    let mut rest = data;
    let Some(session) = read_string(&mut rest) else {
        return false;
    };
    if session.is_empty() || session.len() > MAX_SESSION_ID {
        return false;
    }
    let Some((&USERAUTH_REQUEST, after)) = rest.split_first() else {
        return false;
    };
    rest = after;
    let Some(user) = read_string(&mut rest) else {
        return false;
    };
    if user.is_empty() {
        return false;
    }
    if read_string(&mut rest) != Some(b"ssh-connection".as_slice()) {
        return false;
    }
    // OpenSSH 8.9 and later bind the login to the host key of the server
    // where the server offers it: another method name, and the host key
    // after the user's key.
    let bound = match read_string(&mut rest) {
        Some(b"publickey") => false,
        Some(HOSTBOUND) => true,
        _ => return false,
    };
    let Some((&1, after)) = rest.split_first() else {
        return false;
    };
    rest = after;
    if read_string(&mut rest) != Some(ED25519.as_bytes())
        || read_string(&mut rest) != Some(public.blob())
    {
        return false;
    }
    if bound {
        match read_string(&mut rest) {
            Some(host_key) if !host_key.is_empty() && host_key.len() <= MAX_HOST_KEY => {}
            _ => return false,
        }
    }
    rest.is_empty()
}

/// The method of a login bound to the host key (OpenSSH, PROTOCOL,
/// "publickey-hostbound@openssh.com").
const HOSTBOUND: &[u8] = b"publickey-hostbound-v00@openssh.com";

/// The longest host key a bound login may name; an RSA key of 16384 bits
/// takes a little over 2 KiB.
const MAX_HOST_KEY: usize = 4096;

#[cfg(test)]
mod tests {
    use super::*;

    /// Finding M13: once the `ssh` of a login has ended, its number may be
    /// another process's.
    #[test]
    fn a_process_that_got_the_number_of_the_bound_ssh_is_not_let_through() {
        let me = std::process::id();
        let bound = SshProcess::new();
        bound.bind(me);
        assert!((bound.check())(me));

        // The bound process had this number and started earlier.
        let earlier = SshProcess::new();
        let had_it = ProcessId::of(me).unwrap().an_earlier_one();
        earlier.0.set(had_it).unwrap();
        assert!(!(earlier.check())(me));
    }
}
