//! Whatever the user takes away after a yes is the later word
//! (`docs/SPEC.md`, "Was du nach dem Ja wegnimmst, gilt"; findings M2 and M3
//! of the review of 26 December 2026): every way of taking away counts, and
//! every way of giving looks, also where nothing is kept on disk.
//!
//! The no comes while the log writes the entry of what is given: the sink of
//! these tests does it there, so nothing depends on threads or time.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, AnswerWay, Begun, Carried, ClientInfo, Confirmation, DeveloperMode,
    DeveloperSwitch, Executor, Gate, Offer, PaneSite, Refusal, Reply, Role, Service, Ticket,
    UserChange, Verdict, Widening, AUTO_OFF, AUTO_ON, WIDENING_REST_MS,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels, PaneInfo, ServerMessage, Tool};

type Step = Box<dyn FnOnce() + Send>;

/// Takes every entry; with the first one that says `at`, does the step.
#[derive(Default)]
struct Log {
    step: Mutex<Option<(&'static str, Step)>>,
    said: Mutex<Vec<&'static str>>,
    fails: Mutex<Option<&'static str>>,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        if *self.fails.lock().unwrap() == Some(entry.tool) {
            return Err(AuditError);
        }
        self.said.lock().unwrap().push(entry.tool);
        let step = {
            let mut waiting = self.step.lock().unwrap();
            let now = waiting.as_ref().is_some_and(|(at, _)| *at == entry.tool);
            now.then(|| waiting.take()).flatten()
        };
        if let Some((_, step)) = step {
            step();
        }
        Ok(())
    }
}

/// A window with pane 1 that answers as the test says, and does a step when
/// it is asked for its panes after a question.
#[derive(Default)]
struct Window {
    answer: Mutex<Option<Verdict>>,
    after: Mutex<Option<Step>>,
    asked: AtomicU64,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        if self.asked.load(Ordering::SeqCst) > 0 {
            if let Some(step) = self.after.lock().unwrap().take() {
                step();
            }
        }
        Box::pin(async {
            Ok(vec![PaneInfo {
                pane: 1,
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
            }])
        })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }

    fn confirm_offer(&self, _question: Confirmation, _offer: Offer) -> Reply<'_, Verdict> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let answer = self.answer.lock().unwrap().unwrap_or(Verdict::Refuse);
        Box::pin(async move { answer })
    }

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { Some(true) })
    }

    fn cursor_line(&self, _pane: u64) -> Reply<'_, Option<String>> {
        Box::pin(async { None })
    }
}

struct Setup {
    gate: Arc<Gate>,
    log: Arc<Log>,
    window: Arc<Window>,
    now: Arc<AtomicU64>,
    tickets: AtomicU64,
    /// The no that came meanwhile, to be finished behind the yes.
    begun: Arc<Mutex<Option<Begun>>>,
}

const HALF: AccessSettings = AccessSettings {
    enabled: true,
    levels: Levels {
        read: true,
        navigate: true,
        write: false,
        run: false,
    },
};
const FULL: AccessSettings = AccessSettings {
    enabled: true,
    levels: Levels {
        read: true,
        navigate: true,
        write: true,
        run: true,
    },
};

fn setup(settings: AccessSettings) -> Setup {
    let log = Arc::new(Log::default());
    let window = Arc::new(Window::default());
    let now = Arc::new(AtomicU64::new(1_766_160_000_000));
    let clock = now.clone();
    let gate = Gate::with_clock(window.clone(), log.clone(), move || {
        clock.load(Ordering::SeqCst)
    });
    gate.set_settings_unticketed(settings);
    Setup {
        gate: Arc::new(gate),
        log,
        window,
        now,
        tickets: AtomicU64::new(0),
        begun: Arc::default(),
    }
}

impl Setup {
    /// The user confirms on the bar whatever this change gives.
    fn confirm(&self, change: &UserChange) {
        for what in self.gate.widenings_of(change) {
            self.confirmed(what);
        }
    }

    fn confirmed(&self, what: Widening) {
        let ticket = Ticket(self.tickets.fetch_add(1, Ordering::SeqCst) + 1);
        assert!(self.gate.ask_to_widen(ticket, what.clone()));
        self.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
        let taken = self.gate.confirm_widening(ticket, AnswerWay::Click);
        assert_eq!(taken, Ok(what));
    }

    /// Carries a confirmed change out, with `no` while its entry `at` is
    /// written.
    fn give(&self, change: UserChange, at: &'static str, no: Option<Step>) -> bool {
        self.confirm(&change);
        *self.log.step.lock().unwrap() = no.map(|no| (at, no));
        let begun = self
            .gate
            .begin_ticketed(change, self.gate.clicked())
            .expect("confirmed");
        let done = self.gate.finish(begun);
        assert!(self.log.step.lock().unwrap().is_none(), "the no came");
        if let Some(no) = self.begun.lock().unwrap().take() {
            self.gate.finish(no);
        }
        done
    }
}

/// A way of taking away, with its name. As in the program it is only begun
/// here: another thread finishes it, after the yes that has the turn.
type No = (&'static str, fn(&Gate) -> Option<Begun>);

/// Every way the user takes something away, none of it about what waits.
fn every_no() -> Vec<No> {
    vec![
        ("the permissions of another pane", |gate| {
            gate.drop_pane_permissions(9);
            None
        }),
        ("leave it as it is, on another bar", |gate| {
            assert!(gate.ask_to_widen(Ticket(90), Widening::IsolationLifted { pane: 9 }));
            gate.withdraw_widening(Ticket(90));
            None
        }),
        ("the clients disconnected", |gate| {
            gate.taken_away();
            None
        }),
        ("another pane isolated", |gate| {
            Some(gate.begin(UserChange::Isolated {
                pane: 9,
                isolated: true,
            }))
        }),
        ("the developer mode switched off", |gate| {
            let off = UserChange::DeveloperSwitch(DeveloperSwitch::Mode, false);
            Some(gate.begin(off))
        }),
        ("auto mode off everywhere", |gate| {
            Some(gate.begin(UserChange::AutoModeAllOff))
        }),
        ("access switched off", |gate| {
            gate.set_settings(AccessSettings {
                enabled: false,
                ..gate.settings()
            });
            None
        }),
    ]
}

fn simple() -> UserChange {
    UserChange::SimpleCommands {
        pane: 1,
        site: PaneSite::Local,
        on: true,
    }
}

/// Before its turn: the yes to a level, and to access that is off already
/// when the user (or a core that failed) switches it off once more. Fails for
/// every way of taking that does not count.
#[test]
fn every_way_of_taking_away_voids_a_yes_that_waits() {
    for (what, no) in every_no() {
        let waits = setup(HALF);
        waits.confirmed(Widening::LevelOn(Level::Run));
        let yes = waits.gate.clicked();
        if let Some(begun) = no(&waits.gate) {
            waits.gate.finish(begun);
        }
        let with_run = AccessSettings {
            levels: Levels {
                run: true,
                ..waits.gate.settings().levels
            },
            ..waits.gate.settings()
        };
        assert!(!waits.gate.set_settings_ticketed(with_run, yes), "{what}");
        assert!(!waits.gate.settings().levels.run, "{what}");
    }
    let off = AccessSettings {
        enabled: false,
        ..HALF
    };
    let waits = setup(off);
    waits.confirmed(Widening::AccessOn);
    let yes = waits.gate.clicked();
    waits.gate.set_settings(off);
    assert!(!waits.gate.set_settings_ticketed(HALF, yes));
    assert!(!waits.gate.settings().enabled);
}

/// While its entry is written, for what lives in memory alone: the session
/// of the pane is not known, or there is no place to keep anything. Fails if
/// one of them goes on without `Gate::gives`.
#[test]
fn a_no_while_the_entry_is_written_holds_for_what_lives_in_memory() {
    let nothing = |_: &Gate| None;
    let nos = every_no()
        .into_iter()
        .chain([("nothing", nothing as fn(&Gate) -> Option<Begun>)]);
    for (what, no) in nos {
        let holds = what == "nothing";
        let step = |setup: &Setup| -> Option<Step> {
            let gate = setup.gate.clone();
            let begun = setup.begun.clone();
            Some(Box::new(move || *begun.lock().unwrap() = no(&gate)))
        };

        let one = setup(FULL);
        let on = one.give(simple(), "simple_commands_on", step(&one));
        assert_eq!(on, holds, "simple commands, {what}");
        assert_eq!(one.gate.simple_commands_unasked(1), holds, "{what}");
        let last = one.log.said.lock().unwrap().last().copied();
        assert_eq!(last == Some("simple_commands_on"), holds, "{what}");

        let one = setup(FULL);
        one.gate.set_pane_level(1, Level::Read);
        let raised = UserChange::PaneLevel {
            pane: 1,
            highest: Level::Write,
        };
        assert_eq!(
            one.give(raised, "pane_level_write", step(&one)),
            holds,
            "a level, {what}"
        );
        let level = if holds { Level::Write } else { Level::Read };
        assert_eq!(one.gate.pane_level(1), level, "{what}");

        let one = setup(FULL);
        let mode = UserChange::DeveloperSwitch(DeveloperSwitch::Mode, true);
        one.give(mode, "developer_mode_on", step(&one));
        assert_eq!(one.gate.developer().on, holds, "developer mode, {what}");

        let one = setup(FULL);
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        one.gate.use_store(store, directory.path().to_owned());
        let set = one
            .gate
            .add_set(one.gate.clicked(), "Review")
            .expect("a set");
        let on = UserChange::PaneSet {
            pane: 1,
            set: set.clone(),
            on: true,
        };
        assert_eq!(
            one.give(on, "approval_set_on", step(&one)),
            holds,
            "a set, {what}"
        );
        let sets = one.gate.pane_sets();
        let is_on = sets.get(&1).is_some_and(|sets| sets.on.contains(&set));
        assert_eq!(is_on, holds, "a set, {what}");
    }
}

/// A raise that could not be kept is none: what this run remembers of the
/// pane stays as strict as it was. Fails if `finish_pane_level` forgets the
/// remembered level whatever came of the write.
#[test]
fn a_raise_the_later_no_voids_leaves_the_level_that_only_this_run_knows() {
    let one = setup(FULL);
    one.gate.set_pane_level(1, Level::Read);
    let raised = UserChange::PaneLevel {
        pane: 1,
        highest: Level::Run,
    };
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let gate = one.gate.clone();
    let place = directory.path().to_owned();
    let done = one.give(
        raised,
        "pane_level_all",
        Some(Box::new(move || {
            gate.use_store(store, place);
            gate.drop_pane_permissions(9);
        })),
    );
    assert!(!done);
    assert_eq!(one.gate.pane_level(1), Level::Read);
}

/// No right without its entry, also where the developer mode lives in memory
/// alone. Fails if it is switched on before the log took the entry.
#[test]
fn a_developer_mode_in_memory_needs_its_entry_in_the_log() {
    let one = setup(FULL);
    *one.log.fails.lock().unwrap() = Some("developer_mode_on");
    let mode = UserChange::DeveloperSwitch(DeveloperSwitch::Mode, true);
    assert!(!one.give(mode, "", None));
    assert!(!one.gate.developer().on);
}

/// The developer mode that no longer goes off at the start gives (finding M5):
/// it needs its ticket, and one ticket is for one thing. Fails if
/// `widenings_of` names the first of several alone.
#[test]
fn every_switch_of_the_developer_mode_that_gives_needs_its_own_ticket() {
    let one = setup(FULL);
    let careful = DeveloperMode {
        off_at_start: true,
        ..DeveloperMode::default()
    };
    let _ = one.gate.set_developer(careful);
    let stays = || UserChange::DeveloperSwitch(DeveloperSwitch::OffAtStart, false);
    assert_eq!(
        one.gate.widenings_of(&stays()),
        [Widening::DeveloperStays],
        "it outlives the start"
    );
    let now = one.gate.clicked();
    assert!(one.gate.begin_ticketed(stays(), now).is_none());
    one.give(stays(), "", None);
    assert!(!one.gate.developer_switches().off_at_start);
    assert!(one
        .log
        .said
        .lock()
        .unwrap()
        .contains(&"developer_stays_confirmed"));

    let _ = one.gate.set_developer(careful);
    let all = || {
        UserChange::Developer(DeveloperMode {
            on: true,
            ssh: true,
            off_at_start: false,
        })
    };
    assert_eq!(
        one.gate.widenings_of(&all()),
        [
            Widening::DeveloperOn,
            Widening::DeveloperSshOn,
            Widening::DeveloperStays
        ]
    );
    one.confirmed(Widening::DeveloperOn);
    let now = one.gate.clicked();
    assert!(one.gate.begin_ticketed(all(), now).is_none());
    assert!(!one.gate.developer_switches().on);
}

/// Finding M3: the user answers "always" or "for this pane", and takes
/// something away before the gate has looked at the call once more. The call
/// runs, the lasting part does not. Fails if `Gate::keep` writes it without
/// the moment of the answer.
#[tokio::test]
async fn an_answer_that_lasts_is_not_kept_after_a_later_no() {
    let close = || Tool::ClosePane { pane: 1 };
    let run = || Tool::RunCommand {
        pane: 1,
        command: "git status".to_owned(),
    };
    for (tool, verdict) in [
        (close(), Verdict::ForPane),
        (close(), Verdict::Always),
        (run(), Verdict::CommandForPane(2)),
        (run(), Verdict::CommandAlways(2)),
    ] {
        for later_no in [true, false] {
            let what = format!("{verdict:?}, a later no: {later_no}");
            let one = setup(FULL);
            let directory = tempfile::tempdir().unwrap();
            let store = Arc::new(Store::open(directory.path()).unwrap());
            one.gate.use_store(store, directory.path().to_owned());
            *one.window.answer.lock().unwrap() = Some(verdict);
            if later_no {
                let gate = one.gate.clone();
                *one.window.after.lock().unwrap() =
                    Some(Box::new(move || gate.drop_pane_permissions(1)));
            }
            let client = ClientInfo {
                role: Role::Mcp,
                name: "test".to_owned(),
            };
            let answer = one.gate.call(&client, 7, tool.clone()).await;
            assert!(
                !matches!(answer, ServerMessage::Refused { .. }),
                "{what}: the call itself runs: {answer:?}"
            );
            assert!(one.window.after.lock().unwrap().is_none(), "{what}");
            let kept = !one.gate.rules().is_empty() || !one.gate.pane_permissions().is_empty();
            assert_eq!(kept, !later_no, "{what}");
        }
    }
}

/// Finding M4 of the review of `cee393bc`: "all off" with no pane in auto mode
/// yet was no "no" at all, and the yes that waited behind the log went through
/// after it. The same for a vault that is locked meanwhile. Fails if either is
/// not counted, before the yes begins or while its entry is written.
#[test]
fn all_off_voids_a_yes_to_auto_mode_that_still_waits() {
    let on = || UserChange::AutoMode {
        pane: 1,
        site: PaneSite::Local,
        on: true,
    };
    let nos: [No; 2] = [
        ("all off", |gate| {
            Some(gate.begin(UserChange::AutoModeAllOff))
        }),
        ("the vault locked", |gate| {
            gate.vault_was_locked();
            None
        }),
    ];
    for (what, no) in nos {
        // The yes waits for its turn.
        let one = setup(FULL);
        one.confirm(&on());
        let yes = one.gate.clicked();
        let begun = no(&one.gate);
        assert!(one.gate.begin_ticketed(on(), yes).is_none(), "{what}");
        if let Some(begun) = begun {
            one.gate.finish(begun);
        }
        assert!(one.gate.auto_switched().is_empty(), "{what}");

        // It has begun, and the log keeps it waiting.
        let one = setup(FULL);
        let gate = one.gate.clone();
        let begun = one.begun.clone();
        let step: Step = Box::new(move || *begun.lock().unwrap() = no(&gate));
        assert!(!one.give(on(), AUTO_ON, Some(step)), "{what}");
        assert!(one.gate.auto_switched().is_empty(), "{what}");
        let last = one.log.said.lock().unwrap().last().copied();
        assert_eq!(last, Some(AUTO_OFF), "{what}: the log says it is off");
    }
    // Without a no it goes on, so the two above say something.
    let one = setup(FULL);
    assert!(one.give(on(), "", None));
    assert_eq!(one.gate.auto_switched(), [1]);
}
