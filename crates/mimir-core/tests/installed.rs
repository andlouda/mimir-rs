//! The installation of this user: the script that makes it
//! (`ci/install-local.sh`, through its own test script), and the reader of
//! the manifest it writes.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mimir_core::installed::{
    self, look, parse, read_manifest, FileState, Installation, Installed, RunningProgram,
    WhereToLook,
};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
/// The SHA-256 of `abc` (FIPS 180-2, appendix B.1).
const SUM_OF_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

/// A home with an installation of two files with the content `abc`.
struct Home {
    root: tempfile::TempDir,
}

impl Home {
    fn new() -> Self {
        let home = Self {
            root: tempfile::tempdir().expect("a temporary directory"),
        };
        std::fs::create_dir(home.directory()).unwrap();
        for name in ["mimir", "mimir-hook"] {
            home.write(name, "abc", 0o755);
        }
        home.write_manifest(&home.manifest());
        home
    }

    fn directory(&self) -> PathBuf {
        self.root.path().join(installed::DIRECTORY)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn write(&self, name: &str, content: &str, mode: u32) {
        std::fs::write(self.path(name), content).unwrap();
        std::fs::set_permissions(self.path(name), std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn manifest(&self) -> String {
        manifest_of(&self.path("mimir"), &self.path("mimir-hook"))
    }

    fn write_manifest(&self, text: &str) {
        std::fs::write(self.directory().join(installed::MANIFEST), text).unwrap();
    }

    /// Looks as a program would that was started from `program` and has the
    /// content of the file `image`.
    fn look(&self, program: &str, image: &str) -> Installed {
        look(&WhereToLook {
            directory: self.directory(),
            program: Some(self.path(program)),
            image: self.path(image),
        })
    }

    fn installation(&self) -> Installation {
        match self.look("mimir", "mimir") {
            Installed::Here(installation) => installation,
            other => panic!("no installation: {other:?}"),
        }
    }

    fn states(&self) -> Vec<FileState> {
        let files = self.installation().files;
        files.into_iter().map(|file| file.state).collect()
    }
}

fn manifest_of(program: &Path, hook: &Path) -> String {
    format!(
        "{{\n  \"version\": 1,\n  \"commit\": \"{COMMIT}\",\n  \"installed_at\": 1766448000,\n  \
         \"files\": [\n    {{\"path\": \"{}\", \"sha256\": \"{SUM_OF_ABC}\", \"mode\": \"0755\"}},\n    \
         {{\"path\": \"{}\", \"sha256\": \"{SUM_OF_ABC}\", \"mode\": \"0755\"}}\n  ]\n}}\n",
        program.display(),
        hook.display()
    )
}

/// Runs the test script of the installer, and reads the manifest it wrote:
/// both sides agree on its form.
#[test]
fn the_installer_passes_its_own_tests_and_its_manifest_is_read() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ci/install-local.test.sh");
    let kept = tempfile::tempdir().expect("a temporary directory");
    let output = Command::new("bash")
        .arg(&script)
        .env(
            "MIMIR_TEST_MANIFEST_TO",
            kept.path().join(installed::MANIFEST),
        )
        .stdin(Stdio::null())
        .output()
        .expect("bash runs");
    let said = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{said}\n{errors}");

    let manifest = read_manifest(kept.path())
        .expect("the manifest of the installer is taken")
        .expect("the manifest was kept");
    let names: Vec<String> = manifest
        .files
        .iter()
        .map(|file| {
            file.path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        [
            "mimir",
            "mimir-hook",
            "io.github.andlouda.Mimir.desktop",
            "io.github.andlouda.Mimir.svg",
            "io.github.andlouda.Mimir.metainfo.xml",
        ]
    );
    assert!(manifest.installed_at > 1_700_000_000);
}

#[test]
fn an_installation_that_is_as_it_was_installed_fits() {
    let home = Home::new();
    let installation = home.installation();
    assert_eq!(installation.commit, COMMIT);
    assert_eq!(installation.installed_at, 1_766_448_000);
    assert_eq!(installation.running, RunningProgram::Installed);
    assert_eq!(home.states(), [FileState::Fits, FileState::Fits]);
}

#[test]
fn every_file_says_what_became_of_it() {
    let home = Home::new();
    home.write("mimir-hook", "abd", 0o755);
    assert_eq!(home.states(), [FileState::Fits, FileState::Changed]);
    home.write("mimir-hook", "abc", 0o777);
    assert_eq!(home.states(), [FileState::Fits, FileState::OtherRights]);
    std::fs::remove_file(home.path("mimir-hook")).unwrap();
    assert_eq!(home.states(), [FileState::Fits, FileState::Missing]);
    // A link to the right content is not the installed file.
    std::os::unix::fs::symlink(home.path("mimir"), home.path("mimir-hook")).unwrap();
    assert_eq!(home.states(), [FileState::Fits, FileState::Unreadable]);
}

#[test]
fn a_program_from_another_place_or_from_before_an_update_is_told_apart() {
    let home = Home::new();
    home.write("preview", "abc", 0o755);
    let running = |program: &str, image: &str| match home.look(program, image) {
        Installed::Here(installation) => installation.running,
        other => panic!("no installation: {other:?}"),
    };
    // The same content from another place is not the installed program.
    assert_eq!(running("preview", "preview"), RunningProgram::Elsewhere);
    // Started from the installed place, before the file was replaced.
    home.write("old-image", "the version before", 0o755);
    assert_eq!(running("mimir", "old-image"), RunningProgram::OtherContent);
    assert_eq!(running("mimir", "not-there"), RunningProgram::Unknown);
}

#[test]
fn without_a_manifest_nothing_is_installed_and_a_bad_one_is_said() {
    let home = Home::new();
    let manifest = home.directory().join(installed::MANIFEST);
    std::fs::remove_file(&manifest).unwrap();
    assert_eq!(home.look("mimir", "mimir"), Installed::Nothing);

    home.write_manifest("{");
    assert!(matches!(
        home.look("mimir", "mimir"),
        Installed::Unreadable(_)
    ));
    // A manifest that is too large is not read to its end.
    home.write_manifest(&format!("{}{}", home.manifest(), " ".repeat(64 * 1024)));
    assert!(matches!(
        home.look("mimir", "mimir"),
        Installed::Unreadable(_)
    ));
    // A link in its place is not followed.
    std::fs::remove_file(&manifest).unwrap();
    home.write("elsewhere.json", &home.manifest(), 0o600);
    std::os::unix::fs::symlink(home.path("elsewhere.json"), &manifest).unwrap();
    assert!(matches!(
        home.look("mimir", "mimir"),
        Installed::Unreadable(_)
    ));
}

#[test]
fn a_manifest_is_taken_only_in_the_exact_form_the_script_writes() {
    let good = manifest_of(Path::new("/h/mimir"), Path::new("/h/mimir-hook"));
    assert!(parse(good.as_bytes()).is_ok());
    for (what, from, to) in [
        ("another version", "\"version\": 1", "\"version\": 2"),
        (
            "an unknown key",
            "\"version\": 1",
            "\"version\": 1, \"run\": \"x\"",
        ),
        (
            "an unknown key of a file",
            "\"mode\"",
            "\"run\": \"x\", \"mode\"",
        ),
        ("a short commit", COMMIT, "0123"),
        ("a commit that is none", "\"0123456789", "\"g123456789"),
        ("a relative path", "/h/mimir-hook", "h/mimir-hook"),
        ("a path that climbs", "/h/mimir-hook", "/h/../mimir-hook"),
        (
            "a control character",
            "/h/mimir-hook",
            "/h/mimir\\u001b[31m",
        ),
        ("the same file twice", "/h/mimir-hook", "/h/mimir"),
        ("a sum that is none", "\"ba7816bf", "\"BA7816BF"),
        ("rights that are none", "\"0755\"", "\"755\""),
        ("a missing key", "  \"installed_at\": 1766448000,\n", ""),
    ] {
        let bad = good.replace(from, to);
        assert_ne!(bad, good, "{what}");
        assert!(parse(bad.as_bytes()).is_err(), "{what} was taken");
    }
    let start = good.split("\"files\"").next().unwrap();
    let empty = format!("{start}\"files\": []}}");
    assert!(parse(empty.as_bytes()).is_err(), "no file at all was taken");
}

#[test]
fn the_directory_of_the_manifest_comes_from_the_environment() {
    let only = |name: &'static str, value: &'static str| {
        move |asked: &str| (asked == name).then(|| value.to_owned())
    };
    assert_eq!(
        installed::directory(only("HOME", "/h")),
        Some(Path::new("/h/.local/share").join(installed::DIRECTORY))
    );
    assert_eq!(
        installed::directory(only("XDG_DATA_HOME", "/d")),
        Some(Path::new("/d").join(installed::DIRECTORY))
    );
    // A relative directory counts as none, as in the script.
    assert_eq!(installed::directory(only("XDG_DATA_HOME", "d")), None);
}
