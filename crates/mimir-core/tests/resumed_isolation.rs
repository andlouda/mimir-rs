//! Whether an earlier session resumes isolated, with the record of the
//! isolated panes the core really keeps in its data directory
//! (`docs/SPEC.md`, "Fortsetzen, isoliert"): a session that may have run
//! isolated comes back isolated, one that did not comes back as ever, and
//! that only while the record is intact. The rule itself, with made-up
//! records, is tested in `src/isolation_read_tests.rs`; a session of tmux
//! that is entered again, in `closed_sessions.rs`.
#![allow(dead_code, unused_imports)]

include!("support/past_sessions.rs");

use mimir_core::isolated_panes::pane_records::{HORIZON_ID, KIND};
use mimir_core::store::Store;

/// 1 December 2026, 12:00 and 13:00 UTC: long after the record of these
/// tests began, and before every pane they open.
const BEGAN: &str = "2026-12-01T12:00:00.000Z";
const CHANGED_S: u64 = 1_796_130_000;

/// A session file that says when it began.
fn write_dated_session(home: &Path, changed_s: u64) {
    let line = serde_json::json!({
        "type": "user",
        "cwd": "/home/u/proj",
        "timestamp": BEGAN,
        "message": {"role": "user", "content": "go on"},
    });
    let content = format!("{line}\n");
    write_session(
        home,
        PROJECT,
        &format!("{ID}.jsonl"),
        content.as_bytes(),
        changed_s,
    );
}

/// A data directory whose record of the isolated panes began long before
/// every time of these tests.
fn with_an_old_record() -> tempfile::TempDir {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let began = serde_json::json!({"known_since_ms": 1_000, "accounted_ms": 1_000});
    store.put(KIND, HORIZON_ID, &began).unwrap();
    data
}

/// A core that keeps its entries in `data`.
fn core_with(host: &Arc<Scripted>, data: &Path) -> Core {
    let options = CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.to_owned()),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start_on(options, host.clone());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    core
}

/// What the core says of the one session there is.
async fn resumes_isolated(core: &Core) -> bool {
    let (_, readable, sessions, _) = sessions_of(core, None).await;
    assert!(readable);
    assert_eq!(sessions.len(), 1);
    sessions[0].resume_isolated
}

/// Starts a core on this data and asks it.
async fn after_a_start(host: &Arc<Scripted>, data: &Path) -> bool {
    let core = core_with(host, data);
    let isolated = resumes_isolated(&core).await;
    core.stop().await;
    isolated
}

/// Fails if the core is built without its own record (every session resumes
/// isolated then), or if the line goes into no pane but an isolated one
/// although the record says that nothing ran isolated.
#[tokio::test]
async fn a_session_that_did_not_run_isolated_comes_back_as_it_was_left() {
    let (home, data) = (tempfile::tempdir().unwrap(), with_an_old_record());
    let host = Scripted::at(home.path());
    write_dated_session(home.path(), CHANGED_S);
    let core = core_with(&host, data.path());

    assert!(!resumes_isolated(&core).await);
    let pane = open_plain_pane_with(&core, "sleep 600").await;
    let typed = core
        .request(resuming(pane, PROJECT, ID, Some(&line_of(ID))))
        .await;
    assert_eq!(typed, Response::Done);
    core.stop().await;
}

/// Fails if an isolation the core was told of is not in what the rule reads,
/// in the same run or in the next (`Request::SealRecord` without
/// `note_isolation`), or if the core types the line into a pane that is not
/// isolated.
#[tokio::test]
async fn a_session_that_may_have_run_isolated_comes_back_isolated() {
    let (home, data) = (tempfile::tempdir().unwrap(), with_an_old_record());
    let host = Scripted::at(home.path());
    let core = core_with(&host, data.path());
    let pane = open_pane(&core).await;
    // Written while that pane runs isolated: changed after it began.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    write_dated_session(home.path(), now.as_secs() + 60);
    assert!(resumes_isolated(&core).await);

    // Lifted: what was written before that stays what it was.
    isolate(&core, pane, false).await;
    assert!(resumes_isolated(&core).await);
    let refused = core
        .request(resuming(pane, PROJECT, ID, Some(&line_of(ID))))
        .await;
    assert_eq!(code_of(&refused), Some(ErrorCode::Invalid), "{refused:?}");
    core.stop().await;

    assert!(after_a_start(&host, data.path()).await, "in the next run");
}

/// Finding H1 of the review of 27 December 2026, as it happens to a new user:
/// no vault, the first isolation on this machine. The agent has shown
/// something and is idle; the user isolates its pane; nothing more is written
/// into its session file; the pane is closed. Fails if the core takes "not
/// written since" for "did not run isolated".
#[tokio::test]
async fn a_session_that_was_idle_while_it_was_isolated_comes_back_isolated() {
    let (home, data) = (tempfile::tempdir().unwrap(), with_an_old_record());
    let host = Scripted::at(home.path());
    write_dated_session(home.path(), CHANGED_S);
    let core = core_with(&host, data.path());
    assert!(!resumes_isolated(&core).await, "before any isolation");

    let pane = open_pane(&core).await;
    let closed = timeout(PATIENCE, core.request(Request::ClosePane { pane })).await;
    assert_eq!(closed.expect("closes in time"), Response::Done);
    assert!(resumes_isolated(&core).await);
    let open = open_plain_pane_with(&core, "sleep 600").await;
    let refused = core
        .request(resuming(open, PROJECT, ID, Some(&line_of(ID))))
        .await;
    assert_eq!(code_of(&refused), Some(ErrorCode::Invalid), "{refused:?}");
    core.stop().await;

    assert!(after_a_start(&host, data.path()).await, "in the next run");
}

/// A core that is stopped, which is what a signal to end the program comes to
/// (`mimir-ui/src/ending.rs`: SIGTERM, SIGINT and SIGHUP quit the window, and
/// the program then stops the core), ended in order: the next start says
/// nothing of a run without a word. Fails if the end of the core does not end
/// the run in the record (`IsolatedPanes::ends` taken out of
/// `State::isolations_end_with_the_core`, with a handle still about).
#[tokio::test]
async fn a_core_that_is_stopped_with_an_isolated_pane_ended_in_order() {
    let (home, data) = (tempfile::tempdir().unwrap(), with_an_old_record());
    let host = Scripted::at(home.path());
    let core = core_with(&host, data.path());
    open_pane(&core).await;
    let files = || -> Vec<String> {
        std::fs::read_dir(data.path().join(KIND))
            .unwrap()
            .map(|file| file.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("run-"))
            .collect()
    };
    assert_eq!(files().len(), 1, "the run has the record open");
    core.stop().await;
    assert_eq!(files(), [""; 0], "and nothing is left of it");

    let options = CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.path().to_owned()),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start_on(options, host.clone());
    core.stop().await;
    while let Ok(event) = events.try_recv() {
        let is_said = matches!(event, mimir_proto::Event::IsolatedRecordIncomplete { .. });
        assert!(!is_said, "{event:?}");
    }
}

/// The time of now as a session file writes it, to the second.
fn now_as_written() -> (String, u64) {
    let now_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let (day, second) = (now_s / 86_400 + 719_468, now_s % 86_400);
    let (era, of_era) = (day / 146_097, day % 146_097);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let date = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year + era * 400 + u64::from(month <= 2);
    let (hour, minute, second) = (second / 3_600, second / 60 % 60, second % 60);
    let text = format!("{year:04}-{month:02}-{date:02}T{hour:02}:{minute:02}:{second:02}.000Z");
    (text, now_s)
}

/// Finding N11 of the review of 27 December 2026: an agent whose pane ran
/// isolated writes its session file anew, with lines that name a time after
/// the isolation ended. Fails if the rule is not given when the file was made
/// (`Host::file_born_ms` not asked in `past_sessions::births`, or not handed
/// on in `core/past_sessions.rs`). Where the file system does not say it,
/// there is nothing to check.
#[tokio::test]
async fn a_file_from_before_the_isolation_resumes_isolated_whatever_its_lines_say() {
    let (home, data) = (tempfile::tempdir().unwrap(), with_an_old_record());
    let write = |content_of_now: bool| {
        let (written, now_s) = now_as_written();
        let line = serde_json::json!({
            "type": "user",
            "cwd": "/home/u/proj",
            "timestamp": if content_of_now { written.as_str() } else { BEGAN },
            "message": {"role": "user", "content": "go on"},
        });
        let (name, content) = (format!("{ID}.jsonl"), format!("{line}\n"));
        write_session(home.path(), PROJECT, &name, content.as_bytes(), now_s);
    };
    write(false);
    let file = home
        .path()
        .join(".claude/projects")
        .join(PROJECT)
        .join(format!("{ID}.jsonl"));
    if std::fs::metadata(&file).unwrap().created().is_err() {
        return;
    }
    let host = Scripted::at(home.path());
    let core = core_with(&host, data.path());
    let pane = open_pane(&core).await;
    isolate(&core, pane, false).await;
    // Past the margin of the rule, and the second the file's time is cut to.
    tokio::time::sleep(Duration::from_millis(3_500)).await;
    write(true);
    assert!(resumes_isolated(&core).await, "written anew in its place");

    // One that is really new says the same, and is believed.
    std::fs::remove_file(&file).unwrap();
    write(true);
    assert!(!resumes_isolated(&core).await, "a new file");
    core.stop().await;
}

/// The record as somebody left it who damaged, emptied or never had it. Fails
/// if any of these reads as "no pane ran isolated": an entry that does not
/// read passed over, a folder that is gone taken for an empty record, or no
/// place for data taken for nothing to know.
#[tokio::test]
async fn a_record_that_is_damaged_gone_or_new_resumes_everything_isolated() {
    let home = tempfile::tempdir().unwrap();
    let host = Scripted::at(home.path());
    write_dated_session(home.path(), CHANGED_S);
    let whole = with_an_old_record();
    assert!(!after_a_start(&host, whole.path()).await, "intact");

    let odd = with_an_old_record();
    let file = odd.path().join(KIND).join(format!("{ID_OF_ENTRY}.json"));
    std::fs::write(file, b"{\"not\": \"an entry").unwrap();
    assert!(
        after_a_start(&host, odd.path()).await,
        "an entry that does not read"
    );

    let removed = with_an_old_record();
    let store = Store::open(removed.path()).unwrap();
    store
        .put(
            KIND,
            ID_OF_ENTRY,
            &serde_json::json!({"pane": 3, "since_ms": 5}),
        )
        .unwrap();
    store.delete(KIND, ID_OF_ENTRY).unwrap();
    assert!(
        after_a_start(&host, removed.path()).await,
        "an entry somebody removed"
    );

    let emptied = with_an_old_record();
    std::fs::remove_dir_all(emptied.path().join(KIND)).unwrap();
    assert!(
        after_a_start(&host, emptied.path()).await,
        "the folder is gone"
    );

    let new = tempfile::tempdir().unwrap();
    assert!(
        after_a_start(&host, new.path()).await,
        "the record begins now"
    );

    let unusable = whole.path().join("a-file");
    std::fs::write(&unusable, b"").unwrap();
    assert!(after_a_start(&host, &unusable).await, "no usable place");
}

/// The id of an entry of these tests.
const ID_OF_ENTRY: &str = "0123456789abcdef0123456789abcdef";

/// The page gets the record as it is, and since when it is whole. Fails if
/// `State::isolated_pane_records` leaves out an entry of this run, or
/// calls records unusable that read.
#[tokio::test]
async fn the_user_reads_which_panes_ran_isolated_and_since_when_that_is_known() {
    let (home, data) = (tempfile::tempdir().unwrap(), with_an_old_record());
    let host = Scripted::at(home.path());
    let core = core_with(&host, data.path());
    let pane = open_pane(&core).await;

    match core.request(Request::IsolatedPaneRecords {}).await {
        Response::IsolatedPaneRecords {
            records,
            more,
            usable,
            known_since_ms,
            unsealed,
        } => {
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].pane, pane);
            assert_eq!(records[0].held_in.as_deref(), Some("pane-1"));
            assert_eq!(records[0].until_ms, None);
            assert!(usable && !more && !unsealed);
            assert_eq!(known_since_ms, Some(1_000));
        }
        other => panic!("no records: {other:?}"),
    }
    core.stop().await;
}
