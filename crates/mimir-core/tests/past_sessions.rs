//! The earlier sessions of an agent through the core (`docs/SPEC.md`,
//! "Seite Sitzungen: frühere Sitzungen fortsetzen"): the list of this
//! machine from session directories on the disk, hostile ones included,
//! and the line that resumes a session typed into a pane.
//!
//! The session files are made up for each test, below a home directory of
//! its own; nothing of the user's is read. Above each test stands the line
//! of the program to revert to see it fail.

#![allow(dead_code, unused_imports)]

include!("support/past_sessions.rs");

// Fails if `State::agent_sessions` in `src/core/past_sessions.rs` asks
// another host than this machine where no profile is named, or if
// `past_sessions::list` stops reading the ends of the files.
#[tokio::test]
async fn the_sessions_of_this_machine_are_listed_newest_first() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{OLDER}.jsonl"),
        typed("/home/u/proj", "the first thing").as_bytes(),
        1_700_000_000,
    );
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        (typed("/home/u/proj", "one") + &typed("/home/u/proj", "now fix\nthe test")).as_bytes(),
        1_700_000_600,
    );
    let core = core_on(&Scripted::at(home.path()));

    let (connected, readable, sessions, more) = sessions_of(&core, None).await;

    assert!(connected && readable);
    assert_eq!(more, 0);
    let told: Vec<_> = sessions
        .iter()
        .map(|session| {
            (
                session.session.as_str(),
                session.project.as_str(),
                session.modified_ms,
                session.directory.as_deref(),
                session.last_prompt.as_ref().map(|said| said.as_str()),
                session.pane,
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            (
                ID,
                PROJECT,
                1_700_000_600_000,
                Some("/home/u/proj"),
                Some("now fix the test"),
                None
            ),
            (
                OLDER,
                PROJECT,
                1_700_000_000_000,
                Some("/home/u/proj"),
                Some("the first thing"),
                None
            ),
        ]
    );
    core.stop().await;
}

// Fails if the listing follows a link (`entry.metadata()` replaced by
// `std::fs::metadata` in `src/host/one_below.rs`), lists a name that is not
// plain, or if `past_sessions::newest` takes a file whose name is no
// session.
#[tokio::test]
async fn a_hostile_session_directory_lists_only_what_is_a_session() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let good = typed("/home/u/proj", "hello");
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        good.as_bytes(),
        100,
    );
    let project = home.path().join(".claude/projects").join(PROJECT);
    // Names that would be more than a word on a command line.
    for name in [
        "0b7d1c9e;reboot.jsonl",
        "0b7d1c9e reboot.jsonl",
        "$(reboot).jsonl",
        "`reboot`.jsonl",
        "0b7d1c9e\nreboot.jsonl",
        "--dangerously-skip-permissions.jsonl",
        "-0b7d1c9e.jsonl",
        "agent-0b7d1c9e.jsonl",
        "0b7d1c9e.txt",
        "short.jsonl",
    ] {
        std::fs::write(project.join(name), good.as_bytes()).unwrap();
    }
    // A project that is a link out of the home, a session that is a link,
    // and a directory with the name of a session.
    std::fs::create_dir_all(outside.path().join("project")).unwrap();
    std::fs::write(
        outside.path().join(format!("project/{OLDER}.jsonl")),
        good.as_bytes(),
    )
    .unwrap();
    symlink(
        outside.path().join("project"),
        home.path().join(".claude/projects/-linked"),
    )
    .unwrap();
    symlink(
        outside.path().join(format!("project/{OLDER}.jsonl")),
        project.join(format!("{OLDER}.jsonl")),
    )
    .unwrap();
    std::fs::create_dir(project.join("22222222-2222-4333-8444-555555555555.jsonl")).unwrap();
    // A project whose name is not plain.
    for hostile in ["a b", "a;reboot", "$(id)"] {
        write_session(
            home.path(),
            hostile,
            &format!("{ID}.jsonl"),
            good.as_bytes(),
            100,
        );
    }
    let core = core_on(&Scripted::at(home.path()));

    let (_, readable, sessions, more) = sessions_of(&core, None).await;

    assert!(readable);
    assert_eq!(more, 0);
    let told: Vec<_> = sessions
        .iter()
        .map(|session| (session.project.as_str(), session.session.as_str()))
        .collect();
    assert_eq!(told, [(PROJECT, ID)]);
    core.stop().await;
}

// Fails if `past_sessions::read_ends` reads a file whole instead of its
// last `SUMMARY_END_BYTES`, or if `mimir_agents::summary` fails on what it
// is given instead of telling nothing.
#[tokio::test]
async fn an_oversized_or_broken_file_costs_only_what_it_would_have_said() {
    let home = tempfile::tempdir().unwrap();
    // One line of 3 MiB at the end: what is read of the file lies inside
    // that line, and says nothing.
    let mut huge = typed("/home/u/proj", "before the flood").into_bytes();
    huge.extend_from_slice(br#"{"type":"user","cwd":"/home/u/proj","message":{"content":""#);
    huge.extend(std::iter::repeat_n(b'x', 3 << 20));
    huge.extend_from_slice(b"\"}}\n");
    write_session(home.path(), PROJECT, &format!("{ID}.jsonl"), &huge, 300);
    // Broken lines around a good one, bytes that are no text, a prompt of
    // a length nobody shows, and a directory that does not fit the place.
    let mut broken = b"{\"type\":\"user\",\"cwd\":\n\xff\xfe\n[1,2,3]\n".to_vec();
    broken.extend_from_slice(typed("/etc", &"word ".repeat(20_000)).as_bytes());
    broken.extend_from_slice(b"{\"cwd\":\"/home/u/proj\"");
    write_session(
        home.path(),
        PROJECT,
        &format!("{OLDER}.jsonl"),
        &broken,
        200,
    );
    write_session(
        home.path(),
        PROJECT,
        "33333333-2222-4333-8444-555555555555.jsonl",
        b"",
        100,
    );
    let core = core_on(&Scripted::at(home.path()));

    let (_, _, sessions, _) = sessions_of(&core, None).await;

    assert_eq!(sessions.len(), 3);
    assert_eq!(sessions[0].size, huge.len() as u64);
    assert_eq!(sessions[0].directory, None);
    assert_eq!(sessions[0].last_prompt, None);
    // The file names `/etc`, which is not the directory of its project.
    assert_eq!(sessions[1].directory, None);
    let prompt = sessions[1].last_prompt.as_ref().expect("a prompt").as_str();
    assert!(prompt.starts_with("word word"));
    assert!(prompt.chars().count() <= MAX_PAST_PROMPT_CHARS);
    assert_eq!(sessions[2].directory, None);
    assert_eq!(sessions[2].last_prompt, None);
    core.stop().await;
}

// Fails if `listed` in `src/core/past_sessions.rs` no longer decides
// `resume_isolated` for every row (the rows would keep what the listing
// put there, which is "isolated" too: so this test also fails if the
// listing starts to say "plainly"), or if the user's list loses the line
// that would run.
#[tokio::test]
async fn while_the_records_of_isolated_panes_cannot_be_read_every_row_resumes_isolated() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "a secret prompt").as_bytes(),
        100,
    );
    write_session(home.path(), PROJECT, &format!("{OLDER}.jsonl"), b"", 50);
    let core = core_on(&Scripted::at(home.path()));

    let own = core.request(Request::AgentSessions { profile: None }).await;

    let Response::AgentSessions { sessions, .. } = &own else {
        panic!("no list: {own:?}");
    };
    assert_eq!(sessions.len(), 2);
    // The read of the records is a stub that answers "unknown" until the
    // branch that keeps them is in: nothing is taken for not isolated.
    assert!(sessions.iter().all(|session| session.resume_isolated));
    assert_eq!(
        sessions[0].resume_line.as_ref().map(|line| line.as_str()),
        Some(format!("cd '/home/u/proj' && claude --resume {ID}").as_str())
    );
    // Printing the answer shows nothing that was typed.
    assert!(!format!("{own:?}").contains("a secret prompt"));
    core.stop().await;
}

// Fails if `State::agent_sessions` asks this machine for a profile it has
// no host for (`Asked::Nowhere` answered like `Asked::Here`), or if a host
// without a home is taken for one that can list files.
#[tokio::test]
async fn a_profile_without_a_connection_and_a_machine_without_a_home_say_so() {
    let home = tempfile::tempdir().unwrap();
    write_session(home.path(), PROJECT, &format!("{ID}.jsonl"), b"", 100);
    let core = core_on(&Scripted::at(home.path()));
    let unknown = "0123456789abcdef0123456789abcdef";

    let (connected, readable, sessions, more) = sessions_of(&core, Some(unknown)).await;

    assert!(!connected && !readable);
    assert!(sessions.is_empty());
    assert_eq!(more, 0);
    core.stop().await;

    // The core as it starts without being told where the home is: the
    // machine is there, and says that it lets no files be read.
    let (core, mut events) = Core::start(CoreOptions::default());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let (connected, readable, sessions, _) = sessions_of(&core, None).await;
    assert!(connected && !readable);
    assert!(sessions.is_empty());
    core.stop().await;
}

// Fails if `State::shown_sessions` in `src/core/past_sessions.rs` no longer
// names the pane whose agent writes into a session (return an empty list),
// or names it for a session of another file.
#[tokio::test]
async fn a_session_that_a_pane_shows_names_that_pane() {
    let home = tempfile::tempdir().unwrap();
    let content = typed("/home/u/proj", "hello");
    write_session(
        home.path(),
        PROJECT,
        &format!("{OLDER}.jsonl"),
        content.as_bytes(),
        100,
    );
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        content.as_bytes(),
        200,
    );
    let host = Scripted::at(home.path());
    // Claude Code (41) runs below the shell of the pane, in `/home/u/proj`.
    *host.processes.lock().unwrap() = "40 1 -bash\n41 40 claude\n".to_owned();
    let core = core_on(&host);
    let pane = open_pane(&core).await;
    // The round over the agents finds it and reads the newest session of
    // its directory.
    let found = timeout(PATIENCE, core.request(Request::Agents {}))
        .await
        .expect("an answer");
    assert!(
        matches!(&found, Response::Agents { agents, .. } if agents.len() == 1),
        "{found:?}"
    );

    let (_, _, sessions, _) = sessions_of(&core, None).await;

    let panes: Vec<_> = sessions
        .iter()
        .map(|session| (session.session.as_str(), session.pane))
        .collect();
    assert_eq!(panes, [(ID, Some(pane)), (OLDER, None)]);
    core.stop().await;
}

// Fails if `State::type_resume` in `src/core/past_sessions.rs` types
// anything but the line of `past_sessions::resume_line`, or no longer
// sends Enter after it (take `bytes.push(b'\r')` away): resuming takes up
// the state that was left, so the line runs.
#[tokio::test]
async fn the_line_that_resumes_a_session_is_typed_and_sent() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    // A program that reads lines and writes each one back: what it writes
    // is what was sent to it, whole and once.
    let pane = open_pane_with(&core, "cat").await;

    let answer = type_resume(&core, pane, PROJECT, ID).await;

    assert_eq!(answer, Response::Done);
    let line = format!("cd '/home/u/proj' && claude --resume {ID}");
    // Once as the terminal shows what was typed, once from the program
    // that got the line when Enter came.
    let twice = format!("{line}\n{line}");
    let screen = screen_shows(&core, pane, &twice).await;
    assert_eq!(screen.trim_end(), twice);
    core.stop().await;
}

// Fails if `State::type_resume` types although the shell does not wait or
// the host cannot tell (drop either call of `waits`), or answers with a
// code that tells the window to stop asking.
#[tokio::test]
async fn nothing_is_typed_into_a_pane_whose_shell_does_not_wait() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane(&core).await;

    // Something else holds the terminal (a question of `ssh`, an editor),
    // the host cannot say, or the host cannot be asked.
    for said in [Ok(Some(false)), Ok(None), Err(())] {
        host.shell_says(said);
        let answer = type_resume(&core, pane, PROJECT, ID).await;
        assert_eq!(
            code_of(&answer),
            Some(ErrorCode::Unavailable),
            "{said:?}: {answer:?}"
        );
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!screen_of(&core, pane).await.contains("claude"));

    // Once it waits, the same request types the line.
    host.shell_says(Ok(Some(true)));
    assert_eq!(type_resume(&core, pane, PROJECT, ID).await, Response::Done);
    screen_shows(&core, pane, "claude --resume").await;
    core.stop().await;
}

// Fails if `State::type_resume` takes the directory or the id from the
// request as they are (build the line without `resume_line`), or answers a
// session that can never be resumed with a code that makes the window ask
// again.
#[tokio::test]
async fn a_session_that_cannot_be_resumed_is_refused_and_nothing_is_typed() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    // A session whose file names a place that is not that of its project.
    write_session(
        home.path(),
        PROJECT,
        &format!("{OLDER}.jsonl"),
        typed("/tmp; reboot", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane(&core).await;

    let refused = [
        // Not there.
        (PROJECT, "99999999-2222-4333-8444-555555555555"),
        ("-no-such-project", ID),
        // The file lies about where it ran.
        (PROJECT, OLDER),
        // Names that are no session and no project.
        (PROJECT, "0b7d1c9e;reboot"),
        (PROJECT, "0b7d1c9e\rreboot"),
        (PROJECT, "$(reboot)"),
        (PROJECT, "--dangerously-skip-permissions"),
        (PROJECT, "../../../etc/passwd"),
        ("../../etc", ID),
        ("a b", ID),
        ("", ID),
    ];
    for (project, session) in refused {
        let answer = type_resume(&core, pane, project, session).await;
        assert_eq!(
            code_of(&answer),
            Some(ErrorCode::Invalid),
            "{project:?} {session:?}: {answer:?}"
        );
    }
    // The directory of the session is gone.
    host.gone.lock().unwrap().push("/home/u/proj".to_owned());
    let answer = type_resume(&core, pane, PROJECT, ID).await;
    assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");

    // A pane that is not there.
    let answer = type_resume(&core, PaneId(9999), PROJECT, ID).await;
    assert_eq!(code_of(&answer), Some(ErrorCode::UnknownPane), "{answer:?}");

    tokio::time::sleep(Duration::from_millis(300)).await;
    let screen = screen_of(&core, pane).await;
    assert!(
        !screen.contains("claude") && !screen.contains("reboot"),
        "{screen}"
    );
    core.stop().await;
}

// Fails if `State::type_resume` in `src/core/past_sessions.rs` loses the
// second call of `waits`, the one after the session file was read: the
// shell that waited when the request came in may run something by the
// time the directory is known (finding RS-6).
#[tokio::test]
async fn the_shell_is_asked_once_more_right_before_the_line_is_typed() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane(&core).await;

    // It waits at the first look and holds something else at the second.
    host.shell_says(Ok(Some(false)));
    host.shell_next.lock().unwrap().push_back(Some(true));
    let answer = type_resume(&core, pane, PROJECT, ID).await;

    assert_eq!(code_of(&answer), Some(ErrorCode::Unavailable), "{answer:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!screen_of(&core, pane).await.contains("claude"));
    // Both looks were taken: the one that was queued is used up.
    assert!(host.shell_next.lock().unwrap().is_empty());
    core.stop().await;
}

// A session that ran already may hold half a line somebody typed there before
// this run: no line is sent into it. Fails if `State::pane_started` in `src/core.rs`
// no longer notes that the session of a pane that is taken up again was there
// (drop the call of `existed_before`).
#[tokio::test]
async fn no_line_is_typed_into_a_session_that_ran_before_this_run() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    for ran in [true, false] {
        let host = Scripted::at(home.path());
        if ran {
            host.running.lock().unwrap().push("pane-1".to_owned());
        }
        let core = core_on(&host);
        let reopened = core
            .request(Request::ReopenPane {
                session: "pane-1".to_owned(),
                directory: None,
                columns: 200,
                rows: 24,
                isolated: true,
            })
            .await;
        let Response::PaneReopened { pane, anew, .. } = reopened else {
            panic!("no pane: {reopened:?}");
        };
        assert_eq!(anew, !ran);
        isolate(&core, pane, true).await;
        let answer = type_resume(&core, pane, PROJECT, ID).await;
        if ran {
            assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{answer:?}");
            assert!(!screen_of(&core, pane).await.contains("claude"));
        } else {
            assert_eq!(answer, Response::Done);
        }
        core.stop().await;
    }
}
