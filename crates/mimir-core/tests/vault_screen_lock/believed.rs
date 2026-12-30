//! "Only on screen lock and suspend" is believed once a lock was heard
//! (`docs/SPEC.md`, "Erst gehört, dann geglaubt"), and a screen that is locked
//! already locks the vault. The time itself, with both sources, is in the
//! tests of `src/vault_watch.rs`: here is what the core says of it.

use mimir_proto::{VaultAutoLock, VaultAutoLockHeld, VaultAutoLockWhy};

use super::*;

const SAVER: &str = "org.freedesktop.ScreenSaver";
const ONLY: VaultAutoLock = VaultAutoLock::OnlyScreenLockAndSuspend;

async fn choose_only_the_screen(core: &Core) {
    let chosen = ask(core, Request::SetVaultAutoLock { auto_lock: ONLY }).await;
    assert!(matches!(chosen, Response::VaultLocking { .. }), "{chosen:?}");
}

/// The time holds: at most 30 minutes, with the reason.
async fn locks_by_time(core: &Core) {
    let now = locking(core).await;
    assert_eq!(now.auto_lock, ONLY);
    assert!(!now.screen_lock_heard, "{now:?}");
    let held = VaultAutoLockHeld {
        auto_lock: VaultAutoLock::After30Minutes,
        why: VaultAutoLockWhy::ScreenLockNotHeard,
    };
    assert_eq!(now.held_instead, Some(held));
    let left = now.locks_in_seconds.expect("it locks by time");
    assert!(left <= 30 * 60, "{now:?}");
}

/// The choice holds: never by time.
async fn never_locks_by_time(core: &Core) {
    let now = locking(core).await;
    assert!(now.screen_lock_heard, "{now:?}");
    assert_eq!((now.held_instead, now.locks_in_seconds), (None, None));
}

/// Fails if the subscription alone makes the choice hold (`in_force` asked
/// with `stands` in the core), if the first lock does not, or if the choice
/// outlives the bus it was heard on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_choice_holds_from_the_first_lock_logind_says_until_the_bus_is_gone() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, _asked) = logind(&bus).await;
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    until_watched(&core, true).await;
    choose_only_the_screen(&core).await;
    locks_by_time(&core).await;

    emit_lock(&logind).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    unlock(&core).await;
    never_locks_by_time(&core).await;

    drop(bus);
    until_watched(&core, false).await;
    locks_by_time(&core).await;
    drop(core);
}

/// The session as logind has it: locked already. It says so only once the test
/// lets it, so that the vault is open by then.
struct LockedSession(Arc<tokio::sync::Semaphore>);

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl LockedSession {
    #[zbus(property)]
    async fn locked_hint(&self) -> bool {
        let _let_go = self.0.acquire().await;
        true
    }
}

/// Fails if `LockedHint` is not read when the subscription begins
/// (`is_locked_now` in `src/screen_lock.rs`), and if reading it counts as
/// having heard a lock.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_that_is_locked_already_locks_the_vault_and_proves_nothing() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let (logind, _asked) = logind(&bus).await;
    let opened = Arc::new(tokio::sync::Semaphore::new(0));
    let session = LockedSession(Arc::clone(&opened));
    logind
        .object_server()
        .at(SESSION_PATH, session)
        .await
        .expect("the session is on the bus");
    let places = places();
    let (core, mut locks) = start(&places, Some(ScreenLockBus::Address(bus.address.clone())));
    set_up(&core).await;
    // Nothing locked it so far: logind has not answered yet.
    opened.add_permits(1);
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    until_watched(&core, true).await;
    unlock(&core).await;
    choose_only_the_screen(&core).await;
    locks_by_time(&core).await;
    drop(core);
}

async fn until_saver_watched(core: &Core, watched: bool) {
    let waited = timeout(PATIENCE, async {
        while locking(core).await.screen_saver_watched != watched {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "never screen_saver_watched: {watched}");
}

async fn emit_active(saver: &Connection, active: bool) {
    saver
        .emit_signal(None::<&str>, "/ScreenSaver", SAVER, "ActiveChanged", &active)
        .await
        .unwrap();
}

/// The screen saver of a desktop, without logind. Fails if its signal is not
/// heard, if its end is heard as a lock, if it is said to be there while nobody
/// has its name, or if the choice outlives it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_screen_saver_of_the_desktop_is_heard_while_it_is_there() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let saver = zbus::connection::Builder::address(bus.address.as_str())
        .name(SAVER)
        .build()
        .await
        .expect("the stand-in for the screen saver is on the bus");
    let places = places();
    let on = Some(ScreenLockBus::Address(bus.address.clone()));
    let (core, mut locks) = start_with(&places, None, on);
    set_up(&core).await;
    until_saver_watched(&core, true).await;
    assert!(!locking(&core).await.screen_lock_watched, "logind is not there");
    choose_only_the_screen(&core).await;
    locks_by_time(&core).await;

    emit_active(&saver, true).await;
    assert_eq!(told(&mut locks).await, VaultLockReason::ScreenLock);
    unlock(&core).await;
    never_locks_by_time(&core).await;

    // It ends, which locks nothing: the next lock the window hears of is the
    // one it asks for, behind it.
    emit_active(&saver, false).await;
    // It goes: the bus says so behind its last signal, and the time holds.
    saver.release_name(SAVER).await.unwrap();
    until_saver_watched(&core, false).await;
    locks_by_time(&core).await;
    assert_eq!(status(&core).await, VaultStatus::Unlocked);
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    assert_eq!(told(&mut locks).await, VaultLockReason::Asked);
    drop(core);
}

/// Fails if a bus on which nobody has the name counts as a source.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_screen_saver_on_the_bus_there_is_no_second_source() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let places = places();
    let on = Some(ScreenLockBus::Address(bus.address.clone()));
    let (core, _locks) = start_with(&places, None, on);
    set_up(&core).await;
    // No proof by itself: the unit tests hold that only a source that says so
    // stands. This one would see a subscription without an owner.
    tokio::time::sleep(NOT_IN).await;
    assert!(!locking(&core).await.screen_saver_watched);
    drop(core);
}
