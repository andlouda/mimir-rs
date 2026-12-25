//! The remote, the branch and the worktree of a pane.

use super::*;

async fn remote_of(core: &Core, pane: PaneId) -> Option<String> {
    match core.request(Request::PaneRemote { pane }).await {
        Response::PaneRemote { remote } => remote,
        other => panic!("no answer about the remote: {other:?}"),
    }
}

#[tokio::test]
async fn the_remote_of_a_pane_is_that_of_the_directory_of_its_agent() {
    let host = with_an_agent();
    host.set(|script| {
        // The shell works somewhere else than the agent it started: the
        // agent's directory counts.
        script.remotes.insert(
            "/home/u/proj".to_owned(),
            "git@gitlab.example.org:group/project.git".to_owned(),
        );
        script.remotes.insert(
            "/home/u".to_owned(),
            "git@gitlab.example.org:other/home.git".to_owned(),
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;

    let remote = remote_of(&core, pane).await;

    assert_eq!(
        remote.as_deref(),
        Some("https://gitlab.example.org/group/project")
    );
    assert_eq!(
        host.script.lock().unwrap().remote_asked,
        ["/home/u/proj".to_owned()]
    );
    core.stop().await;
}

#[tokio::test]
async fn without_an_agent_the_remote_of_a_pane_is_that_of_its_first_process() {
    let host = with_an_agent();
    host.set(|script| {
        script.listing = "1 0 init\n40 1 -bash\n".to_owned();
        script.remotes.insert(
            "/home/u".to_owned(),
            "https://github.com/owner/repo.git".to_owned(),
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;

    assert_eq!(
        remote_of(&core, pane).await.as_deref(),
        Some("https://github.com/owner/repo")
    );
    core.stop().await;
}

#[tokio::test]
async fn a_user_and_a_password_in_the_remote_never_leave_the_core() {
    let host = with_an_agent();
    host.set(|script| {
        script.remotes.insert(
            "/home/u/proj".to_owned(),
            "https://oauth2:s3cr3t-token@gitlab.example.org/group/project.git".to_owned(),
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;

    let answer = core.request(Request::PaneRemote { pane }).await;

    assert_eq!(
        answer,
        Response::PaneRemote {
            remote: Some("https://gitlab.example.org/group/project".to_owned())
        }
    );
    assert!(!format!("{answer:?}").contains("s3cr3t"));
    core.stop().await;
}

#[tokio::test]
async fn no_remote_a_remote_that_is_no_address_or_nothing_known_of_the_pane_say_nothing() {
    // The host has no remote for the directory.
    let host = with_an_agent();
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(remote_of(&core, pane).await, None);
    core.stop().await;

    // The host tells something that is no remote of a project.
    let host = with_an_agent();
    host.set(|script| {
        script
            .remotes
            .insert("/home/u/proj".to_owned(), "/srv/git/project.git".to_owned());
    });
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(remote_of(&core, pane).await, None);
    core.stop().await;

    // The host does not know the session of the pane.
    let host = with_an_agent();
    host.set(|script| {
        script.sessions.clear();
        script.remotes.insert(
            "/home/u/proj".to_owned(),
            "https://github.com/owner/repo.git".to_owned(),
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(remote_of(&core, pane).await, None);
    assert!(host.script.lock().unwrap().remote_asked.is_empty());
    core.stop().await;

    // The host does not answer the question for the processes at all.
    let host = with_an_agent();
    host.set(|script| {
        script.cannot = true;
        script.remotes.insert(
            "/home/u/proj".to_owned(),
            "https://github.com/owner/repo.git".to_owned(),
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;
    assert_eq!(remote_of(&core, pane).await, None);
    core.stop().await;
}

#[tokio::test]
async fn the_branch_of_every_pane_is_told_for_the_directory_of_its_agent_and_nothing_unknown() {
    let host = with_an_agent();
    let worktree = GitHead {
        at: GitAt::Branch {
            name: "fix/login".to_owned(),
        },
        worktree: Some("hotfix".to_owned()),
    };
    host.set(|script| {
        // The shell works somewhere else than the agent it started: the
        // agent's directory counts.
        script
            .heads
            .insert("/home/u/proj".to_owned(), worktree.clone());
        script.heads.insert(
            "/home/u".to_owned(),
            GitHead {
                at: GitAt::Detached {
                    commit: "1a2b3c4".to_owned(),
                },
                worktree: None,
            },
        );
    });
    let (core, pane) = core_with_a_pane(&host).await;

    let answer = core.request(Request::PaneBranches {}).await;

    assert_eq!(
        answer,
        Response::PaneBranches {
            branches: vec![PaneBranch {
                pane,
                head: worktree,
                top: None,
            }],
        }
    );
    core.stop().await;

    // Where the directory is nowhere in Git, the pane is not in the list.
    let host = with_an_agent();
    let (core, _pane) = core_with_a_pane(&host).await;
    assert_eq!(
        core.request(Request::PaneBranches {}).await,
        Response::PaneBranches { branches: vec![] }
    );
    core.stop().await;
}

#[tokio::test]
async fn the_top_of_the_worktree_of_a_pane_is_told_with_its_branch_and_only_as_plain_text() {
    let main = GitHead {
        at: GitAt::Branch {
            name: "main".to_owned(),
        },
        worktree: None,
    };
    for (top, told) in [
        // A worktree the agent works in, shown as the header shows a
        // directory: this host reports no home, so no "~".
        ("/home/u/proj", Some("/home/u/proj")),
        (
            "/srv/agents/wt/one/two/proj",
            Some("\u{2026}/wt/one/two/proj"),
        ),
        // What hides or turns something is no top; the branch stays.
        ("/home/u/pr\u{202e}oj", None),
        ("/home/u/pr\u{200b}oj", None),
        ("/home/u/proj\nbranch evil", None),
        ("relative/proj", None),
    ] {
        let host = with_an_agent();
        host.set(|script| {
            script.heads.insert("/home/u/proj".to_owned(), main.clone());
            script
                .tops
                .insert("/home/u/proj".to_owned(), top.to_owned());
        });
        let (core, pane) = core_with_a_pane(&host).await;

        let answer = core.request(Request::PaneBranches {}).await;

        assert_eq!(
            answer,
            Response::PaneBranches {
                branches: vec![PaneBranch {
                    pane,
                    head: main.clone(),
                    top: told.map(str::to_owned),
                }],
            },
            "{top:?}"
        );
        core.stop().await;
    }
}

#[tokio::test]
async fn the_remote_of_a_pane_that_is_not_there_is_an_error() {
    let host = with_an_agent();
    let (core, _pane) = core_with_a_pane(&host).await;

    match core
        .request(Request::PaneRemote { pane: PaneId(999) })
        .await
    {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::UnknownPane),
        other => panic!("{other:?}"),
    }
    core.stop().await;
}
