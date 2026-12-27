//! A change of all installed files at once: an installation, an update or a
//! rollback. All of it happens or nothing.
//!
//! The steps are functions of their own, in this order:
//!
//! 1. [`Change::prepare`] writes the new files beside their places.
//! 2. [`Change::write_down`] keeps what is there now, with the journal, as
//!    `transaction`. From here on [`Site::settle`] brings the old state
//!    back, whatever ends the run.
//! 3. [`Change::put_in_place`], once for each file.
//! 4. [`Change::write_manifest`].
//! 5. [`Change::finish`] renames `transaction` to `previous`. With this one
//!    rename the change is done.
//!
//! A test stops between any two of them as a power cut would, by not
//! calling the next one: there is no switch for that in the program.

use std::ffi::{OsStr, OsString};
use std::fs::File;

use super::message::{Code, Message, Said};
use super::site::{
    is_once, journal_text, place_of, Entry, Site, CONTENT, DRAFT, FINISHED, JOURNAL, MANIFEST_MODE,
    MANIFEST_NEW, PREVIOUS, PREVIOUS_OLD, TRANSACTION,
};
use super::way::{random_name, Directory};
use crate::installed::{Manifest, Target, MANIFEST};

/// Where the new files come from.
#[derive(Debug)]
pub(super) enum Source {
    /// Open files, in the order of the targets.
    Files(Vec<File>),
    /// The version before.
    Previous,
}

/// A file as it is now: its checksum and its rights, if there is one.
pub(super) type Now = Option<(String, u32)>;

#[derive(Debug)]
pub(super) struct Change {
    targets: Vec<Target>,
    was: Vec<Now>,
    manifest: Manifest,
    /// The directories of the targets, held open since they were looked at.
    ways: Vec<Directory>,
    /// The names of the new files beside their places; `None` where nothing
    /// changes.
    beside: Vec<Option<OsString>>,
    /// Whether there was an installation.
    had: bool,
    /// Whether what was there is the whole installation of before, and so
    /// worth keeping as the version before.
    whole: bool,
    rollback: bool,
    /// Whether the installation of before had fewer files: then no version
    /// before stays, because there is no way back to one.
    fewer: bool,
}

/// Looks at every target.
pub(super) fn look_at(site: &Site) -> Said<Vec<Now>> {
    let mut found = Vec::new();
    for target in site.layout.targets() {
        let (directory, name) = place_of(&target);
        let seen = match site.home.find(directory)? {
            Some(way) => way.look(name)?,
            None => None,
        };
        found.push(seen.map(|seen| (seen.sha256, seen.mode)));
    }
    Ok(found)
}

/// Refuses where a file would be replaced that the installer did not put
/// there, unless it is the very same content, or that was changed since,
/// unless `force` says so.
pub(super) fn require_own(
    site: &Site,
    was: &[Now],
    old: Option<&Manifest>,
    new: &Manifest,
    force: bool,
) -> Said<()> {
    for (index, target) in site.layout.targets().iter().enumerate() {
        let Some((sum, _)) = &was[index] else {
            continue;
        };
        if *sum == new.files[index].sha256 {
            continue;
        }
        // Also a file that an older installation did not have is foreign.
        match old.and_then(|old| old.files.get(index)) {
            None => return Err(Message::about(Code::ForeignFile, &target.path)),
            Some(file) if *sum != file.sha256 && !force => {
                return Err(Message::about(Code::ChangedSince, &target.path))
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Whether every file is already what the manifest says.
pub(super) fn is_all_there(site: &Site, was: &[Now], manifest: &Manifest) -> bool {
    let targets = site.layout.targets();
    was.iter()
        .zip(&manifest.files)
        .zip(&targets)
        .all(|((was, file), target)| {
            was.as_ref()
                .is_some_and(|(sum, mode)| *sum == file.sha256 && *mode == target.mode)
        })
}

impl Change {
    /// Writes the new files beside their places.
    pub fn prepare(
        site: &Site,
        was: Vec<Now>,
        old: Option<&Manifest>,
        manifest: Manifest,
        source: &Source,
    ) -> Said<Self> {
        let fewer = old.is_some_and(|old| old.files.len() != was.len());
        let whole = !fewer
            && old.is_some_and(|old| {
                was.iter()
                    .zip(&old.files)
                    .all(|(was, file)| was.as_ref().is_some_and(|(sum, _)| *sum == file.sha256))
            });
        let mut change = Self {
            targets: site.layout.targets().into(),
            was,
            manifest,
            ways: Vec::new(),
            beside: Vec::new(),
            had: old.is_some(),
            whole,
            rollback: matches!(source, Source::Previous),
            fewer,
        };
        for target in &change.targets {
            change.ways.push(site.way_to(target)?);
        }
        let sums: Vec<String> = change
            .manifest
            .files
            .iter()
            .map(|file| file.sha256.clone())
            .collect();
        for (index, target) in change.targets.iter().enumerate() {
            let sum = sums[index].as_str();
            let there = change.was[index]
                .as_ref()
                .is_some_and(|(was, mode)| was == sum && *mode == target.mode);
            if there {
                change.beside.push(None);
                continue;
            }
            let way = &change.ways[index];
            let name = site.name_beside(way)?;
            match source {
                Source::Files(files) => way
                    .copy_in(&files[index], &name, sum, target.mode)
                    .map_err(|problem| match problem.code {
                        Code::SourceChanged => Message::about(problem.code, &target.path),
                        _ => problem,
                    })?,
                Source::Previous => {
                    let missing = || Message::of(Code::PreviousDamaged);
                    let content = site
                        .install
                        .step(PREVIOUS)?
                        .ok_or_else(missing)?
                        .step(CONTENT)?
                        .ok_or_else(missing)?;
                    let share = is_once(sum, sums.iter().map(String::as_str));
                    way.take_in(&content, OsStr::new(sum), &name, (sum, target.mode), share)
                        .map_err(|problem| match problem.code {
                            Code::NoSpace | Code::NotAllowed | Code::ReadOnly => problem,
                            _ => missing(),
                        })?;
                }
            }
            way.sync()?;
            change.beside.push(Some(name));
        }
        Ok(change)
    }

    /// Keeps what is there now, whole and on the disk, before the first
    /// file changes.
    pub fn write_down(&self, site: &Site) -> Said<()> {
        let name =
            random_name(DRAFT).map_err(|error| Message::system(&error, &site.install.path))?;
        let (draft, _) = site.install.step_or_make(&name)?;
        if self.had {
            let seen = site
                .install
                .look(OsStr::new(MANIFEST))?
                .ok_or_else(|| Message::of(Code::NothingInstalled))?;
            let as_it_is = (seen.sha256.as_str(), MANIFEST_MODE);
            let name = OsStr::new(MANIFEST);
            draft.take_in(&site.install, name, name, as_it_is, true)?;
        }
        let (content, _) = draft.step_or_make(CONTENT)?;
        let mut entries = Vec::new();
        for (index, target) in self.targets.iter().enumerate() {
            let (_, name) = place_of(target);
            if let Some((sum, mode)) = &self.was[index] {
                // Two files with one content are kept once.
                if !content.has(sum)? {
                    let as_it_is = (sum.as_str(), *mode);
                    content.take_in(&self.ways[index], name, OsStr::new(sum), as_it_is, true)?;
                }
            }
            entries.push(Entry {
                was: self.was[index].clone(),
                new: self.manifest.files[index].sha256.clone(),
            });
        }
        content.sync()?;
        draft.write(JOURNAL, journal_text(&self.targets, &entries).as_bytes())?;
        draft.sync()?;
        site.install.rename(&name, OsStr::new(TRANSACTION))
    }

    /// Puts the new file of this target in its place.
    pub fn put_in_place(&self, index: usize) -> Said<()> {
        let Some(beside) = &self.beside[index] else {
            return Ok(());
        };
        let (_, name) = place_of(&self.targets[index]);
        self.ways[index].rename(beside, name)
    }

    /// Whether the way to every file still leads to the directory it was
    /// put into. If not, the file is somewhere else than the manifest would
    /// say, and the change is taken back.
    pub fn check_ways(&self, site: &Site) -> Said<()> {
        for (target, way) in self.targets.iter().zip(&self.ways) {
            let same = match site.home.find(place_of(target).0)? {
                Some(now) => now.is_same(way)?,
                None => false,
            };
            if !same {
                return Err(Message::about(Code::WayChanged, &way.path));
            }
        }
        Ok(())
    }

    pub fn write_manifest(&self, site: &Site) -> Said<()> {
        site.install
            .write(MANIFEST_NEW, self.manifest.text().as_bytes())?;
        site.install
            .rename(OsStr::new(MANIFEST_NEW), OsStr::new(MANIFEST))
    }

    /// Makes the change count. What fails after its one rename takes
    /// nothing back: the next [`Site::settle`] tidies.
    pub fn finish(&self, site: &mut Site) -> Said<()> {
        let to = if self.whole {
            if site.install.has(PREVIOUS)? {
                site.install
                    .rename(OsStr::new(PREVIOUS), OsStr::new(PREVIOUS_OLD))?;
            }
            PREVIOUS
        } else {
            FINISHED
        };
        let renamed = site.install.rename(OsStr::new(TRANSACTION), OsStr::new(to));
        if let Err(problem) = renamed {
            if site.install.has(TRANSACTION)? {
                return Err(problem);
            }
        }
        if !self.whole {
            if self.had {
                site.notes.push(Message::of(Code::PreviousNotKept));
            }
            if self.rollback || self.fewer {
                // The copy is the version that is installed now. Where it
                // does not go, it is a whole version all the same.
                let _ = site.install.remove_tree(PREVIOUS);
            }
        }
        Ok(())
    }

    /// The whole change, once it is prepared.
    pub fn carry_out(&self, site: &mut Site) -> Said<()> {
        self.write_down(site)?;
        for index in 0..self.targets.len() {
            self.put_in_place(index)?;
        }
        self.check_ways(site)?;
        self.write_manifest(site)?;
        self.finish(site)
    }
}
