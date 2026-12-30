//! When "only on screen lock and suspend" counts as "never by time", as the
//! watch over the vault goes by it (`docs/SPEC.md`, "Erst gehört, dann
//! geglaubt").

use super::tests::{master, open_vault, watch_of, SOURCES};
use super::*;

const ONLY: VaultAutoLock = VaultAutoLock::OnlyScreenLockAndSuspend;

/// "Only on screen lock and suspend" counted as "never by time" as soon as a
/// subscription stood: with a locker that tells nobody, only a suspend locked
/// the vault. Now the time holds until a lock is heard, and again once the
/// source that heard it is gone, which the window is told once.
///
/// Fails if `held` asks whether a source stands and not whether it was heard,
/// if a screen that was found locked counts as heard, if a lost subscription
/// keeps what it heard, or if the word is said at every look.
#[test]
fn never_by_time_holds_from_the_first_lock_heard_to_the_end_of_that_source() {
    let place = tempfile::tempdir().unwrap();
    let vault = open_vault(place.path());
    let hour = Duration::from_secs(3_600);
    for source in SOURCES {
        let (events, mut told) = mpsc::channel(4);
        let mut watch = watch_of(&vault, events);
        *watch.auto_lock.lock().unwrap() = AutoLockSetting::chosen_in_window(ONLY);
        let locks_after_an_hour = |watch: &mut Watch| {
            if !vault.is_open() {
                vault.unlock(&master()).unwrap();
            }
            watch.look(Instant::now() + hour, None);
            !vault.is_open()
        };
        watch.screen_seen(source, Seen::Watching(true));
        assert!(locks_after_an_hour(&mut watch), "{source:?} stands");
        watch.screen_seen(source, Seen::FoundLocked);
        assert!(locks_after_an_hour(&mut watch), "{source:?} was read");

        watch.screen_seen(source, Seen::ScreenLocked);
        assert!(!locks_after_an_hour(&mut watch), "{source:?} was heard");
        assert!(told.try_recv().is_err(), "nothing was lost yet");

        watch.screen_seen(source, Seen::Watching(false));
        assert_eq!(told.try_recv(), Ok(Event::VaultTimeCountsAgain {}));
        assert!(locks_after_an_hour(&mut watch), "{source:?} is gone");
        // Neither a second try that fails nor one that stands says it again,
        // and what was heard before is over.
        for stands in [false, true] {
            watch.screen_seen(source, Seen::Watching(stands));
            watch.say_time_counts();
            assert!(told.try_recv().is_err());
            assert!(locks_after_an_hour(&mut watch), "{source:?} again");
        }
    }
}

/// Fails if the word is lost in a full queue, if it is said although a lock was
/// heard anew meanwhile, or if it is said where the user chose a time.
#[test]
fn the_word_that_the_time_counts_again_waits_and_is_said_only_while_true() {
    let place = tempfile::tempdir().unwrap();
    let vault = open_vault(place.path());
    let (events, mut told) = mpsc::channel(1);
    let mut watch = watch_of(&vault, events);
    let source = LockSource::Logind;
    let heard_and_lost = |watch: &mut Watch| {
        watch.screen_seen(source, Seen::Watching(true));
        watch.screen_seen(source, Seen::ScreenLocked);
        watch.screen_seen(source, Seen::Watching(false));
    };
    // A time is chosen: nothing changes with the source.
    heard_and_lost(&mut watch);
    assert!(told.try_recv().is_err());

    *watch.auto_lock.lock().unwrap() = AutoLockSetting::chosen_in_window(ONLY);
    watch.events.try_send(Event::KeyWaits {}).unwrap();
    heard_and_lost(&mut watch);
    assert_eq!(told.try_recv(), Ok(Event::KeyWaits {}));
    assert!(told.try_recv().is_err());
    watch.say_time_counts();
    assert_eq!(told.try_recv(), Ok(Event::VaultTimeCountsAgain {}));

    watch.events.try_send(Event::KeyWaits {}).unwrap();
    heard_and_lost(&mut watch);
    watch.screen_seen(source, Seen::Watching(true));
    watch.screen_seen(source, Seen::ScreenLocked);
    assert_eq!(told.try_recv(), Ok(Event::KeyWaits {}));
    watch.say_time_counts();
    assert!(told.try_recv().is_err(), "it does not lock by time now");
}
