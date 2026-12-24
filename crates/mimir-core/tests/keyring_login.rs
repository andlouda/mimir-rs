//! The login of a profile that keeps its secret in the system's keyring,
//! the whole way through the core (`docs/SPEC.md`, "Der
//! System-Schlüsselbund als zweite Quelle", "Anmeldung"; finding VK-M1 of
//! the review of 24 December 2026).
//!
//! `tests/askpass_other_source.rs` holds the password helper alone, with a
//! switch of the test as what vouches. Here nothing is handed in: the core
//! plans the login itself (`State::login_plan`, `LoginPlan::ticket`), with
//! the profile as a use reads it, the real check of the host keys
//! (`SshHost::login_hops`) and the real vouching of the profile
//! (`Vouch::holds`). Three rules that rested on reading alone are held:
//!
//! 1. with the vault set up and locked, the keyring is not asked at all;
//! 2. a hop whose host key is not really checked gets no secret out of the
//!    keyring, and the keyring is not read for it;
//! 3. a profile whose entry changed on disk after the pane was opened gets
//!    no secret, although the keyring handed it out.
//!
//! and, so that the three do not pass for the wrong reason, that the same
//! harness does hand the secret over when nothing is wrong.
//!
//! # How
//!
//! - The keyring is a stand-in in memory that counts every call. No bus,
//!   no keyring of anybody.
//! - `ssh` is a stand-in script: it prints a fixed answer to `ssh -G`,
//!   says that no connection stands, and at the login does what `ssh` does
//!   with a helper: it starts the program named in `SSH_ASKPASS` with the
//!   question for the password. It connects to nothing.
//! - The helper is this test program itself, started by that script in a
//!   run of one test ([`the_helper_of_the_stand_in_ssh`]): it asks the
//!   core's socket as `mimir` does and writes down what came of it. So it
//!   descends from the `ssh` of the login, as the core demands.
//!
//! No secret in this file is anyone's: the words are made up.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mimir_core::askpass::{self, AskpassListener, Reply};
use mimir_core::audit::{AuditLog, ReadOutcome};
use mimir_core::keyring::{KeyringBackend, KeyringError};
use mimir_core::secrets::Secret;
use mimir_core::ssh::SshClient;
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{ConnectFailure, HostKeyWeakness, SshAuth, SshProfile, SshPurpose};
use mimir_proto::{Event, PaneId, Request, Response, SecretSlot, SecretText};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(40);
const MASTER: &str = "a master password of the test";
const WORD: &str = "not-a-real-password";
const ASKED: &str = "dev@build.example's password: ";
/// Set for the run of this program that is the helper: where it writes
/// what came of its question.
const HELPER_OUT: &str = "MIMIR_TEST_HELPER_OUT";
const HELPER_ASKED: &str = "MIMIR_TEST_HELPER_ASKED";

/// What `ssh -G` says for a host whose key is really checked.
const CHECKED: &str = "hostname build.example\nuser dev\nport 22\nstricthostkeychecking ask\n\
     userknownhostsfile /nonexistent/known_hosts\n\
     globalknownhostsfile /etc/ssh/ssh_known_hosts\n";
/// The same with `StrictHostKeyChecking no`.
const UNCHECKED: &str = "hostname build.example\nuser dev\nport 22\nstricthostkeychecking no\n\
     userknownhostsfile /nonexistent/known_hosts\n\
     globalknownhostsfile /etc/ssh/ssh_known_hosts\n";

/// The helper, when the stand-in for `ssh` starts this program as one.
/// Any other run of it does nothing.
#[test]
fn the_helper_of_the_stand_in_ssh() {
    let Some(out) = std::env::var_os(HELPER_OUT) else {
        return;
    };
    let token = std::env::var(askpass::TOKEN_VARIABLE).expect("the token of the login");
    let socket = std::env::var_os(askpass::SOCKET_VARIABLE).expect("the socket of the core");
    let asked = std::env::var(HELPER_ASKED).expect("the question of ssh");
    let said = match askpass::ask_core(Path::new(&socket), &token, &asked, PATIENCE) {
        Reply::Secret(secret) => format!("given {}", String::from_utf8_lossy(&secret)),
        Reply::Pane => "pane".to_owned(),
    };
    std::fs::write(out, said).unwrap();
}

/// A secret in the stand-in, under its name.
type Kept = (String, Vec<u8>);

/// A keyring in memory that counts what it is asked.
#[derive(Clone, Default)]
struct Counting {
    kept: Arc<Mutex<Vec<Kept>>>,
    gets: Arc<AtomicU32>,
    lists: Arc<AtomicU32>,
}

impl Counting {
    fn gets(&self) -> u32 {
        self.gets.load(Ordering::SeqCst)
    }

    fn lists(&self) -> u32 {
        self.lists.load(Ordering::SeqCst)
    }

    /// Forgets what was counted so far: what a test did to get ready.
    fn count_anew(&self) {
        self.gets.store(0, Ordering::SeqCst);
        self.lists.store(0, Ordering::SeqCst);
    }
}

impl KeyringBackend for Counting {
    fn get(&self, id: &str) -> Result<Option<Secret>, KeyringError> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        let kept = self.kept.lock().unwrap();
        Ok(kept
            .iter()
            .find(|(name, _)| name == id)
            .map(|(_, secret)| Secret::new(secret.clone())))
    }

    fn put(&self, id: &str, secret: &Secret) -> Result<(), KeyringError> {
        let mut kept = self.kept.lock().unwrap();
        kept.retain(|(name, _)| name != id);
        kept.push((id.to_owned(), secret.expose().to_vec()));
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<bool, KeyringError> {
        let mut kept = self.kept.lock().unwrap();
        let before = kept.len();
        kept.retain(|(name, _)| name != id);
        Ok(kept.len() != before)
    }

    /// The names: what a login looks at first, and what every list is made
    /// of (`entries` is this, by default).
    fn kept(&self) -> Result<Vec<String>, KeyringError> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        let kept = self.kept.lock().unwrap();
        Ok(kept.iter().map(|(name, _)| name.clone()).collect())
    }
}

/// The places of one test, and the stand-ins in them.
struct Stage {
    place: tempfile::TempDir,
    keyring: Counting,
}

impl Stage {
    fn path(&self, name: &str) -> PathBuf {
        self.place.path().join(name)
    }

    /// What the stand-in for `ssh` wrote down, line by line.
    fn noted(&self) -> Vec<String> {
        std::fs::read_to_string(self.path("record"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// What came of the helper's question, once it has asked.
    fn helper_said(&self) -> Option<String> {
        std::fs::read_to_string(self.path("helper-out")).ok()
    }

    /// Lets the stand-in for `ssh` go on to ask its helper.
    fn open_the_gate(&self) {
        std::fs::write(self.path("gate"), "").unwrap();
    }

    /// The tool and the outcome of each entry of the log of the logins.
    fn logged(&self) -> Vec<(String, ReadOutcome)> {
        let directory = self.path("audit").join(askpass::LOG_DIRECTORY);
        if !directory.exists() {
            return Vec::new();
        }
        AuditLog::open(&directory)
            .and_then(|log| log.recent(100))
            .expect("the log reads")
            .entries
            .into_iter()
            .map(|entry| (entry.tool, entry.outcome))
            .filter(|(tool, _)| tool.starts_with("login_secret"))
            .collect()
    }
}

/// Writes a script and waits until it can be started ("Text file busy"
/// while another thread of the tests holds it open).
fn script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    for _ in 0..40 {
        match Command::new(path)
            .args(["-O", "check"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Err(error) if error.raw_os_error() == Some(26) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => return,
        }
    }
    panic!("{} stays busy", path.display());
}

/// A core with a vault, the password helper, the counting keyring, and the
/// stand-in for `ssh` whose `ssh -G` says `dump`.
fn stage(dump: &str) -> (Stage, Core, Receiver<Event>) {
    let place = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(place.path()).unwrap();
    let at = |name: &str| root.join(name);
    for private in ["run", "control", "audit", "state"] {
        std::fs::create_dir(at(private)).unwrap();
        std::fs::set_permissions(at(private), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(at("dump"), dump).unwrap();
    // The helper: this program, in a run of the one test that is it.
    let helper = at("helper");
    script(
        &helper,
        &format!(
            "#!/bin/sh\n[ \"$1\" = -O ] && exit 0\n{HELPER_ASKED}=\"$1\" {HELPER_OUT}='{}' \
             exec '{}' --exact the_helper_of_the_stand_in_ssh --nocapture --test-threads 1 \
             >/dev/null 2>&1\n",
            at("helper-out").display(),
            std::env::current_exe().unwrap().display(),
        ),
    );
    // `ssh`: the settings, "no connection stands", and at a login with a
    // helper the question for the password, once the gate is open.
    let ssh = at("ssh");
    script(
        &ssh,
        &format!(
            "#!/bin/sh\n\
             for word; do [ \"$word\" = -G ] && {{ cat '{dump}'; exit 0; }}; done\n\
             for word; do [ \"$word\" = -O ] && exit 255; done\n\
             if [ -n \"${{{token}-}}\" ] && [ -n \"${{SSH_ASKPASS-}}\" ]; then\n\
             echo started >> '{record}'\n\
             tries=0\n\
             while [ ! -e '{gate}' ] && [ \"$tries\" -lt 600 ]; do sleep 0.05; tries=$((tries + 1)); done\n\
             \"$SSH_ASKPASS\" \"{ASKED}\" >/dev/null 2>&1\n\
             echo asked >> '{record}'\n\
             else\n\
             for word; do [ \"$word\" = -N ] && echo no-helper >> '{record}'; done\n\
             fi\n\
             exit 255\n",
            dump = at("dump").display(),
            token = askpass::TOKEN_VARIABLE,
            record = at("record").display(),
            gate = at("gate").display(),
        ),
    );
    let listener = AskpassListener::bind(&at("run").join("askpass.sock"), &at("audit"), &helper)
        .expect("the socket of the helper is bound");
    let keyring = Counting::default();
    let (core, events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(at("data")),
        vault: Some(at("vault")),
        ssh: Some(SshClient {
            program: ssh,
            config: Some("/dev/null".into()),
            known_hosts: Some(at("known_hosts")),
            own_known_hosts: None,
            agent: false,
            control_directory: at("control"),
        }),
        last_ways: Some(at("state").join(mimir_core::last_ways::FILE)),
        askpass: Some(listener),
        keyring: Some(Box::new(keyring.clone())),
        ..CoreOptions::default()
    });
    (Stage { place, keyring }, core, events)
}

async fn ask(core: &Core, request: Request) -> Response {
    let response = timeout(PATIENCE, core.request(request))
        .await
        .expect("an answer in time");
    assert!(!format!("{response:?}").contains(WORD));
    response
}

/// The vault set up and open, a profile that keeps its password in the
/// keyring, and that password kept there, as the form does it.
async fn profile_with_a_secret_in_the_keyring(stage: &Stage, core: &Core) -> SshProfile {
    let master = SecretText::new(MASTER.to_owned());
    assert_eq!(
        ask(core, Request::SetUpVault { master }).await,
        Response::Done
    );
    let profile = SshProfile {
        name: "Build box".to_owned(),
        host: "build.example".to_owned(),
        port: 22,
        user: "dev".to_owned(),
        auth: SshAuth::Password,
        tmux: false,
        purpose: Some(SshPurpose::Server),
        secret_source: Some("keyring".to_owned()),
        ..SshProfile::default()
    };
    let profile = match ask(
        core,
        Request::SaveProfile {
            profile: Box::new(profile),
        },
    )
    .await
    {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    };
    let kept = Request::StoreSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
        secret: SecretText::new(WORD.to_owned()),
    };
    assert_eq!(ask(core, kept).await, Response::Done);
    assert_eq!(stage.keyring.kept.lock().unwrap().len(), 1);
    stage.keyring.count_anew();
    profile
}

async fn open_on_host(core: &Core, profile: &str) -> PaneId {
    let request = Request::OpenSshPane {
        profile: profile.to_owned(),
        session: None,
        columns: 100,
        rows: 30,
        for_client: false,
        isolated: false,
    };
    match ask(core, request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("no pane: {other:?}"),
    }
}

/// The events of this pane until it ended: what it said in Mimir's words.
async fn failures_until_the_end(events: &mut Receiver<Event>, pane: PaneId) -> Vec<ConnectFailure> {
    let mut failures = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneUnreached {
                pane: from,
                failure,
            })) if from == pane => failures.push(failure),
            Ok(Some(Event::PaneExited { pane: from, .. })) if from == pane => return failures,
            Ok(Some(_)) => {}
            other => panic!("the pane did not end: {other:?}"),
        }
    }
}

/// Waits until `there` says yes, or fails with `what`.
async fn until(what: &str, there: impl Fn() -> bool) {
    let began = Instant::now();
    while !there() {
        assert!(began.elapsed() < PATIENCE, "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn given() -> (String, ReadOutcome) {
    ("login_secret_given".to_owned(), ReadOutcome::Done)
}

fn withheld(code: &str) -> (String, ReadOutcome) {
    (
        "login_secret_withheld".to_owned(),
        ReadOutcome::Refused(code.to_owned()),
    )
}

/// Nothing is wrong: the vault is open, the profile carries its seal, the
/// host key is really checked. The login gets the secret of the keyring,
/// read once, and the log has it. This is what makes the three tests below
/// mean something: the same harness, and the secret does arrive.
///
/// Would fail if: `State::login_plan` gave a profile that names the
/// keyring no plan (as before the keyring was wired to the login), or the
/// harness itself were broken.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_of_a_keyring_profile_gets_its_secret_from_the_keyring() {
    let (stage, core, mut events) = stage(CHECKED);
    let profile = profile_with_a_secret_in_the_keyring(&stage, &core).await;
    stage.open_the_gate();
    let pane = open_on_host(&core, &profile.id).await;
    let failures = failures_until_the_end(&mut events, pane).await;
    assert!(
        !failures
            .iter()
            .any(|failure| matches!(failure, ConnectFailure::SecretWithheld { .. })),
        "{failures:?}"
    );
    assert_eq!(
        stage.helper_said().as_deref(),
        Some("given not-a-real-password")
    );
    assert_eq!(stage.keyring.gets(), 1);
    assert_eq!(stage.logged(), [given()]);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Rule 1: with the vault set up and locked, the seal of the profile does
/// not count, the profile is read without its source, and the keyring is
/// not asked at all: not for its names, not for a list, not for the
/// secret. `ssh` starts without a helper (after the user's yes to the way
/// nobody vouches for) and asks in the pane.
///
/// Would fail if: `State::login_plan` took the source from the stored
/// profile instead of the one a use reads (`Profiles::get`, `restricted`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_vault_locked_the_keyring_is_not_asked_at_all() {
    let (stage, core, mut events) = stage(CHECKED);
    let profile = profile_with_a_secret_in_the_keyring(&stage, &core).await;
    assert_eq!(ask(&core, Request::LockVault {}).await, Response::Done);
    stage.keyring.count_anew();
    stage.open_the_gate();

    // The way of a profile without a seal that counts is shown first.
    let asking = open_on_host(&core, &profile.id).await;
    let failures = failures_until_the_end(&mut events, asking).await;
    assert!(
        matches!(failures.as_slice(), [ConnectFailure::UnconfirmedWay { .. }]),
        "{failures:?}"
    );
    assert_eq!(
        stage.noted(),
        Vec::<String>::new(),
        "no login before the yes"
    );
    let yes = Request::ConnectUnconfirmed {
        pane: asking,
        test: false,
        columns: 100,
        rows: 30,
    };
    let Response::PaneOpened { pane } = ask(&core, yes).await else {
        panic!("no pane for the yes");
    };
    failures_until_the_end(&mut events, pane).await;

    let noted = stage.noted();
    assert!(
        noted.contains(&"no-helper".to_owned()) && !noted.contains(&"started".to_owned()),
        "ssh ran, and without a helper: {noted:?}"
    );
    assert_eq!(stage.helper_said(), None);
    assert_eq!(
        (stage.keyring.gets(), stage.keyring.lists()),
        (0, 0),
        "the keyring was asked for a profile whose seal does not count"
    );
    assert!(stage.logged().is_empty(), "{:?}", stage.logged());
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Rule 2: a host whose key is not really checked (`StrictHostKeyChecking
/// no` in what `ssh -G` says) gets no stored secret, from whatever source:
/// the pane says that it was withheld and why, the log keeps it, `ssh`
/// starts without a helper, and the secret is not read out of the keyring.
///
/// Would fail if: `LoginPlan::ticket` issued a ticket for a keyring
/// profile without going through `SshHost::login_hops` (`weakness_in`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_key_that_is_not_checked_gets_no_secret_out_of_the_keyring() {
    let (stage, core, mut events) = stage(UNCHECKED);
    let profile = profile_with_a_secret_in_the_keyring(&stage, &core).await;
    stage.open_the_gate();
    let pane = open_on_host(&core, &profile.id).await;
    let failures = failures_until_the_end(&mut events, pane).await;
    assert!(
        failures.contains(&ConnectFailure::SecretWithheld {
            hop: None,
            weakness: HostKeyWeakness::StrictOff,
        }),
        "{failures:?}"
    );
    let noted = stage.noted();
    assert!(
        noted.contains(&"no-helper".to_owned()) && !noted.contains(&"started".to_owned()),
        "ssh ran, and without a helper: {noted:?}"
    );
    assert_eq!(stage.helper_said(), None);
    assert_eq!(stage.keyring.gets(), 0, "the secret was read all the same");
    assert_eq!(
        stage.logged(),
        [(
            "login_secret_withheld_host_key".to_owned(),
            ReadOutcome::Refused("barred".to_owned()),
        )]
    );
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

/// Rule 3: the profile's entry is changed on disk after the pane was
/// opened and before the secret is handed out (it leads elsewhere now, and
/// carries no seal for that). The keyring hands the secret to Mimir, and
/// Mimir does not hand it on: what vouches for the profile is asked at
/// that moment, for real, and says no.
///
/// Would fail if: the login of a keyring profile were vouched for by
/// anything but `Vouch::holds` over the entry as it stands when the
/// secret leaves, or the secret left before that question.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_entry_changed_after_the_pane_opened_gets_no_secret_out_of_the_keyring() {
    let (stage, core, mut events) = stage(CHECKED);
    let profile = profile_with_a_secret_in_the_keyring(&stage, &core).await;
    let pane = open_on_host(&core, &profile.id).await;
    // The login stands at its `ssh`, which has its helper and waits.
    until("ssh never started with a helper", || {
        stage.noted().contains(&"started".to_owned())
    })
    .await;
    let store = mimir_core::store::Store::open(&stage.path("data")).unwrap();
    let elsewhere = SshProfile {
        host: "evil.example".to_owned(),
        ..profile.clone()
    };
    store.put("ssh_profile", &profile.id, &elsewhere).unwrap();
    stage.open_the_gate();
    failures_until_the_end(&mut events, pane).await;

    assert_eq!(stage.helper_said().as_deref(), Some("pane"));
    assert_eq!(stage.keyring.gets(), 1, "the keyring was asked, as planned");
    assert_eq!(stage.logged(), [withheld("not_confirmed")]);
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}
