//! Who the keyring is, for Mimir's client of the Secret Service API
//! (`mimir_core::keyring_system`; `docs/SPEC.md`, "Der
//! System-Schlüsselbund als zweite Quelle", "Wer antwortet"; finding KR-M1
//! of the review of 24 December 2026).
//!
//! On the session bus the keyring is whoever owns its name. These tests
//! hold that a program started by Mimir (what runs in a pane is) is not
//! used as one, and that within a call nobody but the owner found at its
//! beginning is asked or heard.
//!
//! As in `tests/keyring_system.rs`: stand-ins of the test on a bus the test
//! starts itself, never the session bus of the user and never their
//! keyring. No secret in this file is anyone's.
#![cfg(feature = "system-keyring")]

#[path = "support/keyring_calls.rs"]
mod keyring_calls;
#[path = "support/secret_service.rs"]
mod secret_service;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use keyring_calls::*;
use mimir_core::keyring::{Asking, KeyringBackend, KeyringError, KeyringGuard};
use mimir_core::keyring_system::Patience;
use mimir_proto::{KeyringOwner, KeyringStanding};
use secret_service::{private_bus, serve, serve_at, somebody_at, Asked, Bus, PROMPT, SERVICE};
use tokio::sync::oneshot;
use zbus::{OwnedObjectPath, Variant};

const PATIENCE: Duration = Duration::from_secs(40);
/// Set for the run of this program that is a keyring of its own: the bus,
/// and where it writes down what it was asked.
const BUS: &str = "MIMIR_TEST_KEYRING_BUS";
const ASKED_OF_IT: &str = "MIMIR_TEST_KEYRING_ASKED";

/// The stand-in as a program of its own, when a test below starts this
/// program as one. Any other run of it does nothing.
#[test]
fn a_keyring_as_a_program() {
    let Ok(address) = std::env::var(BUS) else {
        return;
    };
    let asked = PathBuf::from(std::env::var_os(ASKED_OF_IT).expect("where to write"));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let service = serve_at(&address).await;
        let began = Instant::now();
        // Ended by the test; by itself should the test die.
        while began.elapsed() < PATIENCE * 3 {
            let calls = service.state().calls.join("\n");
            std::fs::write(&asked, calls).unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
}

/// A program this test started, ended with it.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts the stand-in as a child of this process, as Mimir starts the
/// program of a pane, and waits until it has the name.
async fn keyring_in_a_pane(bus: &Bus, asked: &Path) -> Program {
    let program = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_keyring_as_a_program", "--nocapture"])
        .args(["--test-threads", "1"])
        .env(BUS, &bus.address)
        .env(ASKED_OF_IT, asked)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let program = Program(program);
    let somebody = somebody_at(&bus.address).await;
    let began = Instant::now();
    loop {
        let owned = somebody
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "NameHasOwner",
                &SERVICE,
            )
            .await
            .unwrap()
            .body()
            .deserialize::<bool>()
            .unwrap();
        if owned {
            return program;
        }
        assert!(began.elapsed() < PATIENCE, "the stand-in never came up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A core without sessions that writes down which keyrings were not used.
#[derive(Default)]
struct Watching(Mutex<Vec<KeyringOwner>>);

impl KeyringGuard for Watching {
    fn session_roots(&self) -> oneshot::Receiver<Option<Vec<u32>>> {
        let (reply, answer) = oneshot::channel();
        let _ = reply.send(Some(Vec::new()));
        answer
    }

    fn refused(&self, owner: &KeyringOwner) {
        self.0.lock().unwrap().push(owner.clone());
    }
}

/// A program in a pane takes the name of the keyring. It is not offered,
/// and what the user keeps, reads or forgets by hand never reaches it: not
/// one call is made to it, so not even the names of Mimir's secrets are
/// told. The core hears who it was, and so does the user.
///
/// Would fail if: `Client::answer` went on with an owner that
/// `Client::uses` refuses, or `owner::judge` did not look at what the
/// owner descends from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyring_out_of_a_pane_is_not_offered_and_gets_nothing() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let place = tempfile::tempdir().unwrap();
    let asked = place.path().join("asked");
    let program = keyring_in_a_pane(&bus, &asked).await;
    let keyring = keyring(&bus);
    let watching = Arc::new(Watching::default());
    keyring.guard_with(watching.clone());

    assert!(!available(&keyring).await);
    assert_eq!(put(&keyring, NAME, WORD).await, Err(KeyringError::Refused));
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Refused));
    assert_eq!(delete(&keyring, NAME).await, Err(KeyringError::Refused));
    assert_eq!(entries(&keyring).await, Err(KeyringError::Refused));

    let owner = {
        let keyring = Arc::clone(&keyring);
        away(move || keyring.owner())
            .await
            .expect("somebody answers")
    };
    assert_eq!(owner.process, Some(program.0.id()));
    assert_eq!(owner.standing, KeyringStanding::Pane);
    assert!(owner.program.starts_with('/'), "{}", owner.program);
    let refused = watching.0.lock().unwrap().clone();
    assert!(refused.len() >= 5, "{refused:?}");
    assert!(refused.iter().all(|one| *one == owner));

    // It wrote down what it was asked after all of that: nothing.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(std::fs::read_to_string(&asked).unwrap(), "");
}

/// A keyring outside the panes is used, and whoever asked can say which
/// program answered.
///
/// Would fail if: `Client::answer` did not tell `Asking` who the owner is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whoever_asked_can_say_which_program_answered() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let _service = serve(&bus).await;
    let keyring = keyring(&bus);
    let watching = Arc::new(Watching::default());
    keyring.guard_with(watching.clone());
    assert_eq!(put(&keyring, NAME, WORD).await, Ok(()));
    let asking = Asking::new();
    let read = {
        let (keyring, asking) = (Arc::clone(&keyring), Arc::clone(&asking));
        away(move || {
            keyring
                .get_for(NAME, &asking)
                .map(|found| found.map(|secret| secret.expose().to_vec()))
        })
        .await
    };
    assert_eq!(read, Ok(Some(WORD.to_vec())));
    let program = asking.answered_by().expect("somebody answered");
    assert!(program.starts_with('/'), "{program}");
    assert!(watching.0.lock().unwrap().is_empty());
}

/// The owner is settled once for a whole call: a keyring that loses its
/// name in the middle is still the one that is asked, and whoever takes
/// the name then gets nothing of this call.
///
/// Would fail if: `Client::call` addressed the well-known name of the
/// keyring instead of the owner found at the beginning.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_owner_found_at_the_beginning_is_asked_to_the_end() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.gives_name_away = true;
    }
    let keyring = keyring(&bus);
    assert_eq!(get(&keyring, NAME).await, Ok(Some(WORD.to_vec())));
    // The harness: nobody has the name now.
    assert_eq!(get(&keyring, NAME).await, Err(KeyringError::Missing));
}

/// Waits until the stand-in was called this way.
async fn until_called(service: &secret_service::Service, call: &str) {
    let began = Instant::now();
    while service.state().called(call) == 0 {
        assert!(began.elapsed() < PATIENCE, "{call} never came");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// "The question was answered" counts only from the keyring that put it.
/// Another program of the user says it for a question that nobody
/// answered: Mimir goes on waiting, and takes the question back when its
/// patience is over.
///
/// Would fail if: the rule in `Client::prompt` named the well-known name of
/// the keyring as the sender (zbus does not compare that).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_else_can_say_that_the_question_was_answered() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    {
        let mut state = service.state();
        state.plant(LABEL, &[("application", MARK), ("id", NAME)], WORD);
        state.locked = true;
        state.asked = Some(Asked::Silent);
    }
    let keyring = keyring(&bus);
    let reading = {
        let keyring = Arc::clone(&keyring);
        tokio::spawn(async move { get(&keyring, NAME).await })
    };
    until_called(&service, PUT_QUESTION).await;
    let call = service.state().last_call.clone().expect("a call");
    let mimir = call.header().sender().expect("a sender").to_string();
    let somebody = somebody_at(&bus.address).await;
    somebody
        .emit_signal(
            Some(mimir.as_str()),
            PROMPT,
            "org.freedesktop.Secret.Prompt",
            "Completed",
            &(false, Variant::from("")),
        )
        .await
        .unwrap();
    assert_eq!(reading.await.unwrap(), Err(KeyringError::Slow));
    let state = service.state();
    assert_eq!(state.called(DISMISS), 1);
    assert_eq!(state.called(OPEN_SESSION), 0, "it went on as if opened");
}

/// A reply counts only from whoever was asked. Another program of the user
/// answers a search of Mimir's with "nothing there": it is not believed.
///
/// Would fail if: `Client::call_and_hear` took the first message with the
/// serial of its call for the reply, whoever sent it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_else_can_answer_for_the_keyring() {
    let Some(bus) = private_bus().await else {
        return;
    };
    let service = serve(&bus).await;
    service.state().silent = true;
    let keyring = keyring_with(
        &bus,
        Patience {
            call: Duration::from_secs(3),
            prompt: QUESTION,
        },
    );
    let listing = {
        let keyring = Arc::clone(&keyring);
        tokio::spawn(async move { entries(&keyring).await })
    };
    until_called(&service, SEARCH).await;
    let call = service.state().last_call.clone().expect("a call");
    let somebody = somebody_at(&bus.address).await;
    let nothing: Vec<OwnedObjectPath> = Vec::new();
    somebody
        .reply(&call.header(), &(nothing.clone(), nothing))
        .await
        .unwrap();
    assert_eq!(listing.await.unwrap(), Err(KeyringError::Slow));
}
