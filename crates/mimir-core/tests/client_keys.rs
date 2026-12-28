//! A key for every AI client (`docs/SPEC.md`, "Schlüssel je KI-Client";
//! owner's decision of 27 December 2026): who is let in, how far, and that
//! it ends when the user says so.
//!
//! The vault is a place in memory that the test opens and locks; the store
//! is a real one in a directory of its own. `client_keys/` has the rest: where
//! the list is kept, the program that says a key, and all of it through the
//! server.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, AnswerWay, Carried, ClientInfo, ClientNotMade, Confirmation, Executor, Gate,
    Knock, MadeClient, Offer, Peer, Refusal, Reply, Role, Service, Ticket, UserChange, Verdict,
    Widening, CLIENT_HELLOS, PANE_LEVEL_KIND, REFUSED_HELLOS, WIDENING_REST_MS,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditLog, AuditOutcome, AuditSink};
use mimir_core::client_keys::{ClientKey, CLIENT_KIND, MAX_CLIENTS};
use mimir_core::seal::{MemorySeals, Seals};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::control::{
    FolderInfo, HelloKey, Level, Levels, PaneInfo, RecordInfo, RefusalCode, ServerMessage, Tool,
    PROTOCOL,
};
use serde_json::Value;

#[path = "client_keys/kept.rs"]
mod kept;
#[path = "client_keys/over_the_socket.rs"]
mod over_the_socket;
#[path = "client_keys/pinned.rs"]
mod pinned;
#[path = "client_keys/settled.rs"]
mod settled;

const ALL: Levels = Levels {
    read: true,
    navigate: true,
    write: true,
    run: true,
};

#[derive(Default)]
struct Log(Mutex<Vec<AuditEntry>>);

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

type Step = Box<dyn Fn() + Send>;

/// A window with the panes 1 and 2. A question stands until the test ends
/// where `silent`, else the user says yes once.
#[derive(Default)]
struct Window {
    silent: Mutex<bool>,
    /// What happens while a question stands.
    meanwhile: Mutex<Option<Step>>,
    carried: Mutex<Vec<Tool>>,
    /// What a pane shows, and what every text a client can ask for says.
    shows: Mutex<String>,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let shows = self.shows.lock().unwrap().clone();
        let pane = move |pane| PaneInfo {
            pane,
            title: shows.clone(),
            host: String::new(),
            active: false,
            minimized: false,
            zoomed: false,
            name: None,
            agent: None,
            tmux: false,
            folder: None,
            simple_commands_unasked: false,
        };
        Box::pin(async move { Ok(vec![pane(1), pane(2)]) })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        let shows = self.shows.lock().unwrap().clone();
        let carried = match &tool {
            Tool::ReadPane { pane, .. } => Carried::Content {
                pane: *pane,
                text: shows,
                complete: true,
                marker: None,
                blanked: 0,
            },
            Tool::ReadRecord { pane, .. } => Carried::Record {
                pane: *pane,
                entries: vec![RecordInfo {
                    time: 1,
                    event: "UserPromptSubmit".to_owned(),
                    tool: None,
                    subject: Some(shows.clone()),
                    ok: None,
                    duration_ms: None,
                    agent_type: None,
                    verdict: None,
                    rule: None,
                    text: Some(shows),
                    from_host: false,
                }],
                complete: true,
            },
            Tool::ListFolders {} => Carried::Folders(vec![FolderInfo {
                folder: "aa11aa11aa11aa11aa11aa11aa11aa11".to_owned(),
                name: shows,
                panes: vec![1],
            }]),
            _ => Carried::Done,
        };
        self.carried.lock().unwrap().push(tool);
        Box::pin(async move { Ok(carried) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }

    fn confirm_offer(&self, _question: Confirmation, _offer: Offer) -> Reply<'_, Verdict> {
        let silent = *self.silent.lock().unwrap();
        if let Some(meanwhile) = &*self.meanwhile.lock().unwrap() {
            meanwhile();
        }
        Box::pin(async move {
            if silent {
                std::future::pending::<()>().await;
            }
            Verdict::Once
        })
    }
}

/// How the vault of a run stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Vault {
    Open,
    None,
}

struct Setup {
    vault: Vault,
    directory: tempfile::TempDir,
    store: Arc<Store>,
    place: Arc<MemorySeals>,
    gate: Arc<Gate>,
    window: Arc<Window>,
    log: Arc<Log>,
    now: Arc<AtomicU64>,
}

fn setup() -> Setup {
    setup_with(Vault::Open)
}

fn setup_with(vault: Vault) -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let place = match vault {
        Vault::Open => MemorySeals::open(),
        Vault::None => MemorySeals::not_set_up(),
    };
    let window = Arc::new(Window::default());
    let log = Arc::new(Log::default());
    let now = Arc::new(AtomicU64::new(1_766_800_000_000));
    let gate = gate_of(vault, &directory, &store, &place, &window, &log, &now);
    Setup {
        vault,
        directory,
        store,
        place,
        gate,
        window,
        log,
        now,
    }
}

/// A gate as a start of Mimir makes it, with access and every level on.
fn gate_of(
    vault: Vault,
    directory: &tempfile::TempDir,
    store: &Arc<Store>,
    place: &Arc<MemorySeals>,
    window: &Arc<Window>,
    log: &Arc<Log>,
    now: &Arc<AtomicU64>,
) -> Arc<Gate> {
    let clock = now.clone();
    let gate = Gate::with_clock(window.clone(), log.clone(), move || {
        clock.load(Ordering::SeqCst)
    });
    let seals = Seals::new(place.clone());
    if vault == Vault::None {
        seals.load_held(store, false);
    }
    gate.use_seals(seals);
    gate.use_store(store.clone(), directory.path().to_owned());
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: ALL,
    });
    Arc::new(gate)
}

impl Setup {
    /// Mimir ends and starts again: nothing a run kept in memory is left.
    fn restart(&mut self) {
        self.store = Arc::new(Store::open(self.directory.path()).unwrap());
        self.gate = gate_of(
            self.vault,
            &self.directory,
            &self.store,
            &self.place,
            &self.window,
            &self.log,
            &self.now,
        );
    }

    fn makes(&self, name: &str, highest: Level) -> MadeClient {
        self.gate
            .make_client_unticketed(name, highest)
            .expect("the client is made")
    }

    /// A hello with this key from a process nothing is known of.
    async fn hello(
        &self,
        connection: u64,
        key: Option<&HelloKey>,
    ) -> Result<(ClientInfo, ServerMessage), ServerMessage> {
        self.hello_of(connection, key, None, "claude-code").await
    }

    async fn hello_of(
        &self,
        connection: u64,
        key: Option<&HelloKey>,
        peer: Option<&Peer>,
        name: &str,
    ) -> Result<(ClientInfo, ServerMessage), ServerMessage> {
        let knock = Knock {
            connection,
            peer,
            protocol: PROTOCOL,
            role: "mcp",
            name,
            key,
        };
        self.gate.hello_from(&knock).await
    }

    /// Lets this client in on this connection.
    async fn enters(&self, connection: u64, made: &MadeClient) -> ClientInfo {
        let (client, _) = self
            .hello(connection, Some(&made.key.for_hello()))
            .await
            .expect("the client is let in");
        client
    }

    async fn call(&self, connection: u64, tool: Tool) -> ServerMessage {
        let client = ClientInfo {
            role: Role::Mcp,
            name: "laptop".to_owned(),
        };
        self.gate.call_from(connection, &client, 7, tool).await
    }

    async fn code_of(&self, connection: u64, tool: Tool) -> Option<RefusalCode> {
        code(&self.call(connection, tool).await)
    }

    fn entries(&self) -> Vec<AuditEntry> {
        self.log.0.lock().unwrap().clone()
    }

    fn last(&self) -> AuditEntry {
        self.entries().pop().expect("an entry")
    }

    fn on_disk(&self, id: &str) -> Value {
        let entry = self.store.raw_get::<Value>(CLIENT_KIND, id).unwrap();
        entry.and_then(|entry| entry.value).expect("a live entry")
    }

    /// Gives the user's yes to a ticket.
    fn confirmed(&self, ticket: u64, what: Widening) {
        assert!(self.gate.ask_to_widen(Ticket(ticket), what.clone()));
        self.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
        let yes = self.gate.confirm_widening(Ticket(ticket), AnswerWay::Click);
        assert_eq!(yes, Ok(what));
    }

    fn does(&self, change: UserChange) -> bool {
        self.gate.finish(self.gate.begin(change))
    }
}

fn code(answer: &ServerMessage) -> Option<RefusalCode> {
    match answer {
        ServerMessage::Refused { code, .. } => Some(*code),
        _ => None,
    }
}

fn refused<T>(answer: &Result<T, ServerMessage>) -> Option<RefusalCode> {
    answer.as_ref().err().and_then(code)
}

fn other_key() -> HelloKey {
    ClientKey::make().unwrap().for_hello()
}

/// One tool of each level.
fn tools() -> [Tool; 4] {
    [
        Tool::ListPanes {},
        Tool::MinimizePane { pane: 1 },
        Tool::WriteText {
            pane: 1,
            text: "a".to_owned(),
        },
        Tool::ClosePane { pane: 1 },
    ]
}

// ---------------------------------------------------------------------------
// Who is let in.

/// The migration as well: access is on, as it was before there were keys,
/// and nobody gets in. Fails if a hello without a key, or with a wrong one,
/// is admitted, or if a refusal is not in the log.
#[tokio::test]
async fn without_the_key_of_a_client_nobody_is_let_in() {
    let setup = setup();
    assert_eq!(refused(&setup.hello(1, None).await), Some(RefusalCode::Key));
    let made = setup.makes("laptop", Level::Run);
    let almost = {
        let key = made.key.reveal();
        let last = if key.ends_with('0') { '1' } else { '0' };
        HelloKey::new(format!("{}{last}", &key[..key.len() - 1]))
    };
    for key in [
        None,
        Some(other_key()),
        Some(almost),
        Some(HelloKey::new(String::new())),
        Some(HelloKey::new(made.id.clone())),
    ] {
        let before = setup.entries().len();
        assert_eq!(
            refused(&setup.hello(2, key.as_ref()).await),
            Some(RefusalCode::Key),
            "{key:?}"
        );
        assert_eq!(setup.entries().len(), before + 1);
        let entry = setup.last();
        assert_eq!((entry.role, entry.tool), ("mcp", "hello"));
        assert_eq!(entry.outcome, AuditOutcome::Refused(RefusalCode::Key));
    }
}

/// Fails if the client keeps the name it gives itself, or if the welcome
/// promises levels it does not have.
#[tokio::test]
async fn a_client_is_called_what_the_user_called_it() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Navigate);

    let (client, welcome) = setup.hello(1, Some(&made.key.for_hello())).await.unwrap();

    assert_eq!(client.name, "laptop");
    let ServerMessage::Welcome { levels, .. } = welcome else {
        panic!("{welcome:?}");
    };
    let up_to_two = Levels {
        write: false,
        run: false,
        ..ALL
    };
    assert_eq!(levels, up_to_two);
    let entry = setup.last();
    assert_eq!(entry.client, "laptop");
    assert_eq!(entry.outcome, AuditOutcome::Allowed);

    let answer = setup
        .gate
        .call_from(1, &client, 7, Tool::CurrentAccess {})
        .await;
    let ServerMessage::Access { levels, tools, .. } = answer else {
        panic!("{answer:?}");
    };
    assert_eq!(levels, up_to_two);
    let allowed = |name: &str| tools.iter().any(|tool| tool.tool == name && tool.allowed);
    assert!(allowed("minimize_pane") && !allowed("close_pane"));
    assert!(setup.entries()[1..]
        .iter()
        .all(|entry| entry.client == "laptop"));
}

/// Fails if whoever is refused can write the name of a client into the log.
#[tokio::test]
async fn a_refused_hello_never_stands_under_the_name_of_a_client() {
    let setup = setup();
    setup.makes("Laptop", Level::Read);
    let _ = setup.hello_of(1, None, None, "laptop").await;
    assert_eq!(setup.last().client, "unnamed");
    let _ = setup.hello_of(2, None, None, "somebody").await;
    assert_eq!(setup.last().client, "somebody");
}

/// Fails if tries have no limit, if they fill the log, or if they lock out
/// the client that has its key.
#[tokio::test]
async fn tries_have_a_limit_and_never_lock_a_client_out() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Read);
    let wrong = other_key();
    for _ in 0..REFUSED_HELLOS.at_once {
        let answer = setup.hello(1, Some(&wrong)).await;
        assert_eq!(refused(&answer), Some(RefusalCode::Key));
    }
    let before = setup.entries().len();
    for _ in 0..50 {
        let answer = setup.hello(1, Some(&wrong)).await;
        assert_eq!(refused(&answer), Some(RefusalCode::RateLimited));
    }
    assert_eq!(setup.entries().len(), before + 1, "one entry a minute");
    setup.enters(2, &made).await;
    // Time gives one more.
    setup
        .now
        .fetch_add(REFUSED_HELLOS.every_ms, Ordering::SeqCst);
    let answer = setup.hello(3, Some(&wrong)).await;
    assert_eq!(refused(&answer), Some(RefusalCode::Key));
}

/// Finding M2: a connection without a hello is written down, once a minute.
/// On the disk, which took no entry of the role `unknown` before.
#[tokio::test]
async fn a_connection_without_a_hello_is_in_the_log_once_a_minute() {
    let directory = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(&directory.path().join("audit")).unwrap());
    let now = Arc::new(AtomicU64::new(1_766_800_000_000));
    let clock = now.clone();
    let gate = Gate::with_clock(Arc::new(Window::default()), log.clone(), move || {
        clock.load(Ordering::SeqCst)
    });
    for _ in 0..50 {
        gate.no_hello();
    }
    now.fetch_add(60_000, Ordering::SeqCst);
    gate.no_hello();
    let knock = Knock {
        connection: 1,
        peer: None,
        protocol: PROTOCOL,
        role: "nobody",
        name: "x",
        key: None,
    };
    assert!(gate.hello_from(&knock).await.is_err());
    let read = log.recent(100).unwrap();
    assert_eq!(read.damaged, 0);
    let said: Vec<(&str, &str, &str)> = read
        .entries
        .iter()
        .map(|entry| {
            (
                entry.role.as_str(),
                entry.client.as_str(),
                entry.tool.as_str(),
            )
        })
        .collect();
    let silent = ("unknown", "unnamed", "no_hello");
    assert_eq!(said, [silent, silent, ("unknown", "x", "hello")]);
}

/// Finding L3: one client that connects in a loop keeps no other out.
#[tokio::test]
async fn a_client_that_connects_in_a_loop_holds_up_itself_alone() {
    let setup = setup();
    let (one, two) = (
        setup.makes("one", Level::Read),
        setup.makes("two", Level::Read),
    );
    for number in 0..CLIENT_HELLOS.at_once {
        setup.enters(number + 1, &one).await;
    }
    let answer = setup.hello(100, Some(&one.key.for_hello())).await;
    assert_eq!(refused(&answer), Some(RefusalCode::RateLimited));
    setup.enters(101, &two).await;
    let named = format!("client:{}", two.id);
    assert_eq!(setup.last().allowed_by.as_deref(), Some(named.as_str()));
}

/// Fails if a connection the gate let nobody in on may call.
#[tokio::test]
async fn a_call_on_a_connection_nobody_was_let_in_on_is_refused() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Run);
    for tool in tools() {
        assert_eq!(setup.code_of(9, tool).await, Some(RefusalCode::Key));
    }
    setup.enters(9, &made).await;
    assert_eq!(setup.code_of(9, Tool::ListPanes {}).await, None);
    setup.gate.left(9);
    assert_eq!(
        setup.code_of(9, Tool::ListPanes {}).await,
        Some(RefusalCode::Key)
    );
}

// ---------------------------------------------------------------------------
// How far.

/// The strictest of the switches, the client and the pane holds. Fails if
/// one of them is not asked, or if one lifts another.
#[tokio::test]
async fn of_every_level_the_strictest_holds() {
    for clients in Level::ALL {
        for panes in Level::ALL {
            let setup = setup();
            let made = setup.makes("laptop", clients);
            setup.enters(1, &made).await;
            let _ = setup.gate.set_pane_level_unticketed(1, panes);
            assert_eq!(setup.gate.pane_level(1), panes);
            for tool in tools() {
                let level = tool.level();
                let within = level <= clients && (level <= panes || tool.pane().is_none());
                let answer = setup.code_of(1, tool.clone()).await;
                assert_eq!(
                    answer != Some(RefusalCode::Level),
                    within,
                    "{tool:?}, client {clients:?}, pane {panes:?}: {answer:?}"
                );
            }
        }
    }
    let setup = setup();
    let made = setup.makes("laptop", Level::Run);
    setup.enters(1, &made).await;
    let mut settings = setup.gate.settings();
    settings.levels.navigate = false;
    setup.gate.set_settings(settings);
    let answer = setup.code_of(1, Tool::MinimizePane { pane: 1 }).await;
    assert_eq!(answer, Some(RefusalCode::Level));
}

/// What the user restricted in a session holds for a client of level 4 by the
/// register alone: no entry on the disk says it, so taking files away changes
/// nothing.
#[tokio::test]
async fn a_client_of_level_four_is_held_to_what_was_restricted_and_is_gone() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Run);
    setup.enters(1, &made).await;
    setup.gate.settle_seals();
    let shown = UserChange::PanePlace {
        pane: 1,
        profile: None,
        session: "pane-1".to_owned(),
        new: false,
    };
    assert!(setup.does(shown));
    assert!(setup.gate.set_pane_level(1, Level::Read));
    let listing = setup.store.raw_list::<Value>(PANE_LEVEL_KIND).unwrap();
    assert_eq!(listing.live().count(), 0, "the register alone keeps it");

    let answer = setup.code_of(1, Tool::MinimizePane { pane: 1 }).await;
    assert_eq!(answer, Some(RefusalCode::Level));
}

/// Fails if an isolated pane tells itself from one that is not there to a
/// client, whatever its level.
#[tokio::test]
async fn an_isolated_pane_is_closed_to_every_client() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Run);
    setup.enters(1, &made).await;
    setup.gate.set_isolated(1, true);
    for tool in tools().into_iter().skip(1) {
        let answer = setup.code_of(1, tool).await;
        assert_eq!(answer, Some(RefusalCode::UnknownPane));
    }
}

/// Lowering holds from the next call on and needs nobody's yes; raising is
/// refused without its ticket and holds with it.
#[tokio::test]
async fn a_level_is_lowered_at_the_click_and_raised_with_a_ticket() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Navigate);
    setup.enters(1, &made).await;
    let to = |highest| UserChange::ClientLevel {
        client: made.id.clone(),
        highest,
    };
    let minimize = || Tool::MinimizePane { pane: 1 };
    assert_eq!(setup.code_of(1, minimize()).await, None);

    assert!(!setup.does(to(Level::Run)), "without its ticket");
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Navigate);

    assert!(setup.does(to(Level::Read)));
    assert_eq!(setup.last().tool, "ai_client_level");
    assert_eq!(setup.last().level, Some(1));
    let named = format!("client:{}", made.id);
    assert_eq!(setup.last().allowed_by.as_deref(), Some(named.as_str()));
    assert_eq!(setup.code_of(1, minimize()).await, Some(RefusalCode::Level));

    let raised = Widening::ClientLevelRaised {
        client: made.id.clone(),
        highest: Level::Write,
    };
    assert_eq!(
        setup.gate.widening_of(&to(Level::Write)),
        Some(raised.clone())
    );
    setup.confirmed(1, raised);
    let begun = setup
        .gate
        .begin_ticketed(to(Level::Write), setup.gate.clicked())
        .expect("confirmed");
    assert!(setup.gate.finish(begun));
    assert_eq!(setup.code_of(1, minimize()).await, None);
    assert!(setup.gate.ai_clients()[0].counts);
}

/// The user lowers the client while its question stands, then says yes to
/// the question. Fails if the level of the client is not looked at once more
/// right before the call is carried out.
#[tokio::test]
async fn a_level_lowered_while_a_question_stands_holds_against_the_yes() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Run);
    setup.enters(1, &made).await;
    let (gate, id) = (setup.gate.clone(), made.id.clone());
    *setup.window.meanwhile.lock().unwrap() = Some(Box::new(move || {
        let lowered = UserChange::ClientLevel {
            client: id.clone(),
            highest: Level::Write,
        };
        assert!(gate.finish(gate.begin(lowered)));
    }));

    let answer = setup.code_of(1, Tool::ClosePane { pane: 1 }).await;

    assert_eq!(answer, Some(RefusalCode::Level));
    assert!(setup.window.carried.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// The user's yes, and the user's no.

#[tokio::test]
async fn a_client_is_made_only_with_the_ticket_for_exactly_it() {
    let setup = setup();
    let gate = &setup.gate;
    let make = |name: &str, highest| gate.make_client(gate.clicked(), name, highest);
    let what = |name: &str, highest| Widening::ClientMade {
        name: name.to_owned(),
        highest,
    };
    assert_eq!(
        make("laptop", Level::Read),
        Err(ClientNotMade::NotConfirmed)
    );
    setup.confirmed(1, what("laptop", Level::Read));
    assert_eq!(make("laptop", Level::Run), Err(ClientNotMade::NotConfirmed));
    assert_eq!(make("other", Level::Read), Err(ClientNotMade::NotConfirmed));
    let made = make("laptop", Level::Read).expect("confirmed");
    setup.enters(1, &made).await;
    // Once.
    setup.confirmed(2, what("second", Level::Read));
    assert!(make("second", Level::Read).is_ok());
    assert_eq!(
        make("second", Level::Read),
        Err(ClientNotMade::NotConfirmed)
    );
    // What was taken away after the yes is the later word.
    setup.confirmed(3, what("third", Level::Read));
    let yes = gate.clicked();
    gate.taken_away();
    assert_eq!(
        gate.make_client(yes, "third", Level::Read),
        Err(ClientNotMade::NotConfirmed)
    );
    assert_eq!(gate.ai_clients().len(), 2);
}

#[test]
fn names_are_the_users_and_unique_and_there_is_an_end_to_them() {
    let setup = setup();
    let gate = &setup.gate;
    setup.makes("laptop", Level::Read);
    for none in ["Laptop", "", "a\nb", "mimir", "window"] {
        assert!(gate.make_client_unticketed(none, Level::Read).is_none());
    }
    for number in 1..MAX_CLIENTS {
        setup.makes(&format!("client {number}"), Level::Read);
    }
    assert!(gate.make_client_unticketed("more", Level::Read).is_none());
    assert_eq!(gate.ai_clients().len(), MAX_CLIENTS);
}

/// Two clients: each has its own key and level, and removing one leaves the
/// other. Fails if a removed client is let in, or may still call.
#[tokio::test]
async fn removing_one_client_leaves_the_other() {
    let mut setup = setup();
    let (one, two) = (
        setup.makes("one", Level::Read),
        setup.makes("two", Level::Navigate),
    );
    assert_eq!(setup.enters(1, &one).await.name, "one");
    assert_eq!(setup.enters(2, &two).await.name, "two");
    let minimize = || Tool::MinimizePane { pane: 1 };
    assert_eq!(setup.code_of(1, minimize()).await, Some(RefusalCode::Level));
    assert_eq!(setup.code_of(2, minimize()).await, None);
    let old = setup.on_disk(&one.id);

    assert!(setup.gate.remove_client(&one.id));

    assert_eq!(setup.last().tool, "ai_client_removed");
    let listed = setup.code_of(1, Tool::ListPanes {}).await;
    assert_eq!(listed, Some(RefusalCode::Key));
    assert_eq!(setup.code_of(2, minimize()).await, None);
    let again = setup.hello(3, Some(&one.key.for_hello())).await;
    assert_eq!(refused(&again), Some(RefusalCode::Key));
    // The old file, put back, brings nobody back, in this run and the next.
    setup.store.put(CLIENT_KIND, &one.id, &old).unwrap();
    for _ in 0..2 {
        let again = setup.hello(4, Some(&one.key.for_hello())).await;
        assert_eq!(refused(&again), Some(RefusalCode::Key));
        setup.restart();
    }
}

/// The connection of a removed client is ended at once, and of nobody else.
#[tokio::test(start_paused = true)]
async fn the_server_hears_at_once_that_a_client_is_gone() {
    let setup = setup();
    let (one, two) = (
        setup.makes("one", Level::Read),
        setup.makes("two", Level::Read),
    );
    setup.enters(1, &one).await;
    setup.enters(2, &two).await;
    let wait = |connection| {
        let gate = setup.gate.clone();
        tokio::spawn(async move { gate.ended(connection).await })
    };
    let (first, second) = (wait(1), wait(2));
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    assert!(!first.is_finished() && !second.is_finished());

    let _begun = setup.gate.begin(UserChange::ClientRemoved(one.id.clone()));

    // At the click: before the log was written.
    tokio::time::timeout(std::time::Duration::from_secs(1), first)
        .await
        .expect("at once")
        .unwrap();
    assert!(!second.is_finished());
}
