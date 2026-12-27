//! The installation of this user, as Mimir reads it: the manifest, and what
//! became of its files. What makes the installation is tested beside it
//! (`src/installer/installer_tests.rs`) and as a whole, script and program together,
//! by `crates/mimir-ui/tests/install_files.rs`.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use mimir_core::installed::{
    self, look, parse, FileState, Installation, Installed, Layout, ManifestProblem, RunningProgram,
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
            targets: vec![self.path("mimir"), self.path("mimir-hook")],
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
    assert_eq!(
        home.look("mimir", "mimir"),
        Installed::Unreadable(ManifestProblem::NotTheForm)
    );
    // A manifest that is too large is not read to its end.
    home.write_manifest(&format!("{}{}", home.manifest(), " ".repeat(64 * 1024)));
    assert_eq!(
        home.look("mimir", "mimir"),
        Installed::Unreadable(ManifestProblem::TooLarge)
    );
    // A link in its place is not followed.
    std::fs::remove_file(&manifest).unwrap();
    home.write("elsewhere.json", &home.manifest(), 0o600);
    std::os::unix::fs::symlink(home.path("elsewhere.json"), &manifest).unwrap();
    assert_eq!(
        home.look("mimir", "mimir"),
        Installed::Unreadable(ManifestProblem::CannotBeRead)
    );
}

/// Fails if `look` reads what a manifest names before it compares the names
/// with the files an installation has (finding R29 of the seventh review):
/// a forged manifest could have Mimir read any file of the user.
#[test]
fn a_manifest_that_names_another_file_is_not_taken() {
    let home = Home::new();
    home.write("private", "abc", 0o755);
    let foreign = manifest_of(&home.path("mimir"), &home.path("private"));
    // Its form is right: only the name gives it away.
    assert!(parse(foreign.as_bytes()).is_ok());
    home.write_manifest(&foreign);
    let refused = Installed::Unreadable(ManifestProblem::OtherFiles);
    assert_eq!(home.look("mimir", "mimir"), refused);
    // Nor one in another order, nor one with a file less.
    home.write_manifest(&manifest_of(&home.path("mimir-hook"), &home.path("mimir")));
    assert_eq!(home.look("mimir", "mimir"), refused);
    let mut place = WhereToLook {
        directory: home.directory(),
        targets: vec![home.path("mimir"), home.path("mimir-hook")],
        program: None,
        image: home.path("mimir"),
    };
    place.targets.push(home.path("third"));
    home.write_manifest(&home.manifest());
    assert_eq!(look(&place), refused);
}

/// Fails if the running program is compared by its written path alone: the
/// system names it by its real one (finding R29 of the seventh review).
#[test]
fn a_home_that_is_reached_through_a_link_is_the_same_home() {
    let home = Home::new();
    let outside = tempfile::tempdir().expect("a temporary directory");
    let link = outside.path().join("home");
    std::os::unix::fs::symlink(home.root.path(), &link).unwrap();
    let (program, hook) = (link.join("mimir"), link.join("mimir-hook"));
    home.write_manifest(&manifest_of(&program, &hook));
    let running = |started_from: PathBuf| {
        let found = look(&WhereToLook {
            directory: link.join(installed::DIRECTORY),
            targets: vec![program.clone(), hook.clone()],
            program: Some(started_from),
            image: home.path("mimir"),
        });
        match found {
            Installed::Here(installation) => installation.running,
            other => panic!("no installation: {other:?}"),
        }
    };
    let real = home.root.path().canonicalize().unwrap();
    assert_eq!(running(real.join("mimir")), RunningProgram::Installed);
    assert_eq!(running(real.join("other")), RunningProgram::Elsewhere);
}

/// The one list of the installed files, with their rights: none may be
/// written by group or others, none has a special bit.
#[test]
fn the_files_of_an_installation_come_from_the_environment() {
    let layout = Layout::of(|name| (name == "HOME").then(|| "/h".to_owned())).unwrap();
    let files: Vec<(String, u32)> = layout
        .targets()
        .iter()
        .map(|target| (target.path.display().to_string(), target.mode))
        .collect();
    let data = "/h/.local/share";
    let expected = [
        ("/h/.local/bin/mimir".to_owned(), 0o755),
        ("/h/.local/bin/mimir-hook".to_owned(), 0o755),
        (
            format!("{data}/applications/io.github.andlouda.Mimir.desktop"),
            0o644,
        ),
        (
            format!("{data}/icons/hicolor/scalable/apps/io.github.andlouda.Mimir.svg"),
            0o644,
        ),
        (
            format!("{data}/metainfo/io.github.andlouda.Mimir.metainfo.xml"),
            0o644,
        ),
        (format!("{data}/doc/mimir/LICENSE"), 0o644),
        (format!("{data}/doc/mimir/NOTICE"), 0o644),
        (format!("{data}/doc/mimir/THIRD-PARTY-LICENSES"), 0o644),
    ];
    assert_eq!(files, expected);
    assert_eq!(
        layout.directory(),
        Path::new(data).join(installed::DIRECTORY)
    );
    assert_eq!(Layout::of(|_| None), None);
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
