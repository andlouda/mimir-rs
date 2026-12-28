//! The directory of the installer and its state: the lock, the manifest,
//! the version before, and the file of a change that is under way.
//!
//! What lies there may be of a run that was cut off, or of somebody who
//! writes as the user. So nothing in it is believed: a manifest and a
//! journal are taken only in the exact form they are written in and only
//! with the files of [`Layout::targets`], rights only without a special bit
//! and without the right to write for others, and the note about made
//! directories only for directories on the way to those files (finding R29
//! of the seventh review).

use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::message::{Code, Message, Said};
use super::way::{random_name, Directory};
use crate::installed::{is_form, is_sum, parse, Layout, Manifest, Target, MANIFEST};
use crate::run_lock::{lock_by, START_WAIT};

/// A change that is under way, or was when a run was cut off.
pub(super) const TRANSACTION: &str = "transaction";
/// The version before.
pub(super) const PREVIOUS: &str = "previous";
/// The version before that, for the moment it is replaced.
pub(super) const PREVIOUS_OLD: &str = "previous.old";
/// What is only left to be removed.
pub(super) const FINISHED: &str = "finished";
/// A change that is being prepared: this and random digits.
pub(super) const DRAFT: &str = "draft.";
pub(super) const MANIFEST_NEW: &str = "manifest.new";
pub(super) const JOURNAL: &str = "journal";
/// The files of a version, each named by its checksum.
pub(super) const CONTENT: &str = "content";
/// The rights of the manifest: it is for the user alone.
pub(super) const MANIFEST_MODE: u32 = 0o600;
const LOCK: &str = "lock";
/// The directories the installer made.
const CREATED: &str = "created";
const CREATED_NEW: &str = "created.new";
/// A file beside its place that is not there yet: this and random digits.
pub(super) const BESIDE: &str = ".mimir-install.";

/// The rights of a file that is put back: never more than this. A file that
/// all could write to does not become so again.
const MOST_RIGHTS: u32 = 0o755;

/// The installation of one user, locked for this run.
#[derive(Debug)]
pub(super) struct Site {
    pub layout: Layout,
    pub home: Directory,
    pub install: Directory,
    pub notes: Vec<Message>,
    /// The directories this run made, also where it failed to note them.
    made: RefCell<Vec<PathBuf>>,
    _lock: File,
}

/// What a file was before a change, and what it becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    /// Its checksum and rights; `None` if there was none.
    pub was: Option<(String, u32)>,
    /// The checksum of the new file.
    pub new: String,
}

/// The directory of a target and its name in it.
pub(super) fn place_of(target: &Target) -> (&Path, &OsStr) {
    let directory = target.path.parent().unwrap_or(Path::new("/"));
    (directory, target.path.file_name().unwrap_or_default())
}

/// How often a checksum is among these: only a file whose content nobody
/// else has may share it with its copy.
pub(super) fn is_once<'a>(sum: &str, mut all: impl Iterator<Item = &'a str>) -> bool {
    all.by_ref().any(|one| one == sum) && !all.any(|one| one == sum)
}

/// The journal of a change: a line for each target.
pub(super) fn journal_text(targets: &[Target], entries: &[Entry]) -> String {
    let line = |(target, entry): (&Target, &Entry)| {
        let was = match &entry.was {
            Some((sum, mode)) => format!("{sum}\t{:04o}", mode & MOST_RIGHTS),
            None => "-\t-".to_owned(),
        };
        format!("{was}\t{}\t{}\n", entry.new, target.path.display())
    };
    targets.iter().zip(entries).map(line).collect()
}

/// Reads a journal; `None` unless every line has its form and names the
/// target of its place. A run of before the licence texts wrote fewer lines
/// ([`is_form`]).
pub(super) fn read_journal(bytes: &[u8], targets: &[Target]) -> Option<Vec<Entry>> {
    let text = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?;
    let lines: Vec<&str> = text.split('\n').collect();
    if !is_form(lines.len(), targets.len()) {
        return None;
    }
    let entry = |(line, target): (&str, &Target)| {
        let parts: Vec<&str> = line.split('\t').collect();
        let [was, mode, new, path] = parts[..] else {
            return None;
        };
        if Path::new(path) != target.path || !is_sum(new) {
            return None;
        }
        let was = match (was, mode) {
            ("-", "-") => None,
            (sum, mode) if is_sum(sum) => Some((sum.to_owned(), rights(mode)?)),
            _ => return None,
        };
        Some(Entry {
            was,
            new: new.to_owned(),
        })
    };
    lines.into_iter().zip(targets).map(entry).collect()
}

/// The rights in a journal: four octal digits without a special bit. The
/// installer of before 24 December 2026 wrote them as it found them, so
/// that a right for others is taken away and not refused.
fn rights(text: &str) -> Option<u32> {
    let plain = text.len() == 4 && text.bytes().all(|byte| matches!(byte, b'0'..=b'7'));
    let mode = plain.then(|| u32::from_str_radix(text, 8).ok())??;
    (mode & !0o777 == 0).then_some(mode & MOST_RIGHTS)
}

/// The directories between the home and what is installed: the only ones
/// the installer makes, and so the only ones it removes. The deepest first.
pub(super) fn own_directories(layout: &Layout) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let targets = layout.targets();
    let starts = targets
        .iter()
        .map(|target| place_of(target).0.to_owned())
        .chain([layout.directory()]);
    for start in starts {
        for directory in start.ancestors() {
            if directory == layout.home || !directory.starts_with(&layout.home) {
                break;
            }
            if !found.iter().any(|known| known == directory) {
                found.push(directory.to_owned());
            }
        }
    }
    found.sort_by_key(|directory| std::cmp::Reverse(directory.components().count()));
    found
}

impl Site {
    /// Opens the directory of the installer and takes its lock. `None` if
    /// there is no such directory and `make` does not say to make it.
    pub fn open(layout: &Layout, make: bool) -> Said<Option<Self>> {
        let home = Directory::home(&layout.home)?;
        let place = layout.directory();
        let mut made = Vec::new();
        let install = if make {
            match home.make_way(&place, &mut made) {
                Ok(install) => {
                    install.for_the_user_alone()?;
                    install
                }
                Err(problem) => {
                    take_away(&home, made.iter().rev());
                    return Err(problem);
                }
            }
        } else {
            match home.find(&place)? {
                Some(install) => install,
                None => return Ok(None),
            }
        };
        let lock = install.open_lock(LOCK)?;
        // Waited for as at a start of Mimir: a run that has just ended, or a
        // program somebody was starting at that moment, holds the file for a
        // blink longer. That is no other run.
        match lock_by(&lock, Instant::now() + START_WAIT) {
            Ok(true) => {}
            Ok(false) => return Err(Message::of(Code::AnotherRun)),
            Err(error) => return Err(Message::system(&error, &install.path.join(LOCK))),
        }
        // A run that removed everything may have taken the file away
        // between the two calls above.
        if !install.still_has(LOCK, &lock)? {
            return Err(Message::of(Code::AnotherRun));
        }
        let site = Self {
            layout: layout.clone(),
            home,
            install,
            notes: Vec::new(),
            made: RefCell::default(),
            _lock: lock,
        };
        if let Err(problem) = site.note_made(&made) {
            if matches!(site.has_manifest(), Ok(false)) {
                site.leave_nothing();
            }
            return Err(problem);
        }
        Ok(Some(site))
    }

    /// Writes down which directories the installer made, so that removing
    /// Mimir takes them away again if they are empty.
    fn note_made(&self, made: &[PathBuf]) -> Said<()> {
        if made.is_empty() {
            return Ok(());
        }
        self.made.borrow_mut().extend(made.iter().cloned());
        let all = self.all_made()?;
        let text: String = all
            .iter()
            .map(|directory| format!("{}\n", directory.display()))
            .collect();
        self.install.remove(OsStr::new(CREATED_NEW))?;
        self.install.write(CREATED_NEW, text.as_bytes())?;
        self.install
            .rename(OsStr::new(CREATED_NEW), OsStr::new(CREATED))
    }

    /// The directories the installer made, in this run and before, the
    /// deepest first. A line that names any other directory is passed over.
    fn all_made(&self) -> Said<Vec<PathBuf>> {
        let bytes = self.install.read(CREATED)?.unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let mut found = own_directories(&self.layout);
        let now = self.made.borrow();
        found.retain(|own| now.contains(own) || text.lines().any(|line| Path::new(line) == own));
        Ok(found)
    }

    /// The directory of a target, made if it is not there and noted then.
    pub fn way_to(&self, target: &Target) -> Said<Directory> {
        let mut made = Vec::new();
        let way = self.home.make_way(place_of(target).0, &mut made);
        // Also what was made before it failed.
        self.note_made(&made)?;
        way
    }

    pub fn has_manifest(&self) -> Said<bool> {
        self.install.has(MANIFEST)
    }

    /// The manifest of what is installed; `None` if nothing is.
    pub fn manifest(&self) -> Said<Option<Manifest>> {
        self.manifest_in(&self.install, Code::ManifestDamaged)
    }

    /// The manifest in this directory. It is taken only as the installer
    /// writes it, to the byte, with its files and their rights.
    pub fn manifest_in(&self, directory: &Directory, damaged: Code) -> Said<Option<Manifest>> {
        let Some(bytes) = directory.read(MANIFEST)? else {
            return Ok(None);
        };
        let refused = || Message::about(damaged, &directory.path.join(MANIFEST));
        let manifest = parse(&bytes).map_err(|_| refused())?;
        let sums: Vec<String> = manifest
            .files
            .iter()
            .map(|file| file.sha256.clone())
            .collect();
        let expected = Manifest::of(&self.layout, &manifest.commit, manifest.installed_at, &sums);
        let count = is_form(sums.len(), self.layout.targets().len());
        if !count || manifest != expected || manifest.text().as_bytes() != bytes {
            return Err(refused());
        }
        Ok(Some(manifest))
    }

    /// Leaves the directory in one of its two states: this version, or the
    /// one before. Whatever ended a run, the next one begins with this.
    pub fn settle(&mut self) -> Said<()> {
        if self.install.has(TRANSACTION)? {
            self.put_back()?;
            self.notes.push(Message::of(Code::PutBack));
        }
        if self.install.has(PREVIOUS_OLD)? {
            if self.install.has(PREVIOUS)? {
                self.install.remove_tree(PREVIOUS_OLD)?;
            } else {
                self.install
                    .rename(OsStr::new(PREVIOUS_OLD), OsStr::new(PREVIOUS))?;
            }
        }
        for name in self.install.names()? {
            let left = name == FINISHED
                || name == MANIFEST_NEW
                || name == CREATED_NEW
                || name.to_str().is_some_and(|name| name.starts_with(DRAFT));
            if left {
                self.install.remove_tree(&name)?;
            }
        }
        for target in self.layout.targets() {
            // A way that is not sound is said where it is needed.
            let Ok(Some(directory)) = self.home.find(place_of(&target).0) else {
                continue;
            };
            for name in directory.names()? {
                let beside = name.to_str().is_some_and(|name| name.starts_with(BESIDE));
                if beside && directory.kind(&name)? == Some(rustix::fs::FileType::RegularFile) {
                    directory.remove(&name)?;
                }
            }
        }
        Ok(())
    }

    /// Brings back what the file of the change says was there. A file that
    /// is as it was is not touched, so that this can be cut off and done
    /// again. No content is copied where the file system can give a file a
    /// second name: a full disk does not keep the old state away.
    fn put_back(&mut self) -> Said<()> {
        let damaged = || {
            Message::about(
                Code::JournalDamaged,
                &self.install.path.join(TRANSACTION).join(JOURNAL),
            )
        };
        let transaction = self.install.step(TRANSACTION)?.ok_or_else(damaged)?;
        let journal = transaction.read(JOURNAL)?.ok_or_else(damaged)?;
        let targets = self.layout.targets();
        let entries = read_journal(&journal, &targets).ok_or_else(damaged)?;
        // Looked at before anything is changed.
        let had_manifest = self
            .manifest_in(&transaction, Code::JournalDamaged)?
            .is_some();

        let mut problems = Vec::new();
        for (target, entry) in targets.iter().zip(&entries) {
            let alone = |sum: &str| {
                let all = entries.iter().filter_map(|entry| entry.was.as_ref());
                is_once(sum, all.map(|(sum, _)| sum.as_str()))
            };
            if let Err(problem) = self.put_file_back(&transaction, target, entry, alone) {
                problems.push(problem);
            }
        }
        if !problems.is_empty() {
            self.notes.append(&mut problems);
            return Err(Message::about(Code::NotPutBack, &transaction.path));
        }
        self.install.remove(OsStr::new(MANIFEST_NEW))?;
        if had_manifest {
            let name = OsStr::new(MANIFEST);
            let seen = transaction.look(name)?.ok_or_else(damaged)?;
            let as_it_was = (seen.sha256.as_str(), MANIFEST_MODE);
            self.install.take_in(
                &transaction,
                name,
                OsStr::new(MANIFEST_NEW),
                as_it_was,
                true,
            )?;
            self.install.rename(OsStr::new(MANIFEST_NEW), name)?;
        } else {
            self.install.remove(OsStr::new(MANIFEST))?;
        }
        self.install.remove_tree(FINISHED)?;
        self.install
            .rename(OsStr::new(TRANSACTION), OsStr::new(FINISHED))
    }

    fn put_file_back(
        &self,
        transaction: &Directory,
        target: &Target,
        entry: &Entry,
        alone: impl Fn(&str) -> bool,
    ) -> Said<()> {
        let (directory, name) = place_of(target);
        let Some((sum, mode)) = &entry.was else {
            // Only what the change put there goes.
            let Some(way) = self.home.find(directory)? else {
                return Ok(());
            };
            if way.look(name)?.is_some_and(|now| now.sha256 == entry.new) {
                way.remove(name)?;
                way.sync()?;
            }
            return Ok(());
        };
        let way = self.way_to(target)?;
        match way.look(name) {
            Ok(Some(now)) if now.sha256 == *sum && now.mode == *mode => return Ok(()),
            // A file that cannot be read is not the one that was there.
            Ok(_) => {}
            Err(problem) if problem.code == Code::NotAllowed => {}
            Err(problem) => return Err(problem),
        }
        let content = transaction
            .step(CONTENT)?
            .ok_or_else(|| Message::about(Code::Missing, &transaction.path.join(CONTENT)))?;
        let beside = self.name_beside(&way)?;
        way.take_in(
            &content,
            OsStr::new(sum),
            &beside,
            (sum.as_str(), *mode),
            alone(sum),
        )?;
        way.rename(&beside, name)
    }

    pub fn name_beside(&self, way: &Directory) -> Said<OsString> {
        random_name(BESIDE).map_err(|error| Message::system(&error, &way.path))
    }

    /// Without a manifest nothing is installed: takes away what the
    /// installer made for itself, and the directories it made if nothing
    /// else is in them. What does not go stays.
    pub fn leave_nothing(&self) {
        // Where the note cannot be read, this run still knows its own.
        let made = self.all_made().unwrap_or_else(|_| {
            let mut made = self.made.borrow().clone();
            made.reverse();
            made
        });
        for name in [CREATED, CREATED_NEW, LOCK] {
            let _ = self.install.remove(OsStr::new(name));
        }
        let own = self.layout.directory();
        take_away(&self.home, std::iter::once(&own).chain(&made));
    }
}

/// Removes these directories, as far as nothing is in them.
fn take_away<'a>(home: &Directory, directories: impl Iterator<Item = &'a PathBuf>) {
    for directory in directories {
        let (Some(above), Some(name)) = (directory.parent(), directory.file_name()) else {
            continue;
        };
        if let Ok(Some(above)) = home.find(above) {
            above.remove_if_empty(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if a change that an installer of before broke off, whose journal
    /// has five lines, could not be put back.
    #[test]
    fn a_journal_of_before_the_licence_texts_is_read() {
        let variable = |name: &str| (name == "HOME").then(|| "/home/dev".to_owned());
        let targets = Layout::of(variable).unwrap().targets();
        let line =
            |target: &Target| format!("-\t-\t{}\t{}\n", "a".repeat(64), target.path.display());
        for (count, taken) in [(5, true), (6, false), (7, false), (8, true)] {
            let journal: String = targets.iter().take(count).map(line).collect();
            let read = read_journal(journal.as_bytes(), &targets);
            assert_eq!(read.map(|entries| entries.len()), taken.then_some(count));
        }
    }
}
