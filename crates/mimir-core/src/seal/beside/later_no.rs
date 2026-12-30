//! The mark every "no" of the user's leaves for the other windows, so that a
//! yes from before it is none there (`docs/SPEC.md`, "Was du nach dem Ja
//! wegnimmst, gilt").
//!
//! The register and the list of clients count what they hold. Rules, the
//! developer mode, simple commands, sets, presets and patterns are held by none
//! of them: another window saw no difference and wrote its older yes over the
//! "no" of this one.
//!
//! It is a new random word each time and no number. So a "no" needs neither the
//! turn nor what stood there before, and nothing about it can be lost: another
//! word than at the click, or none, voids the yes that waits, and that is all
//! it ever does. It has no key; whoever writes it can only void a yes. Whoever
//! puts the very word of before back, before the other window looks, hides that
//! "no" from a yes that waits at that moment.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::super::{lock, HeldNote, HELD_KIND};
use super::turn::{of_all_windows, Alone, Waits};
use crate::store::{Store, StoreError};

/// The id of the mark, and what it is about.
const LATER_NO: &str = "11a1750be51de07e11a1750be51de092";
pub(super) const LATER_NO_ABOUT: &str = "later_no";
/// What a file that is no mark says. The next "no" or yes writes over it.
const NO_MARK: &str = "?";
/// The file that shows that a mark could be written, and all it says.
const PROBE: &str = "11a1750be51de07e11a1750be51de093";
const PROBE_WORD: &str = "written";

/// What stands there.
#[derive(Debug, PartialEq, Eq)]
enum Stands {
    /// This word, or no mark.
    Is(Option<String>),
    /// It cannot be opened right now.
    Unread,
}

#[derive(Default)]
struct Known {
    /// What stood there at the last look; `None` before the first.
    last: Option<Option<String>>,
    /// How often another window said no since the first look.
    heard: u64,
    /// A "no" of this window that could not be written down.
    owed: bool,
}

/// The mark, and what this run knows of it.
#[derive(Default)]
pub(crate) struct LaterNo {
    known: Mutex<Known>,
    /// When this window last waited for the turn of all windows for nothing.
    gave_up: Mutex<Option<Instant>>,
}

impl LaterNo {
    /// The turn of all windows, for a change of the gate's as a whole.
    pub(crate) fn turn<T>(
        &self,
        store: Option<&Arc<Store>>,
        waits: Waits<'_>,
        step: impl FnOnce(Option<Alone<'_>>) -> T,
    ) -> T {
        of_all_windows(store, &self.gave_up, waits, step)
    }

    /// Looks, and says how often another window said no. While nobody can tell
    /// it is one more each time, so that no yes from before the look is written.
    pub(crate) fn heard(&self, store: Option<&Store>) -> u64 {
        let mut known = lock(&self.known);
        let Some(store) = store else {
            return known.heard;
        };
        known.look(store);
        if known.owed {
            known.write(store);
        }
        known.heard
    }

    /// Whether a "no" of another window could be told here at all: asked before
    /// every yes. A mark that is missing or is none is written anew, and beside
    /// it a file of the same kind, for a directory that takes none kept the
    /// "no" of the other window from this one. The word that stands is never
    /// written again: it may be another one by now.
    pub(crate) fn works(&self, store: Option<&Store>, _turn: Alone<'_>) -> bool {
        let Some(store) = store else {
            return true;
        };
        let mut known = lock(&self.known);
        known.look(store);
        let stands = known.last.as_ref().and_then(Option::as_deref);
        if known.owed || stands.is_none_or(|word| word == NO_MARK) {
            known.write(store);
        }
        let probe = HeldNote {
            kind: LATER_NO_ABOUT.to_owned(),
            entry: PROBE_WORD.to_owned(),
        };
        !known.owed
            && stands_as(store) != Stands::Unread
            && store.put(HELD_KIND, PROBE, &probe).is_ok()
    }

    /// Whether a "no" of this window is told nowhere yet. It is tried again.
    pub(crate) fn is_owed(&self, store: Option<&Store>) -> bool {
        let mut known = lock(&self.known);
        if let Some(store) = store.filter(|_| known.owed) {
            known.look(store);
            known.write(store);
        }
        known.owed
    }

    /// This window says no. Not a word of its own that is heard afterwards:
    /// what it voids here is counted in memory. Where it cannot be written, no
    /// other window can write a yes either ([`Self::works`]).
    pub(crate) fn say(&self, store: Option<&Store>) {
        let Some(store) = store else {
            return;
        };
        let mut known = lock(&self.known);
        // One of another window that is written over here is heard first.
        known.look(store);
        known.write(store);
    }
}

impl Known {
    fn look(&mut self, store: &Store) {
        match stands_as(store) {
            Stands::Unread => self.heard = self.heard.wrapping_add(1),
            Stands::Is(now) => {
                if self.last.as_ref().is_some_and(|last| *last != now) {
                    self.heard = self.heard.wrapping_add(1);
                }
                self.last = Some(now);
            }
        }
    }

    fn write(&mut self, store: &Store) {
        self.owed = true;
        let Ok(word) = Store::new_id() else {
            return;
        };
        let note = HeldNote {
            kind: LATER_NO_ABOUT.to_owned(),
            entry: word.clone(),
        };
        if store.put(HELD_KIND, LATER_NO, &note).is_ok() {
            self.last = Some(Some(word));
            self.owed = false;
        }
    }
}

fn stands_as(store: &Store) -> Stands {
    match store.get::<HeldNote>(HELD_KIND, LATER_NO) {
        Ok(entry) => Stands::Is(entry.and_then(|entry| entry.value).map(|note| note.entry)),
        Err(StoreError::Damaged { .. }) => Stands::Is(Some(NO_MARK.to_owned())),
        Err(_) => Stands::Unread,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(directory: &tempfile::TempDir) -> Arc<Store> {
        Arc::new(Store::open(directory.path()).unwrap())
    }

    /// Fails if a "no" is not heard in the other window, is heard in its own,
    /// or if what stood there before the first look counts.
    #[test]
    fn a_no_is_heard_in_every_window_but_its_own() {
        let directory = tempfile::tempdir().unwrap();
        let store = store(&directory);
        LaterNo::default().say(Some(&store));
        let (one, other) = (LaterNo::default(), LaterNo::default());
        assert_eq!(one.heard(Some(&store)), 0, "from before");
        assert_eq!(other.heard(Some(&store)), 0);
        one.say(Some(&store));
        assert_eq!(one.heard(Some(&store)), 0);
        assert_eq!(other.heard(Some(&store)), 1);
        assert_eq!(other.heard(Some(&store)), 1, "once");
        // Both say no: the one that wrote over the other heard it.
        one.say(Some(&store));
        other.say(Some(&store));
        assert_eq!(other.heard(Some(&store)), 2);
        assert_eq!(one.heard(Some(&store)), 1);
    }

    /// Fails if a mark that is taken away or written over with nonsense voids
    /// nothing, or goes on voiding every yes after it.
    #[test]
    fn a_mark_that_is_gone_or_nonsense_is_one_no_and_not_more() {
        let directory = tempfile::tempdir().unwrap();
        let store = store(&directory);
        let window = LaterNo::default();
        window.say(Some(&store));
        let file = directory
            .path()
            .join(HELD_KIND)
            .join(format!("{LATER_NO}.json"));
        std::fs::write(&file, b"{").unwrap();
        assert_eq!(window.heard(Some(&store)), 1);
        assert_eq!(window.heard(Some(&store)), 1);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(window.heard(Some(&store)), 2);
        assert_eq!(window.heard(Some(&store)), 2);
    }

    /// While the mark cannot be read there may be a "no" in it. Fails if a look
    /// then says that nothing came. Not as root.
    #[test]
    fn a_mark_that_cannot_be_read_is_a_no_at_every_look() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let store = store(&directory);
        let window = LaterNo::default();
        window.say(Some(&store));
        let place = directory.path().join(HELD_KIND);
        let mode = |mode| {
            std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(0o000);
        assert_eq!(window.heard(Some(&store)), 1);
        assert_eq!(window.heard(Some(&store)), 2);
        mode(0o700);
        assert_eq!(window.heard(Some(&store)), 2, "it reads again");
    }

    /// The directory takes no file, so nobody can say no in it. Fails if a yes
    /// is told that the mark works, or if the "no" is forgotten. Not as root.
    #[test]
    fn a_mark_that_cannot_be_written_works_for_nobody() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let store = store(&directory);
        let (one, other) = (LaterNo::default(), LaterNo::default());
        let works = |window: &LaterNo| {
            window.turn(Some(&store), Waits::Whole, |alone| {
                window.works(Some(&store), alone.expect("the turn"))
            })
        };
        assert!(works(&one) && works(&other));
        let place = directory.path().join(HELD_KIND);
        let mode = |mode| {
            std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(0o500);
        other.say(Some(&store));
        assert!(!works(&one) && !works(&other));
        assert!(other.is_owed(Some(&store)));
        mode(0o700);
        let before = one.heard(Some(&store));
        assert!(!other.is_owed(Some(&store)), "said late");
        assert!(works(&one) && one.heard(Some(&store)) > before);
    }

    /// A step inside a turn has the turn, and another window does not. Fails if
    /// a thread waits for itself, or if one window has the turn of the other.
    #[test]
    fn a_turn_inside_a_turn_is_the_same_one() {
        let directory = tempfile::tempdir().unwrap();
        let (mine, others) = (store(&directory), store(&directory));
        let (one, other) = (LaterNo::default(), LaterNo::default());
        let inside = one.turn(Some(&mine), Waits::Whole, |outer| {
            assert!(outer.is_some());
            let same = one.turn(Some(&mine), Waits::Whole, |alone| alone.is_some());
            let not = other.turn(Some(&others), Waits::Whole, |alone| {
                // Nor does it wait once more for what it did not get.
                alone.is_some() || other.turn(Some(&others), Waits::Whole, |alone| alone.is_some())
            });
            (same, not)
        });
        assert_eq!(inside, (true, false));
        assert!(other.turn(Some(&others), Waits::Whole, |alone| alone.is_some()));
    }
}
