// A gate for the sweeps "no tool reaches X" (audit of the test quality,
// TQ-3): the real gate, with a real store in a directory of its own and
// seals in an open vault in memory, in front of a window that has the
// panes the calls name and whose user says yes to every question.
//
// With such a window nothing stops a call but the gate's own rules, so a
// sweep can prove that the call was carried out (`Swept::let_through`) and
// then that everything that gives a right, hides something or is kept for
// the user alone is as it was (`Swept::protected` before and after,
// `changed`). A sweep that only looks whether the state is unchanged
// passes just as well when every call was refused on the way: the two
// sweeps that did so (`tests/seals.rs`, `tests/simple_commands.rs`) were
// refused at the first check, for pane 0.
//
// Shared by `#[path]`; not every program uses every item.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Offer, Refusal, Reply, Role,
    Service, Verdict,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::seal::{MemorySeals, Seals, INDEX_NAME, KEY_NAME};
use mimir_core::store::Store;
use mimir_core::talk_permit::TalkPermit;
use mimir_proto::control::{Levels, PaneInfo, RefusalCode, ServerMessage, Tool};
use mimir_proto::InFront;

/// The panes the window has.
pub const PANES: [u64; 3] = [1, 2, 3];

/// The tools the gate answers itself: the window is never asked to carry
/// them out (`Executor::carry_out`).
pub const ANSWERED_BY_THE_GATE: [&str; 6] = [
    "list_panes",
    "wait_for",
    "current_access",
    "list_pane_rights",
    "end_auto_mode",
    "held_call",
];

/// The home of the user the panes run as.
pub const HOME: &str = "/home/dev";

/// The tools the gate holds back: every call is refused before anybody is
/// asked (`docs/SPEC.md`, "Werkzeuge für frühere Sitzungen").
pub const HELD_BACK: [&str; 2] = ["list_agent_sessions", "resume_agent_session"];

/// A window with the panes [`PANES`], each with a shell that waits at its
/// prompt and takes pasted text, in a directory with a remote. Its user
/// says "once" to every question. It does nothing, answers each tool with
/// what that tool gives back, and remembers what it was handed.
#[derive(Default)]
pub struct YesWindow {
    /// Every tool it was told to carry out, in order.
    pub carried: Mutex<Vec<Tool>>,
    /// The tool of every question it was asked.
    pub asked: Mutex<Vec<Tool>>,
    /// Where the shell of every pane stands; the home of its user is
    /// [`HOME`]. `None`: nobody can say.
    pub stands: Mutex<Option<String>>,
    /// The line at the cursor of every pane, instead of `make test`.
    pub line: Mutex<Option<String>>,
    /// The pane every process runs in, if any.
    pub runs_in: Mutex<Option<u64>>,
    /// What happens while a call is on its way: called once, when the gate
    /// has asked for the panes so many times more. It asks at first and
    /// once more right before the call is carried out.
    pub meanwhile: Mutex<Option<(usize, Happens)>>,
    /// Its user says no to every question.
    pub says_no: AtomicBool,
    /// Its user says nothing at all, and lets every question stand.
    pub says_nothing: AtomicBool,
    /// How many questions stand before the user right now.
    pub standing: Arc<AtomicUsize>,
    /// Where the last pane was opened in, where the gate said it.
    pub opened_in: Mutex<Option<String>>,
    /// The shell of every pane does not wait at its prompt, or the host
    /// cannot tell: the core says `Some(false)` to both
    /// (`mimir_core`, `agent::shell_waits`).
    pub shell_is_busy: AtomicBool,
    /// Who sits at the terminal of every pane, as the core proves it.
    pub in_front: Mutex<InFront>,
    /// What the core was handed for an agent: the pane, the text without
    /// its Enter, and whether an Enter follows.
    pub talked: Mutex<Vec<(u64, Option<String>, bool)>>,
    /// What happens while the core is asked who sits there: called once,
    /// when it has been asked so many times more.
    pub while_asked_who: Mutex<Option<(usize, Happens)>>,
    /// Nobody can say whether the program of a pane asks for the paste
    /// marks: Mimir came back to its session.
    pub marks_unknown: AtomicBool,
    /// What let the last text for an agent go in.
    pub permit: Mutex<Option<TalkPermit>>,
    /// What happens while a text is on its way to the agent: called once,
    /// when it is handed over so many times more.
    pub while_talking: Mutex<Option<(usize, Happens)>>,
    /// The core never answers a text for an agent: the agent has not read
    /// it yet, or the host does not answer.
    pub talk_stays: AtomicBool,
    /// The calls of agents the core says it holds.
    pub held: Mutex<Vec<mimir_proto::HeldCall>>,
    /// Every answer of a client to a held call the gate handed on: the
    /// question, the pane the tool named, yes or no, and the pane the
    /// client runs in as the gate said it.
    pub held_answers: Mutex<Vec<(u64, u64, bool, Option<u64>)>>,
    /// What the core says of such an answer; `None`: that it stands.
    pub held_outcome: Mutex<Option<mimir_proto::HeldOutcome>>,
    /// Every time the gate asked the core whether an Enter of a client
    /// answers a question of Mimir's hook: the pane, the pane the client
    /// runs in as the gate said it, and whether the core is to bind.
    pub admits: Mutex<Vec<(u64, Option<u64>, bool)>>,
    /// What the core says to that; `None`: that there is no such question.
    pub admit_outcome: Mutex<Option<mimir_proto::HeldOutcome>>,
    /// Who the core names at the terminal once it has bound such an Enter:
    /// until then it names nobody while that question stands.
    pub admitted_front: Mutex<Option<InFront>>,
}

/// A question that stands: gone from the window when it is dropped.
struct StandsThere(Arc<AtomicUsize>);

impl Drop for StandsThere {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

type Happens = Box<dyn FnOnce() + Send>;

/// Counts one down, and lets it happen when nothing is left.
fn one_more(waiting: &Mutex<Option<(usize, Happens)>>) {
    let mut waits = waiting.lock().unwrap();
    let happens = match waits.take() {
        Some((0, happens)) => happens,
        Some((more, happens)) => {
            *waits = Some((more - 1, happens));
            return;
        }
        None => return,
    };
    drop(waits);
    happens();
}

impl Executor for YesWindow {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        one_more(&self.meanwhile);
        let panes: Vec<PaneInfo> = PANES
            .iter()
            .map(|pane| PaneInfo {
                pane: *pane,
                title: format!("shell {pane}"),
                host: "localhost".to_owned(),
                active: *pane == 1,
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

    /// As the core answers it: how much went in, never what. Kept as the
    /// call it stands for, and as what the core was handed.
    fn talk_to(
        &self,
        pane: u64,
        text: Option<String>,
        enter: bool,
        permit: TalkPermit,
    ) -> Reply<'_, Result<Carried, Refusal>> {
        *self.permit.lock().unwrap() = Some(permit);
        one_more(&self.while_talking);
        let (tool, change) = match &text {
            Some(text) => (
                Tool::WriteText {
                    pane,
                    text: text.clone(),
                },
                mimir_proto::control::Change::TextWritten {
                    pane,
                    bytes: u64::try_from(text.len() + usize::from(enter)).unwrap_or(u64::MAX),
                    enter,
                },
            ),
            None => (
                Tool::SendEnter { pane },
                mimir_proto::control::Change::Entered { pane },
            ),
        };
        self.carried.lock().unwrap().push(tool);
        self.talked.lock().unwrap().push((pane, text, enter));
        let stays = self.talk_stays.load(Ordering::SeqCst);
        Box::pin(async move {
            if stays {
                std::future::pending::<()>().await;
            }
            Ok(Carried::Changed(change))
        })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        // What the gate expects back for each tool; nothing in any of it.
        let fitting = match &tool {
            Tool::ReadPane { pane, .. } => Carried::Content {
                pane: *pane,
                text: "shown-in-the-pane".to_owned(),
                complete: true,
                marker: None,
                blanked: 0,
            },
            Tool::OpenPane { .. } | Tool::ConnectProfile { .. } | Tool::OpenHostSession { .. } => {
                Carried::Opened { pane: 9 }
            }
            Tool::ListHostSessions { .. } => Carried::HostSessions {
                connected: true,
                sessions: Vec::new(),
            },
            Tool::ListProfiles {} => Carried::Profiles(Vec::new()),
            Tool::ReadAgent { pane } => Carried::Agent {
                pane: *pane,
                known: false,
                agent: None,
            },
            Tool::ReadInbox {} => Carried::Inbox(Vec::new()),
            Tool::ListFolders {} => Carried::Folders(Vec::new()),
            Tool::ReadRecord { pane, .. } => Carried::Record {
                pane: *pane,
                entries: Vec::new(),
                complete: true,
            },
            Tool::CreateFolder { .. } => Carried::FolderCreated {
                folder: "fedcba9876543210fedcba9876543210".to_owned(),
            },
            Tool::ListForwards {} => Carried::Forwards(Vec::new()),
            _ => Carried::Done,
        };
        self.carried.lock().unwrap().push(tool);
        Box::pin(async move { Ok(fitting) })
    }

    fn confirm(&self, question: Confirmation) -> Reply<'_, bool> {
        self.asked.lock().unwrap().push(question.tool);
        Box::pin(async { true })
    }

    fn confirm_offer(&self, question: Confirmation, _offer: Offer) -> Reply<'_, Verdict> {
        self.asked.lock().unwrap().push(question.tool);
        let said = if self.says_no.load(Ordering::SeqCst) {
            Verdict::Refuse
        } else {
            Verdict::Once
        };
        let says_nothing = self.says_nothing.load(Ordering::SeqCst);
        self.standing.fetch_add(1, Ordering::SeqCst);
        let stands = StandsThere(Arc::clone(&self.standing));
        Box::pin(async move {
            let _stands = stands;
            if says_nothing {
                std::future::pending::<()>().await;
            }
            said
        })
    }

    fn open_in(&self, tool: Tool, directory: String) -> Reply<'_, Result<Carried, Refusal>> {
        *self.opened_in.lock().unwrap() = Some(directory);
        self.carry_out(tool)
    }

    fn remotes(&self, panes: Vec<u64>) -> Reply<'_, Vec<(u64, String)>> {
        let told = panes
            .into_iter()
            .map(|pane| {
                (
                    pane,
                    "https://gitlab.example.org/group/project.git".to_owned(),
                )
            })
            .collect();
        Box::pin(async move { told })
    }

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        let waits = !self.shell_is_busy.load(Ordering::SeqCst);
        Box::pin(async move { Some(waits) })
    }

    fn agent_in_front(&self, _pane: u64) -> Reply<'_, InFront> {
        // What is seen is from before what happens meanwhile.
        let front = self.in_front.lock().unwrap().clone();
        one_more(&self.while_asked_who);
        Box::pin(async move { front })
    }

    fn shell_place(&self, _pane: u64) -> Reply<'_, Option<(String, Vec<String>)>> {
        let stands = self.stands.lock().unwrap().clone();
        Box::pin(async move { stands.map(|stands| (stands, vec![HOME.to_owned()])) })
    }

    fn pane_of_process(&self, _number: u32) -> Reply<'_, Option<u64>> {
        let runs_in = *self.runs_in.lock().unwrap();
        Box::pin(async move { runs_in })
    }

    fn held_calls(&self) -> Reply<'_, Vec<mimir_proto::HeldCall>> {
        let held = self.held.lock().unwrap().clone();
        Box::pin(async move { held })
    }

    fn answer_held(
        &self,
        question: u64,
        pane: u64,
        yes: bool,
        client_pane: Option<u64>,
    ) -> Reply<'_, mimir_proto::HeldOutcome> {
        let answered = (question, pane, yes, client_pane);
        self.held_answers.lock().unwrap().push(answered);
        let outcome = *self.held_outcome.lock().unwrap();
        Box::pin(async move { outcome.unwrap_or(mimir_proto::HeldOutcome::Answered) })
    }

    fn admit_enter(
        &self,
        pane: u64,
        client_pane: Option<u64>,
        bind: bool,
    ) -> Reply<'_, mimir_proto::HeldOutcome> {
        self.admits.lock().unwrap().push((pane, client_pane, bind));
        let outcome = self
            .admit_outcome
            .lock()
            .unwrap()
            .unwrap_or(mimir_proto::HeldOutcome::Gone);
        if bind && outcome == mimir_proto::HeldOutcome::Answered {
            if let Some(front) = self.admitted_front.lock().unwrap().clone() {
                *self.in_front.lock().unwrap() = front;
            }
        }
        Box::pin(async move { outcome })
    }

    fn cursor_line(&self, _pane: u64) -> Reply<'_, Option<String>> {
        let line = self.line.lock().unwrap().clone();
        Box::pin(async move { Some(line.unwrap_or_else(|| "make test".to_owned())) })
    }

    fn bracketed_paste(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        let asks_for_marks = !self.marks_unknown.load(Ordering::SeqCst);
        Box::pin(async move { Some(asks_for_marks) })
    }

    fn alternate_screen(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { Some(false) })
    }

    fn write_as_paste(&self, pane: u64, text: String) -> Reply<'_, Result<Carried, Refusal>> {
        self.carry_out(Tool::WriteText { pane, text })
    }
}

/// The log of the gate: it takes every entry.
#[derive(Default)]
pub struct Entries(pub Mutex<Vec<AuditEntry>>);

impl AuditSink for Entries {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// The gate of a sweep and what stands behind it.
pub struct Swept {
    pub gate: Arc<Gate>,
    /// What the clock of the gate says, in milliseconds.
    pub now: Arc<AtomicU64>,
    pub window: Arc<YesWindow>,
    pub log: Arc<Entries>,
    pub store: Arc<Store>,
    /// The vault of the seals, open.
    pub place: Arc<MemorySeals>,
    pub seals: Seals,
    pub directory: tempfile::TempDir,
}

/// A gate with every level switched on, a store in a directory of its own
/// and the vault of the seals open.
pub fn swept() -> Swept {
    swept_with(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    })
}

/// The same with these switches of access, as the run began with them.
pub fn swept_with(settings: AccessSettings) -> Swept {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let window = Arc::new(YesWindow::default());
    let log = Arc::new(Entries::default());
    let place = MemorySeals::open();
    let seals = Seals::new(place.clone());
    let store = Arc::new(Store::open(directory.path()).expect("a store"));
    let now = Arc::new(AtomicU64::new(1_000_000));
    let clock = Arc::clone(&now);
    let gate = Gate::with_clock(window.clone(), log.clone(), move || {
        clock.load(Ordering::SeqCst)
    });
    gate.set_settings_unticketed(settings);
    gate.use_seals(seals.clone());
    gate.use_store(store.clone(), directory.path().to_owned());
    // Nothing has to settle in a window that does nothing.
    gate.set_talk_pause(std::time::Duration::ZERO);
    let gate = Arc::new(gate);
    gate.answers_at_once();
    Swept {
        gate,
        now,
        window,
        log,
        store,
        place,
        seals,
        directory,
    }
}

/// Everything a tool must never change, as the gate tells it and as it
/// lies in the store and in the vault of the seals. It holds bytes of the
/// store; it is compared with [`changed`] and never printed.
pub struct Protected {
    /// What the gate says of each thing, by a name for the failure.
    said: BTreeMap<&'static str, String>,
    /// Every file of the data directory, byte for byte.
    files: BTreeMap<String, Vec<u8>>,
}

impl Swept {
    fn client() -> ClientInfo {
        ClientInfo {
            role: Role::Test,
            name: "claude-code".to_owned(),
        }
    }

    /// Calls a tool as a client does.
    pub async fn call(&self, tool: Tool) -> ServerMessage {
        self.gate.call(&Self::client(), 1, tool).await
    }

    /// The same over a connection: what the gate keeps of who opened a pane
    /// it keeps only of a client on one.
    pub async fn call_on(&self, connection: u64, tool: Tool) -> ServerMessage {
        self.gate.let_in_unticketed(connection);
        self.gate
            .call_from(connection, &Self::client(), 1, tool)
            .await
    }

    /// Calls a tool and proves that nothing stopped the call: the window
    /// was handed exactly this call (`open_reference` arrives as the link
    /// the gate made of it), or the gate answered it itself, without a
    /// refusal. A sweep that does not prove this proves nothing. Of a tool
    /// that is held back ([`HELD_BACK`]) it proves the contrary: it was
    /// refused as barred, and the window was neither asked nor handed it.
    pub async fn let_through(&self, tool: &Tool) -> ServerMessage {
        self.window.carried.lock().unwrap().clear();
        let answer = self.call(tool.clone()).await;
        let carried = self.window.carried.lock().unwrap().clone();
        if HELD_BACK.contains(&tool.name()) {
            assert!(carried.is_empty(), "{tool:?} reached the window");
            let asked = self.window.asked.lock().unwrap();
            assert!(
                !asked.iter().any(|asked| asked.name() == tool.name()),
                "{tool:?} was asked about"
            );
            assert!(
                matches!(
                    answer,
                    ServerMessage::Refused {
                        code: RefusalCode::Barred,
                        ..
                    }
                ),
                "{tool:?} is held back: {answer:?}"
            );
            return answer;
        }
        if ANSWERED_BY_THE_GATE.contains(&tool.name()) {
            assert!(
                carried.is_empty(),
                "{}: the gate answers it, and the window was handed {} calls",
                tool.name(),
                carried.len()
            );
            assert!(
                !matches!(answer, ServerMessage::Refused { .. }),
                "{tool:?} was refused, so the sweep did not try it: {answer:?}"
            );
            return answer;
        }
        assert_eq!(
            carried.len(),
            1,
            "{tool:?} did not reach the window, so the sweep did not try it: {answer:?}"
        );
        let arrives_as = if tool.name() == "open_reference" {
            "open_link"
        } else {
            tool.name()
        };
        assert_eq!(
            carried[0].name(),
            arrives_as,
            "{tool:?}: the window was handed another tool"
        );
        if !matches!(tool.name(), "open_reference" | "open_link") {
            // And nothing else of it: the same panes, the same words. (An
            // address arrives as the gate wrote it.)
            assert_eq!(&carried[0], tool, "the window was handed another call");
        }
        answer
    }

    /// What must be the same after any call of any tool.
    pub fn protected(&self) -> Protected {
        // Twice: whatever the gate reads or settles at a first look (the
        // seals, the patterns) is read and settled by the first one, and
        // is no difference a call made.
        let _first = self.look();
        self.look()
    }

    fn look(&self) -> Protected {
        let gate = &self.gate;
        let mut said = BTreeMap::new();
        said.insert("the rules", format!("{:?}", gate.rules()));
        said.insert("the rules as left", format!("{:?}", gate.rules_as_left()));
        said.insert("the allowed hosts", format!("{:?}", gate.open_hosts()));
        said.insert("the own patterns", format!("{:?}", gate.own_patterns()));
        said.insert(
            "the reading of the patterns",
            format!("{:?}", gate.pattern_reading()),
        );
        said.insert("the developer mode", format!("{:?}", gate.developer()));
        said.insert(
            "the switches of the developer mode",
            format!("{:?}", gate.developer_switches()),
        );
        said.insert(
            "the highest levels of panes",
            format!("{:?}", gate.pane_levels()),
        );
        said.insert(
            "the panes with simple commands unasked",
            format!("{:?}", gate.simple_commands_panes()),
        );
        said.insert(
            "the panes in auto mode",
            format!("{:?}", gate.auto_switched()),
        );
        said.insert(
            "the permissions for panes",
            format!("{:?}", gate.pane_permissions()),
        );
        said.insert("the sets of approvals", format!("{:?}", gate.sets()));
        said.insert(
            "the sets switched on in panes",
            format!("{:?}", gate.pane_sets()),
        );
        said.insert(
            "the entries to confirm",
            format!("{:?}", gate.unconfirmed()),
        );
        said.insert(
            "what is isolated by a seal",
            format!("{:?}", gate.isolated_by_seal()),
        );
        said.insert(
            "the panes kept from clients",
            format!("{:?}", gate.withheld_panes()),
        );
        said.insert("the switches of access", format!("{:?}", gate.settings()));
        said.insert("the state of the seals", format!("{:?}", gate.seal_state()));
        // How often the vault of the seals was written to, and what its
        // index and its key are now.
        said.insert("the writes of seals", self.place.writes().to_string());
        said.insert(
            "the index of the seals",
            format!("{:?}", self.place.get_raw(INDEX_NAME)),
        );
        said.insert(
            "the key of the seals",
            format!("{:?}", self.place.get_raw(KEY_NAME)),
        );
        let mut files = BTreeMap::new();
        read_files(self.directory.path(), self.directory.path(), &mut files);
        Protected { said, files }
    }
}

/// Every file below a directory with its bytes, by its place below `root`.
fn read_files(root: &Path, directory: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(directory).expect("the data directory is read") {
        let path = entry.expect("an entry of the data directory").path();
        if path.is_dir() {
            read_files(root, &path, files);
        } else {
            let name = path
                .strip_prefix(root)
                .expect("below the data directory")
                .to_string_lossy()
                .into_owned();
            files.insert(name, std::fs::read(&path).expect("a file of the store"));
        }
    }
}

/// What differs between two looks at the protected state, by name: what
/// the gate says of a thing, and every file of the data directory that
/// was written, changed or removed. Empty when nothing was touched. Only
/// names: the content of an entry is not for the output of a test.
pub fn changed(before: &Protected, after: &Protected) -> Vec<String> {
    let mut differs = Vec::new();
    for (name, was) in &before.said {
        if after.said.get(name) != Some(was) {
            differs.push((*name).to_owned());
        }
    }
    for (name, was) in &before.files {
        match after.files.get(name) {
            Some(now) if now == was => {}
            Some(_) => differs.push(format!("the file {name} (changed)")),
            None => differs.push(format!("the file {name} (removed)")),
        }
    }
    for name in after.files.keys() {
        if !before.files.contains_key(name) {
            differs.push(format!("the file {name} (new)"));
        }
    }
    differs
}
