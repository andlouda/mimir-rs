//! SSH profiles as the core keeps them for its clients: checked before
//! they are stored, one entry each, and never with a secret in them.

use std::path::Path;
use std::time::Duration;

use mimir_core::ssh::SshClient;
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{
    SshAuth, SshField, SshFieldProblem, SshKey, SshProblem, SshProfile, SshPurpose,
};
use mimir_proto::{ErrorCode, Event, ProfileRestriction, Request, Response, SecretText};
use tokio::time::timeout;

#[path = "core_profiles/from_the_go_version.rs"]
mod from_the_go_version;
#[path = "core_profiles/kinds.rs"]
mod kinds;
#[path = "core_profiles/saved.rs"]
mod saved;

const PATIENCE: Duration = Duration::from_secs(20);

/// A core that keeps its data in `data`. Its events are not read: these
/// tests open no pane.
fn start(data: &Path) -> Core {
    let (core, _events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.to_owned()),
        ..CoreOptions::default()
    });
    core
}

/// A profile as the form sends it. A new profile needs a kind; a server
/// is the one whose switches for agents and hooks stay as they are here
/// (off), so that what is saved is what was sent.
fn profile(name: &str) -> SshProfile {
    SshProfile {
        name: name.to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::Server),
        ..SshProfile::default()
    }
}

async fn ask(core: &Core, request: Request) -> Response {
    timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time")
}

async fn save(core: &Core, profile: SshProfile) -> SshProfile {
    let profile = Box::new(profile);
    match ask(core, Request::SaveProfile { profile }).await {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    }
}

async fn list(core: &Core) -> Vec<SshProfile> {
    match ask(core, Request::ListProfiles {}).await {
        Response::Profiles { profiles, damaged } => {
            assert_eq!(damaged, 0);
            profiles
        }
        other => panic!("no list: {other:?}"),
    }
}

fn is_error(response: &Response, expected: ErrorCode) -> bool {
    matches!(response, Response::Error { code, .. } if *code == expected)
}

/// The files of profiles below a data directory.
fn files(data: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(data.join("ssh_profile")) else {
        return Vec::new();
    };
    entries.map(|entry| entry.unwrap().path()).collect()
}

#[tokio::test]
async fn the_private_keys_of_a_directory_are_listed_by_path_and_kind() {
    let data = tempfile::tempdir().unwrap();
    let keys = tempfile::tempdir().unwrap();
    std::fs::write(
        keys.path().join("id_rsa"),
        "-----BEGIN RSA PRIVATE KEY-----\nnot a key\n",
    )
    .unwrap();
    std::fs::write(keys.path().join("id_rsa.pub"), "ssh-rsa not-a-key test\n").unwrap();
    std::fs::write(
        keys.path().join("known_hosts"),
        "example.invalid ssh-rsa x\n",
    )
    .unwrap();
    let (core, _events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.path().to_owned()),
        ssh_directory: Some(keys.path().to_owned()),
        ..CoreOptions::default()
    });

    let listed = ask(&core, Request::ListKeys {}).await;

    assert_eq!(
        listed,
        Response::Keys {
            keys: vec![SshKey {
                path: keys.path().join("id_rsa").to_string_lossy().into_owned(),
                kind: "rsa".to_owned(),
            }]
        }
    );
    // Without a directory to look in there are no keys, and no error.
    let (bare, _events) = Core::start(CoreOptions::default());
    assert_eq!(
        ask(&bare, Request::ListKeys {}).await,
        Response::Keys { keys: vec![] }
    );
}
