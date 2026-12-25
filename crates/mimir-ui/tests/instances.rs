//! Two instances of Mimir side by side (`docs/SPEC.md`, "Instanzen"): the
//! user's own and one with a name share no file, no socket and no tmux
//! server; one never opens or converts the vault of the other; and copying
//! the profiles changes nothing where they come from.

use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use mimir_core::instance::Instance;
use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::ssh::{SshLogin, SshProfile, SshPurpose};
use mimir_proto::{ErrorCode, RecordLevel, Request, Response, SecretText, VaultStatus};
use mimir_ui::places::{listen_for_hooks, listen_for_logins, places, Paths, Running};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(60);
const MASTER: &str = "not a real master password";

/// The directories of one user, for both instances.
struct User {
    _root: tempfile::TempDir,
    base: PathBuf,
}

impl User {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(root.path()).unwrap();
        for name in ["home", "run", "tmux"] {
            let path = base.join(name);
            std::fs::create_dir(&path).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        Self { _root: root, base }
    }

    fn paths(&self, instance: &Instance) -> Paths {
        Paths::of(instance, |name| {
            let directory = match name {
                "HOME" => "home",
                "XDG_RUNTIME_DIR" => "run",
                _ => return None,
            };
            Some(self.base.join(directory).to_str()?.to_owned())
        })
    }

    /// A core of this instance with everything it keeps and binds, as the
    /// program starts it.
    fn start(&self, instance: &Instance) -> Core {
        let paths = self.paths(instance);
        let audit = paths.audit.clone().unwrap();
        let hooks = listen_for_hooks(paths.hook_socket.as_ref().unwrap(), &audit);
        let program = Path::new(env!("CARGO_BIN_EXE_mimir"));
        let askpass = listen_for_logins(paths.askpass_socket.as_ref().unwrap(), &audit, program);
        assert!(hooks.is_some() && askpass.is_some(), "{instance:?}");
        let production = (!instance.is_production())
            .then(|| self.paths(&Instance::PRODUCTION).data)
            .flatten();
        let (core, mut events) = Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            data: paths.data,
            home: Some(self.base.join("home")),
            vault: paths.vault,
            record: paths.record,
            production_data: production,
            hooks,
            askpass,
            // Never tmux's own directory: the user's server is there.
            tmux: TmuxServer {
                socket: TmuxSocket::Path(self.base.join("tmux").join(instance.tmux_server())),
                ..TmuxServer::default()
            },
            ..CoreOptions::default()
        });
        tokio::spawn(async move { while events.recv().await.is_some() {} });
        core
    }

    /// Every file and socket below the directories, with its content, its
    /// mode and when it was changed.
    fn everything(&self, of: impl Fn(&Path) -> bool) -> BTreeMap<PathBuf, (Vec<u8>, u32, i64)> {
        let mut found = BTreeMap::new();
        let mut waiting = vec![self.base.clone()];
        while let Some(next) = waiting.pop() {
            for entry in std::fs::read_dir(&next).unwrap().flatten() {
                let path = entry.path();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    waiting.push(path.clone());
                }
                if of(&path) {
                    let about = std::fs::symlink_metadata(&path).unwrap();
                    let content = if kind.is_file() {
                        std::fs::read(&path).unwrap()
                    } else {
                        Vec::new()
                    };
                    found.insert(path, (content, about.mode(), about.mtime_nsec()));
                }
            }
        }
        found
    }
}

impl Drop for User {
    /// No tmux server outlives its test, also one that failed.
    fn drop(&mut self) {
        for name in ["mimir", "mimir-dev"] {
            let _ = std::process::Command::new("tmux")
                .arg("-S")
                .arg(self.base.join("tmux").join(name))
                .args(["-f", "/dev/null", "kill-server"])
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

/// Whether a path is in a directory of the user's own Mimir.
fn is_productions(path: &Path) -> bool {
    path.components().any(|part| {
        ["mimir-rs", "mimir-rs-vault", "mimir-rs-record", "mimir"]
            .iter()
            .any(|own| part.as_os_str() == *own)
    })
}

fn is_devs(path: &Path) -> bool {
    path.components().any(|part| {
        let name = part.as_os_str().to_string_lossy();
        name.starts_with("mimir-rs-dev") || name == "mimir-dev"
    })
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

async fn status(core: &Core) -> VaultStatus {
    match ask(core, Request::Vault {}).await {
        Response::Vault { status, .. } => status,
        other => panic!("{other:?}"),
    }
}

fn master() -> SecretText {
    SecretText::new(MASTER.to_owned())
}

#[test]
fn no_place_of_one_instance_is_a_place_of_the_other_or_in_one() {
    let user = User::new();
    let dev = Instance::named("dev").unwrap();
    let all = Running {
        access: true,
        hooks: true,
        askpass: true,
        sessions: mimir_ui::places::KeptIn::Entries,
        settings: mimir_ui::places::KeptIn::Entries,
        ..Running::default()
    };
    let of = |instance: &Instance| -> Vec<PathBuf> {
        let paths = user.paths(instance);
        // The files of the Go version and the manifest of the installation
        // are read by both and written by none.
        let old = paths.old_profiles.clone().unwrap();
        let installation = paths.installation.clone().unwrap();
        places(&paths, &all)
            .into_iter()
            .map(|place| place.path)
            .filter(|path| path.parent() != old.parent() && *path != installation)
            .collect()
    };
    let (own, devs) = (of(&Instance::PRODUCTION), of(&dev));
    assert_eq!(own.len(), devs.len());
    assert!(own.len() > 20, "{own:?}");
    for one in &own {
        for other in &devs {
            assert!(
                !one.starts_with(other) && !other.starts_with(one),
                "{one:?} and {other:?}"
            );
        }
        assert!(is_productions(one) && !is_devs(one), "{one:?}");
    }
    assert!(devs.iter().all(|path| is_devs(path)), "{devs:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_instances_run_side_by_side_and_neither_touches_the_others_files_or_vault() {
    let user = User::new();
    let dev = Instance::named("dev").unwrap();
    let own = user.start(&Instance::PRODUCTION);
    // The user's vault, with something in it, shut again.
    let set_up = ask(&own, Request::SetUpVault { master: master() }).await;
    assert_eq!(set_up, Response::Done);
    ask(&own, Request::LockVault {}).await;
    assert_eq!(status(&own).await, VaultStatus::Locked);
    let before = user.everything(is_productions);
    assert!(
        before
            .keys()
            .any(|path| path.ends_with("mimir-rs-vault/vault.json")),
        "{:?}",
        before.keys()
    );

    let other = user.start(&dev);
    // Beside a vault that is set up, the instance has none, and the
    // password of the user's opens nothing in it.
    assert_eq!(status(&other).await, VaultStatus::NotSetUp);
    let opened = ask(&other, Request::UnlockVault { master: master() }).await;
    assert!(matches!(opened, Response::Error { .. }), "{opened:?}");
    let set_up = ask(
        &other,
        Request::SetUpVault {
            master: SecretText::new("another password altogether".to_owned()),
        },
    )
    .await;
    assert_eq!(set_up, Response::Done);
    // A pane of its own, in its own tmux server where tmux is installed.
    let pane = ask(
        &other,
        Request::OpenPane {
            command: None,
            directory: None,
            session: Some("pane-1".to_owned()),
            columns: 80,
            rows: 24,
        },
    )
    .await;
    // Without tmux the half about its server is not checked: said as a
    // skip, not passed in silence (finding TQ-2).
    if mimir_testkit::programs::need("tmux").is_some() {
        assert!(matches!(pane, Response::PaneOpened { .. }), "{pane:?}");
        // The pane is told before its server runs.
        let started = std::time::Instant::now();
        while !user.base.join("tmux/mimir-dev").exists() {
            assert!(started.elapsed() < PATIENCE, "no tmux server of its own");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!user.base.join("tmux/mimir").exists());
    }
    timeout(PATIENCE, other.stop()).await.unwrap();

    // Nothing of the user's own Mimir changed, and every file there is
    // belongs to exactly one of the two.
    assert_eq!(user.everything(is_productions), before);
    let strays = user.everything(|path| path.is_file() && !is_productions(path) && !is_devs(path));
    assert!(strays.is_empty(), "{:?}", strays.keys());
    // The user's vault still opens with its password.
    let opened = ask(&own, Request::UnlockVault { master: master() }).await;
    assert_eq!(opened, Response::Done);
    assert_eq!(status(&own).await, VaultStatus::Unlocked);
    timeout(PATIENCE, own.stop()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copied_profiles_wait_for_the_user_and_their_source_stays_as_it_is() {
    let user = User::new();
    let dev = Instance::named("dev").unwrap();
    let own = user.start(&Instance::PRODUCTION);
    let kept = SshProfile {
        name: "Build box".to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::AgentHost),
        clipboard_write: true,
        hooks: true,
        hooks_check: true,
        hooks_record: RecordLevel::Prompts,
        secret_source: Some("keyring".to_owned()),
        ..SshProfile::default()
    };
    let saved = ask(
        &own,
        Request::SaveProfile {
            profile: Box::new(kept),
        },
    )
    .await;
    let Response::ProfileSaved { profile: saved } = saved else {
        panic!("{saved:?}");
    };
    // The user's own Mimir has nothing to copy from.
    let refused = ask(&own, Request::CopyProductionProfiles {}).await;
    assert!(
        matches!(
            refused,
            Response::Error {
                code: ErrorCode::Unavailable,
                ..
            }
        ),
        "{refused:?}"
    );
    // A second one, which records nothing.
    let quiet = SshProfile {
        name: "Quiet box".to_owned(),
        host: "10.0.0.6".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::AgentHost),
        hooks_record: RecordLevel::Off,
        ..SshProfile::default()
    };
    let quiet = Request::SaveProfile {
        profile: Box::new(quiet),
    };
    let quiet = ask(&own, quiet).await;
    assert!(matches!(quiet, Response::ProfileSaved { .. }), "{quiet:?}");
    let before = user.everything(is_productions);

    let other = user.start(&dev);
    let copied = ask(&other, Request::CopyProductionProfiles {}).await;
    assert_eq!(
        copied,
        Response::ProfilesImported {
            added: 2,
            known: 0,
            skipped: 0,
            to_adjust: Vec::new(),
            // Decision of the owner of 24 December 2026: what a copy does
            // not have of its original is said, never dropped without a
            // word. Only the one that left something behind is named.
            left_behind: vec![mimir_proto::CopyLeftBehind {
                name: "Build box".to_owned(),
                mimir_key: false,
                hooks: true,
                sets: false,
                secret_source: true,
            }],
        }
    );
    let Response::Profiles { profiles, .. } = ask(&other, Request::ListProfiles {}).await else {
        panic!("no list");
    };
    // In the order of what they are called.
    let [copy, quiet] = profiles.as_slice() else {
        panic!("{profiles:?}");
    };
    // The way to the host came along; nothing that leads to a secret or
    // belongs to the other instance did.
    assert_eq!(
        (copy.host.as_str(), copy.user.as_str()),
        ("10.0.0.5", "dev")
    );
    assert_ne!(copy.id, saved.id);
    assert_eq!(copy.secret_source, None);
    assert_eq!(copy.login, SshLogin::Configured);
    assert!(!copy.hooks);
    // Nor what the other instance set up on the host: "checking on" was
    // copied, and would have been confirmed for one that set up nothing
    // (finding Q15 of the sixth review). Nothing recorded stays nothing.
    assert!(!copy.hooks_check);
    assert_eq!(copy.hooks_record, RecordLevel::Actions);
    assert_eq!(quiet.hooks_record, RecordLevel::Off);
    // Without a vault an entry counts as it is stored, except one that
    // waits: this one does, and says so on the disk for the next start.
    let waiting = user.everything(|path| {
        path.parent()
            .is_some_and(|parent| parent.ends_with("mimir-rs-dev/awaits_confirmation"))
    });
    assert_eq!(waiting.len(), 2);
    let notes: Vec<String> = waiting
        .values()
        .map(|(content, ..)| String::from_utf8_lossy(content).into_owned())
        .collect();
    for id in [&copy.id, &quiet.id] {
        assert!(notes.iter().any(|note| note.contains(id)), "{notes:?}");
    }

    // Asked again nothing is doubled, and the source was only read.
    assert_eq!(
        ask(&other, Request::CopyProductionProfiles {}).await,
        Response::ProfilesImported {
            added: 0,
            known: 2,
            skipped: 0,
            to_adjust: Vec::new(),
            left_behind: Vec::new(),
        }
    );
    timeout(PATIENCE, other.stop()).await.unwrap();
    assert_eq!(user.everything(is_productions), before);
    timeout(PATIENCE, own.stop()).await.unwrap();
}
