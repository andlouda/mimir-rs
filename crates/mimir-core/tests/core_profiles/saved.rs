//! Profiles are saved, checked, listed and deleted.

use super::*;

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

/// Two windows over one directory know the same host, and the user makes it a
/// server in the second. Fails if a save of something else in the first
/// (`Profiles::save_from_window` without `is_overtaken`) makes it reach AI
/// again: the form there still says what the host was for.
#[tokio::test]
async fn a_save_on_top_of_an_older_profile_takes_back_nothing() {
    let data = tempfile::tempdir().unwrap();
    let (one, other) = (start(data.path()), start(data.path()));
    let host = SshProfile {
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        ..profile("Build box")
    };
    let old = save(&one, host).await;
    assert_eq!(list(&other).await, std::slice::from_ref(&old));
    let server = SshProfile {
        purpose: Some(SshPurpose::Server),
        agent_host: false,
        ..old.clone()
    };
    let server = save(&other, server).await;

    let later = |from: &SshProfile| SshProfile {
        port: 2222,
        ..from.clone()
    };
    let request = Request::SaveProfile {
        profile: Box::new(later(&old)),
    };
    let refused = ask(&one, request).await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    assert_eq!(list(&one).await, std::slice::from_ref(&server));
    // What makes it stricter is never too old.
    save(
        &other,
        SshProfile {
            port: 23,
            ..old.clone()
        },
    )
    .await;
    let strict = save(&one, later(&server)).await;
    assert_eq!(list(&other).await, [strict]);
}

/// The same from a form that stays open: the window lists the profiles again
/// after the refusal, and the user presses Save once more. Fails if
/// `Profiles::is_overtaken` goes by what was listed last and not by what the
/// form was opened with.
#[tokio::test]
async fn a_form_that_is_too_old_stays_too_old_after_the_list_is_read_again() {
    let data = tempfile::tempdir().unwrap();
    let (one, other) = (start(data.path()), start(data.path()));
    let host = SshProfile {
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        ..profile("Build box")
    };
    let old = save(&one, host).await;
    list(&other).await;
    let server = SshProfile {
        purpose: Some(SshPurpose::Server),
        agent_host: false,
        ..old.clone()
    };
    let server = save(&other, server).await;

    let form = |opened: &SshProfile, profile: &SshProfile| Request::SaveProfileForm {
        profile: Box::new(SshProfile {
            port: 2222,
            ..profile.clone()
        }),
        opened: Box::new(opened.clone()),
    };
    for _ in 0..2 {
        let refused = ask(&one, form(&old, &old)).await;
        assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
        assert_eq!(list(&one).await, std::slice::from_ref(&server));
    }
    // Opened with another profile than it saves: nobody can say what it knew.
    let stranger = SshProfile {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        ..server.clone()
    };
    let refused = ask(&one, form(&stranger, &old)).await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    // Opened anew it is saved.
    let saved = ask(&one, form(&server, &old)).await;
    assert!(matches!(saved, Response::ProfileSaved { .. }), "{saved:?}");
}

/// Finding L2: a server stays one, and an older form would only give the host
/// back what the other window took from it. Fails if every form that says
/// "server" is new enough (`Profiles::becomes_a_server`), or if one is saved
/// without the turn of all windows.
#[tokio::test]
async fn an_older_form_of_a_server_is_too_old_like_any_other() {
    let data = tempfile::tempdir().unwrap();
    let (one, other) = (start(data.path()), start(data.path()));
    let server = SshProfile {
        purpose: Some(SshPurpose::Server),
        ..profile("Build box")
    };
    let old = save(&one, server).await;
    let form = |opened: &SshProfile, port: u16| Request::SaveProfileForm {
        profile: Box::new(SshProfile {
            port,
            ..opened.clone()
        }),
        opened: Box::new(opened.clone()),
    };
    let moved = ask(&other, form(&old, 23)).await;
    let Response::ProfileSaved { profile: moved } = moved else {
        panic!("not saved: {moved:?}");
    };
    let refused = ask(&one, form(&old, 2222)).await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    assert_eq!(list(&one).await, std::slice::from_ref(&*moved));

    let held = std::fs::File::open(data.path()).unwrap();
    held.lock().unwrap();
    let refused = ask(&one, form(&moved, 2222)).await;
    assert!(is_error(&refused, ErrorCode::Unavailable), "{refused:?}");
    held.unlock().unwrap();
    let saved = ask(&one, form(&moved, 2222)).await;
    assert!(matches!(saved, Response::ProfileSaved { .. }), "{saved:?}");
}

/// Another program holds the turn of all windows: a profile can only be made a
/// server.
#[tokio::test]
async fn without_the_turn_of_all_windows_no_profile_is_changed() {
    let data = tempfile::tempdir().unwrap();
    let core = start(data.path());
    let host = SshProfile {
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        ..profile("Build box")
    };
    let old = save(&core, host).await;
    let held = std::fs::File::open(data.path()).unwrap();
    held.lock().unwrap();
    let request = Request::SaveProfile {
        profile: Box::new(SshProfile {
            port: 2222,
            ..old.clone()
        }),
    };
    let refused = ask(&core, request).await;
    assert!(is_error(&refused, ErrorCode::Unavailable), "{refused:?}");
    let server = SshProfile {
        purpose: Some(SshPurpose::Server),
        agent_host: false,
        ..old
    };
    let server = save(&core, server).await;
    held.unlock().unwrap();
    assert_eq!(list(&core).await, [server]);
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
