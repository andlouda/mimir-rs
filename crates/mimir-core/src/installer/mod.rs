//! Installs Mimir for one user: the part of `ci/install-local.sh` that
//! touches files below the home (`docs/SPEC.md`, "Installation je Nutzer").
//!
//! The script decides what may be installed (a checked commit and the
//! programs built from it) and calls `mimir install-files` for the rest. A
//! shell cannot do that part without a gap between looking at a path and
//! using it; here every step starts at a directory that is held open (see
//! `way.rs`).
//!
//! What keeps it stable: every file is written beside its place and
//! renamed; a change is written down before it begins and is done with one
//! rename (`change.rs`); whatever cut a run off, the next one first puts the
//! old state back (`site.rs`). What keeps it safe: no link is followed below
//! the home, no directory is used that anybody else may write into, and
//! nothing that lies on the disk can name a file that is not one of
//! [`Layout::targets`].
//!
//! It says everything as a [`Message`]: a code and what it is about, never
//! a sentence.

mod change;
mod data;
#[cfg(test)]
mod data_tests;
#[cfg(test)]
mod installer_tests;
mod message;
mod site;
mod way;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub use data::{Data, Quiet};
pub use message::{Code, Message};

use crate::installed::{is_commit, is_sum, sha256_of, Layout, Manifest, Target, MANIFEST};
use change::{is_all_there, look_at, require_own, Change, Source};
use message::Said;
use site::{place_of, Site, CONTENT, PREVIOUS, TRANSACTION};
use way::{open_source, Directory};

/// What shall be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub commit: String,
    /// Seconds since the Unix epoch.
    pub at: u64,
    /// The files, in the order of [`Layout::targets`], each with the
    /// checksum it has to have if the script knows it: that of the build
    /// for the programs and for the licence texts of what they are made of.
    pub sources: [(PathBuf, Option<String>); 8],
    /// Whether installed files that were changed are replaced as well.
    pub force: bool,
}

/// What a run did, and what it noticed on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told<T> {
    pub result: Result<T, Message>,
    /// In the order they were noticed, also of a run that failed.
    pub notes: Vec<Message>,
}

impl<T> Told<T> {
    fn refused(message: Message) -> Self {
        Self {
            result: Err(message),
            notes: Vec::new(),
        }
    }
}

/// What is installed after a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub commit: String,
    /// Each file with its checksum.
    pub files: Vec<(PathBuf, String)>,
    /// The commit that was installed before; `None` if nothing was.
    pub before: Option<String>,
    /// Whether this very version was there already and nothing changed.
    pub already: bool,
}

/// What a comparison of the installation with its manifest found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    pub commit: String,
    /// One message for each thing looked at; [`Code::Fits`] is the only
    /// good one.
    pub lines: Vec<Message>,
    /// The commit of the version before, if there is one.
    pub previous: Option<String>,
}

impl Comparison {
    /// Whether all is as it was installed.
    pub fn fits(&self) -> bool {
        self.lines.iter().all(|line| line.code == Code::Fits)
    }
}

/// Whether a path is absolute and plain: no `.`, `..` or `//`, nothing that
/// would need escaping in the manifest or in the desktop entry.
fn is_plain(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    let odd = |character: char| character.is_control() || matches!(character, '"' | '\\');
    text.strip_prefix('/').is_some_and(|rest| {
        !text.contains(odd) && rest.split('/').all(|part| !matches!(part, "" | "." | ".."))
    })
}

/// The places of the installation in this environment, checked: both
/// directories plain, and the data inside the home.
pub fn layout(variable: impl Fn(&str) -> Option<String>) -> Result<Layout, Message> {
    // `/home/u/` is `/home/u`; one slash at the end is no reason to refuse.
    let trimmed = |name: &str| {
        let value = variable(name)?;
        let shorter = value
            .strip_suffix('/')
            .filter(|shorter| !shorter.is_empty());
        Some(shorter.map(str::to_owned).unwrap_or(value))
    };
    let layout = Layout::of(trimmed).ok_or_else(|| Message::of(Code::NoHome))?;
    for path in [&layout.home, &layout.data] {
        if !is_plain(path) {
            return Err(Message::about(Code::NotPlain, path));
        }
    }
    inside_home(&layout, &layout.data)?;
    Ok(layout)
}

fn inside_home(layout: &Layout, path: &Path) -> Said<()> {
    if !is_plain(path) {
        return Err(Message::about(Code::NotPlain, path));
    }
    if path == layout.home || !path.starts_with(&layout.home) {
        return Err(Message::about(Code::OutsideHome, path));
    }
    Ok(())
}

/// Looks at every place before anything is made: a run that is refused
/// leaves the home as it was.
fn survey(layout: &Layout) -> Said<()> {
    let home = Directory::home(&layout.home)?;
    home.find(&layout.directory())?;
    for target in layout.targets() {
        let (directory, name) = place_of(&target);
        if let Some(way) = home.find(directory)? {
            match way.open(name) {
                // A file that cannot be read is said where it matters.
                Err(problem) if problem.code != Code::NotAllowed => return Err(problem),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Does `work` with the installation locked and in one of its two states,
/// and leaves it in one of them.
fn at_site<T>(layout: &Layout, make: bool, work: impl FnOnce(&mut Site) -> Said<T>) -> Told<T> {
    let mut site = match Site::open(layout, make) {
        Ok(Some(site)) => site,
        Ok(None) => return Told::refused(Message::of(Code::NothingInstalled)),
        Err(problem) => return Told::refused(problem),
    };
    // Where an earlier change cannot be taken back, nothing else is done
    // and nothing is tidied: what is needed for it stays.
    let result = match site.settle() {
        Err(problem) => Err(problem),
        Ok(()) => {
            let result = work(&mut site);
            match site.settle() {
                Err(problem) if result.is_ok() => Err(problem),
                Err(problem) => {
                    site.notes.push(problem);
                    result
                }
                Ok(()) => {
                    if matches!(site.has_manifest(), Ok(false)) {
                        site.leave_nothing();
                    }
                    result
                }
            }
        }
    };
    Told {
        result,
        notes: std::mem::take(&mut site.notes),
    }
}

fn version(manifest: &Manifest, before: Option<&Manifest>, already: bool) -> Version {
    Version {
        commit: manifest.commit.clone(),
        files: manifest
            .files
            .iter()
            .map(|file| (file.path.clone(), file.sha256.clone()))
            .collect(),
        before: before.map(|before| before.commit.clone()),
        already,
    }
}

/// Installs what the order names, or brings an installation to it.
pub fn install(layout: &Layout, order: &Order) -> Told<Version> {
    if !is_commit(&order.commit) {
        return Told::refused(Message::of(Code::BadOrder));
    }
    let (files, sums) = match open_sources(order) {
        Ok(opened) => opened,
        Err(problem) => return Told::refused(problem),
    };
    if let Err(problem) = survey(layout) {
        return Told::refused(problem);
    }
    let manifest = Manifest::of(layout, &order.commit, order.at, &sums);
    at_site(layout, true, |site| {
        let old = site.manifest()?;
        let was = look_at(site)?;
        require_own(site, &was, old.as_ref(), &manifest, order.force)?;
        let same = old.as_ref().is_some_and(|old| old.commit == order.commit);
        if same && is_all_there(site, &was, &manifest) {
            return Ok(version(&manifest, old.as_ref(), true));
        }
        let source = Source::Files(files);
        Change::prepare(site, was, old.as_ref(), manifest.clone(), &source)?.carry_out(site)?;
        Ok(version(&manifest, old.as_ref(), false))
    })
}

/// Opens every file of the order and compares it with its checksum. The
/// files stay open: what was compared is what is copied.
fn open_sources(order: &Order) -> Said<(Vec<std::fs::File>, Vec<String>)> {
    let mut files = Vec::new();
    let mut sums = Vec::new();
    for (path, expected) in &order.sources {
        if !path.is_absolute() || expected.as_ref().is_some_and(|sum| !is_sum(sum)) {
            return Err(Message::about(Code::BadOrder, path));
        }
        let file = open_source(path)?;
        let sum = sha256_of(&file).map_err(|error| Message::system(&error, path))?;
        if expected.as_ref().is_some_and(|expected| *expected != sum) {
            return Err(Message::about(Code::SourceChanged, path));
        }
        files.push(file);
        sums.push(sum);
    }
    Ok((files, sums))
}

/// Changes to the version before; the installed one becomes the one before.
pub fn roll_back(layout: &Layout, at: u64, force: bool) -> Told<Version> {
    if let Err(problem) = survey(layout) {
        return Told::refused(problem);
    }
    at_site(layout, false, |site| {
        let old = site
            .manifest()?
            .ok_or_else(|| Message::of(Code::NothingInstalled))?;
        let previous = site
            .install
            .step(PREVIOUS)?
            .ok_or_else(|| Message::of(Code::NoPrevious))?;
        let mut manifest = site
            .manifest_in(&previous, Code::PreviousDamaged)?
            .ok_or_else(|| Message::about(Code::PreviousDamaged, &previous.path))?;
        // A change puts files in place and takes none away: there is no way
        // back to a version that had fewer.
        if manifest.files.len() != site.layout.targets().len() {
            return Err(Message::of(Code::NoPrevious));
        }
        manifest.installed_at = at;
        let was = look_at(site)?;
        require_own(site, &was, Some(&old), &manifest, force)?;
        let source = Source::Previous;
        Change::prepare(site, was, Some(&old), manifest.clone(), &source)?.carry_out(site)?;
        Ok(version(&manifest, Some(&old), false))
    })
}

/// Takes back a change that was cut off, if there is one.
pub fn tidy(layout: &Layout) -> Told<()> {
    at_site(layout, false, |_| Ok(()))
}

/// Compares the installation with its manifest. Changes nothing.
pub fn verify(layout: &Layout) -> Told<Comparison> {
    let compared = Site::open(layout, false)
        .and_then(|site| site.ok_or_else(|| Message::of(Code::NothingInstalled)))
        .and_then(|site| compare(&site));
    Told {
        result: compared,
        notes: Vec::new(),
    }
}

fn compare(site: &Site) -> Said<Comparison> {
    let mut lines = Vec::new();
    if site.install.has(TRANSACTION)? {
        lines.push(Message::of(Code::ChangeInterrupted));
    }
    let manifest = site
        .manifest()?
        .ok_or_else(|| Message::of(Code::NothingInstalled))?;
    for (target, file) in site.layout.targets().iter().zip(&manifest.files) {
        let (directory, name) = place_of(target);
        let seen = site.home.find(directory).and_then(|way| match way {
            Some(way) => way.look(name),
            None => Ok(None),
        });
        let seen = match seen {
            Ok(Some(seen)) => seen,
            Ok(None) => {
                lines.push(Message::about(Code::Missing, &target.path));
                continue;
            }
            Err(problem) => {
                lines.push(problem);
                continue;
            }
        };
        let compared = |code, found: &str, expected: &str| {
            Message::compared(code, &target.path, found, expected)
        };
        if seen.sha256 == file.sha256 {
            lines.push(compared(Code::Fits, &seen.sha256, &file.sha256));
        } else {
            lines.push(compared(Code::OtherContent, &seen.sha256, &file.sha256));
        }
        if seen.mode != target.mode {
            let mode = format!("{:04o}", seen.mode);
            lines.push(compared(Code::OtherRights, &mode, &file.mode));
        }
    }
    let previous = match compare_previous(site, &mut lines) {
        Ok(previous) => previous,
        Err(problem) => {
            lines.push(problem);
            None
        }
    };
    Ok(Comparison {
        commit: manifest.commit,
        lines,
        previous,
    })
}

/// Looks at the version before; its commit, if there is one.
fn compare_previous(site: &Site, lines: &mut Vec<Message>) -> Said<Option<String>> {
    let Some(previous) = site.install.step(PREVIOUS)? else {
        return Ok(None);
    };
    let manifest = site
        .manifest_in(&previous, Code::PreviousDamaged)?
        .ok_or_else(|| Message::about(Code::PreviousDamaged, &previous.path))?;
    let content = previous.step(CONTENT)?;
    for file in &manifest.files {
        let seen = match &content {
            Some(content) => content.look(file.sha256.as_ref()),
            None => Ok(None),
        };
        if !seen.is_ok_and(|seen| seen.is_some_and(|seen| seen.sha256 == file.sha256)) {
            lines.push(Message::about(Code::PreviousFileDamaged, &file.path));
        }
    }
    Ok(Some(manifest.commit))
}

/// Removes exactly the installed files, one message for each. A file that
/// was changed since stays unless `force` says otherwise. Where the way to
/// one of them is not sound, nothing is removed: without the manifest
/// nobody would know any more whose the rest is.
pub fn uninstall(layout: &Layout, force: bool) -> Told<Vec<Message>> {
    if let Err(problem) = survey(layout) {
        return Told::refused(problem);
    }
    at_site(layout, false, |site| {
        let manifest = site
            .manifest()?
            .ok_or_else(|| Message::of(Code::NothingInstalled))?;
        let mut done = Vec::new();
        for (target, file) in site.layout.targets().iter().zip(&manifest.files) {
            done.push(remove_target(site, target, &file.sha256, force)?);
        }
        site.install.remove_tree(PREVIOUS)?;
        // Last: until here another run can go on where this one stopped.
        site.install.remove(OsStr::new(MANIFEST))?;
        Ok(done)
    })
}

fn remove_target(site: &Site, target: &Target, sha256: &str, force: bool) -> Said<Message> {
    let (directory, name) = place_of(target);
    let gone = Message::about(Code::GoneBefore, &target.path);
    let Some(way) = site.home.find(directory)? else {
        return Ok(gone);
    };
    let fits = match way.look(name) {
        Ok(Some(seen)) => seen.sha256 == sha256,
        Ok(None) => return Ok(gone),
        // Its owner wants it gone, whatever is in it.
        Err(problem) if problem.code == Code::NotAllowed => false,
        Err(problem) => return Err(problem),
    };
    if !fits && !force {
        return Ok(Message::about(Code::ChangedStays, &target.path));
    }
    way.remove(name)?;
    way.sync()?;
    Ok(Message::about(Code::Removed, &target.path))
}
