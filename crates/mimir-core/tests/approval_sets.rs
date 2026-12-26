//! Sets of approvals (`docs/SPEC.md`, "Freigabe-Sets"): a set lets exactly
//! its rules through, in the panes it is on in; nothing the judge refuses or
//! asks about every time; nothing without its seal or with the vault locked;
//! and the log names the set and the rule. The vault is a place in memory
//! that the test opens and locks; the store is a real one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Offer, PaneSession, Refusal,
    Reply, Role, SealedKind, Service, UserChange, Verdict, SET_OFF, SET_ON,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::command;
use mimir_core::seal::{MemorySeals, Seals, PROFILE_KIND};
use mimir_core::sets::{
    review, ApprovalSet, SetRule, SetValue, Shape, MAX_FILE, PANE_SETS_KIND, REVIEW, SET_KIND,
};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::control::{Levels, PaneInfo, ServerMessage, Tool};
use mimir_proto::ssh::{SshProfile, SshPurpose};
use serde_json::{json, Value};

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/tool_sweep.rs"]
mod tool_sweep;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
const MADE: u64 = 1_700_000_000;

#[derive(Default)]
struct Log {
    entries: Mutex<Vec<AuditEntry>>,
    broken: Mutex<bool>,
    /// Happens once, while the next entry is written.
    meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        if *self.broken.lock().unwrap() {
            return Err(AuditError);
        }
        let step = self.meanwhile.lock().unwrap().take();
        if let Some(step) = step {
            step();
        }
        self.entries.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// The panes 1 to 3, whose shells wait at their prompt; its user answers
/// what the test says.
struct Window {
    answer: Mutex<Verdict>,
    questions: Mutex<Vec<Confirmation>>,
    /// Happens once, when the gate looks at the panes again after an answer.
    after_answer: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// The user has answered a question.
    answered: AtomicBool,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        if self.answered.load(Ordering::SeqCst) {
            let step = self.after_answer.lock().unwrap().take();
            if let Some(step) = step {
                step();
            }
        }
        let panes = (1..=3)
            .map(|pane| PaneInfo {
                pane,
                title: String::new(),
                host: String::new(),
                active: false,
                minimized: false,
                zoomed: false,
                name: None,
                agent: None,
                tmux: true,
                folder: None,
                simple_commands_unasked: false,
            })
            .collect();
        Box::pin(async move { Ok(panes) })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { true })
    }

    fn confirm_offer(&self, question: Confirmation, _offer: Offer) -> Reply<'_, Verdict> {
        self.questions.lock().unwrap().push(question);
        let answer = *self.answer.lock().unwrap();
        self.answered.store(true, Ordering::SeqCst);
        Box::pin(async move { answer })
    }

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { Some(true) })
    }
}

struct Setup {
    gate: Arc<Gate>,
    window: Arc<Window>,
    place: Arc<MemorySeals>,
    seals: Seals,
    store: Arc<Store>,
    log: Arc<Log>,
    directory: tempfile::TempDir,
}

fn started(
    window: &Arc<Window>,
    log: &Arc<Log>,
    seals: &Seals,
    store: &Arc<Store>,
    directory: &tempfile::TempDir,
) -> Arc<Gate> {
    let gate = Gate::with_clock(window.clone(), log.clone(), || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    gate.use_seals(seals.clone());
    gate.use_store(store.clone(), directory.path().to_owned());
    Arc::new(gate)
}

/// With the vault open, and pane 1 in a session on this machine.
fn setup() -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let window = Arc::new(Window {
        answer: Mutex::new(Verdict::Once),
        questions: Mutex::new(Vec::new()),
        after_answer: Mutex::new(None),
        answered: AtomicBool::new(false),
    });
    let log = Arc::new(Log::default());
    let place = MemorySeals::open();
    let seals = Seals::new(place.clone());
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let gate = started(&window, &log, &seals, &store, &directory);
    gate.set_pane_session(1, here("pane-1", MADE));
    Setup {
        gate,
        window,
        place,
        seals,
        store,
        log,
        directory,
    }
}

impl Setup {
    fn restart(&mut self) {
        for pane in 1..=3 {
            self.gate.forget_pane(pane);
        }
        self.gate = started(
            &self.window,
            &self.log,
            &self.seals,
            &self.store,
            &self.directory,
        );
    }

    async fn call(&self, tool: Tool) -> ServerMessage {
        let client = ClientInfo {
            role: Role::Test,
            name: "test".to_owned(),
        };
        self.gate.call(&client, 1, tool).await
    }

    /// Whether this command runs in this pane without a question.
    async fn unasked(&self, pane: u64, command: &str) -> bool {
        let before = self.window.questions.lock().unwrap().len();
        let answer = self
            .call(Tool::RunCommand {
                pane,
                command: command.to_owned(),
            })
            .await;
        matches!(answer, ServerMessage::Done { .. })
            && self.window.questions.lock().unwrap().len() == before
    }

    /// What the log says let the calls through, in order.
    fn let_through_by(&self) -> Vec<String> {
        self.log
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.tool == "run_command")
            .filter_map(|entry| entry.allowed_by.clone())
            .collect()
    }

    /// The live entries of a kind, with their ids.
    fn kept(&self, kind: &str) -> Vec<(String, Value)> {
        self.store
            .raw_list::<Value>(kind)
            .unwrap()
            .live()
            .map(|entry| (entry.id.clone(), entry.value.clone().unwrap()))
            .collect()
    }

    /// A set of the user's with these beginnings.
    fn own_set(&self, name: &str, beginnings: &[&str]) -> String {
        let id = self.gate.add_set(self.gate.clicked(), name).expect("a set");
        for beginning in beginnings {
            assert!(self.gate.add_set_rule(&id, &words(beginning)));
        }
        id
    }
}

fn here(session: &str, created: u64) -> PaneSession {
    PaneSession {
        profile: None,
        session: session.to_owned(),
        created,
    }
}

fn on_host(session: &str, created: u64) -> PaneSession {
    PaneSession {
        profile: Some(PROFILE.to_owned()),
        ..here(session, created)
    }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// Whether the set that comes with Mimir covers a command, by the way of the
/// gate: judged first.
fn review_covers(line: &str) -> bool {
    let judgment = command::judge(line, &[]);
    judgment.may_be_ruled() && review().rule_for(&judgment.words).is_some()
}

/// Takes an entry away as the page "AI" lists it right now.
fn discard_listed(gate: &Gate, kind: SealedKind, id: &str) -> bool {
    let listed = gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == kind && entry.id == id);
    shown.is_some_and(|entry| gate.discard(gate.clicked(), entry))
}

#[test]
fn the_set_that_comes_with_mimir_reads_below_the_directory_and_nothing_else() {
    for line in [
        "ls",
        "ls -la src",
        "ls -l --color=auto src/main.rs",
        "pwd",
        "cat Cargo.toml",
        "cat -n src/lib.rs src/main.rs",
        "cat ./README.md",
        "head -n 20 src/lib.rs",
        "head -20 src/lib.rs",
        "tail -f log/build.txt",
        "wc -l src/lib.rs",
        "grep -n TODO src/lib.rs",
        "grep -in TODO src/lib.rs",
        "grep -n \"fn main\" src/main.rs",
        "rg --no-config -n TODO src",
        "diff -u old.txt new.txt",
    ] {
        assert!(review_covers(line), "{line}");
    }
    for line in [
        // Out of the directory, or hidden.
        "cat /etc/passwd",
        "cat ../secret",
        "cat src/../../secret",
        "cat ~/notes",
        "cat .env",
        "ls src/.git",
        "head -n 5 .bash_history",
        // Written out by the shell into who knows what.
        "cat *",
        "grep TODO src/*.rs",
        "cat src/{a,b}",
        "cat $HOME/x",
        // Options that run a program, write, or read a list of files.
        "rg --pre ./x TODO",
        "rg --no-config --pre ./x TODO",
        "rg --no-config --pre=./x TODO",
        "rg --no-config --hostname-bin ./x TODO",
        "rg --no-config -z TODO",
        "rg --no-config --hidden TODO",
        "rg TODO src",
        "grep -f /dev/zero x",
        "grep -f patterns x",
        "grep -r TODO src",
        "wc --files0-from=list",
        "diff -l a b",
        "diff --to-file=x a",
        "ls --hyperlink=always",
        "tail --pid=1 x",
        "cat -",
        // An abbreviated option is not the option.
        "ls --col src",
        // Other programs, and git, which the repository can make run some.
        "sort -o out in",
        "find . -exec ls ;",
        "find . -name x",
        "less x",
        "/bin/ls",
        "./ls",
        "git status",
        "git diff",
        "git log -p",
        "git --no-pager log --oneline",
        // Never simple.
        "ls; ls",
        "ls | cat",
        "cat x > y",
        "env ls",
        "xargs ls",
        "cat ~/.ssh/config",
    ] {
        assert!(!review_covers(line), "{line}");
    }
}

#[test]
fn a_set_with_a_rule_that_cannot_be_is_no_set() {
    let rule = |id: &str, beginning: &str| SetRule {
        id: id.to_owned(),
        words: words(beginning),
        only: None,
    };
    let set = |rules: Vec<SetRule>| SetValue {
        name: "MR review".to_owned(),
        rules,
        ..SetValue::default()
    };
    assert!(set(vec![rule("diff", "git diff")]).is_sound());
    for bad in [
        rule("rm", "rm"),
        rule("sudo", "sudo ls"),
        rule("ssh", "ssh host"),
        rule("env", "env"),
        rule("bash", "bash -c"),
        rule("config", "git -c"),
        rule("sed", "sed"),
        rule("keys", "cat .ssh"),
        rule("Upper", "ls"),
        rule("a:b", "ls"),
        rule("", "ls"),
        rule("none", ""),
        SetRule {
            only: Some(Shape {
                options: vec!["n".to_owned()],
                paths: true,
            }),
            ..rule("shape", "ls")
        },
    ] {
        assert!(
            !set(vec![rule("ls", "ls"), bad.clone()]).is_sound(),
            "{bad:?}"
        );
    }
    // Two rules of one name could not be told apart in the log.
    assert!(!set(vec![rule("ls", "ls"), rule("ls", "pwd")]).is_sound());
    assert!(review().set.is_sound());
}

#[test]
fn a_file_with_a_set_reads_whole_or_not_at_all_and_never_confirmed() {
    let bytes = review().set.to_file();
    let read = SetValue::from_file(&bytes).expect("its own file");
    assert!(read.unconfirmed);
    assert_eq!(read.rules, review().set.rules);
    // Unconfirmed it allows nothing.
    let waiting = ApprovalSet {
        id: PROFILE.to_owned(),
        set: read,
    };
    assert_eq!(waiting.rule_for(&words("ls")), None);

    let mut file: Value = serde_json::from_slice(&bytes).unwrap();
    file["unconfirmed"] = json!(false);
    assert_eq!(
        SetValue::from_file(&serde_json::to_vec(&file).unwrap()),
        None,
        "a file cannot say that it is confirmed"
    );
    let planted = json!({
        "mimir_approval_set": 1,
        "name": "x",
        "rules": [{"id": "ls", "words": ["ls"]}, {"id": "rm", "words": ["rm"]}],
    });
    assert_eq!(
        SetValue::from_file(&serde_json::to_vec(&planted).unwrap()),
        None
    );
    assert_eq!(SetValue::from_file(&vec![b' '; MAX_FILE + 1]), None);
    assert_eq!(SetValue::from_file(b"ls\n"), None);
}

#[tokio::test]
async fn a_set_lets_exactly_its_rules_through_in_its_pane_and_the_log_names_both() {
    let setup = setup();
    assert!(!setup.unasked(1, "ls src").await, "off until switched on");
    assert!(setup.gate.set_pane_set_unticketed(1, REVIEW, true));
    assert!(setup.unasked(1, "ls src").await);
    assert!(!setup.unasked(2, "ls src").await, "in this pane alone");
    // What is in no rule, and what no rule may cover.
    for command in ["git status", "ls ..", "ls; ls", "rm x", "ls > x"] {
        assert!(!setup.unasked(1, command).await, "{command}");
    }

    let own = setup.own_set("MR review", &["git diff"]);
    assert!(setup.gate.set_pane_set_unticketed(1, &own, true));
    assert!(setup.unasked(1, "git diff main").await);
    assert!(!setup.unasked(1, "git status").await);
    // Both are on: the first one is on still.
    assert!(setup.unasked(1, "ls").await);

    let by = setup.let_through_by();
    let review_ls = format!("set:{REVIEW}:ls");
    let own_diff = format!("set:{own}:git_diff");
    for (says, times) in [(&review_ls, 4), (&own_diff, 2)] {
        // The entry before and the one after each call.
        assert_eq!(
            by.iter().filter(|one| *one == says).count(),
            times,
            "{by:?}"
        );
    }
    // Switched off it asks again.
    assert!(!setup.gate.set_pane_set_unticketed(1, REVIEW, false));
    assert!(!setup.unasked(1, "ls src").await);
    assert!(setup.unasked(1, "git diff").await);
}

#[tokio::test]
async fn a_set_raises_no_level_and_does_not_outlast_an_isolation() {
    use mimir_proto::control::Level;
    let setup = setup();
    assert!(setup.gate.set_pane_set_unticketed(1, REVIEW, true));
    setup.gate.set_pane_level_unticketed(1, Level::Write);
    assert!(!setup.unasked(1, "ls").await);
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Run));
    assert!(setup.unasked(1, "ls").await);

    setup.gate.set_isolated_unticketed(1, true);
    assert!(!setup.unasked(1, "ls").await);
    assert!(setup.gate.pane_sets().is_empty());
    assert!(
        !setup.gate.set_pane_set_unticketed(1, REVIEW, true),
        "not while isolated"
    );
    setup.gate.set_isolated_unticketed(1, false);
    assert!(
        !setup.unasked(1, "ls").await,
        "it does not come back by itself"
    );
}

#[tokio::test]
async fn a_set_that_goes_off_or_goes_away_allows_nothing_from_the_moment_of_the_click() {
    let setup = setup();
    let own = setup.own_set("MR review", &["git diff", "git status"]);
    assert!(setup.gate.set_pane_set_unticketed(1, &own, true));
    for change in [
        UserChange::SetRuleRemoved {
            set: own.clone(),
            rule: "git_diff".to_owned(),
        },
        UserChange::PaneSet {
            pane: 1,
            set: own.clone(),
            on: false,
        },
    ] {
        // Begun and not written yet: the log or the disk may keep it waiting.
        let begun = setup.gate.begin_unticketed(change);
        assert!(!setup.unasked(1, "git diff").await);
        setup.gate.finish(begun);
        assert!(!setup.unasked(1, "git diff").await);
    }
    assert!(setup.gate.set_pane_set_unticketed(1, &own, true));
    assert!(setup.unasked(1, "git status").await);
    let begun = setup
        .gate
        .begin_unticketed(UserChange::SetRemoved(own.clone()));
    assert!(!setup.unasked(1, "git status").await);
    assert!(setup.gate.finish(begun));
    assert!(!setup.unasked(1, "git status").await);
    // A copy of the file put back has no seal.
    assert!(setup.kept(SET_KIND).is_empty());
}

/// Since 24 December 2026 (finding D7) a set can be removed while the
/// vault is locked, like everything that takes a right away: that call is
/// in `tests/taken_at_click.rs` now. What gives stays refused.
#[tokio::test]
async fn with_the_vault_locked_no_set_allows_anything_and_none_can_be_given() {
    let setup = setup();
    let own = setup.own_set("MR review", &["git diff"]);
    assert!(setup.gate.set_pane_set_unticketed(1, REVIEW, true));
    assert!(setup.gate.set_pane_set_unticketed(1, &own, true));
    setup.place.lock();
    assert!(
        !setup.unasked(1, "ls").await,
        "nor the one that comes with Mimir"
    );
    assert!(!setup.unasked(1, "git diff").await);
    assert!(setup.gate.pane_sets().is_empty());
    assert_eq!(setup.gate.add_set(setup.gate.clicked(), "Another"), None);
    assert!(!setup.gate.add_set_rule(&own, &words("git status")));
    assert!(!setup.gate.set_pane_set_unticketed(2, REVIEW, true));
    // Open again everything is as it was.
    setup.place.unlock();
    assert!(setup.unasked(1, "ls").await);
    assert!(setup.unasked(1, "git diff").await);
}

#[tokio::test]
async fn a_set_or_a_choice_changed_outside_the_window_allows_nothing_until_it_is_confirmed() {
    let setup = setup();
    let own = setup.own_set("MR review", &["git diff"]);
    assert!(setup.gate.set_pane_set_unticketed(1, &own, true));

    // A rule planted into the set.
    let mut planted = setup.kept(SET_KIND)[0].1.clone();
    planted["rules"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "make", "words": ["make"]}));
    setup.store.put(SET_KIND, &own, &planted).unwrap();
    assert!(!setup.unasked(1, "make").await);
    assert!(!setup.unasked(1, "git diff").await, "nor what was in it");
    // A change of the window over it does not seal it on the way.
    assert!(!setup.gate.add_set_rule(&own, &words("git status")));
    let listed = setup.gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == SealedKind::ApprovalSet)
        .expect("listed");
    assert!(shown.what.contains("make"), "{}", shown.what);
    assert!(setup.gate.confirm(setup.gate.clicked(), shown));
    assert!(setup.unasked(1, "make").await);

    // A choice planted for another pane.
    setup.gate.set_pane_session(2, here("pane-2", MADE));
    let id = Store::new_id().unwrap();
    let choice = json!({
        "profile": null, "session": "pane-2", "created": MADE, "sets": [REVIEW],
    });
    setup.store.put(PANE_SETS_KIND, &id, &choice).unwrap();
    assert!(!setup.unasked(2, "ls").await);
    assert!(setup
        .gate
        .unconfirmed()
        .iter()
        .any(|entry| entry.kind == SealedKind::PaneSets && entry.id == id));
}

/// The profile of a host, sealed as the window's save does, with this set
/// for its panes.
/// As the core saves such a profile: with its sets in order. One that says
/// them otherwise was not written by Mimir, and no client reaches its panes.
fn agent_host(sets: &[&str]) -> SshProfile {
    let mut approval_sets: Vec<String> = sets.iter().map(|set| (*set).to_owned()).collect();
    approval_sets.sort();
    SshProfile {
        id: PROFILE.to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        approval_sets,
        ..SshProfile::default()
    }
}

#[tokio::test]
async fn the_sets_of_a_profile_are_on_in_its_panes_until_the_user_chooses_otherwise() {
    let mut setup = setup();
    let profile = agent_host(&[REVIEW]);
    setup.store.put(PROFILE_KIND, PROFILE, &profile).unwrap();
    let show = |setup: &Setup| {
        setup.gate.set_pane_profile(2, PROFILE.to_owned());
        setup.gate.set_pane_session(2, on_host("work", MADE));
    };
    show(&setup);
    assert!(!setup.unasked(2, "ls").await, "without its seal nothing");
    let content = serde_json::to_value(&profile).unwrap();
    assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &content));
    assert!(setup.unasked(2, "ls").await);
    assert!(setup.gate.pane_sets()[&2].by_profile);

    // Off in this pane, and so it stays over a restart.
    assert!(!setup.gate.set_pane_set_unticketed(2, REVIEW, false));
    assert!(!setup.unasked(2, "ls").await);
    setup.restart();
    show(&setup);
    assert!(!setup.unasked(2, "ls").await);
    // Whoever removes the entry does not switch the sets back on: its seal
    // says that the user chose something.
    let (id, _) = setup.kept(PANE_SETS_KIND).remove(0);
    setup.store.delete(PANE_SETS_KIND, &id).unwrap();
    assert!(!setup.unasked(2, "ls").await);
    // The pane is gone: what the user switched off stays with the session
    // (decision 18 of 25 December 2026, turned round: it ended with the pane
    // before, and a client could let the pane go and open the session again).
    setup.gate.end_switch(2, Some(PROFILE), "work");
    assert!(!setup.unasked(2, "ls").await);
    // The user's own click brings it back.
    assert!(setup.gate.set_pane_set_unticketed(2, REVIEW, true));
    assert!(setup.unasked(2, "ls").await);
}

/// Finding H1 of the review of 25 December 2026: the entry of a choice says
/// another session, host or time now. The user had switched the set of the
/// profile off; nothing brings it back, neither in the pane of the seal nor
/// in the one the entry names, over a restart and whatever happens to the
/// other session.
///
/// Fails if `Choices::read` puts the id of an entry into `live` without
/// asking `read.counts()`.
#[tokio::test]
async fn a_choice_changed_to_another_session_switches_nothing_on_in_either() {
    for (field, other) in [
        ("session", json!("other")),
        ("profile", Value::Null),
        ("created", json!(MADE + 1)),
    ] {
        let mut setup = setup();
        let profile = agent_host(&[REVIEW]);
        setup.store.put(PROFILE_KIND, PROFILE, &profile).unwrap();
        let content = serde_json::to_value(&profile).unwrap();
        assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &content));
        setup.gate.set_pane_profile(2, PROFILE.to_owned());
        setup.gate.set_pane_session(2, on_host("work", MADE));
        assert!(setup.unasked(2, "ls").await, "by its profile");
        assert!(!setup.gate.set_pane_set_unticketed(2, REVIEW, false));

        setup.restart();
        let (id, mut choice) = setup.kept(PANE_SETS_KIND).remove(0);
        choice[field] = other;
        setup.store.put(PANE_SETS_KIND, &id, &choice).unwrap();
        setup.gate.set_pane_profile(2, PROFILE.to_owned());
        setup
            .gate
            .set_pane_place(2, Some(PROFILE.to_owned()), "work".to_owned());
        assert!(
            !setup.unasked(2, "ls").await,
            "{field}: the pane of the seal"
        );
        setup.gate.set_pane_profile(3, PROFILE.to_owned());
        setup
            .gate
            .set_pane_place(3, Some(PROFILE.to_owned()), "other".to_owned());
        if field == "session" {
            assert!(!setup.unasked(3, "ls").await, "the pane it names now");
        }
        // The other session is found, and ends: the seal is not its own.
        setup.gate.set_pane_session(3, on_host("other", MADE + 5));
        setup.gate.end_switch(3, Some(PROFILE), "other");
        assert!(
            !setup.unasked(2, "ls").await,
            "{field}: after the other one"
        );
    }
}

/// The write side of the same finding: isolating the pane the changed entry
/// names, or taking that entry away on the page "AI", leaves the choice for
/// the pane of the seal.
///
/// Fails if `Gate::lower_pane_sets` writes over an entry whose seal was made
/// for another session, or if `Gate::discard_pane_sets` seals an empty
/// choice for the session the entry names.
#[tokio::test]
async fn what_happens_to_the_named_session_never_ends_the_choice_of_the_sealed_one() {
    for isolate in [true, false] {
        let mut setup = setup();
        let own = setup.own_set("deploy", &["git diff"]);
        let profile = agent_host(&[REVIEW, &own]);
        setup.store.put(PROFILE_KIND, PROFILE, &profile).unwrap();
        let content = serde_json::to_value(&profile).unwrap();
        assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &content));
        setup.gate.set_pane_profile(2, PROFILE.to_owned());
        setup.gate.set_pane_session(2, on_host("work", MADE));
        // One of the two off: the choice is not empty, so the page lists it.
        assert!(!setup.gate.set_pane_set_unticketed(2, REVIEW, false));
        assert!(!setup.unasked(2, "ls").await);

        setup.restart();
        let (id, mut choice) = setup.kept(PANE_SETS_KIND).remove(0);
        choice["session"] = json!("other");
        setup.store.put(PANE_SETS_KIND, &id, &choice).unwrap();
        setup.gate.set_pane_profile(2, PROFILE.to_owned());
        setup
            .gate
            .set_pane_place(2, Some(PROFILE.to_owned()), "work".to_owned());
        setup.gate.set_pane_profile(3, PROFILE.to_owned());
        setup.gate.set_pane_session(3, on_host("other", MADE));
        if isolate {
            setup.gate.set_isolated_unticketed(3, true);
        } else {
            assert!(discard_listed(&setup.gate, SealedKind::PaneSets, &id));
            // The sealed choice is back as it was.
            setup.gate.set_pane_session(2, on_host("work", MADE));
            assert!(setup.unasked(2, "git diff").await);
        }
        assert!(!setup.unasked(2, "ls").await, "isolate: {isolate}");
    }
}

/// Finding H1.1 of the review of the fixes of 25 December 2026: the entry of
/// an empty choice says another time now, and then the host says when the
/// session was really made. The changed entry is one for an earlier session of
/// the name and goes; the seal is not its own and stays.
///
/// Fails if `seal::same_session` leaves the time of a choice of sets out.
#[tokio::test]
async fn a_changed_time_does_not_end_the_choice_once_the_session_is_known() {
    let mut setup = setup();
    let profile = agent_host(&[REVIEW]);
    setup.store.put(PROFILE_KIND, PROFILE, &profile).unwrap();
    let content = serde_json::to_value(&profile).unwrap();
    assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &content));
    let show = |setup: &Setup| {
        setup.gate.set_pane_profile(2, PROFILE.to_owned());
        setup.gate.set_pane_session(2, on_host("work", MADE));
    };
    show(&setup);
    assert!(!setup.gate.set_pane_set_unticketed(2, REVIEW, false));
    setup.restart();
    let (id, mut choice) = setup.kept(PANE_SETS_KIND).remove(0);
    choice["created"] = json!(MADE + 1);
    setup.store.put(PANE_SETS_KIND, &id, &choice).unwrap();
    show(&setup);
    assert!(!setup.unasked(2, "ls").await);
    // Nor after one more start, with the entry gone.
    setup.restart();
    show(&setup);
    assert!(!setup.unasked(2, "ls").await);
    // The user can always choose anew.
    assert!(setup.gate.set_pane_set_unticketed(2, REVIEW, true));
    assert!(setup.unasked(2, "ls").await);
}

/// Finding H1.2: the user confirms a changed choice, and its file goes away
/// while the log is written. The choice its seal was made for is kept.
///
/// Fails if `Gate::keep_choice_of_other_session` reads the file again instead
/// of comparing with what gets the seal.
#[tokio::test]
async fn a_file_that_goes_while_the_log_is_written_does_not_end_the_sealed_choice() {
    let mut setup = setup();
    let own = setup.own_set("deploy", &["git diff"]);
    let profile = agent_host(&[REVIEW, &own]);
    setup.store.put(PROFILE_KIND, PROFILE, &profile).unwrap();
    let content = serde_json::to_value(&profile).unwrap();
    assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &content));
    setup.gate.set_pane_profile(2, PROFILE.to_owned());
    setup.gate.set_pane_session(2, on_host("work", MADE));
    assert!(!setup.gate.set_pane_set_unticketed(2, REVIEW, false));
    setup.restart();
    let (id, mut choice) = setup.kept(PANE_SETS_KIND).remove(0);
    choice["session"] = json!("other");
    setup.store.put(PANE_SETS_KIND, &id, &choice).unwrap();
    let listed = setup.gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == SealedKind::PaneSets)
        .expect("listed");
    let (store, gone) = (setup.store.clone(), id.clone());
    *setup.log.meanwhile.lock().unwrap() = Some(Box::new(move || {
        store.delete(PANE_SETS_KIND, &gone).unwrap();
    }));
    let _ = setup.gate.confirm(setup.gate.clicked(), shown);
    assert!(setup.log.meanwhile.lock().unwrap().is_none(), "it went");
    setup.gate.set_pane_profile(2, PROFILE.to_owned());
    setup.gate.set_pane_session(2, on_host("work", MADE));
    assert!(
        !setup.unasked(2, "ls").await,
        "the user switched it off here"
    );
    assert!(setup.unasked(2, "git diff").await, "and left this on");
}

/// Finding M3.1 of the same review: a changed choice is taken away. The page
/// says that the sealed one comes back, and in the session the entry names
/// nothing is on, not the sets of its profile either.
///
/// Fails if `Gate::discard_pane_sets` leaves the named session without a
/// choice, writes over an entry the page did not show, or if
/// `Unconfirmed::is_of_other_session` does not tell it.
#[tokio::test]
async fn taking_a_changed_choice_away_switches_nothing_on_in_the_named_session() {
    let mut setup = setup();
    let own = setup.own_set("deploy", &["git diff"]);
    let profile = agent_host(&[REVIEW, &own]);
    setup.store.put(PROFILE_KIND, PROFILE, &profile).unwrap();
    let content = serde_json::to_value(&profile).unwrap();
    assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &content));
    setup.gate.set_pane_profile(2, PROFILE.to_owned());
    setup.gate.set_pane_session(2, on_host("work", MADE));
    assert!(!setup.gate.set_pane_set_unticketed(2, REVIEW, false));
    setup.restart();
    let (id, mut choice) = setup.kept(PANE_SETS_KIND).remove(0);
    choice["session"] = json!("other");
    setup.store.put(PANE_SETS_KIND, &id, &choice).unwrap();
    setup.gate.set_pane_profile(3, PROFILE.to_owned());
    setup.gate.set_pane_session(3, on_host("other", MADE));
    let shown = |setup: &Setup| {
        let listed = setup.gate.unconfirmed();
        let mut found = listed.into_iter();
        found
            .find(|entry| entry.kind == SealedKind::PaneSets)
            .expect("listed")
    };
    let first = shown(&setup);
    assert!(first.is_of_other_session());
    // The file changes once more after the page showed it.
    choice["sets"] = json!([REVIEW]);
    setup.store.put(PANE_SETS_KIND, &id, &choice).unwrap();
    assert!(!setup.gate.discard(setup.gate.clicked(), &first));
    let now = shown(&setup);
    assert!(setup.gate.discard(setup.gate.clicked_away(&now), &now));
    assert!(!setup.unasked(3, "ls").await && !setup.unasked(3, "git diff").await);
    setup.gate.set_pane_profile(2, PROFILE.to_owned());
    setup.gate.set_pane_session(2, on_host("work", MADE));
    assert!(setup.unasked(2, "git diff").await && !setup.unasked(2, "ls").await);
}

/// Finding H1.3: a set is switched on and the disk does not take the new
/// choice. The one that stood stands on.
///
/// Fails if `Gate::write_pane_sets` ends the choices before although nothing
/// came in their place. Fails as root, whom no permission of a file stops.
#[tokio::test]
async fn a_choice_that_cannot_be_written_leaves_the_one_before() {
    use std::os::unix::fs::PermissionsExt;
    let setup = setup();
    let own = setup.own_set("deploy", &["git diff"]);
    assert!(setup.gate.set_pane_set_unticketed(1, &own, true));
    let kind = setup.directory.path().join(PANE_SETS_KIND);
    let before = std::fs::metadata(&kind).unwrap().permissions();
    std::fs::set_permissions(&kind, std::fs::Permissions::from_mode(0o500)).unwrap();
    let on = setup.gate.set_pane_set_unticketed(1, REVIEW, true);
    std::fs::set_permissions(&kind, before).unwrap();
    assert!(!on);
    assert!(setup.unasked(1, "git diff").await && !setup.unasked(1, "ls").await);
}

/// The rest of finding H1.3: a pane is isolated and the disk does not take
/// the empty choice. This run holds it, and the next start does not bring the
/// older choice back; the user can choose anew.
///
/// Fails if `Gate::write_pane_sets` makes no seal for a taking it could not
/// store, or if `Choices::of` takes the older entry although a seal for the
/// same session has none. Fails as root, whom no permission of a file stops.
#[tokio::test]
async fn a_taking_that_cannot_be_written_holds_after_the_next_start() {
    use std::os::unix::fs::PermissionsExt;
    let mut setup = setup();
    assert!(setup.gate.set_pane_set_unticketed(1, REVIEW, true));
    assert!(setup.unasked(1, "ls").await);
    let kind = setup.directory.path().join(PANE_SETS_KIND);
    let before = std::fs::metadata(&kind).unwrap().permissions();
    std::fs::set_permissions(&kind, std::fs::Permissions::from_mode(0o500)).unwrap();
    setup.gate.set_isolated_unticketed(1, true);
    std::fs::set_permissions(&kind, before).unwrap();
    assert_eq!(
        setup.kept(PANE_SETS_KIND).len(),
        1,
        "the older one is there"
    );
    setup.restart();
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    assert!(!setup.unasked(1, "ls").await);
    assert!(setup.gate.set_pane_set_unticketed(1, REVIEW, true));
    assert!(setup.unasked(1, "ls").await);
}

/// The seal of a profile without the fields that came later is the one it
/// had before there were such fields, and a field put in beside it breaks it.
#[test]
fn a_profile_sealed_before_there_were_sets_keeps_its_seal_and_no_set_can_be_put_in() {
    let plain = serde_json::to_value(agent_host(&[])).unwrap();
    let sealed = mimir_core::seal::sealed_content(PROFILE_KIND, &plain);
    for later in ["approval_sets", "hooks_mode", "bar_set"] {
        assert_eq!(sealed.get(later), None, "{later}");
        assert_eq!(plain.get(later), None, "{later}");
    }
    let setup = setup();
    assert!(setup.seals.seal_written(PROFILE_KIND, PROFILE, &plain));
    let mimir_core::seal::Reading::Open(opened) = setup.seals.reading() else {
        panic!("open");
    };
    assert!(opened.holds(PROFILE_KIND, PROFILE, &plain));
    let with = serde_json::to_value(agent_host(&[REVIEW])).unwrap();
    assert!(!opened.holds(PROFILE_KIND, PROFILE, &with));
    let mut mode = plain.clone();
    mode["hooks_mode"] = json!("only_bar");
    assert!(!opened.holds(PROFILE_KIND, PROFILE, &mode));
}

#[tokio::test]
async fn an_answer_puts_the_beginning_into_a_set_that_is_on_in_the_pane() {
    let setup = setup();
    let own = setup.own_set("MR review", &[]);
    assert!(setup.gate.set_pane_set_unticketed(1, REVIEW, true));
    assert!(!setup.unasked(1, "git diff main").await);
    let offered = |setup: &Setup| {
        let questions = setup.window.questions.lock().unwrap();
        questions.last().unwrap().check.clone().unwrap().sets
    };
    assert!(offered(&setup).is_empty(), "not the one of Mimir");

    assert!(setup.gate.set_pane_set_unticketed(1, &own, true));
    *setup.window.answer.lock().unwrap() = Verdict::CommandIntoSet { words: 2, set: 0 };
    assert!(!setup.unasked(1, "git diff main").await);
    let sets = offered(&setup);
    assert_eq!((sets.len(), sets[0].name.as_str()), (1, "MR review"));
    assert!(setup.unasked(1, "git diff other").await);
    // A set the question did not name is no answer to it.
    *setup.window.answer.lock().unwrap() = Verdict::CommandIntoSet { words: 1, set: 7 };
    let answer = setup
        .call(Tool::RunCommand {
            pane: 1,
            command: "make all".to_owned(),
        })
        .await;
    assert!(matches!(answer, ServerMessage::Refused { .. }));
}

/// Finding M1.4 of the review of the fixes of 25 December 2026: the moment
/// of an answer is when it was given. What the user takes away while the gate
/// still looks at the panes is the later word, and the rule is not written.
///
/// Fails if `Gate::keep` takes the moment of its own turn
/// (`self.add_set_rule`) instead of the one of the answer.
#[tokio::test]
async fn an_answer_puts_nothing_in_a_set_once_something_was_taken_away_since() {
    let setup = setup();
    let own = setup.own_set("MR review", &[]);
    assert!(setup.gate.set_pane_set_unticketed(1, REVIEW, true));
    assert!(setup.gate.set_pane_set_unticketed(1, &own, true));
    *setup.window.answer.lock().unwrap() = Verdict::CommandIntoSet { words: 2, set: 0 };
    let gate = Arc::downgrade(&setup.gate);
    *setup.window.after_answer.lock().unwrap() = Some(Box::new(move || {
        let gate = gate.upgrade().unwrap();
        assert!(!gate.set_pane_set_unticketed(1, REVIEW, false));
    }));
    let _ = setup.unasked(1, "git diff main").await;
    assert!(
        setup.window.after_answer.lock().unwrap().is_none(),
        "it went"
    );
    let kept = setup.kept(SET_KIND);
    let rules = kept.iter().find(|(id, _)| *id == own).unwrap().1["rules"].clone();
    assert_eq!(rules.as_array().map(Vec::len), Some(0), "{rules}");
    // The next answer does.
    let _ = setup.unasked(1, "git diff main").await;
    assert!(setup.unasked(1, "git diff other").await);
}

/// Finding H4.3 of the same review, for the sets of a pane: a yes that was
/// logged and then not written is logged as off.
///
/// Fails if `Gate::confirm` does not call `Gate::note_sets_not_confirmed`.
#[tokio::test]
async fn sets_that_were_logged_and_not_switched_on_are_logged_as_off() {
    let setup = setup();
    let planted = json!({
        "profile": null, "session": "pane-1", "created": MADE, "sets": [REVIEW],
    });
    let id = "0f".repeat(16);
    setup.store.put(PANE_SETS_KIND, &id, &planted).unwrap();
    let listed = setup.gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == SealedKind::PaneSets)
        .expect("listed");
    let clicked = setup.gate.clicked();
    // Something is taken away before the yes has its turn.
    assert!(!setup.gate.set_pane_set_unticketed(2, REVIEW, false));
    let before = setup.log.entries.lock().unwrap().len();
    assert!(!setup.gate.confirm(clicked, shown));
    let entries = setup.log.entries.lock().unwrap();
    let said: Vec<&str> = entries[before..].iter().map(|entry| entry.tool).collect();
    assert_eq!(said[said.len() - 2..], [SET_ON, SET_OFF], "{said:?}");
}

#[tokio::test]
async fn a_set_from_a_file_is_off_until_the_user_confirmed_what_was_shown() {
    let setup = setup();
    let id = setup
        .gate
        .import_set(setup.gate.clicked(), &review().set.to_file())
        .unwrap();
    assert!(!setup.gate.set_pane_set_unticketed(1, &id, true));
    let shown = setup
        .gate
        .sets()
        .into_iter()
        .find(|listed| listed.set.id == id)
        .unwrap();
    assert!(!shown.counts);
    let mut other = shown.set.set.clone();
    other.rules.pop();
    assert!(
        !setup.gate.confirm_set(setup.gate.clicked(), &id, &other),
        "not what was shown"
    );
    assert!(setup
        .gate
        .confirm_set(setup.gate.clicked(), &id, &shown.set.set));
    assert!(setup.gate.set_pane_set_unticketed(1, &id, true));
    assert!(setup.unasked(1, "ls").await);
}

#[tokio::test]
async fn no_set_is_switched_on_or_made_without_its_entry_in_the_log() {
    let setup = setup();
    *setup.log.broken.lock().unwrap() = true;
    assert!(!setup.gate.set_pane_set_unticketed(1, REVIEW, true));
    assert_eq!(setup.gate.add_set(setup.gate.clicked(), "MR review"), None);
    *setup.log.broken.lock().unwrap() = false;
    assert!(setup.gate.pane_sets().is_empty());
    assert!(setup.kept(SET_KIND).is_empty());

    assert!(setup.gate.set_pane_set_unticketed(1, REVIEW, true));
    let entries = setup.log.entries.lock().unwrap();
    let last = entries.last().unwrap();
    assert_eq!(
        (last.role, last.tool, last.pane, last.allowed_by.as_deref()),
        (
            "user",
            "approval_set_on",
            Some(1),
            Some("set:review_read_only")
        )
    );
}

/// A client is told the names of the sets and how many rules each has.
/// Then, by behaviour (finding TQ-3: the names of the tools alone prove
/// nothing): with a set of the user's switched on in a pane, every tool
/// there is, in a call that names that pane and with a user who says yes
/// (once), is carried out, and afterwards the sets, their rules and where
/// they are switched on are as they were, and nothing was written to the
/// store or sealed.
///
/// Fails if a call changes a set or switches one: for example with
/// `Verdict::Once` handled like `Verdict::CommandIntoSet` in `Gate::keep`
/// (`src/access.rs`), or with a new tool that calls `add_set_rule`,
/// `set_pane_set` or `add_set` (it has to be given a call in
/// `support/tool_sweep.rs`, which panics for a tool without one).
#[tokio::test]
async fn a_client_reads_the_names_of_the_sets_and_no_tool_changes_one() {
    let setup = setup();
    let own = setup.own_set("MR review", &["git diff"]);
    assert!(setup.gate.set_pane_set_unticketed(1, &own, true));
    let answer = setup.call(Tool::ListPaneRights {}).await;
    let ServerMessage::PaneRights {
        panes,
        approval_sets,
        ..
    } = &answer
    else {
        panic!("{answer:?}");
    };
    let mine = panes.iter().find(|rights| rights.pane == 1).unwrap();
    assert_eq!(mine.approval_sets, ["MR review"]);
    assert!(approval_sets
        .iter()
        .any(|set| set.name == "MR review" && set.rules == 1));
    let wire = serde_json::to_string(&answer).unwrap();
    assert!(!wire.contains("git"), "no rule: {wire}");
    for name in Tool::NAMES {
        assert!(
            !name.contains("approval") && !name.contains("_set_"),
            "{name}"
        );
    }

    let names = tool_sweep::Names::usual();
    let with_a_set = |swept: &swept_gate::Swept| {
        swept
            .gate
            .set_pane_session(names.pane, here("pane-1", MADE));
        let own = swept
            .gate
            .add_set(swept.gate.clicked(), "MR review")
            .expect("a set");
        assert!(swept.gate.add_set_rule(&own, &words("git diff")));
        assert!(swept.gate.set_pane_set_unticketed(names.pane, &own, true));
        own
    };
    for tool in tool_sweep::realistic(&names) {
        let swept = swept_gate::swept();
        with_a_set(&swept);
        let before = swept.protected();

        swept.let_through(&tool).await;

        assert_eq!(
            swept_gate::changed(&before, &swept.protected()),
            Vec::<String>::new(),
            "{tool:?}"
        );
    }
    // What the sweep compares does see a rule more in a set.
    let swept = swept_gate::swept();
    let own = with_a_set(&swept);
    let before = swept.protected();
    assert!(swept.gate.add_set_rule(&own, &words("git log")));
    assert!(swept_gate::changed(&before, &swept.protected())
        .iter()
        .any(|part| part == "the sets of approvals"));
}
