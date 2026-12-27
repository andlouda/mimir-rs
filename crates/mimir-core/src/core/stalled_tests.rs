//! A core that stands still, and a start of a program that does not come
//! back (finding R2 of the audit of robustness; `docs/SPEC.md`, "Ein Kern,
//! der hängt").

use std::ffi::OsStr;
use std::time::Duration;

use super::*;
use crate::seal::Reading;
use crate::vault_watch::Pace;

const MASTER: &str = "not-a-real-master-password";
/// How long a test waits for a word that has to come. Only a failing test
/// waits this long.
const PATIENCE: Duration = Duration::from_secs(60);

/// Before: opening a pane started its program on the core's task, and a
/// start that did not come back (the directory or the program on a
/// filesystem that has stopped answering) held the whole core: no request
/// was answered, no key reached any pane, the vault was not locked.
///
/// The start here is held where the standard library waits for the child's
/// `exec` (`crate::spawn::held`), for as long as the test says; nothing
/// depends on how fast anything is.
///
/// Fails if `State::open_pane` calls `self.host.open…` itself instead of
/// handing it to `self.starter`: the hold is then reached on the core's
/// own task, and the question below is not answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_does_not_come_back_leaves_the_core_answering() {
    // A program nobody else starts, and that is not there: the pane never
    // runs anything.
    let program = format!("/nonexistent/mimir-held-start-{}", std::process::id());
    let hold = Arc::new(crate::spawn::held::hold(OsStr::new(&program)));
    let (core, _events) = Core::start(CoreOptions::default());

    let opening = core.send(Request::OpenPane {
        command: Some(vec![program]),
        directory: None,
        session: None,
        columns: 80,
        rows: 24,
    });
    let waits = Arc::clone(&hold);
    let reached = tokio::task::spawn_blocking(move || waits.reached(PATIENCE))
        .await
        .unwrap();
    assert!(reached, "the start never left the core's task");

    // The start stands still. The core answers all the same.
    let asked = tokio::time::timeout(PATIENCE, core.request(Request::Host {})).await;
    assert!(
        matches!(asked, Ok(Response::Host { .. })),
        "the core waits with the start: {asked:?}"
    );

    // The start comes back: the request is answered, here with the program
    // that is not there.
    drop(hold);
    let opened = tokio::time::timeout(PATIENCE, opening)
        .await
        .expect("answered once the start came back");
    assert!(
        matches!(
            opened,
            Response::Error {
                code: ErrorCode::Spawn,
                ..
            }
        ),
        "{opened:?}"
    );
}

/// Before: a core that stood still locked nothing. The time without use, a
/// suspend and a screen lock were branches of the loop that stood, and the
/// window heard nothing. Now the vault is locked and the window told; and
/// when the core turns again the window hears that, and the vault opens
/// with the user's proof as ever (finding WT-M4: not locked for the rest of
/// the run).
///
/// The core's task is held here until the test lets go. The pace of the
/// watch is short so that the test is, and long against anything a loaded
/// machine does to a core that runs: five seconds without a single turn.
///
/// Fails without `self.core_seen(..)` in the watch's `run`
/// (`crate::vault_watch`), without `beat.stamp()` being the only thing the
/// watch needs of the core, and if the stall locks for good (the last
/// lines).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_core_that_hangs_locks_the_vault_and_tells_the_window() {
    let place = tempfile::tempdir().unwrap();
    let (core, mut events) = Core::start(CoreOptions {
        vault: Some(place.path().join("vault")),
        data: Some(place.path().join("data")),
        core_watch: Pace {
            every: Duration::from_millis(50),
            stalled_after: 100,
        },
        ..CoreOptions::default()
    });
    let master = || SecretText::new(MASTER.to_owned());
    assert_eq!(
        core.request(Request::SetUpVault { master: master() }).await,
        Response::Done
    );
    let seals = core.seals();
    assert!(matches!(seals.reading(), Reading::Open(_)));

    let (release, until) = std::sync::mpsc::channel();
    assert!(core.envelopes.send(Envelope::Hang(until)).await.is_ok());
    let mut told = Vec::new();
    while !told.contains(&Event::CoreStalled {}) {
        let event = tokio::time::timeout(PATIENCE, events.recv()).await;
        told.push(event.expect("told in time").expect("told before the end"));
    }

    let locked = Event::VaultLocked {
        why: VaultLockReason::CoreEnded,
    };
    let position = |event: &Event| told.iter().position(|said| said == event);
    assert!(
        position(&locked) < position(&Event::CoreStalled {}) && position(&locked).is_some(),
        "the lock comes first: {told:?}"
    );
    assert!(
        matches!(seals.reading(), Reading::Withheld(_)),
        "whoever still holds the vault finds it locked"
    );

    // The core comes back: the window hears it, and the vault opens again
    // with the master password.
    drop(release);
    loop {
        let event = tokio::time::timeout(PATIENCE, events.recv()).await;
        let event = event.expect("told in time").expect("told before the end");
        if event == (Event::CoreRecovered {}) {
            break;
        }
    }
    let again = tokio::time::timeout(
        PATIENCE,
        core.request(Request::UnlockVault { master: master() }),
    )
    .await
    .expect("the core answers again");
    assert!(!matches!(again, Response::Error { .. }), "{again:?}");
    assert!(matches!(seals.reading(), Reading::Open(_)));
}
