//! The names the user gives panes, and where they are kept.
//!
//! A name belongs to the session of its pane: it is one entry of kind
//! `pane_name` in Mimir's store, with the session it belongs to and the
//! name, and it comes back with the session after a restart. A pane
//! without a kept session has a name only for the run; that is the
//! window's business, not this module's.
//!
//! What is read from the disk is data: an entry whose value is not of the
//! form written here, or whose name or session fails the rules below, is
//! not used. A name is the user's text and never an instruction.
//!
//! Nothing in here knows a window, so it is tested without one; the store
//! is handed in.

use mimir_core::store::{Store, StoreError};
use serde::{Deserialize, Serialize};

/// The kind of the entries in the store.
pub const KIND: &str = "pane_name";
/// The most characters a name has.
pub const MAX_NAME_CHARS: usize = 64;
/// The most characters a session or a profile id read from the disk may
/// have. Mimir's own are far shorter; anything longer is not one of them.
const MAX_KEY_CHARS: usize = 256;

/// The session a name belongs to: its name, and the SSH profile of its
/// host. `profile` is `None` for a session on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionKey {
    pub profile: Option<String>,
    pub session: String,
}

impl SessionKey {
    /// A session on this machine.
    pub fn local(session: impl Into<String>) -> Self {
        Self {
            profile: None,
            session: session.into(),
        }
    }

    /// A session on the host of an SSH profile.
    pub fn host(profile: impl Into<String>, session: impl Into<String>) -> Self {
        Self {
            profile: Some(profile.into()),
            session: session.into(),
        }
    }

    /// Whether this can be a key at all: a session and, if there is one, a
    /// profile id that are not empty, not too long and free of characters
    /// a name refuses.
    fn is_sound(&self) -> bool {
        let sound = |text: &str| {
            !text.is_empty()
                && text.chars().count() <= MAX_KEY_CHARS
                && !text.chars().any(is_refused)
        };
        sound(&self.session) && self.profile.as_deref().is_none_or(sound)
    }
}

/// The value of an entry, as it is on disk. A field more or less makes
/// the entry one that is not used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NameValue {
    /// The id of the SSH profile; `null` for a session on this machine.
    profile: Option<String>,
    session: String,
    name: String,
}

impl NameValue {
    fn key(&self) -> SessionKey {
        SessionKey {
            profile: self.profile.clone(),
            session: self.session.clone(),
        }
    }

    /// The key and the name, if both pass the rules.
    fn sound(&self) -> Option<(SessionKey, &str)> {
        let key = self.key();
        let name_is_sound = normalized(&self.name) == Ok(Some(self.name.clone()));
        (key.is_sound() && name_is_sound).then_some((key, self.name.as_str()))
    }
}

/// Why a name is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameRefusal {
    /// It has more than [`MAX_NAME_CHARS`] characters.
    TooLong,
    /// It has a control character, a character without width, or one that
    /// turns the direction of writing.
    RefusedCharacter,
}

/// Whether a name may not hold this character: a control character, a
/// character without width (that hides what is there), or one that turns
/// the direction of writing (that shows something else than is there). A
/// line or paragraph separator is a control character here too.
pub fn is_refused(character: char) -> bool {
    character.is_control()
        || matches!(
            u32::from(character),
            // Soft hyphen, combining grapheme joiner, Arabic letter mark.
            0x00AD | 0x034F | 0x061C
            // Hangul fillers, which show as nothing.
            | 0x115F | 0x1160 | 0x3164 | 0xFFA0
            // Khmer vowels without form, Mongolian selectors and separator.
            | 0x17B4 | 0x17B5 | 0x180B..=0x180F
            // Zero width space, joiners, marks of direction.
            | 0x200B..=0x200F
            // Line and paragraph separator, embeddings and overrides.
            | 0x2028..=0x202E
            // Word joiner, invisible operators, isolates, old controls.
            | 0x2060..=0x206F
            // Variation selectors.
            | 0xFE00..=0xFE0F
            // Byte order mark, interlinear annotation.
            | 0xFEFF | 0xFFF9..=0xFFFB
            // Musical formatting without width.
            | 0x1D173..=0x1D17A
            // Tags and the supplement of variation selectors.
            | 0xE0000..=0xE007F | 0xE0100..=0xE01EF
        )
}

/// What the field keeps of what was typed or pasted into it: every
/// character the rule refuses is dropped, and no more than
/// [`MAX_NAME_CHARS`] characters stay. Space at the edges stays while the
/// user types; [`normalized`] takes it away.
pub fn accepted(text: &str) -> String {
    text.chars()
        .filter(|character| !is_refused(*character))
        .take(MAX_NAME_CHARS)
        .collect()
}

/// A name as it is kept: without space at its edges. `None` if nothing is
/// left, which removes the name. A name with a refused character or with
/// more than [`MAX_NAME_CHARS`] characters is refused, not cut.
pub fn normalized(text: &str) -> Result<Option<String>, NameRefusal> {
    let name = text.trim();
    if name.chars().any(is_refused) {
        return Err(NameRefusal::RefusedCharacter);
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(NameRefusal::TooLong);
    }
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

/// Why a name could not be kept.
#[derive(Debug)]
pub enum KeepError {
    /// The name or the session fails the rules; nothing was written.
    Refused,
    /// The store did not take it.
    Store(StoreError),
}

impl From<StoreError> for KeepError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// The names in a store.
#[derive(Debug)]
pub struct PaneNames {
    store: Store,
}

impl PaneNames {
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    /// The live entries that are sound, with their ids and when they were
    /// last changed. A store that cannot be listed has none.
    fn sound_entries(&self) -> Result<Vec<(String, u64, SessionKey, String)>, StoreError> {
        let listing = self.store.list::<NameValue>(KIND)?;
        Ok(listing
            .live()
            .filter_map(|entry| {
                let value = entry.value.as_ref()?;
                let (key, name) = value.sound()?;
                Some((entry.id.clone(), entry.modified, key, name.to_owned()))
            })
            .collect())
    }

    /// The name of a session, if one is kept. Of two entries for the same
    /// session (two windows wrote at once) the one changed last counts. A
    /// store that cannot be read keeps no name.
    pub fn name(&self, key: &SessionKey) -> Option<String> {
        if !key.is_sound() {
            return None;
        }
        self.sound_entries()
            .ok()?
            .into_iter()
            .filter(|(_, _, other, _)| other == key)
            .max_by_key(|(_, modified, _, _)| *modified)
            .map(|(_, _, _, name)| name)
    }

    /// Keeps a name for a session, in the place of the one it had. The
    /// name has to be as [`normalized`] gives it, and not empty: removing
    /// is [`PaneNames::remove`].
    pub fn put(&self, key: &SessionKey, name: &str) -> Result<(), KeepError> {
        if !key.is_sound() || normalized(name) != Ok(Some(name.to_owned())) {
            return Err(KeepError::Refused);
        }
        let mut same: Vec<(String, u64)> = self
            .store
            .list::<NameValue>(KIND)?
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
        // goes, so that one name is left.
        same.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
        let id = match same.first() {
            Some((id, _)) => id.clone(),
            None => Store::new_id()?,
        };
        let value = NameValue {
            profile: key.profile.clone(),
            session: key.session.clone(),
            name: name.to_owned(),
        };
        self.store.put(KIND, &id, &value)?;
        for (other, _) in same.iter().skip(1) {
            self.store.delete(KIND, other)?;
        }
        Ok(())
    }

    /// Removes the name of a session: every entry for it gets a deletion
    /// mark. A session without a name is no error.
    pub fn remove(&self, key: &SessionKey) -> Result<(), StoreError> {
        let listing = self.store.list::<NameValue>(KIND)?;
        for entry in listing.live() {
            if entry
                .value
                .as_ref()
                .is_some_and(|value| value.key() == *key)
            {
                self.store.delete(KIND, &entry.id)?;
            }
        }
        Ok(())
    }

    /// Removes the names of sessions that are gone, so that a later
    /// session of the same name does not inherit one. `local` is every
    /// session on this machine and `host` every session on hosts that
    /// Mimir keeps; `None` where that list is not known to be complete,
    /// and then nothing of that side is removed. Entries that are not
    /// sound are left as they are: they are not used anyway.
    ///
    /// Returns how many names were removed.
    pub fn forget_gone(
        &self,
        local: Option<&[String]>,
        host: Option<&[SessionKey]>,
    ) -> Result<usize, StoreError> {
        let mut removed = 0;
        for (id, _, key, _) in self.sound_entries()? {
            let gone = match &key.profile {
                None => local.is_some_and(|local| !local.contains(&key.session)),
                Some(_) => host.is_some_and(|host| !host.contains(&key)),
            };
            if gone && self.store.delete(KIND, &id)? {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(directory: &std::path::Path) -> PaneNames {
        PaneNames::new(Store::open(directory).expect("the store opens"))
    }

    fn entries(directory: &std::path::Path) -> Vec<mimir_core::store::Entry<serde_json::Value>> {
        Store::open(directory)
            .expect("the store opens")
            .list::<serde_json::Value>(KIND)
            .expect("the kind can be listed")
            .entries
    }

    #[test]
    fn a_name_has_at_most_64_characters_counted_as_characters() {
        let longest = "ä".repeat(MAX_NAME_CHARS);
        assert_eq!(normalized(&longest), Ok(Some(longest.clone())));
        let longer = format!("{longest}x");
        assert_eq!(normalized(&longer), Err(NameRefusal::TooLong));
        // Space at the edges does not count.
        assert_eq!(
            normalized(&format!("  {longest}\u{3000} ")),
            Ok(Some(longest))
        );
    }

    #[test]
    fn space_at_the_edges_falls_away_and_nothing_removes_the_name() {
        assert_eq!(
            normalized("  build server  "),
            Ok(Some("build server".to_owned()))
        );
        assert_eq!(normalized(""), Ok(None));
        assert_eq!(normalized("   "), Ok(None));
    }

    #[test]
    fn control_zero_width_and_bidi_characters_are_refused() {
        for refused in [
            "a\u{7}b",
            "a\nb",
            "a\tb",
            "a\u{1b}[31mb",
            "a\u{9b}b",
            "a\u{200b}b",
            "a\u{200d}b",
            "a\u{2060}b",
            "a\u{feff}b",
            "a\u{ad}b",
            "a\u{202e}b",
            "a\u{2066}b",
            "a\u{200f}b",
            "a\u{61c}b",
            "a\u{2028}b",
            "a\u{e0041}b",
        ] {
            assert_eq!(
                normalized(refused),
                Err(NameRefusal::RefusedCharacter),
                "{refused:?}"
            );
            assert!(!accepted(refused).chars().any(is_refused), "{refused:?}");
        }
        // Letters of every script, signs and emoji are names.
        assert_eq!(
            normalized("Prüfstand 🚀 مرحبا"),
            Ok(Some("Prüfstand 🚀 مرحبا".to_owned()))
        );
    }

    #[test]
    fn the_field_drops_refused_characters_and_stops_at_64() {
        assert_eq!(accepted("db\u{202e}-prod\u{200b}"), "db-prod");
        let typed = "x".repeat(MAX_NAME_CHARS + 10);
        assert_eq!(accepted(&typed).chars().count(), MAX_NAME_CHARS);
        // Space at the edges stays while typing.
        assert_eq!(accepted(" a "), " a ");
    }

    #[test]
    fn a_name_is_put_read_replaced_and_removed_with_a_mark() {
        let directory = tempfile::tempdir().expect("a directory");
        let names = names(directory.path());
        let local = SessionKey::local("pane-3");
        let host = SessionKey::host("5f0c2a9e7b3d41c8a6e2f90b1d47c3aa", "mimir-dev-1a2b");

        assert_eq!(names.name(&local), None);
        names.put(&local, "logs").expect("kept");
        names.put(&host, "deploy").expect("kept");
        assert_eq!(names.name(&local).as_deref(), Some("logs"));
        assert_eq!(names.name(&host).as_deref(), Some("deploy"));
        // The same session on another host, or here, is another key.
        assert_eq!(names.name(&SessionKey::local("mimir-dev-1a2b")), None);

        names.put(&local, "tail -f").expect("kept");
        assert_eq!(names.name(&local).as_deref(), Some("tail -f"));
        assert_eq!(entries(directory.path()).len(), 2, "one entry a session");

        names.remove(&local).expect("removed");
        assert_eq!(names.name(&local), None);
        let all = entries(directory.path());
        assert_eq!(all.len(), 2, "the entry stays as a mark");
        assert_eq!(
            all.iter().filter(|entry| entry.deleted.is_some()).count(),
            1
        );
        // Removing what is not there is no error.
        names.remove(&local).expect("nothing to remove");
        // A name opened anew on the same directory reads the same.
        assert_eq!(
            self::names(directory.path()).name(&host).as_deref(),
            Some("deploy")
        );
    }

    #[test]
    fn a_name_or_session_that_fails_the_rules_is_not_written() {
        let directory = tempfile::tempdir().expect("a directory");
        let names = names(directory.path());
        let key = SessionKey::local("pane-1");
        let long = "x".repeat(MAX_NAME_CHARS + 1);
        for name in ["", " padded ", "a\u{202e}b", long.as_str()] {
            assert!(
                matches!(names.put(&key, name), Err(KeepError::Refused)),
                "{name:?}"
            );
        }
        assert!(matches!(
            names.put(&SessionKey::local(""), "a"),
            Err(KeepError::Refused)
        ));
        assert!(matches!(
            names.put(&SessionKey::local("pane-1\n"), "a"),
            Err(KeepError::Refused)
        ));
        assert!(entries(directory.path()).is_empty());
    }

    #[test]
    fn damaged_or_foreign_entries_are_not_used() {
        let directory = tempfile::tempdir().expect("a directory");
        let store = Store::open(directory.path()).expect("the store opens");
        let key = SessionKey::local("pane-1");
        let id = |n: u8| format!("{n:032x}");
        // A field too many.
        store
            .put(
                KIND,
                &id(1),
                &serde_json::json!({
                    "profile": null, "session": "pane-1", "name": "a", "run": "rm -rf"
                }),
            )
            .expect("written");
        // A name that turns the direction of writing.
        store
            .put(
                KIND,
                &id(2),
                &serde_json::json!({"profile": null, "session": "pane-1", "name": "a\u{202e}b"}),
            )
            .expect("written");
        // A name too long.
        store
            .put(
                KIND,
                &id(3),
                &serde_json::json!({"profile": null, "session": "pane-1", "name": "y".repeat(65)}),
            )
            .expect("written");
        // Space at the edge was never written by Mimir.
        store
            .put(
                KIND,
                &id(4),
                &serde_json::json!({"profile": null, "session": "pane-1", "name": " a"}),
            )
            .expect("written");
        // Not JSON at all.
        let kind = directory.path().join(KIND);
        std::fs::write(kind.join(format!("{}.json", id(5))), b"{ not json").expect("written");

        let names = names(directory.path());
        assert_eq!(names.name(&key), None);

        // The only sound one counts.
        store
            .put(
                KIND,
                &id(6),
                &serde_json::json!({"profile": null, "session": "pane-1", "name": "ok"}),
            )
            .expect("written");
        assert_eq!(names.name(&key).as_deref(), Some("ok"));
    }

    #[test]
    fn names_of_sessions_that_are_gone_are_removed() {
        let directory = tempfile::tempdir().expect("a directory");
        let names = names(directory.path());
        let profile = "5f0c2a9e7b3d41c8a6e2f90b1d47c3aa";
        let kept_here = SessionKey::local("pane-1");
        let gone_here = SessionKey::local("pane-2");
        let kept_there = SessionKey::host(profile, "mimir-dev-aa");
        let gone_there = SessionKey::host(profile, "mimir-dev-bb");
        for key in [&kept_here, &gone_here, &kept_there, &gone_there] {
            names.put(key, "n").expect("kept");
        }

        let local = vec!["pane-1".to_owned(), "other".to_owned()];
        let host = vec![kept_there.clone()];
        let removed = names
            .forget_gone(Some(&local), Some(&host))
            .expect("looked at");

        assert_eq!(removed, 2);
        assert_eq!(names.name(&kept_here).as_deref(), Some("n"));
        assert_eq!(names.name(&gone_here), None);
        assert_eq!(names.name(&kept_there).as_deref(), Some("n"));
        assert_eq!(names.name(&gone_there), None);
        let marks = entries(directory.path())
            .into_iter()
            .filter(|entry| entry.deleted.is_some())
            .count();
        assert_eq!(marks, 2, "deleted with a mark");
    }

    #[test]
    fn nothing_is_removed_where_the_list_of_sessions_is_not_known() {
        let directory = tempfile::tempdir().expect("a directory");
        let names = names(directory.path());
        let here = SessionKey::local("pane-1");
        let there = SessionKey::host("5f0c2a9e7b3d41c8a6e2f90b1d47c3aa", "mimir-dev-aa");
        names.put(&here, "a").expect("kept");
        names.put(&there, "b").expect("kept");

        assert_eq!(names.forget_gone(None, None).expect("looked at"), 0);
        // An empty list that is known is a list: only its side goes.
        assert_eq!(names.forget_gone(None, Some(&[])).expect("looked at"), 1);
        assert_eq!(names.name(&here).as_deref(), Some("a"));
        assert_eq!(names.name(&there), None);
        assert_eq!(names.forget_gone(Some(&[]), None).expect("looked at"), 1);
        assert_eq!(names.name(&here), None);
    }
}
