//! The user's SSH settings name the very key the profile chose: that is no
//! other key, so nothing is asked (`docs/SPEC.md`, "Nur der gewählte
//! Schlüssel": asked is where the answer names *another* `identityfile`).
//! Found by the acceptance tests over SSH (`e2e/ssh-accept.sh`), whose
//! profile and settings name one key: the pane asked what to do about the
//! keys "besides the chosen one" and listed the chosen one.

use mimir_proto::ssh::SshJump;

use super::*;

/// A profile with this key file.
fn with_key(server: &Server, key: &Path) -> SshProfile {
    SshProfile {
        name: "By key file".to_owned(),
        auth: SshAuth::Key,
        key_path: key.display().to_string(),
        ..server.profile(SshLogin::Configured)
    }
}

fn settings(server: &Server, text: &str) {
    std::fs::write(server.path("ssh_config"), text).unwrap();
}

fn core_of(server: &Server) -> (Core, Receiver<Event>) {
    core_for(
        server,
        Path::new("ssh"),
        Path::new("ssh-keygen"),
        Duration::from_secs(5),
    )
}

#[tokio::test]
async fn settings_that_name_the_chosen_key_ask_nothing_and_one_beside_it_is_named_alone() {
    let Some(server) = Server::start() else {
        return;
    };
    let (chosen, chosen_line) = own_key(&server, "chosen_key");
    let (other, _) = own_key(&server, "other_key");
    server.authorize(&chosen_line);
    settings(
        &server,
        &format!("Host *\n  IdentityFile {}\n", chosen.display()),
    );
    let (core, mut events) = core_of(&server);
    set_up_vault(&core).await;
    let profile = saved(&core, with_key(&server, &chosen)).await;
    let pane = test_login(&core, &profile.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!((failure, exit), (None, Some(Exit::Code(0))), "{said}");
    assert_eq!(server.logins(), 1);
    server.end_connections();

    // Another key beside it: asked, and only that one is another key.
    settings(
        &server,
        &format!(
            "Host *\n  IdentityFile {}\n  IdentityFile {}\n",
            chosen.display(),
            other.display()
        ),
    );
    let pane = test_login(&core, &profile.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!(
        failure,
        Some(ConnectFailure::OtherKeys {
            offered: vec![other.display().to_string()],
            blocked: None,
            hops: Vec::new(),
        }),
        "{said}"
    );
    assert_eq!(exit, Some(Exit::Lost), "{said}");
    assert_eq!(server.logins(), 1, "nothing started before the answer");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Each login of the way is held against its own key: the key of the jump
/// host is another key for the host behind it, and the other way round.
#[tokio::test]
async fn the_key_of_a_jump_host_is_the_chosen_one_for_that_jump_host_alone() {
    let Some(server) = Server::start() else {
        return;
    };
    let (target_key, target_line) = own_key(&server, "target_key");
    let (hop_key, hop_line) = own_key(&server, "hop_key");
    server.authorize(&format!("{target_line}\n{hop_line}"));
    let of_the_hop = format!(
        "Host hop\n  HostName 127.0.0.1\n  HostKeyAlias [127.0.0.1]:{}\n  IdentityFile {}\n",
        server.port,
        hop_key.display()
    );
    let of_the_target = |key: &Path| format!("Host 127.0.0.1\n  IdentityFile {}\n", key.display());
    settings(
        &server,
        &format!("{of_the_hop}{}", of_the_target(&target_key)),
    );
    let (core, mut events) = core_of(&server);
    set_up_vault(&core).await;
    let profile = saved(
        &core,
        SshProfile {
            jumps: vec![SshJump {
                host: "hop".to_owned(),
                port: server.port,
                user: server.user.clone(),
                auth: SshAuth::Key,
                key_path: hop_key.display().to_string(),
                ..SshJump::default()
            }],
            ..with_key(&server, &target_key)
        },
    )
    .await;
    let pane = test_login(&core, &profile.id).await;
    let (said, failure, exit, _) = until_there(&mut events, pane).await;
    assert_eq!((failure, exit), (None, Some(Exit::Code(0))), "{said}");
    assert_eq!(server.logins(), 2, "at the jump host and at the host");
    server.end_connections();

    // The key of the jump host in the settings of the target is another.
    settings(&server, &format!("{of_the_hop}{}", of_the_target(&hop_key)));
    let pane = test_login(&core, &profile.id).await;
    let (said, failure, _, _) = until_there(&mut events, pane).await;
    assert_eq!(
        failure,
        Some(ConnectFailure::OtherKeys {
            offered: vec![hop_key.display().to_string()],
            blocked: None,
            hops: Vec::new(),
        }),
        "{said}"
    );
    assert_eq!(server.logins(), 2, "nothing started before the answer");
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}
