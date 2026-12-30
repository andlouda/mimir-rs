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
//!
//! # A "no" that cannot be written
//!
//! The window that says it holds a lock on the directory of the marks until it
//! is written, which needs no write: while it stands, no window writes a yes,
//! also once the directory takes files again. A thread tries again every second,
//! whoever asks or does not (finding N2 of the review of `9f0e38b7`).

use std::fs::File;
use std::io::ErrorKind;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
/// How often a "no" that could not be written is tried again.
const TRIED_EVERY: Duration = Duration::from_secs(1);
/// How often, and how far apart, a window tries for the lock that holds every
/// yes back: one that is about to write a yes has it for a moment.
const TRIES: u32 = 5;
/// The same for one that writes its mark, while another one writes its own: a
/// write to the disk long.
const TRIES_TO_WRITE: u32 = 15;
const BETWEEN_TRIES: Duration = Duration::from_millis(2);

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
    /// The directory of the marks, locked while one is owed.
    holds_back: Option<File>,
    /// A thread tries again.
    tried_again: bool,
}

/// The mark, and what this run knows of it.
#[derive(Default)]
pub(crate) struct LaterNo {
    known: Arc<Mutex<Known>>,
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
    pub(crate) fn heard(&self, store: Option<&Arc<Store>>) -> u64 {
        let mut known = lock(&self.known);
        let Some(store) = store else {
            return known.heard;
        };
        known.look(store);
        if known.owed {
            self.write(&mut known, store);
        }
        known.heard
    }

    /// Whether a "no" of another window could be told here at all: asked before
    /// every yes. A mark that is missing or is none is written anew, and beside
    /// it a file of the same kind, for a directory that takes none kept the
    /// "no" of the other window from this one. The word that stands is never
    /// written again: it may be another one by now. And no window may have one it
    /// could not write yet ([`Self::is_held_back`]).
    pub(crate) fn works(&self, store: Option<&Arc<Store>>, turn: Alone<'_>) -> bool {
        let Some(store) = store else {
            return true;
        };
        let mut known = lock(&self.known);
        known.look(store);
        let stands = known.last.as_ref().and_then(Option::as_deref);
        if known.owed || stands.is_none_or(|word| word == NO_MARK) {
            self.write(&mut known, store);
        }
        let probe = HeldNote {
            kind: LATER_NO_ABOUT.to_owned(),
            entry: PROBE_WORD.to_owned(),
        };
        !known.owed
            && stands_as(store) != Stands::Unread
            && store.put(HELD_KIND, PROBE, &probe).is_ok()
            && !self.is_held_back(Some(store), turn)
    }

    /// Whether some window has a "no" it could not write yet, this one or
    /// another. Asked in the turn, so that no two that ask are in each other's
    /// way: before a yes is written, and once more after it.
    pub(crate) fn is_held_back(&self, store: Option<&Arc<Store>>, _turn: Alone<'_>) -> bool {
        let Some(store) = store else {
            return false;
        };
        match marks(store) {
            Ok(directory) => {
                let is_free = directory.try_lock().is_ok();
                if is_free {
                    let _ = directory.unlock();
                }
                !is_free
            }
            // Nobody wrote a mark here yet, and nobody could hold it.
            Err(source) => source.kind() != ErrorKind::NotFound,
        }
    }

    /// Whether a "no" of this window is told nowhere yet. It is tried again
    /// here, and every second by itself.
    pub(crate) fn is_owed(&self, store: Option<&Arc<Store>>) -> bool {
        let mut known = lock(&self.known);
        if let Some(store) = store.filter(|_| known.owed) {
            self.write(&mut known, store);
        }
        known.owed
    }

    /// This window says no. Not a word of its own that is heard afterwards:
    /// what it voids here is counted in memory. Where it cannot be written, no
    /// other window can write a yes either ([`Self::works`]).
    pub(crate) fn say(&self, store: Option<&Arc<Store>>) {
        let Some(store) = store else {
            return;
        };
        self.write(&mut lock(&self.known), store);
    }

    /// Writes the mark, and has a thread try again where that fails.
    fn write(&self, known: &mut Known, store: &Arc<Store>) {
        known.write(store);
        if known.owed && !known.tried_again {
            known.tried_again = self.try_again(store).is_ok();
        }
    }

    /// Tries every second until it is written, or the window is gone.
    fn try_again(&self, store: &Arc<Store>) -> std::io::Result<()> {
        let (known, store) = (Arc::downgrade(&self.known), Arc::downgrade(store));
        let again = move || loop {
            std::thread::sleep(TRIED_EVERY);
            let (Some(known), Some(store)) = (known.upgrade(), store.upgrade()) else {
                return;
            };
            let mut known = lock(&known);
            if known.owed {
                known.write(&store);
            }
            if !known.owed {
                known.tried_again = false;
                return;
            }
        };
        let thread = std::thread::Builder::new().name("mimir-later-no".to_owned());
        thread.spawn(again).map(drop)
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

    /// For [`LaterNo::write`], and for the thread that tries again. Looked at
    /// and written in one step against the other windows: a word of theirs that
    /// came in between would be written over unheard (L1 of the review of
    /// `2e04a65b..a121c498`).
    fn write(&mut self, store: &Store) {
        let one_by_one = self.others_wait(store);
        self.look(store);
        self.owed = !self.is_written(store);
        // Not with the lock in hand: the one below is another one. Given back by
        // name, for a program that is being started may share it for a moment.
        if let Some(directory) = one_by_one {
            let _ = directory.unlock();
        }
        if self.owed {
            self.hold_back(store);
        } else if let Some(directory) = self.holds_back.take() {
            let _ = directory.unlock();
        }
    }

    fn is_written(&mut self, store: &Store) -> bool {
        let Ok(word) = Store::new_id() else {
            return false;
        };
        let note = HeldNote {
            kind: LATER_NO_ABOUT.to_owned(),
            entry: word.clone(),
        };
        let written = store.put(HELD_KIND, LATER_NO, &note).is_ok();
        if written {
            self.last = Some(Some(word));
        }
        written
    }

    /// The directory of the marks with the lock on it, so that no other window
    /// writes one, until the file is dropped. A "no" does not wait for a program
    /// that stands still with it: `None` after a moment, and it is written all
    /// the same. No yes is written meanwhile, and none should be
    /// ([`LaterNo::is_held_back`]). None where this window has that lock
    /// already, for what it owes.
    fn others_wait(&self, store: &Store) -> Option<File> {
        if self.holds_back.is_some() {
            return None;
        }
        let directory = marks(store).ok()?;
        for _ in 0..TRIES_TO_WRITE {
            if directory.try_lock().is_ok() {
                return Some(directory);
            }
            std::thread::sleep(BETWEEN_TRIES);
        }
        None
    }

    /// Holds every yes back, in every window ([`LaterNo::is_held_back`]). Shared,
    /// for another window may have a "no" to tell as well.
    fn hold_back(&mut self, store: &Store) {
        if self.holds_back.is_some() {
            return;
        }
        let Ok(directory) = marks(store) else {
            return;
        };
        for _ in 0..TRIES {
            if directory.try_lock_shared().is_ok() {
                self.holds_back = Some(directory);
                return;
            }
            std::thread::sleep(BETWEEN_TRIES);
        }
    }
}

/// The directory of the marks, for its lock.
fn marks(store: &Store) -> std::io::Result<File> {
    File::open(store.directory().join(HELD_KIND))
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

    /// Two windows say no at the same time, and the first one is between its look
    /// and its write when the other one comes. Fails if that one can write its
    /// word there and then (`Known::others_wait`): it was written over, and the
    /// first window never heard of it.
    #[test]
    fn a_mark_is_looked_at_and_written_in_one_step() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let directory = tempfile::tempdir().unwrap();
        // The directory of the marks is there.
        LaterNo::default().say(Some(&store(&directory)));
        let marks = directory.path().join(HELD_KIND);
        // 1 for a write with the lock on it, 100 for one without.
        let writes = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&writes);
        // A store asks for the time right before it writes.
        let mine = Store::open_with_clock(directory.path(), move || {
            let is_free = File::open(&marks).unwrap().try_lock().is_ok();
            counted.fetch_add(if is_free { 100 } else { 1 }, Ordering::SeqCst);
            1_000_000
        });
        let mine = Arc::new(mine.unwrap());
        let (one, other) = (LaterNo::default(), LaterNo::default());
        one.say(Some(&mine));
        let writes = writes.load(Ordering::SeqCst);
        assert!((1..100).contains(&writes), "{writes}");
        other.say(Some(&store(&directory)));
        assert_eq!(one.heard(Some(&mine)), 1);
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
        // Before it can be written: from then on it may be at any moment.
        let before = one.heard(Some(&store));
        mode(0o700);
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
