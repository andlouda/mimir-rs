//! This whole test program is a Mimir with a name (`docs/SPEC.md`,
//! "Instanzen"): a process is one instance, so the tests of a named one
//! have a program of their own.

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use mimir_core::instance::{self, Instance};
use mimir_core::{claude_hooks, remote_hooks, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::ssh::HostAgents;
use mimir_proto::{HookSenderKind, RecordLevel};
use mimir_testkit::sources::{production_sources, program_crates, AtLeast, Source};
use remote_hooks::HookSender;
use serde_json::{json, Value};

fn as_dev() {
    instance::use_instance(Instance::named("dev").unwrap()).expect("every test here is dev");
}

fn environment(name: &str) -> Option<String> {
    match name {
        "HOME" => Some("/home/u".to_owned()),
        "XDG_RUNTIME_DIR" => Some("/run/user/1000".to_owned()),
        _ => None,
    }
}

/// The production code of every crate of the programs, through the one
/// reader of the tests: every file at any depth, without what only a test
/// build has (finding TQ-5).
fn sources() -> Vec<Source> {
    let crates = program_crates();
    let crates: Vec<&str> = crates.iter().map(String::as_str).collect();
    production_sources(
        &crates,
        AtLeast {
            files: 190,
            bytes: 2_300_000,
        },
    )
}

/// The one place that names what belongs to an instance is the module
/// `instance`. A name spelled anywhere else would lead a Mimir under
/// development into the files or sessions of the user's own.
///
/// What this sees: the production code of every file, without comments.
/// What it cannot see: a name put together from pieces.
///
/// Finding TQ-5: a file was read up to its first `#[cfg(test)]\nmod `, so
/// nothing of `installer/mod.rs` was read, which declares its tests at the
/// top. To see it fail: write `let _ = home.join(".local/share/mimir-rs");`
/// into `installer/mod.rs`.
#[test]
fn no_other_source_file_spells_a_name_that_belongs_to_an_instance() {
    // The scripts that run on a host: they know every instance's
    // directories. (The
    // checkers are files of their own, `remote_hooks/check.py` and
    // `check.pl`, which this does not read.) And the judge, which that
    // program and the core both carry. Each is one constant, told by its
    // crate and its name; a second one of that name is not let through.
    let allowed = [
        ("mimir-core/", "const HOOK_SCRIPT: "),
        ("mimir-core/", "const RECORD_SHELL: "),
        ("mimir-judge/", "pub const DIRECTORY: "),
    ];
    let mut let_through = [0; 3];
    let mut strays = Vec::new();
    for source in sources() {
        if source.is("mimir-core/src/instance.rs")
            || source.name.starts_with("mimir-core/src/instance/")
        {
            continue;
        }
        for (number, line) in source.lines() {
            let spells = line.contains("mimir-rs")
                || line.contains("tmux -L mimir")
                || line.contains("TmuxSocket::Name(\"")
                || line.contains("cache/mimir");
            if !spells {
                continue;
            }
            let known = allowed
                .iter()
                .position(|(of, start)| source.name.starts_with(of) && line.starts_with(start));
            match known {
                Some(which) => let_through[which] += 1,
                None => strays.push(format!("{}:{number}: {line}", source.name)),
            }
        }
    }
    assert!(strays.is_empty(), "{strays:#?}");
    assert_eq!(let_through, [1, 1, 1], "{allowed:?}");
    for text in ["de.yml", "en.yml"] {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../mimir-ui/locales")
            .join(text);
        let words = std::fs::read_to_string(file).unwrap();
        assert!(!words.contains("mimir-rs"), "{text} names a directory");
    }
}

/// The rules that read the sources leave out what only a test build has,
/// by the structure of the code (`mimir_testkit::sources`). A file whose
/// name says "tests" must be among what is left out: each has to be
/// brought in behind `#[cfg(test)]`, or it is part of the program under a
/// name that says it is not.
///
/// To see it fail: take the `#[cfg(test)]` from `mod installer_tests;` in
/// `installer/mod.rs`.
#[test]
fn a_file_that_is_called_tests_is_in_no_program() {
    let of_tests = |name: &str| {
        name.split('/').any(|part| part == "tests")
            || name.ends_with("/tests.rs")
            || name.ends_with("_tests.rs")
    };
    for source in sources() {
        assert!(
            !of_tests(&source.name),
            "{} is part of the program",
            source.name
        );
        // Every declaration, not only the first (finding TH-10 of the
        // review): a file that is brought in once behind `#[cfg(test)]`
        // and once without is left out by the reader, and is part of the
        // program all the same. What is left of a source here is its
        // production code, so a declaration that still stands is one
        // without the attribute.
        for (number, line) in source.lines() {
            let declared = line
                .strip_suffix(';')
                .and_then(|line| line.rsplit_once("mod "))
                .filter(|(before, _)| before.is_empty() || before.ends_with(' '))
                .map(|(_, name)| name.trim());
            if let Some(name) = declared {
                assert!(
                    name != "tests" && !name.ends_with("_tests"),
                    "{}:{number} brings {name} into the program",
                    source.name
                );
            }
        }
    }
    // And there are such files: the rule above is about something.
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut seen = 0;
    let mut waiting: Vec<PathBuf> = program_crates()
        .iter()
        .map(|name| crates.join(name).join("src"))
        .collect();
    while let Some(next) = waiting.pop() {
        for entry in std::fs::read_dir(next).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                waiting.push(path);
            } else if of_tests(&path.to_string_lossy()) {
                seen += 1;
            }
        }
    }
    assert!(seen > 3, "{seen}");
}

#[test]
fn a_process_is_one_instance_for_good() {
    as_dev();
    assert!(instance::use_instance(Instance::PRODUCTION).is_err());
    assert!(instance::use_instance(Instance::named("other").unwrap()).is_err());
    assert_eq!(instance::current().name(), Some("dev"));
}

#[test]
fn everything_the_core_names_by_itself_carries_the_name() {
    as_dev();
    let run = |name: &str| Some(PathBuf::from(format!("/run/user/1000/mimir-rs-dev/{name}")));
    assert_eq!(
        mimir_core::mcp::socket_path(environment),
        run("control.sock")
    );
    assert_eq!(
        mimir_core::hook_server::socket_path(environment),
        run("hook.sock")
    );
    assert_eq!(
        mimir_core::askpass::socket_path(environment),
        run("askpass.sock")
    );
    assert_eq!(
        mimir_core::ssh_keys::runtime_path(environment),
        run("ssh-keys")
    );
    assert_eq!(
        mimir_core::record::record_path(environment),
        Some("/home/u/.local/share/mimir-rs-dev-record".into())
    );
    assert_eq!(
        remote_hooks::socket_directory("/home/dev"),
        "/home/dev/.mimir-rs-dev"
    );
    assert_eq!(
        mimir_core::ssh::upload_directory(),
        ".cache/mimir-dev/paste"
    );
    for server in [TmuxServer::default(), CoreOptions::default().tmux] {
        assert!(
            matches!(&server.socket, TmuxSocket::Name(name) if name == "mimir-dev"),
            "{server:?}"
        );
    }
}

fn perl() -> HookSender {
    HookSender {
        kind: HookSenderKind::Perl,
        path: "/usr/bin/perl".to_owned(),
    }
}

/// The hooks as the user's own Mimir would write them: the same texts
/// without the name.
fn as_production(hooks: &Value) -> Value {
    let text = hooks
        .to_string()
        .replace(" mimir-hook-dev ", " mimir-hook ")
        .replace(" mimir-check-dev ", " mimir-check ")
        .replace(" mimir-record-dev ", " mimir-record ")
        .replace("/.mimir-rs-dev", "/.mimir-rs")
        .replace(" --instance dev", "");
    serde_json::from_str(&text).unwrap()
}

#[test]
fn on_a_host_an_instance_neither_counts_nor_removes_the_hooks_of_another() {
    as_dev();
    let directory = remote_hooks::socket_directory("/home/dev");
    let set_up = |hooks: &Value| {
        let hooks = remote_hooks::add_recommended(hooks, &perl()).unwrap();
        let hooks =
            remote_hooks::add_checking(&hooks, &perl(), HostAgents::Personal, &directory).unwrap();
        remote_hooks::add_recording(&hooks, &perl(), RecordLevel::Actions).unwrap()
    };
    let mine = set_up(&json!({}));
    let productions = as_production(&mine);
    assert_ne!(mine, productions);
    let is_on = |hooks: &Value| {
        (
            remote_hooks::is_on(hooks, None, "Stop", None),
            remote_hooks::is_checking_on(hooks, None),
            remote_hooks::recorded_level(hooks),
        )
    };
    assert_eq!(is_on(&mine), (true, true, Some(RecordLevel::Actions)));
    assert_eq!(is_on(&productions), (false, false, None));

    // Set up beside the other's and taken away again, the other's are as
    // they were.
    let both = set_up(&productions);
    assert_eq!(is_on(&both), (true, true, Some(RecordLevel::Actions)));
    let left = remote_hooks::remove_recording(&remote_hooks::remove_checking(
        &remote_hooks::remove_recommended(&both),
    ));
    assert_eq!(left, productions);
}

#[test]
fn on_this_machine_an_instance_neither_counts_nor_removes_the_hooks_of_another() {
    as_dev();
    let program = Path::new("/home/dev/.local/bin/mimir-hook");
    let command = claude_hooks::hook_command(program);
    let check = claude_hooks::check_command(program);
    assert_eq!(command, "/home/dev/.local/bin/mimir-hook --instance dev");
    let set_up = |hooks: &Value| {
        let hooks = claude_hooks::add_recommended(hooks, &command).unwrap();
        let hooks = claude_hooks::add_checking(&hooks, &check).unwrap();
        claude_hooks::add_recording(&hooks, program, RecordLevel::Prompts).unwrap()
    };
    let productions = as_production(&set_up(&json!({})));
    assert!(!claude_hooks::is_on(&productions, "Stop", &command));
    assert!(!claude_hooks::is_checking_on(&productions, &check));
    assert_eq!(claude_hooks::recorded_level(&productions, program), None);
    let both = set_up(&productions);
    let left = claude_hooks::remove_recording(
        &claude_hooks::remove_checking(&claude_hooks::remove_recommended(&both, &command), &check),
        program,
    );
    assert_eq!(left, productions);
}

/// What arrives at a socket in `directory` when `command` runs in a pane
/// whose hooks go there.
fn arrives(home: &Path, directory: &str, command: &str) -> Option<String> {
    let directory = home.join(directory);
    let _ = std::fs::create_dir(&directory);
    let socket = directory.join("hook-0123.sock");
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut hook = Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .env("MIMIR_HOOK_SOCKET", &socket)
        .env("MIMIR_PANE_MARK", "0123456789abcdef0123456789abcdef")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let event = json!({"hook_event_name": "PostToolUse", "tool_name": "Bash",
        "tool_input": {"command": "ls"}});
    let _ = hook
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes());
    loop {
        if let Ok((mut stream, _)) = listener.accept() {
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut line = String::new();
            let _ = stream.read_to_string(&mut line);
            let _ = stream.write_all(b"\n");
            hook.wait().unwrap();
            return Some(line);
        }
        if let Some(ended) = hook.try_wait().unwrap() {
            assert!(ended.success(), "{ended}");
            // What it sent before it ended waits in the queue.
            return listener.accept().ok().map(|_| "late".to_owned());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_hook_on_a_host_tells_only_the_instance_that_set_it_up() {
    as_dev();
    // The perl of the one list of the tests, by the rule the check uses;
    // where it is missing the skip is said where the check counts it.
    let Some(found) = mimir_testkit::programs::need("perl") else {
        return;
    };
    let perl = HookSender {
        kind: HookSenderKind::Perl,
        path: found.to_string_lossy().into_owned(),
    };
    let home = tempfile::tempdir().unwrap();
    let reporting = remote_hooks::hook_command(&perl, "PostToolUse", None).unwrap();
    let recording = remote_hooks::record_command(&perl, RecordLevel::Actions).unwrap();
    for (command, own, others) in [
        (&reporting, " mimir-hook-dev ", " mimir-hook "),
        (&recording, " mimir-record-dev ", " mimir-record "),
    ] {
        assert!(command.contains(own), "{command}");
        let productions = command.replace(own, others);
        // In a pane of this instance its own hook speaks, the other's is
        // silent, and the other way round.
        assert!(arrives(home.path(), ".mimir-rs-dev", command).is_some());
        assert_eq!(arrives(home.path(), ".mimir-rs-dev", &productions), None);
        assert!(arrives(home.path(), ".mimir-rs", &productions).is_some());
        assert_eq!(arrives(home.path(), ".mimir-rs", command), None);
        assert_eq!(arrives(home.path(), ".mimir-rs-dev-2", command), None);
    }
}
