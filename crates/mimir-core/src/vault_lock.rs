//! When the vault locks itself (`docs/SPEC.md`, "Selbstsperre des
//! Tresors"; owner's decision D2: "30m"): the setting of the time without
//! use, the watch for a suspend, and the entries of the log about it.
//!
//! The vault itself knows when it was used and wipes what it holds when it
//! is locked (`crate::secrets::Vault::lock`); the core looks every
//! [`WATCH_EVERY`] whether the time is over or the machine was suspended,
//! and locks it then. A screen lock, and a suspend as logind announces it,
//! come from the watcher of logind on the system bus
//! (`crate::screen_lock`), and the core locks the open vault at once.
//!
//! # A suspend, without D-Bus
//!
//! Linux has two clocks that count from the start of the machine and are
//! never set: `CLOCK_MONOTONIC` (what `std::time::Instant` reads) stands
//! still while the machine is suspended, `CLOCK_BOOTTIME` (what
//! `/proc/uptime` says) runs on. Between two looks both move alike while the
//! machine runs, also under load and while the clock of the day is set;
//! after a suspend the second has run ahead of the first by as long as the
//! machine slept. More than [`SUSPEND_GAP`] of that is a suspend
//! ([`SleepWatch`]). This works also where logind cannot be reached. A
//! screen lock without a suspend cannot be seen this way: that is heard
//! from logind (`crate::screen_lock`).
//!
//! # The setting
//!
//! An entry of the kind of the settings of the window ([`SETTING_KIND`],
//! the same form: a key and a value), with the key [`AUTO_LOCK_KEY`] and
//! the word of a [`VaultAutoLock`] as its value. No entry, `null`, or a
//! value that is no such word is the default of 30 minutes: what cannot be
//! read never keeps the vault open longer. The setting is no secret.
//!
//! It decides how long the vault stays open, so it counts as it is only
//! with its seal ([`crate::seal`]; finding M7 of the third review): the
//! window seals it when the user chooses, at once or at the next opening
//! of the vault in this run. A choice longer than the default without its
//! seal (or while the seals cannot be read) holds only as the default: a
//! program of the user's that writes the entry cannot keep the vault open
//! longer by it. A shorter one holds as it is: it only makes the vault
//! lock sooner. "Only on screen lock and suspend" holds only once this run
//! has really heard a screen lock, and as long as the subscription that heard
//! it stands (`crate::screen_sources`); otherwise the default holds
//! ([`in_force`]). The page says which holds and why.
//!
//! # Of several entries, the sealed one (finding N9 of the fourth review)
//!
//! Before, of several entries the one changed last counted, sealed or not:
//! an entry without its seal written later, or the sealed one deleted,
//! turned a sealed choice of 5 minutes into the default of 30. Now:
//!
//! - An entry that carries its seal counts (of several, the one changed
//!   last). An entry without its seal beside it may only shorten what
//!   holds, never lengthen it ([`AutoLockSetting::unsealed_shortest`]).
//! - The seal of the choice keeps its word in the index of the seals, as
//!   the seals of the user's patterns do (`crate::seal`, `keeps_content`).
//!   A sealed choice whose entry is gone, or says something else than its
//!   seal keeps, is therefore known ([`AutoLockSetting::sealed_changed`]):
//!   then the strictest of what is known holds, the shorter of that choice
//!   and the default, and an entry without its seal may only shorten that
//!   further. The page says so.
//! - The user's choice in the window is written into one entry and sealed,
//!   and every other entry of the setting is deleted with its seal
//!   ([`save_auto_lock`]), so that nothing old or planted counts beside it.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use mimir_proto::{Event, VaultAutoLock, VaultAutoLockHeld, VaultAutoLockWhy, VaultLockReason};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::mpsc;

use crate::audit::{AuditEntry, AuditOutcome, USER};
use crate::seal::beside::later_no::LaterNo;
use crate::seal::beside::Waits;
use crate::seal::{Reading, Seals};
use crate::secrets::{HeldCopy, LockSeen, OwnLock, Vault};
use crate::security_log::SecurityLog;
use crate::store::{Store, StoreError};

/// The kind of the entries of the settings.
pub const SETTING_KIND: &str = "setting";
/// The key of the setting of the time without use.
pub const AUTO_LOCK_KEY: &str = "vault_auto_lock";
/// How often the core looks whether the vault is to be locked.
pub const WATCH_EVERY: Duration = Duration::from_secs(5);
/// How far the clock that counts a suspend may run ahead of the one that
/// does not between two looks before that is a suspend. Well above what
/// two readings of the clocks can differ by, well below any suspend worth
/// the name.
pub const SUSPEND_GAP: Duration = Duration::from_secs(10);
/// The most bytes of `/proc/uptime` that are read.
const MAX_UPTIME: u64 = 128;

/// A setting that carries no seal, as the window reads it back.
#[derive(Debug, Clone, PartialEq)]
pub struct UnsealedSetting {
    pub id: String,
    pub modified: u64,
    /// The device that changed it last.
    pub device: String,
    pub key: String,
    /// `null` for the default.
    pub value: Value,
}

/// The settings that carry no seal: every one but [`AUTO_LOCK_KEY`], which
/// is of the same kind and read by [`setting_in`] alone (finding P13 of the
/// fifth review; `docs/SPEC.md`, "Kein roher Leser außerhalb des Kerns").
pub fn unsealed_settings(store: &Store) -> Result<Vec<UnsealedSetting>, StoreError> {
    let listing = store.list::<SettingValue>(SETTING_KIND)?;
    Ok(listing
        .live()
        .filter_map(|entry| {
            let setting = entry.value.as_ref()?;
            (setting.key != AUTO_LOCK_KEY).then(|| UnsealedSetting {
                id: entry.id.clone(),
                modified: entry.modified,
                device: entry.device.clone(),
                key: setting.key.clone(),
                value: setting.value.clone(),
            })
        })
        .collect())
}

/// One entry of a setting, as the window writes them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingValue {
    key: String,
    /// `null` for the default.
    value: Value,
}

/// The entry of the setting that counts, by its id, with its value.
fn current(store: &Store) -> Result<Option<(String, Value)>, StoreError> {
    let listing = store.list::<SettingValue>(SETTING_KIND)?;
    let mut found: Option<(String, u64, Value)> = None;
    for entry in listing.live() {
        let Some(value) = &entry.value else {
            continue;
        };
        if value.key != AUTO_LOCK_KEY {
            continue;
        }
        let newer = found
            .as_ref()
            .is_none_or(|(id, modified, _)| (entry.modified, &entry.id) > (*modified, id));
        if newer {
            found = Some((entry.id.clone(), entry.modified, value.value.clone()));
        }
    }
    Ok(found.map(|(id, _, value)| (id, value)))
}

/// The time without use after which the vault locks itself, as the store
/// says; the default of 30 minutes where it says nothing that can be read.
pub fn auto_lock_in(store: &Store) -> VaultAutoLock {
    match current(store) {
        Ok(Some((_, value))) => chosen_of(&value),
        _ => VaultAutoLock::default(),
    }
}

/// The setting as it stands: the choice in the store, whether it is the
/// user's word, and what else the store says that may make it stricter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoLockSetting {
    /// The sealed choice; where none counts, the strictest sealed choice
    /// whose entry is gone or changed; else the entry changed last.
    pub chosen: VaultAutoLock,
    /// The choice is a seal's (or there is no vault, or the user chose it
    /// in the window in this run).
    pub sealed: bool,
    /// The strictest choice an entry without its seal names: it holds
    /// where it is shorter than what would hold without it, and only then.
    pub unsealed_shortest: Option<VaultAutoLock>,
    /// The strictest choice the index keeps for a sealed entry that is gone
    /// or says something else now: the shorter of it and the default holds
    /// at most.
    pub sealed_changed: Option<VaultAutoLock>,
}

impl AutoLockSetting {
    /// The user's choice in the window in this run: it holds as it is,
    /// and every other entry of the setting is gone ([`save_auto_lock`]).
    pub fn chosen_in_window(chosen: VaultAutoLock) -> Self {
        Self {
            chosen,
            sealed: true,
            unsealed_shortest: None,
            sealed_changed: None,
        }
    }

    /// The data directory does not open (`crate::data_place`): the user's
    /// choice cannot be read, and it may have been the shortest there is.
    /// That one holds for the run; the window says why.
    pub fn place_unusable() -> Self {
        Self::chosen_in_window(VaultAutoLock::ALL[0])
    }

    /// Nothing can be read: the default, as without the seal.
    fn unread() -> Self {
        Self {
            sealed: false,
            ..Self::default()
        }
    }
}

impl Default for AutoLockSetting {
    /// Nothing chosen: the default, which needs no seal.
    fn default() -> Self {
        Self::chosen_in_window(VaultAutoLock::default())
    }
}

/// The setting as the store says it, with whether its entry carries its
/// seal: without a vault every entry counts as stored; with one only an
/// entry the open vault's seals vouch for, and none while they cannot be
/// read (the vault locked, or the seals unreadable). See the head of this
/// module for which entry counts.
///
/// Each entry is read once, and the choice is parsed from the very value
/// its seal was checked over ([`crate::seal::Verified`]; finding M1 of the
/// third review): a file changed between a check and a read cannot lend
/// its seal to another choice.
pub fn setting_in(store: &Store, seals: &Seals) -> AutoLockSetting {
    if matches!(seals.reading(), Reading::Open(_)) {
        // A seal made before it kept its word gets the word of its entry,
        // where the entry still carries that very seal; nothing is sealed
        // by it.
        let _ = seals.keep_contents(store, SETTING_KIND);
    }
    let reading = seals.reading();
    let Ok(entries) = reading.entries(store, SETTING_KIND) else {
        return AutoLockSetting::unread();
    };
    // The entry changed last of those that count, and of those that do
    // not; the strictest of those that do not; the ids of those that count.
    let mut counting: Option<(u64, String, VaultAutoLock)> = None;
    let mut not_counting: Option<(u64, String, VaultAutoLock)> = None;
    let mut unsealed_shortest: Option<VaultAutoLock> = None;
    let mut counted: Vec<String> = Vec::new();
    for read in &entries {
        let Some(setting) = read.shown_as::<SettingValue>() else {
            continue;
        };
        if setting.key != AUTO_LOCK_KEY {
            continue;
        }
        let choice = chosen_of(&setting.value);
        let newest = if read.counts() {
            counted.push(read.id().to_owned());
            &mut counting
        } else {
            unsealed_shortest =
                Some(unsealed_shortest.map_or(choice, |shortest| strictest(shortest, choice)));
            &mut not_counting
        };
        let newer = newest.as_ref().is_none_or(|(modified, id, _)| {
            (read.modified(), read.id()) > (*modified, id.as_str())
        });
        if newer {
            *newest = Some((read.modified(), read.id().to_owned(), choice));
        }
    }
    // What the index keeps for sealed entries that are gone or changed.
    let sealed_changed = match &reading {
        Reading::Open(opened) => opened
            .kept(SETTING_KIND)
            .into_iter()
            .filter(|(id, _)| !counted.contains(id))
            .filter_map(|(_, kept)| serde_json::from_value::<SettingValue>(kept).ok())
            .filter(|setting| setting.key == AUTO_LOCK_KEY)
            .map(|setting| chosen_of(&setting.value))
            .reduce(strictest),
        _ => None,
    };
    match (counting, sealed_changed, not_counting) {
        (Some((_, _, chosen)), _, _) => AutoLockSetting {
            chosen,
            sealed: true,
            unsealed_shortest,
            sealed_changed,
        },
        (None, Some(kept), _) => AutoLockSetting {
            chosen: kept,
            sealed: true,
            unsealed_shortest,
            sealed_changed,
        },
        (None, None, Some((_, _, chosen))) => AutoLockSetting {
            chosen,
            sealed: false,
            unsealed_shortest,
            sealed_changed: None,
        },
        // Nothing kept: the default holds, which needs no seal.
        (None, None, None) => AutoLockSetting::default(),
    }
}

/// The choice a value of the setting names; the default for anything that
/// is no such word (and for `null`).
fn chosen_of(value: &Value) -> VaultAutoLock {
    match value {
        Value::String(word) => VaultAutoLock::from_word(word).unwrap_or_default(),
        _ => VaultAutoLock::default(),
    }
}

/// Whether `a` keeps the vault open longer than `b`; never by time is the
/// longest.
fn longer(a: VaultAutoLock, b: VaultAutoLock) -> bool {
    match (a.minutes(), b.minutes()) {
        (None, Some(_)) => true,
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// The one of two choices that locks the vault sooner.
fn strictest(a: VaultAutoLock, b: VaultAutoLock) -> VaultAutoLock {
    if longer(a, b) {
        b
    } else {
        a
    }
}

/// The time without use that holds now, and why it is not the one chosen
/// where it is not (see the head of this module): a choice longer than
/// the default without its seal holds as the default; a sealed choice
/// whose entry is gone or changed holds at most as the default; "only on
/// screen lock and suspend" holds only where a screen lock was heard in this
/// run (`screen_lock_heard`: never that Mimir merely listens for one);
/// and an entry without its seal that names a shorter time than all that
/// leaves makes it shorter. Each step only ever makes it stricter.
pub fn in_force(
    setting: AutoLockSetting,
    screen_lock_heard: bool,
) -> (VaultAutoLock, Option<VaultAutoLockHeld>) {
    let default = VaultAutoLock::default();
    let mut held = setting.chosen;
    let mut why = None;
    if !setting.sealed && longer(held, default) {
        held = default;
        why = Some(VaultAutoLockWhy::NotSealed);
    }
    if let Some(kept) = setting.sealed_changed {
        // Said also where the time is the same: the entry is not as the
        // user left it.
        held = strictest(strictest(held, default), kept);
        why = Some(VaultAutoLockWhy::SealedChoiceChanged);
    }
    if held.minutes().is_none() && !screen_lock_heard {
        held = default;
        why = Some(VaultAutoLockWhy::ScreenLockNotHeard);
    }
    if let Some(shorter) = setting.unsealed_shortest {
        if longer(held, shorter) {
            held = shorter;
            why = Some(VaultAutoLockWhy::ShorterNotSealed);
        }
    }
    (
        held,
        why.map(|why| VaultAutoLockHeld {
            auto_lock: held,
            why,
        }),
    )
}

/// Why the user's choice was not kept ([`choose_auto_lock`]).
#[derive(Debug)]
pub enum NotChosen {
    /// Another window chose a shorter time since this one read it, which this
    /// one goes by from now on.
    ShorterElsewhere(AutoLockSetting),
    /// Another program holds the turn of all windows, and the choice is longer
    /// than what is kept.
    NotAlone,
    NotKept(StoreError),
}

/// Whether another window chose a shorter time than the one this window knows
/// (`known`), and this choice would go past it.
fn shorter_elsewhere(known: AutoLockSetting, now: AutoLockSetting, choice: VaultAutoLock) -> bool {
    longer(known.chosen, now.chosen) && longer(choice, now.chosen)
}

/// Keeps what the user chose in the window ([`save_auto_lock`]), its entry and
/// its seal in one turn of all windows. A time that is shorter than the kept one
/// is written in any case; a longer one only in that turn, and not past a
/// shorter one of another window the user has not seen here (finding L13 of the
/// review of `2e04a65b..a121c498`). May wait for the turn.
pub fn choose_auto_lock(
    store: &Arc<Store>,
    seals: &Seals,
    known: AutoLockSetting,
    choice: VaultAutoLock,
) -> Result<(), NotChosen> {
    LaterNo::default().turn(Some(store), Waits::Whole, |alone| {
        seals.look_again();
        let now = setting_in(store, seals);
        if shorter_elsewhere(known, now, choice) {
            return Err(NotChosen::ShorterElsewhere(now));
        }
        if alone.is_none() && longer(choice, now.chosen) {
            return Err(NotChosen::NotAlone);
        }
        save_auto_lock(store, seals, choice).map_err(NotChosen::NotKept)
    })
}

/// Keeps the user's choice: in the entry of the setting, or in a new one,
/// and seals it as the user's word, now while the vault is open, else at
/// its next opening in this run. A seal that cannot be made does not undo
/// the choice: the choice holds for this run, and after a restart only as
/// far as [`in_force`] lets an entry without its seal.
///
/// Every other entry of the setting goes, its seal first (now, or at the
/// next opening in this run), then the entry, with a mark of its deletion:
/// the user's word is the one choice (finding N9 of the fourth review). A
/// deletion that fails leaves an entry without its seal, which may only
/// shorten the time.
pub fn save_auto_lock(
    store: &Arc<Store>,
    seals: &Seals,
    choice: VaultAutoLock,
) -> Result<(), StoreError> {
    let id = match current(store)? {
        Some((id, _)) => id,
        None => Store::new_id()?,
    };
    let written = SettingValue {
        key: AUTO_LOCK_KEY.to_owned(),
        value: Value::from(choice.word()),
    };
    store.put(SETTING_KIND, &id, &written)?;
    // The others: every live entry of the setting, and every entry the
    // index holds a seal for (also one deleted already, whose seal would
    // else keep telling of a sealed choice that is gone). The time without
    // use is the only setting that is sealed.
    // Not to be listed: the choice is kept all the same, and what is left
    // beside it may only shorten the time.
    let mut others = others_of(store, &id).unwrap_or_default();
    if let Reading::Open(opened) = seals.reading() {
        for sealed in opened.sealed_ids(SETTING_KIND) {
            if sealed != id && !others.contains(&sealed) {
                others.push(sealed);
            }
        }
    }
    for other in others {
        seals.dropped(SETTING_KIND, &other);
        let _ = store.delete(SETTING_KIND, &other);
    }
    // Sealed over what was written, never over what the store holds a
    // moment later (finding M2 of the third review). The entry is the
    // choice and nothing else, and the user made it whole now: so it is
    // sealed as a new entry would be, whatever the entry held before.
    let Ok(content) = serde_json::to_value(&written) else {
        return Ok(());
    };
    match seals.reading() {
        Reading::Unsealed | Reading::Held(_) => {}
        Reading::Open(_) => {
            if !seals.seal_written(SETTING_KIND, &id, &content) {
                // A lock or an unwritable index in between: at the next
                // opening, if the store still holds it then.
                seals.after_write(store, SETTING_KIND, &id, None, Some(&content), true, true);
            }
        }
        Reading::Withheld(_) => {
            seals.after_write(store, SETTING_KIND, &id, None, Some(&content), true, true)
        }
    }
    Ok(())
}

/// The ids of the live entries of the setting of the time without use
/// other than `id`, however they read.
fn others_of(store: &Store, id: &str) -> Result<Vec<String>, StoreError> {
    let listing = store.list::<SettingValue>(SETTING_KIND)?;
    Ok(listing
        .live()
        .filter(|entry| {
            entry.id != id
                && entry
                    .value
                    .as_ref()
                    .is_some_and(|value| value.key == AUTO_LOCK_KEY)
        })
        .map(|entry| entry.id.clone())
        .collect())
}

/// Notices a suspend by the gap between the two clocks (see the head of
/// this module).
#[derive(Debug, Default)]
pub struct SleepWatch {
    /// The two clocks at the last look.
    last: Option<(Instant, Duration)>,
}

impl SleepWatch {
    /// One look at both clocks: `monotonic` stands still while the machine
    /// sleeps, `boot` runs on (`None` where it cannot be read). True if the
    /// machine slept for more than [`SUSPEND_GAP`] since the last look.
    pub fn look(&mut self, monotonic: Instant, boot: Option<Duration>) -> bool {
        let Some(boot) = boot else {
            // Without the second clock nothing is compared, now or with
            // what it said before.
            self.last = None;
            return false;
        };
        let slept = match self.last {
            Some((then, boot_then)) => {
                let awake = monotonic.saturating_duration_since(then);
                let passed = boot.saturating_sub(boot_then);
                passed.saturating_sub(awake) > SUSPEND_GAP
            }
            None => false,
        };
        self.last = Some((monotonic, boot));
        slept
    }
}

/// The clock that counts a suspend: how long the machine has been up,
/// suspends included, as `/proc/uptime` says. `None` where it cannot be
/// read.
pub fn boot_time() -> Option<Duration> {
    let file = std::fs::File::open("/proc/uptime").ok()?;
    let mut text = String::new();
    file.take(MAX_UPTIME).read_to_string(&mut text).ok()?;
    parse_uptime(&text)
}

/// The first number of `/proc/uptime`: seconds, a point and a fraction
/// (`12345.67 45678.90`). Anything else is `None`.
pub fn parse_uptime(text: &str) -> Option<Duration> {
    let first = text.split_ascii_whitespace().next()?;
    let (whole, part) = first.split_once('.').unwrap_or((first, ""));
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || whole.len() > 19 || !digits(whole) || part.len() > 9 || !digits(part) {
        return None;
    }
    let seconds: u64 = whole.parse().ok()?;
    let nanos = if part.is_empty() {
        0
    } else {
        let scale = 10_u32.checked_pow(9 - u32::try_from(part.len()).ok()?)?;
        part.parse::<u32>().ok()?.checked_mul(scale)?
    };
    Some(Duration::new(seconds, nanos))
}

/// The entry of the core's own log about the vault: one of
/// `crate::audit::VAULT_ACTIONS`, by the window's role, with nothing beside
/// it.
pub(crate) fn vault_entry(tool: &'static str) -> AuditEntry {
    AuditEntry {
        time: crate::hook_server::now_ms(),
        role: USER,
        client: crate::access::WINDOW.to_owned(),
        tool,
        level: None,
        pane: None,
        profile: None,
        key: None,
        ssh_key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome: AuditOutcome::Done,
        local_port: None,
        remote_port: None,
    }
}

/// Tells the window of every lock of the vault, and the core's own log of
/// every one the user did not ask for.
///
/// It listens to the vault itself ([`Vault::tell_on_lock`]) and not to
/// whoever asks for a lock: the vault also locks itself, when its key does
/// not fit it any more and when it is deleted, and those locks reached
/// neither the window nor the log while the core told of its own locks
/// only (the class of finding M9 of the third review).
pub(crate) struct LockTeller {
    events: mpsc::Sender<Event>,
    log: SecurityLog,
    runtime: Handle,
    /// Why the threads that are locking right now do so. The vault calls
    /// its listeners on the thread that locks.
    because: Mutex<HashMap<ThreadId, VaultLockReason>>,
}

impl LockTeller {
    /// Listens to this vault for as long as what it gives back lives. Must
    /// be called on a tokio runtime.
    pub(crate) fn listen(
        vault: &Vault,
        events: mpsc::Sender<Event>,
        log: SecurityLog,
    ) -> Arc<Self> {
        let teller = Arc::new(Self {
            events,
            log,
            runtime: Handle::current(),
            because: Mutex::new(HashMap::new()),
        });
        let weak: Weak<Self> = Arc::downgrade(&teller);
        let listener: Weak<dyn HeldCopy> = weak;
        vault.tell_on_lock(listener);
        teller
    }

    fn reasons(&self) -> MutexGuard<'_, HashMap<ThreadId, VaultLockReason>> {
        self.because.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Does `work`; a lock of the vault it makes on this thread is told
    /// with this reason.
    pub(crate) fn because<T>(&self, why: VaultLockReason, work: impl FnOnce() -> T) -> T {
        let thread = std::thread::current().id();
        self.reasons().insert(thread, why);
        let done = work();
        self.reasons().remove(&thread);
        done
    }
}

impl HeldCopy for LockTeller {
    fn end(&self) {
        self.locked(LockSeen {
            was_open: true,
            by_itself: None,
        });
    }

    /// Quick: what is told and written goes to tasks of their own. A vault
    /// that was locked already has not been locked now: nothing is told, so
    /// nothing the user is typing goes, and nothing is written (finding R24
    /// of the seventh review).
    fn locked(&self, lock: LockSeen) {
        if !lock.was_open {
            return;
        }
        // The vault's own word first: it can lock itself in the middle of
        // what somebody asked for something else.
        let why = match lock.by_itself {
            Some(OwnLock::KeyReplaced) => VaultLockReason::KeyReplaced,
            Some(OwnLock::NewKeyUnproved) => VaultLockReason::NewKeyUnproved,
            None => self
                .reasons()
                .get(&std::thread::current().id())
                .copied()
                .unwrap_or(VaultLockReason::Unnamed),
        };
        // Told at once where there is room, so that the word comes before
        // whatever is told after the lock (`Event::CoreFailed`).
        let told = self.events.try_send(Event::VaultLocked { why });
        if let Err(mpsc::error::TrySendError::Full(event)) = told {
            let events = self.events.clone();
            self.runtime.spawn(async move {
                let _ = events.send(event).await;
            });
        }
        let tool = match why {
            // The request for it writes its own line; so does the deletion
            // of the vault, and the end of the program has none.
            VaultLockReason::Asked => return,
            VaultLockReason::Idle => "vault_locked_idle",
            VaultLockReason::Suspend => "vault_locked_suspend",
            VaultLockReason::ScreenLock => "vault_locked_screen",
            VaultLockReason::KeyReplaced => "vault_locked_key_replaced",
            VaultLockReason::NewKeyUnproved => "vault_locked_key_unproved",
            VaultLockReason::CoreEnded => "vault_locked_core_ended",
            VaultLockReason::Unnamed => "vault_locked_unnamed",
        };
        let log = self.log.clone();
        self.runtime
            .spawn_blocking(move || log.after(vault_entry(tool)));
    }
}

/// The vault stays open only as long as the task of the core is there,
/// which is what locks it by time, at a suspend and at a screen lock
/// (finding R1 of the seventh review: a core that failed left the vault open
/// for the rest of the run). Whoever runs that task holds this; however the
/// task ends (stopped, failed, a panic on the way out), the vault is locked
/// for good with it.
pub(crate) struct OpenWithTheCore {
    vault: Option<Arc<Vault>>,
    teller: Option<Arc<LockTeller>>,
}

impl OpenWithTheCore {
    pub(crate) fn new(vault: Option<Arc<Vault>>, teller: Option<Arc<LockTeller>>) -> Self {
        Self { vault, teller }
    }

    /// Locks the vault for the rest of the run, now, and tells of it with
    /// this reason.
    pub(crate) fn end(&self, why: VaultLockReason) {
        let Some(vault) = &self.vault else {
            return;
        };
        match &self.teller {
            Some(teller) => {
                teller.because(why, || vault.lock_for_good());
            }
            None => vault.lock_for_good(),
        }
    }
}

impl Drop for OpenWithTheCore {
    fn drop(&mut self) {
        self.end(VaultLockReason::CoreEnded);
    }
}

/// Whether a time without use of these minutes has passed at `now` for a
/// vault last used at `used`: the one rule, for the tests and the core.
pub fn idle_over(used: Instant, now: Instant, choice: VaultAutoLock) -> bool {
    match choice.minutes() {
        Some(minutes) => now.saturating_duration_since(used) >= Duration::from_secs(minutes * 60),
        None => false,
    }
}

/// Whether a look of the core locks the vault, and why: an open vault is
/// locked after a suspend, and after its time without use. A suspend is
/// said first: it is the reason whatever the time.
pub fn reason_to_lock(open: bool, slept: bool, idle: bool) -> Option<VaultLockReason> {
    if !open {
        None
    } else if slept {
        Some(VaultLockReason::Suspend)
    } else if idle {
        Some(VaultLockReason::Idle)
    } else {
        None
    }
}

/// The time without use of a choice; `None` for never by time.
pub fn limit_of(choice: VaultAutoLock) -> Option<Duration> {
    choice
        .minutes()
        .map(|minutes| Duration::from_secs(minutes * 60))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::change::{Intent, UsersChange};
    use crate::audit::{AuditLog, AuditSink};

    const SECOND: Duration = Duration::from_secs(1);

    /// Finding P13: the self-lock is of the kind of the settings, and the
    /// window read all of them as they stand, the sealed one too.
    #[test]
    fn the_window_reads_every_setting_but_the_one_with_a_seal() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        for key in ["text_size", AUTO_LOCK_KEY] {
            let id = Store::new_id().unwrap();
            let setting = SettingValue {
                key: key.to_owned(),
                value: Value::Null,
            };
            store.put(SETTING_KIND, &id, &setting).unwrap();
        }
        let read = unsealed_settings(&store).unwrap();
        let keys: Vec<&str> = read.iter().map(|setting| setting.key.as_str()).collect();
        assert_eq!(keys, ["text_size"]);
    }

    #[test]
    fn a_suspend_is_the_clock_of_the_boot_running_ahead() {
        let start = Instant::now();
        let mut watch = SleepWatch::default();
        // The first look has nothing to compare with.
        assert!(!watch.look(start, Some(100 * SECOND)));
        // Five seconds on both clocks: the machine ran.
        assert!(!watch.look(start + 5 * SECOND, Some(105 * SECOND)));
        // Five seconds awake, an hour and five seconds since the boot:
        // the machine slept for an hour.
        assert!(watch.look(start + 10 * SECOND, Some(3710 * SECOND)));
        // From there on as before.
        assert!(!watch.look(start + 15 * SECOND, Some(3715 * SECOND)));
        // A little drift between two readings is no suspend.
        assert!(!watch.look(start + 20 * SECOND, Some(3722 * SECOND)));
        // Just over the gap is one.
        assert!(watch.look(
            start + 25 * SECOND,
            Some(3727 * SECOND + SUSPEND_GAP + SECOND)
        ));
    }

    #[test]
    fn a_clock_gap_locks_an_open_vault_and_the_time_without_use_does_too() {
        let start = Instant::now();
        let mut watch = SleepWatch::default();
        watch.look(start, Some(100 * SECOND));
        let slept = watch.look(start + 5 * SECOND, Some(7300 * SECOND));
        assert!(slept);
        assert_eq!(
            reason_to_lock(true, slept, false),
            Some(VaultLockReason::Suspend)
        );
        // A suspend is the reason, whatever the time says.
        assert_eq!(
            reason_to_lock(true, true, true),
            Some(VaultLockReason::Suspend)
        );
        assert_eq!(
            reason_to_lock(true, false, true),
            Some(VaultLockReason::Idle)
        );
        assert_eq!(reason_to_lock(true, false, false), None);
        // A locked vault has nothing to lock.
        assert_eq!(reason_to_lock(false, true, true), None);
    }

    #[test]
    fn without_the_clock_of_the_boot_nothing_is_taken_for_a_suspend() {
        let start = Instant::now();
        let mut watch = SleepWatch::default();
        assert!(!watch.look(start, Some(100 * SECOND)));
        assert!(!watch.look(start + SECOND, None));
        // What it said before the gap in reading is not compared with.
        assert!(!watch.look(start + 2 * SECOND, Some(9000 * SECOND)));
        assert!(!watch.look(start + 3 * SECOND, Some(9001 * SECOND)));
    }

    #[test]
    fn the_uptime_of_the_kernel_is_read_strictly() {
        assert_eq!(
            parse_uptime("12345.67 45678.90\n"),
            Some(Duration::new(12345, 670_000_000))
        );
        assert_eq!(parse_uptime("7 1"), Some(Duration::from_secs(7)));
        for wrong in [
            "",
            "\n",
            "-1.00 2",
            "1.2.3 4",
            "abc 1",
            ".5 1",
            "1.1234567890 2",
        ] {
            assert_eq!(parse_uptime(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn this_machine_has_the_clock_of_the_boot() {
        // The development machine and every target run Linux.
        assert!(boot_time().is_some());
    }

    #[test]
    fn the_time_without_use_is_kept_as_a_setting_and_read_back() {
        let place = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(&place.path().join("data")).unwrap());
        // Nothing kept: the default of the owner's decision, 30 minutes.
        assert_eq!(auto_lock_in(&store), VaultAutoLock::After30Minutes);
        for choice in VaultAutoLock::ALL {
            save_auto_lock(&store, &Seals::none(), choice).unwrap();
            assert_eq!(auto_lock_in(&store), choice);
        }
        // One entry for the setting, changed in its place.
        let listing = store.list::<SettingValue>(SETTING_KIND).unwrap();
        assert_eq!(listing.live().count(), 1);
    }

    #[test]
    fn a_setting_that_cannot_be_read_is_the_default_and_never_longer() {
        let place = tempfile::tempdir().unwrap();
        let store = Store::open(&place.path().join("data")).unwrap();
        for value in [
            Value::Null,
            Value::from("forever"),
            Value::from(5),
            Value::from("After60Minutes"),
        ] {
            let id = Store::new_id().unwrap();
            store
                .put(
                    SETTING_KIND,
                    &id,
                    &SettingValue {
                        key: AUTO_LOCK_KEY.to_owned(),
                        value,
                    },
                )
                .unwrap();
            assert_eq!(auto_lock_in(&store), VaultAutoLock::After30Minutes);
            store.delete(SETTING_KIND, &id).unwrap();
        }
    }

    #[test]
    fn only_the_choices_with_minutes_lock_by_time() {
        let used = Instant::now();
        for (choice, minutes) in [
            (VaultAutoLock::After5Minutes, 5),
            (VaultAutoLock::After15Minutes, 15),
            (VaultAutoLock::After30Minutes, 30),
            (VaultAutoLock::After60Minutes, 60),
        ] {
            let limit = Duration::from_secs(minutes * 60);
            assert_eq!(limit_of(choice), Some(limit));
            assert!(!idle_over(used, used + limit - SECOND, choice));
            assert!(idle_over(used, used + limit, choice));
        }
        let never = VaultAutoLock::OnlyScreenLockAndSuspend;
        assert_eq!(limit_of(never), None);
        assert!(!idle_over(
            used,
            used + Duration::from_secs(365 * 24 * 3600),
            never
        ));
    }

    /// Finding M7 of the third review: the setting was read as it stood
    /// in the store, without a seal, so a program of the user's that wrote
    /// "only on screen lock and suspend" into it kept the vault open for
    /// good where no screen lock is heard. Now an entry without its seal
    /// holds only as the default where it is longer, and never by time
    /// holds only while a screen lock is heard.
    #[test]
    fn a_setting_without_its_seal_never_keeps_the_vault_open_longer() {
        use crate::seal::MemorySeals;
        let place = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(&place.path().join("data")).unwrap());
        let vault = MemorySeals::open();
        let seals = Seals::new(vault.clone());
        let write_outside = |choice: VaultAutoLock| {
            // As any program of the user's can: no seal.
            save_auto_lock(&store, &Seals::none(), choice).unwrap();
        };

        write_outside(VaultAutoLock::OnlyScreenLockAndSuspend);
        let setting = setting_in(&store, &seals);
        assert!(!setting.sealed);
        let held = in_force(setting, true);
        assert_eq!(held.0, VaultAutoLock::After30Minutes);
        assert_eq!(
            held.1.map(|held| held.why),
            Some(VaultAutoLockWhy::NotSealed)
        );
        write_outside(VaultAutoLock::After60Minutes);
        assert_eq!(
            in_force(setting_in(&store, &seals), true).0,
            VaultAutoLock::After30Minutes
        );
        // Shorter holds as it is: it only locks sooner.
        write_outside(VaultAutoLock::After5Minutes);
        assert_eq!(
            in_force(setting_in(&store, &seals), true),
            (VaultAutoLock::After5Minutes, None)
        );

        // The user's choice in the window is sealed and holds.
        save_auto_lock(&store, &seals, VaultAutoLock::After60Minutes).unwrap();
        let setting = setting_in(&store, &seals);
        assert!(setting.sealed);
        assert_eq!(
            in_force(setting, false),
            (VaultAutoLock::After60Minutes, None)
        );
        // Locked, the seal cannot be read: the default.
        vault.lock();
        assert!(!setting_in(&store, &seals).sealed);
        vault.unlock();

        // Chosen while the vault is locked: sealed at its next opening.
        vault.lock();
        save_auto_lock(&store, &seals, VaultAutoLock::OnlyScreenLockAndSuspend).unwrap();
        vault.unlock();
        let setting = setting_in(&store, &seals);
        assert!(setting.sealed);
        assert_eq!(
            in_force(setting, true),
            (VaultAutoLock::OnlyScreenLockAndSuspend, None)
        );
        // Never by time holds only while a screen lock is heard.
        let held = in_force(setting, false);
        assert_eq!(held.0, VaultAutoLock::After30Minutes);
        assert_eq!(
            held.1.map(|held| held.why),
            Some(VaultAutoLockWhy::ScreenLockNotHeard)
        );
    }

    /// A store whose clock moves on by a millisecond at every write, so
    /// that "changed last" is never a tie.
    fn store_with_a_clock(place: &std::path::Path) -> Arc<Store> {
        let tick = std::sync::atomic::AtomicU64::new(1_000);
        Arc::new(
            Store::open_with_clock(&place.join("data"), move || {
                tick.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            })
            .unwrap(),
        )
    }

    /// An entry of the setting as any program of the user's can write one,
    /// beside the others, under an id of its own: no seal.
    fn plant(store: &Store, choice: VaultAutoLock) -> String {
        let id = Store::new_id().unwrap();
        store
            .put(
                SETTING_KIND,
                &id,
                &SettingValue {
                    key: AUTO_LOCK_KEY.to_owned(),
                    value: Value::from(choice.word()),
                },
            )
            .unwrap();
        id
    }

    /// Finding N9 of the fourth review: of several entries the one changed
    /// last counted, sealed or not. An entry without its seal written after
    /// the sealed choice of 5 minutes made it the default of 30 (before:
    /// 30 here, not 5). Now the sealed entry counts, and one without its
    /// seal may only shorten.
    #[test]
    fn a_later_entry_without_its_seal_never_lengthens_a_sealed_choice() {
        use crate::seal::MemorySeals;
        let place = tempfile::tempdir().unwrap();
        let store = store_with_a_clock(place.path());
        let seals = Seals::new(MemorySeals::open());
        save_auto_lock(&store, &seals, VaultAutoLock::After5Minutes).unwrap();
        for longer in [
            VaultAutoLock::OnlyScreenLockAndSuspend,
            VaultAutoLock::After60Minutes,
            VaultAutoLock::After30Minutes,
            VaultAutoLock::After15Minutes,
        ] {
            plant(&store, longer);
            let setting = setting_in(&store, &seals);
            assert!(setting.sealed);
            assert_eq!(setting.chosen, VaultAutoLock::After5Minutes);
            assert_eq!(
                in_force(setting, true),
                (VaultAutoLock::After5Minutes, None),
                "{longer:?}"
            );
        }
    }

    /// A shorter entry without its seal holds, and the core says why: it
    /// only locks sooner, and choosing again in the window makes the
    /// user's word the only entry. Before, the entry changed last held
    /// without a word of why (here 5 minutes, `held_instead` `None`).
    #[test]
    fn a_shorter_entry_without_its_seal_holds_says_why_and_goes_with_the_next_choice() {
        use crate::seal::MemorySeals;
        let place = tempfile::tempdir().unwrap();
        let store = store_with_a_clock(place.path());
        let seals = Seals::new(MemorySeals::open());
        save_auto_lock(&store, &seals, VaultAutoLock::After60Minutes).unwrap();
        plant(&store, VaultAutoLock::After15Minutes);
        plant(&store, VaultAutoLock::After5Minutes);
        let setting = setting_in(&store, &seals);
        assert_eq!(setting.chosen, VaultAutoLock::After60Minutes);
        assert_eq!(
            in_force(setting, true),
            (
                VaultAutoLock::After5Minutes,
                Some(VaultAutoLockHeld {
                    auto_lock: VaultAutoLock::After5Minutes,
                    why: VaultAutoLockWhy::ShorterNotSealed,
                })
            )
        );
        // Also where the sealed choice is never by time and no screen lock
        // is heard: what is left after that is shortened.
        save_auto_lock(&store, &seals, VaultAutoLock::OnlyScreenLockAndSuspend).unwrap();
        plant(&store, VaultAutoLock::After15Minutes);
        assert_eq!(
            in_force(setting_in(&store, &seals), false).1,
            Some(VaultAutoLockHeld {
                auto_lock: VaultAutoLock::After15Minutes,
                why: VaultAutoLockWhy::ShorterNotSealed,
            })
        );

        // The user's choice in the window: one entry, sealed, nothing else.
        save_auto_lock(&store, &seals, VaultAutoLock::After60Minutes).unwrap();
        let listing = store.list::<SettingValue>(SETTING_KIND).unwrap();
        assert_eq!(listing.live().count(), 1);
        assert_eq!(
            in_force(setting_in(&store, &seals), true),
            (VaultAutoLock::After60Minutes, None)
        );
    }

    /// The sealed entry deleted, or changed by hand: before, nothing of it
    /// was known, and the default of 30 minutes held without a word (also
    /// where the user had sealed 5). Now the index keeps the word of the
    /// sealed choice; the strictest of it and the default holds, and the
    /// core says why.
    #[test]
    fn a_sealed_choice_whose_entry_is_gone_or_changed_is_known_and_the_strictest_holds() {
        use crate::seal::MemorySeals;
        let changed = |auto_lock| {
            Some(VaultAutoLockHeld {
                auto_lock,
                why: VaultAutoLockWhy::SealedChoiceChanged,
            })
        };
        let place = tempfile::tempdir().unwrap();
        let store = store_with_a_clock(place.path());
        let seals = Seals::new(MemorySeals::open());

        // Deleted: 5 was sealed, 5 holds, and the page says why.
        save_auto_lock(&store, &seals, VaultAutoLock::After5Minutes).unwrap();
        let (id, _) = current(&store).unwrap().unwrap();
        store.delete(SETTING_KIND, &id).unwrap();
        assert_eq!(
            in_force(setting_in(&store, &seals), true),
            (
                VaultAutoLock::After5Minutes,
                changed(VaultAutoLock::After5Minutes)
            )
        );
        // An entry planted in its place may only shorten that.
        plant(&store, VaultAutoLock::OnlyScreenLockAndSuspend);
        assert_eq!(
            in_force(setting_in(&store, &seals), true).0,
            VaultAutoLock::After5Minutes
        );

        // Changed in its place: the seal does not fit, its word is known.
        save_auto_lock(&store, &seals, VaultAutoLock::After15Minutes).unwrap();
        let (id, _) = current(&store).unwrap().unwrap();
        store
            .put(
                SETTING_KIND,
                &id,
                &SettingValue {
                    key: AUTO_LOCK_KEY.to_owned(),
                    value: Value::from(VaultAutoLock::OnlyScreenLockAndSuspend.word()),
                },
            )
            .unwrap();
        assert_eq!(
            in_force(setting_in(&store, &seals), true),
            (
                VaultAutoLock::After15Minutes,
                changed(VaultAutoLock::After15Minutes)
            )
        );

        // A sealed choice longer than the default, deleted: the default.
        save_auto_lock(&store, &seals, VaultAutoLock::OnlyScreenLockAndSuspend).unwrap();
        let (id, _) = current(&store).unwrap().unwrap();
        store.delete(SETTING_KIND, &id).unwrap();
        assert_eq!(
            in_force(setting_in(&store, &seals), true),
            (
                VaultAutoLock::After30Minutes,
                changed(VaultAutoLock::After30Minutes)
            )
        );

        // Chosen again in the window, it holds as it is.
        save_auto_lock(&store, &seals, VaultAutoLock::After60Minutes).unwrap();
        assert_eq!(
            in_force(setting_in(&store, &seals), true),
            (VaultAutoLock::After60Minutes, None)
        );
    }

    /// Finding R24 of the seventh review: a lock without a label was told
    /// as "key replaced", and a lock of a locked vault as a lock. Fails if
    /// the teller guesses, or tells of a vault that was not open.
    #[tokio::test]
    async fn a_lock_is_told_as_what_it_was_and_only_if_there_was_one() {
        let place = tempfile::tempdir().unwrap();
        let vault = Vault::open(&place.path().join("vault"));
        let secret = crate::secrets::Secret::new(b"not-a-real-master-password".to_vec());
        vault.set_up(&secret).unwrap();
        let (events, mut told) = mpsc::channel(8);
        let teller = LockTeller::listen(&vault, events, SecurityLog::default());

        vault.lock();
        let unnamed = Event::VaultLocked {
            why: VaultLockReason::Unnamed,
        };
        assert_eq!(told.try_recv(), Ok(unnamed));
        teller.because(VaultLockReason::Idle, || vault.lock());
        assert!(told.try_recv().is_err(), "it was locked already");

        // Its own word stands before a label for something else.
        let own = LockSeen {
            was_open: true,
            by_itself: Some(OwnLock::NewKeyUnproved),
        };
        teller.because(VaultLockReason::Asked, || teller.locked(own));
        let unproved = Event::VaultLocked {
            why: VaultLockReason::NewKeyUnproved,
        };
        assert_eq!(told.try_recv(), Ok(unproved));
    }

    /// Every word about the vault and the seals, each by its own way: what has
    /// happened as a plain entry, a change that may fail through
    /// [`UsersChange`]. Fails if the log refuses one of them, and if a word of
    /// a change goes the plain way.
    #[test]
    fn the_entries_about_the_vault_are_taken_by_the_log() {
        let place = tempfile::tempdir().unwrap();
        let log = AuditLog::open(&place.path().join("hooks")).unwrap();
        let tools = [
            "vault_master_wrong",
            "vault_locked_idle",
            "vault_locked_suspend",
            "vault_locked_screen",
            "vault_locked_key_replaced",
            "vault_locked_key_unproved",
            "vault_locked_core_ended",
            "vault_locked_unnamed",
            crate::record::KEY_SWAPPED_WORD,
            crate::record::KEY_ORPHANED_WORD,
            "vault_seals_unreadable",
            crate::seal::LIMITS_LOST,
            crate::log_ends::LOG_CUT,
            crate::log_ends::RECORD_CUT,
            "vault_gone_confirmed",
            "vault_deletions_taken_in",
            "vault_attempts_damaged",
            "vault_opened_unprotected",
            "vault_way_removed",
        ];
        let changes = crate::vault_changes::VaultChange::ALL;
        let mut tools: Vec<&str> = tools
            .into_iter()
            .chain(changes.map(crate::vault_changes::VaultChange::word))
            .collect();
        for &tool in &tools {
            log.record(&vault_entry(tool)).unwrap();
        }
        let of_the_vault = |change: &UsersChange| {
            let word = change.word();
            word.starts_with("vault_") || word.starts_with("seals_")
        };
        for change in UsersChange::ALL.iter().copied().filter(of_the_vault) {
            let word = change.word();
            assert!(log.record(&vault_entry(word)).is_err(), "{word}");
            Intent::new(change).begin(&log).unwrap().succeeded();
            tools.push(word);
        }
        for word in ["vault_auto_lock_changed", "seals_started_anew"] {
            assert!(tools.contains(&word), "{word} was not tried");
        }
        let read = log.recent(tools.len()).unwrap();
        assert_eq!(read.damaged, 0);
        let written: Vec<&str> = read
            .entries
            .iter()
            .map(|entry| entry.tool.as_str())
            .collect();
        assert_eq!(written, tools);
        assert!(read
            .entries
            .iter()
            .all(|entry| entry.role == USER && entry.client == crate::access::WINDOW));
    }
}
