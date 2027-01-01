//! The tools that open an address in the user's browser: `open_reference`
//! and `open_link`, as the gate decides about them. The window behind the
//! gate is a small one that remembers what it was asked; the allowed hosts
//! are kept in a real store in a temporary directory.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, Allows, Carried, ClientInfo, Confirmation, Executor, Gate, Offer, Refusal,
    Reply, Role, Service, Verdict, MAX_OPENED_ALL_CLIENTS_PER_MINUTE, MAX_OPENED_PER_MINUTE,
    RULE_KIND,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditOutcome, AuditSink, LoggedAddress};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::control::{
    Level, Levels, NamedKey, PaneInfo, ReferenceKind, RefusalCode, ServerMessage, Tool,
};
use serde_json::Value;

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/tool_sweep.rs"]
mod tool_sweep;

const ID: u64 = 7;
const GITLAB: &str = "https://gitlab.example.org/group/project.git";
const GITHUB: &str = "git@github.com:owner/repo.git";

struct Log(Mutex<Vec<AuditEntry>>);

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// A window with the panes 1, 2 and 3. It remembers what it was asked.
struct Window {
    panes: Mutex<Vec<u64>>,
    remotes: Mutex<HashMap<u64, String>>,
    /// The panes each question for remotes named.
    remotes_asked: Mutex<Vec<Vec<u64>>>,
    /// How long it takes to say the remotes.
    slow: Mutex<Option<Duration>>,
    /// What the user answers the question with three answers.
    answer: Mutex<Verdict>,
    questions: Mutex<Vec<Confirmation>>,
    /// What each question offered.
    offers: Mutex<Vec<Offer>>,
    carried: Mutex<Vec<Tool>>,
    /// Something the user does while a question stands.
    during_question: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Window {
    fn new() -> Self {
        Self {
            panes: Mutex::new(vec![1, 2, 3]),
            remotes: Mutex::new(HashMap::new()),
            remotes_asked: Mutex::new(Vec::new()),
            slow: Mutex::new(None),
            answer: Mutex::new(Verdict::Once),
            questions: Mutex::new(Vec::new()),
            offers: Mutex::new(Vec::new()),
            carried: Mutex::new(Vec::new()),
            during_question: Mutex::new(None),
        }
    }
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let panes: Vec<PaneInfo> = self
            .panes
            .lock()
            .unwrap()
            .iter()
            .map(|pane| PaneInfo {
                pane: *pane,
                title: String::new(),
                host: String::new(),
                active: false,
                minimized: false,
                zoomed: false,
                name: None,
                agent: None,
                tmux: false,
                folder: None,
                simple_commands_unasked: false,
            })
            .collect();
        Box::pin(async move { Ok(panes) })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        self.carried.lock().unwrap().push(tool);
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, question: Confirmation) -> Reply<'_, bool> {
        self.questions.lock().unwrap().push(question);
        Box::pin(async { false })
    }

    fn confirm_offer(&self, question: Confirmation, offer: Offer) -> Reply<'_, Verdict> {
        self.questions.lock().unwrap().push(question);
        self.offers.lock().unwrap().push(offer);
        let during = self.during_question.lock().unwrap().clone();
        if let Some(during) = during {
            during();
        }
        let answer = *self.answer.lock().unwrap();
        Box::pin(async move { answer })
    }

    fn remotes(&self, panes: Vec<u64>) -> Reply<'_, Vec<(u64, String)>> {
        self.remotes_asked.lock().unwrap().push(panes.clone());
        let slow = *self.slow.lock().unwrap();
        let told: Vec<(u64, String)> = {
            let remotes = self.remotes.lock().unwrap();
            panes
                .iter()
                .filter_map(|pane| Some((*pane, remotes.get(pane)?.clone())))
                .collect()
        };
        Box::pin(async move {
            if let Some(slow) = slow {
                tokio::time::sleep(slow).await;
            }
            told
        })
    }
}

struct Setup {
    gate: Arc<Gate>,
    window: Arc<Window>,
    log: Arc<Log>,
    clock: Arc<AtomicU64>,
    directory: tempfile::TempDir,
}

fn levels(navigate: bool) -> AccessSettings {
    AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate,
            write: false,
            run: false,
        },
    }
}

/// A gate whose window has the remote of pane 1 on GitLab and of pane 2 on
/// GitHub, and whose allowed hosts are kept in a temporary directory.
fn setup() -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let window = Arc::new(Window::new());
    window.remotes.lock().unwrap().insert(1, GITLAB.to_owned());
    window.remotes.lock().unwrap().insert(2, GITHUB.to_owned());
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    let clock = Arc::new(AtomicU64::new(1_000_000));
    let gate = Arc::new(gate_on(&window, &log, &clock, directory.path()));
    Setup {
        gate,
        window,
        log,
        clock,
        directory,
    }
}

fn gate_on(window: &Arc<Window>, log: &Arc<Log>, clock: &Arc<AtomicU64>, data: &Path) -> Gate {
    let tick = clock.clone();
    let gate = Gate::with_clock(window.clone(), log.clone(), move || {
        tick.load(Ordering::SeqCst)
    });
    gate.set_settings_unticketed(levels(true));
    gate.set_remotes_patience(Duration::from_millis(300));
    gate.use_store(Arc::new(Store::open(data).unwrap()), data.to_owned());
    gate
}

fn client(name: &str) -> ClientInfo {
    ClientInfo {
        role: Role::Test,
        name: name.to_owned(),
    }
}

async fn call_as(setup: &Setup, name: &str, tool: Tool) -> ServerMessage {
    setup.gate.call(&client(name), ID, tool).await
}

async fn call(setup: &Setup, tool: Tool) -> ServerMessage {
    call_as(setup, "claude-code", tool).await
}

fn link(url: &str) -> Tool {
    Tool::OpenLink {
        url: url.to_owned(),
    }
}

fn reference(pane: u64, kind: ReferenceKind, number: u64) -> Tool {
    Tool::OpenReference { pane, kind, number }
}

fn code_of(answer: &ServerMessage) -> RefusalCode {
    match answer {
        ServerMessage::Refused { code, .. } => *code,
        other => panic!("not refused: {other:?}"),
    }
}

fn message_of(answer: &ServerMessage) -> String {
    match answer {
        ServerMessage::Refused { message, .. } => message.clone(),
        other => panic!("not refused: {other:?}"),
    }
}

fn is_done(answer: &ServerMessage) -> bool {
    matches!(answer, ServerMessage::Done { id: ID, .. })
}

fn carried(setup: &Setup) -> Vec<Tool> {
    setup.window.carried.lock().unwrap().clone()
}

fn entries(setup: &Setup) -> Vec<AuditEntry> {
    setup.log.0.lock().unwrap().clone()
}

fn questions(setup: &Setup) -> usize {
    setup.window.questions.lock().unwrap().len()
}

fn opens(url: &str) -> Vec<Tool> {
    vec![link(url)]
}

// The level.

#[tokio::test]
async fn both_tools_need_level_two_and_nothing_is_asked_or_opened_below_it() {
    let setup = setup();
    setup.gate.set_settings_unticketed(levels(false));

    for tool in [
        reference(1, ReferenceKind::MergeRequest, 482),
        link("https://gitlab.example.org/a"),
    ] {
        let answer = call(&setup, tool.clone()).await;
        assert_eq!(code_of(&answer), RefusalCode::Level, "{tool:?}");
        assert!(message_of(&answer).contains("Level 2"), "{answer:?}");
    }

    assert!(carried(&setup).is_empty());
    assert_eq!(questions(&setup), 0);
    assert!(setup.window.remotes_asked.lock().unwrap().is_empty());
    for entry in entries(&setup) {
        assert_eq!(entry.outcome, AuditOutcome::Refused(RefusalCode::Level));
        assert_eq!(entry.level, Some(2));
    }
}

#[tokio::test]
async fn access_that_is_off_refuses_both() {
    let setup = setup();
    setup.gate.set_settings_unticketed(AccessSettings {
        enabled: false,
        ..levels(true)
    });

    let answer = call(&setup, link("https://gitlab.example.org/a")).await;

    assert_eq!(code_of(&answer), RefusalCode::Disabled);
    assert!(carried(&setup).is_empty());
}

// A reference.

/// Until 24 December 2026 a reference asked nobody (finding M1 of the audit
/// of the control interface): its host is the remote's, and the remote is a
/// file the program in the pane can write. Now it is unasked only for a
/// host the user allowed, as a link is.
#[tokio::test]
async fn a_merge_request_is_opened_from_the_remote_of_the_pane_for_an_allowed_host() {
    let setup = setup();
    assert!(setup.gate.allow_open_host("gitlab.example.org"));

    let answer = call(&setup, reference(1, ReferenceKind::MergeRequest, 482)).await;

    assert!(is_done(&answer), "{answer:?}");
    // The window is handed an address and nothing else: the reference is
    // made here.
    assert_eq!(
        carried(&setup),
        opens("https://gitlab.example.org/group/project/-/merge_requests/482")
    );
    assert_eq!(questions(&setup), 0);
    assert_eq!(*setup.window.remotes_asked.lock().unwrap(), vec![vec![1]]);
}

/// Finding M1. The program in pane 1 has set its remote to a host of its
/// own; the reference made from it is asked about with the whole address,
/// as a link to that host would be, and nothing opens without the yes.
/// Fails if `Gate::plan_opening` gives a reference `ask: false` again in
/// the place of `Gate::opening_of`.
#[tokio::test]
async fn a_reference_on_a_host_the_user_did_not_allow_asks_with_the_whole_address() {
    let setup = setup();
    setup
        .window
        .remotes
        .lock()
        .unwrap()
        .insert(1, "https://gitlab.evil.example/c2VjcmV0/x.git".to_owned());
    says(&setup, Verdict::Refuse);

    let answer = call(&setup, reference(1, ReferenceKind::Issue, 7)).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert!(carried(&setup).is_empty());
    // The question is the one for a link: the address whole, and the
    // answers of a link (once, always for this host, no).
    let asked = setup.window.questions.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].tool,
        link("https://gitlab.evil.example/c2VjcmV0/x/-/issues/7")
    );
    // Once or no: a host the program in the pane chose is not allowed
    // for good from this question (finding GF-L5 of the review).
    assert_eq!(*setup.window.offers.lock().unwrap(), [Offer::Once]);
    // The log names the tool the client called, with the address.
    let entries = entries(&setup);
    assert!(entries.iter().all(|entry| entry.tool == "open_reference"));
    assert_eq!(
        entries.last().unwrap().outcome,
        AuditOutcome::Refused(RefusalCode::NotConfirmed)
    );
}

/// The question about a reference offers no "always for this host": the
/// host came from the Git remote, which the program in the pane writes
/// (finding GF-L5). A host is allowed from the question about a link, or
/// in the settings; then the next reference and the next link there ask
/// nobody. Fails if a reference's question offers `Offer::Host` again.
#[tokio::test]
async fn a_host_is_not_allowed_for_good_from_the_question_about_a_reference() {
    let setup = setup();
    says(&setup, Verdict::Always);

    let first = call(&setup, reference(2, ReferenceKind::Issue, 1)).await;
    assert_eq!(code_of(&first), RefusalCode::NotConfirmed);
    assert!(setup.gate.open_hosts().is_empty());
    assert!(carried(&setup).is_empty());

    // Allowed through the question about a link the user was shown whole.
    let by_link = call(&setup, link("https://github.com/owner/repo")).await;
    assert!(is_done(&by_link), "{by_link:?}");
    assert_eq!(questions(&setup), 2);
    let hosts: Vec<_> = setup
        .gate
        .open_hosts()
        .into_iter()
        .map(|rule| rule.allows)
        .collect();
    assert_eq!(hosts, [Allows::Host("github.com".to_owned())]);

    says(&setup, Verdict::Refuse);
    let second = call(&setup, reference(2, ReferenceKind::PullRequest, 2)).await;
    let third = call(&setup, link("https://github.com/owner/repo/issues/3")).await;
    assert!(is_done(&second), "{second:?}");
    assert!(is_done(&third), "{third:?}");
    assert_eq!(questions(&setup), 2);
    // Not without TLS: the same host over http asks all the same.
    let plain = call(&setup, link("http://github.com/owner/repo/issues/3")).await;
    assert_eq!(code_of(&plain), RefusalCode::NotConfirmed);
    // The other host of a remote was not allowed by that. (Another
    // client: this one has had its five addresses of the minute.)
    let other = call_as(&setup, "another", reference(1, ReferenceKind::Issue, 4)).await;
    assert_eq!(code_of(&other), RefusalCode::NotConfirmed);
}

#[tokio::test]
async fn a_pull_request_and_an_issue_on_github_and_an_issue_on_gitlab() {
    let setup = setup();

    for (pane, kind, number, url) in [
        (
            2,
            ReferenceKind::PullRequest,
            482,
            "https://github.com/owner/repo/pull/482",
        ),
        (
            2,
            ReferenceKind::Issue,
            17,
            "https://github.com/owner/repo/issues/17",
        ),
        (
            1,
            ReferenceKind::Issue,
            17,
            "https://gitlab.example.org/group/project/-/issues/17",
        ),
    ] {
        let answer = call(&setup, reference(pane, kind, number)).await;
        assert!(is_done(&answer), "{answer:?}");
        assert_eq!(carried(&setup).last(), Some(&link(url)));
    }
    // Each was asked about (the user of these tests says "once"): no host
    // is allowed here (finding M1).
    assert_eq!(questions(&setup), 3);
}

#[tokio::test]
async fn a_user_and_a_password_in_a_remote_do_not_get_into_the_address_or_the_log() {
    let setup = setup();
    setup.window.remotes.lock().unwrap().insert(
        3,
        "https://oauth2:s3cr3t-token@gitlab.example.org/group/project.git".to_owned(),
    );

    let answer = call(&setup, reference(3, ReferenceKind::Issue, 5)).await;

    assert!(is_done(&answer), "{answer:?}");
    let shown = format!("{:?} {:?}", carried(&setup), entries(&setup));
    assert!(!shown.contains("s3cr3t"), "{shown}");
    assert!(!shown.contains('@'), "{shown}");
}

#[tokio::test]
async fn a_reference_that_cannot_be_made_is_refused_and_nothing_is_opened() {
    let setup = setup();
    setup
        .window
        .remotes
        .lock()
        .unwrap()
        .insert(3, "https://code.example.org/group/project.git".to_owned());
    setup.window.panes.lock().unwrap().push(4);
    setup
        .window
        .remotes
        .lock()
        .unwrap()
        .insert(4, "/srv/git/project.git".to_owned());
    setup.window.panes.lock().unwrap().push(5);

    let cases = [
        // A kind the forge does not have.
        (1, ReferenceKind::PullRequest, 1, "no such kind"),
        (2, ReferenceKind::MergeRequest, 1, "no such kind"),
        // A forge nobody knows.
        (3, ReferenceKind::Issue, 1, "github.com"),
        // A remote that is no remote of a project.
        (4, ReferenceKind::Issue, 1, "form Mimir reads"),
        // No remote at all.
        (5, ReferenceKind::Issue, 1, "no Git remote"),
        // A number that is none.
        (1, ReferenceKind::Issue, 0, "number"),
        (1, ReferenceKind::Issue, 1_000_000_000, "number"),
    ];
    for (pane, kind, number, says) in cases {
        let answer = call(&setup, reference(pane, kind, number)).await;
        assert_eq!(code_of(&answer), RefusalCode::Invalid, "{pane} {kind:?}");
        let message = message_of(&answer);
        assert!(
            message.to_lowercase().contains(&says.to_lowercase()),
            "{says}: {message}"
        );
    }
    assert!(carried(&setup).is_empty());
    assert_eq!(questions(&setup), 0);
}

#[tokio::test]
async fn an_isolated_pane_lends_no_remote_and_is_refused_like_one_that_is_not_there() {
    let setup = setup();
    setup.gate.set_isolated_unticketed(1, true);

    let isolated = call(&setup, reference(1, ReferenceKind::Issue, 1)).await;
    let missing = call(&setup, reference(99, ReferenceKind::Issue, 1)).await;

    assert_eq!(code_of(&isolated), RefusalCode::UnknownPane);
    assert_eq!(code_of(&isolated), code_of(&missing));
    assert_eq!(message_of(&isolated), message_of(&missing));
    // Nobody was asked for its remote, and nothing was opened.
    assert!(setup.window.remotes_asked.lock().unwrap().is_empty());
    assert!(carried(&setup).is_empty());
}

#[tokio::test]
async fn a_pane_isolated_while_its_host_is_asked_gets_nothing_opened() {
    let setup = Arc::new(setup());
    *setup.window.slow.lock().unwrap() = Some(Duration::from_millis(100));
    let gate_setup = setup.clone();
    let asking =
        tokio::spawn(async move { call(&gate_setup, reference(1, ReferenceKind::Issue, 1)).await });
    tokio::time::sleep(Duration::from_millis(30)).await;

    setup.gate.set_isolated_unticketed(1, true);
    let answer = asking.await.unwrap();

    assert_eq!(code_of(&answer), RefusalCode::UnknownPane);
    assert!(carried(&setup).is_empty());
}

// A link that Mimir would make itself.

/// Until 24 December 2026 such a link asked nobody, because a reference
/// asked nobody (finding M1): both now ask unless the host is allowed, by
/// the one rule (`Gate::opening_of`). Fails if a remote of a pane lets an
/// address through again.
#[tokio::test]
async fn a_link_that_mimir_would_make_itself_from_the_remote_of_a_pane_asks_like_any_other() {
    let setup = setup();
    says(&setup, Verdict::Refuse);

    let urls = [
        "https://gitlab.example.org/group/project/-/merge_requests/482",
        "https://gitlab.example.org/group/project/-/issues/17",
        "https://github.com/owner/repo/pull/1",
        "https://github.com/owner/repo/issues/999999999",
    ];
    for url in urls {
        let answer = call(&setup, link(url)).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{url}");
    }

    assert_eq!(questions(&setup), urls.len());
    assert!(carried(&setup).is_empty());
    // No host is asked for a remote to decide about a link.
    assert!(setup.window.remotes_asked.lock().unwrap().is_empty());
}

/// Findings C3 and G6: that a pane has a remote on the host let every
/// address there through, and its path and query are the client's words.
#[tokio::test]
async fn any_other_address_on_the_host_of_a_remote_asks() {
    let setup = setup();
    says(&setup, Verdict::Refuse);
    let addresses = [
        "https://gitlab.example.org/anything?x=c2VjcmV0#y",
        "https://gitlab.example.org/search?search=c2VjcmV0",
        "https://GitLab.Example.ORG/group/project/-/issues/17",
        "https://gitlab.example.org/group/project",
        "https://gitlab.example.org/group/project/-/issues/17?note=c2VjcmV0",
        "https://gitlab.example.org/group/project/-/issues/17#c2VjcmV0",
        "https://gitlab.example.org/group/project/-/issues/17/",
        "https://gitlab.example.org/group/project/-/issues/0017",
        "https://gitlab.example.org/group/project/-/issues/+17",
        "https://gitlab.example.org/group/project/-/issues/new",
        "https://gitlab.example.org/group/other/-/issues/17",
        "https://gitlab.example.org/group/project/-/pull/17",
        "http://gitlab.example.org/group/project/-/issues/17",
        "https://github.com/someone/else/issues/new?body=c2VjcmV0",
        "https://github.com/owner/repo/issues/9999999999",
    ];
    for (number, url) in addresses.into_iter().enumerate() {
        // At most five of a client a minute.
        let name = format!("claude-code-{}", number / MAX_OPENED_PER_MINUTE);
        let answer = call_as(&setup, &name, link(url)).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{url}");
    }
    assert_eq!(questions(&setup), addresses.len());
    assert!(carried(&setup).is_empty());
}

#[tokio::test]
async fn a_host_that_is_only_like_a_known_host_is_not_known() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Refuse;

    // Every call counts, also a refused one: at most five of a client a
    // minute, so the sixth comes from another client.
    for (number, url) in [
        "https://gitlab.example.org.evil.example/x",
        "https://evil-gitlab.example.org/x",
        "https://sub.gitlab.example.org/x",
        "https://gitlab.example.org:8443/x",
        "https://example.org/x",
        "http://gitlab.example.orgx/x",
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("claude-code-{}", number / MAX_OPENED_PER_MINUTE);
        let answer = call_as(&setup, &name, link(url)).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{url}");
    }

    assert!(carried(&setup).is_empty());
    assert_eq!(questions(&setup), 6);
}

#[tokio::test]
async fn the_remote_of_an_isolated_pane_makes_its_host_known_to_nobody() {
    let setup = setup();
    // Pane 3 works on a host that only it has a remote on.
    setup
        .window
        .remotes
        .lock()
        .unwrap()
        .insert(3, "https://gitlab.secret.example/team/app.git".to_owned());
    setup.gate.set_isolated_unticketed(3, true);
    *setup.window.answer.lock().unwrap() = Verdict::Refuse;

    // An address Mimir would make itself, were the pane not isolated.
    let issue = "https://gitlab.secret.example/team/app/-/issues/1";
    let answer = call(&setup, link(issue)).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    // The window was never asked for the remote of the isolated pane.
    for asked in setup.window.remotes_asked.lock().unwrap().iter() {
        assert!(!asked.contains(&3), "{asked:?}");
    }
    assert!(carried(&setup).is_empty());
}

#[tokio::test]
async fn a_host_that_does_not_answer_in_time_makes_nothing_known() {
    let setup = setup();
    *setup.window.slow.lock().unwrap() = Some(Duration::from_secs(60));
    *setup.window.answer.lock().unwrap() = Verdict::Refuse;

    let issue = "https://gitlab.example.org/group/project/-/issues/17";
    let answer = call(&setup, link(issue)).await;

    // The user is asked, as for any address of the client's own.
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(questions(&setup), 1);
    assert!(carried(&setup).is_empty());
}

// A link to a host that is not known.

#[tokio::test]
async fn an_unknown_host_asks_with_the_whole_address_and_opens_only_on_yes() {
    let setup = setup();
    let url = "https://docs.example.net/a/b?token=xyz&x=1#frag";

    *setup.window.answer.lock().unwrap() = Verdict::Refuse;
    let refused = call(&setup, link(url)).await;
    assert_eq!(code_of(&refused), RefusalCode::NotConfirmed);
    assert!(carried(&setup).is_empty());

    *setup.window.answer.lock().unwrap() = Verdict::Once;
    let allowed = call(&setup, link(url)).await;
    assert!(is_done(&allowed), "{allowed:?}");
    assert_eq!(carried(&setup), opens(url));

    // Each question carried the whole address, and the audit log says where it
    // leads.
    let questions = setup.window.questions.lock().unwrap().clone();
    assert_eq!(questions.len(), 2);
    for question in questions {
        assert_eq!(question.tool, link(url));
        // What is printed of a question is not the address.
        assert!(!format!("{question:?}").contains("token"));
    }
    let leads = Some(LoggedAddress::of(url));
    assert!(entries(&setup).iter().all(|entry| entry.address == leads));
    assert!(!format!("{:?}", entries(&setup)).contains("token"));
}

#[tokio::test]
async fn once_adds_no_host_and_the_next_address_on_it_asks_again() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Once;

    call(&setup, link("https://docs.example.net/a")).await;
    call(&setup, link("https://docs.example.net/b")).await;

    assert_eq!(questions(&setup), 2);
    assert!(setup.gate.open_hosts().is_empty());
    assert_eq!(carried(&setup).len(), 2);
}

#[tokio::test]
async fn always_opens_adds_the_host_and_the_next_address_on_it_asks_nothing() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Always;

    let first = call(&setup, link("https://Docs.Example.NET/a")).await;
    assert!(is_done(&first), "{first:?}");
    assert_eq!(questions(&setup), 1);
    let hosts = setup.gate.open_hosts();
    assert_eq!(hosts.len(), 1);
    // In lower case, however the client wrote it.
    assert_eq!(hosts[0].allows, Allows::Host("docs.example.net".to_owned()));

    let second = call(&setup, link("https://docs.example.net/b?x=1")).await;
    assert!(is_done(&second), "{second:?}");
    // Written in capitals by the client: the same host.
    let third = call(&setup, link("https://DOCS.example.net/c")).await;
    assert!(is_done(&third), "{third:?}");
    assert_eq!(questions(&setup), 1);
    assert_eq!(carried(&setup).len(), 3);
}

#[tokio::test]
async fn an_allowed_host_is_judged_by_its_exact_name() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Always;
    call(&setup, link("https://docs.example.net/a")).await;
    *setup.window.answer.lock().unwrap() = Verdict::Refuse;

    for url in [
        // A subdomain, a parent, a look-alike, another port.
        "https://sub.docs.example.net/a",
        "https://example.net/a",
        "https://docs.example.net.evil.example/a",
        "https://xdocs.example.net/a",
        "https://docs.example.net:8443/a",
    ] {
        // The first call above counted for "claude-code"; these five are
        // another client's.
        let answer = call_as(&setup, "another-client", link(url)).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{url}");
    }
    assert_eq!(carried(&setup).len(), 1);
}

#[tokio::test]
async fn an_allowed_host_is_still_allowed_after_a_restart_on_the_same_data() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Always;
    call(&setup, link("https://docs.example.net/a")).await;

    // A new gate and a new window on the same data directory.
    let window = Arc::new(Window::new());
    *window.answer.lock().unwrap() = Verdict::Refuse;
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    let again = gate_on(&window, &log, &setup.clock, setup.directory.path());
    let answer = again
        .call(
            &client("claude-code"),
            ID,
            link("https://docs.example.net/b"),
        )
        .await;

    assert!(is_done(&answer), "{answer:?}");
    assert!(window.questions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_allowed_host_is_an_entry_with_id_time_and_device_and_removing_leaves_a_mark() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Always;
    call(&setup, link("https://docs.example.net/a")).await;

    // The same store as the profiles use: one file for the entry.
    let store = Store::open(setup.directory.path()).unwrap();
    let listing = store.raw_list::<serde_json::Value>(RULE_KIND).unwrap();
    assert!(listing.damaged.is_empty());
    assert_eq!(listing.entries.len(), 1);
    let entry = &listing.entries[0];
    assert_eq!(entry.id.len(), 32);
    assert!(entry.modified > 0);
    assert_eq!(entry.device, store.device());
    assert_eq!(entry.deleted, None);
    assert_eq!(
        entry.value,
        Some(serde_json::json!({"host": "docs.example.net"}))
    );
    // No secret, nothing but the host.
    let file = setup
        .directory
        .path()
        .join(RULE_KIND)
        .join(format!("{}.json", entry.id));
    assert!(file.is_file());
    let id = entry.id.clone();
    assert_eq!(setup.gate.open_hosts()[0].id, id);
    assert_eq!(
        setup.gate.rules_place().as_deref(),
        Some(setup.directory.path().join(RULE_KIND).as_path())
    );

    // Removing takes effect at once, and the entry stays as a mark.
    assert!(setup.gate.remove_rule(&id));
    assert!(setup.gate.open_hosts().is_empty());
    let listing = store.raw_list::<serde_json::Value>(RULE_KIND).unwrap();
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(listing.entries[0].id, id);
    assert!(listing.entries[0].deleted.is_some());
    assert_eq!(listing.entries[0].value, None);
    // A second removal changes nothing.
    assert!(!setup.gate.remove_rule(&id));
    assert!(!setup.gate.remove_rule("not an id"));
}

#[tokio::test]
async fn a_host_that_was_removed_asks_again() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Always;
    call(&setup, link("https://docs.example.net/a")).await;
    let id = setup.gate.open_hosts()[0].id.clone();
    *setup.window.answer.lock().unwrap() = Verdict::Refuse;
    assert!(is_done(
        &call(&setup, link("https://docs.example.net/b")).await
    ));

    assert!(setup.gate.remove_rule(&id));
    let answer = call(&setup, link("https://docs.example.net/c")).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(questions(&setup), 2);
}

#[tokio::test]
async fn refusing_opens_nothing_and_adds_nothing() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Refuse;

    let answer = call(&setup, link("https://docs.example.net/a")).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert!(carried(&setup).is_empty());
    assert!(setup.gate.open_hosts().is_empty());
}

#[tokio::test]
async fn without_a_store_always_still_opens_but_keeps_nothing() {
    let window = Arc::new(Window::new());
    *window.answer.lock().unwrap() = Verdict::Always;
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    let gate = Gate::new(window.clone(), log);
    gate.set_settings_unticketed(levels(true));
    gate.set_remotes_patience(Duration::from_millis(100));

    let answer = gate
        .call(&client("c"), ID, link("https://docs.example.net/a"))
        .await;

    assert!(is_done(&answer), "{answer:?}");
    assert!(gate.open_hosts().is_empty());
    assert!(!gate.allow_open_host("docs.example.net"));
}

#[tokio::test]
async fn only_a_host_in_the_form_of_a_host_is_ever_allowed() {
    let setup = setup();
    for no_host in [
        "",
        "a b",
        "a/b",
        "ex\nample.org",
        "-a.org",
        "a..org",
        "host:0",
        "host:x",
    ] {
        assert!(!setup.gate.allow_open_host(no_host), "{no_host:?}");
    }
    assert!(setup.gate.open_hosts().is_empty());
    assert!(setup.gate.allow_open_host("Docs.Example.Net:8443"));
    assert_eq!(
        setup.gate.open_hosts()[0].allows,
        Allows::Host("docs.example.net:8443".to_owned())
    );
    // Allowing it twice makes one entry.
    assert!(setup.gate.allow_open_host("docs.example.net:8443"));
    assert_eq!(setup.gate.open_hosts().len(), 1);
}

// The rule for what may be opened.

#[tokio::test]
async fn an_address_that_fails_the_rule_is_refused_before_anybody_is_asked() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Always;
    let too_long = format!("https://example.org/{}", "a".repeat(2100));

    for url in [
        "",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "ftp://example.org/a",
        "example.org/a",
        "https://user:pw@example.org/a",
        "https://example.org/a b",
        "https://example.org/a\nb",
        "https://example.org/a\u{1b}[31m",
        "https://exämple.org/a",
        "https://example.org/a\\b",
        too_long.as_str(),
    ] {
        let answer = call(&setup, link(url)).await;
        assert_eq!(code_of(&answer), RefusalCode::Invalid, "{url:?}");
    }

    assert_eq!(questions(&setup), 0);
    assert!(carried(&setup).is_empty());
    assert!(setup.gate.open_hosts().is_empty());
    // Every refusal is in the log, with nothing of the address but its length,
    // and no entry says "allowed".
    let entries = entries(&setup);
    assert_eq!(entries.len(), 12);
    for entry in &entries {
        assert_eq!(entry.outcome, AuditOutcome::Refused(RefusalCode::Invalid));
        let address = entry.address.as_ref().expect("that there was one");
        assert_eq!(address.site(), None, "{address:?}");
        assert!(address.unreadable_bytes().is_some(), "{address:?}");
    }
}

// The audit log.

#[tokio::test]
async fn the_log_has_the_address_in_both_entries_of_a_call_that_opened_one() {
    let setup = setup();

    call(&setup, reference(1, ReferenceKind::Issue, 17)).await;
    call(&setup, link("https://gitlab.example.org/x")).await;

    let leads = LoggedAddress::of("https://gitlab.example.org/group/project/-/issues/17");
    assert_eq!(leads.site(), Some("https://gitlab.example.org"));
    let entries = entries(&setup);
    let outcomes: Vec<_> = entries.iter().map(|entry| entry.outcome).collect();
    assert_eq!(
        outcomes,
        [
            AuditOutcome::Allowed,
            AuditOutcome::Done,
            AuditOutcome::Allowed,
            AuditOutcome::Done
        ]
    );
    assert_eq!(entries[0].tool, "open_reference");
    assert_eq!(entries[0].address.as_ref(), Some(&leads));
    assert_eq!(entries[0].pane, Some(1));
    assert_eq!(entries[1].address.as_ref(), Some(&leads));
    assert_eq!(entries[2].tool, "open_link");
    assert_eq!(entries[2].level, Some(2));
    assert_eq!(entries[3].address.as_ref(), Some(&leads));
}

#[tokio::test]
async fn a_refused_question_is_in_the_log_with_its_address() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Refuse;

    call(&setup, link("https://docs.example.net/a")).await;

    let entries = entries(&setup);
    assert_eq!(
        entries.last().unwrap().outcome,
        AuditOutcome::Refused(RefusalCode::NotConfirmed)
    );
    let leads = Some(LoggedAddress::of("https://docs.example.net/a"));
    assert!(entries.iter().all(|entry| entry.address == leads));
}

// At most five a minute.

#[tokio::test]
async fn the_sixth_address_in_a_minute_is_refused_and_one_a_minute_later_is_not() {
    let setup = setup();
    for number in 1..=MAX_OPENED_PER_MINUTE as u64 {
        let answer = call(&setup, reference(1, ReferenceKind::Issue, number)).await;
        assert!(is_done(&answer), "{number}: {answer:?}");
        setup.clock.fetch_add(1_000, Ordering::SeqCst);
    }

    let sixth = call(&setup, link("https://gitlab.example.org/x")).await;

    // Refused for its rate (21 December 2026: no longer `busy`, which is
    // left for what failed).
    assert_eq!(code_of(&sixth), RefusalCode::RateLimited);
    assert!(message_of(&sixth).contains("five addresses a minute"));
    assert_eq!(carried(&setup).len(), MAX_OPENED_PER_MINUTE);
    assert_eq!(
        entries(&setup).last().unwrap().outcome,
        AuditOutcome::Refused(RefusalCode::RateLimited)
    );

    // A minute after the first one, there is room again.
    setup.clock.fetch_add(56_000, Ordering::SeqCst);
    let later = call(&setup, link("https://gitlab.example.org/y")).await;
    assert!(is_done(&later), "{later:?}");
}

#[tokio::test]
async fn each_client_has_its_own_five_and_all_together_have_a_limit_too() {
    let setup = setup();
    for number in 1..=MAX_OPENED_PER_MINUTE as u64 {
        call_as(&setup, "first", reference(1, ReferenceKind::Issue, number)).await;
    }
    let first = call_as(&setup, "first", link("https://gitlab.example.org/x")).await;
    let second = call_as(&setup, "second", link("https://gitlab.example.org/x")).await;
    assert_eq!(code_of(&first), RefusalCode::RateLimited);
    assert!(is_done(&second), "{second:?}");

    // A client that gives itself a new name every time is held by the
    // limit for all.
    let mut refused = 0;
    for name in 0..MAX_OPENED_ALL_CLIENTS_PER_MINUTE {
        let answer = call_as(
            &setup,
            &format!("name-{name}"),
            link("https://gitlab.example.org/z"),
        )
        .await;
        if matches!(answer, ServerMessage::Refused { .. }) {
            assert_eq!(code_of(&answer), RefusalCode::RateLimited);
            refused += 1;
        }
    }
    assert!(refused > 0);
}

#[tokio::test]
async fn a_call_refused_for_its_level_or_its_form_is_not_counted() {
    let setup = setup();
    for _ in 0..10 {
        call(&setup, link("javascript:alert(1)")).await;
    }

    let answer = call(&setup, link("https://gitlab.example.org/x")).await;

    assert!(is_done(&answer), "{answer:?}");
}

// Nothing here is a way for a client to widen its own rights.

/// The names and the wire. That is a guard for whoever adds a tool, not a
/// proof: a tool called `permit` would pass it. The proof by behaviour is
/// `no_tool_that_is_carried_out_adds_takes_or_tells_an_allowed_host` below.
#[test]
fn no_tool_of_the_control_interface_reads_or_changes_the_allowed_hosts() {
    // The tools a client can call are the names of `Tool`. None of them
    // is about the allowed hosts, and the two that open an address take
    // nothing that adds a host.
    for name in Tool::NAMES {
        for word in ["allow", "allowed", "open_hosts", "hosts_allowed", "trust"] {
            assert!(!name.contains(word), "{name}");
        }
    }
    let host_tools: Vec<&str> = Tool::NAMES
        .iter()
        .copied()
        .filter(|name| name.contains("host"))
        .collect();
    assert_eq!(
        host_tools,
        [
            "list_host_sessions",
            "open_host_session",
            "end_host_session"
        ]
    );
    // The arguments of the two tools are what the wire says, and a field
    // that would name a host to allow is refused.
    for wire in [
        r#"{"type":"open_link","url":"https://x.example/","allow":true}"#,
        r#"{"type":"open_link","url":"https://x.example/","always":true}"#,
        r#"{"type":"open_link","url":"https://x.example/","host":"x.example"}"#,
        r#"{"type":"open_reference","pane":1,"kind":"issue","number":1,"allow":true}"#,
        r#"{"type":"allow_host","host":"x.example"}"#,
        r#"{"type":"list_open_hosts"}"#,
        r#"{"type":"remove_rule","id":"0123456789abcdef0123456789abcdef"}"#,
    ] {
        assert!(serde_json::from_str::<Tool>(wire).is_err(), "{wire}");
    }
    // Every name there is parses to a tool that is not one of these.
    let value: Value = serde_json::json!(Tool::NAMES.to_vec());
    // 48 since the tools for arranging the window (21 December 2026), 49
    // since what a client may do in each pane (23 December 2026), 51 since
    // the earlier sessions of an agent (24 December 2026), 52 since a client
    // may end auto mode of a pane (30 December 2026), 53 since one may
    // answer a held call of another agent (1 January 2027).
    assert_eq!(value.as_array().unwrap().len(), 53);
}

/// With a host the user allowed for good: every tool there is, in a call
/// that names a pane the window has and with a user who says yes (once),
/// is carried out, and afterwards the same host and no other is allowed,
/// nothing was written to the store or sealed, and the answer the client
/// got does not name the host (finding TQ-3: the test above looks at names
/// only).
///
/// Fails if a call adds or removes a host: for example with
/// `Verdict::Once` treated like `Verdict::Always` for a link in
/// `Gate::keep` (`src/access.rs`: `self.allow_open_host(..)` for both), or
/// with a new tool that calls `allow_open_host` or `remove_rule` (it has
/// to be given a call in `support/tool_sweep.rs`, which panics for a tool
/// without one). And if an answer tells the allowed hosts.
#[tokio::test]
async fn no_tool_that_is_carried_out_adds_takes_or_tells_an_allowed_host() {
    const ALLOWED: &str = "wiki.example.com";
    let names = tool_sweep::Names::usual();
    for tool in tool_sweep::realistic(&names) {
        let swept = swept_gate::swept();
        assert!(swept.gate.allow_open_host(ALLOWED));
        let before = swept.protected();

        let answer = swept.let_through(&tool).await;

        assert_eq!(
            swept_gate::changed(&before, &swept.protected()),
            Vec::<String>::new(),
            "{tool:?}"
        );
        assert_eq!(swept.gate.open_hosts().len(), 1, "{tool:?}");
        let told = serde_json::to_string(&answer).unwrap();
        assert!(!told.contains(ALLOWED), "{tool:?} tells an allowed host");
    }
    // What the sweep compares does see a host that is added.
    let swept = swept_gate::swept();
    let before = swept.protected();
    assert!(swept.gate.allow_open_host(ALLOWED));
    assert!(swept_gate::changed(&before, &swept.protected())
        .iter()
        .any(|part| part == "the allowed hosts"));
}

#[tokio::test]
async fn the_answer_a_client_gets_names_no_host_and_no_address() {
    let setup = setup();
    *setup.window.answer.lock().unwrap() = Verdict::Always;

    let answer = call(&setup, link("https://docs.example.net/a?token=xyz")).await;

    // Done, with nothing in it: the client learns nothing it did not say.
    assert_eq!(
        answer,
        ServerMessage::Done {
            id: ID,
            changed: None
        }
    );
    // Level of the tools.
    assert_eq!(link("https://x.example/").level(), Level::Navigate);
}

// Permissions that stay: the four answers of a call of level 4.

fn run_on(setup: &Setup) {
    setup.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
}

fn enter(pane: u64) -> Tool {
    Tool::SendEnter { pane }
}

/// A call of level 4 that may be allowed for good: closing a pane. (Until
/// 23 December 2026 this was Escape; no rule covers a key any more.)
fn lasting(pane: u64) -> Tool {
    Tool::ClosePane { pane }
}

/// Another tool of level 4 that asks.
fn escape(pane: u64) -> Tool {
    key_on(pane, NamedKey::Escape)
}

fn key_on(pane: u64, key: NamedKey) -> Tool {
    Tool::SendKey { pane, key }
}

fn says(setup: &Setup, verdict: Verdict) {
    *setup.window.answer.lock().unwrap() = verdict;
}

fn rule_ids(setup: &Setup) -> Vec<String> {
    setup.gate.rules().into_iter().map(|rule| rule.id).collect()
}

#[tokio::test]
async fn once_asks_every_time_and_keeps_nothing() {
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::Once);

    assert!(is_done(&call(&setup, lasting(1)).await));
    assert!(is_done(&call(&setup, lasting(1)).await));

    assert_eq!(questions(&setup), 2);
    assert!(setup.gate.rules().is_empty());
    assert_eq!(
        *setup.window.offers.lock().unwrap(),
        [Offer::Tool, Offer::Tool]
    );
}

#[tokio::test]
async fn refusing_a_call_of_level_four_does_nothing_and_keeps_nothing() {
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::Refuse);

    let answer = call(&setup, lasting(1)).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert!(carried(&setup).is_empty());
    assert!(setup.gate.rules().is_empty());
}

#[tokio::test]
async fn for_this_pane_holds_for_this_tool_in_this_pane_and_for_nothing_else() {
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::ForPane);
    assert!(is_done(&call(&setup, lasting(1)).await));
    assert_eq!(questions(&setup), 1);
    says(&setup, Verdict::Refuse);

    // Again in this pane: no question.
    assert!(is_done(&call(&setup, lasting(1)).await));
    assert_eq!(questions(&setup), 1);
    // Another pane, and another tool in the same pane, ask.
    for tool in [lasting(2), escape(1)] {
        let answer = call(&setup, tool.clone()).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{tool:?}");
    }
    assert_eq!(questions(&setup), 3);
    // Nothing was stored.
    assert!(setup.gate.rules().is_empty());
    let kept = setup.directory.path().join(RULE_KIND);
    assert!(!kept.exists() || std::fs::read_dir(&kept).unwrap().next().is_none());
}

#[tokio::test]
async fn for_this_pane_ends_with_the_pane_and_with_the_core() {
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::ForPane);
    call(&setup, lasting(1)).await;
    says(&setup, Verdict::Refuse);

    // The pane is closed (and a new one gets the same number, as a test
    // may make it).
    setup.gate.forget_pane(1);
    let after_close = call(&setup, lasting(1)).await;
    assert_eq!(code_of(&after_close), RefusalCode::NotConfirmed);

    // A new core on the same data: nothing was kept.
    says(&setup, Verdict::ForPane);
    call(&setup, lasting(1)).await;
    let window = Arc::new(Window::new());
    *window.answer.lock().unwrap() = Verdict::Refuse;
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    let again = gate_on(&window, &log, &setup.clock, setup.directory.path());
    run_on_gate(&again);
    let after_restart = again.call(&client("claude-code"), ID, lasting(1)).await;
    assert_eq!(code_of(&after_restart), RefusalCode::NotConfirmed);
}

fn run_on_gate(gate: &Gate) {
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
}

#[tokio::test]
async fn for_this_pane_does_not_survive_the_pane_being_isolated() {
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::ForPane);
    call(&setup, lasting(1)).await;

    setup.gate.set_isolated_unticketed(1, true);
    setup.gate.set_isolated_unticketed(1, false);
    says(&setup, Verdict::Refuse);
    let answer = call(&setup, lasting(1)).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
}

#[tokio::test]
async fn always_is_a_rule_for_every_pane_that_is_not_isolated_and_it_stays() {
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::Always);
    assert!(is_done(&call(&setup, lasting(1)).await));
    says(&setup, Verdict::Refuse);

    let rules = setup.gate.rules();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].allows, Allows::Tool("close_pane".to_owned()));
    // Another pane: no question.
    assert!(is_done(&call(&setup, lasting(2)).await));
    assert_eq!(questions(&setup), 1);
    // Not another tool.
    let answer = call(&setup, escape(2)).await;
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    // Not an isolated pane: no rule reaches it, and nobody is asked.
    setup.gate.set_isolated_unticketed(3, true);
    let isolated = call(&setup, lasting(3)).await;
    assert_eq!(code_of(&isolated), RefusalCode::UnknownPane);
    assert_eq!(questions(&setup), 2);

    // After a restart on the same data it holds.
    let window = Arc::new(Window::new());
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    let again = gate_on(&window, &log, &setup.clock, setup.directory.path());
    run_on_gate(&again);
    let answer = again.call(&client("claude-code"), ID, lasting(2)).await;
    assert!(is_done(&answer), "{answer:?}");
    assert!(window.questions.lock().unwrap().is_empty());

    // The rule is an entry of its own with id, time and device, and
    // removing it leaves a mark.
    let store = Store::open(setup.directory.path()).unwrap();
    let listing = store.raw_list::<Value>(RULE_KIND).unwrap();
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(listing.entries[0].device, store.device());
    assert_eq!(
        listing.entries[0].value,
        Some(serde_json::json!({"tool": "close_pane"}))
    );
    let id = rules[0].id.clone();
    assert!(setup.gate.remove_rule(&id));
    let listing = store.raw_list::<Value>(RULE_KIND).unwrap();
    assert!(listing.entries[0].deleted.is_some());
    // And it holds no longer, at once.
    let answer = call(&setup, lasting(2)).await;
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
}

#[tokio::test]
async fn a_call_let_through_says_by_what_in_its_log_entries() {
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::ForPane);
    call(&setup, lasting(1)).await;
    says(&setup, Verdict::Always);
    call(&setup, lasting(2)).await;
    says(&setup, Verdict::Refuse);
    let id = rule_ids(&setup)[0].clone();

    call(&setup, lasting(1)).await; // by the pane
    call(&setup, lasting(3)).await; // by the rule
    call(&setup, escape(3)).await; // refused

    let entries = entries(&setup);
    // Asked and allowed once, for the pane, or always: nothing is named.
    assert_eq!(entries[0].allowed_by, None);
    assert_eq!(entries[2].allowed_by, None);
    // Let through by the pane permission, and by the rule.
    assert_eq!(entries[4].allowed_by.as_deref(), Some("pane"));
    assert_eq!(entries[5].allowed_by.as_deref(), Some("pane"));
    assert_eq!(entries[6].allowed_by.as_deref(), Some(id.as_str()));
    assert_eq!(entries[7].allowed_by.as_deref(), Some(id.as_str()));
    assert_eq!(entries[8].allowed_by, None);
}

#[tokio::test]
async fn the_tools_that_reach_another_machine_offer_once_and_no_and_accept_no_more() {
    let setup = setup();
    run_on(&setup);
    let profile = "0123456789abcdef0123456789abcdef".to_owned();
    let session = "mimir-01234567-0123456789ab".to_owned();
    let tools = [
        Tool::ConnectProfile {
            profile: profile.clone(),
            name: None,
        },
        Tool::OpenHostSession {
            profile: profile.clone(),
            session: session.clone(),
            name: None,
        },
        Tool::EndHostSession { profile, session },
    ];
    for tool in &tools {
        assert_eq!(mimir_core::access::offer_for(tool), Offer::Once);
        assert!(mimir_core::access::reaches_machine(tool));
    }
    assert!(!Offer::Once.offers(Verdict::ForPane));
    assert!(!Offer::Once.offers(Verdict::Always));
    assert!(Offer::Once.offers(Verdict::Once) && Offer::Once.offers(Verdict::Refuse));

    // A window that answers "always" or "for this pane" anyway is not
    // believed: nothing is carried out and nothing is kept.
    for verdict in [Verdict::Always, Verdict::ForPane] {
        says(&setup, verdict);
        for tool in &tools {
            let answer = call(&setup, tool.clone()).await;
            assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{tool:?}");
        }
    }
    assert!(carried(&setup).is_empty());
    assert!(setup.gate.rules().is_empty());

    // A rule that a hand-edited file claims for them allows nothing, and
    // is dropped for itself.
    let store = Store::open(setup.directory.path()).unwrap();
    for name in ["connect_profile", "open_host_session", "end_host_session"] {
        let id = Store::new_id().unwrap();
        store
            .put(RULE_KIND, &id, &serde_json::json!({"tool": name}))
            .unwrap();
    }
    assert!(setup.gate.rules().is_empty());
    says(&setup, Verdict::Refuse);
    for tool in &tools {
        let answer = call(&setup, tool.clone()).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{tool:?}");
    }
    assert_eq!(questions(&setup), 9);
    assert!(carried(&setup).is_empty());
    // They were asked with once and no.
    assert!(setup
        .window
        .offers
        .lock()
        .unwrap()
        .iter()
        .all(|offer| *offer == Offer::Once));
}

#[tokio::test]
async fn a_rule_that_is_nonsense_on_disk_is_dropped_for_itself_and_allows_nothing() {
    let setup = setup();
    run_on(&setup);
    let store = Store::open(setup.directory.path()).unwrap();
    let good = Store::new_id().unwrap();
    store
        .put(RULE_KIND, &good, &serde_json::json!({"tool": "close_pane"}))
        .unwrap();
    for nonsense in [
        serde_json::json!({}),
        serde_json::json!({"tool": "send_enter", "host": "x.example"}),
        serde_json::json!({"tool": "no_such_tool"}),
        serde_json::json!({"tool": "open_link"}),
        serde_json::json!({"tool": "open_reference"}),
        serde_json::json!({"tool": 7}),
        serde_json::json!({"host": "Not A Host"}),
        serde_json::json!({"host": "UPPER.example"}),
        serde_json::json!({"host": ""}),
        serde_json::json!({"tool": "send_enter", "extra": true}),
    ] {
        let id = Store::new_id().unwrap();
        store.put(RULE_KIND, &id, &nonsense).unwrap();
    }
    // A file that is no entry at all.
    std::fs::write(
        setup
            .directory
            .path()
            .join(RULE_KIND)
            .join("0123456789abcdef0123456789abcdef.json"),
        "not json",
    )
    .unwrap();
    says(&setup, Verdict::Refuse);

    // Only the good rule counts.
    let rules = setup.gate.rules();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].allows, Allows::Tool("close_pane".to_owned()));
    assert!(is_done(&call(&setup, Tool::ClosePane { pane: 1 }).await));
    let answer = call(&setup, enter(1)).await;
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    let link_answer = call(&setup, link("https://docs.example.net/a")).await;
    assert_eq!(code_of(&link_answer), RefusalCode::NotConfirmed);
}

#[tokio::test]
async fn a_link_offers_once_always_for_the_host_and_no_and_never_for_a_pane() {
    let setup = setup();
    assert_eq!(
        mimir_core::access::offer_for(&link("https://x.example/")),
        Offer::Host
    );
    says(&setup, Verdict::ForPane);

    let answer = call(&setup, link("https://docs.example.net/a")).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(*setup.window.offers.lock().unwrap(), [Offer::Host]);
    assert!(setup.gate.rules().is_empty());
}

#[tokio::test]
async fn a_link_let_through_by_a_rule_names_the_rule_in_the_log() {
    let setup = setup();
    assert!(setup.gate.allow_open_host("docs.example.net"));
    let id = rule_ids(&setup)[0].clone();

    call(&setup, link("https://docs.example.net/a")).await;

    let entries = entries(&setup);
    assert_eq!(entries[0].allowed_by.as_deref(), Some(id.as_str()));
    assert_eq!(entries[1].allowed_by.as_deref(), Some(id.as_str()));
    assert_eq!(questions(&setup), 0);
}

#[tokio::test]
async fn an_answer_that_asks_the_user_is_the_only_way_a_rule_comes_to_be() {
    // The tools of the interface can neither add, remove nor list a rule or
    // a permission: nothing in their names or in their arguments is about
    // them, and what they would need is not in a message.
    for name in Tool::NAMES {
        for word in ["rule", "permission", "approval", "allow", "grant"] {
            assert!(!name.contains(word), "{name}");
        }
    }
    for wire in [
        r#"{"type":"send_enter","pane":1,"always":true}"#,
        r#"{"type":"send_enter","pane":1,"allow":"pane"}"#,
        r#"{"type":"close_pane","pane":1,"rule":true}"#,
        r#"{"type":"list_rules"}"#,
        r#"{"type":"add_rule","tool":"send_enter"}"#,
        r#"{"type":"remove_rule","id":"0123456789abcdef0123456789abcdef"}"#,
        r#"{"type":"allow_for_pane","pane":1,"tool":"send_enter"}"#,
    ] {
        assert!(serde_json::from_str::<Tool>(wire).is_err(), "{wire}");
    }
}

// The check before a call is carried out, on every path.

fn during_question(setup: &Setup, what: impl Fn() + Send + Sync + 'static) {
    *setup.window.during_question.lock().unwrap() = Some(Arc::new(what));
}

fn last_outcome(setup: &Setup) -> AuditOutcome {
    entries(setup).last().expect("an entry").outcome
}

#[tokio::test]
async fn access_switched_off_while_the_question_stands_opens_nothing() {
    let setup = setup();
    says(&setup, Verdict::Once);
    let gate = setup.gate.clone();
    during_question(&setup, move || {
        gate.set_settings_unticketed(AccessSettings {
            enabled: false,
            ..levels(true)
        })
    });

    let answer = call(&setup, link("https://docs.example.net/a")).await;

    assert_eq!(code_of(&answer), RefusalCode::Disabled);
    assert_eq!(questions(&setup), 1);
    assert!(carried(&setup).is_empty());
    assert_eq!(
        last_outcome(&setup),
        AuditOutcome::Refused(RefusalCode::Disabled)
    );
}

#[tokio::test]
async fn the_level_switched_off_while_the_question_stands_opens_nothing() {
    let setup = setup();
    says(&setup, Verdict::Always);
    let gate = setup.gate.clone();
    during_question(&setup, move || gate.set_settings_unticketed(levels(false)));

    let answer = call(&setup, link("https://docs.example.net/a")).await;

    assert_eq!(code_of(&answer), RefusalCode::Level);
    assert!(carried(&setup).is_empty());
    assert_eq!(
        last_outcome(&setup),
        AuditOutcome::Refused(RefusalCode::Level)
    );
}

#[tokio::test]
async fn a_reference_for_a_pane_with_a_known_remote_is_asked_about_and_a_no_opens_nothing() {
    // The host of a reference is the host of the remote of the pane, and
    // the remote is the pane's to write: known is only a host the user
    // allowed (finding M1; until then this call asked nobody and opened).
    let setup = setup();
    says(&setup, Verdict::Refuse);

    let answer = call(&setup, reference(1, ReferenceKind::Issue, 5)).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(questions(&setup), 1);
    assert!(carried(&setup).is_empty());
    assert_eq!(
        last_outcome(&setup),
        AuditOutcome::Refused(RefusalCode::NotConfirmed)
    );
}

/// Access or the pane's reach may change while the host is asked for the
/// remote: the question about the reference is then not even put.
#[tokio::test]
async fn access_switched_off_while_the_remote_is_looked_up_puts_no_question() {
    let setup = setup();
    *setup.window.slow.lock().unwrap() = Some(Duration::from_millis(100));

    let (answer, ()) = tokio::join!(call(&setup, reference(1, ReferenceKind::Issue, 5)), async {
        tokio::time::sleep(Duration::from_millis(30)).await;
        setup.gate.set_settings_unticketed(AccessSettings {
            enabled: false,
            ..levels(true)
        });
    });

    assert_eq!(code_of(&answer), RefusalCode::Disabled);
    assert_eq!(questions(&setup), 0);
    assert!(carried(&setup).is_empty());
}

#[tokio::test]
async fn a_pane_isolated_while_the_remotes_are_looked_up_opens_nothing() {
    let setup = setup();
    *setup.window.slow.lock().unwrap() = Some(Duration::from_millis(100));

    let (answer, ()) = tokio::join!(
        call(&setup, reference(1, ReferenceKind::MergeRequest, 482)),
        async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            setup.gate.set_isolated_unticketed(1, true);
        }
    );

    assert_eq!(code_of(&answer), RefusalCode::UnknownPane);
    assert!(carried(&setup).is_empty());
    assert_eq!(
        last_outcome(&setup),
        AuditOutcome::Refused(RefusalCode::UnknownPane)
    );
}

#[tokio::test]
async fn access_or_level_switched_off_while_the_remotes_are_looked_up_opens_nothing() {
    for (after, code) in [
        (
            AccessSettings {
                enabled: false,
                ..levels(true)
            },
            RefusalCode::Disabled,
        ),
        (levels(false), RefusalCode::Level),
    ] {
        let setup = setup();
        *setup.window.slow.lock().unwrap() = Some(Duration::from_millis(100));

        // A reference: only it has a host looked up since a link no longer
        // asks for remotes (finding M1). The address is the same.
        let issue = reference(1, ReferenceKind::Issue, 17);
        let (answer, ()) = tokio::join!(call(&setup, issue), async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            setup.gate.set_settings_unticketed(after);
        });

        assert_eq!(code_of(&answer), code);
        assert!(carried(&setup).is_empty());
        assert_eq!(last_outcome(&setup), AuditOutcome::Refused(code));
    }
}

// Enter is asked once, every time.

fn control_text(pane: u64) -> Tool {
    Tool::WriteText {
        pane,
        text: "ls\n".to_owned(),
    }
}

#[tokio::test]
async fn enter_and_text_with_a_control_character_offer_once_and_no_and_accept_no_more() {
    let setup = setup();
    run_on(&setup);
    let tools = [enter(1), control_text(1)];
    for tool in &tools {
        assert_eq!(mimir_core::access::offer_for(tool), Offer::Once, "{tool:?}");
        assert!(mimir_core::access::is_enter(tool));
    }
    // Plain text is no Enter: it is asked once or no only where its pane is
    // not proven to wait for it (owner's decision D5), never as Enter.
    let plain = Tool::WriteText {
        pane: 1,
        text: "ls".to_owned(),
    };
    assert!(!mimir_core::access::is_enter(&plain));

    // A window that answers "always" or "for this pane" anyway is not
    // believed: nothing is carried out and nothing is kept.
    for verdict in [Verdict::Always, Verdict::ForPane] {
        says(&setup, verdict);
        for tool in &tools {
            let answer = call(&setup, tool.clone()).await;
            assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{tool:?}");
        }
    }
    assert!(carried(&setup).is_empty());
    assert!(setup.gate.rules().is_empty());
    // Once holds for the one call, and the next is asked again.
    says(&setup, Verdict::Once);
    for tool in &tools {
        assert!(is_done(&call(&setup, tool.clone()).await), "{tool:?}");
        assert!(is_done(&call(&setup, tool.clone()).await), "{tool:?}");
    }
    assert_eq!(questions(&setup), 4 + 4);
    assert!(setup
        .window
        .offers
        .lock()
        .unwrap()
        .iter()
        .all(|offer| *offer == Offer::Once));
}

#[tokio::test]
async fn a_rule_written_by_hand_for_enter_allows_nothing() {
    let setup = setup();
    run_on(&setup);
    let store = Store::open(setup.directory.path()).unwrap();
    for name in ["send_enter", "write_text"] {
        let id = Store::new_id().unwrap();
        store
            .put(RULE_KIND, &id, &serde_json::json!({"tool": name}))
            .unwrap();
    }
    says(&setup, Verdict::Refuse);

    assert!(setup.gate.rules().is_empty());
    for tool in [enter(1), control_text(1)] {
        let answer = call(&setup, tool.clone()).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{tool:?}");
    }
    assert_eq!(questions(&setup), 2);
    assert!(carried(&setup).is_empty());
}

#[tokio::test]
async fn a_permission_for_a_pane_or_a_rule_for_a_tool_never_lets_a_link_to_an_unknown_host_through()
{
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::ForPane);
    assert!(is_done(&call(&setup, lasting(1)).await));
    says(&setup, Verdict::Always);
    assert!(is_done(&call(&setup, lasting(2)).await));
    let store = Store::open(setup.directory.path()).unwrap();
    for name in ["open_link", "open_reference"] {
        let id = Store::new_id().unwrap();
        store
            .put(RULE_KIND, &id, &serde_json::json!({"tool": name}))
            .unwrap();
    }
    assert_eq!(setup.gate.rules().len(), 1);
    let before = questions(&setup);

    says(&setup, Verdict::Refuse);
    let answer = call(&setup, link("https://unknown.example.com/a")).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(questions(&setup), before + 1);
    assert!(!carried(&setup).contains(&link("https://unknown.example.com/a")));
}

// The tool that names a pane (`docs/SPEC.md`, "Werkzeug für Pane-Namen").

fn name(pane: u64, name: &str) -> Tool {
    Tool::NamePane {
        pane,
        name: name.to_owned(),
    }
}

/// The question the window was shown last.
fn last_question(setup: &Setup) -> Confirmation {
    setup
        .window
        .questions
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("a question")
}

#[tokio::test]
async fn naming_a_pane_needs_level_four_and_nothing_is_asked_below_it() {
    let setup = setup();
    assert_eq!(name(1, "build").level(), Level::Run);
    for lower in [Level::Read, Level::Navigate, Level::Write] {
        setup.gate.set_settings_unticketed(AccessSettings {
            enabled: true,
            levels: Levels {
                read: lower >= Level::Read,
                navigate: lower >= Level::Navigate,
                write: lower >= Level::Write,
                run: false,
            },
        });
        let answer = call(&setup, name(1, "build")).await;
        assert_eq!(code_of(&answer), RefusalCode::Level, "{lower:?}");
    }
    assert_eq!(questions(&setup), 0);
    assert!(carried(&setup).is_empty());
}

#[tokio::test]
async fn naming_a_pane_offers_once_and_no_and_is_carried_out_only_on_the_users_yes() {
    let setup = setup();
    run_on(&setup);
    let tool = name(1, "build");
    assert_eq!(mimir_core::access::offer_for(&tool), Offer::Once);
    assert!(mimir_core::access::names_pane(&tool));

    says(&setup, Verdict::Refuse);
    let answer = call(&setup, tool.clone()).await;
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert!(carried(&setup).is_empty());

    says(&setup, Verdict::Once);
    for _ in 0..2 {
        let answer = call(&setup, tool.clone()).await;
        assert!(is_done(&answer), "{answer:?}");
    }
    // Asked every time, and only ever with two answers.
    assert_eq!(questions(&setup), 3);
    assert_eq!(carried(&setup), vec![tool.clone(), tool.clone()]);
    assert!(setup
        .window
        .offers
        .lock()
        .unwrap()
        .iter()
        .all(|offer| *offer == Offer::Once));
    // The question names the pane and the name.
    assert_eq!(last_question(&setup).tool, tool);
}

#[tokio::test]
async fn renaming_a_folder_offers_once_and_no_and_nothing_lasting_covers_it() {
    let setup = setup();
    run_on(&setup);
    let tool = Tool::RenameFolder {
        folder: "fedcba9876543210fedcba9876543210".to_owned(),
        name: "ops".to_owned(),
    };
    assert_eq!(mimir_core::access::offer_for(&tool), Offer::Once);
    assert!(mimir_core::access::names_folder(&tool));
    assert!(mimir_core::access::asks_every_time(&tool));
    // No rule can be made for it, by hand or by an answer.
    assert!(!setup
        .gate
        .add_rule(&Allows::Tool("rename_folder".to_owned())));
    for verdict in [Verdict::Always, Verdict::ForPane] {
        says(&setup, verdict);
        let answer = call(&setup, tool.clone()).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{verdict:?}");
    }
    assert!(setup.gate.rules().is_empty());
    says(&setup, Verdict::Once);
    assert!(is_done(&call(&setup, tool.clone()).await));
    assert_eq!(questions(&setup), 3);
    assert_eq!(carried(&setup), vec![tool]);
}

#[tokio::test]
async fn a_window_that_answers_more_than_once_or_no_is_not_believed_and_nothing_stays() {
    let setup = setup();
    run_on(&setup);
    for verdict in [Verdict::Always, Verdict::ForPane] {
        says(&setup, verdict);
        let answer = call(&setup, name(1, "build")).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{verdict:?}");
    }
    assert!(carried(&setup).is_empty());
    assert!(setup.gate.rules().is_empty());
    // Nothing was kept for the pane: the next call is asked again.
    says(&setup, Verdict::Refuse);
    let answer = call(&setup, name(1, "build")).await;
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(questions(&setup), 3);
}

#[tokio::test]
async fn no_rule_in_the_file_and_no_permission_for_the_pane_covers_naming() {
    let setup = setup();
    run_on(&setup);
    let store = Store::open(setup.directory.path()).unwrap();
    let id = Store::new_id().unwrap();
    store
        .put(RULE_KIND, &id, &serde_json::json!({"tool": "name_pane"}))
        .unwrap();
    // The hand-made rule is dropped for itself and allows nothing.
    assert!(setup.gate.rules().is_empty());
    assert!(!setup.gate.add_rule(&Allows::Tool("name_pane".to_owned())));
    // A permission for the pane of another tool does not reach it either.
    says(&setup, Verdict::ForPane);
    let close = Tool::ClosePane { pane: 1 };
    assert!(is_done(&call(&setup, close).await));
    says(&setup, Verdict::Refuse);
    let answer = call(&setup, name(1, "build")).await;
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(questions(&setup), 2);
    // And the developer mode with its switch SSH lets nothing through.
    setup
        .gate
        .set_developer_unticketed(mimir_core::access::DeveloperMode {
            on: true,
            ssh: true,
            off_at_start: false,
        });
    let answer = call(&setup, name(1, "build")).await;
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(questions(&setup), 3);
    assert_eq!(carried(&setup), vec![Tool::ClosePane { pane: 1 }]);
}

#[tokio::test]
async fn naming_an_isolated_pane_is_refused_like_naming_a_missing_one_before_any_question() {
    let setup = setup();
    run_on(&setup);
    setup.gate.set_isolated_unticketed(1, true);

    let isolated = call(&setup, name(1, "build")).await;
    let missing = call(&setup, name(9, "build")).await;
    // Also with a name that is wrong in itself.
    let long = "x".repeat(65);
    let isolated_long = call(&setup, name(1, &long)).await;
    let missing_long = call(&setup, name(9, &long)).await;

    for answer in [&isolated, &missing, &isolated_long, &missing_long] {
        assert_eq!(code_of(answer), RefusalCode::UnknownPane);
        assert_eq!(message_of(answer), message_of(&missing));
    }
    assert_eq!(questions(&setup), 0);
    assert!(carried(&setup).is_empty());
}

#[tokio::test]
async fn the_name_is_cleaned_before_the_question_and_a_long_one_is_refused() {
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::Once);

    // Control, invisible and direction characters fall away, and space at
    // the edges; what is asked is what is carried out.
    let answer = call(&setup, name(1, "  db\u{202e}-prod\u{200b}\u{1b}[31m \n")).await;
    assert!(is_done(&answer), "{answer:?}");
    assert_eq!(last_question(&setup).tool, name(1, "db-prod[31m"));
    assert_eq!(carried(&setup), vec![name(1, "db-prod[31m")]);

    // An empty name, or one of nothing but such characters, takes the name
    // away.
    let answer = call(&setup, name(1, " \u{200b}\t")).await;
    assert!(is_done(&answer), "{answer:?}");
    assert_eq!(carried(&setup).last(), Some(&name(1, "")));

    // 64 characters are a name; 65 are refused, not cut, before anybody is
    // asked. Dropped characters do not count.
    let longest = "ä".repeat(64);
    let answer = call(&setup, name(1, &format!("{longest}\u{200b}"))).await;
    assert!(is_done(&answer), "{answer:?}");
    assert_eq!(carried(&setup).last(), Some(&name(1, &longest)));
    let asked = questions(&setup);
    let answer = call(&setup, name(1, &format!("{longest}x"))).await;
    assert_eq!(code_of(&answer), RefusalCode::Invalid);
    assert!(message_of(&answer).contains("64"), "{answer:?}");
    assert_eq!(questions(&setup), asked);
    assert_eq!(carried(&setup).len(), 3);
}

#[tokio::test]
async fn the_log_names_the_tool_and_the_pane_and_not_the_name() {
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::Once);

    let answer = call(&setup, name(2, "secret-project-x")).await;
    assert!(is_done(&answer));

    let logged = entries(&setup);
    assert_eq!(logged.len(), 2);
    for entry in &logged {
        assert_eq!(entry.tool, "name_pane");
        assert_eq!(entry.pane, Some(2));
        assert_eq!(entry.level, Some(4));
        assert_eq!(entry.allowed_by, None);
        assert!(
            !format!("{entry:?}").contains("secret-project-x"),
            "{entry:?}"
        );
    }
    assert_eq!(logged[0].outcome, AuditOutcome::Allowed);
    assert_eq!(logged[1].outcome, AuditOutcome::Done);
}

#[tokio::test]
async fn a_pane_opened_with_a_name_is_asked_nothing_more_and_the_name_is_cleaned() {
    let setup = setup();
    // Navigating only: what opening a pane needs.
    let open = |name: &str| Tool::OpenPane {
        beside: Some(1),
        side: None,
        name: Some(name.to_owned()),
    };

    let answer = call(&setup, open(" logs\u{202e} ")).await;
    // The window of these tests says done to every call.
    assert_eq!(code_of(&answer), RefusalCode::Busy, "{answer:?}");
    assert_eq!(questions(&setup), 0);
    assert_eq!(
        carried(&setup),
        vec![Tool::OpenPane {
            beside: Some(1),
            side: None,
            name: Some("logs".to_owned()),
        }]
    );

    // Nothing left of it is no name.
    let _ = call(&setup, open("\u{200b} ")).await;
    assert_eq!(
        carried(&setup).last(),
        Some(&Tool::OpenPane {
            beside: Some(1),
            side: None,
            name: None,
        })
    );

    // Too long is refused before the window hears of it.
    let answer = call(&setup, open(&"y".repeat(65))).await;
    assert_eq!(code_of(&answer), RefusalCode::Invalid);
    assert_eq!(carried(&setup).len(), 2);
    assert_eq!(questions(&setup), 0);
}

// A name given when a pane is opened on a host (owner, 21 December 2026:
// "nur ... mit Bestätigung und bei Erstellung der Pane").

const A_PROFILE: &str = "0123456789abcdef0123456789abcdef";
const A_SESSION: &str = "mimir-01234567-0123456789ab";

fn connect_named(name: Option<&str>) -> Tool {
    Tool::ConnectProfile {
        profile: A_PROFILE.to_owned(),
        name: name.map(str::to_owned),
    }
}

fn open_session_named(name: Option<&str>) -> Tool {
    Tool::OpenHostSession {
        profile: A_PROFILE.to_owned(),
        session: A_SESSION.to_owned(),
        name: name.map(str::to_owned),
    }
}

#[tokio::test]
async fn a_pane_opened_on_a_host_with_a_name_is_asked_about_once_with_the_name_as_it_will_stand() {
    let tools: [fn(Option<&str>) -> Tool; 2] = [connect_named, open_session_named];
    for named in tools {
        let setup = setup();
        run_on(&setup);
        says(&setup, Verdict::Once);

        let _ = call(&setup, named(Some(" prod-db\u{202e}\u{200b} \n"))).await;

        // One question, the one these tools ask every time, with the name
        // cleaned as the pane will carry it; what is asked is what is
        // carried out.
        assert_eq!(questions(&setup), 1);
        assert_eq!(last_question(&setup).tool, named(Some("prod-db")));
        assert_eq!(carried(&setup), vec![named(Some("prod-db"))]);
        // Still once and no, as for every call that reaches a host.
        assert_eq!(
            *setup.window.offers.lock().unwrap(),
            vec![Offer::Once],
            "{:?}",
            named(None)
        );

        // Nothing left of a name is no name.
        let _ = call(&setup, named(Some("\u{200b} \t"))).await;
        assert_eq!(carried(&setup).last(), Some(&named(None)));
        assert_eq!(questions(&setup), 2);

        // Too long is refused before anybody is asked or anything opens.
        let answer = call(&setup, named(Some(&"y".repeat(65)))).await;
        assert_eq!(code_of(&answer), RefusalCode::Invalid);
        assert!(message_of(&answer).contains("64"), "{answer:?}");
        assert_eq!(questions(&setup), 2);
        assert_eq!(carried(&setup).len(), 2);

        // A no is a no for the pane and for its name.
        says(&setup, Verdict::Refuse);
        let answer = call(&setup, named(Some("prod-db"))).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
        assert_eq!(carried(&setup).len(), 2);
    }
}

#[tokio::test]
async fn the_developer_mode_opens_a_named_pane_on_a_host_with_the_cleaned_name_and_no_question() {
    let setup = setup();
    run_on(&setup);
    setup
        .gate
        .set_developer_unticketed(mimir_core::access::DeveloperMode {
            on: true,
            ssh: true,
            off_at_start: false,
        });

    let _ = call(&setup, connect_named(Some("db\u{1b}[31m"))).await;
    let _ = call(&setup, open_session_named(Some(" logs "))).await;

    // The name goes the way the pane goes: at creation, cleaned like any
    // other, and the mode lets nothing else through.
    assert_eq!(questions(&setup), 0);
    assert_eq!(
        carried(&setup),
        vec![
            connect_named(Some("db[31m")),
            open_session_named(Some("logs"))
        ]
    );
}

#[tokio::test]
async fn the_log_says_that_a_name_was_given_at_creation_and_never_the_name() {
    let setup = setup();
    run_on(&setup);
    says(&setup, Verdict::Once);
    let open = |name: Option<&str>| Tool::OpenPane {
        beside: None,
        side: None,
        name: name.map(str::to_owned),
    };

    for tool in [
        connect_named(Some("secret-project-x")),
        open_session_named(Some("secret-project-x")),
        open(Some("secret-project-x")),
    ] {
        let before = entries(&setup).len();
        let _ = call(&setup, tool.clone()).await;
        let logged = &entries(&setup)[before..];
        assert!(!logged.is_empty(), "{tool:?}");
        for entry in logged {
            assert_eq!(entry.tool, tool.name());
            assert!(entry.named, "{entry:?}");
            assert!(
                !format!("{entry:?}").contains("secret-project-x"),
                "{entry:?}"
            );
        }
    }

    // Without a name, or with one of which nothing is left, it says none.
    for tool in [
        connect_named(None),
        open_session_named(Some("\u{200b}")),
        open(None),
        Tool::FocusPane { pane: 1 },
    ] {
        let before = entries(&setup).len();
        let _ = call(&setup, tool.clone()).await;
        let logged = &entries(&setup)[before..];
        assert!(!logged.is_empty(), "{tool:?}");
        assert!(logged.iter().all(|entry| !entry.named), "{logged:?}");
    }

    // A name refused for its length was given to nothing.
    let before = entries(&setup).len();
    let _ = call(&setup, connect_named(Some(&"z".repeat(65)))).await;
    let logged = &entries(&setup)[before..];
    assert_eq!(logged.len(), 1);
    assert!(!logged[0].named);
    assert_eq!(
        logged[0].outcome,
        AuditOutcome::Refused(RefusalCode::Invalid)
    );
}
