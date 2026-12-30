//! An end in which a write was cut off or failed is not a clean one
//! (`docs/SPEC.md`, "Ein Ende, das nicht sauber war"). What is counted holds
//! for a whole process, so each case is a run of its own: this test program,
//! started anew.

use std::fs::{create_dir, set_permissions, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use mimir_core::audit::{AuditEntry, AuditLog, AuditOutcome, AuditSink, USER};
use mimir_core::store::{Store, StoreError};
use mimir_core::{whole_file, writing};
use mimir_testkit::sources::{production_sources, program_crates, AtLeast};
use mimir_ui::ending;

const CASE: &str = "MIMIR_TEST_END_CASE";
const PLACE: &str = "MIMIR_TEST_END_PLACE";

fn entry() -> AuditEntry {
    AuditEntry {
        time: 1,
        role: USER,
        client: mimir_core::access::WINDOW.to_owned(),
        tool: "developer_mode_off",
        level: None,
        pane: None,
        profile: None,
        key: None,
        ssh_key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome: AuditOutcome::Done,
        local_port: None,
        remote_port: None,
    }
}

/// A directory nothing can be written into.
fn shut(place: &Path) -> std::path::PathBuf {
    let shut = place.join("shut");
    create_dir(&shut).unwrap();
    set_permissions(&shut, Permissions::from_mode(0o500)).unwrap();
    shut
}

/// The end as `main` does it, with a short time for the threads.
fn end(runtime: tokio::runtime::Runtime, wait: Duration) -> bool {
    writing::end_begins();
    let until = Instant::now() + wait;
    runtime.shutdown_timeout(wait);
    ending::nothing_lost(until)
}

/// Not a test of its own: the run the tests below start. It says `lost` or
/// `nothing lost`, and how long its end took.
#[test]
fn a_run_for_the_other_tests() {
    let (Ok(case), Some(place)) = (std::env::var(CASE), std::env::var_os(PLACE)) else {
        return;
    };
    let place = Path::new(&place);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (short, long) = (Duration::from_millis(300), Duration::from_secs(20));
    let mut wait = long;
    match case.as_str() {
        "nothing to do" => {}
        "a write that ends in time" => {
            let (begun, waiting) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                writing::file(|| {
                    begun.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(200));
                    Ok::<_, ()>(())
                })
            });
            waiting.recv().unwrap();
        }
        // The log is held by another Mimir: its writer waits three seconds.
        "a writer of its own thread" | "a writer of the runtime" => {
            let log = AuditLog::open(&place.join("audit")).unwrap();
            let other = std::fs::File::open(place.join("audit")).unwrap();
            other.lock().unwrap();
            std::mem::forget(other);
            let write = move || drop(log.record(&entry()));
            if case == "a writer of the runtime" {
                runtime.spawn_blocking(write);
            } else {
                std::thread::spawn(write);
            }
            std::thread::sleep(Duration::from_millis(200));
            wait = short;
        }
        "a thread nobody can ask" => {
            runtime.spawn_blocking(|| std::thread::sleep(Duration::from_secs(3)));
            std::thread::sleep(Duration::from_millis(100));
            wait = short;
        }
        "a write that failed before the end" => {
            assert!(whole_file::write(&shut(place).join("a.json"), b"{}").is_err());
        }
        "a whole file" => {
            writing::end_begins();
            assert!(whole_file::write(&shut(place).join("a.json"), b"{}").is_err());
        }
        "an entry of the store" => {
            let store = Store::open(&place.join("data")).unwrap();
            set_permissions(place.join("data"), Permissions::from_mode(0o500)).unwrap();
            writing::end_begins();
            let id = Store::new_id().unwrap();
            let refused = store.put("notes", &id, &std::collections::BTreeMap::from([("a", 1)]));
            assert!(matches!(refused, Err(StoreError::Io { .. })), "{refused:?}");
        }
        "an entry of the log" => {
            let log = AuditLog::open(&place.join("audit")).unwrap();
            std::fs::remove_dir_all(place.join("audit")).unwrap();
            writing::end_begins();
            assert!(log.record(&entry()).is_err());
        }
        // Its job was thrown away with the runtime.
        "a write that never began" => {
            writing::end_begins();
            drop(writing::queued());
        }
        "a writer that panicked" => {
            writing::end_begins();
            let gone = std::thread::spawn(|| {
                let _ = writing::file(|| -> Result<(), ()> { panic!("in the middle") });
            });
            assert!(gone.join().is_err());
        }
        other => panic!("no case {other}"),
    }
    let began = Instant::now();
    let nothing_lost = end(runtime, wait);
    let took = began.elapsed().as_millis();
    println!("\nsaid {nothing_lost} {took}");
}

/// Whether the end of such a run lost nothing, and how long it took.
fn run(case: &str) -> (bool, u128) {
    let place = tempfile::tempdir().unwrap();
    let run = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_run_for_the_other_tests", "--nocapture"])
        .env(CASE, case)
        .env(PLACE, place.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    // What a case shut is opened again, so that the directory can go.
    for shut in ["shut", "data"] {
        let _ = set_permissions(place.path().join(shut), Permissions::from_mode(0o700));
    }
    let said = String::from_utf8_lossy(&run.stdout).into_owned();
    let line = said.lines().find_map(|line| line.strip_prefix("said "));
    let line = line.unwrap_or_else(|| {
        let failed = String::from_utf8_lossy(&run.stderr);
        panic!("{case}: {said}{failed}")
    });
    let (lost, took) = line.split_once(' ').unwrap();
    (lost == "true", took.parse().unwrap())
}

/// Fails if an end that lost nothing is not clean any more, or if it waits
/// for more than the write that is under way.
#[test]
fn an_end_that_lost_nothing_is_clean_and_does_not_wait() {
    for case in ["nothing to do", "a write that failed before the end"] {
        let (nothing_lost, took) = run(case);
        assert!(nothing_lost, "{case}");
        assert!(took < 5_000, "{case}: {took} ms");
    }
    let (nothing_lost, took) = run("a write that ends in time");
    assert!(nothing_lost && took < 10_000, "{took} ms");
}

/// Fails if a write that is still under way at the deadline passes for one
/// that is done, whichever thread does it, or if the end waits past it.
#[test]
fn an_end_that_cut_a_write_off_is_not_clean() {
    for case in [
        "a writer of its own thread",
        "a writer of the runtime",
        "a thread nobody can ask",
    ] {
        let (nothing_lost, took) = run(case);
        assert!(!nothing_lost, "{case}");
        assert!((290..2_500).contains(&took), "{case}: {took} ms");
    }
}

/// Fails if one of these writers does not say that it failed, or if the end
/// does not ask.
#[test]
fn an_end_in_which_a_write_failed_is_not_clean() {
    for case in [
        "a whole file",
        "an entry of the store",
        "an entry of the log",
        "a writer that panicked",
        "a write that never began",
    ] {
        assert!(!run(case).0, "{case}");
    }
}

/// Every module that opens a file to write into it, or gives one its name,
/// says so to the end. A module on the list has a reason not to.
///
/// Fails if a new writer appears that the end does not know of.
#[test]
fn every_writer_is_known_to_the_end() {
    const NOT_COUNTED: [(&str, &str); 6] = [
        // It runs in the hook of a panic, where a lock of Mimir's may be held.
        ("mimir-core/src/crash_report.rs", "a report, takes no lock"),
        ("mimir-core/src/installer/way.rs", "another program"),
        ("mimir-core/src/run_lock.rs", "an empty file, at the start"),
        ("mimir-core/src/ssh_keys.rs", "for one login, then removed"),
        ("mimir-core/src/askpass.rs", "a terminal"),
        ("mimir-ui/src/session_list.rs", "renames once, at the start"),
    ];
    const WRITES: [&str; 6] = [
        ".create_new(true)",
        ".create(true)",
        ".append(true)",
        ".write(true)",
        "File::create(",
        "fs::rename(",
    ];
    let crates = program_crates();
    let crates: Vec<&str> = crates.iter().map(String::as_str).collect();
    let sources = production_sources(
        &crates,
        AtLeast {
            files: 190,
            bytes: 2_300_000,
        },
    );
    let (mut known, mut unknown) = (0, Vec::new());
    for source in &sources {
        let writes = WRITES.iter().any(|call| source.code.contains(call));
        if !writes || NOT_COUNTED.iter().any(|(name, _)| source.name == *name) {
            continue;
        }
        if source.code.contains("writing::file(") {
            known += 1;
        } else {
            unknown.push(source.name.clone());
        }
    }
    assert!(unknown.is_empty(), "the end does not know of {unknown:?}");
    assert!(known >= 7, "{known}");
}

/// The end of the program asks, and begins to count before the layout is
/// written the last time.
///
/// Fails if `main` leaves one of them out or asks before the threads had
/// their time.
#[test]
fn the_program_asks_at_its_end() {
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
    let begins: Vec<usize> = main
        .code
        .match_indices("writing::end_begins()")
        .map(|(at, _)| at)
        .collect();
    let quits = at("application().run(");
    assert!(begins.len() == 2 && begins[0] > quits, "{begins:?}");
    assert!(at("cx.on_app_quit(") < begins[0], "at the quit");
    assert!(begins[1] < at("gate_work_at_the_end.done_within("));
    assert!(at("ending::nothing_lost(") > at("runtime.shutdown_timeout("));
    assert!(main.code.contains("written && ended && nothing_lost"));
}
