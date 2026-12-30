//! `unsafe` stands in one file of the whole workspace (`docs/BLOCKED.md`,
//! "Laufzeit eines Panes: Entscheidungen beim Bau").

use std::path::{Path, PathBuf};

fn rust_files(below: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(below).expect("a directory of the sources") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// Fails if another file of this crate allows `unsafe`, if a block in the one
/// that may has no reason beside it, or if another crate stops forbidding it.
/// To see it fail: write `#[allow(unsafe_code)]` into `src/relay.rs`.
#[test]
fn only_one_file_may_have_unsafe_and_says_why_each_time() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&here.join("src"), &mut files);
    assert!(files.len() >= 4, "the sources were read: {files:?}");
    for file in files {
        let text = std::fs::read_to_string(&file).expect("a source");
        let is_the_one = file.ends_with("src/sys.rs");
        assert_eq!(text.contains("(unsafe_code)"), is_the_one, "{file:?}");
        if is_the_one {
            let blocks = text.matches("unsafe {").count();
            let reasons = text.matches("// SAFETY:").count();
            assert!(blocks > 0 && reasons == blocks, "{blocks} and {reasons}");
        }
    }
    let crates = here.parent().expect("the directory of the crates");
    for entry in std::fs::read_dir(crates).expect("the crates") {
        let directory = entry.expect("a crate").path();
        let Ok(manifest) = std::fs::read_to_string(directory.join("Cargo.toml")) else {
            continue;
        };
        let forbids = manifest.contains("[lints]\nworkspace = true");
        assert_eq!(forbids, directory != here, "{directory:?}");
    }
    let workspace = crates.parent().expect("the workspace").join("Cargo.toml");
    let workspace = std::fs::read_to_string(workspace).expect("the manifest");
    assert!(workspace.contains("unsafe_code = \"forbid\""));
}
