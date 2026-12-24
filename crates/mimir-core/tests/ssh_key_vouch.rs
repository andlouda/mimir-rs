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

use mimir_core::askpass::AskpassListener;
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshKeyInfo, SshKeyStanding};
use mimir_proto::{Event, Request, Response, SecretText};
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
    keys.iter().find(|key| key.id == id).expect("the key is listed")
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
    assert!(mine.command().is_some_and(|command| command.contains(&mine.public_key)));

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
