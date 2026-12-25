//! Connections of two devices, lost ones and refused forwards.

use super::*;

/// Two devices with the same profile on the same host: each has a socket
/// of its own there, the events of a pane go to the Mimir that opened it,
/// and the one that connects later takes nothing from the other. A removal
/// on one device leaves the other's socket, and the directory with it.
#[tokio::test]
async fn two_devices_with_the_same_profile_each_get_the_events_of_their_own_panes() {
    if !has_sender() {
        return;
    }
    let Some(server) = Server::start(false, "", "home") else {
        return;
    };
    let mut one = Mimir::start(&server, "one", None);
    let mut two = Mimir::start(&server, "two", None);
    assert_ne!(one.device(), two.device());

    let profile = one.store("vm", false).await;
    let _first = one.open(&profile).await;
    one.check_home(&profile).await;
    let profile = one.switch_on(&profile).await;
    one.give_profile_to(&two, &profile);

    // One socket per device, each named after its device.
    let (socket_one, socket_two) = (one.socket_of(&profile), two.socket_of(&profile));
    assert_ne!(socket_one, socket_two);
    for (mimir, socket) in [(&one, &socket_one), (&two, &socket_two)] {
        let name = socket.file_name().unwrap().to_str().unwrap().to_owned();
        assert_eq!(
            name,
            format!("hook-{}-{}.sock", &profile.id[..16], &mimir.device()[..16])
        );
    }

    let pane_one = one.open(&profile).await;
    let (mark_one, said) = one.environment_of(pane_one).await;
    assert_eq!(said, socket_one.display().to_string());
    one.start_agent(pane_one).await;

    // The second device connects later, with the same profile.
    let pane_two = two.open(&profile).await;
    let (mark_two, said) = two.environment_of(pane_two).await;
    assert_eq!(said, socket_two.display().to_string());
    two.start_agent(pane_two).await;

    // The first device's socket is still there and still listened on.
    assert!(is_socket(&socket_one) && listened_on(&socket_one));
    assert!(is_socket(&socket_two) && listened_on(&socket_two));
    for mimir in [&one, &two] {
        let hooks = mimir.hooks_of(&profile).await;
        assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
        assert!(hooks.active, "{hooks:?}");
    }

    // Each pane's events reach the Mimir that opened it.
    let host = one.side(&profile);
    let sender = sender_of(&host).await;
    send_event(&host, &sender, &mark_one, &socket_one, "UserPromptSubmit").await;
    send_event(&host, &sender, &mark_two, &socket_two, "UserPromptSubmit").await;
    let agent = one.agent_until(pane_one, from_hooks_working).await;
    assert_eq!(agent.kind, AgentKind::ClaudeCode);
    two.agent_until(pane_two, from_hooks_working).await;
    // And the first still gets them after the second connected.
    send_event(&host, &sender, &mark_one, &socket_one, "Stop").await;
    one.agent_until(pane_one, |agent| {
        agent.from_hooks && agent.state == AgentState::Done
    })
    .await;
    two.agent_until(pane_two, from_hooks_working).await;

    // The second device removes its hooks. An old socket of the earlier
    // build (one per profile) goes with them; the first device's socket
    // stays, and the directory with it.
    let old = server
        .home()
        .join(".mimir-rs")
        .join(format!("hook-{}.sock", profile.id));
    drop(std::os::unix::net::UnixListener::bind(&old).unwrap());
    assert!(is_socket(&old));
    two.check_home(&profile).await;
    let plan = two.plan(&profile, HostHooksChange::Remove).await;
    assert_eq!(plan.file_after, HostFileAfter::Unchanged);
    assert_eq!(two.apply(&plan).await, Response::Done);
    assert!(!socket_two.exists(), "this device's socket stayed");
    assert!(!old.exists(), "the socket of the earlier build stayed");
    assert!(is_socket(&socket_one), "the other device's socket went");
    assert!(server.home().join(".mimir-rs").is_dir());
    let hooks = two.hooks_of(&profile).await;
    assert!(!hooks.switched_on && !hooks.active, "{hooks:?}");

    // The first device still gets its events.
    send_event(&host, &sender, &mark_one, &socket_one, "UserPromptSubmit").await;
    one.agent_until(pane_one, from_hooks_working).await;

    two.stop().await;
    assert!(is_socket(&socket_one));
    one.stop().await;
    // The socket left the host with the connection.
    assert!(!is_socket(&socket_one));
}

/// While the connection is lost the host says so; the next pane connects
/// anew and forwards again, also after the host was started anew and its
/// directory for the sockets is gone.
#[tokio::test]
async fn a_lost_connection_is_said_and_the_next_pane_forwards_again_even_after_a_restart() {
    if !has_sender() {
        return;
    }
    let Some(server) = Server::start(false, "", "home") else {
        return;
    };
    let mut mimir = Mimir::start(&server, "one", None);
    let profile = mimir.store("vm", false).await;
    let first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    let profile = mimir.switch_on(&profile).await;
    let hooks = mimir
        .hooks_until(&profile, |hooks| hooks.forward != HostHooksForward::Off)
        .await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    let socket = mimir.socket_of(&profile);
    assert!(is_socket(&socket));

    mimir.cut();
    mimir.ended(&[first]).await;
    // Without a connection: switched on, not connected, nothing reaches
    // Mimir.
    let hooks = mimir.hooks_of(&profile).await;
    assert!(hooks.switched_on, "{hooks:?}");
    assert!(!hooks.connected, "{hooks:?}");
    assert!(!hooks.active, "{hooks:?}");

    // The host starts anew meanwhile: its directory for the sockets is
    // gone.
    std::fs::remove_dir_all(server.home().join(".mimir-rs")).unwrap();

    let pane = mimir.open(&profile).await;
    let (mark, said) = mimir.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());
    let directory = std::fs::symlink_metadata(server.home().join(".mimir-rs")).unwrap();
    assert!(directory.is_dir());
    assert_eq!(directory.mode() & 0o777, 0o700);
    assert!(is_socket(&socket) && listened_on(&socket));
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    assert!(hooks.connected && hooks.active, "{hooks:?}");

    mimir.start_agent(pane).await;
    let host = mimir.side(&profile);
    let sender = sender_of(&host).await;
    send_event(&host, &sender, &mark, &socket, "UserPromptSubmit").await;
    mimir.agent_until(pane, from_hooks_working).await;
    mimir.stop().await;
}

/// A server that refuses to forward (`AllowStreamLocalForwarding no`): the
/// host says so, Mimir asks the connection exactly once, and an agent in a
/// session on the host is still found, from its session file.
#[tokio::test]
async fn a_refused_forward_is_asked_once_per_connection_and_the_session_file_is_read() {
    let Some(server) = Server::start(true, "AllowStreamLocalForwarding no\n", "home") else {
        return;
    };
    let logging = server.logging_ssh();
    let mut mimir = Mimir::start(&server, "one", Some(logging));
    let profile = mimir.store("vm", true).await;
    let _first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    assert_eq!(server.forwards_asked(), 0, "forwarded with the switch off");
    let profile = mimir.switch_on(&profile).await;
    let hooks = mimir
        .hooks_until(&profile, |hooks| hooks.forward != HostHooksForward::Off)
        .await;
    if !has_sender() {
        // Without a sender nothing is forwarded at all.
        assert_eq!(hooks.forward, failed(HostHooksProblem::NoSender));
        mimir.stop().await;
        return;
    }
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::ForwardRefused),
        "{hooks:?}"
    );
    assert!(
        hooks.switched_on && hooks.connected && !hooks.active,
        "{hooks:?}"
    );
    assert_eq!(server.forwards_asked(), 1);

    // Asked again, and another pane on the same connection: not again.
    for _ in 0..3 {
        let hooks = mimir.hooks_of(&profile).await;
        assert_eq!(hooks.forward, failed(HostHooksProblem::ForwardRefused));
    }
    let pane = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, "none");
    assert_eq!(
        server.forwards_asked(),
        1,
        "asked again on the same connection"
    );

    // The agent in the session is found all the same: from its session
    // file, not from hooks.
    mimir.start_agent(pane).await;
    let agent = mimir
        .agent_until(pane, |agent| {
            agent.kind == AgentKind::ClaudeCode && !agent.from_hooks
        })
        .await;
    assert!(!agent.from_hooks);
    assert_eq!(server.forwards_asked(), 1);
    mimir.stop().await;
}
