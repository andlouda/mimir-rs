//! No request switches auto mode of a pane on (`docs/SPEC.md`, "Automodus
//! eines Panes": only the user does, at the window). The tools are carried
//! out one by one in `tests/auto_mode.rs`. A request goes to the core or to
//! the window's test interface, and neither may know of the switch; that is
//! held here for every variant there is, by the source itself: a sweep that
//! sends them could only show those it was given.

use std::path::{Path, PathBuf};

/// The lines of `path` that are no comment.
fn code_of(path: &Path) -> String {
    let source =
        std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn crate_file(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// The production change this fails for: a variant or a field of `Request`,
/// `UiRequest` or `ControlRequest` that is about auto mode.
#[test]
fn no_variant_of_a_request_is_about_auto_mode() {
    let code = code_of(&crate_file("../mimir-proto/src/lib.rs"));
    for name in ["Request", "UiRequest", "ControlRequest"] {
        let head = format!("pub enum {name} {{");
        let from = code.find(&head).unwrap_or_else(|| panic!("no {head}"));
        let body = &code[from..];
        let body = &body[..body.find("\n}").expect("the end of the enum")];
        let small = body.to_lowercase().replace('_', "");
        assert!(body.lines().count() > 2, "{name} was read");
        assert!(!small.contains("automode"), "{name}");
    }
}

/// The production change this fails for: the core actor, which answers every
/// request, getting hold of the gate, where the switch lives.
#[test]
fn the_core_that_answers_requests_does_not_know_the_gate() {
    let mut files = vec![crate_file("src/core.rs")];
    let mut directories = vec![crate_file("src/core")];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(&directory).expect("the parts of the core") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                directories.push(path);
            } else if path.extension().is_some_and(|end| end == "rs") {
                files.push(path);
            }
        }
    }
    assert!(files.len() > 5, "{files:?}");
    for file in files {
        let code = code_of(&file);
        for word in ["access::", "Gate", "auto_mode", "AutoMode"] {
            assert!(!code.contains(word), "{word} in {}", file.display());
        }
    }
}
