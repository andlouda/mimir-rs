//! Tests of the installer on a made-up home below a temporary directory.
//!
//! A change is made of steps that are functions of their own
//! ([`super::change`]). A power cut is a run that stopped between two of
//! them: the test calls the steps up to there and drops everything. What
//! somebody does between two steps is done here between two steps. Neither
//! needs a switch in the installer.

use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::change::{look_at, Change, Source};
use super::data::names_a_socket_below;
use super::site::{
    own_directories, read_journal, Entry, Site, BESIDE, JOURNAL, PREVIOUS, PREVIOUS_OLD,
    TRANSACTION,
};
use super::*;
use crate::installed::MANIFEST;
use crate::run_lock::RunLock;

const ONE: &str = "1111111111111111111111111111111111111111";
const TWO: &str = "2222222222222222222222222222222222222222";
const THREE: &str = "3333333333333333333333333333333333333333";

struct World {
    root: tempfile::TempDir,
    layout: Layout,
}

fn text_of(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|_| "-".to_owned())
}

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn mode_of(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().mode() & 0o7777
}

/// Makes a directory and what is missing above it, for the user alone:
/// the umask of the test run may let the group write.
fn make_directory(path: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap();
}

impl World {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a temporary directory");
        let home = root.path().join("home");
        make_directory(&home);
        make_directory(&root.path().join("run"));
        let layout = layout(|name| (name == "HOME").then(|| home.display().to_string())).unwrap();
        Self { root, layout }
    }

    /// An order for a version whose files all hold its commit.
    fn order(&self, commit: &str) -> Order {
        let source = |name: &str| {
            let path = self.root.path().join(format!("{name}-{commit}"));
            std::fs::write(&path, format!("{name} {commit}")).unwrap();
            (path, None)
        };
        Order {
            commit: commit.to_owned(),
            at: 1_766_448_000,
            sources: ["mimir", "hook", "entry", "icon", "about", "l", "n", "t"].map(source),
            force: false,
        }
    }

    fn install(&self, commit: &str) -> Told<Version> {
        install(&self.layout, &self.order(commit))
    }

    fn installed(&self, commit: &str) {
        let told = self.install(commit);
        assert!(told.result.is_ok(), "{told:?}");
    }

    fn target(&self, index: usize) -> PathBuf {
        self.layout.targets()[index].path.clone()
    }

    fn own(&self, name: &str) -> PathBuf {
        self.layout.directory().join(name)
    }

    /// Whether this version is installed whole and nothing else is there.
    fn assert_whole(&self, commit: &str, what: &str) {
        let compared = verify(&self.layout).result;
        let compared = compared.unwrap_or_else(|problem| panic!("{what}: {problem:?}"));
        assert!(compared.fits(), "{what}: {compared:?}");
        assert_eq!(compared.commit, commit, "{what}");
        assert_eq!(
            text_of(&self.target(0)),
            format!("mimir {commit}"),
            "{what}"
        );
        assert_eq!(self.leftovers(), Vec::<String>::new(), "{what}");
    }

    /// The files in the home that belong to no version.
    fn leftovers(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut waiting = vec![self.layout.home.clone()];
        while let Some(next) = waiting.pop() {
            for entry in std::fs::read_dir(next).unwrap().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let left = name.starts_with(BESIDE)
                    || name.starts_with("draft.")
                    || name.ends_with(".new")
                    || [TRANSACTION, PREVIOUS_OLD, "finished"].contains(&name.as_str());
                if left {
                    found.push(name);
                }
                if entry.file_type().unwrap().is_dir() {
                    waiting.push(entry.path());
                }
            }
        }
        found
    }

    /// The change to this version, prepared, with the installation locked.
    fn prepared(&self, commit: &str) -> (Site, Change) {
        let (files, sums) = open_sources(&self.order(commit)).unwrap();
        let mut site = Site::open(&self.layout, true).unwrap().unwrap();
        site.settle().unwrap();
        let old = site.manifest().unwrap();
        let was = look_at(&site).unwrap();
        let manifest = Manifest::of(&self.layout, commit, 1, &sums);
        let source = Source::Files(files);
        let change = Change::prepare(&site, was, old.as_ref(), manifest, &source).unwrap();
        (site, change)
    }
}

/// The steps after the preparation: writing down, eight files, the manifest.
const STEPS: usize = 10;

/// Does the first `count` steps of a change.
fn do_steps(site: &Site, change: &Change, count: usize) {
    for step in 0..count {
        match step {
            0 => change.write_down(site).unwrap(),
            1..=8 => change.put_in_place(step - 1).unwrap(),
            _ => change.write_manifest(site).unwrap(),
        }
    }
}

fn code<T: std::fmt::Debug>(told: &Told<T>) -> Code {
    told.result.as_ref().expect_err("it was refused").code
}

#[test]
fn an_installation_an_update_and_the_way_back() {
    let world = World::new();
    world.installed(ONE);
    world.assert_whole(ONE, "installed");
    assert_eq!(mode_of(&world.layout.directory()), 0o700);
    for target in world.layout.targets() {
        assert_eq!(mode_of(&target.path), target.mode);
    }
    let again = world.install(ONE).result.unwrap();
    assert!(again.already);

    world.installed(TWO);
    world.assert_whole(TWO, "updated");
    let back = roll_back(&world.layout, 5, false).result.unwrap();
    assert_eq!(back.before.as_deref(), Some(TWO));
    world.assert_whole(ONE, "back");
    roll_back(&world.layout, 6, false).result.unwrap();
    world.assert_whole(TWO, "and forward");

    let removed = uninstall(&world.layout, false).result.unwrap();
    assert!(removed.iter().all(|line| line.code == Code::Removed));
    // Every directory it made is gone again.
    assert_eq!(std::fs::read_dir(&world.layout.home).unwrap().count(), 0);
    assert_eq!(code(&verify(&world.layout)), Code::NothingInstalled);
}

/// Fails if a step is done before what it needs is on the disk, or if
/// [`Site::settle`] does not undo it: cut off after each of the steps, the
/// next run finds the version of before, whole.
#[test]
fn a_change_that_is_cut_off_at_any_step_is_taken_back() {
    for cut in 0..=STEPS {
        for with_previous in [false, true] {
            let what = format!("cut after {cut} steps, a version before: {with_previous}");
            let world = World::new();
            if with_previous {
                world.installed(THREE);
            }
            world.installed(ONE);
            {
                let (site, change) = world.prepared(TWO);
                do_steps(&site, &change, cut);
            }
            // Verifying changes nothing, and says that a change was cut off.
            let compared = verify(&world.layout).result.unwrap();
            let interrupted = compared
                .lines
                .iter()
                .any(|line| line.code == Code::ChangeInterrupted);
            assert_eq!(interrupted, cut > 0, "{what}");

            let told = tidy(&world.layout);
            assert!(told.result.is_ok(), "{what}: {told:?}");
            assert_eq!(told.notes.len(), usize::from(cut > 0), "{what}: {told:?}");
            world.assert_whole(ONE, &what);
            let previous = verify(&world.layout).result.unwrap().previous;
            assert_eq!(previous.is_some(), with_previous, "{what}");
            world.installed(TWO);
            world.assert_whole(TWO, &what);
        }
    }
}

/// The last step has two renames when there is a version before. Fails if
/// the version before is lost between them.
#[test]
fn a_cut_between_the_two_renames_of_the_end_keeps_both_versions() {
    let world = World::new();
    world.installed(THREE);
    world.installed(ONE);
    {
        let (site, change) = world.prepared(TWO);
        do_steps(&site, &change, STEPS);
        std::fs::rename(world.own(PREVIOUS), world.own(PREVIOUS_OLD)).unwrap();
    }
    tidy(&world.layout).result.unwrap();
    world.assert_whole(ONE, "taken back");
    let previous = verify(&world.layout).result.unwrap().previous;
    assert_eq!(previous.as_deref(), Some(THREE));

    // Cut off after both: the change is done, and only tidying is left.
    let (mut site, change) = world.prepared(TWO);
    do_steps(&site, &change, STEPS);
    change.finish(&mut site).unwrap();
    drop(site);
    assert!(world.own(PREVIOUS_OLD).exists());
    tidy(&world.layout).result.unwrap();
    world.assert_whole(TWO, "done");
    let previous = verify(&world.layout).result.unwrap().previous;
    assert_eq!(previous.as_deref(), Some(ONE));
}

/// Fails if taking back is not something that can itself be cut off.
#[test]
fn taking_back_can_be_cut_off_and_done_again() {
    let world = World::new();
    world.installed(ONE);
    {
        let (site, change) = world.prepared(TWO);
        do_steps(&site, &change, STEPS);
    }
    // As far as a run came that put two files and the manifest back.
    for index in [0, 1] {
        let sum = sha256_of(format!("{} {ONE}", ["mimir", "hook"][index]).as_bytes()).unwrap();
        let content = world.own(TRANSACTION).join("content").join(sum);
        std::fs::remove_file(world.target(index)).unwrap();
        std::fs::hard_link(content, world.target(index)).unwrap();
    }
    std::fs::remove_file(world.own(MANIFEST)).unwrap();
    std::fs::hard_link(world.own(TRANSACTION).join(MANIFEST), world.own(MANIFEST)).unwrap();
    tidy(&world.layout).result.unwrap();
    world.assert_whole(ONE, "taken back in two runs");
}

/// Fails if the old files are copied to be put back or to be kept: a copy
/// needs room, and a full disk is what cuts an installation off (finding
/// R29 of the seventh review). The very same file is there again.
#[test]
fn nothing_is_copied_to_come_back() {
    let world = World::new();
    world.installed(ONE);
    let inode = |index: usize| std::fs::metadata(world.target(index)).unwrap().ino();
    let before: Vec<u64> = (0..8).map(inode).collect();
    {
        let (site, change) = world.prepared(TWO);
        do_steps(&site, &change, STEPS);
    }
    tidy(&world.layout).result.unwrap();
    assert_eq!((0..8).map(inode).collect::<Vec<_>>(), before);

    world.installed(TWO);
    let second: Vec<u64> = (0..8).map(inode).collect();
    roll_back(&world.layout, 5, false).result.unwrap();
    assert_eq!((0..8).map(inode).collect::<Vec<_>>(), before);
    roll_back(&world.layout, 6, false).result.unwrap();
    assert_eq!((0..8).map(inode).collect::<Vec<_>>(), second);
}

/// Two files with the same content must not become one file with two names:
/// a change of one would change the other.
#[test]
fn files_with_the_same_content_stay_two_files() {
    let world = World::new();
    let mut order = world.order(ONE);
    order.sources[1] = order.sources[0].clone();
    install(&world.layout, &order).result.unwrap();
    world.installed(TWO);
    roll_back(&world.layout, 5, false).result.unwrap();
    let inode = |index: usize| std::fs::metadata(world.target(index)).unwrap().ino();
    assert_ne!(inode(0), inode(1));
    assert_eq!(text_of(&world.target(1)), format!("mimir {ONE}"));
}

/// Fails if a directory is used by its path after it was looked at: with
/// the way to the menu entries swapped for a link to the autostart, the
/// entry would land there (finding R14 of the seventh review).
#[test]
fn a_directory_that_is_swapped_for_a_link_gets_no_file_where_the_link_leads() {
    let world = World::new();
    world.installed(ONE);
    let autostart = world.layout.home.join(".config/autostart");
    make_directory(&autostart);
    let applications = world.layout.data.join("applications");
    let aside = world.layout.data.join("applications-aside");
    for after in 0..=3 {
        let (mut site, change) = world.prepared(TWO);
        do_steps(&site, &change, after);
        std::fs::rename(&applications, &aside).unwrap();
        symlink(&autostart, &applications).unwrap();
        for index in after.saturating_sub(1)..8 {
            if after == 0 && index == 0 {
                change.write_down(&site).unwrap();
            }
            change.put_in_place(index).unwrap();
        }
        // The change does not count: a file is not where it should be.
        let refused = change.check_ways(&site).unwrap_err();
        assert_eq!(refused.code, Code::IsALink, "after {after} steps");
        // Nor can all of it be put back while the link is there.
        assert_eq!(site.settle().unwrap_err().code, Code::NotPutBack);
        drop(site);
        assert_eq!(std::fs::read_dir(&autostart).unwrap().count(), 0);

        std::fs::remove_file(&applications).unwrap();
        std::fs::rename(&aside, &applications).unwrap();
        tidy(&world.layout).result.unwrap();
        world.assert_whole(ONE, "the link is gone");
    }
}

/// Another directory in the place is no better than a link.
#[test]
fn a_directory_that_is_swapped_for_another_is_noticed() {
    let world = World::new();
    world.installed(ONE);
    let (site, change) = world.prepared(TWO);
    do_steps(&site, &change, STEPS - 1);
    let applications = world.layout.data.join("applications");
    std::fs::rename(&applications, world.layout.data.join("aside")).unwrap();
    make_directory(&applications);
    assert_eq!(change.check_ways(&site).unwrap_err().code, Code::WayChanged);
}

/// Fails if the installed file is not compared with the checksum that was
/// taken from the open source: its content changes after it was opened.
#[test]
fn a_source_that_changes_after_it_was_looked_at_is_not_installed() {
    let world = World::new();
    let order = world.order(ONE);
    let (files, sums) = open_sources(&order).unwrap();
    std::fs::write(&order.sources[1].0, "something else").unwrap();
    let mut site = Site::open(&world.layout, true).unwrap().unwrap();
    let was = look_at(&site).unwrap();
    let manifest = Manifest::of(&world.layout, ONE, 1, &sums);
    let refused = Change::prepare(&site, was, None, manifest, &Source::Files(files)).unwrap_err();
    assert_eq!(refused.code, Code::SourceChanged);
    assert_eq!(Path::new(&refused.what), world.target(1));
    site.settle().unwrap();
    site.leave_nothing();
    drop(site);
    assert_eq!(std::fs::read_dir(&world.layout.home).unwrap().count(), 0);
    // Nor a program that has not the checksum of its build.
    let mut order = world.order(ONE);
    order.sources[0].1 = Some("0".repeat(64));
    assert_eq!(code(&install(&world.layout, &order)), Code::SourceChanged);
}

/// Every directory on the way, for everybody who is not the user. Fails if
/// one of them is only warned about (finding R14 of the seventh review).
#[test]
fn a_directory_that_others_may_write_into_is_refused() {
    for part in [
        "",
        ".local",
        ".local/bin",
        ".local/share",
        ".local/share/icons",
    ] {
        for mode in [0o770, 0o707, 0o1777] {
            let world = World::new();
            let directory = if part.is_empty() {
                world.layout.home.clone()
            } else {
                world.layout.home.join(part)
            };
            make_directory(&directory);
            set_mode(&directory, mode);
            let told = world.install(ONE);
            assert_eq!(code(&told), Code::OthersMayWrite, "{part} {mode:o}");
            let message = told.result.unwrap_err();
            assert_eq!(Path::new(&message.what), directory);
            assert!(
                !world.layout.directory().exists(),
                "{part}: something was made"
            );
        }
    }
}

/// An access list as the kernel takes it: the user, one named user who may
/// write, the group, the mask, the others. Fails if only the bits of the
/// owning group were looked at and not those of the mask.
#[test]
fn a_right_to_write_in_an_access_list_is_refused() {
    use rustix::io::Errno;

    let world = World::new();
    let programs = world.layout.home.join(".local/bin");
    make_directory(&programs);
    let no_id = u32::MAX;
    let mut list = 2_u32.to_le_bytes().to_vec();
    for (tag, rights, id) in [
        (0x01_u16, 7_u16, no_id),
        (0x02, 7, 65_534),
        (0x04, 5, no_id),
        (0x10, 7, no_id),
        (0x20, 5, no_id),
    ] {
        list.extend(tag.to_le_bytes());
        list.extend(rights.to_le_bytes());
        list.extend(id.to_le_bytes());
    }
    let set = rustix::fs::setxattr(
        &programs,
        "system.posix_acl_access",
        &list,
        rustix::fs::XattrFlags::empty(),
    );
    match set {
        Ok(()) => {}
        Err(Errno::OPNOTSUPP) => {
            mimir_testkit::skip("the temporary directory has no access lists");
            return;
        }
        Err(errno) => panic!("the access list was not set: {errno}"),
    }
    assert_eq!(code(&world.install(ONE)), Code::OthersMayWrite);
    // What the message tells the user to do is enough.
    set_mode(&programs, 0o755);
    world.installed(ONE);
}

#[test]
fn a_link_on_the_way_is_refused_and_nothing_is_made() {
    for part in [
        ".local",
        ".local/bin",
        ".local/share",
        ".local/share/metainfo",
    ] {
        let world = World::new();
        let elsewhere = world.root.path().join("elsewhere");
        make_directory(&elsewhere);
        let link = world.layout.home.join(part);
        make_directory(link.parent().unwrap());
        symlink(&elsewhere, &link).unwrap();
        assert_eq!(code(&world.install(ONE)), Code::IsALink, "{part}");
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0, "{part}");
    }
}

/// Files that lie in the directory of the installer are of somebody who may
/// write as the user, or of a run that was cut off. Fails if one of them is
/// believed (finding R29 of the seventh review).
#[test]
fn a_journal_is_taken_only_in_its_form() {
    let world = World::new();
    let targets = world.layout.targets();
    let sum = "a".repeat(64);
    let line = |was: &str, mode: &str, new: &str, path: &Path| {
        format!("{was}\t{mode}\t{new}\t{}\n", path.display())
    };
    let journal = |first: String| {
        let rest = targets[1..].iter();
        let rest: String = rest
            .map(|target| line("-", "-", &sum, &target.path))
            .collect();
        read_journal((first + &rest).as_bytes(), &targets)
    };
    let own = &targets[0].path;
    let read = journal(line(&sum, "0755", &sum, own)).expect("the right form is taken");
    let first = Entry {
        was: Some((sum.clone(), 0o755)),
        new: sum.clone(),
    };
    assert_eq!(read[0], first);
    assert_eq!(read[1].was, None);
    // A right for others is not given again.
    let read = journal(line(&sum, "0777", &sum, own)).unwrap();
    assert_eq!(read[0], first);

    for (what, first) in [
        (
            "a program that gets the rights of its owner",
            line(&sum, "4755", &sum, own),
        ),
        ("a sticky one", line(&sum, "1755", &sum, own)),
        ("rights that are none", line(&sum, "0799", &sum, own)),
        (
            "a checksum that leads elsewhere",
            line("../../x", "0755", &sum, own),
        ),
        ("rights without a file", line("-", "0755", &sum, own)),
        ("a file without rights", line(&sum, "-", &sum, own)),
        (
            "another path",
            line(&sum, "0755", &sum, Path::new("/etc/passwd")),
        ),
        ("a line less", String::new()),
        ("a line more", line(&sum, "0755", &sum, own).repeat(2)),
    ] {
        assert_eq!(journal(first), None, "{what} was taken");
    }
}

/// A damaged journal changes nothing and is not thrown away.
#[test]
fn a_change_with_a_damaged_journal_is_left_alone() {
    let world = World::new();
    world.installed(ONE);
    {
        let (site, change) = world.prepared(TWO);
        do_steps(&site, &change, 3);
    }
    let journal = world.own(TRANSACTION).join(JOURNAL);
    let good = text_of(&journal);
    std::fs::write(&journal, good.replace("0755", "4755")).unwrap();
    for told in [tidy(&world.layout), {
        let told = world.install(TWO);
        Told {
            result: told.result.map(|_| ()),
            notes: told.notes,
        }
    }] {
        assert_eq!(code(&told), Code::JournalDamaged);
    }
    assert_eq!(text_of(&world.target(0)), format!("mimir {TWO}"));
    std::fs::write(&journal, good).unwrap();
    tidy(&world.layout).result.unwrap();
    world.assert_whole(ONE, "with the right journal");
}

#[test]
fn a_forged_manifest_or_version_before_is_refused() {
    let world = World::new();
    world.installed(ONE);
    world.installed(TWO);
    let private = world.layout.home.join("private");
    std::fs::write(&private, "mine").unwrap();
    let forge = |file: &Path, from: &str, to: &str| {
        let good = text_of(file);
        let bad = good.replace(from, to);
        assert_ne!(good, bad);
        std::fs::write(file, bad).unwrap();
        good
    };
    let hook = world.target(1).display().to_string();
    let mine = private.display().to_string();
    for (from, to) in [
        (hook.as_str(), mine.as_str()),
        ("\"0755\"", "\"4755\""),
        // Right as JSON, but not as it is written.
        ("  \"version\"", " \"version\""),
    ] {
        let good = forge(&world.own(MANIFEST), from, to);
        assert_eq!(code(&uninstall(&world.layout, true)), Code::ManifestDamaged);
        std::fs::write(world.own(MANIFEST), good).unwrap();

        let before = world.own(PREVIOUS).join(MANIFEST);
        let good = forge(&before, from, to);
        let told = roll_back(&world.layout, 5, true);
        assert_eq!(code(&told), Code::PreviousDamaged);
        std::fs::write(&before, good).unwrap();
    }
    // The content of the version before was changed.
    for entry in std::fs::read_dir(world.own(PREVIOUS).join("content")).unwrap() {
        std::fs::write(entry.unwrap().path(), "forged").unwrap();
    }
    assert_eq!(
        code(&roll_back(&world.layout, 5, true)),
        Code::PreviousDamaged
    );
    assert_eq!(text_of(&private), "mine");
    assert_eq!(text_of(&world.target(0)), format!("mimir {TWO}"));
}

/// Fails if a line of the note is believed: an empty directory of the user
/// would go when Mimir is removed.
#[test]
fn only_directories_on_the_way_to_the_files_are_taken_away() {
    let world = World::new();
    world.installed(ONE);
    let mine = world.layout.home.join("empty-and-mine");
    make_directory(&mine);
    let created = world.own("created");
    let lines = format!("{}{}\n", text_of(&created), mine.display());
    std::fs::write(&created, lines).unwrap();
    uninstall(&world.layout, false).result.unwrap();
    assert!(mine.is_dir());
    assert!(!world.layout.home.join(".local").exists());
    let own = own_directories(&world.layout);
    assert!(own.iter().all(|one| one.starts_with(&world.layout.home)));
    assert!(!own.contains(&world.layout.home));
}

#[test]
fn files_that_are_not_of_this_installation_stay() {
    let world = World::new();
    make_directory(world.target(0).parent().unwrap());
    std::fs::write(world.target(0), "mine").unwrap();
    let mut order = world.order(ONE);
    order.force = true;
    assert_eq!(code(&install(&world.layout, &order)), Code::ForeignFile);
    std::fs::remove_file(world.target(0)).unwrap();

    world.installed(ONE);
    std::fs::write(world.target(0), "changed").unwrap();
    assert_eq!(code(&world.install(TWO)), Code::ChangedSince);
    assert_eq!(text_of(&world.target(0)), "changed");
    let lines = uninstall(&world.layout, false).result.unwrap();
    assert_eq!(lines[0].code, Code::ChangedStays);
    assert_eq!(text_of(&world.target(0)), "changed");
}

#[test]
fn a_second_run_at_the_same_time_is_refused() {
    let world = World::new();
    world.installed(ONE);
    let first = Site::open(&world.layout, false).unwrap().unwrap();
    assert_eq!(code(&world.install(TWO)), Code::AnotherRun);
    assert_eq!(code(&verify(&world.layout)), Code::AnotherRun);
    drop(first);
    world.installed(TWO);
}

#[test]
fn places_that_are_not_plain_or_not_in_the_home_are_refused() {
    let places = |home: &str, data: Option<&str>| {
        let found = layout(|name| match name {
            "HOME" => Some(home.to_owned()),
            "XDG_DATA_HOME" => data.map(str::to_owned),
            _ => None,
        });
        found.map(|_| ()).map_err(|problem| problem.code)
    };
    assert_eq!(places("/h/", Some("/h/data/")), Ok(()));
    assert_eq!(places("/h", Some("relative")), Ok(()));
    assert_eq!(places("h", None), Err(Code::NoHome));
    for home in ["/", "/h/../x", "/h//x", "/h/./x", "/h\nx", "/h\"x", "/h\\x"] {
        assert_eq!(places(home, None), Err(Code::NotPlain), "{home:?}");
    }
    assert_eq!(places("/h", Some("/d")), Err(Code::OutsideHome));
    assert_eq!(places("/h", Some("/hh")), Err(Code::OutsideHome));
    assert_eq!(places("/h", Some("/h/../d")), Err(Code::NotPlain));
}

// --- The data ---------------------------------------------------------------

impl World {
    /// Makes the data of the production instance and of another one.
    fn with_data(&self) -> Vec<PathBuf> {
        let mimir = crate::instance::Instance::PRODUCTION;
        let variable = |name: &str| self.variable(name);
        let state = mimir.state(variable).unwrap();
        let mine = [
            mimir.data(variable).unwrap(),
            mimir.vault(variable).unwrap(),
            state,
        ];
        let other = crate::instance::Instance::named("dev").unwrap();
        for directory in mine.iter().chain([&other.data(variable).unwrap()]) {
            make_directory(&directory.join("inner"));
            std::fs::write(directory.join("inner/entry"), "data").unwrap();
        }
        mine.into()
    }

    fn variable(&self, name: &str) -> Option<String> {
        match name {
            "HOME" => Some(self.layout.home.display().to_string()),
            "XDG_RUNTIME_DIR" => Some(self.root.path().join("run").display().to_string()),
            "TMUX_TMPDIR" => Some(self.root.path().join("tmux").display().to_string()),
            _ => None,
        }
    }
}

#[test]
fn the_data_goes_whole_and_the_data_of_another_instance_stays() {
    let world = World::new();
    let mine = world.with_data();
    // A link in the data goes, and what it leads to stays.
    let outside = world.layout.home.join("outside");
    make_directory(&outside);
    std::fs::write(outside.join("file"), "mine").unwrap();
    symlink(&outside, mine[0].join("link")).unwrap();

    let data = Data::find(&world.layout, |name| world.variable(name)).unwrap();
    assert_eq!(data.directories, mine, "the state comes last");
    let quiet = data.quiet().unwrap();
    let (removed, result) = data.remove(&quiet);
    assert_eq!(result, Ok(()));
    assert_eq!(removed, mine);
    assert!(mine.iter().all(|directory| !directory.exists()));
    let other = crate::instance::Instance::named("dev").unwrap();
    let other = other.data(|name: &str| world.variable(name)).unwrap();
    assert_eq!(text_of(&other.join("inner/entry")), "data");
    assert_eq!(text_of(&outside.join("file")), "mine");
}

/// The numbers of what the record left out lie beside its directory, not in it.
/// Fails if `Data` goes by its directories alone, or if it takes a file of
/// another instance or of a name that only begins the same.
#[test]
fn the_files_beside_the_record_go_with_the_data_and_no_other_does() {
    let world = World::new();
    let variable = |name: &str| world.variable(name);
    let mimir = crate::instance::Instance::PRODUCTION;
    let notes = |instance: &crate::instance::Instance| {
        crate::record::kept_notes::place(&instance.record(variable).unwrap())
    };
    let mine = notes(&mimir);
    let above = mine.parent().unwrap();
    make_directory(above);
    let beside = |more: &str| PathBuf::from(format!("{}{more}", mine.display()));
    let ours = [mine.clone(), beside(".1a2b")];
    let others = [
        notes(&crate::instance::Instance::named("dev").unwrap()),
        beside("-of-mine"),
    ];
    for file in ours.iter().chain(&others) {
        std::fs::write(file, "numbers").unwrap();
    }
    // Found also where no directory of Mimir's is left.
    let data = Data::find(&world.layout, variable).unwrap();
    assert!(data.places().eq(ours.iter()), "{data:?}");
    let quiet = data.quiet().unwrap();
    let (removed, result) = data.remove(&quiet);
    assert_eq!((removed.as_slice(), result), (&ours[..], Ok(())));
    assert!(ours.iter().all(|file| !file.exists()));
    assert!(others.iter().all(|file| text_of(file) == "numbers"));
}

/// Fails if anything that cannot be told counts as "no Mimir runs" (finding
/// R16 of the seventh review).
#[test]
fn while_a_mimir_runs_or_may_run_no_data_is_removed() {
    let world = World::new();
    let mine = world.with_data();
    // Nobody says where a running Mimir would have its sockets.
    let unknown = Data::find(&world.layout, |name| {
        world.variable(name).filter(|_| name != "XDG_RUNTIME_DIR")
    });
    assert_eq!(unknown.unwrap_err().code, Code::CannotTellRunning);
    // Or names a place that is not of this user's login.
    for place in ["/", "/not/there", "relative"] {
        let foreign = Data::find(&world.layout, |name| match name {
            "XDG_RUNTIME_DIR" => Some(place.to_owned()),
            _ => world.variable(name),
        });
        assert_eq!(
            foreign.unwrap_err().code,
            Code::CannotTellRunning,
            "{place}"
        );
    }

    let data = Data::find(&world.layout, |name| world.variable(name)).unwrap();
    let running = RunLock::take(&mine[2], std::time::Duration::ZERO)
        .unwrap()
        .unwrap();
    assert_eq!(data.quiet().unwrap_err().code, Code::StillRunning);
    drop(running);
    // And while the data is being removed no Mimir becomes the first one.
    let quiet = data.quiet().unwrap();
    let second = RunLock::take(&mine[2], std::time::Duration::ZERO).unwrap();
    assert!(second.is_none());
    drop(quiet);

    // A lock that cannot be asked is no lock that is free.
    let lock = mine[2].join(crate::run_lock::LOCK_FILE);
    std::fs::remove_file(&lock).unwrap();
    symlink("/dev/null", &lock).unwrap();
    assert_eq!(data.quiet().unwrap_err().code, Code::CannotTellRunning);
    assert_eq!(text_of(&mine[1].join("inner/entry")), "data");
}

#[test]
fn a_socket_of_mimir_is_found_in_the_list_of_the_kernel() {
    let list = b"Num       RefCount Protocol Flags    Type St Inode Path\n\
        0000000000000000: 00000003 00000000 00000000 0001 03 14974679\n\
        0000000000000000: 00000002 00000000 00010000 0001 01 1 @/run/abstract\n\
        0000000000000000: 00000002 00000000 00010000 0001 01 2 /run/user/7/m/ssh/a b\n";
    let below = |directory: &str| names_a_socket_below(list, Path::new(directory));
    assert!(below("/run/user/7/m"));
    assert!(!below("/run/user/7/m-dev"));
    assert!(!below("/run/user/7/m/s"));
    assert!(!below("/run/abstract"));
}

#[test]
fn a_lock_that_was_made_only_to_ask_leaves_nothing() {
    let world = World::new();
    let data = Data::find(&world.layout, |name| world.variable(name)).unwrap();
    assert!(data.directories.is_empty());
    drop(data.quiet().unwrap());
    assert_eq!(std::fs::read_dir(&world.layout.home).unwrap().count(), 0);
}
