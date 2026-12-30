//! The standing approvals at rest (`docs/SPEC.md`, "Freigaben ruhen lassen
//! löscht nichts"; `docs/VORLAGEN-BAUPLAN.md`, V3): while they rest nothing the
//! user allowed for good lets a call through, whatever kind it is, a question
//! gives nothing that lasts, and nothing of it is deleted.

mod takings;

use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, Allows, Approval, Carried, ClientInfo, Confirmation, DeveloperMode, Executor,
    Gate, Offer, PaneSession, PaneSite, Refusal, Reply, Role, Service, Shown, Verdict, Void,
    VoidReason,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditOutcome, AuditSink};
use mimir_core::limits::MachineItem;
use mimir_core::seal::{MemorySeals, Seals};
use mimir_core::sets::REVIEW;
use mimir_core::store::Store;
use mimir_proto::control::{Levels, PaneInfo, ServerMessage, Tool};
use takings::words;

const STANDING: MachineItem = MachineItem::Standing;

type Step = Box<dyn FnOnce() + Send>;

/// Takes every entry, and does something once when a call is let through: the
/// moment between the judgement and the carrying out.
#[derive(Default)]
struct Log {
    when_let_through: Mutex<Option<Step>>,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        if entry.role == "mcp" && matches!(entry.outcome, AuditOutcome::Allowed) {
            let step = self.when_let_through.lock().unwrap().take();
            if let Some(step) = step {
                step();
            }
        }
        Ok(())
    }
}

/// Panes 1 and 2, whose shells wait. The user answers what the test says.
struct Window {
    answer: Mutex<Verdict>,
    asked: Mutex<Vec<(Confirmation, Offer)>>,
    carried_out: Mutex<Vec<Tool>>,
    /// What happens while the question stands, before it is answered.
    while_asked: Mutex<Option<Step>>,
    /// Why an answer that said more was a yes to one call.
    told: Mutex<Vec<VoidReason>>,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let pane = |pane| PaneInfo {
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
        };
        Box::pin(async move { Ok(vec![pane(1), pane(2)]) })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        self.carried_out.lock().unwrap().push(tool);
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }

    fn ask_user(&self, question: Confirmation, offer: Offer, _: Shown) -> Reply<'_, Verdict> {
        self.asked.lock().unwrap().push((question, offer));
        let step = self.while_asked.lock().unwrap().take();
        if let Some(step) = step {
            step();
        }
        let answer = *self.answer.lock().unwrap();
        Box::pin(async move { answer })
    }

    fn no_more_than_once(&self, why: Void) -> Reply<'_, ()> {
        self.told.lock().unwrap().push(why.reason);
        Box::pin(async {})
    }

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { Some(true) })
    }
}

struct Setup {
    gate: Arc<Gate>,
    window: Arc<Window>,
    log: Arc<Log>,
    place: Arc<MemorySeals>,
    directory: tempfile::TempDir,
}

/// A window over this vault and this directory, with every level on.
fn window_over(
    place: &Arc<MemorySeals>,
    directory: &std::path::Path,
) -> (Gate, Arc<Window>, Arc<Log>) {
    let window = Arc::new(Window {
        answer: Mutex::new(Verdict::Refuse),
        asked: Mutex::default(),
        carried_out: Mutex::default(),
        while_asked: Mutex::default(),
        told: Mutex::default(),
    });
    let log = Arc::new(Log::default());
    let gate = Gate::with_clock(window.clone(), log.clone(), || 1_000_000);
    gate.use_seals(Seals::new(place.clone()));
    let store = Arc::new(Store::open(directory).unwrap());
    gate.use_store(store, directory.to_owned());
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    gate.set_pane_session(
        1,
        PaneSession {
            profile: None,
            session: "pane-1".to_owned(),
            created: 1_700_000_000,
        },
    );
    (gate, window, log)
}

fn setup() -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let place = MemorySeals::open();
    let (gate, window, log) = window_over(&place, directory.path());
    gate.settle_seals();
    Setup {
        gate: Arc::new(gate),
        window,
        log,
        place,
        directory,
    }
}

fn command(text: &str) -> Tool {
    Tool::RunCommand {
        pane: 1,
        command: text.to_owned(),
    }
}

fn close() -> Tool {
    Tool::ClosePane { pane: 1 }
}

fn link() -> Tool {
    Tool::OpenLink {
        url: "https://docs.example/a".to_owned(),
    }
}

impl Setup {
    async fn call(&self, tool: Tool) -> ServerMessage {
        let client = ClientInfo {
            role: Role::Mcp,
            name: "test".to_owned(),
        };
        self.gate.call(&client, 1, tool).await
    }

    fn answers(&self, verdict: Verdict) {
        *self.window.answer.lock().unwrap() = verdict;
    }

    fn asked(&self) -> usize {
        self.window.asked.lock().unwrap().len()
    }

    /// Whether the call is carried out and nobody was asked.
    async fn runs_unasked(&self, tool: Tool) -> bool {
        let asked = self.asked();
        let answer = self.call(tool).await;
        let done = matches!(answer, ServerMessage::Done { .. });
        assert!(done || self.asked() > asked, "refused unasked: {answer:?}");
        done && self.asked() == asked
    }

    fn rest(&self) {
        self.gate.take_on_machine(&[STANDING]);
    }

    fn count_again(&self) -> bool {
        let clicked = self.gate.clicked();
        self.gate.give_on_machine_unticketed(&[STANDING], clicked)
    }
}

/// Each kind of approval by itself, with a call it covers. Fails for a kind
/// that is asked beside the one look at the register.
#[tokio::test]
async fn while_they_rest_no_kind_of_approval_lets_a_call_through() {
    type Give = fn(&Setup);
    let kinds: [(&str, Give, Tool); 6] = [
        (
            "a tool",
            |setup| assert!(setup.gate.add_rule(&Allows::Tool("close_pane".to_owned()))),
            close(),
        ),
        (
            "a beginning",
            |setup| assert!(setup.gate.add_rule(&Allows::Command(words("git status")))),
            command("git status"),
        ),
        (
            "a host",
            |setup| assert!(setup.gate.allow_open_host("docs.example")),
            link(),
        ),
        (
            "the set that comes with Mimir",
            |setup| assert!(setup.gate.set_pane_set_unticketed(1, REVIEW, true)),
            command("ls"),
        ),
        (
            "a set of the user's",
            |setup| {
                let gate = &setup.gate;
                let set = gate.add_set(gate.clicked(), "Mine").expect("a set");
                assert!(gate.add_set_rule(&set, &words("make check")));
                assert!(gate.set_pane_set_unticketed(1, &set, true));
            },
            command("make check"),
        ),
        (
            "simple commands",
            |setup| {
                let gate = &setup.gate;
                assert!(gate.set_simple_commands_unticketed(1, PaneSite::Local, true));
            },
            command("git log"),
        ),
    ];
    for (kind, give, tool) in kinds {
        let setup = setup();
        assert!(!setup.runs_unasked(tool.clone()).await, "{kind}: not yet");
        give(&setup);
        assert!(setup.runs_unasked(tool.clone()).await, "{kind}: given");
        setup.rest();
        assert!(!setup.runs_unasked(tool.clone()).await, "{kind}: rests");
        assert!(setup.count_again());
        assert!(setup.runs_unasked(tool).await, "{kind}: counts again");
    }
}

/// "For this pane" lives in the run. Fails if it is looked up beside the rest.
#[tokio::test]
async fn what_was_allowed_for_a_pane_rests_and_comes_back_with_the_others() {
    let setup = setup();
    setup.answers(Verdict::ForPane);
    setup.call(close()).await;
    assert!(setup.runs_unasked(close()).await);
    setup.rest();
    setup.answers(Verdict::Refuse);
    assert!(!setup.runs_unasked(close()).await);
    assert_eq!(setup.gate.pane_permissions().len(), 1, "it is still listed");
    assert!(setup.count_again());
    // Given back without the ticket the permission is nobody's word: only the
    // yes that listed it has it count again (`presets_applied.rs`).
    assert!(!setup.runs_unasked(close()).await);
}

/// Another window has them rest and count again. Fails if the count is not
/// compared: nobody listed the permission in that window.
#[tokio::test]
async fn an_allowance_for_a_pane_ends_when_another_window_had_them_rest() {
    let setup = setup();
    setup.answers(Verdict::ForPane);
    setup.call(close()).await;
    assert!(setup.runs_unasked(close()).await);

    let place = setup.place.another_window();
    place.unlock();
    let (there, _, _) = window_over(&place, setup.directory.path());
    there.take_on_machine(&[STANDING]);
    assert!(there.give_on_machine_unticketed(&[STANDING], there.clicked()));

    setup.answers(Verdict::Refuse);
    assert!(!setup.runs_unasked(close()).await);
    assert!(setup.gate.pane_permissions().is_empty(), "and is not shown");
}

/// Fails if the look is taken only once, before the log is written.
#[tokio::test]
async fn an_approval_that_rests_before_the_call_is_carried_out_stops_it() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Command(words("git status"))));
    let gate = setup.gate.clone();
    *setup.log.when_let_through.lock().unwrap() = Some(Box::new(move || {
        gate.take_on_machine(&[STANDING]);
    }));
    let answer = setup.call(command("git status")).await;
    assert!(
        matches!(answer, ServerMessage::Refused { .. }),
        "{answer:?}"
    );
    assert!(setup.window.carried_out.lock().unwrap().is_empty());
    assert_eq!(setup.asked(), 0);
}

/// The window sends "always" all the same. Fails if the question offers more
/// than once, or if anything is kept.
#[tokio::test]
async fn a_question_offers_once_and_no_and_keeps_nothing() {
    let setup = setup();
    setup.rest();
    let before = setup.gate.standing_list();
    for (verdict, tool) in [
        (Verdict::CommandAlways(2), command("git status")),
        (Verdict::CommandForPane(1), command("git log")),
        (Verdict::Always, close()),
        (Verdict::ForPane, close()),
        (Verdict::Always, link()),
    ] {
        setup.answers(verdict);
        let answer = setup.call(tool).await;
        assert!(
            matches!(answer, ServerMessage::Done { .. }),
            "{verdict:?}: a yes to this call"
        );
    }
    for (question, offer) in setup.window.asked.lock().unwrap().iter() {
        assert_eq!(*offer, Offer::Once);
        let check = question.check.as_ref();
        assert!(check.is_none_or(|check| check.words.is_empty() && check.sets.is_empty()));
    }
    assert_eq!(setup.gate.standing_list(), before);
    assert!(setup.count_again());
    assert!(setup.gate.rules().is_empty());
    assert!(setup.gate.pane_permissions().is_empty());
}

/// Every file of an entry, as it stands on the disk, but what says that they
/// rest.
fn files(directory: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    for kind in std::fs::read_dir(directory).unwrap() {
        let kind = kind.unwrap().path();
        let name = kind.file_name().unwrap().to_string_lossy().into_owned();
        if !kind.is_dir() || name == mimir_core::seal::BESIDE_KIND {
            continue;
        }
        if name == mimir_core::seal::HELD_KIND {
            continue;
        }
        for file in std::fs::read_dir(kind).unwrap() {
            let file = file.unwrap().path();
            let bytes = std::fs::read(&file).unwrap();
            found.push((file.display().to_string(), bytes));
        }
    }
    found.sort();
    found
}

#[tokio::test]
async fn nothing_is_deleted_or_written_by_letting_them_rest() {
    let setup = setup();
    takings::give_everything(&setup.gate);
    let before = files(setup.directory.path());
    assert!(before.len() > 3);
    setup.rest();
    assert_eq!(files(setup.directory.path()), before);
    assert!(setup.count_again());
    assert_eq!(files(setup.directory.path()), before);
}

/// The developer mode has its own switch. Fails if it is taken for an approval.
#[tokio::test]
async fn the_developer_mode_is_no_standing_approval() {
    let setup = setup();
    assert!(setup.gate.set_developer_unticketed(DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: true,
    }));
    setup.rest();
    assert!(setup.gate.developer().ssh_free());
}

/// What a client is told is what holds. Fails if it hears of a pane without
/// questions while everything asks.
#[tokio::test]
async fn a_client_is_told_of_no_approval_while_they_rest() {
    let setup = setup();
    assert!(setup.gate.set_pane_set_unticketed(1, REVIEW, true));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    let told = |answer: ServerMessage| match answer {
        ServerMessage::PaneRights { panes, .. } => panes
            .iter()
            .filter(|pane| pane.simple_commands_unasked || !pane.approval_sets.is_empty())
            .count(),
        other => panic!("{other:?}"),
    };
    assert_eq!(told(setup.call(Tool::ListPaneRights {}).await), 1);
    setup.rest();
    assert_eq!(told(setup.call(Tool::ListPaneRights {}).await), 0);
    let ServerMessage::Access {
        simple_commands_unasked,
        ..
    } = setup.call(Tool::CurrentAccess {}).await
    else {
        panic!("no answer");
    };
    assert!(simple_commands_unasked.is_empty());
    // The window still shows what the user chose.
    assert!(setup.gate.simple_commands_unasked(1));
}

/// The list the yes is about names each approval that would count again, and
/// says something else once one word of a set is another.
#[tokio::test]
async fn the_list_of_what_comes_back_names_all_of_it() {
    let setup = setup();
    let given = takings::give_everything(&setup.gate);
    setup.rest();
    let list = setup.gate.standing_list();
    let has = |wanted: fn(&Approval) -> bool| list.all().iter().any(wanted);
    assert!(has(|one| matches!(one, Approval::Rule(_))));
    assert!(has(
        |one| matches!(one, Approval::Set(set) if set.set.rules.len() == 2)
    ));
    assert!(has(|one| matches!(one, Approval::SetsInSession { .. })));
    assert!(has(|one| matches!(one, Approval::UnaskedInSession { .. })));
    assert_eq!(list.counts(), (1, 1, 1));

    assert!(setup.gate.add_set_rule(&given.set, &words("git log")));
    assert_ne!(setup.gate.standing_list(), list);
}

/// Says it to the call, and answers with why no more than this call came of it.
async fn said_of(setup: &Setup, verdict: Verdict, tool: Tool, step: Step) -> Vec<VoidReason> {
    setup.answers(verdict);
    *setup.window.while_asked.lock().unwrap() = Some(step);
    let before = setup.window.carried_out.lock().unwrap().len();
    let answer = setup.call(tool).await;
    assert!(
        matches!(answer, ServerMessage::Done { .. }),
        "{verdict:?}: a yes to this call all the same: {answer:?}"
    );
    assert_eq!(setup.window.carried_out.lock().unwrap().len(), before + 1);
    std::mem::take(&mut *setup.window.told.lock().unwrap())
}

/// An answer that says more than "once" and comes to nothing beyond the call is
/// told, with the reason (`docs/SPEC.md`, "Jede Ursache hat ihre eigene
/// Meldung"). Before, only the next question showed it. Fails for an answer
/// whose failure `Gate::keep` swallows, and if one that counts is told of.
#[tokio::test]
async fn an_answer_for_good_that_comes_to_nothing_is_told_with_its_reason() {
    let lasting = || {
        [
            (Verdict::CommandAlways(2), command("git status")),
            (Verdict::CommandForPane(1), command("git log")),
            (Verdict::Always, close()),
            (Verdict::ForPane, close()),
            (Verdict::Always, link()),
        ]
    };
    for (verdict, tool) in lasting() {
        let nothing: Step = Box::new(|| {});
        let told = said_of(&setup(), verdict, tool, nothing).await;
        assert!(told.is_empty(), "{verdict:?} counts: {told:?}");
    }
    // The user has the approvals rest while the question stands.
    for (verdict, tool) in lasting() {
        let setup = setup();
        let gate = Arc::clone(&setup.gate);
        let rest: Step = Box::new(move || {
            gate.take_on_machine(&[STANDING]);
        });
        let told = said_of(&setup, verdict, tool.clone(), rest).await;
        assert_eq!(told, [VoidReason::TakenHere], "{verdict:?}");
        assert!(setup.count_again());
        assert!(!setup.runs_unasked(tool).await, "{verdict:?} gave nothing");
    }
    // A rule needs the seal of the vault, and that is locked meanwhile.
    for (verdict, tool) in [
        (Verdict::CommandAlways(2), command("git status")),
        (Verdict::Always, close()),
        (Verdict::Always, link()),
    ] {
        let setup = setup();
        let place = Arc::clone(&setup.place);
        let lock: Step = Box::new(move || place.lock());
        let told = said_of(&setup, verdict, tool, lock).await;
        assert_eq!(told, [VoidReason::VaultLocked], "{verdict:?}");
        assert!(setup.gate.rules().is_empty());
    }
    // The vault takes no write.
    let full = setup();
    let place = Arc::clone(&full.place);
    let refuse: Step = Box::new(move || place.set_refuse_writes(true));
    let told = said_of(&full, Verdict::Always, close(), refuse).await;
    assert_eq!(told, [VoidReason::SealNotMade]);

    // "Once" says no more than it is.
    let once = setup();
    let gate = Arc::clone(&once.gate);
    let rest: Step = Box::new(move || {
        gate.take_on_machine(&[STANDING]);
    });
    assert!(said_of(&once, Verdict::Once, close(), rest)
        .await
        .is_empty());
}
