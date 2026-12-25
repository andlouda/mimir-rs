//! Servers and agent hosts.

use super::*;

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
