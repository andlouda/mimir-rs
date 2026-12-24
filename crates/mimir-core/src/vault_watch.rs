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
//! vault is locked for the rest of the run (`Vault::lock_for_good`, reason
//! `CoreEnded`) and the window is told ([`Event::CoreStalled`]), once.
//!
//! No clock is compared for that: the watch counts its own looks. A machine
//! that is suspended, stopped or too loaded to run anything stops the looks
//! as well as the beats, and is no stall.
//!
//! A watch that cannot be started at all locks the vault for good at once:
//! a vault nothing watches does not stay open.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mimir_proto::{Event, VaultLockReason};
use tokio::sync::{mpsc, oneshot};

use crate::screen_lock::Seen;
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
    /// Whether the subscription to logind stands, as its watcher last
    /// said: written here, read by the core for the page.
    pub(crate) screen_lock_watched: Arc<AtomicBool>,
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
        screen_lock_watched: watched.screen_lock_watched,
        events: watched.events,
        sleep_watch: SleepWatch::default(),
    };
    let beat = Beat {
        turns: Arc::clone(&turns),
        ending: Arc::clone(&ending),
        _stop: stop,
    };
    // What a watch that cannot start needs for its one act.
    let unwatched = watch.clone_for_refusal();
    let (pace, screen_lock) = (watched.pace, watched.screen_lock);
    let started = std::thread::Builder::new()
        .name("mimir-vault-watch".to_owned())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build();
            match runtime {
                Ok(runtime) => runtime.block_on(watch.run(
                    Stall::new(pace.stalled_after),
                    pace.every,
                    Looked { turns, ending },
                    screen_lock,
                    stopped,
                )),
                Err(_) => watch.lock_for_good(),
            }
        });
    if started.is_err() {
        unwatched.lock_for_good();
    }
    beat
}

/// What the watch reads of the core at a look.
struct Looked {
    turns: Arc<AtomicU64>,
    ending: Arc<AtomicBool>,
}

/// Counts the looks at which the core had taken no turn.
#[derive(Debug)]
pub(crate) struct Stall {
    after: u32,
    last: Option<u64>,
    still: u32,
    told: bool,
}

impl Stall {
    pub(crate) fn new(after: u32) -> Self {
        Self {
            // A stall after no look at all would be one at the first.
            after: after.max(1),
            last: None,
            still: 0,
            told: false,
        }
    }

    /// One look: `turns` is the count of the core's turns now, `ending`
    /// whether the core has left its loop by itself. True once, at the
    /// look that makes the stall.
    pub(crate) fn look(&mut self, turns: u64, ending: bool) -> bool {
        if ending || self.told {
            return false;
        }
        if self.last == Some(turns) {
            self.still = self.still.saturating_add(1);
        } else {
            self.last = Some(turns);
            self.still = 0;
        }
        if self.still >= self.after {
            self.told = true;
            return true;
        }
        false
    }
}

/// The next thing the watcher of logind has seen; that it watches nothing,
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
    screen_lock_watched: Arc<AtomicBool>,
    events: mpsc::Sender<Event>,
    /// The two clocks at the last look, to notice a suspend.
    sleep_watch: SleepWatch,
}

impl Watch {
    /// The same vault and teller, for the one act of a watch whose thread
    /// could not be started.
    fn clone_for_refusal(&self) -> Self {
        Self {
            vault: self.vault.clone(),
            teller: self.teller.clone(),
            auto_lock: Arc::clone(&self.auto_lock),
            screen_lock_watched: Arc::clone(&self.screen_lock_watched),
            events: self.events.clone(),
            sleep_watch: SleepWatch::default(),
        }
    }

    async fn run(
        mut self,
        mut stall: Stall,
        every: Duration,
        core: Looked,
        mut screen_lock: Option<mpsc::Receiver<Seen>>,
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
                // What logind said: taken at once.
                seen = next_seen(&mut screen_lock) => self.screen_seen(seen),
                _ = look.tick() => {
                    self.look(Instant::now(), crate::vault_lock::boot_time());
                    let turns = core.turns.load(Ordering::Relaxed);
                    if stall.look(turns, core.ending.load(Ordering::SeqCst)) {
                        self.stalled();
                    }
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
        let setting = *self
            .auto_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let watched = self.screen_lock_watched.load(Ordering::SeqCst);
        let (held, _) = crate::vault_lock::in_force(setting, watched);
        let idle =
            crate::vault_lock::limit_of(held).is_some_and(|limit| vault.idle_for(now, limit));
        if let Some(why) = crate::vault_lock::reason_to_lock(vault.is_open(), slept, idle) {
            self.lock(&vault, why);
        }
    }

    /// Takes what the watcher of logind saw (`crate::screen_lock`): whether
    /// it listens, and a screen lock or a suspend, which lock an open vault
    /// whatever time without use is chosen.
    fn screen_seen(&mut self, seen: Seen) {
        let why = match seen {
            Seen::Watching(watching) => {
                self.screen_lock_watched.store(watching, Ordering::SeqCst);
                return;
            }
            Seen::ScreenLocked => VaultLockReason::ScreenLock,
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

    /// The core hangs: the vault is locked for the rest of the run first,
    /// then the window is told, which says so until Mimir is ended. The
    /// word never waits: a window that takes nothing is no reason to keep
    /// this thread from its next look.
    fn stalled(&self) {
        self.lock_for_good();
        let _ = self.events.try_send(Event::CoreStalled {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::{Secret, SecretError};

    const MASTER: &str = "not-a-real-master-password";

    fn watch_of(vault: &Arc<Vault>, events: mpsc::Sender<Event>) -> Watch {
        Watch {
            vault: Some(Arc::clone(vault)),
            teller: None,
            auto_lock: Arc::new(Mutex::new(AutoLockSetting::default())),
            screen_lock_watched: Arc::new(AtomicBool::new(false)),
            events,
            sleep_watch: SleepWatch::default(),
        }
    }

    fn open_vault(place: &std::path::Path) -> Arc<Vault> {
        let vault = Arc::new(Vault::open(&place.join("vault")));
        vault
            .set_up(&Secret::new(MASTER.as_bytes().to_vec()))
            .unwrap();
        assert!(vault.is_open());
        vault
    }

    /// A count that moves is a core that runs, however often it is looked
    /// at; one that stands for as many looks as the pace says is a stall,
    /// said once. Fails if `Stall::look` compares nothing (`self.last ==
    /// Some(turns)` turned into `false`), and if `told` is not kept.
    #[test]
    fn a_core_whose_turns_stand_still_is_stalled_after_the_looks_of_the_pace() {
        let mut stall = Stall::new(3);
        // Runs: every look sees another count.
        for turns in 0..100 {
            assert!(!stall.look(turns, false));
        }
        // Stands: the first look after the last turn only notes it.
        assert!(!stall.look(100, false));
        assert!(!stall.look(100, false));
        assert!(!stall.look(100, false));
        assert!(stall.look(100, false), "the third look without a turn");
        // Said once, also if the core comes back.
        assert!(!stall.look(100, false));
        assert!(!stall.look(101, false));
        assert!(!stall.look(101, false));
    }

    /// One turn between the looks starts the count anew: a slow core is no
    /// stalled one. Fails if `self.still = 0` is taken out of
    /// `Stall::look`.
    #[test]
    fn a_turn_between_the_looks_starts_the_count_anew() {
        let mut stall = Stall::new(3);
        for round in 0..50_u64 {
            assert!(!stall.look(round, false));
            assert!(!stall.look(round, false));
            assert!(!stall.look(round, false));
        }
    }

    /// A core that left its loop by itself takes no turn and is not
    /// stalled. Fails without `ending ||` in `Stall::look`.
    #[test]
    fn a_core_that_ends_by_itself_is_not_stalled() {
        let mut stall = Stall::new(1);
        assert!(!stall.look(7, false));
        for _ in 0..10 {
            assert!(!stall.look(7, true));
        }
    }

    /// What follows a stall: the vault is locked for the rest of the run
    /// before the window hears of it. Fails without `self.lock_for_good()`
    /// in `Watch::stalled`, and without the event there.
    #[test]
    fn a_stall_locks_the_vault_for_good_and_tells_the_window() {
        let place = tempfile::tempdir().unwrap();
        let vault = open_vault(place.path());
        let (events, mut told) = mpsc::channel(4);
        let watch = watch_of(&vault, events);

        watch.stalled();

        assert!(!vault.is_open());
        assert!(matches!(told.try_recv(), Ok(Event::CoreStalled {})));
        let master = Secret::new(MASTER.as_bytes().to_vec());
        assert!(matches!(vault.unlock(&master), Err(SecretError::Locked)));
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
        let master = Secret::new(MASTER.as_bytes().to_vec());

        watch.screen_seen(Seen::ScreenLocked);
        assert!(!vault.is_open());

        vault.unlock(&master).unwrap();
        watch.screen_seen(Seen::Sleeping(None));
        assert!(!vault.is_open());

        // What the watcher of logind says about itself is kept for the
        // core to read.
        watch.screen_seen(Seen::Watching(true));
        assert!(watch.screen_lock_watched.load(Ordering::SeqCst));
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

    /// The thread itself: a core that takes no turn is found, and the
    /// watch ends when the core's end of it is dropped. The pace is short
    /// only so that the test is; nothing else runs that could be late.
    /// Fails if `run` does not call `stalled`.
    #[test]
    fn the_thread_finds_a_core_that_takes_no_turn_and_ends_with_the_beat() {
        let place = tempfile::tempdir().unwrap();
        let vault = open_vault(place.path());
        let (events, mut told) = mpsc::channel(4);
        let beat = start(Watched {
            vault: Some(Arc::clone(&vault)),
            teller: None,
            auto_lock: Arc::new(Mutex::new(AutoLockSetting::default())),
            screen_lock: None,
            screen_lock_watched: Arc::new(AtomicBool::new(false)),
            events,
            pace: Pace {
                every: Duration::from_millis(5),
                stalled_after: 2,
            },
        });
        // No stamp: the core "hangs" from the start.
        let event = told.blocking_recv();
        assert!(matches!(event, Some(Event::CoreStalled {})), "{event:?}");
        assert!(!vault.is_open());
        // The watch holds the only other sender: its end closes the queue.
        drop(beat);
        assert!(told.blocking_recv().is_none());
    }
}
