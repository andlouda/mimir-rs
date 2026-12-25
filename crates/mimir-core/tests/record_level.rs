//! The level of the record for this machine is the user's sealed choice,
//! not the newest file of its kind (finding SF-3 of the audit of 25
//! December 2026; `docs/SPEC.md`, "Die Stufe der Aufzeichnung dieses
//! Rechners trägt ein Siegel").
//!
//! The whole way through the core, with a real vault: the user chooses a
//! level, the run ends, a file is planted the way an agent would, and the
//! next run is asked what holds, before and after the vault is opened.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use mimir_core::hook_server::HookListener;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{Event, RecordLevel, RecordStatus, Request, Response, SecretText};
use serde_json::json;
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

    /// A core with a store, a vault and the log of hooks, which a change of
    /// the level is written into.
    fn core(&self) -> (Core, Receiver<Event>) {
        let hooks = HookListener::bind(&self.root.join("run/hook.sock"), &self.root.join("audit"))
            .expect("the socket is bound");
        Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            data: Some(self.root.join("data")),
            vault: Some(self.root.join("vault")),
            hooks: Some(hooks),
            ..CoreOptions::default()
        })
    }

    /// What an agent does: a new file of the kind with this level and a
    /// time later than any other, in the form of an entry. It needs the id
    /// of the device, which stands in a file beside it, and nothing else.
    fn plant(&self, level: &str) {
        let data = self.root.join("data");
        let device = std::fs::read_to_string(data.join("device")).unwrap();
        let id = "0123456789abcdef0123456789abcdef";
        let entry = json!({
            "id": id,
            "modified": 99_999_999_999_999_u64,
            "device": device.trim_end(),
            "deleted": null,
            "value": {"level": level},
        });
        let file = data.join("record_local").join(format!("{id}.json"));
        std::fs::write(file, serde_json::to_vec_pretty(&entry).unwrap()).unwrap();
    }
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

async fn status(core: &Core) -> RecordStatus {
    match ask(core, Request::RecordStatus {}).await {
        Response::RecordStatus { status } => *status,
        other => panic!("no status: {other:?}"),
    }
}

fn master() -> SecretText {
    SecretText::new(MASTER.to_owned())
}

/// The user's sealed `off` against a planted `prompts`, and the user's
/// sealed `prompts` against a planted `off`. Fails where the newest entry
/// of the kind is taken (`record::local_level_in`, as the core read the
/// level before), and where the level is not read again once the vault is
/// open (`record_level::Local::after_opening` in the core's openings).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_planted_level_is_not_followed_before_or_after_the_vault_opens() {
    for (chosen, planted_word, planted) in [
        (RecordLevel::Off, "prompts", RecordLevel::Prompts),
        (RecordLevel::Prompts, "off", RecordLevel::Off),
    ] {
        let places = Places::new();
        {
            let (core, _events) = places.core();
            let set_up = Request::SetUpVault { master: master() };
            assert_eq!(ask(&core, set_up).await, Response::Done);
            let set = ask(&core, Request::SetLocalRecordLevel { level: chosen }).await;
            let Response::RecordStatus { status } = set else {
                panic!("not set: {set:?}");
            };
            assert_eq!((status.local, status.local_stored), (chosen, None));
            timeout(PATIENCE, core.stop()).await.expect("stops in time");
        }
        places.plant(planted_word);

        let (core, _events) = places.core();
        // The vault is locked and its seals were never read in this run:
        // the default holds, and the page is told what the store says.
        let locked = status(&core).await;
        assert_eq!(locked.local, RecordLevel::Actions, "{chosen:?}");
        assert_eq!(locked.local_stored, Some(planted), "{chosen:?}");
        // Opened: the user's sealed choice holds, not the newer file.
        let unlock = Request::UnlockVault { master: master() };
        assert_eq!(ask(&core, unlock).await, Response::Done);
        let open = status(&core).await;
        assert_eq!(open.local, chosen);
        assert_eq!(open.local_stored, Some(planted));
        // Chosen again in the window, the planted file is gone with it.
        let set = ask(&core, Request::SetLocalRecordLevel { level: chosen }).await;
        let Response::RecordStatus { status } = set else {
            panic!("not set: {set:?}");
        };
        assert_eq!((status.local, status.local_stored), (chosen, None));
        timeout(PATIENCE, core.stop()).await.expect("stops in time");
    }
}

/// Finding SO-12 (b) of the review of 25 December 2026, which no test
/// covered: a sealed `off` with nothing planted. At every start the vault
/// is locked, so until its first opening the default holds, and the core
/// says what the store names so that the window can tell the user at the
/// start. Opened, the user's choice holds and nothing is left to say.
/// Fails where the locked start follows the stored `off` unread, or hides
/// that it does not follow it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sealed_off_holds_from_the_first_opening_and_the_start_says_so() {
    let places = Places::new();
    {
        let (core, _events) = places.core();
        let set_up = Request::SetUpVault { master: master() };
        assert_eq!(ask(&core, set_up).await, Response::Done);
        let level = RecordLevel::Off;
        let set = ask(&core, Request::SetLocalRecordLevel { level }).await;
        assert!(matches!(set, Response::RecordStatus { .. }), "{set:?}");
        timeout(PATIENCE, core.stop()).await.expect("stops in time");
    }
    let (core, _events) = places.core();
    let locked = status(&core).await;
    assert_eq!(locked.local, RecordLevel::Actions);
    assert_eq!(locked.local_stored, Some(RecordLevel::Off));
    let unlock = Request::UnlockVault { master: master() };
    assert_eq!(ask(&core, unlock).await, Response::Done);
    let open = status(&core).await;
    assert_eq!((open.local, open.local_stored), (RecordLevel::Off, None));
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}
