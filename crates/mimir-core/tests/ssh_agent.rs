//! Mimir's own SSH agent for a key in the vault (`docs/SPEC.md`,
//! "SSH-Schlüssel: auf dem Hardware-Schlüssel und im Tresor"): spoken to
//! directly in the agent protocol, and once through OpenSSH's `ssh-add`.

use std::collections::BTreeMap;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ed25519_dalek::{Signature, VerifyingKey};
use mimir_core::secrets::{Secret, SecretError, SecretId, SecretSource, Vault};
use mimir_core::ssh_agent::{
    is_login_data, AgentForLogin, PeerCheck, SshProcess, VaultSigningKey, MAX_MESSAGE,
    MAX_SIGNATURES,
};
use mimir_core::ssh_keys::{seed_secret_id, KeyError, KeyKind, KeyStore, PublicKey, RuntimeDir};
use mimir_core::store::Store;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::time::timeout;

const FAILURE: u8 = 5;
const IDENTITIES_ANSWER: u8 = 12;
const SIGN_RESPONSE: u8 = 14;

/// A seed made up for the tests; not a key of anyone.
const SEED: [u8; 32] = [42; 32];

fn key() -> VaultSigningKey {
    VaultSigningKey::from_seed(&SEED, "mimir-test").unwrap()
}

fn allow_all() -> PeerCheck {
    Arc::new(|_: u32| true)
}

struct Running {
    _place: tempfile::TempDir,
    runtime: RuntimeDir,
    agent: AgentForLogin,
}

fn start(check: PeerCheck) -> Running {
    let place = tempfile::tempdir().unwrap();
    let runtime = RuntimeDir::open(&place.path().join("run").join("ssh-keys")).unwrap();
    let agent = AgentForLogin::start(&runtime, key(), check).unwrap();
    Running {
        _place: place,
        runtime,
        agent,
    }
}

fn string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_be_bytes());
    out.extend_from_slice(bytes);
}

fn read_string<'a>(input: &mut &'a [u8]) -> &'a [u8] {
    let (length, rest) = input.split_at(4);
    let length = u32::from_be_bytes(length.try_into().unwrap()) as usize;
    let (string, rest) = rest.split_at(length);
    *input = rest;
    string
}

/// Sends one message and reads one answer; `None` if the agent closed the
/// connection instead.
async fn ask(stream: &mut UnixStream, message: &[u8]) -> Option<Vec<u8>> {
    let mut framed = Vec::new();
    string(&mut framed, message);
    stream.write_all(&framed).await.ok()?;
    read_answer(stream).await
}

async fn read_answer(stream: &mut UnixStream) -> Option<Vec<u8>> {
    let mut length = [0_u8; 4];
    timeout(Duration::from_secs(5), stream.read_exact(&mut length))
        .await
        .ok()?
        .ok()?;
    let mut answer = vec![0_u8; u32::from_be_bytes(length) as usize];
    timeout(Duration::from_secs(5), stream.read_exact(&mut answer))
        .await
        .ok()?
        .ok()?;
    Some(answer)
}

async fn connect(agent: &AgentForLogin) -> UnixStream {
    UnixStream::connect(agent.socket()).await.unwrap()
}

/// What `ssh` signs to log in with `blob` as `user` (RFC 4252, 7).
fn login_data(blob: &[u8], user: &str, method: &str) -> Vec<u8> {
    let mut data = Vec::new();
    string(&mut data, &[7; 32]);
    data.push(50);
    string(&mut data, user.as_bytes());
    string(&mut data, b"ssh-connection");
    string(&mut data, method.as_bytes());
    data.push(1);
    string(&mut data, b"ssh-ed25519");
    string(&mut data, blob);
    data
}

fn sign_request(blob: &[u8], data: &[u8], flags: u32) -> Vec<u8> {
    let mut request = vec![13];
    string(&mut request, blob);
    string(&mut request, data);
    request.extend_from_slice(&flags.to_be_bytes());
    request
}

/// The signature in a sign response, checked against the public key.
fn verified(answer: &[u8], public: &PublicKey, data: &[u8]) -> bool {
    let Some((&SIGN_RESPONSE, mut rest)) = answer.split_first() else {
        return false;
    };
    let mut blob = read_string(&mut rest);
    assert!(rest.is_empty());
    assert_eq!(read_string(&mut blob), b"ssh-ed25519");
    let signature: [u8; 64] = read_string(&mut blob).try_into().unwrap();
    assert!(blob.is_empty());
    let verifying = VerifyingKey::from_bytes(&public.ed25519_point()).unwrap();
    verifying
        .verify_strict(data, &Signature::from_bytes(&signature))
        .is_ok()
}

/// A master password made up for the tests of the lock.
const LOCK_MASTER: &[u8] = b"not-a-real-master-password";

/// A vault in a directory of its own, set up and open.
fn open_vault_for_lock(place: &tempfile::TempDir) -> Vault {
    let vault = Vault::open(&place.path().join("vault"));
    vault.set_up(&Secret::new(LOCK_MASTER.to_vec())).unwrap();
    vault
}

#[tokio::test]
async fn a_lock_of_the_vault_wipes_the_key_of_a_login_under_way() {
    let running = start(allow_all());
    let place = tempfile::tempdir().unwrap();
    let vault = open_vault_for_lock(&place);
    running.agent.tie_to(&vault);
    let public = key().public().clone();
    let data = login_data(public.blob(), "me", "publickey");
    let request = sign_request(public.blob(), &data, 0);
    let mut stream = connect(&running.agent).await;
    let answer = ask(&mut stream, &request).await.unwrap();
    assert!(verified(&answer, &public, &data));
    assert!(running.agent.holds_key());

    vault.lock();
    assert!(!running.agent.holds_key());
    // On the connection that stands and on a new one: nothing is signed,
    // and no key is named.
    assert_eq!(ask(&mut stream, &request).await, Some(vec![FAILURE]));
    assert_eq!(ask(&mut stream, &[11]).await, Some(vec![FAILURE]));
    let mut fresh = connect(&running.agent).await;
    assert_eq!(ask(&mut fresh, &request).await, Some(vec![FAILURE]));
    // The vault opened again does not bring the key back.
    vault.unlock(&Secret::new(LOCK_MASTER.to_vec())).unwrap();
    assert!(!running.agent.holds_key());
    assert_eq!(ask(&mut fresh, &request).await, Some(vec![FAILURE]));
    assert_eq!(running.agent.signatures(), 1);
}

#[tokio::test]
async fn an_agent_tied_to_a_vault_that_is_locked_already_holds_no_key() {
    let running = start(allow_all());
    let place = tempfile::tempdir().unwrap();
    let vault = open_vault_for_lock(&place);
    vault.lock();
    running.agent.tie_to(&vault);
    assert!(!running.agent.holds_key());
    let mut stream = connect(&running.agent).await;
    assert_eq!(ask(&mut stream, &[11]).await, Some(vec![FAILURE]));
}

#[tokio::test]
async fn the_identities_are_exactly_the_one_key() {
    let running = start(allow_all());
    let mut stream = connect(&running.agent).await;
    let answer = ask(&mut stream, &[11]).await.unwrap();
    let public = key().public().clone();
    let mut expected = vec![IDENTITIES_ANSWER, 0, 0, 0, 1];
    string(&mut expected, public.blob());
    string(&mut expected, b"mimir-test");
    assert_eq!(answer, expected);
}

#[tokio::test]
async fn a_login_with_the_key_gets_a_signature_that_verifies() {
    let running = start(allow_all());
    let public = key().public().clone();
    let data = login_data(public.blob(), "me", "publickey");
    let mut stream = connect(&running.agent).await;
    let answer = ask(&mut stream, &sign_request(public.blob(), &data, 0))
        .await
        .unwrap();
    assert!(verified(&answer, &public, &data));
    assert_eq!(running.agent.signatures(), 1);
}

#[tokio::test]
async fn everything_else_gets_failure() {
    let running = start(allow_all());
    let public = key().public().clone();
    let other = VaultSigningKey::from_seed(&[1; 32], "other").unwrap();
    let data = login_data(public.blob(), "me", "publickey");
    let mut trailing = data.clone();
    trailing.push(0);
    let mut extension = vec![27];
    string(&mut extension, b"session-bind@openssh.com");
    let mut add = vec![17];
    string(&mut add, b"ssh-ed25519");
    string(&mut add, &[0; 32]);
    let mut lock = vec![22];
    string(&mut lock, b"passphrase");
    let mut remove = vec![18];
    string(&mut remove, public.blob());
    let refused: Vec<Vec<u8>> = vec![
        // Another key.
        sign_request(
            other.public().blob(),
            &login_data(other.public().blob(), "me", "publickey"),
            0,
        ),
        // Flags of any kind, the SHA-2 ones included.
        sign_request(public.blob(), &data, 1),
        sign_request(public.blob(), &data, 2),
        sign_request(public.blob(), &data, 4),
        // Data that is no login with this key.
        sign_request(public.blob(), b"anything at all", 0),
        sign_request(public.blob(), &trailing, 0),
        sign_request(
            public.blob(),
            &login_data(public.blob(), "me", "password"),
            0,
        ),
        sign_request(
            public.blob(),
            &login_data(other.public().blob(), "me", "publickey"),
            0,
        ),
        sign_request(
            public.blob(),
            &login_data(public.blob(), "", "publickey"),
            0,
        ),
        // A sign request with a byte too many.
        [sign_request(public.blob(), &data, 0), vec![0]].concat(),
        // Requests the agent does not serve.
        add,
        remove,
        vec![19],
        lock,
        vec![23],
        extension,
        vec![11, 0],
        vec![200],
        vec![0],
    ];
    let mut stream = connect(&running.agent).await;
    for request in refused {
        assert_eq!(
            ask(&mut stream, &request).await.unwrap(),
            [FAILURE],
            "served, though it must not be: {request:?}"
        );
    }
    assert_eq!(running.agent.signatures(), 0);
    // The connection is still good for what is served.
    assert_eq!(ask(&mut stream, &[11]).await.unwrap()[0], IDENTITIES_ANSWER);
}

#[tokio::test]
async fn a_process_that_fails_the_check_gets_nothing() {
    let refused = start(Arc::new(|_: u32| false));
    let mut stream = connect(&refused.agent).await;
    assert_eq!(ask(&mut stream, &[11]).await, None);

    // Before the ssh of the login is named, nobody passes.
    let ssh = SshProcess::new();
    let running = start(ssh.check());
    let mut stream = connect(&running.agent).await;
    assert_eq!(ask(&mut stream, &[11]).await, None);

    // This test is its own client: once it is named as the ssh, it passes.
    ssh.bind(std::process::id());
    let mut stream = connect(&running.agent).await;
    assert_eq!(ask(&mut stream, &[11]).await.unwrap()[0], IDENTITIES_ANSWER);
}

#[tokio::test]
async fn the_ninth_signature_is_refused() {
    let running = start(allow_all());
    let public = key().public().clone();
    let data = login_data(public.blob(), "me", "publickey");
    let request = sign_request(public.blob(), &data, 0);
    let mut stream = connect(&running.agent).await;
    for _ in 0..MAX_SIGNATURES {
        let answer = ask(&mut stream, &request).await.unwrap();
        assert!(verified(&answer, &public, &data));
    }
    assert_eq!(ask(&mut stream, &request).await.unwrap(), [FAILURE]);
    // A new connection does not start the count again.
    let mut again = connect(&running.agent).await;
    assert_eq!(ask(&mut again, &request).await.unwrap(), [FAILURE]);
    assert_eq!(running.agent.signatures(), MAX_SIGNATURES);
}

#[tokio::test]
async fn a_message_that_is_too_long_ends_the_connection() {
    let running = start(allow_all());
    let mut stream = connect(&running.agent).await;
    let length = u32::try_from(MAX_MESSAGE + 1).unwrap();
    stream.write_all(&length.to_be_bytes()).await.unwrap();
    assert_eq!(read_answer(&mut stream).await, None);
}

#[tokio::test]
async fn socket_and_public_key_are_private_and_gone_after_stop() {
    let running = start(allow_all());
    let agent = &running.agent;
    let directory = agent.directory().to_owned();
    assert_eq!(directory.parent().unwrap(), running.runtime.path());
    assert_eq!(std::fs::metadata(&directory).unwrap().mode() & 0o777, 0o700);
    let socket = std::fs::symlink_metadata(agent.socket()).unwrap();
    assert!(socket.file_type().is_socket());
    assert_eq!(socket.mode() & 0o777, 0o600);
    assert_eq!(
        std::fs::read_to_string(agent.public_key_file()).unwrap(),
        format!("{}\n", key().public().line())
    );
    assert_eq!(
        std::fs::metadata(agent.public_key_file()).unwrap().mode() & 0o777,
        0o600
    );
    assert_eq!(
        agent.ssh_arguments(),
        [
            "-o".to_owned(),
            format!("IdentityAgent={}", agent.socket().display()),
            "-o".to_owned(),
            "IdentitiesOnly=yes".to_owned(),
            "-i".to_owned(),
            agent.public_key_file().display().to_string(),
            "-o".to_owned(),
            "ForwardAgent=no".to_owned(),
            // This key alone (docs/SPEC.md, "Nur der gewählte Schlüssel").
            "-o".to_owned(),
            "PreferredAuthentications=publickey".to_owned(),
            "-o".to_owned(),
            "PasswordAuthentication=no".to_owned(),
            "-o".to_owned(),
            "KbdInteractiveAuthentication=no".to_owned(),
            "-o".to_owned(),
            "PKCS11Provider=none".to_owned(),
        ]
        .map(std::ffi::OsString::from)
    );
    let Running {
        _place,
        runtime,
        agent,
    } = running;
    let socket = agent.socket().to_owned();
    agent.stop();
    assert!(!socket.exists());
    assert!(!directory.exists());
    assert!(std::fs::read_dir(runtime.path()).unwrap().next().is_none());
}

#[test]
fn login_data_is_recognised_exactly() {
    let public = key().public().clone();
    assert!(is_login_data(
        &login_data(public.blob(), "me", "publickey"),
        &public
    ));
    assert!(!is_login_data(
        &login_data(public.blob(), "me", "hostbased"),
        &public
    ));
    // The same with an empty session identifier in the place of 32 bytes.
    let mut no_session = Vec::new();
    string(&mut no_session, b"");
    no_session.extend_from_slice(&login_data(public.blob(), "me", "publickey")[36..]);
    assert!(!is_login_data(&no_session, &public));
}

// The key out of the vault.

#[derive(Default)]
struct Memory {
    secrets: Mutex<BTreeMap<String, Vec<u8>>>,
    locked: Mutex<bool>,
}

impl SecretSource for Memory {
    fn name(&self) -> &'static str {
        "memory"
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        if *self.locked.lock().unwrap() {
            return Err(SecretError::Locked);
        }
        Ok(self
            .secrets
            .lock()
            .unwrap()
            .get(id.as_str())
            .cloned()
            .map(Secret::new))
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        self.secrets
            .lock()
            .unwrap()
            .insert(id.as_str().to_owned(), secret.expose().to_vec());
        Ok(())
    }

    fn delete(&self, id: &SecretId) -> Result<bool, SecretError> {
        Ok(self.secrets.lock().unwrap().remove(id.as_str()).is_some())
    }

    fn kept(&self) -> Result<Vec<SecretId>, SecretError> {
        Ok(Vec::new())
    }
}

#[test]
fn the_key_out_of_the_vault_is_the_key_of_its_entry() {
    let place = tempfile::tempdir().unwrap();
    let store = Store::open(&place.path().join("data")).unwrap();
    let keys = KeyStore::new(&store);
    let vault = Memory::default();
    let made = keys.create_vault_key("Pi", &vault).unwrap();
    let entry = made.value.clone().unwrap();
    let loaded = VaultSigningKey::load(&made.id, &entry, &vault).unwrap();
    assert_eq!(loaded.public(), &entry.public().unwrap());
    // Printing it shows nothing secret.
    let shown = format!("{loaded:?}");
    assert!(shown.contains(&entry.fingerprint));

    // A seed that does not make the key of the entry is no key.
    let id = seed_secret_id(&made.id).unwrap();
    vault.put(&id, &Secret::new(vec![9; 32])).unwrap();
    assert!(matches!(
        VaultSigningKey::load(&made.id, &entry, &vault),
        Err(KeyError::Damaged)
    ));
    vault.put(&id, &Secret::new(vec![9; 31])).unwrap();
    assert!(matches!(
        VaultSigningKey::load(&made.id, &entry, &vault),
        Err(KeyError::Damaged)
    ));
    // An entry of a key on a hardware key has no seed to sign with.
    let mut hardware = entry.clone();
    hardware.kind = KeyKind::HardwareKey {
        verify_required: true,
    };
    assert!(VaultSigningKey::load(&made.id, &hardware, &vault).is_err());
    // A locked vault gives nothing, and nothing takes its place.
    *vault.locked.lock().unwrap() = true;
    assert!(matches!(
        VaultSigningKey::load(&made.id, &entry, &vault),
        Err(KeyError::Secret(SecretError::Locked))
    ));
}

// OpenSSH's own client of the agent.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_add_lists_exactly_the_one_key() {
    if std::process::Command::new("ssh-add")
        .arg("-?")
        .output()
        .is_err()
    {
        eprintln!("skipped: ssh-add is not installed");
        return;
    }
    // ssh-add is bound as the ssh of the login, as the core binds its
    // ssh: a shell that waits for the binding and then becomes ssh-add.
    let ssh = SshProcess::new();
    let running = start(ssh.check());
    let socket = running.agent.socket().to_owned();
    let child = std::process::Command::new("/bin/sh")
        .args(["-c", "read go; exec ssh-add -L"])
        .env("SSH_AUTH_SOCK", &socket)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    ssh.bind(child.id());
    let listed = tokio::task::spawn_blocking(move || {
        let mut child = child;
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), b"go\n").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    })
    .await
    .unwrap();
    assert_eq!(listed, format!("{}\n", key().public().line()));

    // A child of the bound process gets nothing: here this test is bound,
    // and ssh-add is its child (finding H3 of the review of 22 December
    // 2026: a jump of the user's own settings is such a child of the ssh
    // of the login).
    let ssh = SshProcess::new();
    ssh.bind(std::process::id());
    let running = start(ssh.check());
    let socket = running.agent.socket().to_owned();
    let refused = tokio::task::spawn_blocking(move || {
        std::process::Command::new("ssh-add")
            .arg("-L")
            .env("SSH_AUTH_SOCK", &socket)
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(!refused.status.success());
    assert!(refused.stdout.is_empty());
}

/// What OpenSSH 8.9 and later sign when the server offers
/// `publickey-hostbound@openssh.com`: the method
/// `publickey-hostbound-v00@openssh.com` and, after the key, the host key
/// of the server (the login through the test sshd was refused without it).
#[test]
fn a_login_bound_to_the_host_key_is_login_data_and_nothing_after_it() {
    let public = key().public().clone();
    let host_key = {
        let mut blob = Vec::new();
        string(&mut blob, b"ssh-ed25519");
        string(&mut blob, &[9; 32]);
        blob
    };
    let mut bound = login_data(public.blob(), "dev", "publickey-hostbound-v00@openssh.com");
    string(&mut bound, &host_key);
    assert!(is_login_data(&bound, &public));
    // Without the host key, with an empty one, or with more after it: no.
    let unbound = login_data(public.blob(), "dev", "publickey-hostbound-v00@openssh.com");
    assert!(!is_login_data(&unbound, &public));
    let mut empty = unbound.clone();
    string(&mut empty, b"");
    assert!(!is_login_data(&empty, &public));
    let mut more = bound.clone();
    more.push(0);
    assert!(!is_login_data(&more, &public));
    // The plain method takes no host key after the key.
    let mut plain = login_data(public.blob(), "dev", "publickey");
    string(&mut plain, &host_key);
    assert!(!is_login_data(&plain, &public));
}
