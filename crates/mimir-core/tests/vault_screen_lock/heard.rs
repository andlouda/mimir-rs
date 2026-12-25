//! What logind says locks the vault.

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_screen_lock_that_logind_says_locks_the_open_vault() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, asked) = logind(&bus).await;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    // The session of this very process was asked for.
    assert_eq!(*asked.lock().unwrap(), vec![std::process::id()]);
    let watching = locking(&core).await;
    assert!(watching.screen_lock_watched && watching.suspend_watched);

    emit_lock(&logind).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    until_logged(&places, "vault_locked_screen").await;
    // Still listening after a lock.
    assert!(locking(&core).await.screen_lock_watched);
    drop(core);
}

/// Fails if the hint of the own session is not heard (`locked_hint` in
/// `src/screen_lock.rs` never true, or the subscription to
/// `PropertiesChanged` taken out of `subscribe`).
///
/// That the hint locks only when it becomes true is proven by order in
/// [`a_locked_hint_that_becomes_false_locks_nothing`]: here, where the
/// watcher hears its own session alone, nothing shows that it has taken
/// the first signal, and a lock from it could not be told from the lock of
/// the second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_locked_hint_of_the_session_locks_the_vault_and_only_when_it_becomes_true() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, _asked) = logind(&bus).await;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;

    // The screen was unlocked, then locked: both signals come to the
    // watcher in this order.
    emit_locked_hint(&logind, false).await;
    emit_locked_hint(&logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

/// The screen was unlocked: `LockedHint` became false, and nothing locks.
///
/// Fails if a hint that became false counts as a lock (`locked_hint` in
/// `src/screen_lock.rs`: `Some(Variant::Bool(true))` replaced by
/// `Some(Variant::Bool(_))`): the first lock the window is told of is then
/// the one of the screen, before the one of the sleep.
///
/// The order: the false hint of this user's session, then a true hint of
/// another user's session in the same stream of signals. For that one the
/// watcher asks logind for the sessions, which the stand-in counts; by
/// then the false hint is behind it. Only then logind announces a sleep.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_hint_that_becomes_false_locks_nothing() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let served = logind_serving(&bus, false).await;
    let logind = &served.connection;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    let before = served.listed.load(Ordering::SeqCst);

    emit_locked_hint_at(logind, SESSION_PATH, false).await;
    emit_locked_hint_at(logind, OTHER_PATH, true).await;
    until_listed(&served.listed, before + 1).await;
    emit_prepare_for_sleep(logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

/// Fails if the waking locks as well (`Heard::Sleep(false)` in `listen` of
/// `src/screen_lock.rs` handing the core `Seen::Sleeping`, or
/// `going_to_sleep` true for both): the first lock after the waking is
/// then a suspend and not the screen lock that logind says behind it, or
/// the watcher never asks for the delay of the next sleep.
///
/// The order: a sleep first (it locks, and Mimir gives its delay back),
/// the vault is opened again, then the waking. For a waking the watcher
/// asks logind for a new delay, which the stand-in counts: the waking is
/// taken. Only then logind locks the screen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logind_announcing_a_sleep_locks_the_vault_as_a_suspend_and_waking_does_not() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, _asked, delays) = logind_with(&bus, true).await;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    until_delays(&delays, 1).await;

    emit_prepare_for_sleep(&logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    until_logged(&places, "vault_locked_suspend").await;

    // `PrepareForSleep(false)` is the waking: nothing to lock.
    unlock(&core).await;
    emit_prepare_for_sleep(&logind, false).await;
    until_delays(&delays, 2).await;
    emit_lock(&logind).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

// Finding L5 of the third review.

/// A process in no session of its own hears the screen locks of every
/// session of its user, and of nobody else's. Before, it asked logind for
/// the session "auto", which may not be the one the user looks at; the
/// stand-in does not know "auto", and nothing was heard.
///
/// Fails if the lock of another user's session locks this user's vault
/// (`is_heard` in `src/screen_lock.rs` true for every path): the first
/// lock the window is told of is then the one of the screen, before the
/// one of the sleep.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_session_of_its_own_the_locks_of_every_session_of_the_user_are_heard() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let served = logind_serving(&bus, false).await;
    let logind = &served.connection;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    let before = served.listed.load(Ordering::SeqCst);

    // Another user locks their screen: not this user's. The watcher asks
    // logind whose session it is, which shows that it has taken the
    // signal; the sleep that logind announces then is the first thing
    // that locks.
    emit_lock_at(logind, OTHER_PATH).await;
    until_listed(&served.listed, before + 1).await;
    emit_prepare_for_sleep(logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);

    unlock(&core).await;
    emit_lock_at(logind, SESSION_PATH).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

/// logind waits for Mimir before a sleep: Mimir holds a delay and lets go
/// of it only once the vault is locked, and takes a new one when the
/// machine wakes. Before, it held none, and the machine could sleep with
/// the vault open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_machine_sleeps_only_after_the_vault_is_locked() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, _asked, delays) = logind_with(&bus, true).await;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    let first = timeout(PATIENCE, async {
        loop {
            if let Some(kept) = delays.lock().unwrap().first() {
                break kept.try_clone().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Mimir asks logind for a delay of the sleep");
    let held = tokio::task::spawn_blocking({
        let first = first.try_clone().unwrap();
        move || still_held(&first)
    })
    .await
    .unwrap();
    assert!(held, "the delay is let go before any sleep");

    emit_prepare_for_sleep(&logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);
    let let_go = timeout(PATIENCE, async {
        loop {
            let first = first.try_clone().unwrap();
            if !tokio::task::spawn_blocking(move || still_held(&first))
                .await
                .unwrap()
            {
                break;
            }
        }
    })
    .await;
    assert!(let_go.is_ok(), "the delay is held on after the lock");
    assert_eq!(status(&core).await, VaultStatus::Locked);

    // Woken: a new delay for the next sleep.
    emit_prepare_for_sleep(&logind, false).await;
    let again = timeout(PATIENCE, async {
        while delays.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(again.is_ok(), "no delay for the next sleep");
    drop(core);
}
