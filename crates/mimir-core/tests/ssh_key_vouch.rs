//! The entry of an SSH key of Mimir's is held against the vault before
//! anything of it is offered for a host (finding SF-2 of the audit of 25
//! December 2026; `docs/SPEC.md`, "Der Eintrag wird am Tresor geprüft").
//!
//! The whole way through the core, with a real vault and a real store in a
//! directory of the test's own. No key stands in this file: the keys are
//! made by the core, and the "planted" public key is that of a second key
//! the core made.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use mimir_core::askpass::AskpassListener;
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshKeyInfo, SshKeyStanding};
use mimir_proto::{Event, Request, Response, SecretText, SshKeygenOutcome};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(30);
const MASTER: &str = "a master password of the test";

struct Places {
    directory: tempfile::TempDir,
}

impl Places {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("a temporary directory");
        for private in ["run", "audit"] {
            let path = directory.path().join(private);
            std::fs::create_dir(&path).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        Self { directory }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    /// A core with a vault, a store and the log of the logins. `run` names
    /// its socket: each core of a test has its own. Whoever holds the
    /// events keeps them until the core has stopped.
    fn core(&self, run: &str) -> (Core, Receiver<Event>) {
        self.core_with_keygen(run, Path::new("ssh-keygen"))
    }

    /// The same, with this program as `ssh-keygen`.
    fn core_with_keygen(&self, run: &str, keygen: &Path) -> (Core, Receiver<Event>) {
        let listener = AskpassListener::bind(
            &self.path("run").join(format!("{run}.sock")),
            &self.path("audit"),
            Path::new("/bin/false"),
        )
        .expect("the socket of the helper is bound");
        Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            data: Some(self.path("data")),
            vault: Some(self.path("vault")),
            askpass: Some(listener),
            ssh_keys: Some(self.path("run").join("mimir-rs").join("ssh-keys")),
            ssh_keygen: keygen.to_owned(),
            ..CoreOptions::default()
        })
    }

    /// The file of the entry of a key.
    fn entry_file(&self, id: &str) -> PathBuf {
        self.path("data").join("ssh_key").join(format!("{id}.json"))
    }
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

async fn made(core: &Core, name: &str) -> SshKeyInfo {
    let request = Request::MakeVaultSshKey {
        name: name.to_owned(),
    };
    match ask(core, request).await {
        Response::SshKeyMade { key } => *key,
        other => panic!("no key: {other:?}"),
    }
}

async fn listed(core: &Core) -> Vec<SshKeyInfo> {
    match ask(core, Request::ListSshKeys {}).await {
        Response::SshKeys { keys } => keys,
        other => panic!("no list: {other:?}"),
    }
}

fn of<'a>(keys: &'a [SshKeyInfo], id: &str) -> &'a SshKeyInfo {
    keys.iter()
        .find(|key| key.id == id)
        .expect("the key is listed")
}

/// What a process of the user's does: the public key and the fingerprint of
/// another key into the file of this one; name, kind and the rest stay.
fn plant(file: &Path, other: &SshKeyInfo) {
    let mut entry: serde_json::Value =
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    entry["value"]["public_key"] = other.public_key.clone().into();
    entry["value"]["fingerprint"] = other.fingerprint.clone().into();
    std::fs::write(file, serde_json::to_vec_pretty(&entry).unwrap()).unwrap();
}

/// Fails where the window is told of a key by its entry alone
/// (`key_login::info` as it was: the command made from whatever the file
/// says), or where `key_vouch::standing` does not make the public key anew
/// from the seed in the vault.
#[tokio::test]
async fn a_planted_public_key_is_not_offered_as_the_users_key() {
    let places = Places::new();
    let (core, _events) = places.core("first");
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(&core, Request::SetUpVault { master }).await,
        Response::Done
    );
    let mine = made(&core, "Laptop").await;
    let other = made(&core, "Other").await;
    assert_eq!(mine.standing, SshKeyStanding::Checked);
    assert!(mine
        .command()
        .is_some_and(|command| command.contains(&mine.public_key)));

    // As made, both are the vault's keys.
    let keys = listed(&core).await;
    assert_eq!(of(&keys, &mine.id), &mine);
    assert_eq!(of(&keys, &other.id), &other);

    plant(&places.entry_file(&mine.id), &other);

    // With the vault open the seed says which key it is: not this one.
    let keys = listed(&core).await;
    let planted = of(&keys, &mine.id);
    assert_eq!(planted.standing, SshKeyStanding::NotTheVaultKey);
    assert_eq!(planted.name, "Laptop", "under the user's name for it");
    assert_eq!(planted.command(), None);
    assert_eq!(planted.install_command, "");
    assert_eq!(planted.public_key, "", "nothing of the planted line");
    assert_eq!(planted.fingerprint, "");
    // The other key is untouched.
    assert_eq!(of(&keys, &other.id), &other);

    // With the vault locked the seal this run read says the same of the
    // changed entry (it is not what was sealed), and keeps the other one.
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    let keys = listed(&core).await;
    let planted = of(&keys, &mine.id);
    assert_eq!(planted.standing, SshKeyStanding::NotCheckable);
    assert_eq!(planted.command(), None);
    assert_eq!(planted.public_key, "");
    assert_eq!(of(&keys, &other.id), &other);

    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// A run that never had the vault open cannot check anything: every key is
/// shown without a command, and says so. Fails where a locked vault is
/// taken for "nothing to check".
#[tokio::test]
async fn with_the_vault_locked_since_the_start_no_key_has_a_command() {
    let places = Places::new();
    let mine = {
        let (core, _events) = places.core("first");
        let master = SecretText::new(MASTER.to_owned());
        assert_eq!(
            ask(&core, Request::SetUpVault { master }).await,
            Response::Done
        );
        let mine = made(&core, "Laptop").await;
        timeout(PATIENCE, core.stop()).await.expect("stops in time");
        mine
    };

    let (core, _events) = places.core("second");
    let keys = listed(&core).await;
    let locked = of(&keys, &mine.id);
    assert_eq!(locked.standing, SshKeyStanding::NotCheckable);
    assert_eq!(locked.command(), None);
    assert_eq!(locked.public_key, "");
    assert_eq!(locked.fingerprint, mine.fingerprint, "shown, as unchecked");

    // Opened, it is checked again, and is the key it was.
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(&core, Request::UnlockVault { master }).await,
        Response::Done
    );
    assert_eq!(of(&listed(&core).await, &mine.id), &mine);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Finding SO-11 of the review of 25 December 2026: an entry whose seed
/// fits and whose seal does not (the name changed outside Mimir) was sealed
/// anew without a word. Fails where `key_vouch::listed` seals an entry that
/// has a seal over something else, or shows the name the file says now.
#[tokio::test]
async fn a_name_changed_outside_is_not_sealed_and_the_sealed_name_is_shown() {
    let places = Places::new();
    let (core, _events) = places.core("first");
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(&core, Request::SetUpVault { master }).await,
        Response::Done
    );
    let staging = made(&core, "staging").await;
    let file = places.entry_file(&staging.id);
    let mut entry: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    entry["value"]["name"] = "prod".into();
    std::fs::write(&file, serde_json::to_vec_pretty(&entry).unwrap()).unwrap();

    let keys = listed(&core).await;
    let shown = of(&keys, &staging.id);
    assert_eq!(shown.name, "staging", "the name that was sealed");
    assert_eq!(shown.standing, SshKeyStanding::ShownAsSealed);
    assert_eq!(shown.command(), staging.command(), "it is the same key");
    // Not sealed anew: with the vault locked the changed file is no entry
    // a seal vouches for.
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    let keys = listed(&core).await;
    assert_eq!(
        of(&keys, &staging.id).standing,
        SshKeyStanding::NotCheckable
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

fn string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_be_bytes());
    out.extend_from_slice(bytes);
}

/// The public blob of a made-up key on a hardware key with this point.
fn sk_blob(point: u8) -> Vec<u8> {
    let mut blob = Vec::new();
    string(&mut blob, b"sk-ssh-ed25519@openssh.com");
    string(&mut blob, &[point; 32]);
    string(&mut blob, b"ssh:");
    blob
}

/// A stand-in for `ssh-keygen`: it writes a handle whose head names the
/// key with the point `in_handle`, and beside it the public line of the key
/// with the point `in_public`, with Mimir's comment for `name`. No key
/// stands here: the points are one byte repeated.
fn fake_keygen(directory: &Path, name: &str, in_handle: u8, in_public: u8) -> PathBuf {
    let mut bytes = b"openssh-key-v1\0".to_vec();
    string(&mut bytes, b"none");
    string(&mut bytes, b"none");
    string(&mut bytes, b"");
    bytes.extend_from_slice(&1_u32.to_be_bytes());
    string(&mut bytes, &sk_blob(in_handle));
    string(&mut bytes, &[7; 120]);
    let encoded = STANDARD.encode(bytes);
    let mut handle = String::from("-----BEGIN OPENSSH PRIVATE KEY-----\n"); // gitleaks:allow (the first line of the format, not a key)
    for line in encoded.as_bytes().chunks(70) {
        handle.push_str(std::str::from_utf8(line).unwrap());
        handle.push('\n');
    }
    handle.push_str("-----END OPENSSH PRIVATE KEY-----\n"); // gitleaks:allow (the last line of the format, not a key)
    let line = format!(
        "sk-ssh-ed25519@openssh.com {} mimir-{name}",
        STANDARD.encode(sk_blob(in_public))
    );
    let path = directory.join(format!("fake-ssh-keygen-{in_handle}-{in_public}"));
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" = -O ]; then exit 0; fi\nout=\nfor word in \"$@\"; do\n  if [ \"$previous\" = -f ]; then out=$word; fi\n  previous=$word\ndone\nprintf '%s' '{handle}' > \"$out\"\nprintf '%s\\n' '{line}' > \"$out.pub\"\nexit 0\n"
    );
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    // A file just written may still be open for writing in a process that
    // another test of this program forked: the system then refuses to run
    // it for a moment (as `tests/ssh_key_login.rs` waits as well).
    for _ in 0..40 {
        let ran = std::process::Command::new(&path)
            .args(["-O", "check"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        match ran {
            Err(error) if error.raw_os_error() == Some(26) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => return path,
        }
    }
    panic!("{} stays busy", path.display());
}

/// Makes a key on the hardware key through the core, and gives back what
/// the window hears when `ssh-keygen` has ended.
async fn hardware_key(core: &Core, events: &mut Receiver<Event>, name: &str) -> SshKeygenOutcome {
    let request = Request::MakeHardwareSshKey {
        name: name.to_owned(),
        verify_required: false,
        columns: 80,
        rows: 24,
    };
    let pane = match ask(core, request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("no pane for ssh-keygen: {other:?}"),
    };
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::SshKeyMade { pane: of, outcome })) if of == pane => return outcome,
            Ok(Some(_)) => {}
            other => panic!("ssh-keygen did not end: {other:?}"),
        }
    }
}

/// Finding SO-9: a hardware key just made was called checked from the
/// `.pub` file `ssh-keygen` left, which a process of the user's can swap
/// in the moment before the user copies the command. Fails where
/// `keep_hardware_key` trusts the public line without holding it against
/// the handle (`key_vouch::made`).
#[tokio::test]
async fn a_hardware_key_whose_public_file_is_not_the_handles_key_is_taken_back() {
    let places = Places::new();
    let swapped = fake_keygen(places.directory.path(), "Stick", 9, 8);
    let (core, mut events) = places.core_with_keygen("first", &swapped);
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(&core, Request::SetUpVault { master }).await,
        Response::Done
    );
    let outcome = hardware_key(&core, &mut events, "Stick").await;
    assert_eq!(outcome, SshKeygenOutcome::Failed);
    assert!(
        listed(&core).await.is_empty(),
        "taken back, with its handle"
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    // The same stand-in with the public line of the handle's own key: made
    // and checked, by the handle and not by trust.
    let sound = fake_keygen(places.directory.path(), "Stick", 9, 9);
    let (core, mut events) = places.core_with_keygen("second", &sound);
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(&core, Request::UnlockVault { master }).await,
        Response::Done
    );
    let SshKeygenOutcome::Made { key } = hardware_key(&core, &mut events, "Stick").await else {
        panic!("no key");
    };
    assert_eq!(key.standing, SshKeyStanding::Checked);
    assert!(key.command().is_some());
    assert_eq!(of(&listed(&core).await, &key.id), &key);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}
