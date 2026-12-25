//! A core started on a data directory that does not open, end to end
//! (finding SF-1 of the audit of 25 December 2026, and the findings SO-8
//! and SO-12 of the review of its fix).

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use mimir_core::data_place::DataPlace;
use mimir_core::hook_server::HookListener;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{
    ErrorCode, Event, RecordLevel, Request, Response, SecretText, VaultAutoLock, VaultProof,
};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(30);
const MASTER: &str = "a master password of the test";

struct Places {
    _directory: tempfile::TempDir,
    root: PathBuf,
}

impl Places {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let root = std::fs::canonicalize(directory.path()).unwrap();
        let run = root.join("run");
        std::fs::create_dir(&run).unwrap();
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            _directory: directory,
            root,
        }
    }

    /// A core as the program starts it: handed the place of its entries.
    fn core(&self) -> (Core, Receiver<Event>, DataPlace) {
        let hooks = HookListener::bind(&self.root.join("run/hook.sock"), &self.root.join("audit"))
            .expect("the socket is bound");
        let data = self.root.join("data");
        let place = DataPlace::of_program(Some(&data));
        let (core, events) = Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            data: Some(data),
            place: Some(place.clone()),
            vault: Some(self.root.join("vault")),
            hooks: Some(hooks),
            ..CoreOptions::default()
        });
        (core, events, place)
    }

    /// One byte more in `device`.
    fn damage(&self) {
        let device = self.root.join("data/device");
        let mut bytes = std::fs::read(&device).unwrap();
        bytes.push(b'\n');
        std::fs::write(&device, bytes).unwrap();
    }
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

fn master() -> SecretText {
    SecretText::new(MASTER.to_owned())
}

fn refused_as_unavailable(response: &Response) -> bool {
    matches!(
        response,
        Response::Error { code: ErrorCode::Unavailable, message } if message.contains("data directory")
    )
}

/// Fails where the core takes an unusable place for a core without data:
/// the profiles then say "started without a place", the self-lock is the
/// default, and (finding SO-8) the vault can be deleted or said to be gone
/// although nothing that gives a right can be put aside (remove the calls
/// of `vault_end_refused`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_core_on_an_unusable_place_is_strict_and_keeps_its_vault() {
    let places = Places::new();
    {
        let (core, _events, place) = places.core();
        assert!(matches!(place, DataPlace::Open(_)));
        let set_up = Request::SetUpVault { master: master() };
        assert_eq!(ask(&core, set_up).await, Response::Done);
        timeout(PATIENCE, core.stop()).await.expect("stops in time");
    }
    places.damage();

    let (core, _events, place) = places.core();
    assert!(place.unusable().is_some());
    assert!(core.data_place().unusable().is_some(), "the same place");
    // The profiles say why there are none, in the words of the store.
    let listed = ask(&core, Request::ListProfiles {}).await;
    assert!(
        matches!(&listed, Response::Error { message, .. } if message.contains("device")),
        "{listed:?}"
    );
    // The level of the record is the default, and nothing is said of a
    // stored one: none can be read.
    let Response::RecordStatus { status } = ask(&core, Request::RecordStatus {}).await else {
        panic!("no status");
    };
    assert_eq!(
        (status.local, status.local_stored),
        (RecordLevel::Actions, None)
    );
    // The self-lock is the shortest there is.
    let unlock = Request::UnlockVault { master: master() };
    assert_eq!(ask(&core, unlock).await, Response::Done);
    let Response::VaultLocking { locking } = ask(&core, Request::VaultLocking {}).await else {
        panic!("no locking");
    };
    assert_eq!(locking.auto_lock, VaultAutoLock::After5Minutes);

    // The vault is neither deleted nor said to be gone.
    let delete = Request::DeleteVault {
        proof: VaultProof::Master { master: master() },
        name: "vault".to_owned(),
    };
    let deleted = ask(&core, delete).await;
    assert!(refused_as_unavailable(&deleted), "{deleted:?}");
    let gone = ask(&core, Request::ConfirmVaultGone {}).await;
    assert!(refused_as_unavailable(&gone), "{gone:?}");
    assert!(places.root.join("vault").exists());
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}
