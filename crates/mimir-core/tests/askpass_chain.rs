//! Stored secrets on a way with several jump hosts (`docs/SPEC.md`, "Ketten
//! von Jump Hosts"): each goes to the `ssh` of its own hop and to no other,
//! whatever the words of a question say. No `ssh` runs here; processes of
//! the test stand in for the chain of them.

#[path = "support/asker.rs"]
mod asker;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mimir_core::askpass::{self, AskpassListener, AskpassServer, Asks, Hop, Ticket};
use mimir_core::audit::{AuditLog, ReadOutcome};
use mimir_core::secrets::{Secret, SecretSource, Vault};
use mimir_proto::{PaneId, SecretSlot};
use tokio::sync::mpsc;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
/// The places of the secrets of the target and of three hops.
const SLOTS: [SecretSlot; 4] = [
    SecretSlot::Login,
    SecretSlot::Jump,
    SecretSlot::Hop(2),
    SecretSlot::Hop(3),
];

struct Setup {
    place: tempfile::TempDir,
    server: AskpassServer,
}

fn secret_for(slot: SecretSlot) -> Vec<u8> {
    format!("made-up secret for {slot:?}").into_bytes()
}

fn setup() -> Setup {
    let place = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(&place.path().join("vault")));
    let master = Secret::new(b"a master password of the test".to_vec());
    vault.set_up(&master).unwrap();
    for slot in SLOTS {
        let id = askpass::secret_id(PROFILE, slot).unwrap();
        vault.put(&id, &Secret::new(secret_for(slot))).unwrap();
    }
    let run = place.path().join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let listener = AskpassListener::bind(
        &run.join("askpass.sock"),
        &place.path().join("audit"),
        Path::new("/opt/mimir/bin/mimir"),
    )
    .unwrap();
    let (events, _) = mpsc::channel(16);
    let server = askpass::start(listener, Some(vault), events);
    Setup { place, server }
}

impl Setup {
    fn ticket(&self, hops: Vec<Hop>) -> Ticket {
        let vouch: askpass::Vouching = Arc::new(|| true);
        let ticket = self.server.issue(PROFILE, PaneId(4), hops, vouch).unwrap();
        ticket.bind(std::process::id());
        ticket
    }

    async fn ask(&self, ticket: &Ticket, asked: &str, away: usize) -> Option<Vec<u8>> {
        let socket: PathBuf = self.place.path().join("run").join("askpass.sock");
        let (token, asked) = (ticket.token().to_owned(), asked.to_owned());
        tokio::task::spawn_blocking(move || asker::ask_from(&socket, &token, &asked, away))
            .await
            .unwrap()
    }

    fn outcomes(&self) -> Vec<ReadOutcome> {
        let directory = self.place.path().join("audit").join(askpass::LOG_DIRECTORY);
        let log = AuditLog::open(&directory).unwrap();
        let entries = log.recent(100).unwrap().entries;
        entries.into_iter().map(|entry| entry.outcome).collect()
    }
}

fn hop(slot: SecretSlot, user: &str, host: &str, away: usize) -> Hop {
    Hop {
        slot,
        user: user.to_owned(),
        hosts: vec![host.to_owned()],
        asks: Asks::Password,
        away,
    }
}

/// Fails if a secret were given to a hop by the words of the question alone
/// (the look at `Hop::away` in `askpass::decide`): the `ssh` to hop 1 asks
/// with the words of hop 2, and gets nothing; the one to hop 2 then still
/// has its one try.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_password_of_hop_2_never_reaches_hop_1() {
    let setup = setup();
    // The way: hop 1, hop 2, the target.
    let ticket = setup.ticket(vec![
        hop(SecretSlot::Login, "dev", "target.example", 0),
        hop(SecretSlot::Hop(2), "two", "two.example", 1),
        hop(SecretSlot::Jump, "one", "one.example", 2),
    ]);
    let of_two = "two@two.example's password: ";
    let of_the_target = "dev@target.example's password: ";

    assert_eq!(setup.ask(&ticket, of_two, 2).await, None);
    assert_eq!(setup.ask(&ticket, of_the_target, 2).await, None);
    assert_eq!(setup.ask(&ticket, of_the_target, 1).await, None);
    let refused = ReadOutcome::Refused("invalid".to_owned());
    assert_eq!(setup.outcomes(), vec![refused; 3]);

    for (asked, away, slot) in [
        ("one@one.example's password: ", 2, SecretSlot::Jump),
        (of_two, 1, SecretSlot::Hop(2)),
        (of_the_target, 0, SecretSlot::Login),
    ] {
        assert_eq!(
            setup.ask(&ticket, asked, away).await,
            Some(secret_for(slot)),
            "{asked}"
        );
    }
}

/// Two hops of one user at one address, told apart by their port alone, ask
/// with the same words. Only one of them has a stored secret that may be
/// given (the other's host key is not really checked): fails if the other
/// got it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hop_that_asks_with_the_same_words_gets_nothing_of_another() {
    let setup = setup();
    let ticket = setup.ticket(vec![hop(SecretSlot::Hop(3), "dev", "gate.example", 1)]);
    let asked = "dev@gate.example's password: ";
    assert_eq!(setup.ask(&ticket, asked, 2).await, None);
    assert_eq!(
        setup.ask(&ticket, asked, 1).await,
        Some(secret_for(SecretSlot::Hop(3)))
    );
}

/// Review of the patch for chains, S3: a shell that does not become what it
/// starts stands between two `ssh` of the way. The helper of the `ssh` to
/// hop 1 then stood where the one of hop 2 stands, and a question worded as
/// hop 2's got the secret of hop 2.
///
/// Fails where `asking_ssh` counts the processes between the helper and the
/// login without asking whether each is the program of the login
/// (`lineage::each_runs_as`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_between_two_ssh_of_the_way_shifts_no_place() {
    let setup = setup();
    let ticket = setup.ticket(vec![
        hop(SecretSlot::Login, "dev", "target.example", 0),
        hop(SecretSlot::Hop(2), "two", "two.example", 1),
        hop(SecretSlot::Jump, "one", "one.example", 2),
    ]);
    let socket: PathBuf = setup.place.path().join("run").join("askpass.sock");
    let behind_a_shell = |asked: &'static str, away: usize| {
        let (socket, token) = (socket.clone(), ticket.token().to_owned());
        tokio::task::spawn_blocking(move || {
            asker::ask_from_behind_a_shell(&socket, &token, asked, away)
        })
    };
    let of_two = "two@two.example's password: ";
    let of_one = "one@one.example's password: ";
    // The shell and the helper: two steps without the check, the place of
    // hop 2. With one more `ssh`: the place of hop 1.
    assert_eq!(behind_a_shell(of_two, 0).await.unwrap(), None);
    assert_eq!(behind_a_shell(of_one, 1).await.unwrap(), None);
    // It cost neither hop its one try.
    assert_eq!(
        setup.ask(&ticket, of_two, 1).await,
        Some(secret_for(SecretSlot::Hop(2)))
    );
    assert_eq!(
        setup.ask(&ticket, of_one, 2).await,
        Some(secret_for(SecretSlot::Jump))
    );
}
