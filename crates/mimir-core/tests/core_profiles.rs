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

/// A pane on a host whose profile is read restrictively says so to the
/// window, with the reason (`Event::PaneProfileRestricted`, from
/// `State::open_on_host`); one whose profile carries its seal says nothing
/// of the kind. The `ssh` here is `/bin/false`: nobody connects anywhere.
#[tokio::test]
async fn a_pane_whose_profile_is_read_restrictively_tells_the_window_why() {
    let directory = tempfile::tempdir().unwrap();
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(directory.path().join("data")),
        vault: Some(directory.path().join("vault")),
        ssh: Some(SshClient {
            program: "/bin/false".into(),
            config: Some("/dev/null".into()),
            known_hosts: Some(directory.path().join("known_hosts")),
            own_known_hosts: None,
            agent: false,
            control_directory: directory.path().join("control"),
        }),
        ..CoreOptions::default()
    });
    let master = SecretText::new("not-a-real-master-password".to_owned());
    assert_eq!(
        ask(&core, Request::SetUpVault { master }).await,
        Response::Done
    );
    // Saved with the vault open: it carries its seal.
    let saved = save(&core, profile("Lab")).await;

    for (locked, wanted) in [(false, None), (true, Some(ProfileRestriction::VaultLocked))] {
        if locked {
            assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
        }
        let opened = ask(
            &core,
            Request::OpenSshPane {
                profile: saved.id.clone(),
                session: None,
                columns: 80,
                rows: 24,
                for_client: false,
                isolated: false,
            },
        )
        .await;
        let Response::PaneOpened { pane } = opened else {
            panic!("no pane: {opened:?}");
        };
        // Until the pane has ended, and until it has said what it has to:
        // the two come on different ways.
        let (mut told, mut ended) = (None, false);
        while !ended || (locked && told.is_none()) {
            match timeout(PATIENCE, events.recv()).await {
                Ok(Some(Event::PaneProfileRestricted { pane: of, why })) if of == pane => {
                    told = Some(why);
                }
                Ok(Some(Event::PaneExited { pane: of, .. })) if of == pane => ended = true,
                Ok(Some(_)) => {}
                other => panic!("locked: {locked}, told {told:?}, ended {ended}: {other:?}"),
            }
        }
        assert_eq!(told, wanted, "locked: {locked}");
    }
    timeout(PATIENCE, core.stop()).await.unwrap();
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

// What a profile is for (`docs/SPEC.md`, "SSH und Persistenz", "Wofür ein
// Profil ist").

/// The entry of a profile as it is on the disk, to change it behind the
/// core's back.
fn entry_file(data: &Path, id: &str) -> std::path::PathBuf {
    data.join("ssh_profile").join(format!("{id}.json"))
}

/// Changes the stored value of a profile as a hand in the file would.
fn edit_stored(data: &Path, id: &str, change: impl FnOnce(&mut serde_json::Value)) {
    let file = entry_file(data, id);
    let mut entry: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let value = entry
        .as_object_mut()
        .unwrap()
        .values_mut()
        .find(|value| value.get("host").is_some())
        .expect("the stored profile");
    change(value);
    std::fs::write(&file, serde_json::to_vec_pretty(&entry).unwrap()).unwrap();
}

#[tokio::test]
async fn a_new_profile_without_a_kind_is_refused_at_its_field_and_nothing_is_stored() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let undecided = SshProfile {
        purpose: None,
        ..profile("Build box")
    };

    let refused = ask(
        &core,
        Request::SaveProfile {
            profile: Box::new(undecided),
        },
    )
    .await;

    assert_eq!(
        refused,
        Response::ProfileRefused {
            problems: vec![SshFieldProblem {
                field: SshField::Purpose,
                problem: SshProblem::Missing,
            }]
        }
    );
    assert_eq!(list(&core).await, []);
    assert_eq!(files(data.path()), Vec::<std::path::PathBuf>::new());
}

#[tokio::test]
async fn the_missing_kind_is_named_after_every_other_problem_of_a_new_profile() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let wrong = SshProfile {
        host: String::new(),
        purpose: None,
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
                    field: SshField::Purpose,
                    problem: SshProblem::Missing
                },
            ]
        }
    );
}

#[tokio::test]
async fn a_server_never_looks_for_agents_and_never_reports_hooks() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let wished = SshProfile {
        agent_host: true,
        hooks: true,
        hooks_check: true,
        ..profile("Mail")
    };

    let saved = save(&core, wished).await;

    assert_eq!(saved.purpose, Some(SshPurpose::Server));
    assert!(!saved.agent_host);
    assert!(!saved.hooks);
    // Nothing to check without hooks.
    assert!(!saved.hooks_check);
    assert_eq!(list(&core).await, [saved]);
}

#[tokio::test]
async fn an_agent_host_always_looks_for_agents_and_keeps_its_switch_for_hooks() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    for hooks in [false, true] {
        let wished = SshProfile {
            purpose: Some(SshPurpose::AgentHost),
            agent_host: false,
            hooks,
            ..profile("Agents")
        };

        let saved = save(&core, wished).await;

        assert_eq!(saved.purpose, Some(SshPurpose::AgentHost));
        assert!(saved.agent_host);
        assert_eq!(saved.hooks, hooks);
    }
}

#[tokio::test]
async fn a_profile_from_before_the_kinds_is_listed_as_not_chosen_and_saved_as_it_is() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let stored = save(&core, profile("Old")).await;
    // An entry written before the kinds existed: no field `purpose`, and
    // the switch for agents as the user left it.
    edit_stored(data.path(), &stored.id, |value| {
        let value = value.as_object_mut().unwrap();
        value.remove("purpose");
        value.insert("agent_host".into(), serde_json::Value::Bool(true));
    });
    let old = SshProfile {
        purpose: None,
        agent_host: true,
        ..stored.clone()
    };
    assert_eq!(list(&core).await, std::slice::from_ref(&old));

    // Changed and saved without a choice: it stays as it was, not chosen,
    // and its switch keeps its say.
    let changed = save(
        &core,
        SshProfile {
            port: 2222,
            agent_host: false,
            ..old.clone()
        },
    )
    .await;

    assert_eq!(changed.purpose, None);
    assert!(!changed.agent_host);
    assert_eq!(changed.port, 2222);
    assert_eq!(list(&core).await, [changed]);
}

#[tokio::test]
async fn a_profile_that_has_a_kind_cannot_lose_it_and_can_change_it() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let server = save(&core, profile("Mail")).await;

    let refused = ask(
        &core,
        Request::SaveProfile {
            profile: Box::new(SshProfile {
                purpose: None,
                ..server.clone()
            }),
        },
    )
    .await;
    assert_eq!(
        refused,
        Response::ProfileRefused {
            problems: vec![SshFieldProblem {
                field: SshField::Purpose,
                problem: SshProblem::Missing,
            }]
        }
    );
    assert_eq!(list(&core).await, std::slice::from_ref(&server));

    let agents = save(
        &core,
        SshProfile {
            purpose: Some(SshPurpose::AgentHost),
            ..server.clone()
        },
    )
    .await;
    assert_eq!(agents.id, server.id);
    assert_eq!(agents.purpose, Some(SshPurpose::AgentHost));
    assert!(agents.agent_host);
}

#[tokio::test]
async fn a_server_whose_file_says_it_looks_for_agents_is_counted_as_damaged() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let good = save(&core, profile("good")).await;
    let bad = save(&core, profile("bad")).await;
    // A hand in the file switches the search for agents on for a server:
    // that is not what the core would ever have stored, so it is not used
    // and not repaired.
    edit_stored(data.path(), &bad.id, |value| {
        value["agent_host"] = serde_json::Value::Bool(true);
    });
    let hooked = save(&core, profile("hooked")).await;
    edit_stored(data.path(), &hooked.id, |value| {
        value["hooks"] = serde_json::Value::Bool(true);
    });
    let checking = save(&core, profile("checking")).await;
    edit_stored(data.path(), &checking.id, |value| {
        value["hooks_check"] = serde_json::Value::Bool(true);
    });

    let listed = ask(&core, Request::ListProfiles {}).await;

    assert_eq!(
        listed,
        Response::Profiles {
            profiles: vec![good],
            damaged: 3
        }
    );
}

#[tokio::test]
async fn a_profile_file_with_an_unknown_kind_is_counted_as_damaged() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let good = save(&core, profile("good")).await;
    let bad = save(&core, profile("bad")).await;
    edit_stored(data.path(), &bad.id, |value| {
        value["purpose"] = serde_json::Value::String("maintenance".into());
    });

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
