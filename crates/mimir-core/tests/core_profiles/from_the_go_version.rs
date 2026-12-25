//! The profiles of the Go version are taken over.

use super::*;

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
            skipped: 1,
            to_adjust: Vec::new(),
            left_behind: Vec::new(),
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
            skipped: 1,
            to_adjust: Vec::new(),
            left_behind: Vec::new(),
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
            skipped: 1,
            to_adjust: Vec::new(),
            left_behind: Vec::new(),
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

#[tokio::test]
async fn the_profiles_of_the_go_version_are_taken_over_without_a_kind() {
    // The Go version knew no kinds: a guess would either open a server to
    // AI clients or isolate the panes of an agent host.
    let directory = tempfile::tempdir().unwrap();
    let go = directory.path().join("ssh_profiles.json");
    std::fs::write(&go, GO_PROFILES).unwrap();
    let core = start_beside_go(&directory.path().join("data"), Some(&go));

    assert_eq!(
        ask(&core, Request::ImportGoProfiles {}).await,
        Response::ProfilesImported {
            added: 2,
            known: 0,
            skipped: 1,
            to_adjust: Vec::new(),
            left_behind: Vec::new(),
        }
    );

    let profiles = list(&core).await;
    assert_eq!(profiles.len(), 2);
    assert!(profiles.iter().all(|profile| profile.purpose.is_none()));
    // Changed here and saved again, they may stay without one.
    let changed = save(
        &core,
        SshProfile {
            port: 2200,
            ..profiles[0].clone()
        },
    )
    .await;
    assert_eq!(changed.purpose, None);
    timeout(PATIENCE, core.stop()).await.unwrap();
}
