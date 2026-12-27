//! Mimir as the password helper of `ssh` (`docs/SPEC.md`, "Gespeichertes
//! Passwort oder Passphrase"): which question of `ssh` gets a stored secret,
//! the socket of the core with its one-time token, one try, the vault that
//! is locked, and what the log keeps.
//!
//! No `ssh` runs here: the test process plays the helper and asks the
//! socket itself, as `mimir` does when `ssh` starts it. The whole way with
//! the system's `ssh` and a `sshd` of the test is in
//! `crates/mimir-ui/tests/askpass_ssh.rs`, where the program `mimir` is
//! there to be the helper.

#[path = "support/asker.rs"]
mod asker;

use std::ffi::OsString;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mimir_core::askpass::{
    self, AskpassListener, AskpassServer, Asks, Hop, Recognised, Reply, Ticket,
};
use mimir_core::audit::{AuditLog, ReadEntry, ReadOutcome};
use mimir_core::harden::Hardened;
use mimir_core::hook_server::HookError;
use mimir_core::secrets::{Secret, SecretSource, Vault};
use mimir_proto::{Event, PaneId, SecretSlot};
use tokio::sync::mpsc;
use tokio::time::timeout;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
const PANE: PaneId = PaneId(4);
const MASTER: &[u8] = b"a master password of the test";
const PASSWORD: &[u8] = b"stored-Password of dev 42";
const JUMP_PASSWORD: &[u8] = b"stored-Password of the gate 7";
const PATIENCE: Duration = Duration::from_secs(20);
/// What the program `mimir` is in the environment of `ssh` here: it is
/// never started by these tests.
const PROGRAM: &str = "/opt/mimir/bin/mimir";

const DEV_ASKED: &str = "dev@build.example's password: ";
const HOST_KEY_QUESTION: &str = "The authenticity of host 'build.example (10.0.0.5)' can't be \
     established.\nED25519 key fingerprint is SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU.\n\
     This key is not known by any other names.\nAre you sure you want to continue connecting \
     (yes/no/[fingerprint])? ";

fn password_hop() -> Hop {
    Hop {
        slot: SecretSlot::Login,
        user: "dev".to_owned(),
        hosts: vec!["build.example".to_owned(), "10.0.0.5".to_owned()],
        asks: Asks::Password,
        away: 0,
    }
}

fn passphrase_hop(key: &str) -> Hop {
    Hop {
        slot: SecretSlot::Login,
        user: "dev".to_owned(),
        hosts: vec!["build.example".to_owned()],
        asks: Asks::Passphrase {
            key: key.to_owned(),
        },
        away: 0,
    }
}

fn jump_hop() -> Hop {
    Hop {
        slot: SecretSlot::Jump,
        user: "gate".to_owned(),
        hosts: vec!["jump.example".to_owned()],
        asks: Asks::Password,
        away: 1,
    }
}

// Which question gets the secret.

#[test]
fn the_password_question_of_ssh_for_the_user_and_host_of_the_profile_is_recognised() {
    let hops = [password_hop()];
    for asked in [
        DEV_ASKED,
        // ssh writes the host as it was given or resolved; case is no
        // difference in a host name.
        "dev@BUILD.example's password: ",
        "dev@10.0.0.5's password: ",
        // keyboard-interactive: ssh puts user and host in front of what
        // the server asks, and PAM asks this.
        "(dev@build.example) Password: ",
    ] {
        assert_eq!(recognised(asked, &hops), Recognised::Hop(0), "{asked:?}");
    }
}

#[test]
fn every_other_question_is_not_the_password_question() {
    let hops = [password_hop()];
    for asked in [
        // Another user, another host, another case of the user.
        "root@build.example's password: ",
        "dev@other.example's password: ",
        "Dev@build.example's password: ",
        "dev@build.example.evil's password: ",
        // Not exactly what ssh writes.
        "dev@build.example's password:",
        "dev@build.example's password: \n",
        " dev@build.example's password: ",
        "dev@build.example's Password: ",
        // A question of the server that imitates the one of ssh: ssh puts
        // the user and host in front, so it never reads like it.
        "(dev@build.example) dev@build.example's password: ",
        "(gate@jump.example) dev@build.example's password: ",
        "(dev@build.example) Verification code: ",
        "(dev@build.example) Password:",
        "(root@build.example) Password: ",
        // The questions ssh has to ask the user.
        HOST_KEY_QUESTION,
        "Are you sure you want to continue connecting (yes/no)? ",
        "Enter PIN for ED25519-SK key /home/dev/.ssh/id_ed25519_sk: ",
        "Enter passphrase for key '/home/dev/.ssh/id_ed25519': ",
        "dev@build.example's old password: ",
        "",
    ] {
        assert_eq!(recognised(asked, &hops), Recognised::Nothing, "{asked:?}");
    }
}

#[test]
fn the_passphrase_question_is_recognised_for_the_key_of_the_profile_only() {
    let key = "/home/dev/.ssh/id_ed25519";
    let hops = [passphrase_hop(key)];
    assert_eq!(
        recognised(
            "Enter passphrase for key '/home/dev/.ssh/id_ed25519': ",
            &hops
        ),
        Recognised::Hop(0)
    );
    for asked in [
        "Enter passphrase for key '/home/dev/.ssh/id_rsa': ",
        "Enter passphrase for key '/home/dev/.ssh/id_ed25519':",
        "Enter passphrase for key '/home/dev/.ssh/id_ed25519' ",
        // A profile with a key never answers a password question.
        DEV_ASKED,
        "(dev@build.example) Password: ",
    ] {
        assert_eq!(recognised(asked, &hops), Recognised::Nothing, "{asked:?}");
    }
}

#[test]
fn a_key_whose_path_ssh_would_cut_or_rewrite_is_never_answered() {
    // ssh writes at most 100 bytes of the path (`%.100s`): two keys with
    // the same start would ask the same question.
    let long = format!("/home/dev/{}/id_ed25519", "k".repeat(100));
    let cut: String = long.chars().take(100).collect();
    let asked = format!("Enter passphrase for key '{cut}': ");
    assert_eq!(
        recognised(&asked, &[passphrase_hop(&long)]),
        Recognised::Nothing
    );
    // `%` and `$` in a path are tokens and variables to ssh.
    for key in ["/home/dev/.ssh/id_%u", "/home/dev/.ssh/${KEY}"] {
        let asked = format!("Enter passphrase for key '{key}': ");
        assert_eq!(
            recognised(&asked, &[passphrase_hop(key)]),
            Recognised::Nothing,
            "{key}"
        );
    }
}

#[test]
fn a_question_that_fits_two_hops_is_answered_for_neither() {
    let same_as_target = Hop {
        slot: SecretSlot::Jump,
        ..password_hop()
    };
    assert_eq!(
        recognised(DEV_ASKED, &[password_hop(), same_as_target]),
        Recognised::Several
    );
    // Different users or hosts tell them apart.
    let hops = [password_hop(), jump_hop()];
    assert_eq!(recognised(DEV_ASKED, &hops), Recognised::Hop(0));
    assert_eq!(
        recognised("gate@jump.example's password: ", &hops),
        Recognised::Hop(1)
    );
}

fn recognised(asked: &str, hops: &[Hop]) -> Recognised {
    askpass::recognise(asked, hops)
}

// The socket of the core.

struct Setup {
    place: tempfile::TempDir,
    vault: Arc<Vault>,
    server: AskpassServer,
    events: mpsc::Receiver<Event>,
    /// Whether the profile vouches for its secret when it is handed out;
    /// it does unless a test says otherwise.
    vouches: Arc<std::sync::atomic::AtomicBool>,
}

impl Setup {
    fn socket(&self) -> PathBuf {
        self.place.path().join("run").join("askpass.sock")
    }

    fn audit(&self) -> PathBuf {
        self.place.path().join("audit")
    }

    /// A ticket for the test profile in pane 4, given to this process as
    /// if it were the `ssh` of the login.
    fn ticket(&self, hops: Vec<Hop>) -> Ticket {
        let ticket = self
            .server
            .issue(PROFILE, PANE, hops, self.vouching())
            .expect("a ticket");
        ticket.bind(std::process::id());
        ticket
    }

    /// What vouches for the test profile: [`Setup::vouches`].
    fn vouching(&self) -> askpass::Vouching {
        let vouches = Arc::clone(&self.vouches);
        Arc::new(move || vouches.load(std::sync::atomic::Ordering::SeqCst))
    }

    /// What the log of the logins holds, the oldest first.
    fn logged(&self) -> Vec<ReadEntry> {
        let directory = self.audit().join(askpass::LOG_DIRECTORY);
        if !directory.exists() {
            return Vec::new();
        }
        AuditLog::open(&directory)
            .and_then(|log| log.recent(100))
            .expect("the log reads")
            .entries
    }
}

/// A vault with the password of the profile and of its jump host, open or
/// locked, and the server of the socket with this patience for a locked
/// vault.
fn setup(open: bool, patience: Duration) -> Setup {
    setup_with(open, patience, PASSWORD)
}

fn setup_with(open: bool, patience: Duration, password: &[u8]) -> Setup {
    let place = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(&place.path().join("vault")));
    vault.set_up(&Secret::new(MASTER.to_vec())).unwrap();
    let own = askpass::secret_id(PROFILE, SecretSlot::Login).unwrap();
    let jump = askpass::secret_id(PROFILE, SecretSlot::Jump).unwrap();
    vault.put(&own, &Secret::new(password.to_vec())).unwrap();
    vault
        .put(&jump, &Secret::new(JUMP_PASSWORD.to_vec()))
        .unwrap();
    if !open {
        vault.lock();
    }
    let run = place.path().join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let listener = AskpassListener::bind(
        &run.join("askpass.sock"),
        &place.path().join("audit"),
        Path::new(PROGRAM),
    )
    .expect("the socket is bound")
    .with_patience(patience);
    let (events, receiver) = mpsc::channel(16);
    let server = askpass::start(listener, Some(Arc::clone(&vault)), events);
    Setup {
        place,
        vault,
        server,
        events: receiver,
        vouches: Arc::new(std::sync::atomic::AtomicBool::new(true)),
    }
}

/// Asks the socket as the helper does, away from the runtime.
async fn ask(setup: &Setup, token: &str, asked: &str) -> Reply {
    let (socket, token, asked) = (setup.socket(), token.to_owned(), asked.to_owned());
    timeout(
        PATIENCE,
        tokio::task::spawn_blocking(move || askpass::ask_core(&socket, &token, &asked, PATIENCE)),
    )
    .await
    .expect("an answer in time")
    .unwrap()
}

/// The same as the helper of the `ssh` to the jump host, which the `ssh` of
/// the login started: a process of its own.
async fn ask_at_the_jump_host(setup: &Setup, token: &str) -> Option<Vec<u8>> {
    let (socket, token) = (setup.socket(), token.to_owned());
    let asked = "gate@jump.example's password: ";
    tokio::task::spawn_blocking(move || asker::ask_from(&socket, &token, asked, 1))
        .await
        .unwrap()
}

fn secret_of(reply: &Reply) -> Option<Vec<u8>> {
    match reply {
        Reply::Secret(secret) => Some(secret.to_vec()),
        Reply::Pane => None,
    }
}

/// The tool, the profile, the pane and the outcome of each entry.
fn summary(entries: &[ReadEntry]) -> Vec<(String, Option<String>, Option<u64>, ReadOutcome)> {
    entries
        .iter()
        .map(|entry| {
            assert_eq!(entry.role, "login");
            assert_eq!(entry.client, "ssh");
            (
                entry.tool.clone(),
                entry.profile.clone(),
                entry.pane,
                entry.outcome.clone(),
            )
        })
        .collect()
}

fn given() -> (String, Option<String>, Option<u64>, ReadOutcome) {
    (
        "login_secret_given".to_owned(),
        Some(PROFILE.to_owned()),
        Some(PANE.0),
        ReadOutcome::Done,
    )
}

fn withheld(code: &str) -> (String, Option<String>, Option<u64>, ReadOutcome) {
    (
        "login_secret_withheld".to_owned(),
        Some(PROFILE.to_owned()),
        Some(PANE.0),
        ReadOutcome::Refused(code.to_owned()),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_password_question_gets_the_secret_once_and_a_second_one_goes_to_the_pane() {
    let setup = setup(true, PATIENCE);
    let ticket = setup.ticket(vec![password_hop()]);

    let first = ask(&setup, ticket.token(), DEV_ASKED).await;
    assert_eq!(secret_of(&first).as_deref(), Some(PASSWORD));
    // ssh asks again: the password was wrong. Mimir does not try twice.
    let second = ask(&setup, ticket.token(), DEV_ASKED).await;
    assert_eq!(secret_of(&second), None);
    assert_eq!(summary(&setup.logged()), [given(), withheld("barred")]);
}

/// Finding N1 of the fourth review: a secret out of the vault leaves only
/// if the profile vouches for it at that moment (its entry carries its
/// valid seal and says what the pane was opened with). Otherwise nothing
/// is given, `ssh` asks in the pane, and the log says why.
///
/// A new API (the vouch of `issue`); seen failing by mutation: without the
/// question to the vouch in `decide`, the secret is given.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_leaves_only_while_its_profile_vouches_for_it() {
    let setup = setup(true, PATIENCE);
    setup
        .vouches
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let ticket = setup.ticket(vec![password_hop()]);
    assert_eq!(
        secret_of(&ask(&setup, ticket.token(), DEV_ASKED).await),
        None
    );
    assert_eq!(summary(&setup.logged()), [withheld("not_confirmed")]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn questions_that_are_not_the_password_question_go_to_the_pane_and_cost_no_try() {
    let setup = setup(true, PATIENCE);
    let ticket = setup.ticket(vec![password_hop()]);

    for asked in [
        HOST_KEY_QUESTION,
        "(dev@build.example) dev@build.example's password: ",
        "root@build.example's password: ",
        "Enter PIN for ED25519-SK key /home/dev/.ssh/id_ed25519_sk: ",
    ] {
        assert_eq!(
            secret_of(&ask(&setup, ticket.token(), asked).await),
            None,
            "{asked:?}"
        );
    }
    // The question of ssh still gets its one try, and only that is logged.
    let answer = ask(&setup, ticket.token(), DEV_ASKED).await;
    assert_eq!(secret_of(&answer).as_deref(), Some(PASSWORD));
    assert_eq!(summary(&setup.logged()), [given()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_jump_host_gets_its_own_secret_and_the_target_its_own() {
    let setup = setup(true, PATIENCE);
    let ticket = setup.ticket(vec![password_hop(), jump_hop()]);

    let jump = ask_at_the_jump_host(&setup, ticket.token()).await;
    let target = ask(&setup, ticket.token(), DEV_ASKED).await;

    assert_eq!(jump.as_deref(), Some(JUMP_PASSWORD));
    assert_eq!(secret_of(&target).as_deref(), Some(PASSWORD));
    assert_eq!(summary(&setup.logged()), [given(), given()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_that_fits_two_hops_gets_nothing_and_is_logged() {
    let setup = setup(true, PATIENCE);
    let same = Hop {
        slot: SecretSlot::Jump,
        ..password_hop()
    };
    let ticket = setup.ticket(vec![password_hop(), same]);

    assert_eq!(
        secret_of(&ask(&setup, ticket.token(), DEV_ASKED).await),
        None
    );
    assert_eq!(summary(&setup.logged()), [withheld("invalid")]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_valid_token_nothing_is_given() {
    let setup = setup(true, PATIENCE);
    let ticket = setup.ticket(vec![password_hop()]);
    let token = ticket.token().to_owned();

    let unknown = "0".repeat(64);
    let mut wrong = token.clone();
    wrong.replace_range(..1, if token.starts_with('a') { "b" } else { "a" });
    for asked_with in [unknown.as_str(), "", "not a token", wrong.as_str()] {
        assert_eq!(
            secret_of(&ask(&setup, asked_with, DEV_ASKED).await),
            None,
            "{asked_with:?}"
        );
    }
    // A token is good for its login only: once the step of ssh is over, it
    // is gone.
    drop(ticket);
    assert_eq!(secret_of(&ask(&setup, &token, DEV_ASKED).await), None);
    let entries = setup.logged();
    assert!(!entries.is_empty());
    assert!(entries
        .iter()
        .all(|entry| entry.tool == "login_secret_withheld"
            && entry.outcome == ReadOutcome::Refused("protocol".to_owned())
            && entry.profile.is_none()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stolen_token_gets_nothing_in_a_process_that_does_not_descend_from_its_ssh() {
    let setup = setup(true, PATIENCE);
    let ticket = setup
        .server
        .issue(PROFILE, PANE, vec![password_hop()], setup.vouching())
        .unwrap();

    // The ssh of the login is not known yet: nobody descends from it.
    assert_eq!(
        secret_of(&ask(&setup, ticket.token(), DEV_ASKED).await),
        None
    );
    // The ssh is another process, and this one is not its child: it read
    // the token somewhere (`/proc/<pid>/environ`) and tries it.
    let mut other = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("sleep starts");
    ticket.bind(other.id());
    let answer = ask(&setup, ticket.token(), DEV_ASKED).await;
    let _ = other.kill();
    let _ = other.wait();

    assert_eq!(secret_of(&answer), None);
    assert_eq!(
        summary(&setup.logged()),
        [withheld("protocol"), withheld("protocol")]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_vault_locked_the_window_is_asked_and_nothing_is_given_until_it_opens() {
    let mut setup = setup(false, Duration::from_millis(400));
    let ticket = setup.ticket(vec![password_hop()]);

    // Nobody opens the vault: the question goes to the pane.
    let answer = ask(&setup, ticket.token(), DEV_ASKED).await;
    assert_eq!(secret_of(&answer), None);
    let waits = |waits| Event::LoginWantsVault { pane: PANE, waits };
    assert_eq!(setup.events.recv().await, Some(waits(true)));
    assert_eq!(setup.events.recv().await, Some(waits(false)));
    assert_eq!(summary(&setup.logged()), [withheld("not_confirmed")]);

    // A new login, and the user opens the vault while it waits.
    let setup = {
        let mut longer = self::setup(false, PATIENCE);
        let ticket = longer.ticket(vec![password_hop()]);
        let (socket, token) = (longer.socket(), ticket.token().to_owned());
        let asking = tokio::task::spawn_blocking(move || {
            askpass::ask_core(&socket, &token, DEV_ASKED, PATIENCE)
        });
        assert_eq!(
            timeout(PATIENCE, longer.events.recv()).await.unwrap(),
            Some(waits(true))
        );
        assert!(!asking.is_finished());
        assert!(
            longer.logged().is_empty(),
            "nothing given while it is locked"
        );
        longer.vault.unlock(&Secret::new(MASTER.to_vec())).unwrap();
        let answer = timeout(PATIENCE, asking).await.unwrap().unwrap();
        assert_eq!(secret_of(&answer).as_deref(), Some(PASSWORD));
        assert_eq!(
            timeout(PATIENCE, longer.events.recv()).await.unwrap(),
            Some(waits(false))
        );
        drop(ticket);
        longer
    };
    assert_eq!(summary(&setup.logged()), [given()]);
}

/// The same question as for the calls of AI clients (the rest of finding
/// G13): a helper that is gone before its answer still has its entry. This
/// server drops no future when a helper goes, so it holds; the test keeps
/// it so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_helper_that_leaves_while_its_login_waits_for_the_vault_is_in_the_log() {
    let setup = setup(false, PATIENCE);
    let ticket = setup.ticket(vec![password_hop()]);
    let (socket, token) = (setup.socket(), ticket.token().to_owned());
    let answer = tokio::task::spawn_blocking(move || {
        askpass::ask_core(&socket, &token, DEV_ASKED, Duration::from_millis(300))
    })
    .await
    .unwrap();
    assert_eq!(secret_of(&answer), None);

    for _ in 0..200 {
        if !setup.logged().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(summary(&setup.logged()), [withheld("not_confirmed")]);
}

// A lock of the vault (`docs/SPEC.md`, "Selbstsperre des Tresors").

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_lock_the_token_of_a_login_under_way_gets_nothing() {
    let setup = setup(true, PATIENCE);
    let ticket = setup.ticket(vec![password_hop(), jump_hop()]);
    // The jump host got its secret while the vault was open.
    let jump = ask_at_the_jump_host(&setup, ticket.token()).await;
    assert_eq!(jump.as_deref(), Some(JUMP_PASSWORD));

    // The vault is locked and opened again before the host asks: the login
    // was under way at the lock and ended with it, also with the vault
    // open again.
    setup.vault.lock();
    setup.vault.unlock(&Secret::new(MASTER.to_vec())).unwrap();
    let target = ask(&setup, ticket.token(), DEV_ASKED).await;
    assert_eq!(secret_of(&target), None);
    let entries = setup.logged();
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(entries[0].tool, "login_secret_given");
    // A token nobody knows any more: withheld, and named with no profile.
    assert_eq!(entries[1].tool, "login_secret_withheld");
    assert_eq!(
        entries[1].outcome,
        ReadOutcome::Refused("protocol".to_owned())
    );
    assert_eq!(entries[1].profile, None);
    // A new login after the lock is a new token, and gets its secret.
    let next = setup.ticket(vec![password_hop()]);
    let answer = ask(&setup, next.token(), DEV_ASKED).await;
    assert_eq!(secret_of(&answer).as_deref(), Some(PASSWORD));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_that_waits_for_the_vault_ends_when_it_is_locked() {
    let mut setup = setup(false, PATIENCE);
    let ticket = setup.ticket(vec![password_hop()]);
    let (socket, token) = (setup.socket(), ticket.token().to_owned());
    let asking = tokio::task::spawn_blocking(move || {
        askpass::ask_core(&socket, &token, DEV_ASKED, PATIENCE)
    });
    let waits = |waits| Event::LoginWantsVault { pane: PANE, waits };
    assert_eq!(
        timeout(PATIENCE, setup.events.recv()).await.unwrap(),
        Some(waits(true))
    );
    // Locked once more (by the user, the time without use, a suspend):
    // the login gives up long before its patience, and the question goes
    // to the pane.
    setup.vault.lock();
    let answer = timeout(Duration::from_secs(5), asking)
        .await
        .expect("the login ends with the lock")
        .unwrap();
    assert_eq!(secret_of(&answer), None);
    assert_eq!(
        timeout(PATIENCE, setup.events.recv()).await.unwrap(),
        Some(waits(false))
    );
    // The vault opened afterwards gives that login nothing either.
    setup.vault.unlock(&Secret::new(MASTER.to_vec())).unwrap();
    assert_eq!(
        secret_of(&ask(&setup, ticket.token(), DEV_ASKED).await),
        None
    );
    assert!(setup
        .logged()
        .iter()
        .all(|entry| entry.tool == "login_secret_withheld"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_ssh_would_cut_is_not_given() {
    for bad in [
        b"two\nlines".to_vec(),
        b"carriage\rreturn".to_vec(),
        b"nul\0byte".to_vec(),
        vec![b'x'; 1024],
    ] {
        let setup = setup_with(true, PATIENCE, &bad);
        let ticket = setup.ticket(vec![password_hop()]);
        assert_eq!(
            secret_of(&ask(&setup, ticket.token(), DEV_ASKED).await),
            None
        );
        assert_eq!(summary(&setup.logged()), [withheld("invalid")]);
    }
    // 1023 bytes are what ssh reads whole.
    let longest = vec![b'y'; 1023];
    let setup = setup_with(true, PATIENCE, &longest);
    let ticket = setup.ticket(vec![password_hop()]);
    assert_eq!(
        secret_of(&ask(&setup, ticket.token(), DEV_ASKED).await),
        Some(longest)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_secret_is_in_no_file_no_log_and_no_printed_form() {
    let setup = setup(true, PATIENCE);
    let ticket = setup.ticket(vec![password_hop()]);
    let reply = ask(&setup, ticket.token(), DEV_ASKED).await;
    assert_eq!(secret_of(&reply).as_deref(), Some(PASSWORD));

    // Printed, a reply shows nothing of what it carries.
    let printed = format!("{reply:?}");
    assert!(!contains(printed.as_bytes(), PASSWORD), "{printed}");
    // Nothing that was written beside the vault holds it: not the log, not
    // the socket's directory.
    for file in files_below(setup.place.path()) {
        if file.starts_with(setup.place.path().join("vault")) {
            continue;
        }
        let content = std::fs::read(&file).unwrap_or_default();
        assert!(!contains(&content, PASSWORD), "{}", file.display());
        assert!(
            !contains(&content, DEV_ASKED.as_bytes()),
            "{}",
            file.display()
        );
    }
    // The environment of ssh names the helper, the socket and the token,
    // and nothing else of the login.
    let environment: Vec<(String, OsString)> = ticket
        .environment()
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
    let value = |name: &str| {
        environment
            .iter()
            .find(|(named, _)| named == name)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(value("SSH_ASKPASS"), Some(OsString::from(PROGRAM)));
    assert_eq!(value("SSH_ASKPASS_REQUIRE"), Some(OsString::from("force")));
    assert_eq!(
        value(askpass::SOCKET_VARIABLE),
        Some(setup.socket().into_os_string())
    );
    let token = value(askpass::TOKEN_VARIABLE).expect("a token");
    let token = token.to_str().unwrap();
    assert_eq!(token, ticket.token());
    assert_eq!(token.len(), 64);
    assert!(token
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
    assert_eq!(environment.len(), 4);
    assert!(environment
        .iter()
        .all(|(_, value)| !contains(value.as_encoded_bytes(), PASSWORD)));
    // Two logins never share a token.
    let other = setup.ticket(vec![password_hop()]);
    assert_ne!(other.token(), ticket.token());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_helper_whose_memory_is_not_shielded_asks_nobody_and_gives_nothing() {
    // Finding L6 of the second review: the helper went on when the
    // program could not make itself unreadable or stop its core dumps,
    // and asked the core for the secret all the same. Now it asks neither
    // the core nor the pane: the core logs nothing and the secret is still
    // there for the token, as it would be for a helper that is shielded.
    let setup = setup(true, PATIENCE);
    let ticket = setup.ticket(vec![password_hop()]);
    for hardened in [
        Hardened {
            not_dumpable: false,
            no_core_file: true,
            ..Hardened::WHOLE
        },
        Hardened {
            not_dumpable: true,
            no_core_file: false,
            ..Hardened::WHOLE
        },
        Hardened {
            not_dumpable: false,
            no_core_file: false,
            ..Hardened::WHOLE
        },
    ] {
        for hint in [
            None,
            Some(OsString::from("confirm")),
            Some(OsString::from("none")),
        ] {
            let code = askpass::helper(
                hardened,
                OsString::from(ticket.token()).as_os_str(),
                Some(setup.socket().into_os_string()),
                OsString::from(DEV_ASKED),
                hint,
            );
            assert_eq!(code, askpass::NOTHING_GIVEN, "{hardened:?}");
        }
    }
    assert!(setup.logged().is_empty(), "{:?}", setup.logged());
    let first = ask(&setup, ticket.token(), DEV_ASKED).await;
    assert_eq!(secret_of(&first).as_deref(), Some(PASSWORD));
}

#[test]
fn the_socket_is_bound_only_in_a_private_directory_and_never_over_something() {
    let place = tempfile::tempdir().unwrap();
    let audit = place.path().join("audit");
    let program = Path::new(PROGRAM);
    let open = place.path().join("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        AskpassListener::bind(&open.join("askpass.sock"), &audit, program),
        Err(HookError::DirectoryNotPrivate(_))
    ));
    assert!(matches!(
        AskpassListener::bind(Path::new("askpass.sock"), &audit, program),
        Err(HookError::PathNotAbsolute(_))
    ));

    let private = place.path().join("private");
    std::fs::create_dir(&private).unwrap();
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700)).unwrap();
    let taken = private.join("taken");
    std::fs::write(&taken, b"mine").unwrap();
    assert!(matches!(
        AskpassListener::bind(&taken, &audit, program),
        Err(HookError::PathExists(_))
    ));
    assert_eq!(std::fs::read(&taken).unwrap(), b"mine");

    let path = private.join("askpass.sock");
    let bound = AskpassListener::bind(&path, &audit, program).expect("bound");
    let made = std::fs::symlink_metadata(&path).unwrap();
    assert!(made.file_type().is_socket());
    assert_eq!(made.mode() & 0o777, 0o600);
    drop(bound);
    assert!(std::fs::symlink_metadata(&path).is_err());
}

#[test]
fn the_socket_is_beside_the_control_socket() {
    let variable = |name: &str| (name == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_owned());
    assert_eq!(
        askpass::socket_path(variable),
        Some(PathBuf::from("/run/user/1000/mimir-rs/askpass.sock"))
    );
    assert_eq!(askpass::socket_path(|_| Some("relative".to_owned())), None);
    assert_eq!(askpass::socket_path(|_| None), None);
}

#[test]
fn a_secret_belongs_to_a_profile_by_the_name_the_vault_keeps_it_under() {
    assert_eq!(
        askpass::secret_id(PROFILE, SecretSlot::Login).map(|id| id.as_str().to_owned()),
        Some(format!("ssh/{PROFILE}/login"))
    );
    assert_eq!(
        askpass::secret_id(PROFILE, SecretSlot::Jump).map(|id| id.as_str().to_owned()),
        Some(format!("ssh/{PROFILE}/jump"))
    );
    for no_profile in ["", "../x", "0123456789ABCDEF0123456789ABCDEF", "abc"] {
        assert!(askpass::secret_id(no_profile, SecretSlot::Login).is_none());
    }
    // The vault is the source of this machine.
    let place = tempfile::tempdir().unwrap();
    assert_eq!(SecretSource::name(&Vault::open(place.path())), "vault");
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn files_below(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut waiting = vec![directory.to_owned()];
    while let Some(next) = waiting.pop() {
        for entry in std::fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => waiting.push(path),
                Ok(kind) if kind.is_file() => files.push(path),
                _ => {}
            }
        }
    }
    files
}

/// A stored secret Mimir does not give because the host key of the hop is
/// not really checked there (finding M6) is in the log of the logins as
/// well, for the profile and the pane, with its own word: the pane says
/// why, the log keeps that it happened (`docs/SPEC.md`, "Geheimnis nur bei
/// geprüftem Host-Schlüssel").
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_withheld_for_a_host_key_that_is_not_checked_is_logged() {
    let setup = setup(true, PATIENCE);
    assert!(setup.server.withheld_for_host_key(PROFILE, PANE).await);
    assert_eq!(
        summary(&setup.logged()),
        [(
            "login_secret_withheld_host_key".to_owned(),
            Some(PROFILE.to_owned()),
            Some(PANE.0),
            ReadOutcome::Refused("barred".to_owned()),
        )]
    );
}
