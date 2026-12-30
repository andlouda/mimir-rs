//! Whether an end was clean is said by a mark the run writes at its start and
//! takes away as its last act (`docs/SPEC.md`, "Ein Ende, das nicht sauber
//! war"). The runs here are real processes: this test program, started anew.

use std::fs::{create_dir_all, read_dir, read_to_string, set_permissions, write, Permissions};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use mimir_testkit::sources::{production_sources, program_crates, AtLeast};
use mimir_ui::run_mark::{Before, LastEnd, RunMark, DIRECTORY, NOTE_OF_BEFORE};
use mimir_ui::started_with::{rows, Standing, StartedWith};

/// Names the state directory to the process that plays a run.
const STATE: &str = "MIMIR_TEST_RUN_MARK_STATE";

/// Not a test of its own: the run the tests below start, end and kill. It
/// writes its mark, says so, and ends cleanly once its input is closed.
#[test]
fn a_run_for_the_other_tests() {
    let Some(state) = std::env::var_os(STATE) else {
        return;
    };
    let mark = RunMark::write(&Path::new(&state).join(DIRECTORY)).unwrap();
    println!("\nmarked");
    let _ = std::io::stdin().read_line(&mut String::new());
    mark.ended_cleanly();
}

fn run(state: &Path) -> Child {
    let mut run = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_run_for_the_other_tests", "--nocapture"])
        .env(STATE, state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(run.stdout.take().unwrap());
    let mut line = String::new();
    while line.trim() != "marked" {
        line.clear();
        assert!(said.read_line(&mut line).unwrap() > 0, "it wrote its mark");
    }
    // Its output stays open, or its last lines would end it.
    std::mem::forget(said);
    run
}

/// What a run that opens its window says about the runs before it.
fn last_end(state: &Path) -> LastEnd {
    let before = Before::read(state);
    let end = before.end;
    before.said();
    end
}

fn marks(state: &Path) -> usize {
    read_dir(state.join(DIRECTORY)).map_or(0, |found| found.count())
}

/// Fails if a clean end leaves its mark, or if the mark is taken away before
/// the end.
#[test]
fn a_clean_end_says_nothing() {
    let place = tempfile::tempdir().unwrap();
    assert_eq!(last_end(place.path()), LastEnd::Clean, "the very first");
    let mut run = run(place.path());
    assert_eq!(marks(place.path()), 1);
    drop(run.stdin.take());
    assert!(run.wait().unwrap().success());
    assert_eq!(marks(place.path()), 0);
    assert_eq!(last_end(place.path()), LastEnd::Clean);
}

/// The hole there was: a kill left nothing behind, and nothing read as a
/// clean end.
///
/// Fails if a mark whose run is gone is not said, or is said in every run
/// from then on.
#[test]
fn a_killed_run_is_said_by_the_next_and_by_no_later_one() {
    let place = tempfile::tempdir().unwrap();
    let mut run = run(place.path());
    run.kill().unwrap(); // SIGKILL
                         // Not asked for yet, it is a zombie: it runs no more all the same.
    while !read_to_string(format!("/proc/{}/stat", run.id())).is_ok_and(|line| line.contains(") Z"))
    {
        std::thread::yield_now();
    }
    assert_eq!(last_end(place.path()), LastEnd::NotClean);
    run.wait().unwrap();
    assert_eq!(marks(place.path()), 0);
    assert_eq!(last_end(place.path()), LastEnd::Clean);
}

/// The window says whether the run that did not end cleanly left a report of
/// an error of its own, and names the file. Fails if a report of another run
/// counts for it, or if nothing is said where there is none.
#[test]
fn an_unclean_end_is_said_with_its_report() {
    use mimir_core::crash_report::{file_of, DIRECTORY as REPORTS};
    let place = tempfile::tempdir().unwrap();
    let mut run = run(place.path());
    run.kill().unwrap();
    run.wait().unwrap();
    let reports = place.path().join(REPORTS);
    create_dir_all(&reports).unwrap();
    write(file_of(&reports, "another-run"), "a report").unwrap();
    let none = Before::read(place.path()).notice().unwrap();
    assert!(none.contains("no crash report"), "{none}");
    assert!(none.contains("did not end cleanly"), "{none}");

    let mark = read_dir(place.path().join(DIRECTORY)).unwrap().next();
    let mark = mark.unwrap().unwrap().path();
    let its_own = file_of(&reports, mark.file_stem().unwrap().to_str().unwrap());
    write(&its_own, "a report").unwrap();
    let said = Before::read(place.path()).notice().unwrap();
    assert!(said.contains(its_own.to_str().unwrap()), "{said}");
    assert!(!said.contains("no crash report"), "{said}");

    // The page names how many there are, and one of them.
    let row = mimir_ui::run_mark::reports_row(&reports);
    assert!(row.starts_with("2, ") && row.contains(REPORTS), "{row}");
    let nothing = mimir_ui::run_mark::reports_row(&place.path().join("nowhere"));
    assert!(nothing.starts_with("none"), "{nothing}");
    Before::read(place.path()).said();
    assert_eq!(Before::read(place.path()).notice(), None);
    assert!(its_own.exists(), "saying it takes no report away");
}

/// Seen in the built program: a start that failed had read the marks and
/// taken them away, and nobody heard of the unclean end.
///
/// Fails if reading takes a mark away.
#[test]
fn a_start_that_fails_leaves_it_to_the_next_to_say() {
    let place = tempfile::tempdir().unwrap();
    let mut run = run(place.path());
    run.kill().unwrap();
    run.wait().unwrap();
    write(place.path().join(NOTE_OF_BEFORE), "missed\n").unwrap();
    for _ in 0..2 {
        // Dropped: this start never opened its window.
        assert_eq!(Before::read(place.path()).end, LastEnd::NotClean);
        assert_eq!(marks(place.path()), 1);
        assert!(place.path().join(NOTE_OF_BEFORE).exists());
    }
    assert_eq!(last_end(place.path()), LastEnd::NotClean);
    assert_eq!(last_end(place.path()), LastEnd::Clean);
}

/// Fails if a run that lives, beside this one or still ending, counts as an
/// unclean end, or if its mark is taken from it.
#[test]
fn a_run_that_lives_is_not_unclean_and_keeps_its_mark() {
    let place = tempfile::tempdir().unwrap();
    let (mut lives, mut killed) = (run(place.path()), run(place.path()));
    assert_eq!(last_end(place.path()), LastEnd::Clean);
    killed.kill().unwrap();
    killed.wait().unwrap();
    assert_eq!(last_end(place.path()), LastEnd::NotClean);
    assert_eq!(marks(place.path()), 1, "the one of the run that lives");
    lives.kill().unwrap();
    lives.wait().unwrap();
    assert_eq!(last_end(place.path()), LastEnd::NotClean);
}

/// Fails if the number of a process is enough: it is given again, and after a
/// start of the machine the same number can even have begun at the same tick.
#[test]
fn a_number_that_was_given_again_is_another_run() {
    for field in ["began", "boot"] {
        let place = tempfile::tempdir().unwrap();
        let directory = place.path().join(DIRECTORY);
        let mark = RunMark::write(&directory).unwrap();
        let file = read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut said: serde_json::Value =
            serde_json::from_str(&read_to_string(&file).unwrap()).unwrap();
        assert_eq!(last_end(place.path()), LastEnd::Clean, "it is this process");
        said[field] = match field {
            "began" => 1.into(),
            _ => "another start".into(),
        };
        write(&file, said.to_string()).unwrap();
        assert_eq!(last_end(place.path()), LastEnd::NotClean, "{field}");
        mark.ended_cleanly();
    }
}

/// Fails if a mark that does not read passes for a clean end, or if the
/// directory of the marks does.
#[test]
fn what_does_not_read_is_no_clean_end() {
    let place = tempfile::tempdir().unwrap();
    let directory = place.path().join(DIRECTORY);
    create_dir_all(&directory).unwrap();
    let file = directory.join("aa11aa11aa11aa11aa11aa11aa11aa11.json");
    for text in ["", "{}", "{ no mark"] {
        write(&file, text).unwrap();
        assert_eq!(last_end(place.path()), LastEnd::NotClean, "{text:?}");
        assert!(!file.exists(), "said once");
    }
    write(&file, "{}").unwrap();
    set_permissions(&file, Permissions::from_mode(0o000)).unwrap();
    assert_eq!(last_end(place.path()), LastEnd::NotClean, "not to be read");

    set_permissions(&directory, Permissions::from_mode(0o000)).unwrap();
    let untold = last_end(place.path());
    set_permissions(&directory, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(untold, LastEnd::Untold);

    // What a run before 26 December 2026 left.
    write(place.path().join(NOTE_OF_BEFORE), "missed\n").unwrap();
    assert_eq!(last_end(place.path()), LastEnd::NotClean);
    assert_eq!(last_end(place.path()), LastEnd::Clean);
}

/// Fails if a mark that cannot be written is not an error, which the start
/// says in the window, or if it holds more than it may.
#[test]
fn a_mark_that_cannot_be_written_is_said_and_one_that_is_holds_no_more_than_it_may() {
    let place = tempfile::tempdir().unwrap();
    set_permissions(place.path(), Permissions::from_mode(0o500)).unwrap();
    let refused = RunMark::write(&place.path().join(DIRECTORY));
    set_permissions(place.path(), Permissions::from_mode(0o700)).unwrap();
    assert!(refused.is_err());

    let directory = place.path().join(DIRECTORY);
    let mark = RunMark::write(&directory).unwrap();
    let file = read_dir(&directory)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mode = file.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let said: serde_json::Value = serde_json::from_str(&read_to_string(&file).unwrap()).unwrap();
    let names: Vec<&String> = said.as_object().unwrap().keys().collect();
    assert_eq!(names.len(), 4, "{names:?}");
    for name in ["run", "process", "began", "boot"] {
        assert!(said.get(name).is_some(), "{name}");
    }
    mark.ended_cleanly();
}

/// Fails if the page keeps quiet about an unclean end or a missing mark, or
/// if the text names no cause.
#[test]
fn the_settings_page_says_it_for_the_whole_run() {
    let shown = |last_end, no_mark: Option<&str>| {
        rows(&StartedWith {
            last_end,
            no_mark: no_mark.map(str::to_owned),
            ..StartedWith::default()
        })
    };
    let warns = |rows: &[mimir_ui::started_with::Row], part: &str| {
        rows.iter()
            .any(|row| row.value.contains(part) && row.standing == Standing::Warning)
    };
    assert!(warns(&shown(Some(LastEnd::NotClean), None), "not clean"));
    assert!(warns(&shown(Some(LastEnd::Untold), None), "not known"));
    assert!(warns(&shown(None, Some("disk full")), "disk full"));
    assert!(!warns(&shown(Some(LastEnd::Clean), None), "clean"));
    for (locale, causes) in [
        ("en", ["crash", "from outside", "power cut", "not finished"]),
        (
            "de",
            ["Absturz", "von außen", "Stromausfall", "nicht fertig"],
        ),
    ] {
        let said = mimir_ui::text("notice.end_not_clean", locale);
        for cause in causes {
            assert!(said.contains(cause), "{locale}: {cause}: {said}");
        }
    }
    assert!(LastEnd::NotClean.notice().is_some() && LastEnd::Untold.notice().is_some());
    assert!(LastEnd::Clean.notice().is_none());
}

/// Rights, isolation, levels, sets and the record never look at the mark.
///
/// Fails if any part of the program but the start, the page and the list of
/// places names it.
#[test]
fn nothing_the_user_relies_on_reads_the_mark() {
    let crates = program_crates();
    let crates: Vec<&str> = crates.iter().map(String::as_str).collect();
    let mut naming: Vec<String> = production_sources(
        &crates,
        AtLeast {
            files: 50,
            bytes: 100_000,
        },
    )
    .into_iter()
    .filter(|source| source.code.contains("run_mark") || source.code.contains("RunMark::"))
    .map(|source| source.name)
    .collect();
    naming.sort();
    assert_eq!(
        naming,
        [
            "mimir-ui/src/lib.rs",
            "mimir-ui/src/main.rs",
            "mimir-ui/src/places.rs",
            "mimir-ui/src/run_mark.rs",
            "mimir-ui/src/settings_page.rs",
            "mimir-ui/src/started_with.rs",
        ]
    );
}

/// The mark is there before a client can connect and before the core, which
/// starts the programs of the panes, and goes after everything else has
/// ended.
///
/// Fails if the start or the end of the program puts them in another order.
#[test]
fn the_mark_is_the_first_thing_written_and_the_last_thing_taken_away() {
    let sources = production_sources(
        &["mimir-ui"],
        AtLeast {
            files: 20,
            bytes: 50_000,
        },
    );
    let main = sources
        .iter()
        .find(|source| source.is("mimir-ui/src/main.rs"))
        .expect("the program");
    let at = |what: &str| {
        let found = main.code.find(what);
        found.unwrap_or_else(|| panic!("{what} is not in main.rs"))
    };
    let written = at("RunMark::write(");
    assert!(written < at("Access::start_with_core("));
    assert!(written < at("application().run("));
    assert!(written < at("tokio::runtime::Builder::new_multi_thread()"));
    let gone = main.code.rfind(".ended_cleanly()").unwrap();
    assert!(gone > at("runtime.shutdown_timeout("));
    // The marks of runs before go once the window is open.
    assert!(at("before.said()") > at("let window = match opened"));
}
