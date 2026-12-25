//! The folders of the sidebar, and which pane is in which.
//!
//! A folder is a place to sort panes, nothing more: it has a name and a
//! place among the folders, and it runs nothing. It is one entry of kind
//! [`FOLDER_KIND`] in Mimir's store. That a pane is in a folder belongs to
//! the session of the pane, as its name does: one entry of kind
//! [`MEMBER_KIND`] with the session and the id of the folder, and it comes
//! back with the session after a restart. A pane without a kept session is
//! in a folder only for the run; that is the window's business.
//!
//! What is read from the disk is data: an entry whose value is not of the
//! form written here, whose name fails the rule for names, or that names a
//! folder that is not there, is not used. A name is the user's text and
//! never an instruction.
//!
//! Removing a folder removes its entry and the entries of its panes, each
//! with a deletion mark. It never touches a pane.
//!
//! Nothing in here knows a window, so it is tested without one; the store
//! is handed in.

use std::collections::HashSet;

use mimir_core::store::{PlainKind, Store, StoreError};
use serde::{Deserialize, Serialize};

use crate::pane_names::{normalized, KeepError, SessionKey};

/// The kind of the entries of the folders.
pub const FOLDER_KIND: &str = PlainKind::FOLDER.name();
/// The kind of the entries that put the pane of a session into a folder.
pub const MEMBER_KIND: &str = PlainKind::PANE_FOLDER.name();

/// A folder as the sidebar shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// The id of its entry: 32 characters of 0-9 and a-f.
    pub id: String,
    /// What the user called it: as the field for names leaves a name.
    pub name: String,
}

/// The value of a folder's entry, as it is on disk. A field more or less
/// makes the entry one that is not used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderValue {
    name: String,
    /// Its place among the folders: the smaller, the higher up.
    position: u64,
}

/// The value of an entry that puts a session's pane into a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemberValue {
    /// The id of the SSH profile; `null` for a session on this machine.
    profile: Option<String>,
    session: String,
    /// The id of the folder.
    folder: String,
}

impl MemberValue {
    fn key(&self) -> SessionKey {
        SessionKey {
            profile: self.profile.clone(),
            session: self.session.clone(),
        }
    }
}

/// Whether this is an id of the store's form: 32 characters of 0-9 and
/// a-f. A folder is named by nothing else.
pub fn is_folder_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether a name is one a folder may have: as the field for names leaves
/// it, and not empty.
fn is_sound_name(name: &str) -> bool {
    normalized(name) == Ok(Some(name.to_owned()))
}

/// The folders and their panes in a store.
#[derive(Debug)]
pub struct PaneFolders {
    store: std::sync::Arc<Store>,
}

impl PaneFolders {
    /// In this store: the one of the run (shared), or one of its own.
    pub fn new(store: impl Into<std::sync::Arc<Store>>) -> Self {
        Self {
            store: store.into(),
        }
    }

    /// The folders that are sound, in their order: by their place, then
    /// by their ids, so that two windows that wrote the same place at once
    /// still agree.
    pub fn folders(&self) -> Result<Vec<Folder>, StoreError> {
        let listing = self.store.list_plain::<FolderValue>(PlainKind::FOLDER)?;
        let mut sound: Vec<(u64, Folder)> = listing
            .live()
            .filter_map(|entry| {
                let value = entry.value.as_ref()?;
                is_sound_name(&value.name).then(|| {
                    (
                        value.position,
                        Folder {
                            id: entry.id.clone(),
                            name: value.name.clone(),
                        },
                    )
                })
            })
            .collect();
        sound.sort_by(|(a, first), (b, second)| a.cmp(b).then_with(|| first.id.cmp(&second.id)));
        Ok(sound.into_iter().map(|(_, folder)| folder).collect())
    }

    /// The place a new folder gets: after every other one.
    fn next_position(&self) -> Result<u64, StoreError> {
        let listing = self.store.list_plain::<FolderValue>(PlainKind::FOLDER)?;
        Ok(listing
            .live()
            .filter_map(|entry| entry.value.as_ref().map(|value| value.position))
            .max()
            .map_or(0, |last| last.saturating_add(1)))
    }

    /// Makes a folder at the end, under a name as [`normalized`] gives it
    /// and not empty.
    pub fn create(&self, name: &str) -> Result<Folder, KeepError> {
        if !is_sound_name(name) {
            return Err(KeepError::Refused);
        }
        let id = Store::new_id()?;
        self.create_with_id(&id, name)?;
        Ok(Folder {
            id,
            name: name.to_owned(),
        })
    }

    /// Keeps a folder the window made with an id of its own: the folder
    /// was made while there was no store, or the window chose the id
    /// first. At the end, like [`PaneFolders::create`].
    pub fn create_with_id(&self, id: &str, name: &str) -> Result<(), KeepError> {
        if !is_folder_id(id) || !is_sound_name(name) {
            return Err(KeepError::Refused);
        }
        let value = FolderValue {
            name: name.to_owned(),
            position: self.next_position()?,
        };
        self.store.put(FOLDER_KIND, id, &value)?;
        Ok(())
    }

    /// Gives a folder that is there another name. Its place stays.
    pub fn rename(&self, id: &str, name: &str) -> Result<(), KeepError> {
        if !is_folder_id(id) || !is_sound_name(name) {
            return Err(KeepError::Refused);
        }
        let Some(entry) = self.store.get_plain::<FolderValue>(PlainKind::FOLDER, id)? else {
            return Err(KeepError::Refused);
        };
        let Some(old) = entry.value else {
            // A folder that was removed is not made again by a name.
            return Err(KeepError::Refused);
        };
        let value = FolderValue {
            name: name.to_owned(),
            position: old.position,
        };
        self.store.put(FOLDER_KIND, id, &value)?;
        Ok(())
    }

    /// Puts the folders in this order: each named one gets its place in
    /// it. A folder that is not named keeps the place it had, and one that
    /// is named but not there is not made.
    pub fn reorder(&self, ids: &[String]) -> Result<(), StoreError> {
        let listing = self.store.list_plain::<FolderValue>(PlainKind::FOLDER)?;
        for (position, id) in ids.iter().enumerate() {
            let position = u64::try_from(position).unwrap_or(u64::MAX);
            let entry = listing
                .live()
                .find(|entry| entry.id == *id)
                .and_then(|entry| entry.value.as_ref());
            if let Some(value) = entry {
                if value.position != position {
                    let moved = FolderValue {
                        name: value.name.clone(),
                        position,
                    };
                    self.store.put(FOLDER_KIND, id, &moved)?;
                }
            }
        }
        Ok(())
    }

    /// Removes a folder and every entry that put a pane into it, each with
    /// a deletion mark. No pane is touched: that is not this module's to
    /// do, and removing a folder never closes one.
    pub fn remove(&self, id: &str) -> Result<(), StoreError> {
        if !is_folder_id(id) {
            return Ok(());
        }
        let members = self
            .store
            .list_plain::<MemberValue>(PlainKind::PANE_FOLDER)?;
        for entry in members.live() {
            if entry.value.as_ref().is_some_and(|value| value.folder == id) {
                self.store.delete(MEMBER_KIND, &entry.id)?;
            }
        }
        self.store.delete(FOLDER_KIND, id)?;
        Ok(())
    }

    /// The live entries that put a session into a folder and are sound:
    /// the key and the folder pass the rules. Whether the folder is there
    /// is not looked at here.
    fn sound_members(&self) -> Result<Vec<(String, u64, SessionKey, String)>, StoreError> {
        let listing = self
            .store
            .list_plain::<MemberValue>(PlainKind::PANE_FOLDER)?;
        Ok(listing
            .live()
            .filter_map(|entry| {
                let value = entry.value.as_ref()?;
                let key = value.key();
                (key.is_sound() && is_folder_id(&value.folder))
                    .then(|| (entry.id.clone(), entry.modified, key, value.folder.clone()))
            })
            .collect())
    }

    /// The folder the pane of a session is in, if one is kept and that
    /// folder is there. Of two entries for the same session the one
    /// changed last counts. A store that cannot be read keeps none.
    pub fn member(&self, key: &SessionKey) -> Option<String> {
        if !key.is_sound() {
            return None;
        }
        let there: HashSet<String> = self
            .folders()
            .ok()?
            .into_iter()
            .map(|folder| folder.id)
            .collect();
        self.sound_members()
            .ok()?
            .into_iter()
            .filter(|(_, _, other, _)| other == key)
            .max_by_key(|(_, modified, _, _)| *modified)
            .map(|(_, _, _, folder)| folder)
            .filter(|folder| there.contains(folder))
    }

    /// Keeps that the pane of a session is in a folder, in the place of
    /// the folder it was in. The folder has to be there.
    pub fn put_member(&self, key: &SessionKey, folder: &str) -> Result<(), KeepError> {
        if !key.is_sound() || !is_folder_id(folder) {
            return Err(KeepError::Refused);
        }
        let there = self.folders()?.iter().any(|known| known.id == folder);
        if !there {
            return Err(KeepError::Refused);
        }
        let listing = self
            .store
            .list_plain::<MemberValue>(PlainKind::PANE_FOLDER)?;
        let mut same: Vec<(String, u64)> = listing
            .live()
            .filter(|entry| {
                entry
                    .value
                    .as_ref()
                    .is_some_and(|value| value.key() == *key)
            })
            .map(|entry| (entry.id.clone(), entry.modified))
            .collect();
        // The entry changed last keeps its id; any other for the session
        // goes, so that one is left.
        same.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
        let id = match same.first() {
            Some((id, _)) => id.clone(),
            None => Store::new_id()?,
        };
        let value = MemberValue {
            profile: key.profile.clone(),
            session: key.session.clone(),
            folder: folder.to_owned(),
        };
        self.store.put(MEMBER_KIND, &id, &value)?;
        for (other, _) in same.iter().skip(1) {
            self.store.delete(MEMBER_KIND, other)?;
        }
        Ok(())
    }

    /// Takes the pane of a session out of its folder: every entry for it
    /// gets a deletion mark. A session in no folder is no error.
    pub fn remove_member(&self, key: &SessionKey) -> Result<(), StoreError> {
        let listing = self
            .store
            .list_plain::<MemberValue>(PlainKind::PANE_FOLDER)?;
        for entry in listing.live() {
            if entry
                .value
                .as_ref()
                .is_some_and(|value| value.key() == *key)
            {
                self.store.delete(MEMBER_KIND, &entry.id)?;
            }
        }
        Ok(())
    }

    /// Removes the entries of sessions that are gone, as
    /// `PaneNames::forget_gone` does for names: `local` is every session
    /// on this machine and `host` every session on hosts that Mimir keeps;
    /// `None` where that list is not known to be complete, and then nothing
    /// of that side is removed. The folders themselves stay, empty or not.
    ///
    /// Returns how many entries were removed.
    pub fn forget_gone(
        &self,
        local: Option<&[String]>,
        host: Option<&[SessionKey]>,
    ) -> Result<usize, StoreError> {
        let mut removed = 0;
        for (id, _, key, _) in self.sound_members()? {
            let gone = match &key.profile {
                None => local.is_some_and(|local| !local.contains(&key.session)),
                Some(_) => host.is_some_and(|host| !host.contains(&key)),
            };
            if gone && self.store.delete(MEMBER_KIND, &id)? {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(directory: &std::path::Path) -> PaneFolders {
        PaneFolders::new(Store::open(directory).expect("the store opens"))
    }

    fn entries(
        directory: &std::path::Path,
        kind: PlainKind,
    ) -> Vec<mimir_core::store::Entry<serde_json::Value>> {
        Store::open(directory)
            .expect("the store opens")
            .list_plain::<serde_json::Value>(kind)
            .expect("the kind can be listed")
            .entries
    }

    fn names(folders: &PaneFolders) -> Vec<String> {
        folders
            .folders()
            .expect("listed")
            .into_iter()
            .map(|folder| folder.name)
            .collect()
    }

    #[test]
    fn folders_are_made_at_the_end_renamed_in_place_and_reordered() {
        let directory = tempfile::tempdir().expect("a directory");
        let kept = folders(directory.path());
        let mimir = kept.create("mimir").expect("made");
        let ops = kept.create("ops").expect("made");
        let notes = kept.create("notes").expect("made");
        assert_eq!(names(&kept), ["mimir", "ops", "notes"]);
        assert!(is_folder_id(&mimir.id));

        kept.rename(&ops.id, "ops & deploy").expect("renamed");
        assert_eq!(names(&kept), ["mimir", "ops & deploy", "notes"]);

        kept.reorder(&[notes.id.clone(), mimir.id.clone(), ops.id.clone()])
            .expect("reordered");
        assert_eq!(names(&kept), ["notes", "mimir", "ops & deploy"]);
        // A folder opened anew on the same directory reads the same.
        assert_eq!(
            names(&folders(directory.path())),
            ["notes", "mimir", "ops & deploy"]
        );
        // Every folder is an entry of its own, with its id as the name of
        // its file.
        let all = entries(directory.path(), PlainKind::FOLDER);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].value.as_ref().unwrap().as_object().unwrap().len(), 2);
    }

    #[test]
    fn an_empty_long_or_refused_name_makes_no_folder() {
        let directory = tempfile::tempdir().expect("a directory");
        let kept = folders(directory.path());
        let long = "x".repeat(65);
        for name in ["", "   ", " padded ", "a\u{202e}b", long.as_str()] {
            assert!(
                matches!(kept.create(name), Err(KeepError::Refused)),
                "{name:?}"
            );
        }
        assert!(entries(directory.path(), PlainKind::FOLDER).is_empty());
        let folder = kept.create("a").expect("made");
        assert!(matches!(
            kept.rename(&folder.id, ""),
            Err(KeepError::Refused)
        ));
        assert!(matches!(
            kept.rename(&"0".repeat(32), "b"),
            Err(KeepError::Refused)
        ));
        assert_eq!(names(&kept), ["a"]);
    }

    #[test]
    fn a_pane_is_put_into_a_folder_moved_and_taken_out_with_a_mark() {
        let directory = tempfile::tempdir().expect("a directory");
        let kept = folders(directory.path());
        let first = kept.create("first").expect("made");
        let second = kept.create("second").expect("made");
        let here = SessionKey::local("pane-1");
        let there = SessionKey::host("5f0c2a9e7b3d41c8a6e2f90b1d47c3aa", "mimir-dev-1a2b");

        assert_eq!(kept.member(&here), None);
        kept.put_member(&here, &first.id).expect("kept");
        kept.put_member(&there, &first.id).expect("kept");
        assert_eq!(kept.member(&here).as_deref(), Some(first.id.as_str()));
        kept.put_member(&here, &second.id).expect("moved");
        assert_eq!(kept.member(&here).as_deref(), Some(second.id.as_str()));
        assert_eq!(entries(directory.path(), PlainKind::PANE_FOLDER).len(), 2);

        kept.remove_member(&here).expect("taken out");
        assert_eq!(kept.member(&here), None);
        assert_eq!(kept.member(&there).as_deref(), Some(first.id.as_str()));
        let marks = entries(directory.path(), PlainKind::PANE_FOLDER)
            .into_iter()
            .filter(|entry| entry.deleted.is_some())
            .count();
        assert_eq!(marks, 1);
        // Into a folder that is not there: refused, nothing written.
        assert!(matches!(
            kept.put_member(&here, &"0".repeat(32)),
            Err(KeepError::Refused)
        ));
        assert_eq!(kept.member(&here), None);
    }

    #[test]
    fn removing_a_folder_removes_its_members_with_marks_and_leaves_the_others() {
        let directory = tempfile::tempdir().expect("a directory");
        let kept = folders(directory.path());
        let gone = kept.create("gone").expect("made");
        let stays = kept.create("stays").expect("made");
        let one = SessionKey::local("pane-1");
        let two = SessionKey::local("pane-2");
        kept.put_member(&one, &gone.id).expect("kept");
        kept.put_member(&two, &stays.id).expect("kept");

        kept.remove(&gone.id).expect("removed");

        assert_eq!(names(&kept), ["stays"]);
        assert_eq!(kept.member(&one), None);
        assert_eq!(kept.member(&two).as_deref(), Some(stays.id.as_str()));
        let folder_marks = entries(directory.path(), PlainKind::FOLDER)
            .into_iter()
            .filter(|entry| entry.deleted.is_some())
            .count();
        let member_marks = entries(directory.path(), PlainKind::PANE_FOLDER)
            .into_iter()
            .filter(|entry| entry.deleted.is_some())
            .count();
        assert_eq!((folder_marks, member_marks), (1, 1));
        // A removed folder is not made again by a name.
        assert!(matches!(
            kept.rename(&gone.id, "back"),
            Err(KeepError::Refused)
        ));
    }

    #[test]
    fn damaged_or_foreign_entries_are_not_used() {
        let directory = tempfile::tempdir().expect("a directory");
        let store = Store::open(directory.path()).expect("the store opens");
        let id = |n: u8| format!("{n:032x}");
        // A folder with a field too many, one with a name that turns the
        // writing, one with an empty name, and one that is not JSON.
        for (n, value) in [
            (
                1,
                serde_json::json!({"name": "a", "position": 0, "run": "rm -rf"}),
            ),
            (2, serde_json::json!({"name": "a\u{202e}b", "position": 1})),
            (3, serde_json::json!({"name": "", "position": 2})),
            (4, serde_json::json!({"name": "x", "position": -1})),
        ] {
            store.put(FOLDER_KIND, &id(n), &value).expect("written");
        }
        std::fs::write(
            directory
                .path()
                .join(FOLDER_KIND)
                .join(format!("{}.json", id(5))),
            b"{ not json",
        )
        .expect("written");
        store
            .put(
                FOLDER_KIND,
                &id(6),
                &serde_json::json!({"name": "ok", "position": 3}),
            )
            .expect("written");
        // A member that names no folder by an id, one with a field too
        // many, and one of a folder that is not sound.
        for (n, value) in [
            (
                7,
                serde_json::json!({"profile": null, "session": "pane-1", "folder": "ok"}),
            ),
            (
                8,
                serde_json::json!({"profile": null, "session": "pane-1", "folder": id(6), "x": 1}),
            ),
            (
                9,
                serde_json::json!({"profile": null, "session": "pane-2", "folder": id(2)}),
            ),
        ] {
            store.put(MEMBER_KIND, &id(n), &value).expect("written");
        }

        let kept = folders(directory.path());
        assert_eq!(names(&kept), ["ok"]);
        assert_eq!(kept.member(&SessionKey::local("pane-1")), None);
        assert_eq!(kept.member(&SessionKey::local("pane-2")), None);
    }

    #[test]
    fn members_of_sessions_that_are_gone_are_removed_and_the_folders_stay() {
        let directory = tempfile::tempdir().expect("a directory");
        let kept = folders(directory.path());
        let folder = kept.create("f").expect("made");
        let profile = "5f0c2a9e7b3d41c8a6e2f90b1d47c3aa";
        let kept_here = SessionKey::local("pane-1");
        let gone_here = SessionKey::local("pane-2");
        let kept_there = SessionKey::host(profile, "mimir-dev-aa");
        let gone_there = SessionKey::host(profile, "mimir-dev-bb");
        for key in [&kept_here, &gone_here, &kept_there, &gone_there] {
            kept.put_member(key, &folder.id).expect("kept");
        }

        let local = vec!["pane-1".to_owned()];
        let host = vec![kept_there.clone()];
        assert_eq!(
            kept.forget_gone(Some(&local), Some(&host))
                .expect("looked at"),
            2
        );
        assert!(kept.member(&kept_here).is_some());
        assert!(kept.member(&gone_here).is_none());
        assert!(kept.member(&kept_there).is_some());
        assert!(kept.member(&gone_there).is_none());
        assert_eq!(names(&kept), ["f"]);
        // Where the list is not known, nothing of that side goes.
        assert_eq!(kept.forget_gone(None, None).expect("looked at"), 0);
    }
}
