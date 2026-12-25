//! The socket on the host: old, gone, replaced, or with too long a path.

use super::*;

/// An old socket nobody listens on at this device's place is replaced.
/// Anything else at that place: the host says why, and Mimir does not try
/// again on the same connection, however often it is asked and however
/// many panes are opened; only on the next connect.
#[tokio::test]
async fn an_old_socket_is_replaced_and_anything_else_is_tried_once_per_connection() {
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
    mimir.cut();
    mimir.ended(&[first]).await;
    // Switched on without a connection: nothing is tried yet.
    let profile = mimir.switch_on(&profile).await;
    let socket = mimir.socket_of(&profile);
    let directory = server.home().join(".mimir-rs");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();

    // An old socket that nobody listens on.
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    assert!(is_socket(&socket) && !listened_on(&socket));
    let pane = mimir.open(&profile).await;
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    assert!(listened_on(&socket), "the old socket was not replaced");
    mimir.cut();
    mimir.ended(&[pane]).await;

    // Something that is no socket at its place.
    std::fs::remove_file(&socket).unwrap();
    std::fs::write(&socket, b"not a socket").unwrap();
    let blocked = mimir.open(&profile).await;
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::DirectoryUnsafe),
        "{hooks:?}"
    );
    assert!(
        hooks.switched_on && hooks.connected && !hooks.active,
        "{hooks:?}"
    );
    let (_, said) = mimir.environment_of(blocked).await;
    assert_eq!(said, "none");
    // Left as it is.
    assert_eq!(std::fs::read(&socket).unwrap(), b"not a socket");

    // The obstacle goes. On this connection nothing is tried again: asked
    // several times, and with another pane, the place stays empty.
    std::fs::remove_file(&socket).unwrap();
    for _ in 0..3 {
        let hooks = mimir.hooks_of(&profile).await;
        assert_eq!(
            hooks.forward,
            failed(HostHooksProblem::DirectoryUnsafe),
            "{hooks:?}"
        );
    }
    let another = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(another).await;
    assert_eq!(said, "none");
    assert!(!socket.exists(), "tried again on the same connection");
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::DirectoryUnsafe),
        "{hooks:?}"
    );

    // The next connect tries again, and it works.
    mimir.cut();
    mimir.ended(&[blocked, another]).await;
    let pane = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    assert!(is_socket(&socket) && listened_on(&socket));
    mimir.stop().await;
}

/// The socket on the host goes while the connection stands: the first
/// question about the hooks after that finds it, the host says so, and
/// nothing is tried again on this connection; the next connect sets it up
/// anew.
#[tokio::test]
async fn a_socket_that_went_while_connected_is_found_and_set_up_on_the_next_connect() {
    if !has_sender() {
        return;
    }
    let Some(server) = Server::start(false, "", "home") else {
        return;
    };
    let logging = server.logging_ssh();
    let mut mimir = Mimir::start(&server, "one", Some(logging));
    let profile = mimir.store("vm", false).await;
    let first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    let profile = mimir.switch_on(&profile).await;
    // A pane waits for the forward: once it stands, the pane has the
    // socket. (Nothing asks about the hooks before the socket goes.)
    let pane = mimir.open(&profile).await;
    let socket = mimir.socket_of(&profile);
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());
    assert!(is_socket(&socket));
    assert_eq!(server.forwards_asked(), 1);

    // Somebody takes the socket away.
    std::fs::remove_file(&socket).unwrap();
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::SocketGone),
        "{hooks:?}"
    );
    assert!(
        hooks.switched_on && hooks.connected && !hooks.active,
        "{hooks:?}"
    );

    // Not again on this connection.
    for _ in 0..3 {
        let hooks = mimir.hooks_of(&profile).await;
        assert_eq!(hooks.forward, failed(HostHooksProblem::SocketGone));
    }
    let later = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(later).await;
    assert_eq!(said, "none");
    assert!(!socket.exists());
    assert_eq!(
        server.forwards_asked(),
        1,
        "asked again on the same connection"
    );

    // The next connect sets it up anew.
    mimir.cut();
    mimir.ended(&[first, pane, later]).await;
    let pane = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());
    assert!(is_socket(&socket) && listened_on(&socket));
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(hooks.forward, HostHooksForward::Up, "{hooks:?}");
    assert_eq!(server.forwards_asked(), 2);
    mimir.stop().await;
}

/// Finding M7 of the council: a program on the host puts a socket of its
/// own in the place of the forwarded one and would get every event and
/// answer every check. The next question finds it, the host says so, and
/// the foreign socket is gone.
#[tokio::test]
async fn a_socket_that_was_replaced_while_connected_is_found_and_taken_away() {
    if !has_sender() {
        return;
    }
    let Some(server) = Server::start(false, "", "home") else {
        return;
    };
    let logging = server.logging_ssh();
    let mut mimir = Mimir::start(&server, "one", Some(logging));
    let profile = mimir.store("vm", false).await;
    let _first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    let profile = mimir.switch_on(&profile).await;
    let pane = mimir.open(&profile).await;
    let socket = mimir.socket_of(&profile);
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, socket.display().to_string());

    // Made beside and renamed into place: another file for certain.
    let beside = socket.with_file_name("other");
    let foreign = std::os::unix::net::UnixListener::bind(&beside).unwrap();
    std::fs::rename(&beside, &socket).unwrap();
    assert!(is_socket(&socket));
    let hooks = mimir.hooks_of(&profile).await;
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::SocketReplaced),
        "{hooks:?}"
    );
    assert!(!hooks.active, "{hooks:?}");
    assert!(!socket.exists(), "the foreign socket stayed");
    let later = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(later).await;
    assert_eq!(said, "none");
    assert_eq!(server.forwards_asked(), 1);
    drop(foreign);
    mimir.stop().await;
}

/// A home on the host so long that the path of the socket would not do
/// for a Unix socket: the host says so, and nothing is forwarded.
#[tokio::test]
async fn a_home_too_long_for_the_path_of_a_socket_is_said() {
    if !has_sender() {
        return;
    }
    let long = format!("home-{}", "h".repeat(60));
    let Some(server) = Server::start(false, "", &long) else {
        return;
    };
    let mut mimir = Mimir::start(&server, "one", None);
    let profile = mimir.store("vm", false).await;
    let _first = mimir.open(&profile).await;
    mimir.check_home(&profile).await;
    let socket = mimir.socket_of(&profile);
    assert!(
        socket.as_os_str().len() > remote_hooks::MAX_SOCKET_PATH,
        "the home of the test is not long enough: {}",
        socket.display()
    );
    let profile = mimir.switch_on(&profile).await;
    let hooks = mimir
        .hooks_until(&profile, |hooks| hooks.forward != HostHooksForward::Off)
        .await;
    assert_eq!(
        hooks.forward,
        failed(HostHooksProblem::PathUnusable),
        "{hooks:?}"
    );
    assert!(!hooks.active);
    assert!(!socket.exists());
    let pane = mimir.open(&profile).await;
    let (_, said) = mimir.environment_of(pane).await;
    assert_eq!(said, "none");
    mimir.stop().await;
}
