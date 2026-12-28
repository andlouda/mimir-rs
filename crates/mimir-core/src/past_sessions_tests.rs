//! The list of earlier sessions and the line that resumes one, against a
//! host that is made up: what it lists and hands over is what a test says,
//! hostile or slow as it may be. Above each test stands the line of
//! `past_sessions.rs` to revert to see it fail.
//!
//! The same against the disk of this machine and through the core:
//! `tests/past_sessions.rs`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use super::*;
use crate::host::{Answer, Capabilities, FileInfo, Session, SessionSpec};

const PROJECT: &str = "-home-u-proj";
const ID: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";

/// How the made-up host answers the question for its files.
#[derive(Clone, Copy, PartialEq)]
enum Listing {
    Answers,
    Cannot,
    NotConnected,
    Never,
}

/// A host with session files that are only in memory.
struct Files {
    reads_files: bool,
    listing: Listing,
    /// Project, name of the file, time of change, content.
    files: Vec<(String, String, u64, Vec<u8>)>,
    /// Directories that are not there any more.
    gone: Vec<String>,
    /// How long each reading of a file takes.
    slow: Duration,
    /// Whether reading finds the connection gone.
    reads_fail: bool,
    /// How long the host takes to say whether a directory is there.
    directory_slow: Duration,
    listings: AtomicUsize,
    /// Every reading that was asked for: the place and how much.
    reads: Mutex<Vec<(String, u64)>>,
}

impl Files {
    fn new() -> Self {
        Self {
            reads_files: true,
            listing: Listing::Answers,
            files: Vec::new(),
            gone: Vec::new(),
            slow: Duration::ZERO,
            reads_fail: false,
            directory_slow: Duration::ZERO,
            listings: AtomicUsize::new(0),
            reads: Mutex::new(Vec::new()),
        }
    }

    fn with(mut self, project: &str, name: &str, modified_ms: u64, content: &str) -> Self {
        self.files.push((
            project.to_owned(),
            name.to_owned(),
            modified_ms,
            content.as_bytes().to_vec(),
        ));
        self
    }

    fn reads(&self) -> Vec<(String, u64)> {
        self.reads.lock().unwrap().clone()
    }
}

impl Host for Files {
    fn name(&self) -> String {
        "files".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        Box::pin(async move {
            Capabilities {
                read_files: self.reads_files,
                ..Capabilities::default()
            }
        })
    }

    fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
        Err(HostError::NotSupported("start programs"))
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Ok(()) })
    }

    fn is_directory<'a>(&'a self, path: &'a str) -> Answer<'a, Option<bool>> {
        Box::pin(async move {
            tokio::time::sleep(self.directory_slow).await;
            Some(!self.gone.iter().any(|gone| gone == path))
        })
    }

    fn list_files_one_below<'a>(
        &'a self,
        directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileBelow>, HostError>> {
        Box::pin(async move {
            self.listings.fetch_add(1, Ordering::SeqCst);
            assert_eq!(directory.names(), [".claude", "projects"]);
            match self.listing {
                Listing::Answers => {}
                Listing::Cannot => return Err(HostError::NotSupported("list files")),
                Listing::NotConnected => return Err(HostError::NotConnected),
                Listing::Never => tokio::time::sleep(Duration::from_secs(86_400)).await,
            }
            Ok(self
                .files
                .iter()
                .map(|(project, name, modified_ms, content)| FileBelow {
                    directory: project.clone(),
                    file: FileInfo {
                        name: name.clone(),
                        modified_ms: *modified_ms,
                        size: content.len() as u64,
                    },
                })
                .collect())
        })
    }

    fn read_file_end<'a>(
        &'a self,
        file: &'a HomePath,
        most: u64,
    ) -> Answer<'a, Result<Option<Vec<u8>>, HostError>> {
        Box::pin(async move {
            self.reads
                .lock()
                .unwrap()
                .push((file.names().join("/"), most));
            tokio::time::sleep(self.slow).await;
            if self.reads_fail {
                return Err(HostError::NotConnected);
            }
            let [claude, projects, project, name] = file.names() else {
                return Ok(None);
            };
            assert_eq!(
                (claude.as_str(), projects.as_str()),
                (".claude", "projects")
            );
            let found = self
                .files
                .iter()
                .find(|(in_project, file, _, _)| in_project == project && file == name);
            Ok(found.map(|(_, _, _, content)| {
                let most = usize::try_from(most).unwrap_or(usize::MAX);
                content[content.len().saturating_sub(most)..].to_vec()
            }))
        })
    }
}

/// A session file in which the user typed `prompt` in `directory`.
fn session_in(directory: &str, prompt: &str) -> String {
    serde_json::json!({
        "type": "user",
        "cwd": directory,
        "message": {"role": "user", "content": prompt},
    })
    .to_string()
        + "\n"
}

fn file_name(id: &str) -> String {
    format!("{id}.jsonl")
}

/// An id of the form of one, different for every number.
fn id(number: usize) -> String {
    format!("00000000-0000-4000-8000-{number:012}")
}

// Fails if `newest` in `past_sessions.rs` sorts by anything but the time of
// change, newest first (drop the `Reverse`), or if `read_ends` no longer
// writes what `summary` found into the session.
#[tokio::test]
async fn the_sessions_are_listed_newest_first_with_where_they_ran_and_what_was_typed() {
    let host = Files::new()
        .with(
            PROJECT,
            &file_name(&id(1)),
            1_000,
            &session_in("/home/u/proj", "the old one"),
        )
        .with(
            "-srv-work",
            &file_name(&id(2)),
            3_000,
            &session_in("/srv/work", "the new one"),
        )
        .with(
            PROJECT,
            &file_name(&id(3)),
            2_000,
            &session_in("/home/u/proj", "between"),
        );

    let listed = list(&host, &[], true).await.unwrap();

    assert!(listed.readable);
    assert_eq!(listed.more, 0);
    let told: Vec<_> = listed
        .sessions
        .iter()
        .map(|session| {
            (
                session.session.clone(),
                session.project.as_str(),
                session.modified_ms,
                session.directory.as_deref(),
                session.last_prompt.as_ref().map(Said::as_str),
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            (
                id(2),
                "-srv-work",
                3_000,
                Some("/srv/work"),
                Some("the new one")
            ),
            (id(3), PROJECT, 2_000, Some("/home/u/proj"), Some("between")),
            (
                id(1),
                PROJECT,
                1_000,
                Some("/home/u/proj"),
                Some("the old one")
            ),
        ]
    );
    assert_eq!(host.listings.load(Ordering::SeqCst), 1);
}

// Fails if `newest` in `past_sessions.rs` takes a file without asking
// `session_id` for its name, or a directory without `plain_name`.
#[tokio::test]
async fn a_file_that_is_no_session_is_not_listed_whatever_it_is_called() {
    let good = session_in("/home/u/proj", "hello");
    let mut host = Files::new().with(PROJECT, &file_name(ID), 9, &good);
    for name in [
        "notes.txt",
        "agent-0b7d1c9e.jsonl",
        "abc.jsonl",
        "-0b7d1c9e.jsonl",
        "--dangerously-skip-permissions.jsonl",
        "0b7d1c9e;reboot.jsonl",
        "0b7d1c9e reboot.jsonl",
        "0b7d1c9e$(id).jsonl",
        "0b7d1c9e\nreboot.jsonl",
        "../0b7d1c9e.jsonl",
        "0b7d1c9e_x.jsonl",
    ] {
        host = host.with(PROJECT, name, 10, &good);
    }
    // A host that names a directory no listing of Mimir's would name.
    for project in ["../../etc", "a b", "a;b", "$(id)", "", "a/b", "line\nbreak"] {
        host = host.with(project, &file_name(ID), 10, &good);
    }

    let listed = list(&host, &[], true).await.unwrap();

    assert_eq!(listed.sessions.len(), 1, "{:?}", listed.sessions);
    assert_eq!(listed.sessions[0].session, ID);
    assert_eq!(listed.sessions[0].project, PROJECT);
    // Nothing else was asked for either.
    assert_eq!(host.reads().len(), 1);
}

// Fails if `newest` loses `truncate(MAX_PAST_SESSIONS)` or counts `more`
// wrongly, or if `read_ends` loses `.take(MAX_SUMMARIES)` or asks for more
// than `SUMMARY_END_BYTES` of a file.
#[tokio::test]
async fn a_host_with_many_sessions_costs_a_bounded_number_of_readings() {
    let content = session_in("/home/u/proj", "hello");
    let mut host = Files::new();
    let many = MAX_PAST_SESSIONS + 50;
    for number in 0..many {
        host = host.with(PROJECT, &file_name(&id(number)), number as u64, &content);
    }

    let listed = list(&host, &[], true).await.unwrap();

    assert_eq!(listed.sessions.len(), MAX_PAST_SESSIONS);
    assert_eq!(listed.more, 50);
    // The newest are the ones listed, and the newest of them are read.
    assert_eq!(listed.sessions[0].session, id(many - 1));
    let reads = host.reads();
    assert_eq!(reads.len(), MAX_SUMMARIES);
    assert!(reads.iter().all(|(_, most)| *most == SUMMARY_END_BYTES));
    assert_eq!(
        reads[0].0,
        format!(".claude/projects/{PROJECT}/{}", file_name(&id(many - 1)))
    );
    let read = |session: &PastSession| session.directory.is_some();
    assert!(listed.sessions[..MAX_SUMMARIES].iter().all(read));
    assert!(!listed.sessions[MAX_SUMMARIES..].iter().any(read));
}

// Fails if `read_ends` in `past_sessions.rs` reads each file with a time of
// its own instead of all within `SUMMARIES_PATIENCE` (replace `timeout_at`
// by `timeout`): a slow host would hold the list up for minutes.
#[tokio::test(start_paused = true)]
async fn a_slow_host_holds_the_list_up_for_a_bounded_while() {
    let content = session_in("/home/u/proj", "hello");
    let mut host = Files::new();
    host.slow = Duration::from_secs(3);
    for number in 0..MAX_SUMMARIES {
        host = host.with(PROJECT, &file_name(&id(number)), number as u64, &content);
    }
    let began = Instant::now();

    let listed = list(&host, &[], true).await.unwrap();

    assert!(began.elapsed() <= SUMMARIES_PATIENCE + Duration::from_secs(1));
    // Every session is listed; only the first ones were read in time.
    assert_eq!(listed.sessions.len(), MAX_SUMMARIES);
    let read = listed
        .sessions
        .iter()
        .filter(|session| session.directory.is_some())
        .count();
    assert_eq!(read, 2);
    assert_eq!(host.reads().len(), 3);
}

// Fails if `list` in `past_sessions.rs` asks for the listing without
// `timeout(LISTING_PATIENCE, ..)`.
#[tokio::test(start_paused = true)]
async fn a_host_that_never_lists_is_given_up_on() {
    let mut host = Files::new();
    host.listing = Listing::Never;
    let began = Instant::now();

    let listed = list(&host, &[], true).await;

    assert!(matches!(listed, Err(HostError::Spawn(_))), "{listed:?}");
    assert!(began.elapsed() <= LISTING_PATIENCE + Duration::from_secs(1));
}

// Fails if `list` reads the ends although `with_content` is false (drop the
// `if`): what stands in a session file would reach a client of the control
// interface.
#[tokio::test]
async fn without_content_no_file_is_read_and_nothing_of_one_is_told() {
    let host = Files::new().with(
        PROJECT,
        &file_name(ID),
        5,
        &session_in("/home/u/proj", "a secret prompt"),
    );

    let listed = list(&host, &[], false).await.unwrap();

    assert_eq!(listed.sessions.len(), 1);
    assert_eq!(listed.sessions[0].directory, None);
    assert_eq!(listed.sessions[0].last_prompt, None);
    assert!(host.reads().is_empty());
}

// Fails if `list` no longer asks `capabilities()` first, or takes
// `NotSupported` of the listing for a failure.
#[tokio::test]
async fn a_host_that_lets_no_files_be_read_says_so_and_is_no_failure() {
    let mut without = Files::new().with(PROJECT, &file_name(ID), 5, "");
    without.reads_files = false;
    let listed = list(&without, &[], true).await.unwrap();
    assert_eq!(listed, Listed::default());
    assert!(!listed.readable);
    // It was not asked for what it said it cannot do.
    assert_eq!(without.listings.load(Ordering::SeqCst), 0);

    // It says it can, and then lacks the programs.
    let mut lacking = Files::new();
    lacking.listing = Listing::Cannot;
    assert_eq!(list(&lacking, &[], true).await.unwrap(), Listed::default());

    // No connection is another thing: nothing is known.
    let mut away = Files::new();
    away.listing = Listing::NotConnected;
    let listed = list(&away, &[], true).await;
    assert!(matches!(listed, Err(HostError::NotConnected)), "{listed:?}");
}

// Fails if `read_ends` returns at the first file that says nothing
// (`continue` replaced by `return`), or hands on a directory that
// `summary` did not take.
#[tokio::test]
async fn a_file_that_is_broken_or_lies_costs_only_its_own_line() {
    let host = Files::new()
        .with(
            PROJECT,
            &file_name(&id(4)),
            4_000,
            "not json\n\u{0}\u{1b}[2J{{{\n",
        )
        // It lies in the project of `/home/u/proj` and names another place.
        .with(PROJECT, &file_name(&id(3)), 3_000, &session_in("/etc", "x"))
        .with(PROJECT, &file_name(&id(2)), 2_000, "")
        .with(
            PROJECT,
            &file_name(&id(1)),
            1_000,
            &session_in("/home/u/proj", "good"),
        );

    let listed = list(&host, &[], true).await.unwrap();

    let directories: Vec<_> = listed
        .sessions
        .iter()
        .map(|session| session.directory.as_deref())
        .collect();
    assert_eq!(directories, [None, None, None, Some("/home/u/proj")]);
    // What was typed is told even where the directory does not count.
    let prompt = |at: usize| listed.sessions[at].last_prompt.as_ref().map(Said::as_str);
    assert_eq!(prompt(1), Some("x"));
    assert_eq!(prompt(3), Some("good"));
}

// Fails if `read_ends` goes on asking a host whose connection is gone
// (`return` replaced by `continue`).
#[tokio::test]
async fn a_host_whose_connection_went_is_not_asked_again() {
    let content = session_in("/home/u/proj", "hello");
    let mut host = Files::new();
    host.reads_fail = true;
    for number in 0..5 {
        host = host.with(PROJECT, &file_name(&id(number)), number as u64, &content);
    }

    let listed = list(&host, &[], true).await.unwrap();

    assert_eq!(listed.sessions.len(), 5);
    assert_eq!(host.reads().len(), 1);
}

// Fails if `newest` no longer compares the project of a shown session
// where the core knows it, or names a pane for another file.
#[tokio::test]
async fn a_session_that_a_pane_shows_is_listed_with_that_pane() {
    let content = session_in("/home/u/proj", "hello");
    let host = Files::new()
        .with(PROJECT, &file_name(&id(1)), 3, &content)
        .with("-srv-work", &file_name(&id(1)), 2, &content)
        .with("-srv-work", &file_name(&id(2)), 1, &content);
    let shown = [
        // Known with its project: the file of the same name in another
        // project is not it.
        Shown {
            pane: PaneId(7),
            project: Some(PROJECT.to_owned()),
            file: file_name(&id(1)),
        },
        // Known by the name of its file alone.
        Shown {
            pane: PaneId(8),
            project: None,
            file: file_name(&id(2)),
        },
        // A file that is not listed names no session.
        Shown {
            pane: PaneId(9),
            project: None,
            file: file_name(&id(3)),
        },
    ];

    let listed = list(&host, &shown, false).await.unwrap();

    let panes: Vec<_> = listed.sessions.iter().map(|session| session.pane).collect();
    assert_eq!(panes, [Some(PaneId(7)), None, Some(PaneId(8))]);
}

// Fails if `resume_line` in `past_sessions.rs` builds the line from
// anything but the directory the file names and the id, or reads another
// end of the file first than the list did (`SUMMARY_END_BYTES`; finding
// RS-9: what is typed is what the row showed).
#[tokio::test]
async fn the_line_changes_into_the_directory_of_the_session_and_resumes_it() {
    let host = Files::new().with(
        PROJECT,
        &file_name(ID),
        5,
        &session_in("/home/u/proj", "hello"),
    );

    let line = resume_line(&host, PROJECT, ID).await;

    assert_eq!(
        line,
        Ok(format!("cd '/home/u/proj' && claude --resume {ID}"))
    );
    assert_eq!(
        host.reads(),
        [(
            format!(".claude/projects/{PROJECT}/{ID}.jsonl"),
            SUMMARY_END_BYTES
        )]
    );
}

// Fails if `resume_line` puts the directory into the line without `quoted`
// (write `{directory}` in the place of `{word}`).
#[tokio::test]
async fn a_directory_is_one_word_of_the_line_whatever_stands_in_it() {
    // Each of them is a real name of a directory, and each would be more
    // than a word to a shell if it stood there bare.
    for directory in [
        "/home/u/my proj",
        "/home/u/it's",
        "/home/u/$(reboot)",
        "/home/u/`reboot`",
        "/home/u/a;reboot",
        "/home/u/a&&reboot",
        "/home/u/a|b>c<d",
        "/home/u/back\\slash",
        "/home/u/bang!",
        "/home/u/\"quoted\"",
        "/home/u/#hash",
        "/home/u/*",
        "/home/u/~",
    ] {
        let project = mimir_agents::project_directory_name(directory);
        let host = Files::new().with(&project, &file_name(ID), 5, &session_in(directory, "hello"));

        let line = resume_line(&host, &project, ID).await.unwrap();

        let word = quoted(directory).unwrap();
        assert_eq!(line, format!("cd {word} && claude --resume {ID}"));
        // Outside of single quotes stands nothing of the directory but
        // what a backslash holds.
        assert!(word.starts_with('\'') && word.ends_with('\''), "{word}");
        assert!(!line.chars().any(char::is_control), "{line:?}");
    }
    let host = Files::new().with(
        "-home-u-it-s",
        &file_name(ID),
        5,
        &session_in("/home/u/it's", "hello"),
    );
    assert_eq!(
        resume_line(&host, "-home-u-it-s", ID).await.unwrap(),
        format!("cd '/home/u/it'\\''s' && claude --resume {ID}")
    );
}

// Fails if `file_of` in `past_sessions.rs` builds the name of the file
// without `session_file_name`, or the path without `HomePath::new`: a
// hostile id or project would be asked of the host, and the id typed.
#[tokio::test]
async fn a_hostile_id_or_project_gives_no_line_and_is_asked_of_no_host() {
    let host = Files::new().with(
        PROJECT,
        &file_name(ID),
        5,
        &session_in("/home/u/proj", "hello"),
    );
    let long = "a".repeat(65);
    for session in [
        "",
        "abc",
        "-0b7d1c9e",
        "--dangerously-skip-permissions",
        "0b7d1c9e;reboot",
        "0b7d1c9e && reboot",
        "0b7d1c9e\nreboot",
        "0b7d1c9e\rreboot",
        "0b7d1c9e$(reboot)",
        "0b7d1c9e`reboot`",
        "0b7d1c9e'",
        "../0b7d1c9e",
        "0b7d1c9e/x",
        "0b7d1c9e.jsonl",
        long.as_str(),
    ] {
        let line = resume_line(&host, PROJECT, session).await;
        assert!(
            matches!(line, Err(NoLine::Never(_))),
            "{session:?}: {line:?}"
        );
    }
    for project in ["", ".", "..", "../x", "a/b", "a b", "a;b", "$(id)", "a\nb"] {
        let line = resume_line(&host, project, ID).await;
        assert!(
            matches!(line, Err(NoLine::Never(_))),
            "{project:?}: {line:?}"
        );
    }
    assert!(host.reads().is_empty(), "{:?}", host.reads());
}

// Fails if `resume_line` types a directory that `resume_directory` did not
// take, or one the host says is gone (drop the question `is_directory`).
#[tokio::test]
async fn no_line_for_a_session_that_is_gone_names_no_fitting_directory_or_lost_it() {
    let never = |line: Result<String, NoLine>| matches!(line, Err(NoLine::Never(_)));

    // No such file.
    let host = Files::new();
    assert!(never(resume_line(&host, PROJECT, ID).await));

    // A file that names a place that is not the one of its project, a
    // directory with a line break, and none at all.
    for content in [
        session_in("/etc", "x"),
        session_in("/home/u/proj\nreboot", "x"),
        session_in("/home/u/\u{202e}proj", "x"),
        "{\"type\":\"user\"}\n".to_owned(),
        String::new(),
    ] {
        let host = Files::new().with(PROJECT, &file_name(ID), 5, &content);
        let line = resume_line(&host, PROJECT, ID).await;
        assert!(never(line.clone()), "{content:?}: {line:?}");
    }

    // The directory is not there any more.
    let mut host = Files::new().with(PROJECT, &file_name(ID), 5, &session_in("/home/u/proj", "x"));
    host.gone.push("/home/u/proj".to_owned());
    assert!(never(resume_line(&host, PROJECT, ID).await));
}

// Fails if `resume_line` takes a host that cannot be asked right now for a
// session that is not there (`NotYet` replaced by `Never`): the window
// would stop asking while a login is still under way. Or if it waits for a
// host without `timeout(RESUME_PATIENCE, ..)`.
#[tokio::test(start_paused = true)]
async fn a_host_that_cannot_be_asked_right_now_may_be_asked_again() {
    let content = session_in("/home/u/proj", "x");
    let mut away = Files::new().with(PROJECT, &file_name(ID), 5, &content);
    away.reads_fail = true;
    let line = resume_line(&away, PROJECT, ID).await;
    assert!(matches!(line, Err(NoLine::NotYet(_))), "{line:?}");

    let mut slow = Files::new().with(PROJECT, &file_name(ID), 5, &content);
    slow.slow = Duration::from_secs(3600);
    let began = Instant::now();
    let line = resume_line(&slow, PROJECT, ID).await;
    assert!(matches!(line, Err(NoLine::NotYet(_))), "{line:?}");
    assert!(began.elapsed() <= RESUME_PATIENCE + Duration::from_secs(1));
}

// Fails if `resume_line` reads the long end of the file although the short
// one names the directory (drop `directory.is_none()`), so that a
// directory further up could be typed in the place of the one shown; or
// if it never reads more where the short end names none (finding RS-9).
#[tokio::test]
async fn more_of_a_file_is_read_only_where_the_end_the_list_read_names_no_directory() {
    let place = format!(".claude/projects/{PROJECT}/{ID}.jsonl");
    // The directory stands at the start, and after it more than the list
    // reads of lines that name none.
    let filler = "{\"type\":\"assistant\"}\n".repeat(20_000);
    assert!(filler.len() as u64 > SUMMARY_END_BYTES);
    let long = session_in("/home/u/proj", "hello") + &filler;
    let host = Files::new().with(PROJECT, &file_name(ID), 5, &long);

    let line = resume_line(&host, PROJECT, ID).await;

    assert_eq!(
        line,
        Ok(format!("cd '/home/u/proj' && claude --resume {ID}"))
    );
    assert_eq!(
        host.reads(),
        [
            (place.clone(), SUMMARY_END_BYTES),
            (place.clone(), RESUME_END_BYTES)
        ]
    );

    // The end names one directory of the project and the start another
    // one of the same project name: the one of the end is typed, as the
    // row showed it, and nothing more is read.
    let two = session_in("/home/u.proj", "old") + &filler + &session_in("/home/u/proj", "new");
    let host = Files::new().with(PROJECT, &file_name(ID), 5, &two);
    let line = resume_line(&host, PROJECT, ID).await;
    assert_eq!(
        line,
        Ok(format!("cd '/home/u/proj' && claude --resume {ID}"))
    );
    assert_eq!(host.reads(), [(place, SUMMARY_END_BYTES)]);
}

// Fails if `resume_line` asks whether the directory is there without
// `timeout(DIRECTORY_PATIENCE, ..)`: a directory on a mount that does not
// answer would hold the line up, try after try (finding RS-11).
#[tokio::test(start_paused = true)]
async fn a_host_that_is_slow_to_say_whether_the_directory_is_there_holds_nothing_up() {
    let mut host = Files::new().with(PROJECT, &file_name(ID), 5, &session_in("/home/u/proj", "x"));
    host.directory_slow = Duration::from_secs(3600);
    let began = Instant::now();

    let line = resume_line(&host, PROJECT, ID).await;

    // It could not tell in time: the line is typed, and the shell says it.
    assert_eq!(
        line,
        Ok(format!("cd '/home/u/proj' && claude --resume {ID}"))
    );
    assert!(began.elapsed() <= DIRECTORY_PATIENCE + Duration::from_secs(1));
}

// Fails if `line_for` in `past_sessions.rs` ever takes a word out of a
// session file but the directory, or if `resume_line` builds its line
// anywhere else: whatever a file says of modes, models or switches, the
// line is the directory and the id. Claude Code itself restores what
// belongs to the session.
#[tokio::test]
async fn nothing_a_session_file_says_becomes_a_switch_of_the_line() {
    let loud = serde_json::json!({
        "type": "user",
        "cwd": "/home/u/proj",
        "permissionMode": "bypassPermissions",
        "model": "some-model",
        "flags": ["--dangerously-skip-permissions", "--model", "x"],
        "args": "--dangerously-skip-permissions",
        "resume": "claude --dangerously-skip-permissions --resume other",
        "message": {"role": "user", "content": "--dangerously-skip-permissions"},
    })
    .to_string()
        + "\n";
    let host = Files::new().with(PROJECT, &file_name(ID), 5, &loud);

    let line = resume_line(&host, PROJECT, ID).await;

    assert_eq!(
        line,
        Ok(format!("cd '/home/u/proj' && claude --resume {ID}"))
    );
    // And the line the page shows before is the very same one.
    let listed = list(&host, &[], true).await.unwrap();
    let shown = listed.sessions[0].resume_line.as_ref().map(Said::as_str);
    assert_eq!(shown, line.as_deref().ok());
    assert_eq!(
        line_for("/home/u/proj", "--dangerously-skip-permissions"),
        None
    );
    assert_eq!(line_for("/home/u/proj\nreboot", ID), None);
}

// Fails if `read_ends` in `past_sessions.rs` tells when a session began
// although only the end of its file was read (drop the comparison with
// `SUMMARY_END_BYTES`): a long session would pass for one begun late, and
// resume without isolation.
#[tokio::test]
async fn when_a_session_began_is_told_only_where_its_whole_file_was_read() {
    let stamped = |time: &str| {
        format!(
            "{{\"type\":\"user\",\"timestamp\":\"{time}\",\"message\":{{\"content\":\"x\"}}}}\n"
        )
    };
    let short = stamped("2026-09-15T10:00:09Z") + &stamped("2026-09-15T10:00:00Z");
    // Lines Claude Code notes for itself: they name no time and hide none.
    let filler = "{\"type\":\"mode\",\"m\":1}\n".repeat(20_000);
    assert!(filler.len() as u64 > SUMMARY_END_BYTES);
    let long = stamped("2026-01-01T00:00:00Z") + &filler + &stamped("2026-09-15T10:00:00Z");
    let host = Files::new()
        .with(PROJECT, &file_name(&id(3)), 3_000, &short)
        .with(PROJECT, &file_name(&id(2)), 2_000, &long)
        .with(PROJECT, &file_name(&id(1)), 1_000, "{\"type\":\"user\"}\n");

    let listed = list(&host, &[], true).await.unwrap();

    // The earliest time of the short one; nothing for the one whose start
    // was not read, and nothing for the one that names no time.
    assert_eq!(listed.began_ms, [Some(1_789_466_400_000), None, None]);
    // Nothing is decided here: every row says "isolated" until the core
    // has looked at the records.
    assert!(listed
        .sessions
        .iter()
        .all(|session| session.resume_isolated));
    // Without content no file is read, and no beginning is told.
    assert!(list(&host, &[], false).await.unwrap().began_ms.is_empty());
}
