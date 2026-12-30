//! The watch over the vault, on a thread of its own (finding R2 of the
//! audit of robustness; `docs/SPEC.md`, "Ein Kern, der hängt").
//!
//! Before, everything that locks the vault by itself was a branch of the
//! loop of the core's task: the time without use, a suspend, a screen
//! lock. A core that stood still (a start of a process that did not come
//! back, a lock nobody gave back) left the vault open for the rest of the
//! run, without a word. A core that dies was covered
//! (`crate::vault_lock::OpenWithTheCore`); one that hangs was not.
//!
//! Now the three reasons live here, on a thread with a small runtime of its
//! own that shares nothing with the task it watches: no queue of the core,
//! no worker of the core's runtime, no lock of the core's state. The core's
//! loop does one thing for it: it counts its turns ([`Beat::stamp`]). The
//! watch looks at that count at every look; a count that has not moved for
//! [`Pace::stalled_after`] looks in a row is a core that hangs. Then the
//! vault is locked (reason `CoreEnded`) and the window is told
//! ([`Event::CoreStalled`]); when the count moves again the window is told
//! that too ([`Event::CoreRecovered`]).
//!
//! A stall locks in the ordinary way, not for the rest of the run (finding
//! WT-M4 of the review of 25 December 2026): a slow disk or a machine that
//! swaps can hold the core's task for half a minute without anything being
//! wrong, and a vault that then stayed shut until a restart would cost every
//! pane that is not in tmux. Nothing is lost by it: the watch locks at every
//! stall from its own thread whatever the core does, and opening the vault
//! again needs the core to answer and the user's proof.
//!
//! No clock is compared for a stall: the watch counts its own looks. A
//! machine that is suspended or stopped stops the looks as well as the
//! beats.
//!
//! Nothing the watch does waits for a disk: it reads two clocks of the
//! kernel, asks the vault what it holds in memory, and locks, which wipes
//! memory and tells listeners that hand their own disk work to other
//! threads (`LockTeller::locked`). A word for the window that finds its
//! queue full is kept and tried again at every look, never waited for.
//!
//! A watch that cannot run locks the vault for the rest of the run, and
//! says so ([`Event::VaultWatchFailed`]): one that cannot be started, and
//! one whose thread panics (a listener of a lock runs on this thread;
//! finding WT-M5). A vault nothing watches does not stay open.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mimir_proto::{Event, VaultAutoLock, VaultLockReason};
use tokio::sync::{mpsc, oneshot};

use crate::screen_lock::Seen;
use crate::screen_sources::{LockSource, ScreenLocks};
use crate::secrets::Vault;
use crate::vault_lock::{AutoLockSetting, LockTeller, SleepWatch};

/// How often the watch looks, and after how many looks without a turn of
/// the core it calls the core stalled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pace {
    /// The time between two looks. The core's loop takes a turn at least
    /// this often, also when nothing asks it anything.
    pub every: Duration,
    /// Looks in a row without a turn of the core that make a stall. Well
    /// above one: the core's own turn and a look may fall either way
    /// around, and a loaded machine is no stall.
    pub stalled_after: u32,
}

impl Default for Pace {
    /// A look every five seconds; half a minute without a turn is a stall.
    /// Nothing on the core's task takes that long: it never waits for a
    /// disk, a key or a program (`State::handle`).
    fn default() -> Self {
        Self {
            every: crate::vault_lock::WATCH_EVERY,
            stalled_after: 6,
        }
    }
}

/// The core's end of the watch. The task of the core holds it for as long
/// as it runs; dropping it ends the watch.
pub(crate) struct Beat {
    turns: Arc<AtomicU64>,
    ending: Arc<AtomicBool>,
    /// Dropped with this: the watch ends then.
    _stop: oneshot::Sender<()>,
}

impl Beat {
    /// One turn of the core's loop.
    pub(crate) fn stamp(&self) {
        self.turns.fetch_add(1, Ordering::Relaxed);
    }

    /// The core has left its loop and ends what it holds, within its own
    /// deadlines: no turn comes any more, and that is no stall. The watch
    /// goes on locking by time, at a suspend and at a screen lock until
    /// this is dropped.
    pub(crate) fn ending(&self) {
        self.ending.store(true, Ordering::SeqCst);
    }
}

/// What the watch is given at the start of a core.
pub(crate) struct Watched {
    pub(crate) vault: Option<Arc<Vault>>,
    pub(crate) teller: Option<Arc<LockTeller>>,
    /// The setting of the time without use, shared with the core, which
    /// writes it where the user chooses.
    pub(crate) auto_lock: Arc<Mutex<AutoLockSetting>>,
    /// What the watcher of logind says (`crate::screen_lock`).
    pub(crate) screen_lock: Option<mpsc::Receiver<Seen>>,
    /// What the watcher of the desktop's screen saver says
    /// (`crate::screen_saver`).
    pub(crate) screen_saver: Option<mpsc::Receiver<Seen>>,
    /// Which of the two subscriptions stands, as its watcher last said, and
    /// whether a lock was heard there: written here, read by the core for
    /// the page.
    pub(crate) screen_locks: Arc<ScreenLocks>,
    pub(crate) events: mpsc::Sender<Event>,
    pub(crate) pace: Pace,
}

/// Starts the watch on a thread of its own.
pub(crate) fn start(watched: Watched) -> Beat {
    let turns = Arc::new(AtomicU64::new(0));
    let ending = Arc::new(AtomicBool::new(false));
    let (stop, stopped) = oneshot::channel();
    let watch = Watch {
        vault: watched.vault,
        teller: watched.teller,
        auto_lock: watched.auto_lock,
        screen_locks: watched.screen_locks,
        events: watched.events,
        sleep_watch: SleepWatch::default(),
        told_stalled: false,
        owes_time_word: false,
    };
    let beat = Beat {
        turns: Arc::clone(&turns),
        ending: Arc::clone(&ending),
        _stop: stop,
    };
    // What a watch that cannot run needs for its one act: once for a
    // thread that cannot be started, once for one that fails.
    let unstarted = watch.clone_for_refusal();
    let failed = watch.clone_for_refusal();
    let pace = watched.pace;
    let said = Said {
        logind: watched.screen_lock,
        saver: watched.screen_saver,
    };
    let started = std::thread::Builder::new()
        .name("mimir-vault-watch".to_owned())
        .spawn(move || {
            // A panic in here would end the thread and leave a vault that
            // nothing locks, without a word: caught, and answered as a
            // watch that cannot run.
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build();
                match runtime {
                    Ok(runtime) => {
                        runtime.block_on(watch.run(
                            Stall::new(pace.stalled_after),
                            pace.every,
                            Looked { turns, ending },
                            said,
                            stopped,
                        ));
                        true
                    }
                    Err(_) => false,
                }
            }));
            if !matches!(ran, Ok(true)) {
                failed.unwatched();
            }
        });
    if started.is_err() {
        unstarted.unwatched();
    }
    beat
}

/// What the watch reads of the core at a look.
struct Looked {
    turns: Arc<AtomicU64>,
    ending: Arc<AtomicBool>,
}

/// What the two watchers of a screen lock say to the watch.
struct Said {
    logind: Option<mpsc::Receiver<Seen>>,
    saver: Option<mpsc::Receiver<Seen>>,
}

/// What a look at the core's turns says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Core {
    /// Nothing new: it runs, or it stands as it did at the last look.
    AsBefore,
    /// It has stood for as many looks as make a stall: said at that look.
    Stalled,
    /// It was stalled and has taken a turn again.
    Back,
}

/// Counts the looks at which the core had taken no turn.
#[derive(Debug)]
pub(crate) struct Stall {
    after: u32,
    last: Option<u64>,
    still: u32,
    stalled: bool,
}

impl Stall {
    pub(crate) fn new(after: u32) -> Self {
        Self {
            // A stall after no look at all would be one at the first.
            after: after.max(1),
            last: None,
            still: 0,
            stalled: false,
        }
    }

    /// Whether the core counts as stalled right now.
    pub(crate) fn is_stalled(&self) -> bool {
        self.stalled
    }

    /// One look: `turns` is the count of the core's turns now, `ending`
    /// whether the core has left its loop by itself.
    pub(crate) fn look(&mut self, turns: u64, ending: bool) -> Core {
        if ending {
            return Core::AsBefore;
        }
        if self.last == Some(turns) {
            self.still = self.still.saturating_add(1);
        } else {
            self.last = Some(turns);
            self.still = 0;
            if self.stalled {
                self.stalled = false;
                return Core::Back;
            }
        }
        if !self.stalled && self.still >= self.after {
            self.stalled = true;
            return Core::Stalled;
        }
        Core::AsBefore
    }
}

/// The next thing a watcher of a screen lock has seen; that it watches nothing,
/// once, when it has ended. Without a watcher this never comes.
pub(crate) async fn next_seen(screen_lock: &mut Option<mpsc::Receiver<Seen>>) -> Seen {
    if let Some(receiver) = screen_lock {
        if let Some(seen) = receiver.recv().await {
            return seen;
        }
        // The watcher itself has ended, which it does not do by itself
        // while the core is there: nothing hears a screen lock any more,
        // and the time without use has to hold again.
        *screen_lock = None;
        return Seen::Watching(false);
    }
    std::future::pending().await
}

struct Watch {
    vault: Option<Arc<Vault>>,
    teller: Option<Arc<LockTeller>>,
    auto_lock: Arc<Mutex<AutoLockSetting>>,
    screen_locks: Arc<ScreenLocks>,
    events: mpsc::Sender<Event>,
    /// The two clocks at the last look, to notice a suspend.
    sleep_watch: SleepWatch,
    /// Whether the window was told that the core is stalled, and not yet
    /// that it is back. A word that finds the window's queue full is tried
    /// again at every look until this says what is true.
    told_stalled: bool,
    /// The window is to be told that the vault locks by time again, and its
    /// queue has not taken that yet.
    owes_time_word: bool,
}

impl Watch {
    /// The same vault and teller, for the one act of a watch whose thread
    /// could not be started.
    fn clone_for_refusal(&self) -> Self {
        Self {
            vault: self.vault.clone(),
            teller: self.teller.clone(),
            auto_lock: Arc::clone(&self.auto_lock),
            screen_locks: Arc::clone(&self.screen_locks),
            events: self.events.clone(),
            sleep_watch: SleepWatch::default(),
            told_stalled: false,
            owes_time_word: false,
        }
    }

    async fn run(
        mut self,
        mut stall: Stall,
        every: Duration,
        core: Looked,
        mut said: Said,
        mut stopped: oneshot::Receiver<()>,
    ) {
        // A pace of no time at all would spin.
        let mut look = tokio::time::interval(every.max(Duration::from_millis(1)));
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                // The core is gone, with whatever it did to the vault at
                // its end (`OpenWithTheCore`).
                _ = &mut stopped => return,
                // What logind or the screen saver said: taken at once.
                seen = next_seen(&mut said.logind) => self.screen_seen(LockSource::Logind, seen),
                seen = next_seen(&mut said.saver) => {
                    self.screen_seen(LockSource::ScreenSaver, seen);
                }
                _ = look.tick() => {
                    self.say_time_counts();
                    self.look(Instant::now(), crate::vault_lock::boot_time());
                    let turns = core.turns.load(Ordering::Relaxed);
                    stall.look(turns, core.ending.load(Ordering::SeqCst));
                    self.core_seen(stall.is_stalled());
                }
            }
        }
    }

    /// Locks the vault if its time without use is over or the machine was
    /// suspended since the last look. It reads no disk (the clock of the
    /// boot is the kernel's).
    fn look(&mut self, now: Instant, boot: Option<Duration>) {
        let slept = self.sleep_watch.look(now, boot);
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let idle = crate::vault_lock::limit_of(self.held())
            .is_some_and(|limit| vault.idle_for(now, limit));
        if let Some(why) = crate::vault_lock::reason_to_lock(vault.is_open(), slept, idle) {
            self.lock(&vault, why);
        }
    }

    /// The time without use that holds now, by the setting and what was heard
    /// of a screen lock ([`crate::vault_lock::in_force`]).
    fn held(&self) -> VaultAutoLock {
        let setting = *self
            .auto_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        crate::vault_lock::in_force(setting, self.screen_locks.heard()).0
    }

    /// Tells the window that the vault locks by time again, if that is owed
    /// and still so. A word its queue does not take is tried again at the
    /// next look.
    fn say_time_counts(&mut self) {
        if self.owes_time_word {
            self.owes_time_word = self.held().minutes().is_some()
                && self
                    .events
                    .try_send(Event::VaultTimeCountsAgain {})
                    .is_err();
        }
    }

    /// Takes what a watcher of a screen lock saw (`crate::screen_lock`,
    /// `crate::screen_saver`): whether it listens, and a screen lock or a
    /// suspend, which lock an open vault whatever time without use is chosen.
    fn screen_seen(&mut self, source: LockSource, seen: Seen) {
        let why = match seen {
            Seen::Watching(watching) => {
                // "Never by time" ends with the subscription that heard a
                // lock, and the window is told once.
                let never = self.held().minutes().is_none();
                self.screen_locks.listening(source, watching);
                if never && self.held().minutes().is_some() {
                    self.owes_time_word = true;
                    self.say_time_counts();
                }
                return;
            }
            Seen::ScreenLocked => {
                self.screen_locks.heard_from(source);
                VaultLockReason::ScreenLock
            }
            // Read and not heard: it says nothing of whether a lock is told.
            Seen::FoundLocked => VaultLockReason::ScreenLock,
            Seen::Sleeping(delay) => {
                self.lock_if_open(VaultLockReason::Suspend);
                // Only now may the machine sleep: logind waited for this
                // (finding L5 of the third review).
                drop(delay);
                return;
            }
        };
        self.lock_if_open(why);
    }

    fn lock_if_open(&self, why: VaultLockReason) {
        if let Some(vault) = self.vault.clone().filter(|vault| vault.is_open()) {
            self.lock(&vault, why);
        }
    }

    /// Locks the vault and says so, as the core does
    /// ([`LockTeller::because`]).
    fn lock(&self, vault: &Vault, why: VaultLockReason) {
        match &self.teller {
            Some(teller) => teller.because(why, || vault.lock()),
            None => vault.lock(),
        }
    }

    /// The vault does not open again in this run. Told as a lock only if
    /// it was open.
    fn lock_for_good(&self) {
        let Some(vault) = &self.vault else {
            return;
        };
        match &self.teller {
            Some(teller) => teller.because(VaultLockReason::CoreEnded, || vault.lock_for_good()),
            None => vault.lock_for_good(),
        }
    }

    /// Takes whether the core counts as stalled at this look. A stall
    /// locks the vault, in the ordinary way, before the window hears of it;
    /// for as long as it lasts every look locks again whatever is open (an
    /// opening that was under way when the core stopped turning). The
    /// window is told when that changes, and a word its queue did not take
    /// is tried again at the next look, never waited for.
    fn core_seen(&mut self, stalled: bool) {
        if stalled {
            self.lock_if_open(VaultLockReason::CoreEnded);
        }
        if stalled != self.told_stalled {
            let word = if stalled {
                Event::CoreStalled {}
            } else {
                Event::CoreRecovered {}
            };
            if self.events.try_send(word).is_ok() {
                self.told_stalled = stalled;
            }
        }
    }

    /// The one act of a watch that cannot run: the vault is locked for the
    /// rest of the run, then the window is told. A listener of the lock
    /// that panics (it may be what ended the watch) does not keep the word
    /// from the window; the key is out of memory before any listener runs
    /// (`Vault::lock`).
    fn unwatched(&self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.lock_for_good()));
        let _ = self.events.try_send(Event::VaultWatchFailed {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::{HeldCopy, Secret, SecretError};

    const MASTER: &str = "not-a-real-master-password";

    fn master() -> Secret {
        Secret::new(MASTER.as_bytes().to_vec())
    }

    fn watch_of(vault: &Arc<Vault>, events: mpsc::Sender<Event>) -> Watch {
        Watch {
            vault: Some(Arc::clone(vault)),
            teller: None,
            auto_lock: Arc::new(Mutex::new(AutoLockSetting::default())),
            screen_locks: Arc::default(),
            events,
            sleep_watch: SleepWatch::default(),
            told_stalled: false,
            owes_time_word: false,
        }
    }

    fn open_vault(place: &std::path::Path) -> Arc<Vault> {
        let vault = Arc::new(Vault::open(&place.join("vault")));
        vault.set_up(&master()).unwrap();
        assert!(vault.is_open());
        vault
    }

    /// A count that moves is a core that runs, however often it is looked
    /// at; one that stands for as many looks as the pace says is a stall,
    /// said at that look and not again; a turn after it is said as well,
    /// and the next stall is found anew. Fails if `Stall::look` compares
    /// nothing (`self.last == Some(turns)` turned into `false`), and if a
    /// stall is not remembered (`self.stalled`).
    #[test]
    fn a_core_whose_turns_stand_still_is_stalled_until_it_turns_again() {
        let mut stall = Stall::new(3);
        for turns in 0..100 {
            assert_eq!(stall.look(turns, false), Core::AsBefore);
        }
        // Stands: the first look after the last turn only notes it.
        assert_eq!(stall.look(100, false), Core::AsBefore);
        assert_eq!(stall.look(100, false), Core::AsBefore);
        assert_eq!(stall.look(100, false), Core::AsBefore);
        assert_eq!(stall.look(100, false), Core::Stalled);
        assert!(stall.is_stalled());
        assert_eq!(stall.look(100, false), Core::AsBefore);
        assert!(stall.is_stalled());
        // It turns again.
        assert_eq!(stall.look(101, false), Core::Back);
        assert!(!stall.is_stalled());
        // And stands again: found again.
        assert_eq!(stall.look(101, false), Core::AsBefore);
        assert_eq!(stall.look(101, false), Core::AsBefore);
        assert_eq!(stall.look(101, false), Core::Stalled);
    }

    /// One turn between the looks starts the count anew: a slow core is no
    /// stalled one. Fails if `self.still = 0` is taken out of
    /// `Stall::look`.
    #[test]
    fn a_turn_between_the_looks_starts_the_count_anew() {
        let mut stall = Stall::new(3);
        for round in 0..50_u64 {
            assert_eq!(stall.look(round, false), Core::AsBefore);
            assert_eq!(stall.look(round, false), Core::AsBefore);
            assert_eq!(stall.look(round, false), Core::AsBefore);
        }
    }

    /// A core that left its loop by itself takes no turn and is not
    /// stalled. Fails without the look at `ending` in `Stall::look`.
    #[test]
    fn a_core_that_ends_by_itself_is_not_stalled() {
        let mut stall = Stall::new(1);
        assert_eq!(stall.look(7, false), Core::AsBefore);
        for _ in 0..10 {
            assert_eq!(stall.look(7, true), Core::AsBefore);
        }
    }

    /// Finding WT-M4: a stall locked the vault for the rest of the run,
    /// also a false one on a slow disk. Now it locks in the ordinary way,
    /// before the window hears of it, and the vault opens again with the
    /// user's proof; the window hears when the core is back. Fails if
    /// `core_seen` calls `lock_for_good`, and without the lock there.
    #[test]
    fn a_stall_locks_the_vault_and_it_opens_again_with_the_users_proof() {
        let place = tempfile::tempdir().unwrap();
        let vault = open_vault(place.path());
        let (events, mut told) = mpsc::channel(4);
        let mut watch = watch_of(&vault, events);

        watch.core_seen(true);
        assert!(!vault.is_open());
        assert!(matches!(told.try_recv(), Ok(Event::CoreStalled {})));
        // Said once for one stall.
        watch.core_seen(true);
        assert!(told.try_recv().is_err());

        // The core turns again: said, and the vault opens as ever.
        watch.core_seen(false);
        assert!(matches!(told.try_recv(), Ok(Event::CoreRecovered {})));
        vault.unlock(&master()).unwrap();
        assert!(vault.is_open());

        // While a stall lasts, what was opened meanwhile is locked at the
        // next look.
        watch.core_seen(true);
        vault.unlock(&master()).unwrap();
        watch.core_seen(true);
        assert!(!vault.is_open());
    }

    /// The word of a stall is not lost in a full queue: it is tried again
    /// at every look, and the window always ends up knowing what is true.
    /// Fails if `core_seen` counts a word as told that the queue did not
    /// take (`self.told_stalled = stalled` outside the `is_ok()`).
    #[test]
    fn the_word_of_a_stall_waits_for_room_in_the_windows_queue() {
        let place = tempfile::tempdir().unwrap();
        let vault = open_vault(place.path());
        let (events, mut told) = mpsc::channel(1);
        events.try_send(Event::KeyWaits {}).unwrap();
        let mut watch = watch_of(&vault, events);

        watch.core_seen(true);
        watch.core_seen(true);
        assert!(matches!(told.try_recv(), Ok(Event::KeyWaits {})));
        assert!(told.try_recv().is_err(), "nothing was waited for");
        // Room now: the next look brings the word.
        watch.core_seen(true);
        assert!(matches!(told.try_recv(), Ok(Event::CoreStalled {})));

        // Back, stalled and back again while the queue is full: the window
        // knows of a stall, so it hears that the core is back.
        watch.events.try_send(Event::KeyWaits {}).unwrap();
        watch.core_seen(false);
        watch.core_seen(true);
        watch.core_seen(false);
        assert!(matches!(told.try_recv(), Ok(Event::KeyWaits {})));
        watch.core_seen(false);
        assert!(matches!(told.try_recv(), Ok(Event::CoreRecovered {})));
        watch.core_seen(false);
        assert!(told.try_recv().is_err());
    }

    /// A screen lock and a suspend lock the open vault from this thread's
    /// side alone: no core is there to pass them on. Fails if
    /// `Watch::screen_seen` does not lock.
    #[test]
    fn a_screen_lock_and_a_suspend_lock_without_a_core() {
        let place = tempfile::tempdir().unwrap();
        let vault = open_vault(place.path());
        let (events, _told) = mpsc::channel(4);
        let mut watch = watch_of(&vault, events);

        for source in SOURCES {
            for seen in [Seen::ScreenLocked, Seen::FoundLocked, Seen::Sleeping(None)] {
                assert!(vault.is_open());
                watch.screen_seen(source, seen);
                assert!(!vault.is_open(), "{source:?}");
                vault.unlock(&master()).unwrap();
            }
            // What the watchers say about themselves is kept for the core to
            // read.
            watch.screen_seen(source, Seen::Watching(true));
            assert!(watch.screen_locks.stands(source));
        }
    }

    const SOURCES: [LockSource; 2] = [LockSource::Logind, LockSource::ScreenSaver];

    /// "Only on screen lock and suspend" counted as "never by time" as soon as
    /// a subscription stood: with a locker that tells nobody, only a suspend
    /// locked the vault. Now the time holds until a lock is heard, and again
    /// once the source that heard it is gone, which the window is told once.
    ///
    /// Fails if `held` asks whether a source stands and not whether it was
    /// heard, if a screen that was found locked counts as heard, if a lost
    /// subscription keeps what it heard, or if the word is said at every look.
    #[test]
    fn never_by_time_holds_from_the_first_lock_heard_to_the_end_of_that_source() {
        let place = tempfile::tempdir().unwrap();
        let vault = open_vault(place.path());
        let hour = Duration::from_secs(3_600);
        for source in SOURCES {
            let (events, mut told) = mpsc::channel(4);
            let mut watch = watch_of(&vault, events);
            *watch.auto_lock.lock().unwrap() =
                AutoLockSetting::chosen_in_window(VaultAutoLock::OnlyScreenLockAndSuspend);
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
            // Neither a second try that fails nor one that stands says it
            // again, and what was heard before is over.
            for stands in [false, true] {
                watch.screen_seen(source, Seen::Watching(stands));
                watch.say_time_counts();
                assert!(told.try_recv().is_err());
                assert!(locks_after_an_hour(&mut watch), "{source:?} again");
            }
        }
    }

    /// Fails if the word is lost in a full queue, if it is said although a
    /// lock was heard anew meanwhile, or if it is said where the user chose a
    /// time.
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

        *watch.auto_lock.lock().unwrap() =
            AutoLockSetting::chosen_in_window(VaultAutoLock::OnlyScreenLockAndSuspend);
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

    /// A suspend the two clocks show locks at the next look. Fails if
    /// `Watch::look` does not ask the sleep watch.
    #[test]
    fn a_suspend_seen_by_the_clocks_locks_at_the_next_look() {
        let place = tempfile::tempdir().unwrap();
        let vault = open_vault(place.path());
        let (events, _told) = mpsc::channel(4);
        let mut watch = watch_of(&vault, events);
        let now = Instant::now();

        watch.look(now, Some(Duration::from_secs(1_000)));
        assert!(vault.is_open());
        // The clock that counts a suspend ran an hour ahead of the other.
        watch.look(now, Some(Duration::from_secs(4_600)));
        assert!(!vault.is_open());
    }

    fn started(
        vault: &Arc<Vault>,
        seen: Option<mpsc::Receiver<Seen>>,
        stalled_after: u32,
    ) -> (Beat, mpsc::Receiver<Event>) {
        let (events, told) = mpsc::channel(4);
        let beat = start(Watched {
            vault: Some(Arc::clone(vault)),
            teller: None,
            auto_lock: Arc::new(Mutex::new(AutoLockSetting::default())),
            screen_lock: seen,
            screen_saver: None,
            screen_locks: Arc::default(),
            events,
            pace: Pace {
                every: Duration::from_millis(5),
                stalled_after,
            },
        });
        (beat, told)
    }

    /// The thread itself: a core that takes no turn is found, and the
    /// watch ends when the core's end of it is dropped. The pace is short
    /// only so that the test is; nothing else runs that could be late.
    /// Fails if `run` does not hand its look to `core_seen`.
    #[test]
    fn the_thread_finds_a_core_that_takes_no_turn_and_ends_with_the_beat() {
        let place = tempfile::tempdir().unwrap();
        let vault = open_vault(place.path());
        // No stamp: the core "hangs" from the start.
        let (beat, mut told) = started(&vault, None, 2);
        let event = told.blocking_recv();
        assert!(matches!(event, Some(Event::CoreStalled {})), "{event:?}");
        assert!(!vault.is_open());
        // The watch holds the only other sender: its end closes the queue.
        drop(beat);
        assert!(told.blocking_recv().is_none());
    }

    /// Something that ends with a lock of the vault and panics there.
    struct Panics;

    impl HeldCopy for Panics {
        fn end(&self) {
            panic!("a listener of a lock fails, for a test");
        }
    }

    /// Finding WT-M5: a panic on the watch's thread (a listener of a lock
    /// runs there) ended the thread without a word, and nothing locked the
    /// vault for the rest of the run. Now the vault is locked for good and
    /// the window is told. Fails without the `catch_unwind` in `start`.
    #[test]
    fn a_watch_whose_thread_panics_locks_the_vault_for_good_and_says_so() {
        let place = tempfile::tempdir().unwrap();
        let vault = open_vault(place.path());
        let listener: Arc<dyn HeldCopy> = Arc::new(Panics);
        vault.tell_on_lock(Arc::downgrade(&listener));
        let (seen, sees) = mpsc::channel(1);
        // No stall in this test: the one lock is the screen's.
        let (beat, mut told) = started(&vault, Some(sees), u32::MAX);

        // The screen is locked: the watch locks, and the listener panics
        // on the watch's thread.
        seen.blocking_send(Seen::ScreenLocked).unwrap();

        let mut events = Vec::new();
        while let Some(event) = told.blocking_recv() {
            let failed = event == Event::VaultWatchFailed {};
            events.push(event);
            if failed {
                break;
            }
        }
        assert!(
            events.contains(&Event::VaultWatchFailed {}),
            "the watch died without a word: {events:?}"
        );
        assert!(!vault.is_open());
        assert!(matches!(vault.unlock(&master()), Err(SecretError::Locked)));
        drop(beat);
    }
}
