//! An installation of before the licence texts were installed has five
//! files. It can still be verified, brought up to date and removed.

use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use mimir_core::installed::{parse, Layout, MANIFEST};
use mimir_core::installer::{
    install, layout, roll_back, uninstall, verify, Code, Order, Told, Version,
};

const ONE: &str = "1111111111111111111111111111111111111111";
const TWO: &str = "2222222222222222222222222222222222222222";
/// How many files an installation had before.
const BEFORE: usize = 5;

struct World {
    root: tempfile::TempDir,
    layout: Layout,
}

impl World {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a temporary directory");
        let home = root.path().join("home");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&home)
            .unwrap();
        let layout = layout(|name| (name == "HOME").then(|| home.display().to_string())).unwrap();
        Self { root, layout }
    }

    fn install(&self, commit: &str) -> Told<Version> {
        let source = |name: usize| {
            let path = self.root.path().join(format!("{name}-{commit}"));
            std::fs::write(&path, format!("{name} {commit}")).unwrap();
            (path, None)
        };
        let order = Order {
            commit: commit.to_owned(),
            at: 1_766_448_000,
            sources: std::array::from_fn(source),
            force: false,
        };
        install(&self.layout, &order)
    }

    fn targets(&self) -> Vec<PathBuf> {
        let targets = self.layout.targets();
        targets.into_iter().map(|target| target.path).collect()
    }

    /// What the installer of before left: five files and a manifest that
    /// names them.
    fn installed_before(commit: &str) -> Self {
        let world = Self::new();
        world.install(commit).result.unwrap();
        for added in &world.targets()[BEFORE..] {
            std::fs::remove_file(added).unwrap();
        }
        let path = world.layout.directory().join(MANIFEST);
        let mut manifest = parse(&std::fs::read(&path).unwrap()).unwrap();
        manifest.files.truncate(BEFORE);
        std::fs::write(&path, manifest.text()).unwrap();
        world
    }
}

fn gone(path: &Path) -> bool {
    path.symlink_metadata().is_err()
}

#[test]
fn an_installation_of_before_is_verified_and_removed() {
    let world = World::installed_before(ONE);
    let compared = verify(&world.layout).result.unwrap();
    assert!(compared.fits(), "{compared:?}");

    let removed = uninstall(&world.layout, false).result.unwrap();
    assert_eq!(removed.len(), BEFORE);
    assert!(world.targets().iter().all(|path| gone(path)));
}

/// Fails if an update looks in the old manifest for a file it does not
/// name, or keeps a version there is no way back to.
#[test]
fn an_update_adds_the_documents_and_keeps_no_version_before() {
    let world = World::installed_before(ONE);
    let told = world.install(TWO);
    assert!(told.result.is_ok(), "{told:?}");
    assert!(told
        .notes
        .iter()
        .any(|note| note.code == Code::PreviousNotKept));
    assert!(world.targets().iter().all(|path| path.is_file()));
    let compared = verify(&world.layout).result.unwrap();
    assert!(compared.fits(), "{compared:?}");
    assert_eq!(compared.previous, None);
    let back = roll_back(&world.layout, 5, false);
    assert_eq!(back.result.expect_err("no way back").code, Code::NoPrevious);
}

/// A document that somebody else put there is not replaced.
#[test]
fn an_update_does_not_take_a_foreign_file_in_a_new_place() {
    let world = World::installed_before(ONE);
    let notice = world.targets()[6].clone();
    std::fs::write(&notice, "mine").unwrap();
    let told = world.install(TWO);
    assert_eq!(told.result.expect_err("refused").code, Code::ForeignFile);
    assert_eq!(std::fs::read_to_string(&notice).unwrap(), "mine");
}
