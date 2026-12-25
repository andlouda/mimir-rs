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

/// The source files of the crates, without the ones of tests.
fn sources() -> Vec<PathBuf> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = Vec::new();
    let mut waiting: Vec<PathBuf> = std::fs::read_dir(crates)
        .unwrap()
        .flatten()
        .map(|entry| entry.path().join("src"))
        .filter(|path| path.is_dir())
        .collect();
    while let Some(next) = waiting.pop() {
        for entry in std::fs::read_dir(next).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                waiting.push(path);
            } else if path.extension().is_some_and(|ending| ending == "rs") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The one place that names what belongs to an instance is
/// `instance.rs`. A name spelled anywhere else would lead a Mimir under
/// development into the files or sessions of the user's own.
///
/// What this sees: the text of the code before the tests of a file, without
/// comments. What it cannot see: a name put together from pieces.
#[test]
fn no_other_source_file_spells_a_name_that_belongs_to_an_instance() {
    // The scripts that run on a host: they know every instance's
    // directories. (The
    // checkers are files of their own, `remote_hooks/check.py` and
    // `check.pl`, which this does not read.)
    let allowed = [
        ("remote_hooks.rs", "const HOOK_SCRIPT: "),
        ("remote_hooks.rs", "const RECORD_SHELL: "),
        // The judge, which that program and the core both carry.
        ("mimir-judge/src/names.rs", "pub const DIRECTORY: "),
    ];
    let mut strays = Vec::new();
    let files = sources();
    assert!(files.len() > 80, "{}", files.len());
    for file in files {
        // A file of tests beside its module is no part of the program.
        let name = file.file_name().and_then(|name| name.to_str());
        let of_tests = name.is_some_and(|name| name == "tests.rs" || name.ends_with("_tests.rs"));
        if file.ends_with("mimir-core/src/instance.rs") || of_tests {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        let code = text.split("#[cfg(test)]\nmod ").next().unwrap();
        for line in code.lines().map(str::trim) {
            let spells = line.contains("mimir-rs")
                || line.contains("tmux -L mimir")
                || line.contains("TmuxSocket::Name(\"")
                || line.contains("cache/mimir");
            let known = allowed
                .iter()
                .any(|(name, start)| file.ends_with(name) && line.starts_with(start));
            if spells && !line.starts_with("//") && !known {
                strays.push(format!("{}: {line}", file.display()));
            }
        }
    }
    assert!(strays.is_empty(), "{strays:#?}");
    for text in ["de.yml", "en.yml"] {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../mimir-ui/locales")
            .join(text);
        let words = std::fs::read_to_string(file).unwrap();
        assert!(!words.contains("mimir-rs"), "{text} names a directory");
    }
}

/// Two rules of this crate leave files out whose name ends in `_tests.rs`
/// (the one above, which leaves out `tests.rs` too, and the one about
/// renaming in `whole_file.rs`). That is
/// right only while no such file is part of the program: each has to be
/// brought in behind `#[cfg(test)]`.
#[test]
fn a_file_that_is_called_tests_is_in_no_program() {
    let files = sources();
    let texts: Vec<String> = files
        .iter()
        .map(|file| std::fs::read_to_string(file).unwrap())
        .collect();
    let mut seen = 0;
    let of_tests = |file: &Path| {
        file.components().any(|part| part.as_os_str() == "tests")
            || file.ends_with("tests.rs")
            || file.to_string_lossy().ends_with("_tests.rs")
    };
    for file in &files {
        let name = file.file_name().unwrap().to_str().unwrap();
        let Some(module) = name
            .strip_suffix(".rs")
            .filter(|name| *name == "tests" || name.ends_with("_tests"))
        else {
            continue;
        };
        seen += 1;
        let named = [format!("mod {module};"), format!("#[path = \"{name}\"]")];
        let mut brought_in = 0;
        for (names_it, text) in files.iter().zip(&texts) {
            let lines: Vec<&str> = text.lines().map(str::trim).collect();
            // A module of tests written out in the file, to its end.
            let inside = text.find("\n#[cfg(test)]\nmod tests {");
            let inside = inside.map(|at| text[..at].lines().count());
            for (at, line) in lines.iter().enumerate() {
                if named.iter().any(|named| line.ends_with(named.as_str())) {
                    brought_in += 1;
                    let above = &lines[at.saturating_sub(2)..at];
                    let held = of_tests(names_it)
                        || above.contains(&"#[cfg(test)]")
                        || inside.is_some_and(|from| at > from);
                    assert!(held, "{name}: {line} in {}", names_it.display());
                }
            }
        }
        assert!(brought_in > 0, "nobody names {name}");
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
    if !Path::new("/usr/bin/perl").exists() {
        eprintln!("perl is not installed");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let reporting = remote_hooks::hook_command(&perl(), "PostToolUse", None).unwrap();
    let recording = remote_hooks::record_command(&perl(), RecordLevel::Actions).unwrap();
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
