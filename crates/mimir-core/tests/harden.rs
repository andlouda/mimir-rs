//! What the program `mimir` does to itself first (`docs/SPEC.md`, "Mimirs
//! eigener Speicher"): not dumpable, no core file, and the shells of the
//! panes on this machine get the user's limit back.
//!
//! The hardening changes the process for good, so the checks run in a
//! child: this test program started again with one test and a variable.

use std::process::Command;
use std::time::Duration;

use mimir_core::harden;

const CHILD: &str = "MIMIR_HARDEN_TEST_CHILD";

/// The soft limit for core files of a process, as `/proc` says it.
fn core_limit_of(pid: u32) -> String {
    let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
    let line = limits
        .lines()
        .find(|line| line.starts_with("Max core file size"))
        .unwrap();
    line.split_whitespace().nth(4).unwrap().to_owned()
}

#[test]
fn the_hardened_program_is_not_dumpable_and_writes_no_core_but_its_shells_do() {
    if std::env::var_os(CHILD).is_none() {
        // The parent: the same test in a process of its own.
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "the_hardened_program_is_not_dumpable_and_writes_no_core_but_its_shells_do",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("hardened-child-done"));
        return;
    }
    // Give the soft limit room first, so that giving it back can be seen.
    let before = rustix::process::getrlimit(rustix::process::Resource::Core);
    let wanted = before.maximum.map_or(4096, |most| most.min(4096));
    rustix::process::setrlimit(
        rustix::process::Resource::Core,
        rustix::process::Rlimit {
            current: Some(wanted),
            maximum: before.maximum,
        },
    )
    .unwrap();

    let done = harden::harden();
    assert!(done.not_dumpable && done.no_core_file, "{done:?}");
    assert!(harden::is_not_dumpable());
    let now = rustix::process::getrlimit(rustix::process::Resource::Core);
    assert_eq!(now.current, Some(0));
    assert_eq!(now.maximum, before.maximum, "the hard limit stays");

    // A child inherits 0 ...
    let inherited = Command::new("/bin/sh")
        .args(["-c", "ulimit -c"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&inherited.stdout).trim(), "0");

    // ... and a shell of a pane gets the user's limit back, and is as
    // dumpable as any program (the mark ends with `execve`).
    let mut shell = Command::new("/bin/sleep").arg("30").spawn().unwrap();
    harden::give_back_core_limit(shell.id());
    std::thread::sleep(Duration::from_millis(50));
    let given = core_limit_of(shell.id());
    let expected = if wanted == 0 {
        "0".to_owned()
    } else {
        wanted.to_string()
    };
    assert_eq!(given, expected);
    let owner = std::os::unix::fs::MetadataExt::uid(
        &std::fs::metadata(format!("/proc/{}/environ", shell.id())).unwrap(),
    );
    assert_eq!(owner, rustix::process::getuid().as_raw(), "dumpable child");
    // This test's own child, ended by its handle.
    let _ = shell.kill();
    let _ = shell.wait();
    // A pane in tmux: its program is started behind a shell that gives the
    // limit back, whatever the tmux server holds.
    let mut program = harden::program_with_core_limit(vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        "ulimit -c".to_owned(),
    ]);
    let first = program.remove(0);
    let in_tmux = Command::new(first).args(&program).output().unwrap();
    let blocks = if wanted == 0 {
        0
    } else {
        (wanted / 512).max(1)
    };
    assert_eq!(
        String::from_utf8_lossy(&in_tmux.stdout).trim(),
        blocks.to_string()
    );
    // Calling it again changes nothing.
    harden::harden();
    assert_eq!(
        rustix::process::getrlimit(rustix::process::Resource::Core).current,
        Some(0)
    );
    println!("hardened-child-done");
}
