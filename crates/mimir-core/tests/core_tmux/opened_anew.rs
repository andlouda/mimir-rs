//! Sessions that are opened anew after a restart.

use super::*;

// A restart of the machine (docs/SPEC.md, "Lokale Panes nach einem Neustart
// des Rechners"): the tmux server is gone with its sessions, and what the
// last run kept is opened anew.

/// A shell for the panes of a core that ends itself and everything it
/// started after ten minutes, like the scripts of the other tests: the
/// panes of these tests are opened without a command.
fn guarded_shell(server: &Server) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = server.directory.path().join("guarded-shell");
    std::fs::write(
        &path,
        format!("#!/bin/sh\n{WATCHDOG}\nexec /bin/sh \"$@\"\n"),
    )
    .expect("the shell is written");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("the shell can be started");
    path
}

/// A core on the server of the test whose panes start the guarded shell.
fn core_with_shell(server: &Server, shell: &std::path::Path) -> (Core, Receiver<Event>) {
    Core::start(CoreOptions {
        shell: shell.to_owned(),
        tmux: TmuxServer {
            socket: TmuxSocket::Path(server.socket()),
            ..TmuxServer::default()
        },
        ..CoreOptions::default()
    })
}

/// A directory of the test, as the system names it (without links).
fn test_directory(server: &Server, name: &str) -> String {
    let path = server.directory.path().join(name);
    std::fs::create_dir_all(&path).expect("the directory is made");
    std::fs::canonicalize(&path)
        .expect("the directory has a name")
        .to_str()
        .expect("the name is text")
        .to_owned()
}

/// Asks where the shells of the sessions work until `session` is told,
/// and says where.
async fn directory_of(core: &Core, session: &str) -> String {
    let mut told = Vec::new();
    for _ in 0..200 {
        match core.request(Request::SessionDirectories {}).await {
            Response::SessionDirectories { directories } => told = directories,
            other => panic!("no directories: {other:?}"),
        }
        if let Some(place) = told.iter().find(|place| place.session == session) {
            return place.directory.clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the directory of {session} was never told, but {told:?}");
}

fn reopen_request(session: &str, directory: Option<&str>) -> Request {
    Request::ReopenPane {
        session: session.into(),
        directory: directory.map(str::to_owned),
        columns: 80,
        rows: 24,
        isolated: false,
    }
}

/// The rest of owner's decision D6 (docs/SPEC.md, "Kein gemeinsamer Verlauf
/// der Shell"), with a real bash and a home of its own: the shell of a pane
/// that was isolated in the last run and is opened anew reads no history
/// file and writes none. The same pane without isolation does both, so the
/// test would see it.
///
/// On the old code the isolated pane did both as well: `ReopenPane` did not
/// know that it was isolated.
#[tokio::test]
async fn the_shell_of_an_isolated_pane_opened_anew_reads_and_writes_no_history_file() {
    use std::os::unix::fs::PermissionsExt;
    let Some(server) = Server::start() else {
        return;
    };
    let home = test_directory(&server, "home");
    let history = PathBuf::from(&home).join(".bash_history");
    let before = "echo from-another-shell\n";
    let shell = server.directory.path().join("guarded-bash");
    std::fs::write(
        &shell,
        format!(
            "#!/bin/sh\n{WATCHDOG}\nHOME='{home}'; export HOME\nexec bash --norc --noprofile\n"
        ),
    )
    .expect("the shell is written");
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755))
        .expect("the shell can be started");
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);

    for (session, isolated) in [("pane-1", true), ("pane-2", false)] {
        std::fs::write(&history, before).expect("the history of another shell");
        let request = Request::ReopenPane {
            session: session.to_owned(),
            directory: None,
            columns: 80,
            rows: 24,
            isolated,
        };
        let reopened = timeout(PATIENCE, core.request(request))
            .await
            .expect("answers in time");
        let Response::PaneReopened { pane, .. } = reopened else {
            panic!("not opened: {reopened:?}");
        };
        // What the shell knows of the commands of others.
        let typed = Request::Input {
            pane,
            bytes: b"history; echo typed-$((40 + 2))\n".to_vec(),
        };
        assert_eq!(core.request(typed).await, Response::Done);
        let shown = screen_shows(&core, pane, "typed-42").await;
        assert_eq!(
            shown.contains("from-another-shell"),
            !isolated,
            "{session}: {shown}"
        );
        // It ends as a shell does when the user leaves it: now it would
        // write.
        let typed = Request::Input {
            pane,
            bytes: b"exit\n".to_vec(),
        };
        assert_eq!(core.request(typed).await, Response::Done);
        for _ in 0..200 {
            if !sessions(&core).await.iter().any(|name| name == session) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!sessions(&core).await.iter().any(|name| name == session));
        let after = std::fs::read_to_string(&history).expect("the file is there");
        if isolated {
            assert_eq!(after, before, "{session}");
        } else {
            assert!(after.contains("typed-$((40 + 2))"), "{session}: {after}");
        }
    }
}

#[tokio::test]
async fn a_session_lost_with_the_machine_is_made_anew_in_its_directory_and_said_to_be_new() {
    let Some(server) = Server::start() else {
        return;
    };
    let shell = guarded_shell(&server);
    let work = test_directory(&server, "work");
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);
    let opened = core
        .request(Request::OpenPane {
            command: None,
            directory: Some(work.clone()),
            session: Some("pane-4".into()),
            columns: 80,
            rows: 24,
        })
        .await;
    let pane = match opened {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    };
    // The shell's directory is told for its session and pane.
    assert_eq!(directory_of(&core, "pane-4").await, work);
    let told = match core.request(Request::SessionDirectories {}).await {
        Response::SessionDirectories { directories } => directories,
        other => panic!("no directories: {other:?}"),
    };
    assert_eq!(
        told,
        [mimir_proto::SessionDirectory {
            pane,
            session: "pane-4".into(),
            directory: work.clone(),
        }]
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    restart_the_machine(&server);
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);
    assert_eq!(sessions(&core).await, Vec::<String>::new());

    let reopened = timeout(
        PATIENCE,
        core.request(reopen_request("pane-4", Some(&work))),
    )
    .await
    .expect("answers in time");

    // A new program in a new session of the same name, in the directory it
    // was left in.
    assert!(
        matches!(
            reopened,
            Response::PaneReopened {
                anew: true,
                at_home: false,
                ..
            }
        ),
        "{reopened:?}"
    );
    assert_eq!(sessions_once_there(&core, "pane-4").await, ["pane-4"]);
    assert_eq!(directory_of(&core, "pane-4").await, work);
}

#[tokio::test]
async fn a_directory_that_is_gone_starts_the_new_session_at_home_and_says_so() {
    let Some(server) = Server::start() else {
        return;
    };
    let shell = guarded_shell(&server);
    let gone = format!("{}/gone", test_directory(&server, "was-here"));
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);

    let reopened = timeout(
        PATIENCE,
        core.request(reopen_request("pane-2", Some(&gone))),
    )
    .await
    .expect("answers in time");

    assert!(
        matches!(
            reopened,
            Response::PaneReopened {
                anew: true,
                at_home: true,
                ..
            }
        ),
        "{reopened:?}"
    );
    assert_eq!(sessions_once_there(&core, "pane-2").await, ["pane-2"]);
    // Not where it cannot be.
    assert_ne!(directory_of(&core, "pane-2").await, gone);
}

#[tokio::test]
async fn a_session_that_is_there_after_all_is_shown_as_it_is_and_not_said_to_be_new() {
    let Some(server) = Server::start() else {
        return;
    };
    let shell = guarded_shell(&server);
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);
    let pane = open(&core, "pane-6", "printf 'still the old one'; sleep 600").await;
    screen_shows(&core, pane, "still the old one").await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    let (core, events) = core_with_shell(&server, &shell);
    drain(events);
    let reopened = timeout(PATIENCE, core.request(reopen_request("pane-6", None)))
        .await
        .expect("answers in time");

    let pane = match reopened {
        Response::PaneReopened {
            pane,
            anew: false,
            at_home: false,
        } => pane,
        other => panic!("not shown as it is: {other:?}"),
    };
    screen_shows(&core, pane, "still the old one").await;
}

#[tokio::test]
async fn only_a_session_of_mimirs_making_that_no_pane_shows_is_opened_anew() {
    let Some(server) = Server::start() else {
        return;
    };
    let shell = guarded_shell(&server);
    let (core, events) = core_with_shell(&server, &shell);
    drain(events);
    let shown = open(&core, "pane-1", "printf shown; sleep 600").await;
    screen_shows(&core, shown, "shown").await;

    for refused in [
        reopen_request("work", None),
        reopen_request("pane-07", None),
        reopen_request("pane-1", None),
        // What the last run kept is data: only a plain absolute path.
        reopen_request("pane-3", Some("relative/path")),
        reopen_request("pane-3", Some("/tmp/a\nline")),
    ] {
        let response = core.request(refused.clone()).await;
        assert!(
            is_error(&response, ErrorCode::Invalid),
            "{refused:?}: {response:?}"
        );
    }
    // Nothing was opened.
    assert_eq!(panes(&core).await, [shown]);
    assert_eq!(sessions(&core).await, ["pane-1"]);
}
