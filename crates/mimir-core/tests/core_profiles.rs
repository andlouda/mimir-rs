//! SSH profiles as the core keeps them for its clients: checked before
//! they are stored, one entry each, and never with a secret in them.

use std::path::Path;
use std::time::Duration;

use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshAuth, SshField, SshFieldProblem, SshKey, SshProblem, SshProfile};
use mimir_proto::{ErrorCode, Request, Response};
use tokio::time::timeout;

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

fn profile(name: &str) -> SshProfile {
    SshProfile {
        name: name.to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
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
async fn a_saved_profile_gets_an_id_and_is_there_after_the_core_started_again() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    assert_eq!(list(&core).await, []);

    let saved = save(&core, profile("Build box")).await;

    assert_eq!(saved.id.len(), 32);
    assert!(saved.id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(
        saved,
        SshProfile {
            id: saved.id.clone(),
            ..profile("Build box")
        }
    );
    assert_eq!(list(&core).await, std::slice::from_ref(&saved));
    core.stop().await;

    let again = start(data.path());
    assert_eq!(list(&again).await, [saved]);
}

#[tokio::test]
async fn a_profile_is_checked_and_what_is_wrong_is_said_field_by_field() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let wrong = SshProfile {
        host: String::new(),
        user: "two words".to_owned(),
        ..profile("no host")
    };

    let refused = ask(
        &core,
        Request::SaveProfile {
            profile: Box::new(wrong),
        },
    )
    .await;

    assert_eq!(
        refused,
        Response::ProfileRefused {
            problems: vec![
                SshFieldProblem {
                    field: SshField::Host,
                    problem: SshProblem::Missing
                },
                SshFieldProblem {
                    field: SshField::User,
                    problem: SshProblem::Invalid
                },
            ]
        }
    );
    // Nothing of it was stored.
    assert_eq!(list(&core).await, []);
    assert_eq!(files(data.path()), Vec::<std::path::PathBuf>::new());
}

#[tokio::test]
async fn what_is_stored_is_the_checked_profile() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let untidy = SshProfile {
        name: "  Build box ".to_owned(),
        host: " 10.0.0.5 ".to_owned(),
        // Not a login with a key: the path does not belong here.
        key_path: "~/.ssh/id_ed25519".to_owned(),
        ..profile("")
    };

    let saved = save(&core, untidy).await;

    assert_eq!(saved.name, "Build box");
    assert_eq!(saved.host, "10.0.0.5");
    assert_eq!(saved.key_path, "");
    assert_eq!(list(&core).await, [saved]);
}

#[tokio::test]
async fn saving_a_profile_again_changes_it_and_keeps_its_id() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let first = save(&core, profile("Build box")).await;

    let changed = save(
        &core,
        SshProfile {
            port: 2222,
            auth: SshAuth::Key,
            key_path: "~/.ssh/id_ed25519".to_owned(),
            ..first.clone()
        },
    )
    .await;

    assert_eq!(changed.id, first.id);
    assert_eq!(changed.port, 2222);
    assert_eq!(list(&core).await, [changed]);
    assert_eq!(files(data.path()).len(), 1);
}

#[tokio::test]
async fn a_client_cannot_choose_the_id_of_a_profile() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());

    for id in [
        "0123456789abcdef0123456789abcdef",
        "../../outside",
        "short",
        "0123456789ABCDEF0123456789ABCDEF",
    ] {
        let made_up = SshProfile {
            id: id.to_owned(),
            ..profile("made up")
        };
        let refused = ask(
            &core,
            Request::SaveProfile {
                profile: Box::new(made_up),
            },
        )
        .await;
        assert!(is_error(&refused, ErrorCode::Invalid), "{id}: {refused:?}");
    }
    assert_eq!(list(&core).await, []);
    assert_eq!(files(data.path()), Vec::<std::path::PathBuf>::new());
    // Nothing was written beside the directory either.
    assert!(!data.path().parent().unwrap().join("outside.json").exists());
}

#[tokio::test]
async fn a_deleted_profile_is_gone_from_the_list_and_cannot_be_saved_back() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let kept = save(&core, profile("kept")).await;
    let gone = save(&core, profile("gone")).await;

    let deleted = ask(
        &core,
        Request::DeleteProfile {
            id: gone.id.clone(),
        },
    )
    .await;

    assert_eq!(deleted, Response::Done);
    assert_eq!(list(&core).await, [kept]);
    // The entry leaves a mark with the time, for a later sync between
    // devices; the profile itself is not in it any more.
    let mark = std::fs::read_to_string(
        data.path()
            .join("ssh_profile")
            .join(format!("{}.json", gone.id)),
    )
    .unwrap();
    assert!(!mark.contains("10.0.0.5"), "{mark}");
    // Deleting it again, or one that never was, changes nothing.
    for id in [gone.id.as_str(), "ffffffffffffffffffffffffffffffff"] {
        let again = ask(&core, Request::DeleteProfile { id: id.to_owned() }).await;
        assert_eq!(again, Response::Done, "{id}");
    }
    let refused = ask(
        &core,
        Request::SaveProfile {
            profile: Box::new(gone),
        },
    )
    .await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    let no_id = ask(
        &core,
        Request::DeleteProfile {
            id: "../x".to_owned(),
        },
    )
    .await;
    assert!(is_error(&no_id, ErrorCode::Invalid), "{no_id:?}");
}

#[tokio::test]
async fn the_list_is_in_the_order_of_what_the_profiles_are_called() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    for name in ["beta", "Alpha", "", "gamma"] {
        save(&core, profile(name)).await;
    }

    let names: Vec<String> = list(&core).await.iter().map(SshProfile::label).collect();

    // The one without a name is called by its address.
    assert_eq!(names, ["Alpha", "beta", "dev@10.0.0.5", "gamma"]);
}

#[tokio::test]
async fn a_profile_file_that_was_tampered_with_is_counted_and_not_handed_out() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let good = save(&core, profile("good")).await;
    let bad = save(&core, profile("bad")).await;
    // Somebody changes the file behind the core's back: a host that `ssh`
    // would read as an option.
    let file = data
        .path()
        .join("ssh_profile")
        .join(format!("{}.json", bad.id));
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("10.0.0.5", "-oProxyCommand=id")).unwrap();

    let listed = ask(&core, Request::ListProfiles {}).await;

    assert_eq!(
        listed,
        Response::Profiles {
            profiles: vec![good],
            damaged: 1
        }
    );
}

#[tokio::test]
async fn a_core_without_a_place_for_data_says_so_and_keeps_running() {
    let (core, _events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    });

    for request in [
        Request::ListProfiles {},
        Request::SaveProfile {
            profile: Box::new(profile("nowhere")),
        },
        Request::DeleteProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
        },
    ] {
        let refused = ask(&core, request.clone()).await;
        assert!(
            is_error(&refused, ErrorCode::Unavailable),
            "{request:?}: {refused:?}"
        );
    }
    assert_eq!(
        ask(&core, Request::ListPanes {}).await,
        Response::Panes { panes: vec![] }
    );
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

/// The file of the Go version with two profiles and an entry that is none.
const GO_PROFILES: &str = r#"[
  {
    "id": "0b6f6a52-6c0e-4a5b-9a2e-3a1f4e6d7c80",
    "name": "Build box",
    "host": "10.0.0.5",
    "port": 22,
    "username": "dev",
    "authMethod": "key",
    "keyPath": "~/.ssh/id_ed25519",
    "jumpHostEnabled": false,
    "useTmux": true,
    "agentHost": false,
    "layoutOnHost": false,
    "rcMode": "remote-default",
    "rcSnippet": ""
  },
  {"id": "x", "name": "No host", "host": "", "username": "dev", "authMethod": "key"},
  {
    "id": "c2d1e0f9-8a7b-4c6d-9e5f-4a3b2c1d0e9f",
    "name": "Staging",
    "host": "staging.example.org",
    "port": 2222,
    "username": "deploy",
    "authMethod": "agent",
    "keyPath": "",
    "jumpHostEnabled": false,
    "useTmux": false
  }
]"#;

/// A core that keeps its data in `data` and finds the profiles of the Go
/// version in `go`, if it finds any.
fn start_beside_go(data: &Path, go: Option<&Path>) -> Core {
    let (core, _events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.to_owned()),
        go_profiles: go.map(Path::to_owned),
        ..CoreOptions::default()
    });
    core
}

#[tokio::test]
async fn the_profiles_of_the_go_version_are_taken_over_once() {
    let directory = tempfile::tempdir().unwrap();
    let go = directory.path().join("ssh_profiles.json");
    std::fs::write(&go, GO_PROFILES).unwrap();
    let core = start_beside_go(&directory.path().join("data"), Some(&go));

    assert_eq!(
        ask(&core, Request::ImportGoProfiles {}).await,
        Response::ProfilesImported {
            added: 2,
            known: 0,
            skipped: 1
        }
    );

    let profiles = list(&core).await;
    let mut names: Vec<&str> = profiles
        .iter()
        .map(|profile| profile.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Build box", "Staging"]);
    let build = profiles.iter().find(|p| p.name == "Build box").unwrap();
    assert_eq!(build.host, "10.0.0.5");
    assert_eq!(build.user, "dev");
    assert_eq!(build.auth, SshAuth::Key);
    assert!(build.tmux);
    // The core gives the ids, as for every profile: not those of the file.
    assert_eq!(build.id.len(), 32);
    assert!(!build.id.contains('-'));
    // Nothing a host could use against the user comes along.
    assert!(profiles.iter().all(|profile| !profile.clipboard_write));

    // Asked again, nothing is doubled.
    assert_eq!(
        ask(&core, Request::ImportGoProfiles {}).await,
        Response::ProfilesImported {
            added: 0,
            known: 2,
            skipped: 1
        }
    );
    assert_eq!(list(&core).await.len(), 2);
    // The file of the Go version is as it was.
    assert_eq!(std::fs::read_to_string(&go).unwrap(), GO_PROFILES);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_profile_that_was_changed_here_is_not_taken_over_again_under_its_old_name() {
    let directory = tempfile::tempdir().unwrap();
    let go = directory.path().join("ssh_profiles.json");
    std::fs::write(&go, GO_PROFILES).unwrap();
    let core = start_beside_go(&directory.path().join("data"), Some(&go));
    ask(&core, Request::ImportGoProfiles {}).await;
    // The user deletes one of them here.
    let staging = list(&core)
        .await
        .into_iter()
        .find(|profile| profile.name == "Staging")
        .unwrap();
    assert_eq!(
        ask(&core, Request::DeleteProfile { id: staging.id }).await,
        Response::Done
    );

    // What is gone from here and still in the file comes back when the
    // user asks for the import again: that is what asking again is for.
    assert_eq!(
        ask(&core, Request::ImportGoProfiles {}).await,
        Response::ProfilesImported {
            added: 1,
            known: 1,
            skipped: 1
        }
    );
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn without_the_file_of_the_go_version_the_import_says_so_and_takes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("ssh_profiles.json");

    // The file is not there.
    let core = start_beside_go(&directory.path().join("data"), Some(&missing));
    let refused = ask(&core, Request::ImportGoProfiles {}).await;
    assert!(is_error(&refused, ErrorCode::Unavailable), "{refused:?}");
    assert_eq!(list(&core).await.len(), 0);
    timeout(PATIENCE, core.stop()).await.unwrap();

    // Nobody said where it would be.
    let core = start_beside_go(&directory.path().join("other"), None);
    let refused = ask(&core, Request::ImportGoProfiles {}).await;
    assert!(is_error(&refused, ErrorCode::Unavailable), "{refused:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_file_that_is_no_list_of_profiles_is_refused_whole() {
    let directory = tempfile::tempdir().unwrap();
    let go = directory.path().join("ssh_profiles.json");
    for wrong in ["{}", "not json at all", "", "42"] {
        std::fs::write(&go, wrong).unwrap();
        let core = start_beside_go(&directory.path().join("data"), Some(&go));

        let refused = ask(&core, Request::ImportGoProfiles {}).await;

        assert!(
            is_error(&refused, ErrorCode::Invalid),
            "{wrong:?}: {refused:?}"
        );
        // The reason never quotes the file.
        if let Response::Error { message, .. } = &refused {
            assert!(wrong.is_empty() || !message.contains(wrong), "{message}");
        }
        assert_eq!(list(&core).await.len(), 0);
        timeout(PATIENCE, core.stop()).await.unwrap();
    }
}
