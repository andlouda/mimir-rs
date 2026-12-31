// Shared by the workspace_*.rs test programs through `include!`: the fake
// core, the setup and the helpers. One program held all of them before;
// it was split because GPUI keeps the app of every test with a window
// alive until the program ends (docs/BLOCKED.md, 23 December 2026).

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{
    point, px, size, Bounds, ClipboardItem, Entity, Hsla, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, TestAppContext, VisualTestContext,
};
use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Refusal, Reply, Role,
    Service, Shown,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditOutcome, AuditSink};
use mimir_core::mcp::{serve, Connection};
use mimir_proto::control::{
    AgentInfo, AgentStatus, Change, ClientMessage, Levels, NamedKey, PaneInfo, ReadWhat,
    RefusalCode, ServerMessage, Side, Tool, WaitingInfo, MAX_AGENT_DIRECTORY,
};
use mimir_proto::ssh::{
    AcceptedKey, AuthMethod, ConnectFailure, HostKeyFingerprint, OtherKeysAnswer, SshAuth,
    SshField, SshFieldProblem, SshKey, SshProblem, SshProfile,
};
use mimir_proto::{
    AgentKind, AgentPart, AgentReport, AgentSession, AgentStamp, AgentState, AgentTurn, ErrorCode,
    Event, Exit, GitAt, GitHead, HookSenderKind, HostFileAfter, HostHookEntry, HostHooks,
    HostHooksChange, HostHooksForward, HostHooksPlan, HostSession, HostSettingsFile, KeptSecret,
    KeyHeld, KeyRefusal, KeySends, KeyStatus, PaneAgent, PaneBranch, PaneForeground, PaneId,
    PaneLoad, ReadScope, Request, Response, Said, SecretSlot, SecretText, SessionOnHost,
    UploadSource, VaultProof, VaultStatus, VaultWay, VaultWayKind,
};
use mimir_proto::{ForwardProblem, PortForward};
use mimir_ui::agent_panel::{cleaned, AgentPanelEvent, PanelContent, PanelPart, PanelState};
use mimir_ui::client::CoreClient;
use mimir_ui::hooks_page::HooksTag;
use mimir_ui::layout::PanelPlace;
use mimir_ui::sidebar::SidebarEvent;
use mimir_ui::split::{Axis, Edge, Node};
use mimir_ui::ssh_page::SshView;
use mimir_ui::terminal::CloseChoice;
use mimir_ui::vault_page::{KeptKey, KeptRow, KnownProfile, VaultView};
use mimir_ui::workspace::{
    self, Ask, ClosePane, FirstPanes, HeaderButton, MinimizePane, OpenSettings, RestorePane,
    SplitDown, SplitRight, ToggleIsolation, ToggleSidebar, Workspace, WorkspaceEvent, ZoomPane,
    DROP_ZONE,
};

/// The master password of the fake core's vault. It is nobody's.
const MASTER: &str = "not-a-real-master-password";
/// What the fake core's vault is called.
const VAULT: &str = "vault";

#[derive(Default)]
struct FakeCore {
    requests: RefCell<Vec<Request>>,
    /// The runtimes panes were asked for in, where one was named.
    opened_in: RefCell<Vec<mimir_proto::PaneRuntime>>,
    /// Why this core makes no box, for a pane that is asked for in one.
    no_box: Cell<Option<mimir_proto::WhyNoBox>>,
    /// The requests that came as a client's (`send_for_client`), in their
    /// order; each is among `requests` as well.
    for_clients: RefCell<Vec<Request>>,
    /// What the core says of the earlier sessions of Claude Code, whatever
    /// the machine; without a word a machine that was asked, lets files be
    /// read and has none.
    past_sessions: RefCell<Option<Response>>,
    /// What the core answers, one after the other, when it is asked to
    /// type the command that resumes a session; with none left it has
    /// typed.
    resume_answers: RefCell<std::collections::VecDeque<Response>>,
    /// What the core says of the panes that run or ran isolated; without a
    /// word there is none, and the records can be kept.
    isolated_records: RefCell<Option<Response>>,
    /// The line the session file names "by now": a request to type that
    /// was shown another one (or none) is refused for good, as the core
    /// refuses a line that differs. Without a word every line is taken.
    resume_expects: RefCell<Option<String>>,
    /// Whether the answer to a pane on a host waits until the test gives
    /// it ([`Self::open_held_host_pane`]): a login that is under way.
    host_panes_held: Cell<bool>,
    /// Where the answers to the panes on hosts that wait go, in the order
    /// they were asked for.
    held_host_panes: RefCell<Vec<tokio::sync::oneshot::Sender<Response>>>,
    /// Whether the answer to a request to type the command that resumes a
    /// session waits until the test gives it ([`Self::answer_held_typing`]).
    typing_held: Cell<bool>,
    held_typings: RefCell<Vec<tokio::sync::oneshot::Sender<Response>>>,
    panes_opened: Cell<u64>,
    paste_needs_confirmation: Cell<bool>,
    /// Whether the core takes no input for any pane.
    input_refused: Cell<bool>,
    opening_fails: Cell<bool>,
    /// Whether a pane in a tmux session can be opened.
    tmux_missing: Cell<bool>,
    /// The SSH profiles the core keeps.
    profiles: RefCell<Vec<SshProfile>>,
    /// How many profiles on disk the core could not hand out.
    profiles_damaged: Cell<u32>,
    /// What the core finds wrong with the next profile it is to save.
    profile_problems: RefCell<Vec<SshFieldProblem>>,
    /// The private keys the core finds on this machine.
    keys: RefCell<Vec<SshKey>>,
    /// The SSH keys of Mimir the core lists.
    ssh_keys: RefCell<Vec<mimir_proto::ssh::SshKeyInfo>>,
    /// What a pane shows when it is read.
    content: RefCell<String>,
    /// Why the host does not take a file, if it does not.
    upload_fails: RefCell<Option<String>>,
    /// Whether an upload never comes to an end.
    upload_hangs: Cell<bool>,
    /// The sessions of a profile the core finds on its host.
    on_host: RefCell<Vec<String>>,
    /// How often the core was asked for the sessions on a host, by name
    /// or described.
    host_questions: Cell<usize>,
    /// What the core can say of some of the sessions on the host: what
    /// runs in them and since when. A session not in here is described by
    /// its name alone.
    about: RefCell<Vec<SessionOnHost>>,
    /// Whether the connection to the host has ended: then the core lists
    /// nothing and says that it is gone.
    host_gone: Cell<bool>,
    /// How often the core was asked whether a connection to a host stands.
    connection_questions: Cell<usize>,
    /// Why a session on a host cannot be ended, if it cannot.
    ending_fails: RefCell<Option<String>>,
    /// Whether the answer to a pane on a host never comes.
    host_pane_hangs: Cell<bool>,
    /// Whether the answer to a new hardware key never comes: the key
    /// waits to be touched, and nobody touches it.
    key_hangs: Cell<bool>,
    /// How the vault of the core stands; one nobody said anything about is
    /// locked.
    vault: Cell<Option<VaultStatus>>,
    /// The secrets of profiles the vault keeps.
    kept: RefCell<Vec<KeptSecret>>,
    /// The ways into the vault, as the core names them.
    ways: RefCell<Vec<VaultWay>>,
    /// What the hardware key that is plugged in says about itself; without
    /// a word none is plugged in.
    key: Cell<Option<KeyStatus>>,
    /// What the next request that sends a PIN to the key is answered with,
    /// in the place of what was asked for.
    key_answer: RefCell<Option<Response>>,
    /// How often the core still says that it is too busy to tell how the
    /// vault locks itself.
    locking_busy: Cell<usize>,
    /// The core never answers how the vault locks itself.
    locking_hangs: Cell<bool>,
    /// The core is too busy to name the profiles.
    profiles_busy: Cell<bool>,
    /// Whether the core keeps a way that is to be removed, because too few
    /// would be left.
    too_few_ways: Cell<bool>,
    /// What the core finds in the file of the old Mimir: the profiles it
    /// takes over, or why it takes none.
    old_profiles: RefCell<Option<Result<Vec<SshProfile>, String>>>,
    /// What the core says about the known hosts of the old Mimir; without
    /// a word it says nothing that is an answer.
    old_known_hosts: RefCell<Option<Response>>,
    /// What the core says of the known hosts, of a host whose key changed,
    /// and to the wish to remove an old key.
    known_hosts: RefCell<Option<Response>>,
    changed_key: RefCell<Option<Response>>,
    removed_key: RefCell<Option<Response>>,
    /// Whether a connection of the profile to be tested stands already.
    connection_stands: Cell<bool>,
    /// The agent the core finds in a pane, by the number of the pane.
    agents: RefCell<std::collections::HashMap<u64, AgentReport>>,
    /// Whether the core cannot tell what runs in a pane.
    agents_unknown: Cell<bool>,
    /// What the core says the agents of all panes do.
    states: RefCell<Vec<PaneAgent>>,
    /// How often the core was asked what the agents of all panes do.
    states_asked: Cell<usize>,
    /// What the core offers for a host that keeps no session.
    tmux_offer: RefCell<Option<mimir_proto::TmuxOffer>>,
    /// How often the core was asked what it offers for such a host.
    tmux_offers_asked: Cell<usize>,
    /// Why the core does not install tmux, if it does not.
    install_fails: RefCell<Option<String>>,
    /// The pane whose agent the core is slow to tell: a question about it
    /// waits until the test answers it through [`Self::held_agent`].
    agent_hangs_for: Cell<Option<u64>>,
    /// Where the answer to the question held last goes.
    held_agent: RefCell<Option<tokio::sync::oneshot::Sender<Response>>>,
    /// What the core says when asked whether the shell of a pane waits at
    /// its prompt; without a word it says nothing that is an answer.
    shell_waits: Cell<Option<Option<bool>>>,
    /// Who sits at the terminal of every pane, as the core says it.
    in_front: RefCell<mimir_proto::InFront>,
    /// Why the core does not let a pane go, if it does not.
    detach_fails: RefCell<Option<String>>,
    /// Whether the core refuses to close a pane.
    close_fails: Cell<bool>,
    /// The Git remote the core tells for every pane; without a word none.
    remote: RefCell<Option<String>>,
    /// The sessions on Mimir's tmux server of this machine that the core
    /// says no pane shows.
    here: RefCell<Vec<String>>,
    /// How often the core was asked for them.
    here_questions: Cell<usize>,
    /// Where the core says the shells of the sessions of this machine work.
    directories: RefCell<Vec<mimir_proto::SessionDirectory>>,
    /// Whether a session to be opened anew is there after all.
    reopen_found: Cell<bool>,
    /// Whether the directory of a session to be opened anew is gone.
    reopen_at_home: Cell<bool>,
    /// Where in Git the core says the panes work.
    branches: RefCell<Vec<PaneBranch>>,
    /// How often the core was asked where in Git the panes work.
    branches_asked: Cell<usize>,
    /// What the core says runs in the foreground of the panes.
    foregrounds: RefCell<Vec<PaneForeground>>,
    /// What the core says of the load of the hosts of the panes.
    loads: RefCell<Vec<PaneLoad>>,
    /// What the core says about the hooks of the SSH hosts.
    host_hooks: RefCell<Vec<HostHooks>>,
    /// Whether the core says the hooks of this machine reach it; without
    /// a value it gives no answer about this machine.
    local_hooks: Cell<Option<bool>>,
    /// The settings file the core reads on a host; without one the core
    /// cannot read it.
    host_file: RefCell<Option<HostSettingsFile>>,
    /// How often the core was asked to read the settings file on a host.
    host_files_asked: Cell<usize>,
    /// The plan the core makes for the hooks of a host.
    host_plan: RefCell<Option<HostHooksPlan>>,
    /// The port forwards the core lists.
    forwards: RefCell<Vec<PortForward>>,
    /// Why the core refuses to open or end a forward, if it does.
    forward_refusal: Cell<Option<ForwardProblem>>,
}

impl FakeCore {
    /// Lets the pane on a host that was asked for as number `at` among the
    /// ones that wait be opened now, and says which pane it became.
    fn open_held_host_pane(&self, at: usize) -> u64 {
        let answer = self.held_host_panes.borrow_mut().remove(at);
        self.panes_opened.set(self.panes_opened.get() + 1);
        let pane = self.panes_opened.get();
        let _ = answer.send(Response::PaneOpened { pane: PaneId(pane) });
        pane
    }

    /// Answers the oldest request to type that waits.
    fn answer_held_typing(&self, response: Response) {
        let answer = self.held_typings.borrow_mut().remove(0);
        let _ = answer.send(response);
    }

    /// The requests since the last call, without the resizes that every
    /// repaint may add.
    fn vault_status(&self) -> VaultStatus {
        self.vault.get().unwrap_or(VaultStatus::Locked)
    }

    /// Whether a way in that is given once more is one: the master
    /// password of this vault.
    fn proves(&self, proof: &VaultProof) -> bool {
        matches!(proof, VaultProof::Master { master } if master.expose() == MASTER)
    }

    /// The answer the core gives where a proof is none.
    fn wrong_proof() -> Response {
        Response::Error {
            code: ErrorCode::WrongSecret,
            message: "this is no way into the vault".into(),
        }
    }

    /// The ways into the vault as the core lists them.
    fn vault_ways(&self) -> Response {
        Response::VaultWays {
            name: VAULT.to_owned(),
            ways: self.ways.borrow().clone(),
        }
    }

    fn take(&self) -> Vec<Request> {
        self.requests
            .borrow_mut()
            .drain(..)
            .filter(|request| {
                // Nor the questions about the sessions on a host, which
                // every change to its panes may add.
                // Nor the questions about the vault and the ways into it
                // that come with every list of profiles.
                // Nor the question about what the agents do, which is
                // asked again and again for as long as the window is
                // there.
                !matches!(
                    request,
                    Request::Resize { .. }
                        | Request::ListSessionsOnHost { .. }
                        | Request::DescribeSessionsOnHost { .. }
                        // Nor whether the connection to a host stands,
                        // asked on a clock while a host without a pane is
                        // listed (counted in `connection_questions`).
                        | Request::HostConnected { .. }
                        // Nor those about the sessions of this machine
                        // without a pane, for the same reason (counted in
                        // `here_questions`).
                        | Request::ListSessionsWithoutPane {}
                        | Request::DescribeSessionsWithoutPane {}
                        // Nor where the shells of the sessions of this
                        // machine work, asked in the round of the branches.
                        | Request::SessionDirectories {}
                        | Request::Vault {}
                        | Request::VaultWays {}
                        // Asked with them: whether a keyring is there.
                        | Request::SecretSources {}
                        // And what Mimir holds in it, asked with them.
                        | Request::KeyringEntries {}
                        // Asked with them for the page Settings: what the
                        // panes run in.
                        | Request::PaneRuntimes {}
                        | Request::Agents {}
                        // Nor the question where in Git the panes work,
                        // which is asked again and again as well.
                        | Request::PaneBranches {}
                        // Nor what runs in their foreground, asked with it.
                        | Request::PaneForegrounds {}
                        // Nor the load of their hosts, asked with it too.
                        | Request::PaneLoads {}
                        // Nor the question what can be offered for a host
                        // that keeps no session, which comes with every
                        // such pane: it changes nothing (counted in
                        // `tmux_offers_asked`).
                        | Request::TmuxOffer { .. }
                        // Nor the questions how the hooks of the hosts
                        // stand, which come with every connect and every
                        // round of the agents, and the settings file on a
                        // host (counted in `host_files_asked`).
                        | Request::ListHostHooks {}
                        // And how the checking hook stands, asked with
                        // them ("Hooks prüfen (PreToolUse)").
                        | Request::ListChecks {}
                        | Request::HostHooksFile { .. }
                        // Nor what this machine can do, asked with them.
                        | Request::Host {}
                        // Nor how the record of the agents stands, asked
                        // when the page "Hooks" opens ("Aufzeichnung der
                        // Agenten").
                        | Request::RecordStatus {}
                        // Nor the list of the port forwards, which the page
                        // "SSH" asks for whenever it is shown.
                        | Request::ListForwards {}
                        // Nor the list of the SSH keys of Mimir, asked with
                        // it and whenever a key changed.
                        | Request::ListSshKeys {}
                )
            })
            .collect()
    }
}

impl CoreClient for FakeCore {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        // A pane that is asked for in one runtime is noted as every other
        // pane, and the runtime beside it (`opened_in`).
        let request = match request {
            Request::OpenPaneIn {
                runtime,
                command,
                directory,
                session,
                columns,
                rows,
            } => {
                self.opened_in.borrow_mut().push(runtime);
                if let Some(why) = self.no_box.get() {
                    let link = (why == mimir_proto::WhyNoBox::LinkOnTheWay)
.then(|| "/home/u/planted".to_owned());
                    return Box::pin(std::future::ready(Response::NoBox { why, link }));
                }
                Request::OpenPane {
                    command,
                    directory,
                    session,
                    columns,
                    rows,
                }
            }
            other => other,
        };
        if matches!(request, Request::UploadToPane { .. }) && self.upload_hangs.get() {
            self.requests.borrow_mut().push(request);
            return Box::pin(std::future::pending());
        }
        if matches!(request, Request::OpenSshPane { .. }) && self.host_pane_hangs.get() {
            self.requests.borrow_mut().push(request);
            return Box::pin(std::future::pending());
        }
        if matches!(request, Request::VaultLocking {}) && self.locking_hangs.get() {
            self.requests.borrow_mut().push(request);
            return Box::pin(std::future::pending());
        }
        if matches!(request, Request::OpenSshPane { .. }) && self.host_panes_held.get() {
            let (answer, answered) = tokio::sync::oneshot::channel();
            self.held_host_panes.borrow_mut().push(answer);
            self.requests.borrow_mut().push(request);
            return Box::pin(async move { answered.await.unwrap_or(Response::Done) });
        }
        if matches!(request, Request::TypeResume { .. }) && self.typing_held.get() {
            let (answer, answered) = tokio::sync::oneshot::channel();
            self.held_typings.borrow_mut().push(answer);
            self.requests.borrow_mut().push(request);
            return Box::pin(async move { answered.await.unwrap_or(Response::Done) });
        }
        if matches!(request, Request::AddVaultKey { .. }) && self.key_hangs.get() {
            self.requests.borrow_mut().push(request);
            return Box::pin(std::future::pending());
        }
        if let Request::Agent { pane, .. } = &request {
            if self.agent_hangs_for.get() == Some(pane.0) {
                let (answer, answered) = tokio::sync::oneshot::channel();
                *self.held_agent.borrow_mut() = Some(answer);
                self.requests.borrow_mut().push(request);
                return Box::pin(async move { answered.await.unwrap_or(Response::Done) });
            }
        }
        let response = match &request {
            Request::UploadToPane { .. } => match self.upload_fails.borrow().clone() {
                Some(message) => Response::Error {
                    code: ErrorCode::Unavailable,
                    message,
                },
                None => Response::Uploaded {
                    path: "/home/dev/.cache/mimir/paste/drop-1-ab-shot.png".into(),
                },
            },
            Request::OpenPane { .. } if self.opening_fails.get() => Response::Error {
                code: ErrorCode::Spawn,
                message: "no such program".into(),
            },
            Request::OpenPane {
                session: Some(_), ..
            } if self.tmux_missing.get() => Response::Error {
                code: ErrorCode::Spawn,
                message: "tmux is not installed: tmux was not found".into(),
            },
            Request::OpenSshPane { .. } if self.opening_fails.get() => Response::Error {
                code: ErrorCode::Spawn,
                message: "ssh was not found".into(),
            },
            Request::TestSshProfile { .. } if self.connection_stands.get() => {
                Response::ConnectionStands {}
            }
            Request::ImportGoKnownHosts {} => self
                .old_known_hosts
                .borrow()
                .clone()
                .unwrap_or(Response::Done),
            Request::KnownHosts {} => self.known_hosts.borrow().clone().unwrap_or(Response::Done),
            Request::ChangedHostKey { .. } => {
                self.changed_key.borrow().clone().unwrap_or(Response::Done)
            }
            Request::RemoveHostKey { .. } => {
                self.removed_key.borrow().clone().unwrap_or(Response::Done)
            }
            // A key on a hardware key is made in a pane of its own; a test
            // of a connection has one too.
            Request::OpenPane { .. }
            | Request::OpenSshPane { .. }
            | Request::TestSshProfile { .. }
            | Request::AnswerOtherKeys { .. }
            | Request::ConnectUnconfirmed { .. }
            | Request::MakeHardwareSshKey { .. } => {
                self.panes_opened.set(self.panes_opened.get() + 1);
                Response::PaneOpened {
                    pane: PaneId(self.panes_opened.get()),
                }
            }
            Request::Input { .. } | Request::Paste { .. } if self.input_refused.get() => {
                Response::Error {
                    code: ErrorCode::Busy,
                    message: "the program does not read its input".into(),
                }
            }
            Request::Paste {
                confirmed: false, ..
            } if self.paste_needs_confirmation.get() => Response::PasteNeedsConfirmation,
            Request::ListProfiles {} if self.profiles_busy.get() => Response::Error {
                code: ErrorCode::Busy,
                message: "too many requests wait".into(),
            },
            Request::ListProfiles {} => Response::Profiles {
                profiles: self.profiles.borrow().clone(),
                damaged: self.profiles_damaged.get(),
            },
            Request::SaveProfile { .. } | Request::SaveProfileForm { .. }
                if !self.profile_problems.borrow().is_empty() =>
            {
                Response::ProfileRefused {
                    problems: self.profile_problems.borrow().clone(),
                }
            }
            Request::SaveProfile { profile } | Request::SaveProfileForm { profile, .. } => {
                let mut stored = (**profile).clone();
                let mut profiles = self.profiles.borrow_mut();
                if stored.id.is_empty() {
                    stored.id = format!("{:032x}", profiles.len() + 1);
                }
                profiles.retain(|other| other.id != stored.id);
                profiles.push(stored.clone());
                Response::ProfileSaved {
                    profile: Box::new(stored),
                }
            }
            Request::DeleteProfile { id } => {
                self.profiles.borrow_mut().retain(|other| &other.id != id);
                Response::Done
            }
            Request::ListKeys {} => Response::Keys {
                keys: self.keys.borrow().clone(),
            },
            Request::ListSshKeys {} => Response::SshKeys {
                keys: self.ssh_keys.borrow().clone(),
            },
            Request::Vault {} => Response::Vault {
                status: self.vault_status(),
                kept: self.kept.borrow().clone(),
                shell_settings: Vec::new(),
            },
            Request::SetUpVault { .. } if self.vault_status() == VaultStatus::NotSetUp => {
                self.vault.set(Some(VaultStatus::Unlocked));
                Response::Done
            }
            Request::SetUpVault { .. } => Response::Error {
                code: ErrorCode::Invalid,
                message: "the vault is set up already".into(),
            },
            Request::UnlockVault { master } if master.expose() == MASTER => {
                self.vault.set(Some(VaultStatus::Unlocked));
                Response::Done
            }
            Request::UnlockVault { .. } => Response::Error {
                code: ErrorCode::WrongSecret,
                message: "this is not the master password of the vault".into(),
            },
            Request::LockVault {} => {
                self.vault.set(Some(VaultStatus::Locked));
                Response::Done
            }
            Request::StoreSecret { profile, slot, .. }
                if self.vault_status() == VaultStatus::Unlocked =>
            {
                self.kept.borrow_mut().push(KeptSecret {
                    profile: profile.clone(),
                    slot: *slot,
                });
                Response::Done
            }
            Request::StoreSecret { .. } => Response::Error {
                code: ErrorCode::Locked,
                message: "the vault is locked".into(),
            },
            Request::ForgetSecret { profile, slot } => {
                self.kept
                    .borrow_mut()
                    .retain(|kept| !(kept.profile == *profile && kept.slot == *slot));
                Response::Done
            }
            Request::VaultWays {} => self.vault_ways(),
            Request::VaultLocking {} if self.locking_busy.get() > 0 => {
                self.locking_busy.set(self.locking_busy.get() - 1);
                Response::Error {
                    code: ErrorCode::Busy,
                    message: "too many requests wait".into(),
                }
            }
            // Mimir's memory is protected, so the vault may be opened: the
            // page asks for no secret before it was told.
            Request::VaultLocking {} => Response::VaultLocking {
                locking: mimir_proto::VaultLocking {
                    auto_lock: mimir_proto::VaultAutoLock::default(),
                    locks_in_seconds: None,
                    failed_attempts: 0,
                    password_wait_seconds: 0,
                    password_closed: false,
                    suspend_watched: true,
                    screen_lock_watched: true,
                    screen_saver_watched: false,
                    screen_lock_heard: false,
                    held_instead: None,
                    screen_lock_not_asked: false,
                    memory: mimir_proto::VaultMemory::PROTECTED,
                },
            },
            Request::HardwareKey {} => Response::HardwareKey {
                status: self.key.get().unwrap_or(KeyStatus::NoKey),
            },
            Request::UnlockVaultWithKey { .. } => {
                let said = self.key_answer.borrow_mut().take();
                said.unwrap_or_else(|| {
                    self.vault.set(Some(VaultStatus::Unlocked));
                    Response::Vault {
                        status: VaultStatus::Unlocked,
                        kept: self.kept.borrow().clone(),
                        shell_settings: Vec::new(),
                    }
                })
            }
            // Any way in may set a further one. A stand-in: it keeps no
            // proof, and takes one from before as what it says it is.
            Request::ProveForVaultKey { pin, .. } | Request::SetMasterByKey { pin, .. }
                if pin.expose() != PIN =>
            {
                Self::wrong_proof()
            }
            Request::ProveForVaultKey { .. } => Response::VaultProofKept { seconds: 120 },
            Request::ForgetVaultProof {} => Response::Done,
            Request::SetMasterByKey { .. } => {
                let mut ways = self.ways.borrow_mut();
                let has_one = |way: &VaultWay| way.kind == VaultWayKind::MasterPassword;
                if !ways.iter().any(has_one) {
                    ways.push(VaultWay {
                        id: "w-master-set".to_owned(),
                        kind: VaultWayKind::MasterPassword,
                        name: String::new(),
                    });
                }
                Response::Done
            }
            Request::AddVaultKey { proof, .. }
                if !matches!(proof, VaultProof::Before {}) && !self.proves(proof) =>
            {
                Self::wrong_proof()
            }
            Request::AddVaultKey { name, .. } => {
                let said = self.key_answer.borrow_mut().take();
                said.unwrap_or_else(|| {
                    let number = self.ways.borrow().len();
                    self.ways.borrow_mut().push(VaultWay {
                        id: format!("w-key-{number}"),
                        kind: VaultWayKind::HardwareKey,
                        name: name.clone(),
                    });
                    self.vault_ways()
                })
            }
            Request::KeepOnlyVaultWays { proof, .. } if !self.proves(proof) => Self::wrong_proof(),
            Request::KeepOnlyVaultWays { drop, .. } => {
                self.ways.borrow_mut().retain(|way| !drop.contains(&way.id));
                self.vault_ways()
            }
            Request::RemoveVaultWay { proof, .. } if !self.proves(proof) => Self::wrong_proof(),
            Request::RemoveVaultWay { .. } if self.too_few_ways.get() => Response::Error {
                code: ErrorCode::TooFewWays,
                message: "too few ways into the vault would be left".into(),
            },
            Request::RemoveVaultWay { way, .. } => {
                self.ways.borrow_mut().retain(|other| other.id != *way);
                self.vault_ways()
            }
            Request::ChangeMasterPassword { old, .. } if old.expose() == MASTER => Response::Done,
            Request::ChangeMasterPassword { .. } => Response::Error {
                code: ErrorCode::WrongSecret,
                message: "this is not the master password of the vault".into(),
            },
            Request::DeleteVault { proof, .. } if !self.proves(proof) => Self::wrong_proof(),
            Request::DeleteVault { name, .. } if name != VAULT => Response::Error {
                code: ErrorCode::Invalid,
                message: "this is not the name of the vault".into(),
            },
            Request::DeleteVault { .. } => {
                self.vault.set(Some(VaultStatus::NotSetUp));
                self.kept.borrow_mut().clear();
                self.ways.borrow_mut().clear();
                Response::Vault {
                    status: VaultStatus::NotSetUp,
                    kept: Vec::new(),
                    shell_settings: Vec::new(),
                }
            }
            Request::ImportGoProfiles {} => match self.old_profiles.borrow().clone() {
                Some(Ok(found)) => {
                    let added = found.len() as u32;
                    self.profiles.borrow_mut().extend(found);
                    Response::ProfilesImported {
                        added,
                        known: 1,
                        skipped: 2,
                        to_adjust: Vec::new(),
                        left_behind: Vec::new(),
                    }
                }
                Some(Err(message)) => Response::Error {
                    code: ErrorCode::Unavailable,
                    message,
                },
                None => Response::Done,
            },
            Request::CopyProductionProfiles {} => match self.old_profiles.borrow().clone() {
                Some(Ok(found)) => Response::ProfilesImported {
                    added: found.len() as u32,
                    known: 1,
                    skipped: 2,
                    to_adjust: Vec::new(),
                    left_behind: Vec::new(),
                },
                Some(Err(message)) => Response::Error {
                    code: ErrorCode::Unavailable,
                    message,
                },
                None => Response::Done,
            },
            Request::ListForwards {} => Response::Forwards {
                forwards: self.forwards.borrow().clone(),
            },
            Request::AddForward { .. } | Request::RemoveForward { .. } => {
                match self.forward_refusal.get() {
                    Some(problem) => Response::ForwardRefused { problem },
                    None => Response::Done,
                }
            }
            Request::ListSessionsOnHost { .. } => {
                self.host_questions.set(self.host_questions.get() + 1);
                Response::SessionsOnHost {
                    connected: !self.host_gone.get(),
                    sessions: if self.host_gone.get() {
                        Vec::new()
                    } else {
                        self.on_host.borrow().clone()
                    },
                }
            }
            Request::DescribeSessionsOnHost { .. } => {
                self.host_questions.set(self.host_questions.get() + 1);
                let about = self.about.borrow();
                let sessions = if self.host_gone.get() {
                    Vec::new()
                } else {
                    self.on_host
                        .borrow()
                        .iter()
                        .map(|name| {
                            about
                                .iter()
                                .find(|known| known.session == *name)
                                .cloned()
                                .unwrap_or(SessionOnHost {
                                    session: name.clone(),
                                    program: None,
                                    age_seconds: None,
                                    directory: None,
                                    attached: false,
                                })
                        })
                        .collect()
                };
                Response::SessionsOnHostDescribed {
                    connected: !self.host_gone.get(),
                    sessions,
                }
            }
            Request::HostConnected { .. } => {
                self.connection_questions
                    .set(self.connection_questions.get() + 1);
                Response::HostConnection {
                    connected: !self.host_gone.get(),
                }
            }
            Request::ListSessionsWithoutPane {} => {
                self.here_questions.set(self.here_questions.get() + 1);
                Response::Sessions {
                    sessions: self.here.borrow().clone(),
                }
            }
            Request::DescribeSessionsWithoutPane {} => {
                self.here_questions.set(self.here_questions.get() + 1);
                let about = self.about.borrow();
                let sessions = self
                    .here
                    .borrow()
                    .iter()
                    .map(|name| {
                        about
                            .iter()
                            .find(|known| known.session == *name)
                            .cloned()
                            .unwrap_or(SessionOnHost {
                                session: name.clone(),
                                program: None,
                                age_seconds: None,
                                directory: None,
                                attached: false,
                            })
                    })
                    .collect();
                Response::SessionsOnHostDescribed {
                    connected: true,
                    sessions,
                }
            }
            Request::SessionDirectories {} => Response::SessionDirectories {
                directories: self.directories.borrow().clone(),
            },
            Request::ReopenPane { .. } if self.tmux_missing.get() => Response::Error {
                code: ErrorCode::Spawn,
                message: "tmux is not installed: tmux was not found".into(),
            },
            // The box of a pane that comes back can fail like any other.
            Request::ReopenPane { .. } if self.no_box.get().is_some() => Response::NoBox {
                why: self.no_box.get().unwrap(),
                link: None,
            },
            Request::ReopenPane { .. } => {
                self.panes_opened.set(self.panes_opened.get() + 1);
                Response::PaneReopened {
                    pane: PaneId(self.panes_opened.get()),
                    anew: !self.reopen_found.get(),
                    at_home: self.reopen_at_home.get(),
                }
            }
            Request::EndSession { .. } => match self.ending_fails.borrow().clone() {
                Some(message) => Response::Error {
                    code: ErrorCode::Unavailable,
                    message,
                },
                None => Response::Done,
            },
            Request::EndHostSession { .. } => match self.ending_fails.borrow().clone() {
                Some(message) => Response::Error {
                    code: ErrorCode::Unavailable,
                    message,
                },
                None => Response::Done,
            },
            Request::ReadRecord { .. } => Response::Record {
                entries: Vec::new(),
                complete: true,
                damaged: Default::default(),
                other: Default::default(),
            },
            Request::ReadPane { .. } => Response::PaneContent {
                text: self.content.borrow().clone(),
                columns: 80,
                rows: 24,
                complete: true,
                marker: None,
                blanked: 0,
            },
            Request::Agents {} => {
                self.states_asked.set(self.states_asked.get() + 1);
                if self.agents_unknown.get() {
                    Response::Error {
                        code: ErrorCode::Unavailable,
                        message: "the look at the agents did not come to an end".into(),
                    }
                } else {
                    Response::Agents {
                        agents: self.states.borrow().clone(),
                    }
                }
            }
            Request::PaneForegrounds {} => Response::PaneForegrounds {
                foregrounds: self.foregrounds.borrow().clone(),
            },
            Request::PaneLoads {} => Response::PaneLoads {
                loads: self.loads.borrow().clone(),
            },
            Request::PaneBranches {} => {
                self.branches_asked.set(self.branches_asked.get() + 1);
                Response::PaneBranches {
                    branches: self.branches.borrow().clone(),
                }
            }
            Request::Agent { .. } if self.agents_unknown.get() => Response::Error {
                code: ErrorCode::Unavailable,
                message: "what runs in this pane cannot be told".into(),
            },
            Request::Agent { pane, known } => {
                let agent = self.agents.borrow().get(&pane.0).cloned();
                let stamp = agent
                    .as_ref()
                    .and_then(|agent| agent.session.as_ref())
                    .map(|session| &session.stamp);
                // As the core does: a session in the state the asker
                // knows is not sent again.
                if known.is_some() && known.as_ref() == stamp {
                    Response::AgentUnchanged
                } else {
                    Response::Agent { agent }
                }
            }
            Request::TmuxOffer { .. } => {
                self.tmux_offers_asked.set(self.tmux_offers_asked.get() + 1);
                Response::TmuxOffer {
                    offer: self.tmux_offer.borrow().clone(),
                }
            }
            Request::ShellWaits { .. } if self.shell_waits.get().is_some() => {
                Response::ShellWaits {
                    waits: self.shell_waits.get().flatten(),
                }
            }
            Request::AgentInFront { .. } => Response::AgentInFront {
                front: self.in_front.borrow().clone(),
            },
            Request::PaneRemote { .. } => Response::PaneRemote {
                remote: self.remote.borrow().clone(),
            },
            Request::ClosePane { .. } if self.close_fails.get() => Response::Error {
                code: ErrorCode::Invalid,
                message: "not closed".to_owned(),
            },
            Request::DetachPane { .. } => match self.detach_fails.borrow().clone() {
                Some(message) => Response::Error {
                    code: ErrorCode::Invalid,
                    message,
                },
                None => Response::Done,
            },
            Request::Host {} => match self.local_hooks.get() {
                Some(hooks) => Response::Host {
                    name: "pi5".to_owned(),
                    capabilities: mimir_proto::HostCapabilities {
                        hooks,
                        ..Default::default()
                    },
                },
                None => Response::Done,
            },
            Request::ListHostHooks {} => Response::HostHooksList {
                hosts: self.host_hooks.borrow().clone(),
            },
            Request::HostHooksFile { .. } => {
                self.host_files_asked.set(self.host_files_asked.get() + 1);
                match self.host_file.borrow().clone() {
                    Some(file) => Response::HostHooksFile {
                        file: Box::new(file),
                    },
                    None => Response::Error {
                        code: ErrorCode::Unavailable,
                        message: "no connection to the host".into(),
                    },
                }
            }
            Request::PlanHostHooks { .. } => match self.host_plan.borrow().clone() {
                Some(plan) => Response::HostHooksPlan {
                    plan: Box::new(plan),
                },
                None => Response::Error {
                    code: ErrorCode::Unavailable,
                    message: "no connection to the host".into(),
                },
            },
            Request::AgentSessions { .. } => {
                self.past_sessions
                    .borrow()
                    .clone()
                    .unwrap_or(Response::AgentSessions {
                        connected: true,
                        readable: true,
                        sessions: Vec::new(),
                        more: 0,
                    })
            }
            Request::TypeResume { expected, .. }
                if self.resume_expects.borrow().as_ref().is_some_and(|now| {
                    expected.as_ref().map(mimir_proto::Said::as_str) != Some(now.as_str())
                }) =>
            {
                Response::Error {
                    code: ErrorCode::Invalid,
                    message: "the session names another directory than the line that was shown"
                        .to_owned(),
                }
            }
            Request::TypeResume { .. } => self
                .resume_answers
                .borrow_mut()
                .pop_front()
                .unwrap_or(Response::Done),
            Request::IsolatedPaneRecords {} => self.isolated_records.borrow().clone().unwrap_or(
                Response::IsolatedPaneRecords {
                    records: Vec::new(),
                    more: false,
                    usable: true,
                    known_since_ms: None,
                    unsealed: false,
                },
            ),
            Request::InstallTmux { .. } => match self.install_fails.borrow().clone() {
                Some(message) => Response::Error {
                    code: ErrorCode::Unavailable,
                    message,
                },
                None => Response::Done,
            },
            _ => Response::Done,
        };
        self.requests.borrow_mut().push(request);
        Box::pin(std::future::ready(response))
    }

    fn send_for_client(&self, request: Request) -> Pin<Box<dyn Future<Output = Response>>> {
        self.for_clients.borrow_mut().push(request.clone());
        self.send(request)
    }
}

/// Writes down the addresses the window hands on, and opens none.
#[derive(Default)]
struct OpenedLinks {
    urls: RefCell<Vec<String>>,
}

impl mimir_ui::link_opener::LinkOpener for OpenedLinks {
    fn open(&self, url: &str) {
        self.urls.borrow_mut().push(url.to_owned());
    }
}

/// What the window hands on to the system from now on.
fn links_opened(setup: &mut Setup) -> Rc<OpenedLinks> {
    let opened = Rc::new(OpenedLinks::default());
    let opener = opened.clone();
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.set_link_opener(opener);
    });
    opened
}

struct Setup<'a> {
    core: Rc<FakeCore>,
    workspace: Entity<Workspace>,
    cx: &'a mut VisualTestContext,
}

impl Setup<'_> {
    fn event(&mut self, event: Event) {
        self.workspace.update_in(self.cx, |workspace, window, cx| {
            workspace.handle_event(event, window, cx)
        });
        self.cx.run_until_parked();
    }

    /// Lets the core announce the pane the workspace asked for last.
    fn announce(&mut self, pane: u64) {
        self.event(Event::PaneOpened {
            pane: PaneId(pane),
            columns: 80,
            rows: 24,
        });
    }

    fn shape(&mut self) -> String {
        fn shape(node: &Node<PaneId>) -> String {
            match node {
                Node::Pane(id) => id.to_string(),
                Node::Split { axis, children, .. } => {
                    let (open, close) = if *axis == Axis::Row {
                        ('[', ']')
                    } else {
                        ('{', '}')
                    };
                    let inner: Vec<String> = children.iter().map(shape).collect();
                    format!("{open}{}{close}", inner.join(" "))
                }
            }
        }
        self.workspace.read_with(self.cx, |workspace, _| {
            workspace.tree().root().map(shape).unwrap_or_default()
        })
    }

    fn active(&mut self) -> Option<PaneId> {
        self.workspace
            .read_with(self.cx, |workspace, _| workspace.active_pane())
    }

    fn row(&mut self, pane: u64, row: i32) -> String {
        self.workspace.read_with(self.cx, |workspace, cx| {
            let view = workspace.pane_view(PaneId(pane)).expect("the pane exists");
            view.read(cx).terminal().row_text(row)
        })
    }

    /// Opens a pane to the right of the active one; the new pane is active.
    fn split_right(&mut self, pane: u64) {
        self.cx.dispatch_action(SplitRight);
        self.announce(pane);
        self.core.take();
    }

    /// Opens a pane below the active one; the new pane is active.
    fn split_down(&mut self, pane: u64) {
        self.cx.dispatch_action(SplitDown);
        self.announce(pane);
        self.core.take();
    }

    /// Where the workspace says a pane is, its header included.
    fn pane_bounds(&mut self, pane: u64) -> Bounds<Pixels> {
        self.workspace
            .read_with(self.cx, |workspace, _| workspace.pane_bounds(PaneId(pane)))
            .expect("the pane was painted")
    }

    fn header_bounds(&mut self, pane: u64) -> Bounds<Pixels> {
        self.workspace
            .read_with(self.cx, |workspace, _| {
                workspace.header_bounds(PaneId(pane))
            })
            .expect("the pane was painted")
    }

    /// The middle of the header of a pane.
    fn header(&mut self, pane: u64) -> Point<Pixels> {
        self.header_bounds(pane).center()
    }

    /// A point well inside the part of a pane that belongs to one side.
    fn zone(&mut self, pane: u64, edge: Edge) -> Point<Pixels> {
        let bounds = self.pane_bounds(pane);
        let center = bounds.center();
        match edge {
            Edge::Left => point(bounds.left() + bounds.size.width * 0.1, center.y),
            Edge::Right => point(bounds.right() - bounds.size.width * 0.1, center.y),
            Edge::Top => point(center.x, bounds.top() + bounds.size.height * 0.1),
            Edge::Bottom => point(center.x, bounds.bottom() - bounds.size.height * 0.1),
        }
    }

    /// Where the grid of a pane was painted.
    fn grid(&mut self, pane: u64) -> Bounds<Pixels> {
        self.workspace.read_with(self.cx, |workspace, cx| {
            let view = workspace.pane_view(PaneId(pane)).expect("the pane exists");
            let geometry = view.read(cx).geometry().expect("the pane was painted");
            geometry.bounds
        })
    }

    fn has_selection(&mut self, pane: u64) -> bool {
        self.workspace.read_with(self.cx, |workspace, cx| {
            let view = workspace.pane_view(PaneId(pane)).expect("the pane exists");
            view.read(cx).selection().is_some()
        })
    }

    /// The shares of every split, the outermost first.
    fn shares(&mut self) -> Vec<Vec<f32>> {
        fn collect(node: &Node<PaneId>, all: &mut Vec<Vec<f32>>) {
            if let Node::Split {
                children, shares, ..
            } = node
            {
                all.push(shares.clone());
                for child in children {
                    collect(child, all);
                }
            }
        }
        self.workspace.read_with(self.cx, |workspace, _| {
            let mut all = Vec::new();
            if let Some(root) = workspace.tree().root() {
                collect(root, &mut all);
            }
            all
        })
    }

    /// The marks where a dragged pane would go, in logical pixels.
    fn drop_zones(&mut self) -> Vec<Bounds<Pixels>> {
        let color: Hsla = gpui::rgba(DROP_ZONE).into();
        self.cx.update(|window, _| {
            let scale = window.scale_factor();
            window
                .painted_quads()
                .iter()
                .filter(|quad| quad.background.as_solid() == Some(color))
                .map(|quad| quad.bounds.map(|value| Pixels::from(value.0 / scale)))
                .collect()
        })
    }

    fn press(&mut self, position: Point<Pixels>) {
        self.cx
            .simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
    }

    /// Moves the pointer with the left button held.
    fn drag_to(&mut self, position: Point<Pixels>) {
        self.cx
            .simulate_mouse_move(position, MouseButton::Left, Modifiers::none());
    }

    /// Moves the pointer with the left button held through these places
    /// without a frame being painted between them. A pointer reports
    /// faster than a window repaints, most of all on a slow machine; the
    /// test window repaints after every single event otherwise.
    fn drag_through_within_a_frame(&mut self, positions: &[Point<Pixels>]) {
        self.cx.update(|window, cx| {
            for position in positions {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: *position,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            }
        });
    }

    fn release(&mut self, position: Point<Pixels>) {
        self.cx
            .simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    }

    /// Moves the pointer with no button held.
    fn move_to(&mut self, position: Point<Pixels>) {
        self.cx
            .simulate_mouse_move(position, None, Modifiers::none());
    }
}

/// Whether two positions are the same but for rounding to device pixels.
fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 1.
}

/// Whether two rectangles are the same but for rounding to device pixels.
fn same(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    near(a.left(), b.left())
        && near(a.top(), b.top())
        && near(a.right(), b.right())
        && near(a.bottom(), b.bottom())
}

fn input(pane: u64, bytes: &[u8]) -> Request {
    Request::Input {
        pane: PaneId(pane),
        bytes: bytes.to_vec(),
    }
}

/// Panes 1 and 2 side by side; pane 2 has the keyboard.
fn open_two(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open(cx);
    setup.split_right(2);
    setup
}

/// Panes 1, 2 and 3 side by side; pane 3 has the keyboard.
fn open_three(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open_two(cx);
    setup.split_right(3);
    setup
}

/// Pane 1 on the left, panes 2 and 3 above each other on the right; pane 3
/// has the keyboard.
fn open_one_beside_two(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open_two(cx);
    setup.split_down(3);
    setup
}

/// A workspace whose first pane, pane 1, is open.
fn open(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open_without_pane(cx);
    setup.announce(1);
    setup.core.take();
    setup
}

/// Plays the owner of the gate where a test has none: every isolation the
/// user confirmed to end is let go (`WorkspaceEvent::LiftWanted`).
fn the_gate_lets_go(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        cx.subscribe(workspace, |workspace, event: &WorkspaceEvent, cx| {
            if let WorkspaceEvent::LiftWanted { pane, number } = event {
                workspace.update(cx, |workspace, cx| {
                    workspace.lift_decided(*pane, *number, Ok(()), cx)
                });
            }
        })
        .detach();
    });
}

fn open_without_pane(cx: &mut TestAppContext) -> Setup<'_> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::new(client, FirstPanes::Plain, window, cx));
    the_gate_lets_go(&workspace, cx);
    cx.run_until_parked();
    Setup {
        core,
        workspace,
        cx,
    }
}

/// A workspace that keeps its panes in tmux sessions, started when the
/// given sessions were there already.
fn open_with_sessions<'a>(
    cx: &'a mut TestAppContext,
    sessions: &[&str],
    tmux_missing: bool,
) -> Setup<'a> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    core.tmux_missing.set(tmux_missing);
    let client: Rc<dyn CoreClient> = core.clone();
    let sessions = sessions.iter().map(|name| name.to_string()).collect();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(client, FirstPanes::Sessions(sessions), window, cx)
    });
    the_gate_lets_go(&workspace, cx);
    cx.run_until_parked();
    Setup {
        core,
        workspace,
        cx,
    }
}

/// The sessions of the panes asked for so far, in order.
fn sessions_asked_for(requests: &[Request]) -> Vec<Option<String>> {
    requests
        .iter()
        .filter_map(|request| match request {
            Request::OpenPane { session, .. } => Some(session.clone()),
            _ => None,
        })
        .collect()
}

/// Drags pane 1 of three panes side by side onto a side of pane 3 and
/// returns the arrangement that comes of it.
fn drop_pane_1_on_pane_3(cx: &mut TestAppContext, edge: Edge) -> String {
    let mut setup = open_three(cx);
    assert_eq!(setup.shape(), "[1 2 3]");
    let header = setup.header(1);
    let zone = setup.zone(3, edge);

    setup.press(header);
    setup.drag_to(zone);
    setup.release(zone);

    assert_eq!(setup.active(), Some(PaneId(1)), "it is active");
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [input(1, b"x")],
        "it has the keyboard, and the core was not asked about the move"
    );
    setup.shape()
}

/// The panes the sidebar lists, with what it calls them, and the one it
/// picks out.
fn sidebar_of(setup: &mut Setup) -> (Vec<(u64, String)>, Option<PaneId>) {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let sidebar = workspace.sidebar().read(cx);
        let rows = sidebar
            .overview()
            .hosts
            .iter()
            .flat_map(|host| &host.directories)
            .flat_map(|directory| &directory.rows)
            .map(|row| (row.pane.0, row.label.clone()))
            .collect();
        (rows, sidebar.active())
    })
}

/// The words of the tags of a pane's row in the sidebar ("isolated" is a
/// tag, not a part of the label).
fn sidebar_tags_of(setup: &mut Setup, pane: u64) -> Vec<String> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let sidebar = workspace.sidebar().read(cx);
        sidebar
            .overview()
            .hosts
            .iter()
            .flat_map(|host| &host.directories)
            .flat_map(|directory| &directory.rows)
            .filter(|row| row.pane.0 == pane)
            .flat_map(|row| row.tags.iter().map(|tag| tag.text.clone()))
            .collect()
    })
}

/// Lets as much time pass as lies between two questions about where in
/// Git the panes work.
fn a_branch_round(setup: &mut Setup) {
    setup
        .cx
        .executor()
        .advance_clock(workspace::BRANCHES_EVERY + std::time::Duration::from_millis(50));
    setup.cx.run_until_parked();
}

/// A pane on a branch, as the core says it.
fn on_branch(pane: u64, name: &str) -> PaneBranch {
    PaneBranch {
        pane: PaneId(pane),
        head: GitHead {
            at: GitAt::Branch {
                name: name.to_owned(),
            },
            worktree: None,
        },
        top: None,
    }
}

/// What the core says runs in the foreground of a pane.
fn in_front(pane: u64, program: Option<&str>, directory: Option<&str>) -> PaneForeground {
    PaneForeground {
        pane: PaneId(pane),
        program: program.map(str::to_owned),
        directory: directory.map(str::to_owned),
    }
}

/// How wide the sidebar is: where the panes begin.
fn sidebar_width(setup: &mut Setup) -> Pixels {
    setup.pane_bounds(1).left()
}

/// A point on the edge between the sidebar and the panes.
fn sidebar_edge(setup: &mut Setup) -> Point<Pixels> {
    let pane = setup.pane_bounds(1);
    point(pane.left(), pane.top() + px(200.))
}

/// The panes that are minimised, the one minimised last at the end.
fn minimised(setup: &mut Setup) -> Vec<u64> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .minimized_panes()
            .iter()
            .map(|pane| pane.0)
            .collect()
    })
}

/// The pane that has the room of all panes, if one has.
fn zoomed(setup: &mut Setup) -> Option<PaneId> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.zoomed_pane())
}

/// The panes the sidebar marks as minimised.
fn minimised_in_the_sidebar(setup: &mut Setup) -> Vec<u64> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let sidebar = workspace.sidebar().read(cx);
        sidebar
            .overview()
            .hosts
            .iter()
            .flat_map(|host| &host.directories)
            .flat_map(|directory| &directory.rows)
            .filter(|row| row.minimized)
            .map(|row| row.pane.0)
            .collect()
    })
}

/// Where a button in the header of a pane is, if the header shows it.
fn button(setup: &mut Setup, pane: u64, button: HeaderButton) -> Option<Bounds<Pixels>> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.header_button_bounds(PaneId(pane), button)
    })
}

/// A click of the left button in the middle of a button of a header.
fn click_button(setup: &mut Setup, pane: u64, which: HeaderButton) {
    let at = button(setup, pane, which)
        .expect("the header shows the button")
        .center();
    setup.press(at);
    setup.release(at);
}

/// Two presses in quick succession at one place, as a double click arrives.
fn double_click(setup: &mut Setup, position: Point<Pixels>) {
    for click_count in [1, 2] {
        setup.cx.simulate_event(MouseDownEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        setup.cx.simulate_event(MouseUpEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count,
        });
    }
}

fn settings_shown(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.settings_shown())
}

fn choose_in_sidebar(setup: &mut Setup, event: SidebarEvent) {
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());
    sidebar.update(setup.cx, |_, cx| cx.emit(event));
    setup.cx.run_until_parked();
}

/// A workspace started on these sessions, with the layout the last run left.
fn open_with_layout<'a>(
    cx: &'a mut TestAppContext,
    sessions: &[&str],
    layout: mimir_ui::layout::Layout,
) -> Setup<'a> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let sessions = sessions.iter().map(|name| name.to_string()).collect();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(client, FirstPanes::Sessions(sessions), window, cx);
        workspace.restore_layout(layout, cx);
        workspace
    });
    the_gate_lets_go(&workspace, cx);
    cx.run_until_parked();
    Setup {
        core,
        workspace,
        cx,
    }
}

fn layout_of(setup: &mut Setup) -> mimir_ui::layout::Layout {
    setup
        .workspace
        .read_with(setup.cx, |workspace, cx| workspace.layout_snapshot(cx))
}

/// The tree of a layout without its shares.
fn sessions_shape(node: &Option<Node<String>>) -> String {
    fn shape(node: &Node<String>) -> String {
        match node {
            Node::Pane(name) => name.clone(),
            Node::Split { axis, children, .. } => {
                let (open, close) = if *axis == Axis::Row {
                    ('[', ']')
                } else {
                    ('{', '}')
                };
                let inner: Vec<String> = children.iter().map(shape).collect();
                format!("{open}{}{close}", inner.join(" "))
            }
        }
    }
    node.as_ref().map(shape).unwrap_or_default()
}

/// What the last run left: pane-1 beside pane-2 above pane-3, pane-3
/// minimised, a narrow sidebar that was put away.
fn saved_layout() -> mimir_ui::layout::Layout {
    let pane = |name: &str| Node::Pane(name.to_owned());
    mimir_ui::layout::Layout {
        version: mimir_ui::layout::VERSION,
        tree: Some(Node::Split {
            axis: Axis::Row,
            children: vec![
                pane("pane-1"),
                Node::Split {
                    axis: Axis::Column,
                    children: vec![pane("pane-2"), pane("pane-3")],
                    shares: vec![0.5, 0.5],
                },
            ],
            shares: vec![0.25, 0.75],
        }),
        minimized: vec!["pane-3".to_owned()],
        isolated: Vec::new(),
        sidebar_width: 140.,
        sidebar_shown: false,
        directories: Default::default(),
    }
}

fn ai_shown(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.ai_shown())
}

/// A state of AI access that differs from the default in what matters.
fn access_on() -> mimir_ui::ai_page::AiState {
    mimir_ui::ai_page::AiState {
        enabled: true,
        command: Some("claude mcp add mimir -- /opt/mimir/mimir mcp".to_owned()),
        test_interface: true,
        ..Default::default()
    }
}

/// What the workspace told its owner since the last call.
fn told(setup: &mut Setup) -> Rc<RefCell<Vec<WorkspaceEvent>>> {
    let events = Rc::new(RefCell::new(Vec::new()));
    setup.cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    events
}

/// The digit of every pane in the sidebar, by pane.
fn digits(setup: &mut Setup) -> Vec<(u64, Option<u8>)> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let sidebar = workspace.sidebar().read(cx);
        sidebar
            .overview()
            .hosts
            .iter()
            .flat_map(|host| &host.directories)
            .flat_map(|directory| &directory.rows)
            .map(|row| (row.pane.0, row.digit))
            .collect()
    })
}

// ---------------------------------------------------------------------------
// The page "SSH" in the window: the profiles are the core's.

fn build_box() -> SshProfile {
    SshProfile {
        id: "000000000000000000000000000000aa".to_owned(),
        name: "Build box".to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        ..SshProfile::default()
    }
}

fn ssh_shown(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.ssh_shown())
}

/// What the page "SSH" shows: its view and the names of its rows.
fn ssh_rows(setup: &mut Setup) -> (SshView, Vec<String>) {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page exists").read(cx);
        (
            page.view(),
            page.rows().into_iter().map(|row| row.label).collect(),
        )
    })
}

fn ssh_field(setup: &mut Setup, field: SshField) -> String {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page exists").read(cx);
        page.field_text(field, cx)
    })
}

/// Clicks what the window painted under this name.
fn press(setup: &mut Setup, name: &str) {
    // `debug_bounds` wants a name that lives as long as the program.
    let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
    let place = setup
        .cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("the window shows no {name}"));
    setup.cx.simulate_click(place.center(), Modifiers::none());
    setup.cx.run_until_parked();
}

/// Folds the details of the page "AI" out: the window opens it with the one
/// switch alone (31 December 2026), and everything else is behind this.
fn unfold_ai(setup: &mut Setup) {
    press(setup, "ai-details");
}

/// Clicks into a field of the profile editor and types into it.
fn type_into_ssh_field(setup: &mut Setup, field: &str, text: &str) {
    press(setup, &format!("ssh-field-{field}"));
    setup.cx.simulate_input(text);
    setup.cx.run_until_parked();
}

/// Fills in a new profile that logs in with this password, without
/// saving it yet.
fn type_a_profile_with_a_password(setup: &mut Setup, password: &str) {
    choose_in_sidebar(setup, SidebarEvent::SshRequested);
    press(setup, "ssh-new");
    type_into_ssh_field(setup, "host", "lab.example.org");
    type_into_ssh_field(setup, "user", "ops");
    press(setup, "ssh-auth-password");
    type_into_ssh_field(setup, "password", password);
    setup.core.take();
}

/// What the page "Vault" shows; `None` while it is not shown.
fn vault_view(setup: &mut Setup) -> Option<VaultView> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .vault_page()
            .map(|page| page.read(cx).view().clone())
    })
}

/// Clicks into a field of the page "Vault" and types into it.
fn type_into_vault_field(setup: &mut Setup, field: &str, text: &str) {
    press(setup, field);
    setup.cx.simulate_input(text);
    setup.cx.run_until_parked();
}

// The ways into the vault, on the page "Vault".

/// A PIN that is plainly nobody's.
const PIN: &str = "not-a-real-pin";
/// The id the fake core gave the hardware key of these tests.
const DESK: &str = "w-key-desk";
/// A key that is plugged in and takes a PIN.
const READY: KeyStatus = KeyStatus::Ready {
    tries: 8,
    sends: KeySends::Freely,
};

fn master_way() -> VaultWay {
    VaultWay {
        id: "w-master".to_owned(),
        kind: VaultWayKind::MasterPassword,
        name: String::new(),
    }
}

fn desk_key() -> VaultWay {
    VaultWay {
        id: DESK.to_owned(),
        kind: VaultWayKind::HardwareKey,
        name: "Desk key".to_owned(),
    }
}

fn typed(text: &str) -> SecretText {
    SecretText::new(text.to_owned())
}

/// The master password of the fake core's vault as a proof.
fn by_master() -> VaultProof {
    VaultProof::Master {
        master: typed(MASTER),
    }
}

/// A workspace with the page "Vault" shown, for a vault with these ways in
/// and a key that is plugged in. What was asked on the way is forgotten.
fn open_vault_with<'a>(
    cx: &'a mut TestAppContext,
    status: VaultStatus,
    ways: Vec<VaultWay>,
) -> Setup<'a> {
    let mut setup = open_two(cx);
    setup.core.vault.set(Some(status));
    *setup.core.ways.borrow_mut() = ways;
    setup.core.key.set(Some(READY));
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.core.take();
    setup
}

/// What the page "Vault" says is wrong, if it is shown and says so.
fn vault_problem(setup: &mut Setup) -> Option<String> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .vault_page()
            .and_then(|page| page.read(cx).problem(cx))
    })
}

fn vault_status(setup: &mut Setup) -> Option<VaultStatus> {
    vault_view(setup).and_then(|view| view.status)
}

fn painted(setup: &mut Setup, name: &'static str) -> bool {
    setup.cx.debug_bounds(name).is_some()
}

/// Which touch of how many the page "Vault" says the key waits for, and
/// what it says to do; `None` if it says nothing about touching a key.
fn vault_touch(setup: &mut Setup) -> Option<(Option<String>, String)> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .vault_page()
            .and_then(|page| page.read(cx).touch_says())
            .map(|line| (line.count, line.says))
    })
}

/// The names of the SSH profiles the sidebar lists as having no pane.
fn profiles_without_a_pane(setup: &mut Setup) -> Vec<String> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .profiles
            .iter()
            .map(|profile| profile.label.clone())
            .collect()
    })
}

/// A second profile beside the build box.
fn staging() -> SshProfile {
    SshProfile {
        id: "000000000000000000000000000000bb".to_owned(),
        name: String::new(),
        host: "staging.example.org".to_owned(),
        user: "deploy".to_owned(),
        ..SshProfile::default()
    }
}

/// A window whose core keeps two profiles, as its owner tells it at the
/// start.
fn with_two_profiles<'a>(cx: &'a mut TestAppContext) -> Setup<'a> {
    let setup = open_two(cx);
    setup
        .core
        .profiles
        .borrow_mut()
        .extend([build_box(), staging()]);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    setup.core.take();
    setup
}

/// The machines of the sidebar with the panes under each.
fn hosts_of_the_sidebar(setup: &mut Setup) -> Vec<(String, Vec<u64>)> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .sidebar()
            .read(cx)
            .overview()
            .hosts
            .iter()
            .map(|host| {
                let panes = host
                    .directories
                    .iter()
                    .flat_map(|directory| &directory.rows)
                    .map(|row| row.pane.0)
                    .collect();
                (host.host.clone(), panes)
            })
            .collect()
    })
}

/// Opens the page "SSH" and connects to the one profile there is. The new
/// pane is pane 3.
/// The name of a session on the host of the build box, as the core makes
/// them.
const SESSION_ON_HOST: &str = "mimir-00000000-0123456789ab";

fn connect_to_build_box(setup: &mut Setup) {
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(setup, SidebarEvent::SshRequested);
    press(setup, "ssh-connect-0");
    setup.announce(3);
    setup.core.take();
}

/// What the window shows in a pane about a connection that was not made.
fn unreached_words(setup: &mut Setup, pane: u64) -> Option<Vec<String>> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.unreached_words(PaneId(pane))
    })
}

/// Connects to the build box, and the connection is not made, for this
/// reason and with these words of ssh.
fn not_reached(setup: &mut Setup, ssh_said: &[u8], failure: ConnectFailure) {
    connect_to_build_box(setup);
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: ssh_said.to_vec(),
    });
    setup.event(Event::PaneUnreached {
        pane: PaneId(3),
        failure,
    });
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });
}

/// The offer of the core for a host without tmux, with `sudo` and
/// `apt-get` there.
fn apt_offer() -> mimir_proto::TmuxOffer {
    mimir_proto::TmuxOffer {
        kind: mimir_proto::TmuxLack::Missing,
        manager: Some(mimir_proto::PackageManager::Apt),
        command: Some("sudo apt-get install tmux".to_owned()),
    }
}

/// Connects to the build box, whose host has no tmux, with this offer of
/// the core for it.
fn build_box_without_tmux(setup: &mut Setup, offer: Option<mimir_proto::TmuxOffer>) {
    *setup.core.tmux_offer.borrow_mut() = offer;
    connect_to_build_box(setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });
}

fn tmux_offer_of(setup: &mut Setup) -> Option<(PaneId, String, Option<String>)> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.tmux_offer())
}

/// The session on the build box that an earlier run left.
fn left_on_build_box() -> HostSession {
    HostSession {
        profile: build_box().id,
        session: SESSION_ON_HOST.to_owned(),
    }
}

/// What the last run left: the session on the host at the left of the
/// local pane.
fn layout_with_host() -> mimir_ui::layout::Layout {
    let pane = |name: &str| Node::Pane(name.to_owned());
    mimir_ui::layout::Layout {
        version: mimir_ui::layout::VERSION,
        tree: Some(Node::Split {
            axis: Axis::Row,
            children: vec![pane(SESSION_ON_HOST), pane("pane-1")],
            shares: vec![0.5, 0.5],
        }),
        minimized: Vec::new(),
        isolated: Vec::new(),
        sidebar_width: 186.,
        sidebar_shown: true,
        directories: Default::default(),
    }
}

/// A workspace started the way the program starts it: on the local
/// sessions, with the layout of the last run and the sessions on hosts
/// that run left, all before the first answer of the core is read.
fn open_with_host_sessions<'a>(
    cx: &'a mut TestAppContext,
    layout: mimir_ui::layout::Layout,
    left: Vec<HostSession>,
    profiles: Vec<SshProfile>,
) -> Setup<'a> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let local = vec!["pane-1".to_owned()];
        let mut workspace = Workspace::new(client, FirstPanes::Sessions(local), window, cx);
        workspace.restore_layout(layout, cx);
        workspace.reopen_host_sessions(left, profiles, window, cx);
        workspace
    });
    the_gate_lets_go(&workspace, cx);
    cx.run_until_parked();
    Setup {
        core,
        workspace,
        cx,
    }
}

fn label_of(setup: &mut Setup, pane: u64) -> String {
    let (rows, _) = sidebar_of(setup);
    rows.iter()
        .find(|(listed, _)| *listed == pane)
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| panic!("pane {pane} is not listed"))
}

/// A pane on the build box in its session, whose connection was then cut:
/// pane 3, with the keyboard.
fn lost_on_build_box(setup: &mut Setup) {
    connect_to_build_box(setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Lost,
    });
    setup.core.take();
}

fn takes_up_on_build_box() -> Request {
    Request::OpenSshPane {
        profile: build_box().id,
        session: Some(SESSION_ON_HOST.to_owned()),
        columns: 80,
        rows: 24,
        for_client: false,
        isolated: false,
    }
}

/// A second session of the build box that no pane shows.
const WITHOUT_PANE: &str = "mimir-00000000-feedfeedfeed";

/// The sessions without a pane the sidebar lists under each host.
fn without_pane(setup: &mut Setup) -> Vec<(String, Vec<String>)> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .hosts
            .iter()
            .map(|group| {
                let sessions = group
                    .without_pane
                    .iter()
                    .map(|row| row.session.clone())
                    .collect();
                (group.host.clone(), sessions)
            })
            .collect()
    })
}

/// A pane on the build box in its session, with another session of the
/// profile on the host that no pane shows.
fn build_box_with_a_session_without_a_pane(setup: &mut Setup) {
    *setup.core.on_host.borrow_mut() = vec![SESSION_ON_HOST.to_owned(), WITHOUT_PANE.to_owned()];
    connect_to_build_box(setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
    setup.core.take();
}

/// Connects to a build box whose profile asks for no session: pane 3.
fn connect_without_a_session(setup: &mut Setup) {
    setup.core.profiles.borrow_mut().push(SshProfile {
        tmux: false,
        ..build_box()
    });
    choose_in_sidebar(setup, SidebarEvent::SshRequested);
    press(setup, "ssh-connect-0");
    setup.announce(3);
    setup.core.take();
}

// ---------------------------------------------------------------------------
// The window as the gate of the control interface sees it. The gate has
// decided already; the window carries out and never widens.

/// Lets the window carry out a tool and gives back its answer.
fn carry(setup: &mut Setup, tool: Tool) -> Result<Carried, Refusal> {
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    answer.try_recv().expect("the window answered")
}

fn panes_for_the_gate(setup: &mut Setup) -> Vec<PaneInfo> {
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::Panes(reply), window, cx)
        });
    setup.cx.run_until_parked();
    answer.try_recv().expect("the window answered")
}

/// All text an answer of the window gives a client, as it would go on the
/// wire; a refusal by its message. `Debug` of `Carried` hides the text,
/// so every kind is taken apart here, and a new kind has to be added.
fn carried_text(answer: &Result<Carried, Refusal>) -> String {
    fn json(value: &impl serde::Serialize) -> String {
        serde_json::to_string(value).expect("a part of an answer is JSON")
    }
    match answer {
        Err(refusal) => refusal.message.clone(),
        Ok(carried) => match carried {
            Carried::Done => String::new(),
            Carried::Changed(change) => json(change),
            Carried::Content { text, .. } => text.clone(),
            Carried::Opened { pane } => pane.to_string(),
            Carried::Profiles(profiles) => json(profiles),
            Carried::HostSessions { sessions, .. } => sessions.join("\n"),
            Carried::Agent { agent, .. } => json(agent),
            Carried::Inbox(waiting) => json(waiting),
            Carried::Folders(folders) => json(folders),
            Carried::FolderCreated { folder } => folder.clone(),
            Carried::Record { entries, .. } => json(entries),
            Carried::Forwards(forwards) => json(forwards),
        },
    }
}

fn isolated(setup: &mut Setup) -> Vec<u64> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.isolated_panes())
        .into_iter()
        .map(|pane| pane.0)
        .collect()
}

fn refused_as_unknown(answer: &Result<Carried, Refusal>) -> bool {
    matches!(answer, Err(refusal) if refusal.code == RefusalCode::UnknownPane)
}

fn name_of(setup: &mut Setup, pane: u64) -> Option<String> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_name(PaneId(pane)).map(str::to_owned)
    })
}

/// The bytes the window sends for a key of a client, as a request to the
/// core; the keys the user types in the active pane are the measure.
fn bytes_of_key(setup: &mut Setup, pane: PaneId, key: NamedKey) -> Vec<u8> {
    setup.core.take();
    let carried = carry(setup, Tool::SendKey { pane: pane.0, key });
    assert_eq!(
        carried,
        Ok(Carried::Changed(Change::KeySent { pane: pane.0, key })),
        "{key:?}"
    );
    match setup.core.take().as_slice() {
        [Request::Input { pane: to, bytes }] => {
            assert_eq!(*to, pane, "{key:?}");
            bytes.clone()
        }
        other => panic!("{key:?}: not one input: {other:?}"),
    }
}

/// The bytes the window sends for a key the user types.
fn bytes_of_typed(setup: &mut Setup, pane: PaneId, typed: &str) -> Vec<u8> {
    setup.core.take();
    setup.cx.simulate_keystrokes(typed);
    match setup.core.take().as_slice() {
        [Request::Input { pane: to, bytes }] => {
            assert_eq!(*to, pane, "{typed}");
            bytes.clone()
        }
        other => panic!("{typed}: not one input: {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// The question the window asks before a call of the highest level is
// carried out. Only the user answers it, and never by accident.

type Verdict = tokio::sync::oneshot::Receiver<bool>;

/// Lets the gate ask the user about a tool of a client.
fn ask_the_user(setup: &mut Setup, id: u64, tool: Tool) -> Verdict {
    let (answer, verdict) = tokio::sync::oneshot::channel();
    let question = Confirmation {
        client: ClientInfo {
            role: Role::Mcp,
            name: "claude-code".to_owned(),
        },
        tool,
        check: None,
        once: None,
    };
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::Confirm {
                    id,
                    question,
                    answer,
                    shown: Shown::default(),
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    verdict
}

/// Lets the question that stands be seen for as long as it takes no answer:
/// in the active window, by the window's clock.
fn let_the_question_be_read(setup: &mut Setup) {
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    setup
        .cx
        .executor()
        .advance_clock(mimir_ui::workspace::ANSWER_REST);
    setup.cx.run_until_parked();
}

/// What the window asks right now, in words.
fn question(setup: &mut Setup) -> Option<String> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.question())
}

fn answered(verdict: &mut Verdict) -> Option<bool> {
    verdict.try_recv().ok()
}

// ---------------------------------------------------------------------------
// Files and pictures for a pane: on a host they are put there, on this
// machine a file has a path already.

/// Drops files from another program onto a pane.
fn drop_files(setup: &mut Setup, pane: u64, paths: &[&str]) {
    let position = setup.pane_bounds(pane).center();
    let paths: Vec<std::path::PathBuf> = paths.iter().map(std::path::PathBuf::from).collect();
    setup.cx.simulate_event(gpui::FileDropEvent::Entered {
        position,
        paths: gpui::ExternalPaths(paths.into()),
    });
    setup
        .cx
        .simulate_event(gpui::FileDropEvent::Submit { position });
    setup.cx.run_until_parked();
}

fn picture() -> Vec<u8> {
    b"\x89PNG not a real picture".to_vec()
}

fn put_picture_into_the_clipboard(setup: &mut Setup, format: gpui::ImageFormat) {
    let image = gpui::Image::from_bytes(format, picture());
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_image(&image));
}

/// Whether what the window says at its bottom edge is about something
/// that went wrong.
fn says_a_failure(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.notice_is_failure())
}

/// The colour behind what the window says at its bottom edge.
fn notice_background(setup: &mut Setup) -> Hsla {
    let bar = setup
        .cx
        .debug_bounds("notice")
        .expect("the window says something");
    setup.cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .find(|quad| {
                let visible = quad.bounds.intersect(&quad.content_mask.bounds);
                (visible.origin.y.0 / scale - f32::from(bar.origin.y)).abs() < 1.
                    && (visible.size.height.0 / scale - f32::from(bar.size.height)).abs() < 1.
                    && visible.size.width.0 / scale > f32::from(bar.size.width) / 2.
            })
            .and_then(|quad| quad.background.as_solid())
            .expect("the bar is painted")
    })
}

fn notice_of(setup: &mut Setup) -> Option<String> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    })
}

fn file(pane: u64, path: &str) -> Request {
    Request::UploadToPane {
        pane: PaneId(pane),
        source: UploadSource::File { path: path.into() },
    }
}

// ---------------------------------------------------------------------------
// The page "Log": the audit log in full, read by whoever owns it.

fn audit_shown(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.audit_shown())
}

fn one_entry() -> mimir_ui::audit_page::AuditState {
    mimir_ui::audit_page::AuditState {
        directory: Some("/home/dev/.local/state/mimir-rs/audit".into()),
        entries: vec![mimir_ui::ai_page::LogRow {
            host_key: None,
            way: None,
            void: None,
            keyring: None,
            count: None,
            time: 1_766_160_000_000,
            role: "mcp".into(),
            client: "claude-code".into(),
            tool: "read_pane".into(),
            level: Some(1),
            pane: Some(3),
            profile: None,
            key: None,
            size: None,
            outcome: mimir_ui::ai_page::LogOutcome::Done,
            address: None,
            allowed_by: None,
            named: false,
            local_port: None,
            remote_port: None,
        }],
        ..Default::default()
    }
}

// The tools for sessions on a host, as the window carries them out.

/// The build box with a pane in `SESSION_ON_HOST` and another session,
/// `WITHOUT_PANE`, that runs there without one.
fn with_a_session_without_a_pane<'a>(cx: &'a mut TestAppContext) -> Setup<'a> {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    setup
}

/// What the core reports of Claude Code in `/home/u/proj` once its session
/// file has `size` bytes and the agent has answered with `answer`.
fn agent_report(size: u64, answer: &str) -> AgentReport {
    AgentReport {
        kind: AgentKind::ClaudeCode,
        directory: Some("/home/u/proj".to_owned()),
        session: Some(AgentSession {
            stamp: AgentStamp {
                file: "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl".to_owned(),
                size,
                modified_ms: size,
            },
            state: AgentState::Done,
            turns: vec![
                AgentTurn {
                    from_user: true,
                    time_ms: None,
                    parts: vec![AgentPart::Text {
                        text: Said::new("find the bug".to_owned()),
                    }],
                },
                AgentTurn {
                    from_user: false,
                    time_ms: None,
                    parts: vec![
                        AgentPart::Tool {
                            name: "Bash".to_owned(),
                            on: Said::new("cargo test".to_owned()),
                        },
                        AgentPart::Text {
                            text: Said::new(answer.to_owned()),
                        },
                    ],
                },
            ],
            damaged: 2,
        }),
    }
}

/// The questions about agents among the requests: the pane, and the size
/// of the session the asker said it knows.
fn agent_questions(requests: &[Request]) -> Vec<(u64, Option<u64>)> {
    requests
        .iter()
        .filter_map(|request| match request {
            Request::Agent { pane, known } => {
                Some((pane.0, known.as_ref().map(|stamp| stamp.size)))
            }
            _ => None,
        })
        .collect()
}

/// What the agent panel of the window shows.
fn panel_content(setup: &mut Setup) -> Option<PanelContent> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.agent_panel().read(cx).content().cloned()
    })
}

fn panel_shown(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.agent_panel_shown())
}

/// Lets as much time pass as lies between two questions about the agent.
fn a_while(setup: &mut Setup) {
    setup
        .cx
        .executor()
        .advance_clock(workspace::AGENT_EVERY + std::time::Duration::from_millis(50));
    setup.cx.run_until_parked();
}

/// A workspace whose first pane, pane 1, is open, started with the agent
/// panel as the last run left it. What it asked of the core at its start
/// is still to be taken.
fn open_with_panel<'a>(
    cx: &'a mut TestAppContext,
    core: Rc<FakeCore>,
    panel: PanelPlace,
) -> Setup<'a> {
    cx.update(workspace::init);
    let client: Rc<dyn CoreClient> = core.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(client, FirstPanes::Plain, window, cx);
        workspace.restore_agent_panel(panel, window, cx);
        workspace
    });
    cx.run_until_parked();
    let mut setup = Setup {
        core,
        workspace,
        cx,
    };
    setup.announce(1);
    setup
}

/// A core that finds an agent in pane 1.
fn core_with_agent() -> Rc<FakeCore> {
    let core = Rc::new(FakeCore::default());
    core.agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    core
}

/// What the workspace says is to be kept of the agent panel.
fn panel_place(setup: &mut Setup) -> PanelPlace {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.agent_panel_place())
}

/// Where the agent panel was painted.
fn panel_bounds(setup: &mut Setup) -> Bounds<Pixels> {
    setup
        .cx
        .debug_bounds("agent-panel")
        .expect("the panel is shown")
}

fn panel_width(setup: &mut Setup) -> Pixels {
    panel_bounds(setup).size.width
}

/// A point on the edge between the panes and the agent panel.
fn panel_edge(setup: &mut Setup) -> Point<Pixels> {
    let panel = panel_bounds(setup);
    point(panel.left(), panel.top() + px(200.))
}

fn window_width(setup: &mut Setup) -> Pixels {
    setup.cx.update(|window, _| window.viewport_size().width)
}

/// Whether the keyboard is in the agent panel.
fn panel_has_keyboard(setup: &mut Setup) -> bool {
    let panel = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.agent_panel().clone());
    setup
        .cx
        .update(|window, cx| gpui::Focusable::focus_handle(&panel, cx).contains_focused(window, cx))
}

/// Brings the agent panel out with its key.
fn bring_panel_out(setup: &mut Setup) {
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(panel_shown(setup));
}

/// Whether something was typed into a pane among these requests.
fn typed_into_a_pane(requests: &[Request]) -> bool {
    requests
        .iter()
        .any(|request| matches!(request, Request::Input { .. }))
}

/// Moves the pointer with the left button held to one place after the
/// other with no frame painted between the moves, as a pointer does that
/// reports more often than the window is drawn.
fn drag_through(setup: &mut Setup, positions: &[Point<Pixels>]) {
    setup.cx.update(|window, cx| {
        for position in positions {
            let _ = window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: *position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }),
                cx,
            );
        }
    });
    setup.cx.run_until_parked();
}

/// The core finds an agent in each of these panes, and in no other, from
/// the next round on.
fn with_agents(setup: &mut Setup, panes: &[u64]) {
    *setup.core.states.borrow_mut() = panes
        .iter()
        .map(|pane| pane_agent(*pane, AgentKind::ClaudeCode, AgentState::Working))
        .collect();
    a_round(setup);
}

/// Whether the action for the agent panel in the header of a pane shows
/// the panel as out: the column of its sign, which stands for the panel,
/// is filled, in the colour of text that is read.
fn shows_panel_out(setup: &mut Setup, pane: u64) -> bool {
    let action = button(setup, pane, HeaderButton::AgentPanel).expect("the header has the action");
    let ink: Hsla = gpui::rgb(mimir_ui::theme::TEXT).into();
    let slack = px(1.);
    setup.cx.update(|window, _| {
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            let filled = quad.bounds.map(|value| Pixels::from(value.0 / scale));
            // Wider than a line of the sign, and inside the action.
            quad.background.as_solid() == Some(ink)
                && filled.size.width > px(2.)
                && filled.left() >= action.left() - slack
                && filled.right() <= action.right() + slack
                && filled.top() >= action.top() - slack
                && filled.bottom() <= action.bottom() + slack
        })
    })
}

/// The last answer of the agent in a pane, as the panel shows it.
fn panel_answer(setup: &mut Setup) -> Option<PanelPart> {
    panel_content(setup).and_then(|content| content.turns.last()?.parts.last().cloned())
}

/// A click without a key into the grid of a pane, as a hand gives it.
///
/// Gpui tells who wants to know of a new focus only in the active window,
/// so the window is made the active one first, as it is while the user
/// works in it.
fn click_into_grid(setup: &mut Setup, pane: u64) {
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    let geometry = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let view = workspace.pane_view(PaneId(pane)).expect("the pane exists");
        view.read(cx).geometry().expect("the pane was painted")
    });
    setup
        .cx
        .simulate_click(geometry.cell_center(1, 1), Modifiers::none());
    setup.cx.run_until_parked();
}

/// Whether the keyboard is in the sidebar.
fn sidebar_has_keyboard(setup: &mut Setup) -> bool {
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());
    setup.cx.update(|window, cx| {
        gpui::Focusable::focus_handle(&sidebar, cx).contains_focused(window, cx)
    })
}

/// What the core says of the agent of a pane.
fn pane_agent(pane: u64, kind: AgentKind, state: AgentState) -> PaneAgent {
    PaneAgent {
        pane: PaneId(pane),
        kind,
        directory: Some("/home/u/proj".to_owned()),
        state,
        running: None,
        from_hooks: false,
        subagents: 0,
        waits_for: None,
    }
}

/// A row of the sidebar: the pane, and the agent and the state it shows
/// there.
type RowWithAgent = (
    u64,
    Option<mimir_ui::theme::AgentKind>,
    Option<mimir_ui::theme::AgentState>,
);

fn rows_with_agents(setup: &mut Setup) -> Vec<RowWithAgent> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .sidebar()
            .read(cx)
            .overview()
            .hosts
            .iter()
            .flat_map(|host| &host.directories)
            .flat_map(|directory| &directory.rows)
            .map(|row| (row.pane.0, row.agent, row.state))
            .collect()
    })
}

/// How many agents the lamp of the sidebar says wait.
fn waiting_in_sidebar(setup: &mut Setup) -> usize {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        mimir_ui::sidebar::waiting_count(workspace.sidebar().read(cx).overview())
    })
}

/// Lets as much time pass as lies between two questions about all agents.
fn a_round(setup: &mut Setup) {
    setup
        .cx
        .executor()
        .advance_clock(workspace::AGENTS_EVERY + std::time::Duration::from_millis(50));
    setup.cx.run_until_parked();
}

/// The tool that runs in the row of a pane in the sidebar: its name, and
/// for how many whole seconds it has run if that is known.
fn tool_in_sidebar(setup: &mut Setup, pane: u64) -> Option<(String, Option<u64>)> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .sidebar()
            .read(cx)
            .overview()
            .hosts
            .iter()
            .flat_map(|host| &host.directories)
            .flat_map(|directory| &directory.rows)
            .find(|row| row.pane == PaneId(pane))
            .and_then(|row| row.tool.as_ref())
            .map(|tool| {
                let seconds = tool.running_for.map(|ran| ran.as_secs());
                (tool.name.clone(), seconds)
            })
    })
}

// ---------------------------------------------------------------------------
// The agent of a pane, as the window tells a client of the control
// interface about it. The gate has decided already; the window asks the
// core and hands on which agent it is and where it works. What the core
// reports of the agent's session stays in the window.

/// The agent the window tells a client of for a pane.
fn told_agent(setup: &mut Setup, pane: u64) -> AgentInfo {
    match carry(setup, Tool::ReadAgent { pane }) {
        Ok(Carried::Agent {
            known: true,
            agent: Some(agent),
            ..
        }) => agent,
        other => panic!("no agent was told: {other:?}"),
    }
}

// Nothing out of the session of an agent reaches a client. Which session
// belongs to a pane cannot be told for certain: the core takes the file
// that was changed last in the agent's directory, and an agent in another
// pane, an isolated one included, may have written it. So the one test
// below follows a report of the core all the way out: through the window,
// the gate with its audit log, the line on the socket and `mimir mcp`.

/// What the session of the agent holds in that test. Nobody said any of
/// it; the words are made up so that they can be looked for.
const TYPED_TO_THE_AGENT: &str = "made-up-words-the-user-typed-to-the-agent";
const ANSWERED_BY_THE_AGENT: &str = "made-up-answer-of-the-agent";
const TOOL_OF_THE_AGENT: &str = "MadeUpTool";
const TARGET_OF_THE_TOOL: &str = "made-up-target-of-a-tool-call";
const SESSION_FILE: &str = "made-up-session-file.jsonl";

/// What must not be found where a client can see it: the made-up words of
/// the session, and what the agent does according to it (it waits).
fn nothing_of_the_session(what: &str, shown: &str) {
    for text in [
        TYPED_TO_THE_AGENT,
        ANSWERED_BY_THE_AGENT,
        TOOL_OF_THE_AGENT,
        TARGET_OF_THE_TOOL,
        SESSION_FILE,
    ] {
        assert!(!shown.contains(text), "{text} in {what}: {shown}");
    }
    let lower = shown.to_lowercase();
    for word in ["waiting", "state", "session", "turns", "damaged"] {
        assert!(!lower.contains(word), "{word} in {what}: {shown}");
    }
}

/// The window as the gate of that test sees it: the panes the real window
/// named and the answer the real window gave, and a user who is not there.
struct WindowSaid {
    panes: Vec<PaneInfo>,
    carried: Result<Carried, Refusal>,
}

impl Executor for WindowSaid {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let panes = self.panes.clone();
        Box::pin(async move { Ok(panes) })
    }

    fn carry_out(&self, _: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        let carried = self.carried.clone();
        Box::pin(async move { carried })
    }

    fn confirm(&self, _: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }
}

/// An audit log that keeps its entries in memory.
#[derive(Default)]
struct Entries(Mutex<Vec<AuditEntry>>);

impl AuditSink for Entries {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// The connection of `mimir mcp` without its socket: what the adapter
/// sends goes to the gate, and what the gate answers to a call is kept as
/// the line it would be on the wire.
struct ToTheGate {
    gate: Arc<Gate>,
    runtime: Rc<tokio::runtime::Runtime>,
    client: Option<ClientInfo>,
    lines: Rc<RefCell<Vec<String>>>,
}

impl Connection for ToTheGate {
    fn send(&mut self, message: &ClientMessage) -> std::io::Result<ServerMessage> {
        Ok(match message {
            ClientMessage::Hello {
                protocol,
                role,
                name,
                // The hello of no connection: nobody is asked for a key.
                key: _,
            } => match self.gate.hello(*protocol, role, name) {
                Ok((client, welcome)) => {
                    self.client = Some(client);
                    welcome
                }
                Err(refused) => refused,
            },
            ClientMessage::Call { id, tool } | ClientMessage::CallWithNotice { id, tool } => {
                let client = self.client.clone().expect("the hello came first");
                let call = self.gate.call(&client, *id, tool.clone());
                let answer = self.runtime.block_on(call);
                let line = serde_json::to_string(&answer).expect("a message is a line");
                self.lines.borrow_mut().push(line);
                answer
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Commands judged by the gate (docs/SPEC.md, "Befehle prüfen statt Enter
// erlauben"): the question shows the warning, the line at the cursor and
// the beginning a permission is for; run_command empties the input line,
// writes the command and Enter; the developer mode is marked at the top.

/// Lets the gate ask with the answers `offer` names and what it found.
fn ask_with_check(
    setup: &mut Setup,
    id: u64,
    tool: Tool,
    check: mimir_core::access::Check,
    offer: mimir_core::access::Offer,
) -> tokio::sync::oneshot::Receiver<mimir_core::access::Verdict> {
    let (answer, verdict) = tokio::sync::oneshot::channel();
    let question = Confirmation {
        client: ClientInfo {
            role: Role::Mcp,
            name: "claude-code".to_owned(),
        },
        tool,
        check: Some(check),
        once: None,
    };
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::ConfirmOffer {
                    id,
                    question,
                    offer,
                    answer,
                    shown: Shown::default(),
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    verdict
}

fn command_words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// What the window answers the gate about the paste marks of a pane.
fn bracketed(setup: &mut Setup, pane: u64) -> Option<bool> {
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::BracketedPaste {
                    pane,
                    answer: reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    answer.try_recv().expect("answered")
}

// Names of panes. The user names a pane in its header; the name belongs to
// the session of the pane and is kept with it in Mimir's store.

/// The names in the store in `directory`.
fn pane_names_in(directory: &std::path::Path) -> mimir_ui::pane_names::PaneNames {
    mimir_ui::pane_names::PaneNames::new(
        mimir_core::store::Store::open(directory).expect("the store opens"),
    )
}

/// What the store in `directory` keeps as the name of a session.
fn kept_name(
    directory: &std::path::Path,
    key: &mimir_ui::pane_names::SessionKey,
) -> Option<String> {
    pane_names_in(directory).name(key)
}

/// Every entry of a name in the store, deleted ones included.
fn name_entries(directory: &std::path::Path) -> Vec<mimir_core::store::Entry<serde_json::Value>> {
    mimir_core::store::Store::open(directory)
        .expect("the store opens")
        .list_plain::<serde_json::Value>(mimir_core::store::PlainKind::PANE_NAME)
        .expect("the names can be listed")
        .entries
}

/// A workspace that keeps the names of its panes in the store in
/// `directory`.
fn open_with_names<'a>(
    cx: &'a mut TestAppContext,
    first: FirstPanes,
    directory: &std::path::Path,
) -> Setup<'a> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let names = pane_names_in(directory);
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(client, first, window, cx);
        workspace.keep_pane_names(names);
        workspace
    });
    the_gate_lets_go(&workspace, cx);
    cx.run_until_parked();
    Setup {
        core,
        workspace,
        cx,
    }
}

/// The pane being named, and what its field holds.
fn naming_of(setup: &mut Setup) -> Option<(PaneId, String)> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, cx| workspace.naming(cx))
}

/// What the header of a pane says.
fn heading_of(setup: &mut Setup, pane: u64) -> Option<String> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_heading(PaneId(pane))
    })
}

/// Names the active pane the way a user does: the key, the name, Enter.
fn name_active_pane(setup: &mut Setup, name: &str) {
    setup.cx.simulate_keystrokes("ctrl-shift-r");
    setup.cx.simulate_input(name);
    setup.cx.simulate_keystrokes("enter");
}

fn local(session: &str) -> mimir_ui::pane_names::SessionKey {
    mimir_ui::pane_names::SessionKey::local(session)
}

// Tools of the control interface for the inbox, the agent panel and the
// names of panes. The gate has decided already; the window carries out.

/// What the sidebar calls this machine: the host of every pane here.
fn this_machine(setup: &mut Setup) -> String {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).overview().hosts[0]
            .host
            .clone()
    })
}

/// Claude Code waits in a pane, working in this directory if it is known.
fn waiting_in(pane: u64, directory: Option<&str>) -> PaneAgent {
    PaneAgent {
        pane: PaneId(pane),
        kind: AgentKind::ClaudeCode,
        directory: directory.map(str::to_owned),
        state: AgentState::Waiting,
        running: None,
        from_hooks: false,
        subagents: 0,
        waits_for: None,
    }
}

/// Claude Code works in a pane, in this directory if it is known.
fn working_in(pane: u64, directory: Option<&str>) -> PaneAgent {
    PaneAgent {
        state: AgentState::Working,
        ..waiting_in(pane, directory)
    }
}

/// The same agent, its state proven by its hooks (a pane on this machine).
fn hooked(agent: PaneAgent) -> PaneAgent {
    PaneAgent {
        from_hooks: true,
        ..agent
    }
}

/// The panes a client is told wait, in the order it is told them.
fn waiting_for_a_client(setup: &mut Setup) -> Vec<u64> {
    match carry(setup, Tool::ReadInbox {}) {
        Ok(Carried::Inbox(waiting)) => waiting.into_iter().map(|info| info.pane).collect(),
        other => panic!("not who waits: {other:?}"),
    }
}

fn inbox_shown(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.inbox_shown())
}

/// Whether the keyboard is in the inbox.
fn inbox_has_keyboard(setup: &mut Setup) -> bool {
    let inbox = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.inbox().clone());
    setup
        .cx
        .update(|window, cx| gpui::Focusable::focus_handle(&inbox, cx).contains_focused(window, cx))
}

fn panel_out_for(setup: &mut Setup, pane: u64) -> bool {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.agent_panel_out_for(PaneId(pane))
    })
}

/// What a client is told of the agent of each pane through list_panes.
fn agents_for_the_gate(setup: &mut Setup) -> Vec<(u64, Option<AgentStatus>)> {
    panes_for_the_gate(setup)
        .into_iter()
        .map(|info| (info.pane, info.agent))
        .collect()
}

/// The state a client is told, without the rest.
fn told_state(agent: &Option<AgentStatus>) -> Option<AgentState> {
    agent.as_ref().map(|agent| agent.state)
}

// The question before a pane is closed, and letting a pane go while its
// session runs on (docs/SPEC.md, "Keine verlorenen Sitzungen").

/// The answer the question before closing stands on in a pane, if it asks.
fn close_choice_of(setup: &mut Setup, pane: u64) -> Option<CloseChoice> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .pane_view(PaneId(pane))
            .and_then(|view| view.read(cx).close_choice())
    })
}

/// The answers the question before closing offers in a pane.
fn close_choices_of(setup: &mut Setup, pane: u64) -> Vec<CloseChoice> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .pane_view(PaneId(pane))
            .map(|view| view.read(cx).close_choices())
            .unwrap_or_default()
    })
}

/// Whether a pane offers to be let go in its context menu.
fn detachable(setup: &mut Setup, pane: u64) -> bool {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .pane_view(PaneId(pane))
            .is_some_and(|view| view.read(cx).detachable())
    })
}

/// The user asks to close the active pane with the key.
fn close_key(setup: &mut Setup) {
    setup.cx.simulate_keystrokes("ctrl-shift-w");
    setup.cx.run_until_parked();
}

/// A workspace with pane 1 in the local session `pane-1`.
fn open_in_session(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open_with_sessions(cx, &["pane-1"], false);
    setup.announce(1);
    setup.core.take();
    setup
}

/// The host or the core cannot tell whether the shell waits: the user is
/// asked, as for a program that runs.
fn asks_where_nobody_can_tell(cx: &mut TestAppContext, said: Option<Option<bool>>) {
    let mut setup = open(cx);
    setup.core.shell_waits.set(said);

    close_key(&mut setup);

    assert_eq!(setup.core.take(), [Request::ShellWaits { pane: PaneId(1) }]);
    assert_eq!(close_choice_of(&mut setup, 1), Some(CloseChoice::Cancel));
}

// Writing to the clipboard from the host (OSC 52).

use mimir_proto::ClipboardText;

/// What the clipboard holds before a host writes to it.
const MINE: &str = "what the user copied";

/// Connects to the build box, whose profile does or does not let the host
/// write to the clipboard, as pane 3; the clipboard holds [`MINE`].
fn build_box_writing(setup: &mut Setup, allowed: bool) {
    setup.core.profiles.borrow_mut().push(SshProfile {
        clipboard_write: allowed,
        ..build_box()
    });
    choose_in_sidebar(setup, SidebarEvent::SshRequested);
    press(setup, "ssh-connect-0");
    setup.announce(3);
    setup.core.take();
    setup.cx.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(MINE.to_owned()));
        cx.write_to_primary(ClipboardItem::new_string(MINE.to_owned()));
    });
}

fn host_writes(setup: &mut Setup, pane: u64, primary: bool, text: &str) {
    setup.event(Event::ClipboardWrite {
        pane: PaneId(pane),
        primary,
        text: ClipboardText::new(text.to_owned()),
    });
}

fn clipboard_of(setup: &mut Setup) -> Option<String> {
    setup
        .cx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|item| item.text())
}

fn primary_of(setup: &mut Setup) -> Option<String> {
    setup
        .cx
        .update(|_, cx| cx.read_from_primary())
        .and_then(|item| item.text())
}

// Merge requests and issues named by their number (docs/SPEC.md, "MR- und
// Issue-Verweise"): the window asks the core for the remote of a pane when
// a reference needs it, and the address is made from that remote.

const GITLAB_REMOTE: &str = "https://gitlab.example.org/group/project";
const GITLAB_MR: &str = "https://gitlab.example.org/group/project/-/merge_requests/243";
const GITLAB_ISSUE: &str = "https://gitlab.example.org/group/project/-/issues/17";

/// The questions for the remote of a pane among the requests.
fn remote_questions(requests: &[Request]) -> Vec<u64> {
    requests
        .iter()
        .filter_map(|request| match request {
            Request::PaneRemote { pane } => Some(pane.0),
            _ => None,
        })
        .collect()
}

// Sessions on Mimir's own tmux server of this machine that no pane shows.

/// The sessions without a pane the sidebar lists under this machine, which
/// comes first.
fn here_without_pane(setup: &mut Setup) -> Vec<String> {
    without_pane(setup)
        .into_iter()
        .next()
        .map(|(_, sessions)| sessions)
        .unwrap_or_default()
}

/// A workspace that keeps its panes in tmux sessions, started when the
/// session `pane-1` was there, and with a core that says that `pane-2` runs
/// on this machine without a pane. Pane 1 shows `pane-1`.
fn open_with_a_local_session(cx: &mut TestAppContext) -> Setup<'_> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    *core.here.borrow_mut() = vec!["pane-1".to_owned(), "pane-2".to_owned()];
    let client: Rc<dyn CoreClient> = core.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(
            client,
            FirstPanes::Sessions(vec!["pane-1".to_owned()]),
            window,
            cx,
        )
    });
    cx.run_until_parked();
    let mut setup = Setup {
        core,
        workspace,
        cx,
    };
    setup.announce(1);
    setup
}

// The name in the header: a click on it opens the field for the name.

/// Where the name of a pane stands in its header, as painted.
fn name_spot(setup: &mut Setup, pane: u64) -> Bounds<Pixels> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.header_name_bounds(PaneId(pane))
        })
        .expect("the name was painted")
}

// Tags in the header and the sidebar.

/// The texts of the tags of a pane's row in the sidebar.
fn row_tags(setup: &mut Setup, pane: u64) -> Vec<String> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview().clone();
        overview
            .hosts
            .iter()
            .flat_map(|host| &host.directories)
            .flat_map(|directory| &directory.rows)
            .chain(overview.folders.iter().flat_map(|folder| &folder.rows))
            .find(|row| row.pane == PaneId(pane))
            .map(|row| row.tags.iter().map(|tag| tag.text.clone()).collect())
            .unwrap_or_default()
    })
}

// The load of the host in the header.

/// What the core says of the load of the host of a pane.
fn loaded(pane: u64, hundredths: u32, cpus: u32, memory_percent: u8) -> PaneLoad {
    PaneLoad {
        pane: PaneId(pane),
        load: mimir_proto::HostLoad {
            cpu: Some(mimir_proto::CpuLoad { hundredths, cpus }),
            memory_percent: Some(memory_percent),
        },
    }
}

/// The tags in the header of a pane, as the window draws them now.
fn header_tags_of(setup: &mut Setup, pane: u64) -> Vec<(String, mimir_ui::tags::TagLook)> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .header_tags(PaneId(pane))
            .into_iter()
            .map(|tag| (tag.text, tag.look))
            .collect()
    })
}

/// Draws the window twice, so that what a header shows was counted with
/// the size of this frame.
fn redraw(setup: &mut Setup) {
    for _ in 0..2 {
        setup.cx.update(|window, _| window.refresh());
        setup.cx.run_until_parked();
    }
}

// Folders in the sidebar.

/// A workspace that keeps names and folders in the store in `directory`.
fn open_with_folders<'a>(
    cx: &'a mut TestAppContext,
    first: FirstPanes,
    directory: &std::path::Path,
) -> Setup<'a> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let names = pane_names_in(directory);
    let folders = mimir_ui::pane_folders::PaneFolders::new(
        mimir_core::store::Store::open(directory).expect("the store opens"),
    );
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(client, first, window, cx);
        workspace.keep_pane_names(names);
        workspace.keep_pane_folders(folders);
        workspace
    });
    the_gate_lets_go(&workspace, cx);
    cx.run_until_parked();
    Setup {
        core,
        workspace,
        cx,
    }
}

fn folders_of(setup: &mut Setup) -> Vec<String> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .folders()
            .into_iter()
            .map(|(_, name)| name)
            .collect()
    })
}

fn folder_id(setup: &mut Setup, name: &str) -> String {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .folders()
            .into_iter()
            .find(|(_, known)| known == name)
            .map(|(id, _)| id)
            .expect("the folder is there")
    })
}

/// Asks what the sidebar asks when the user does something there.
fn from_sidebar(setup: &mut Setup, event: SidebarEvent) {
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());
    sidebar.update(setup.cx, |_, cx| cx.emit(event));
    setup.cx.run_until_parked();
}

/// The folders as the sidebar shows them: name and panes.
fn shown_folders(setup: &mut Setup) -> Vec<(String, Vec<u64>)> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .sidebar()
            .read(cx)
            .overview()
            .folders
            .iter()
            .map(|folder| {
                (
                    folder.name.clone(),
                    folder.rows.iter().map(|row| row.pane.0).collect(),
                )
            })
            .collect()
    })
}

// The page "Overview": every terminal and every agent in one table.

/// The page "Overview", if it is shown.
fn overview_page(setup: &mut Setup) -> Option<Entity<mimir_ui::overview_page::OverviewPage>> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.overview_page().cloned())
}

/// The view the overview shows, if it is shown.
fn overview_view(setup: &mut Setup) -> Option<mimir_ui::overview_page::OverviewView> {
    let page = overview_page(setup)?;
    Some(page.read_with(setup.cx, |page, _| page.view()))
}

fn overview_has_keyboard(setup: &mut Setup) -> bool {
    let Some(page) = overview_page(setup) else {
        return false;
    };
    setup
        .cx
        .update(|window, cx| gpui::Focusable::focus_handle(&page, cx).contains_focused(window, cx))
}

// ---------------------------------------------------------------------------
// The hooks of Claude Code on SSH hosts: asked of the core, offered once
// in a pane, written only after the user's yes to the core's plan.

/// How the core lists the hooks of the build box.
fn build_box_hooks(switched_on: bool, active: bool) -> HostHooks {
    HostHooks {
        profile: build_box().id,
        switched_on,
        declined: false,
        connected: true,
        active,
        forward: if active {
            HostHooksForward::Up
        } else {
            HostHooksForward::Off
        },
        sender: Some(HookSenderKind::Perl),
        dropped: 0,
        lines: Default::default(),
        forwards_agent: false,
    }
}

/// The settings file on the build box: Claude Code is there, Mimir's
/// hooks are not.
fn build_box_file(claude_found: bool) -> HostSettingsFile {
    HostSettingsFile {
        profile: build_box().id,
        path: "/home/dev/.claude/settings.json".to_owned(),
        exists: false,
        problem: None,
        read_only: None,
        hooks: None,
        entries: vec![HostHookEntry {
            event: "Stop".to_owned(),
            matcher: None,
            on: false,
        }],
        claude_found,
    }
}

fn build_box_plan() -> HostHooksPlan {
    HostHooksPlan {
        profile: build_box().id,
        token: "plan-of-the-core".to_owned(),
        change: HostHooksChange::SetUp,
        path: "/home/dev/.claude/settings.json".to_owned(),
        socket_directory: "/home/dev/.mimir-rs".to_owned(),
        hooks_before: None,
        hooks_after: Some(r#"{"Stop":[]}"#.to_owned()),
        file_after: HostFileAfter::Written,
        checking: false,
        checking_mode: None,
        bar_rules: None,
        permissions_before: None,
        permissions_after: None,
        recording: None,
        recording_impossible: false,
        kept_rules: None,
        inventory: None,
    }
}

/// Connects to a profile from the page "SSH"; the pane is pane 3.
fn connect_to(setup: &mut Setup, profile: SshProfile) {
    setup.core.profiles.borrow_mut().push(profile);
    choose_in_sidebar(setup, SidebarEvent::SshRequested);
    press(setup, "ssh-connect-0");
    setup.announce(3);
}

fn hooks_offer_of(setup: &mut Setup) -> Option<(String, PaneId)> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.hooks_offer())
}

fn asked_to_apply(requests: &[Request]) -> Vec<String> {
    requests
        .iter()
        .filter_map(|request| match request {
            Request::ApplyHostHooks { plan, .. } => Some(plan.clone()),
            _ => None,
        })
        .collect()
}

/// What the heading of a host in the sidebar says about its hooks.
fn sidebar_host_hooks(setup: &mut Setup, host: &str) -> Option<HooksTag> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).host_hooks(host)
    })
}

/// What the overview says about the hooks of the hosts, while it is shown.
fn overview_host_hooks(setup: &mut Setup) -> Option<Vec<(String, HooksTag)>> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .overview_page()
            .map(|page| page.read(cx).host_hooks().to_vec())
    })
}

/// What the gate heard of the agents at one time: the panes with an agent
/// and the panes on SSH hosts.
type HeardAgents = (Vec<u64>, Vec<u64>);

// Dragging rows of the sidebar: what the window makes of a drop, and that it
// is kept as a choice from the menu of a row is.

/// Where the sidebar painted the first line that answers `which`, in
/// pixels of the window.
fn sidebar_line(
    setup: &mut Setup,
    which: impl Fn(&mimir_ui::sidebar::Line) -> bool,
) -> Bounds<Pixels> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, cx| {
            workspace
                .sidebar()
                .read(cx)
                .painted_rows()
                .into_iter()
                .find(|row| which(&row.line))
                .map(|row| row.bounds)
        })
        .expect("the line is painted")
}

/// The row of a pane in the sidebar.
fn pane_line(setup: &mut Setup, pane: u64) -> Bounds<Pixels> {
    use mimir_ui::sidebar::Line;
    sidebar_line(setup, |line| {
        matches!(line, Line::Agent(row) | Line::Pane(row) | Line::InFolder(row)
            if row.pane == PaneId(pane))
    })
}

/// The heading of a folder in the sidebar.
fn folder_line(setup: &mut Setup, folder: &str) -> Bounds<Pixels> {
    use mimir_ui::sidebar::Line;
    sidebar_line(
        setup,
        |line| matches!(line, Line::Folder { id, .. } if id == folder),
    )
}

/// Presses the left button at `from`, drags in small steps to `to` with no
/// frame painted between the steps, and lets go there.
fn drag_row(setup: &mut Setup, from: Point<Pixels>, to: Point<Pixels>) {
    setup.press(from);
    let steps: Vec<Point<Pixels>> = (1..=8)
        .map(|step| {
            let part = step as f32 / 8.;
            point(
                from.x + (to.x - from.x) * part,
                from.y + (to.y - from.y) * part,
            )
        })
        .collect();
    setup.drag_through_within_a_frame(&steps);
    setup.cx.run_until_parked();
    setup.release(to);
    setup.cx.run_until_parked();
}

// A host whose last pane has gone ("Keine verlorenen Sitzungen").

/// The build box with the pane in `SESSION_ON_HOST` and `WITHOUT_PANE`
/// beside it; then the pane goes, and its session runs on (the pane was
/// let go, or its way to the session was cut): no pane of the host is
/// left.
fn build_box_without_a_pane(setup: &mut Setup) {
    build_box_with_a_session_without_a_pane(setup);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    setup.core.take();
}

/// The hosts the sidebar lists, by what it calls them.
fn listed_hosts(setup: &mut Setup) -> Vec<String> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .hosts
            .iter()
            .map(|host| host.host.clone())
            .collect()
    })
}

/// What the line of a session without a pane says in the sidebar now.
fn session_text_of(setup: &mut Setup, profile: &str, session: &str) -> String {
    let row = mimir_ui::sidebar::SessionRow {
        profile: profile.to_owned(),
        session: session.to_owned(),
    };
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).session_text(&row)
    })
}

/// Lets the clock of the window run on by so much.
fn wait(setup: &mut Setup, time: std::time::Duration) {
    setup.cx.executor().advance_clock(time);
    setup.cx.run_until_parked();
}

// Simple AI commands without a question, set per pane by the user
// (docs/SPEC.md, "Einfache Befehle ohne Frage, je Pane").

/// The bounds of something painted under this name, if it was.
fn painted_at(setup: &mut Setup, name: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
    setup.cx.debug_bounds(name)
}

/// The owner tells the workspace what the gate says now: simple commands
/// run unasked in these panes, with this developer mode.
fn gate_says(setup: &mut Setup, unasked: &[u64], developer: mimir_core::access::DeveloperMode) {
    let state = mimir_ui::ai_page::AiState {
        simple_commands_unasked: unasked.iter().copied().collect(),
        developer,
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
}

fn simple_commands_asked(
    pane: u64,
    on: bool,
    site: mimir_core::access::PaneSite,
) -> WorkspaceEvent {
    WorkspaceEvent::SimpleCommands {
        pane: PaneId(pane),
        on,
        site,
    }
}
// The panes of each host grouped by the Git directory they work in.

/// A pane in Git as the core says it: on `branch`, in the linked worktree
/// `worktree` if one is named, with the top of its worktree as the core
/// shows a directory.
fn in_git(pane: u64, branch: &str, worktree: Option<&str>, top: Option<&str>) -> PaneBranch {
    PaneBranch {
        pane: PaneId(pane),
        head: GitHead {
            at: GitAt::Branch {
                name: branch.to_owned(),
            },
            worktree: worktree.map(str::to_owned),
        },
        top: top.map(str::to_owned),
    }
}

/// The hosts of the sidebar, each with its directories and their panes,
/// as the window told the sidebar. A directory without a path holds the
/// panes that stand right under their host.
type Groups = Vec<(String, Vec<(String, Vec<u64>)>)>;

fn groups_of(setup: &mut Setup) -> Groups {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .sidebar()
            .read(cx)
            .overview()
            .hosts
            .iter()
            .map(|host| {
                let directories = host
                    .directories
                    .iter()
                    .map(|directory| {
                        let panes = directory.rows.iter().map(|row| row.pane.0).collect();
                        (directory.path.clone(), panes)
                    })
                    .collect();
                (host.host.clone(), directories)
            })
            .collect()
    })
}

/// The groups of one host by its name.
fn groups_on(setup: &mut Setup, host: &str) -> Vec<(String, Vec<u64>)> {
    groups_of(setup)
        .into_iter()
        .find(|(name, _)| name == host)
        .map(|(_, directories)| directories)
        .unwrap_or_else(|| panic!("{host} is in the sidebar"))
}

/// The groups of this machine, which the sidebar lists first.
fn groups_here(setup: &mut Setup) -> Vec<(String, Vec<u64>)> {
    groups_of(setup).remove(0).1
}

/// Opens one more pane on the build box, as a choice in the sidebar does;
/// it is pane `pane` and has the keyboard.
fn one_more_on_build_box(setup: &mut Setup, pane: u64) {
    choose_in_sidebar(
        setup,
        SidebarEvent::ConnectRequested {
            profile: build_box().id,
        },
    );
    setup.announce(pane);
    setup.core.take();
}

/// The panes in the order the gate is told them.
fn gate_order(setup: &mut Setup) -> Vec<u64> {
    panes_for_the_gate(setup)
        .iter()
        .map(|info| info.pane)
        .collect()
}

/// Panes 1 and 2 on this machine, 3, 4 and 5 on the build box; pane 5 has
/// the keyboard. Pane 1 works in `~/mimir-rs`; pane 2 in no repository;
/// panes 3 and 5 in the repository `/srv/app`, pane 4 in its linked
/// worktree `/srv/app-hotfix`, as two managers on an agent machine do.
fn panes_in_two_worktrees(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    one_more_on_build_box(&mut setup, 4);
    one_more_on_build_box(&mut setup, 5);
    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "main", None, Some("~/mimir-rs")),
        in_git(3, "main", None, Some("/srv/app")),
        in_git(4, "fix/login", Some("hotfix"), Some("/srv/app-hotfix")),
        in_git(5, "feature/x", None, Some("/srv/app")),
    ];
    a_branch_round(&mut setup);
    setup
}

/// The heading of a directory in the sidebar.
fn directory_line(setup: &mut Setup, path: &str) -> Bounds<Pixels> {
    use mimir_ui::sidebar::Line;
    sidebar_line(
        setup,
        |line| matches!(line, Line::Directory { path: shown, .. } if shown == path),
    )
}
// What a profile is for (`docs/SPEC.md`, "SSH und Persistenz", "Wofür ein
// Profil ist"): the panes of a server begin isolated and say so.

/// The build box as a server for maintenance.
fn mail_server() -> SshProfile {
    SshProfile {
        purpose: Some(mimir_proto::ssh::SshPurpose::Server),
        ..build_box()
    }
}

/// The build box as a host for agents.
fn agent_box() -> SshProfile {
    SshProfile {
        purpose: Some(mimir_proto::ssh::SshPurpose::AgentHost),
        agent_host: true,
        ..build_box()
    }
}

/// The word the tag of a server says, in the language of the tests.
const SERVER_TAG: &str = "Server";
/// The word the tag of an isolated pane says, in the language of the tests.
const ISOLATED_TAG: &str = "closed";
/// The sign that stands for it in a header too narrow for the word
/// (owner's decision D9), with the word on hover.
const ISOLATED_SIGN: &str = "⊘";

/// Whether a tag of a header is the mark of an isolated pane: the word, or
/// the sign that says the word on hover.
fn is_isolated_mark(text: &str) -> bool {
    text == ISOLATED_TAG
        || (text == ISOLATED_SIGN
            && mimir_ui::tags::hover_words(&mimir_ui::tags::Tag {
                text: text.to_owned(),
                look: mimir_ui::tags::TagLook::Quiet,
            })
            .is_some_and(|words| words.starts_with(ISOLATED_TAG)))
}

// ---------------------------------------------------------------------------
// Port forwards (`docs/SPEC.md`, "Port-Weiterleitung"): for a client, and
// on the page "SSH".

/// The development server of an agent on the build box, forwarded to port
/// 3000 here.
fn dev_server() -> PortForward {
    PortForward {
        profile: build_box().id,
        local_port: 3000,
        remote_host: "localhost".to_owned(),
        remote_port: 3000,
    }
}

fn add_forward(local_port: u16, remote_port: u16) -> Tool {
    Tool::AddForward {
        profile: build_box().id,
        local_port,
        remote_host: None,
        remote_port,
    }
}

// Arranging the window for a client, and the sessions of this machine
// (21 December 2026: the gaps of the parity test). Each tool does what
// the key, the click or the drag of the user does.

/// Gives a pane the keyboard and isolates it, as the user does.
/// Says yes to the bar that asks before an isolation is lifted or simple
/// commands run unasked (`workspace/confirm_lift.rs`): lets it stand in the
/// active window for as long as it takes no yes, then clicks its yes (the
/// bar takes no key, finding GF-M1). Since 24 December 2026 neither happens
/// at one key press (finding T2 of the threat model).
fn confirm_lift(setup: &mut Setup) {
    let asked = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked());
    assert!(asked.is_some(), "the window asks before it lifts");
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    // The first click starts the time of a bar the desktop never said was
    // in the active window; it cannot count yet.
    press(setup, "lift-confirm");
    setup
        .cx
        .executor()
        .advance_clock(mimir_ui::workspace::ANSWER_REST);
    setup.cx.run_until_parked();
    press(setup, "lift-confirm");
    let asked = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked());
    assert_eq!(asked, None, "the yes was taken");
}

/// The event that says the user confirmed, by a click on the yes of the
/// bar; its ticket as `decided` leaves it.
fn confirmed_by_click(what: mimir_core::access::Widening) -> WorkspaceEvent {
    WorkspaceEvent::Confirmed {
        ticket: 0,
        what,
        way: mimir_core::access::AnswerWay::Click,
    }
}

/// What the window told its owner that decides something: without the
/// asking itself (`WideningAsked`, `WideningsAsked`, `WideningDropped`), and with every
/// ticket as 0, so that a test need not count the bars.
fn decided(events: &Rc<RefCell<Vec<WorkspaceEvent>>>) -> Vec<WorkspaceEvent> {
    events
        .borrow()
        .iter()
        .filter(|event| {
            !matches!(
                event,
                WorkspaceEvent::WideningAsked { .. }
                    | WorkspaceEvent::WideningsAsked { .. }
                    | WorkspaceEvent::WideningDropped { .. }
                    | WorkspaceEvent::LiftWanted { .. }
            )
        })
        .cloned()
        .map(|event| match event {
            WorkspaceEvent::Confirmed { what, way, .. } => WorkspaceEvent::Confirmed {
                ticket: 0,
                what,
                way,
            },
            other => other,
        })
        .collect()
}

fn isolate(setup: &mut Setup, pane: u64) {
    choose_in_sidebar(setup, SidebarEvent::PaneChosen(PaneId(pane)));
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert!(isolated(setup).contains(&pane));
}

fn sidebar_shown_now(setup: &mut Setup) -> bool {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar_shown())
}

/// Whether the keyboard is in the page Settings, SSH or Log.
fn page_has_keyboard(setup: &mut Setup, page: mimir_proto::control::Page) -> bool {
    use mimir_proto::control::Page;
    let handle = setup
        .workspace
        .read_with(setup.cx, |workspace, cx| match page {
            Page::Settings => workspace
                .settings_page()
                .map(|page| gpui::Focusable::focus_handle(page, cx)),
            Page::Ssh => workspace
                .ssh_page()
                .map(|page| gpui::Focusable::focus_handle(page, cx)),
            Page::Log => workspace
                .audit_page()
                .map(|page| gpui::Focusable::focus_handle(page, cx)),
            Page::Sessions => workspace
                .sessions_page()
                .map(|page| gpui::Focusable::focus_handle(page, cx)),
        });
    let Some(handle) = handle else {
        return false;
    };
    setup
        .cx
        .update(|window, cx| handle.contains_focused(window, cx))
}

/// What each page says of whether it stands in the place of the panes.
fn page_shown(setup: &mut Setup, page: mimir_proto::control::Page) -> bool {
    use mimir_proto::control::Page;
    match page {
        Page::Settings => settings_shown(setup),
        Page::Ssh => ssh_shown(setup),
        Page::Log => audit_shown(setup),
        Page::Sessions => setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.sessions_page().is_some()),
    }
}

/// Whether the sidebar has this group folded away.
fn group_folded(setup: &mut Setup, group: &mimir_ui::sidebar::Target) -> bool {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).group_folded(group)
    })
}

fn fold(folder: Option<&str>, host: Option<&str>, pane: Option<u64>, folded: bool) -> Tool {
    Tool::FoldGroup {
        folder: folder.map(str::to_owned),
        host: host.map(str::to_owned),
        pane,
        folded,
    }
}

/// Whether two shares are the same but for rounding.
fn same_share(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

// The SSH keys of Mimir from the pane menu (`docs/SPEC.md`,
// "SSH-Schlüssel", "Öffentlicher Schlüssel auf Knopfdruck").

/// A key in the vault as the core lists it; the line is made up.
fn listed_key() -> mimir_proto::ssh::SshKeyInfo {
    let line = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI mimir-Laptop"; // gitleaks:allow (test dummy, not a key)
    mimir_proto::ssh::SshKeyInfo {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        name: "Laptop".to_owned(),
        kind: mimir_proto::ssh::SshKeyKind::VaultKey,
        fingerprint: format!("SHA256:{}", "A".repeat(43)),
        public_key: line.to_owned(),
        install_command: format!(
            "umask 077; mkdir -p ~/.ssh && chmod 700 ~/.ssh && grep -qxF '{line}' ~/.ssh/authorized_keys 2>/dev/null || printf '%s\\n' '{line}' >> ~/.ssh/authorized_keys; chmod 600 ~/.ssh/authorized_keys"
        ),
        standing: mimir_proto::ssh::SshKeyStanding::Checked,
    }
}

/// Opens the context menu of a pane and chooses "Insert public key…".
fn insert_public_key(setup: &mut Setup, pane: u64) {
    let at = setup.grid(pane).center();
    setup
        .cx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    setup
        .cx
        .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    let entry = painted_at(setup, "menu-public-key").expect("the entry");
    setup.cx.simulate_click(entry.center(), Modifiers::none());
    setup.cx.run_until_parked();
}

// The page "Verlauf" of a pane from its context menu and from a key
// (docs/SPEC.md, "Aufzeichnung der Agenten", "Im Fenster").

/// Whose record the page "Verlauf" shows, if it stands in the place of the
/// panes.
/// For a pane only which pane it is: how the page names it is the test
/// `the_record_of_a_pane_is_named_as_the_sidebar_names_it`.
fn record_page_of(setup: &mut Setup) -> Option<mimir_ui::record_page::RecordFor> {
    use mimir_ui::record_page::RecordFor;
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .record_page()
            .map(|page| match page.read(cx).state().of.clone() {
                RecordFor::Pane { pane, .. } => RecordFor::Pane {
                    pane,
                    name: String::new(),
                    digit: None,
                },
                other => other,
            })
    })
}

fn pane_record(pane: u64) -> mimir_ui::record_page::RecordFor {
    mimir_ui::record_page::RecordFor::Pane {
        pane: PaneId(pane),
        name: String::new(),
        digit: None,
    }
}

/// Whether the window asked the core for the record of this pane, as the
/// user and not for a client.
fn record_asked_for(requests: &[Request], pane: u64) -> bool {
    requests.iter().any(|request| {
        matches!(
            request,
            Request::ReadRecord {
                scope: mimir_proto::RecordScope::Pane { pane: asked },
                for_client: false,
                ..
            } if *asked == PaneId(pane)
        )
    })
}

/// Asks for a key "Stick" on the hardware key on the page SSH, in the
/// editor of a new profile; the pane of `ssh-keygen` is there. Gives back
/// its number.
fn make_stick_from_the_page(setup: &mut Setup) -> u64 {
    choose_in_sidebar(setup, SidebarEvent::SshRequested);
    press(setup, "ssh-new");
    press(setup, "ssh-way-hardware-key");
    type_into_ssh_field(setup, "key-name", "Stick");
    press(setup, "ssh-make-hardware-key");
    let pane = setup.core.panes_opened.get();
    setup.announce(pane);
    pane
}

// "Server" never gives way in a header or a row of the sidebar: the name is
// cut before it (docs/SPEC.md, "Wofür ein Profil ist", Kennzeichen).

/// Pane 3 on a server, with a title long enough that its header and its
/// row have to give way somewhere.
fn a_server_pane_with_a_long_title(cx: &mut TestAppContext) -> Setup<'_> {
    let mut setup = open_two(cx);
    connect_to(&mut setup, mail_server());
    setup.event(Event::Title {
        pane: PaneId(3),
        title: Some(
            "a very long title of a maintenance shell "
                .repeat(3)
                .trim()
                .to_owned(),
        ),
    });
    setup.cx.run_until_parked();
    setup
}

fn set_text_size_of(setup: &mut Setup, pixels: u32) {
    let text = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.set_text_size(text, window, cx)
        });
    setup.cx.run_until_parked();
}

/// The width the sidebar has at first at this text size.
fn first_width(pixels: u32) -> f32 {
    mimir_ui::theme::SIDEBAR_WIDTH * pixels as f32 / mimir_ui::theme::TEXT_SIZE
}

// Panes of this machine after a restart of the machine (docs/SPEC.md,
// "Lokale Panes nach einem Neustart des Rechners").

/// What the last run left: pane-1 at the left of pane-2; the shell of
/// pane-1 worked in /home/dev/work.
fn layout_before_the_restart() -> mimir_ui::layout::Layout {
    let pane = |name: &str| Node::Pane(name.to_owned());
    mimir_ui::layout::Layout {
        version: mimir_ui::layout::VERSION,
        tree: Some(Node::Split {
            axis: Axis::Row,
            children: vec![pane("pane-1"), pane("pane-2")],
            shares: vec![0.5, 0.5],
        }),
        minimized: Vec::new(),
        isolated: Vec::new(),
        sidebar_width: 186.,
        sidebar_shown: true,
        directories: [("pane-1".to_owned(), "/home/dev/work".to_owned())].into(),
    }
}

/// A workspace started as the program starts it after a restart of the
/// machine: on the sessions that run, with the layout of the last run, and
/// the gone sessions of that layout to be opened anew. `prepare` sets up
/// the core first.
fn open_after_restart<'a>(
    cx: &'a mut TestAppContext,
    running: &[&str],
    layout: mimir_ui::layout::Layout,
    prepare: impl FnOnce(&FakeCore),
) -> Setup<'a> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    prepare(&core);
    let client: Rc<dyn CoreClient> = core.clone();
    let running: Vec<String> = running.iter().map(|name| name.to_string()).collect();
    let anew = workspace::gone_after_restart(&layout, &running);
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(
            client,
            FirstPanes::Restarted {
                sessions: running,
                anew,
            },
            window,
            cx,
        );
        workspace.restore_layout(layout, cx);
        workspace
    });
    the_gate_lets_go(&workspace, cx);
    cx.run_until_parked();
    Setup {
        core,
        workspace,
        cx,
    }
}

fn restarted_words_of(setup: &mut Setup, pane: u64) -> Option<Vec<String>> {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.restarted_words(PaneId(pane))
    })
}

/// The rows the pane last told the core it has.
fn rows_told(setup: &Setup, pane: u64) -> Option<u16> {
    setup
        .core
        .requests
        .borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            Request::Resize { pane: of, rows, .. } if *of == PaneId(pane) => Some(*rows),
            _ => None,
        })
}

// Own shell settings at the pane (`docs/SPEC.md`, "Panes", "Eigene
// Shell-Einstellungen am Pane").

/// The build box with this start of the shell.
fn build_box_with(shell: mimir_proto::ssh::SshShell) -> SshProfile {
    SshProfile {
        shell,
        ..build_box()
    }
}

/// The words of the tags in the header of a pane.
fn header_words(setup: &mut Setup, pane: u64) -> Vec<String> {
    header_tags_of(setup, pane)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// The host says that pane 3 is in a new session of its own.
fn in_a_new_session(setup: &mut Setup) {
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
}

// "Verbindung testen" (docs/SPEC.md): a pane in which only the login runs.

fn tests_connection(setup: &mut Setup, pane: u64) -> bool {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.tests_connection(PaneId(pane))
    })
}

/// Opens the editor of the build box on the page SSH and asks for a test
/// of its connection. Gives back what was asked of the core.
fn test_build_box(setup: &mut Setup) -> Vec<Request> {
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(setup, SidebarEvent::SshRequested);
    press(setup, "ssh-edit-0");
    setup.core.take();
    press(setup, "ssh-test");
    setup.core.take()
}

fn asks_for_a_test(asked: &[Request]) -> bool {
    asked.iter().any(|request| {
        matches!(request, Request::TestSshProfile { profile, .. } if *profile == build_box().id)
    })
}

// The third review of 22 December 2026: a remembered session is held until
// its entry carries its seal, with every pane of it (M5), and a session a
// seal keeps isolated stays so where its entry is gone (M6).

/// The id of the entry that says the session without a pane was not
/// isolated.
const HELD_ENTRY: &str = "0123456789abcdef0123456789abcdef";

fn held_events(events: &Rc<RefCell<Vec<WorkspaceEvent>>>) -> Vec<(u64, String)> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            WorkspaceEvent::Held { pane, entry } => Some((pane.0, entry.clone())),
            _ => None,
        })
        .collect()
}

fn the_vault_open(released: &[&str]) -> mimir_ui::ai_page::AiState {
    mimir_ui::ai_page::AiState {
        seals: Some(mimir_core::seal::SealState::Open {
            rollback_checked: true,
        }),
        released_sessions: released.iter().map(|id| (*id).to_owned()).collect(),
        ..access_on()
    }
}
