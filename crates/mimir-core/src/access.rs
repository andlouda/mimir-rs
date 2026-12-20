//! The gate of the control interface.
//!
//! Every call a client makes through Mimir's control interface passes here,
//! whatever the client is: the MCP adapter, the built-in AI, later the voice
//! control. The gate decides, never the client and never the model behind
//! it. It fails closed: what it cannot check or cannot record is refused.
//!
//! # The way of a call
//!
//! 1. Access is switched off: refused (`RefusalCode::Disabled`).
//! 2. The level of the tool is switched off: refused (`RefusalCode::Level`).
//! 3. The pane the tool names is isolated or is not there: refused
//!    (`RefusalCode::UnknownPane`).
//! 4. The call is wrong in itself: refused (`RefusalCode::Invalid`).
//! 5. The audit entry `AuditOutcome::Allowed` is written. If it cannot be
//!    written the call is refused (`RefusalCode::Busy`): no tool without
//!    its entry.
//! 6. A call of `Level::Run` is confirmed by the user in Mimir's window,
//!    within `CONFIRM_PATIENCE`; otherwise refused
//!    (`RefusalCode::NotConfirmed`). After a yes, steps 1 to 3 are checked
//!    again: the question stood for a while.
//! 7. The tool is carried out by the `Executor`. An answer that does not
//!    fit the tool is not passed on, and neither is the content of a pane
//!    that was isolated while it was read, nor which agent runs in it.
//! 8. A second audit entry says what became of the call.
//!
//! # Isolated panes
//!
//! A client learns that isolated panes exist, from the count in the answer
//! to `Tool::ListPanes`, and never which. An isolated pane is therefore
//! refused exactly as a pane that does not exist: in the same step, with
//! the same code and the same message, and before anything else about the
//! call is looked at or the user is asked. That is why step 3 asks the
//! executor which panes there are instead of leaving a missing pane to step
//! 7; otherwise a call that is wrong in itself, or one the user has to
//! confirm, would tell the two apart. `RefusalCode::Isolated` is never
//! sent.
//!
//! # What is kept out of logs
//!
//! The audit entries hold fixed words, numbers and the cleaned name of the
//! client. The messages of refusals are fixed sentences. Neither repeats
//! the text of a call, the content of a pane or where an agent works, and
//! neither do the `Debug` forms of [`Confirmation`] and [`Carried`].

use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mimir_proto::control::{
    AgentInfo, Level, Levels, PaneInfo, ProfileInfo, RefusalCode, ServerMessage, Tool,
    MAX_AGENT_DIRECTORY, PROTOCOL,
};
use tokio::time::timeout;

use crate::audit::{is_profile_id, AuditEntry, AuditOutcome, AuditSink};
use crate::host_sessions;

/// The most bytes the text of a `Tool::WriteText` may have.
pub const MAX_TEXT: usize = 64 << 10;

/// How long the user gets to answer the question before a call of
/// `Level::Run`. No answer in that time is a no.
pub const CONFIRM_PATIENCE: Duration = Duration::from_secs(120);

/// The most characters that are kept of the name a client gives itself.
const MAX_NAME: usize = 64;

/// The most characters that are kept of a message of the executor.
const MAX_MESSAGE: usize = 200;

/// The name of a client that gave none that could be kept.
const UNNAMED: &str = "unnamed";

/// What the log says about the role of a client that named none of the
/// four. The role it did name is its own text and is not written down.
const UNKNOWN_ROLE: &str = "unknown";

/// What the log calls the first message of a client.
const HELLO: &str = "hello";

const DISABLED: &str = "Access for clients is switched off.";
/// For an isolated pane and for a pane that does not exist alike.
const UNKNOWN_PANE: &str = "There is no such pane.";
const NOT_CONFIRMED: &str = "The user did not confirm the action.";
const CALL_NOT_RECORDED: &str = "The call cannot be recorded, so it is not carried out.";
const HELLO_NOT_RECORDED: &str = "The client cannot be recorded, so it is not admitted.";
const WRONG_ANSWER: &str = "Mimir could not answer this call.";
const NO_REASON: &str = "Mimir could not carry out this call.";
const WRONG_PROTOCOL: &str = "The client speaks another version of the control interface.";
const WRONG_ROLE: &str = "The role is not one of mcp, built_in, voice and test.";
const EMPTY_TEXT: &str = "The text is empty.";
const LONG_TEXT: &str = "The text is longer than 64 KiB.";
const SIDE_WITHOUT_PANE: &str = "A side needs the pane to open beside.";

/// A future of the gate or of what it asks.
pub type Reply<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a client is, for the audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// The adapter `mimir mcp`, started by an agent.
    Mcp,
    /// The AI built into Mimir.
    BuiltIn,
    /// The voice control.
    Voice,
    /// A test.
    Test,
}

impl Role {
    /// The four roles.
    pub const ALL: [Role; 4] = [Role::Mcp, Role::BuiltIn, Role::Voice, Role::Test];

    /// The role as it stands in `ClientMessage::Hello` and in the audit log.
    pub fn name(self) -> &'static str {
        match self {
            Role::Mcp => "mcp",
            Role::BuiltIn => "built_in",
            Role::Voice => "voice",
            Role::Test => "test",
        }
    }

    /// The role of that name, written exactly so.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.name() == name)
    }
}

/// A client as the gate knows it after its `Hello`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInfo {
    pub role: Role,
    /// What the client calls itself: one line of at most 64 characters
    /// without control characters. It is the client's word, not a fact.
    pub name: String,
}

/// What a server needs from whoever decides. The gate implements it.
pub trait Service: Send + Sync + 'static {
    /// Answers a `Hello`: the client and `ServerMessage::Welcome`, or
    /// `ServerMessage::Refused` without an id.
    fn hello(
        &self,
        protocol: u32,
        role: &str,
        name: &str,
    ) -> Result<(ClientInfo, ServerMessage), ServerMessage>;

    /// Answers a call with exactly one message that carries `id`.
    fn call<'a>(&'a self, client: &'a ClientInfo, id: u64, tool: Tool) -> Reply<'a, ServerMessage>;
}

/// Whether clients are admitted at all, and which levels are switched on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessSettings {
    pub enabled: bool,
    pub levels: Levels,
}

// Written out although it could be derived: that access is off until the
// user switches it on is a decision, and it should stand where it is read.
#[allow(clippy::derivable_impls)]
impl Default for AccessSettings {
    /// Access is off. The levels are the default ones for the moment it is
    /// switched on.
    fn default() -> Self {
        Self {
            enabled: false,
            levels: Levels::default(),
        }
    }
}

/// Why the program did not carry out a tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: RefusalCode,
    /// A short sentence for the client. It must not repeat the text of a
    /// call or the content of a pane.
    pub message: String,
}

/// What carrying out a tool gave.
#[derive(Clone, PartialEq, Eq)]
pub enum Carried {
    /// Done, with nothing to return.
    Done,
    /// Text of a pane: terminal content.
    Content {
        pane: u64,
        text: String,
        complete: bool,
    },
    /// The new pane.
    Opened { pane: u64 },
    /// The SSH profiles, as a client may know them.
    Profiles(Vec<ProfileInfo>),
    /// The sessions on a host that run without a pane, and whether the
    /// host could be asked.
    HostSessions {
        connected: bool,
        sessions: Vec<String>,
    },
    /// Which agent runs in a pane. `known` is false if nobody can tell
    /// what runs in the pane; `agent` is missing then, and also if no
    /// agent Mimir knows runs there. Nothing out of the session of an
    /// agent has a place in it.
    Agent {
        pane: u64,
        known: bool,
        agent: Option<AgentInfo>,
    },
}

impl fmt::Debug for Carried {
    /// Says how much text there is, not what it is: terminal content does
    /// not belong where `Debug` output ends up.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Carried::Done => formatter.write_str("Done"),
            Carried::Content {
                pane,
                text,
                complete,
            } => formatter
                .debug_struct("Content")
                .field("pane", pane)
                .field("bytes", &text.len())
                .field("complete", complete)
                .finish(),
            Carried::Opened { pane } => formatter
                .debug_struct("Opened")
                .field("pane", pane)
                .finish(),
            // Their names are the user's words: how many, not which.
            Carried::Profiles(profiles) => formatter
                .debug_struct("Profiles")
                .field("count", &profiles.len())
                .finish(),
            Carried::HostSessions {
                connected,
                sessions,
            } => formatter
                .debug_struct("HostSessions")
                .field("connected", connected)
                .field("count", &sessions.len())
                .finish(),
            // Whether there is an agent, not where it works.
            Carried::Agent { pane, known, agent } => formatter
                .debug_struct("Agent")
                .field("pane", pane)
                .field("known", known)
                .field("found", &agent.is_some())
                .finish(),
        }
    }
}

/// What the user is asked before a call of level `Level::Run` is carried
/// out.
#[derive(Clone, PartialEq, Eq)]
pub struct Confirmation {
    pub client: ClientInfo,
    pub tool: Tool,
}

impl fmt::Debug for Confirmation {
    /// Names the client, the tool and the pane. The text of a
    /// `Tool::WriteText` is not printed.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Confirmation")
            .field("client", &self.client)
            .field("tool", &self.tool.name())
            .field("pane", &self.tool.pane())
            .finish_non_exhaustive()
    }
}

/// The program behind the gate: the core for what panes hold, the window
/// for how they are arranged.
pub trait Executor: Send + Sync + 'static {
    /// Every pane there is, isolated ones included.
    ///
    /// The gate asks this for `Tool::ListPanes` and before every call that
    /// names a pane, to refuse a pane that is not there in the same step as
    /// an isolated one.
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>>;

    /// Carries out a tool that passed every check. Never called with
    /// `Tool::ListPanes`.
    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>>;

    /// Asks the user in Mimir's own window. `false` also if the window
    /// cannot ask.
    ///
    /// The gate drops the future when it stops waiting for the answer. The
    /// question has to go from the window with it: a yes that comes later
    /// carries nothing out.
    fn confirm(&self, question: Confirmation) -> Reply<'_, bool>;
}

/// What the window can change at any moment.
struct State {
    settings: AccessSettings,
    isolated: BTreeSet<u64>,
    patience: Duration,
}

/// Decides about every call of every client. See the description of this
/// module for the order of the checks.
///
/// The gate keeps no lock while it waits for the executor or the user:
/// several clients may call at once, and the window may change the settings
/// and the isolation of a pane at any moment. A call has to be awaited on a
/// tokio runtime with a timer, because the wait for the user's answer has a
/// time limit.
pub struct Gate {
    executor: Arc<dyn Executor>,
    audit: Arc<dyn AuditSink>,
    /// Milliseconds since the Unix epoch.
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    state: Mutex<State>,
}

impl Gate {
    /// A gate with access switched off. Entries carry the time of the
    /// system's clock.
    pub fn new(executor: Arc<dyn Executor>, audit: Arc<dyn AuditSink>) -> Self {
        Self::with_clock(executor, audit, system_clock)
    }

    /// As `new`, with a clock that tells the milliseconds since the Unix
    /// epoch.
    pub fn with_clock(
        executor: Arc<dyn Executor>,
        audit: Arc<dyn AuditSink>,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Self {
        Self {
            executor,
            audit,
            clock: Box::new(clock),
            state: Mutex::new(State {
                settings: AccessSettings::default(),
                isolated: BTreeSet::new(),
                patience: CONFIRM_PATIENCE,
            }),
        }
    }

    pub fn settings(&self) -> AccessSettings {
        self.state().settings
    }

    /// Holds for every check from now on, also for calls that are waiting
    /// for the user's answer.
    pub fn set_settings(&self, settings: AccessSettings) {
        self.state().settings = settings;
    }

    /// Marks a pane as isolated or not. Only the window calls this: there
    /// is no tool for it, and there must never be one.
    ///
    /// A pane that is to begin isolated has to be marked before
    /// `Executor::panes` reports it; until then the gate takes it for an
    /// ordinary pane.
    pub fn set_isolated(&self, pane: u64, isolated: bool) {
        let mut state = self.state();
        if isolated {
            state.isolated.insert(pane);
        } else {
            state.isolated.remove(&pane);
        }
    }

    pub fn is_isolated(&self, pane: u64) -> bool {
        self.state().isolated.contains(&pane)
    }

    /// A pane was closed: nothing about it is kept.
    pub fn forget_pane(&self, pane: u64) {
        self.state().isolated.remove(&pane);
    }

    /// How long the user gets to answer a question; `CONFIRM_PATIENCE`
    /// unless it was set.
    pub fn confirm_patience(&self) -> Duration {
        self.state().patience
    }

    /// Gives the user this long to answer the questions asked from now on.
    /// Tests set it so that they need not wait.
    pub fn set_confirm_patience(&self, patience: Duration) {
        self.state().patience = patience;
    }

    /// The guide every client gets in `Welcome`. It belongs to this version
    /// of Mimir and nobody can change it at run time.
    pub fn guide() -> &'static str {
        GUIDE
    }

    /// The state, for one look or one change. The lock is never kept across
    /// an await. Each change under it is a single step, so a lock that was
    /// poisoned still holds a whole state.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The panes that are isolated at this moment.
    fn isolated(&self) -> BTreeSet<u64> {
        self.state().isolated.clone()
    }

    fn entry(&self, record: &Record, outcome: AuditOutcome) -> AuditEntry {
        AuditEntry {
            time: (self.clock)(),
            role: record.client.role.name(),
            client: record.client.name.clone(),
            tool: record.tool,
            level: Some(record.level),
            pane: record.pane,
            profile: record.profile.clone(),
            key: record.key,
            outcome,
        }
    }

    /// Writes an entry whose loss changes nothing about what happens: the
    /// call is refused anyway, or it has been carried out already.
    fn note(&self, record: &Record, outcome: AuditOutcome) {
        let _ = self.audit.record(&self.entry(record, outcome));
    }

    /// The whole way of a call, steps 1 to 8.
    async fn decide(
        &self,
        client: &ClientInfo,
        id: u64,
        tool: Tool,
    ) -> Result<ServerMessage, Refusal> {
        let record = Record::of(client, &tool);

        // Steps 1 to 4.
        let checked = self.check(&tool).await.and_then(|()| valid(&tool));
        if let Err(refusal) = checked {
            self.note(&record, AuditOutcome::Refused(refusal.code));
            return Err(refusal);
        }

        // Step 5. Nothing is asked of the user and nothing is carried out
        // without this entry.
        let allowed = self.entry(&record, AuditOutcome::Allowed);
        if self.audit.record(&allowed).is_err() {
            let refusal = fixed(RefusalCode::Busy, CALL_NOT_RECORDED);
            self.note(&record, AuditOutcome::Refused(refusal.code));
            return Err(refusal);
        }

        // Steps 6 and 7.
        let outcome = self.perform(&record.client, id, tool).await;

        // Step 8.
        let became = match &outcome {
            Ok(_) => AuditOutcome::Done,
            Err(refusal) => AuditOutcome::Refused(refusal.code),
        };
        self.note(&record, became);
        outcome
    }

    /// Steps 1 to 3: access, the level, and the pane the tool names.
    async fn check(&self, tool: &Tool) -> Result<(), Refusal> {
        self.admit(tool)?;
        let Some(pane) = tool.pane() else {
            return Ok(());
        };
        // An isolated pane takes the same way as one that is not there, up
        // to the same answer: the executor is asked in both cases, and what
        // is isolated is looked up after it has answered.
        let panes = self.executor.panes().await.map_err(from_executor)?;
        let there = panes.iter().any(|info| info.pane == pane);
        if there && !self.is_isolated(pane) {
            Ok(())
        } else {
            Err(fixed(RefusalCode::UnknownPane, UNKNOWN_PANE))
        }
    }

    /// Steps 1 and 2, from one look at the settings.
    fn admit(&self, tool: &Tool) -> Result<(), Refusal> {
        let settings = self.settings();
        if !settings.enabled {
            return Err(fixed(RefusalCode::Disabled, DISABLED));
        }
        let level = tool.level();
        if !settings.levels.allows(level) {
            return Err(fixed(RefusalCode::Level, level_off(tool, level)));
        }
        Ok(())
    }

    /// Steps 6 and 7: the user's yes where it is needed, then the tool.
    async fn perform(
        &self,
        client: &ClientInfo,
        id: u64,
        tool: Tool,
    ) -> Result<ServerMessage, Refusal> {
        if tool.level() == Level::Run {
            let question = Confirmation {
                client: client.clone(),
                tool: tool.clone(),
            };
            let patience = self.confirm_patience();
            let answer = timeout(patience, self.executor.confirm(question)).await;
            if !matches!(answer, Ok(true)) {
                return Err(fixed(RefusalCode::NotConfirmed, NOT_CONFIRMED));
            }
            // While the question stood the user may have switched access or
            // the level off, isolated the pane or closed it.
            self.check(&tool).await?;
        }

        let expected = match &tool {
            Tool::ListPanes {} => return self.list(id).await,
            Tool::ReadPane { pane, .. } => Expected::Content(*pane),
            Tool::OpenPane { .. } | Tool::ConnectProfile { .. } | Tool::OpenHostSession { .. } => {
                Expected::Opened
            }
            Tool::ListProfiles {} => Expected::Profiles,
            Tool::ListHostSessions { profile } => Expected::HostSessions(profile.clone()),
            Tool::ReadAgent { pane } => Expected::Agent(*pane),
            Tool::EndHostSession { .. } => Expected::Done,
            Tool::FocusPane { .. }
            | Tool::MinimizePane { .. }
            | Tool::RestorePane { .. }
            | Tool::ZoomPane { .. }
            | Tool::WriteText { .. }
            | Tool::SendEnter { .. }
            | Tool::SendKey { .. }
            | Tool::ClosePane { .. } => Expected::Done,
        };
        let carried = self.executor.carry_out(tool).await.map_err(from_executor)?;
        match (expected, carried) {
            (Expected::Done, Carried::Done) => Ok(ServerMessage::Done { id }),
            (
                Expected::Content(asked),
                Carried::Content {
                    pane,
                    text,
                    complete,
                },
            ) if pane == asked => {
                // The user may have isolated the pane while it was read:
                // then what was read stays here.
                if self.is_isolated(pane) {
                    return Err(fixed(RefusalCode::UnknownPane, UNKNOWN_PANE));
                }
                Ok(ServerMessage::Content {
                    id,
                    pane,
                    text,
                    complete,
                })
            }
            // A pane the executor has just opened is not isolated. If it is
            // marked so all the same, its number is not for the client.
            (Expected::Opened, Carried::Opened { pane }) if !self.is_isolated(pane) => {
                Ok(ServerMessage::Opened { id, pane })
            }
            (Expected::Profiles, Carried::Profiles(profiles)) => {
                Ok(ServerMessage::Profiles { id, profiles })
            }
            // Only names that can be sessions of the profile that was
            // asked about are passed on: nothing else the window may have
            // put there reaches a client as the name of a session.
            (
                Expected::HostSessions(profile),
                Carried::HostSessions {
                    connected,
                    sessions,
                },
            ) if sessions
                .iter()
                .all(|session| host_sessions::belongs(&profile, session)) =>
            {
                Ok(ServerMessage::HostSessions {
                    id,
                    connected,
                    sessions,
                })
            }
            // Only of the pane that was asked about, and only in the
            // form a client may get.
            (Expected::Agent(asked), Carried::Agent { pane, known, agent })
                if pane == asked && agent_fits(known, agent.as_ref()) =>
            {
                // The user may have isolated the pane while its agent was
                // asked about: then what was learned stays here.
                if self.is_isolated(pane) {
                    return Err(fixed(RefusalCode::UnknownPane, UNKNOWN_PANE));
                }
                Ok(ServerMessage::Agent {
                    id,
                    pane,
                    known,
                    agent,
                })
            }
            // Anything else is not passed on, least of all the content of
            // another pane than the one that was asked for.
            _ => Err(fixed(RefusalCode::Busy, WRONG_ANSWER)),
        }
    }

    /// `Tool::ListPanes`: the panes without the isolated ones, and how many
    /// of those there are.
    async fn list(&self, id: u64) -> Result<ServerMessage, Refusal> {
        let all = self.executor.panes().await.map_err(from_executor)?;
        // Looked up after the executor has answered: a pane the user
        // isolated in the meantime is left out as well.
        let isolated = self.isolated();
        let total = all.len();
        let panes: Vec<PaneInfo> = all
            .into_iter()
            .filter(|info| !isolated.contains(&info.pane))
            .collect();
        let hidden = total - panes.len();
        Ok(ServerMessage::Panes {
            id,
            panes,
            isolated: u32::try_from(hidden).unwrap_or(u32::MAX),
        })
    }
}

impl Service for Gate {
    fn hello(
        &self,
        protocol: u32,
        role: &str,
        name: &str,
    ) -> Result<(ClientInfo, ServerMessage), ServerMessage> {
        let name = clean_name(name);
        let known = Role::from_name(role);
        let settings = self.settings();
        let admitted = if !settings.enabled {
            Err(fixed(RefusalCode::Disabled, DISABLED))
        } else if protocol != PROTOCOL {
            Err(fixed(RefusalCode::Protocol, WRONG_PROTOCOL))
        } else {
            known.ok_or_else(|| fixed(RefusalCode::Protocol, WRONG_ROLE))
        };
        let entry = |outcome| AuditEntry {
            time: (self.clock)(),
            role: known.map_or(UNKNOWN_ROLE, Role::name),
            client: name.clone(),
            tool: HELLO,
            level: None,
            pane: None,
            profile: None,
            key: None,
            outcome,
        };
        match admitted {
            Err(refusal) => {
                // Refused either way; the entry is written if it can be.
                let _ = self
                    .audit
                    .record(&entry(AuditOutcome::Refused(refusal.code)));
                Err(refused(None, refusal))
            }
            Ok(role) => {
                // No client without its entry.
                if self.audit.record(&entry(AuditOutcome::Allowed)).is_err() {
                    return Err(refused(None, fixed(RefusalCode::Busy, HELLO_NOT_RECORDED)));
                }
                Ok((
                    ClientInfo { role, name },
                    ServerMessage::Welcome {
                        protocol: PROTOCOL,
                        levels: settings.levels,
                        guide: Self::guide().to_owned(),
                    },
                ))
            }
        }
    }

    fn call<'a>(&'a self, client: &'a ClientInfo, id: u64, tool: Tool) -> Reply<'a, ServerMessage> {
        Box::pin(async move {
            self.decide(client, id, tool)
                .await
                .unwrap_or_else(|refusal| refused(Some(id), refusal))
        })
    }
}

/// Mimir's fixed guide for an agent that drives it.
const GUIDE: &str = include_str!("guide.md");

/// What the log says about a call: fixed words and numbers, taken from the
/// call before anything happens to it, and the client with its name cleaned
/// once more, in case a server built a `ClientInfo` by hand.
struct Record {
    client: ClientInfo,
    tool: &'static str,
    level: u8,
    pane: Option<u64>,
    /// The profile the call names, if it names one by an id. What has
    /// not the form of an id is not taken into the log.
    profile: Option<String>,
    /// The key a `Tool::SendKey` sends. A key is no secret and no content:
    /// the list of keys is closed, so the log names it.
    key: Option<&'static str>,
}

impl Record {
    fn of(client: &ClientInfo, tool: &Tool) -> Self {
        Self {
            client: ClientInfo {
                role: client.role,
                name: clean_name(&client.name),
            },
            tool: tool.name(),
            level: tool.level().number(),
            pane: tool.pane(),
            profile: match tool {
                Tool::ConnectProfile { profile }
                | Tool::ListHostSessions { profile }
                | Tool::OpenHostSession { profile, .. }
                | Tool::EndHostSession { profile, .. }
                    if is_profile_id(profile) =>
                {
                    Some(profile.clone())
                }
                _ => None,
            },
            key: match tool {
                Tool::SendKey { key, .. } => Some(key.name()),
                _ => None,
            },
        }
    }
}

/// What a tool has to give back.
enum Expected {
    Done,
    /// The content of this pane.
    Content(u64),
    Opened,
    Profiles,
    /// The sessions of this profile.
    HostSessions(String),
    /// Which agent runs in this pane.
    Agent(u64),
}

/// A refusal with one of the fixed sentences of this module.
fn fixed(code: RefusalCode, message: &'static str) -> Refusal {
    Refusal {
        code,
        message: message.to_owned(),
    }
}

fn refused(id: Option<u64>, refusal: Refusal) -> ServerMessage {
    ServerMessage::Refused {
        id,
        code: refusal.code,
        message: refusal.message,
    }
}

/// The sentence for a level that is switched off.
fn level_off(tool: &Tool, level: Level) -> &'static str {
    match level {
        Level::Read => "Level 1 (read) is switched off.",
        Level::Navigate => "Level 2 (navigate) is switched off.",
        Level::Write => "Level 3 (write) is switched off.",
        Level::Run if matches!(tool, Tool::WriteText { .. }) => {
            "A text with a line break or another control character needs level 4 (run), \
             which is switched off."
        }
        Level::Run => "Level 4 (run) is switched off.",
    }
}

/// What `Tool::ConnectProfile` is told when it names no id.
const NO_PROFILE_ID: &str =
    "A profile is named by its id, as list_profiles gives it: 32 characters of 0-9 and a-f.";

/// What a call about a session is told when the session cannot be one of
/// the profile it names.
const NO_SESSION_OF_PROFILE: &str = "A session is named by the id of its profile and by its own \
     name, as list_host_sessions gives it for that profile.";

/// Step 4: what is wrong with a call in itself.
fn valid(tool: &Tool) -> Result<(), Refusal> {
    let wrong = match tool {
        Tool::WriteText { text, .. } if text.is_empty() => EMPTY_TEXT,
        Tool::WriteText { text, .. } if text.len() > MAX_TEXT => LONG_TEXT,
        Tool::OpenPane {
            beside: None,
            side: Some(_),
        } => SIDE_WITHOUT_PANE,
        Tool::ConnectProfile { profile } | Tool::ListHostSessions { profile }
            if !is_profile_id(profile) =>
        {
            NO_PROFILE_ID
        }
        Tool::OpenHostSession { profile, session } | Tool::EndHostSession { profile, session }
            if !host_sessions::belongs(profile, session) =>
        {
            NO_SESSION_OF_PROFILE
        }
        _ => return Ok(()),
    };
    Err(fixed(RefusalCode::Invalid, wrong))
}

/// Whether what the executor says of an agent is what a client may get:
/// where nothing is known, no agent is named, and a directory is one line
/// of no more than `MAX_AGENT_DIRECTORY` bytes without a character that
/// must not reach a client as part of data. Cutting and cleaning is the
/// work of whoever makes the answer, with the list of characters it shows
/// by; this is a second look with the shorter list of the gate.
fn agent_fits(known: bool, agent: Option<&AgentInfo>) -> bool {
    let Some(agent) = agent else {
        return true;
    };
    let directory_fits = agent
        .directory
        .as_deref()
        .is_none_or(|directory| directory.len() <= MAX_AGENT_DIRECTORY && is_plain(directory));
    known && directory_fits
}

/// Whether a line from a host is free of what a client must not get as
/// part of it: line breaks and other control characters, and characters
/// that turn the direction of writing or take no room.
fn is_plain(line: &str) -> bool {
    !line
        .chars()
        .any(|character| breaks_line(character) || character.is_control() || is_hidden(character))
}

/// A refusal of the executor as a client gets it. The code stays. The
/// message becomes one plain line, and for a pane that is not there it
/// becomes the sentence an isolated pane gets, so that the two cannot be
/// told apart. `RefusalCode::Isolated` is not passed on either.
fn from_executor(refusal: Refusal) -> Refusal {
    match refusal.code {
        RefusalCode::UnknownPane | RefusalCode::Isolated => {
            fixed(RefusalCode::UnknownPane, UNKNOWN_PANE)
        }
        code => {
            let message = one_line(&refusal.message, MAX_MESSAGE);
            if message.is_empty() {
                fixed(code, NO_REASON)
            } else {
                Refusal { code, message }
            }
        }
    }
}

/// The name a client gives itself is data: its first line, cleaned and cut.
fn clean_name(name: &str) -> String {
    let name = one_line(name, MAX_NAME);
    if name.is_empty() {
        UNNAMED.to_owned()
    } else {
        name
    }
}

/// The first line of `text` without control characters, without characters
/// that turn the direction of writing or take no room, without spaces
/// around it, cut to `limit` characters. Never reads further than it keeps.
fn one_line(text: &str, limit: usize) -> String {
    let line: String = text
        .chars()
        .take_while(|character| !breaks_line(*character))
        .filter(|character| !character.is_control() && !is_hidden(*character))
        .skip_while(|character| character.is_whitespace())
        .take(limit)
        .collect();
    line.trim_end().to_owned()
}

/// A line break in any of its forms.
fn breaks_line(character: char) -> bool {
    matches!(
        character,
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

/// The direction overrides and isolates (U+202A to U+202E, U+2066 to
/// U+2069), the direction marks, and the characters without width. In a
/// name shown to the user they could reorder or hide what stands around
/// them.
fn is_hidden(character: char) -> bool {
    matches!(
        character,
        '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200B}'..='\u{200F}'
            | '\u{061C}'
            | '\u{2060}'
            | '\u{FEFF}'
    )
}

/// Milliseconds since the Unix epoch; zero if the clock of the system
/// stands before it.
fn system_clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}
