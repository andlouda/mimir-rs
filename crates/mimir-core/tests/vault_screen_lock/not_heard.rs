//! What anyone else says does not, nor does a bus that is gone.

use super::*;

/// Fails if a sleep that somebody else announces is heard (`signal` in
/// `src/screen_lock.rs` without `.sender(LOGIND)`): the first lock after
/// it is then a suspend, and not the screen lock that logind says behind
/// it.
///
/// The order: one sleep of logind's own first, so that Mimir holds no
/// delay and asks for one at the next waking. Then the other program says
/// a lock and a sleep, and the bus has passed both on before logind says
/// anything more (`passed_on`). Then logind says the waking, behind the
/// other's sleep in the same stream; the stand-in sees the watcher ask for
/// the new delay, so the other's sleep is behind it. Only then logind
/// locks the screen.
///
/// The other's lock signal is said here too, but a lock from it could not
/// be told from the one of logind that follows it; that it is not heard is
/// proven in
/// [`a_lock_signal_from_anyone_but_logind_is_not_heard_among_all_sessions`].
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lock_signal_from_anyone_but_logind_is_not_heard() {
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
    unlock(&core).await;

    // Another program on the bus says the same, under its own name.
    let other = zbus::connection::Builder::address(bus.address.as_str())
        .build()
        .await
        .unwrap();
    emit_lock(&other).await;
    emit_prepare_for_sleep(&other, true).await;
    passed_on(&other).await;
    emit_prepare_for_sleep(&logind, false).await;
    until_delays(&delays, 2).await;
    emit_lock(&logind).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

/// Fails if a lock signal that somebody else sends is heard (`signal` in
/// `src/screen_lock.rs` without `.sender(LOGIND)`): the watcher then takes
/// it for a session of this user, and the first lock the window is told of
/// is the one of the screen, before the one of the sleep.
///
/// The order: the other program says the lock of this user's session, and
/// the bus has passed it on (`passed_on`). Then logind says the lock of
/// another user's session, behind it in the same stream. For a lock the
/// watcher asks logind for the sessions, which the stand-in counts: by
/// then the other program's signal is behind it. Only then logind
/// announces a sleep.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lock_signal_from_anyone_but_logind_is_not_heard_among_all_sessions() {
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

    let other = zbus::connection::Builder::address(bus.address.as_str())
        .build()
        .await
        .unwrap();
    emit_lock(&other).await;
    passed_on(&other).await;
    emit_lock_at(logind, OTHER_PATH).await;
    until_listed(&served.listed, before + 1).await;
    emit_prepare_for_sleep(logind, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::Suspend);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn when_the_bus_goes_the_core_says_it_no_longer_hears_a_screen_lock_and_works_on() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (_logind, _asked) = logind(&bus).await;
    let places = places();
    let (core, _locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;

    drop(bus);
    until_watched(&core, false).await;
    // The rest goes on: the vault is open, its time without use runs, and
    // it locks on request.
    let after = locking(&core).await;
    assert!(after.locks_in_seconds.is_some(), "{after:?}");
    assert_eq!(status(&core).await, VaultStatus::Unlocked);
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    assert_eq!(status(&core).await, VaultStatus::Locked);
    drop(core);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_bus_or_with_a_dead_one_nothing_is_heard_and_everything_else_works() {
    let dead = tempfile::tempdir().unwrap();
    let nowhere = format!("unix:path={}", dead.path().join("no-bus").display());
    for bus in [None, Some(ScreenLockBus::Address(nowhere))] {
        let places = places();
        let (core, mut locks) = start(&places, bus.clone());
        set_up(&core).await;
        // Given time to try, it still hears nothing and says so.
        tokio::time::sleep(NOT_IN).await;
        let open = locking(&core).await;
        assert!(!open.screen_lock_watched, "{bus:?}");
        // Why: a core started without a bus says that it does not listen
        // at all (a run a test drives); one whose bus is dead tried.
        assert_eq!(open.screen_lock_not_asked, bus.is_none(), "{bus:?}");
        // The suspend is still noticed by the clocks, and the time without
        // use runs.
        assert!(open.suspend_watched, "{bus:?}");
        assert!(open.locks_in_seconds.is_some(), "{bus:?}");
        assert_eq!(status(&core).await, VaultStatus::Unlocked);
        assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
        assert_eq!(told(&mut locks).await, VaultLockReason::Asked);
        assert_eq!(status(&core).await, VaultStatus::Locked);
        // Opened again with the master password.
        let master = SecretText::new(MASTER.to_owned());
        assert_eq!(
            ask(&core, Request::UnlockVault { master }).await,
            Response::Done
        );
        assert_eq!(status(&core).await, VaultStatus::Unlocked);
        drop(core);
    }
}
